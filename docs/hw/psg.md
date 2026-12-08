# HuC6280 6-channel wavetable PSG

Integrated into the HuC6280 at hardware page `$FF` offsets `$0800–$0BFF`
(write-only; reads return the CPU's internal I/O buffer). Clocked at
**3.579545 MHz** (`master / 6`).

## Channels and modes

- **Six channels (`$0800` selects `0..=5`):** each has a 32×5-bit unsigned
  waveform table (`$0806`), 12-bit period (`$0802–$0803`, `0` = `4096`), 5-bit
  channel volume (`$0804`), and 4-bit L/R channel balance (`$0805`).
- **Direct D/A (DDA):** when `$0804` bits 7..6 = `11`, writes to `$0806` drive
  the channel output directly for PCM voice playback. Writing `01` resets the
  waveform pointer to `0`.
- **LFSR noise (channels 4 and 5):** `$0807` enables an 18-bit LFSR noise
  generator with 5-bit frequency divider.
- **LFO modulation (`$0808–$0809`):** channel 1 can modulate channel 0's period
  by `×1`, `×16`, or `×256` while muted from direct output.

## Mixing and resampling

Attenuation follows 1.5 dB per step across channel volume, channel stereo
balance, and global stereo balance (`$0801`). The PSG catches up to the exact
master cycle on every register write and box-averages into 44.1 kHz stereo PCM
with a gentle DC-blocking filter.
