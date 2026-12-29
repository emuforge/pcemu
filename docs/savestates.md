# Savestates

pcemu supports full-machine savestates between frames across PC Engine / TurboGrafx-16,
SuperGrafx, CD-ROM2, Super CD-ROM2, and Arcade Card configurations, exposed through
`Console::save_state` and `Console::load_state` (`crates/pcemu-core/src/console.rs`). The
standalone app provides ten slots per game (`F2` save, `F4` load, `F6`/`F7` select slot) with
thumbnail pictures and `--state N|FILE` boot support.

## File format and sections

When written to disk by `forge-app`, raw core savestate bytes are wrapped by `forge_state::pack`:

- **Magic:** 8-byte header `EMUFORG\x01`.
- **Envelope section:** `FILE` (version 1) containing the emulator name (`"pcemu"`), game ID
  (FNV-1a hash of the headerless HuCard payload or disc TOC/boot data), and an FNV-1a checksum of
  the payload.
- **Core stream:** uncompressed little-endian `forge-state` sections wrapped in a single top-level
  `PCE0` (version 3; still loads versions 1 and 2) section.

Inside `PCE0` (v3, `pcemu-core`), fields and nested sections are written in fixed order:

| Order | Tag | Current version | Owning crate | Contents |
|---|---|---|---|---|
| 0 | `PCE0` (outer) | 3 | `pcemu-core` | Hardware header (`sys_byte`: PC Engine vs SuperGrafx, `cd_flag`: CD-ROM2 attached), `cycle_debt`, `frame_master`, `psg_synced`, `stall_cycles`, plus all nested sections below and the 32 KiB work RAM slice (`ram`) between `H628` and `CARD` |
| 1 | `H628` | 1 | `pce-huc6280` | HuC6280 registers (`A`, `X`, `Y`, `S`, `P`, `PC`), `MPR0`-`MPR7`, `mpr_latch`, `high_speed`, `irq_disable`, `tiq_pending`, `io_buffer`, `nmi_pending`, `prev_irq_inhibit`; nests `TIMR` (v1, `pce-huc6280`: `reload`, `counter`, `enabled`, `prescaler`) |
| 2 | `CARD` | 1 | `pcemu-core` | HuCard mapper state (`sf2_bank`, optional 32 KiB `card_ram` for Populous); rebuilds `bank_bases` on load |
| 3 | `BRAM` | 1 | `pcemu-core` | 2 KiB battery-backed BRAM bytes (`data`) and `unlocked` flag |
| 4 | `VCE0` | 1 | `pcemu-core` | VCE `control`, 9-bit `cta`, and 512 x 9-bit `cram` entries (rebuilds `rgba_lut` on load) |
| 5 | `VDC0` (primary) | 1 | `pcemu-core` | HuC6270 `ar`, `status`, 20 x 16-bit `regs`, `write_latch`, `read_buffer`, 64 KiB `vram`, 512-byte `satb`, `byr_counter`, `byr_written`, DMA state, latched timing, `irq_pending` |
| 6 | `VDC0` (secondary, SuperGrafx only) | 1 | `pcemu-core` | Second HuC6270 VDC state (present only when `sys_byte != 0`) |
| 7 | `VPC0` (SuperGrafx only) | 1 | `pcemu-core` | HuC6202 VPC `control`, `window1`, `window2`, `st_vdc2` (present only when `sys_byte != 0`) |
| 8 | `PSG0` | 1 | `pcemu-core` | `select`, `global_balance`, `lfo_freq`, `lfo_ctrl`, 6 channels (freq, control, balance, 32-byte wave, indices, noise/LFSR), resampler/mixer/DC-blocker state, `rev_a` |
| 9 | `JOY0` | 1 | `pcemu-core` | Controller `latch`, Multitap `port`, `six_button`, `six_phase`, `multitap`, `region`, `cd_attached` |
| 10 | `CDRM` | 2 | `pcemu-core` | `attached`, `super_cd`, 64 KiB `cd_ram`, 192 KiB `super_ram`, SCSI phase/latch/IRQs/command buffer/data_in cursor/read LBA, CD-DA position/mode/fader/peaks; nests `ADPC` (v2, still loads v1, `pcemu-core`: 64 KiB sample RAM, read/write pointers, length, 2-byte dummy-read counter, MSM5205 decoder state, control/freq/DMA); `CDRM` v2 adds continuous `AD_CPLAY` stream cursor/remaining/active state and paced `CD_READ` wait counter/saved registers (still loads v1) |
| 11 | `ARCD` | 1 | `pcemu-core` | Arcade Card `enabled`, 2 MiB DRAM (when enabled), 4 address/increment ports, 32-bit shift/rotate registers |
| 12 | `PSGD` | 1 | `pcemu-core` | Built-in System Card 3.0 PSG MML sequencer state (`PCE0` v2+; reset cleanly when loading v1 states) |
| 13 | `GRPB` | 1 | `pcemu-core` | Built-in System Card 3.0 `GRP_BIOS` (`$E0DB`) virtual bitmap base, clip rectangle, draw mode, and font mode (`PCE0` v3+; reset cleanly when loading v1/v2 states) |

Not stored in a savestate: HuCard ROM bytes, optical disc sector data, derived lookup tables
(`HuCard::bank_bases`, `Vce::rgba_lut`), output RGBA/staging framebuffers, the current frame's PCM
output buffer, and runtime-only extra settings (`overclock_percent`, `no_sprite_limit`,
`composite_palette`, `speed_multiplier`, audio volume mix percentages).

## Save and load protocol

### Saving

1. `Console::save_state` is called at a frame boundary after `sync_psg()` has flushed all audio
   cycles for the frame.
2. `Console::state` writes the `PCE0` section and all nested subsystem sections in order into a
   `StateIo`.

### Loading

1. `Console::load_state` performs a read-only pre-check of the `PCE0` header (`sys_byte` and
   `cd_flag`) before mutating live state. States created for a different hardware configuration
   (for example, PC Engine vs SuperGrafx, or HuCard vs CD-ROM2) are rejected cleanly.
2. The full `PCE0` stream is then loaded into `self`. On completion, `HuCard::rebuild_banks` and
   `Vce::rebuild_lut` regenerate derived lookup tables from restored state.
3. In `apps/pcemu`, loading a savestate resets autofire counters cleanly.

## Versioning and compatibility rules

- Every section carries a `u16` version. Appending new fields bumps that section's version while
  retaining read support for older versions (currently `PCE0` v3, `CDRM` v2, `ADPC` v2, and v1
  for all other sections).
- Determinism and savestate round-trip tests in `crates/pcemu-core` and `pcemu-dev reload` /
  `pcemu-lab steady` verify that saving mid-run, diverging, reloading, and continuing produces
  bit-identical RAM, video, audio, and subsequent savestates.

## Limitations

- **BRAM rollback:** `BRAM` is stored inside the savestate, so loading a state restores the 2 KiB
  `"HUBM"` backup memory to the moment the state was saved.
- **Built-in System Card changes:** CD-ROM2 savestates capture the HuC6280 `PC` and System Card
  RAM variables (`$20F0`-`$22FF`); future updates to built-in System Card ROM stub/handler
  addresses can break older CD-ROM2 savestates while leaving BRAM saves intact.
