# HuC6280 6-channel wavetable PSG

The HuC6280 integrates a 6-channel wavetable Programmable Sound Generator (`crates/pcemu-core/src/psg.rs`)
mapped into physical bank `$FF` at `$0800`-`$0BFF` (mirrored every 16 bytes). All PSG registers
are write-only on the HuC6280 bus; reads return the CPU's `io_buffer`.

## Register map (`$0800`-`$0809`)

| Offset (`addr & $0F`) | Register | Bits / Behavior |
|---|---|---|
| `$0800` | Channel select | Bits `2..0` select active channel `0..=5` (`6` and `7` ignore channel writes) |
| `$0801` | Global stereo balance | Bits `7..4` = master left (`0..=15`), bits `3..0` = master right (`0..=15`) |
| `$0802` | Frequency low | Low 8 bits of selected channel's 12-bit period |
| `$0803` | Frequency high | Bits `3..0` = high 4 bits of 12-bit period (`0` acts as `4096`) |
| `$0804` | Channel control | Bit `7` = channel enable (`on`); bit `6` = Direct D/A (`DDA`); bits `4..0` = channel volume (`0..=31`). Writing `01` to bits `7..6` resets `wave_idx = 0` |
| `$0805` | Channel balance | Bits `7..4` = channel left (`0..=15`), bits `3..0` = channel right (`0..=15`) |
| `$0806` | Waveform / DDA data | 5-bit unsigned sample (`0..=31`): when `DDA` (`$0804` bits `7..6 == 11`), drives output `sample` directly; when channel is disabled, writes `wave[wave_idx]` and advances `wave_idx` mod 32 |
| `$0807` | Noise control (ch 4-5 only) | Bit `7` = noise enable; bits `4..0` = noise frequency (`0..=31`) |
| `$0808` | LFO frequency | 8-bit frequency multiplier for channel 1 when driving LFO |
| `$0809` | LFO control | Bit `7` = halt/reset LFO; bits `1..0` = shift mode (`00` off, `01` x1, `10` x16, `11` x256) |

## Clocking, synthesis modes, and attenuation

The PSG runs at **3.579545 MHz** (`master_clock / 6`, i.e., `MASTER_PER_PSG_TICK = 6`):

- **Wavetable playback:** Each enabled non-DDA, non-noise channel decrements its period `counter`
  at 3.58 MHz; on zero, it reloads `effective_period()` (`freq == 0 ? 4096 : freq`) and advances
  `wave_idx` mod 32 to output `wave[wave_idx]`.
- **Direct D/A (DDA):** With `$0804` bits `7..6 == 11`, CPU writes to `$0806` set `ch.sample`
  directly (typically paced by the HuC6280's internal TIQ timer for PCM voice playback).
- **18-bit LFSR noise (channels 4 and 5):** When enabled on `$0807`, an 18-bit linear-feedback
  shift register steps at a divider derived from `$0807` bits `4..0`, outputting `0x1F` or `0x00`.
- **LFO modulation:** When `$0809` bits `1..0 != 0` and bit `7 == 0`, channel 1 is muted from
  direct mix output and its signed waveform sample (`wave[idx] - 16`) shifted by `0`, `4`, or `8`
  bits modulates channel 0's period.
- **Volume attenuation:** `build_volume_table` computes a 96-entry logarithmic table at **1.5 dB
  per step** (`10^(-step * 1.5 / 20)`). Each channel combines its 5-bit volume, 4-bit L/R channel
  balance, and 4-bit L/R global balance into a total attenuation step (`>= 92` = silent).
- **HuC6280 vs HuC6280A (`rev_a`):** Exposed via the `PSG revision` setting (`Auto` selects
  HuC6280A on SuperGrafx and original HuC6280 on PC Engine).

## Step-by-step walkthrough: lazy catch-up and 44.1 kHz mixing

1. **Deferred execution:** Because PSG registers cannot be read back and generate no interrupts,
   the PSG does not tick during normal CPU instructions. Instead, `Hardware::frame_master` tracks
   elapsed master cycles within the frame.
2. **Sync on write:** Whenever the CPU writes `$0800`-`$0BFF`, `Hardware::sync_psg` computes
   `delta = frame_master - psg_synced` and calls `Psg::tick(delta, headless)` before applying the
   new register value, ensuring cycle-exact DDA and envelope timing.
3. **Box-filter resampling & DC blocker:** `Psg::tick` converts `delta + master_rem` into 3.58 MHz
   ticks, accumulates the 6-channel stereo sum (`mix_left`, `mix_right`, `mix_count`), and every
   time `sample_accum` crosses `MASTER_CLOCK_HZ` (`44,100` times per second) averages the
   accumulated ticks, runs a first-order DC-blocking high-pass filter (`dc_in_*` / `dc_out_*`),
   and pushes a stereo `i16` pair to `psg.buffer`.
4. **End-of-frame flush:** `Console::run_frame` calls `sync_psg()` at frame end, applies optional
   `psg_volume` scaling, and mixes CD-DA and ADPCM samples into `psg.buffer`.

## Sources and known gaps

- **Sources:** Charles MacDonald's `pcetech.txt` and public HuC6280 PSG documentation (facts
  only).
- **Known gaps:** Box-averaging resampling plus a simple DC-blocking filter approximates the
  console's analog output stage rather than modeling exact board-specific low-pass RC components.
  Fine analog pop/click differences between HuC6280 and HuC6280A on volume changes have not been
  measured directly on real silicon.
