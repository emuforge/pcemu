# Architecture

pcemu is structured around a deterministic, front-end-agnostic stepped core
(`crates/pcemu-core`) paired with a standalone HuC6280 CPU crate
(`crates/pce-huc6280`) and forge's standard app, lab, libretro, and WebAssembly
wrappers (`apps/`).

## Clocks

Every chip in the console is clocked as an exact integer divisor of the
**21.47727 MHz** master clock (`6 × NTSC colorburst`):

| Component | Frequency | Master cycles per tick |
|---|---|---|
| HuC6280 CPU (high speed, `CSH`) | 7.159 MHz | 3 |
| HuC6280 CPU (low speed, `CSL`) | 1.790 MHz | 12 |
| HuC6280 internal timer | 6.991 kHz (`7.159 MHz / 1024`) | 3072 |
| HuC6280 PSG | 3.580 MHz | 6 |
| HuC6260 VCE 5 MHz dot clock (256px) | 5.369 MHz | 4 |
| HuC6260 VCE 7 MHz dot clock (341px) | 7.159 MHz | 3 |
| HuC6260 VCE 10 MHz dot clock (512px) | 10.739 MHz | 2 |
| One scanline | 15.734 kHz | 1365 |
| One frame (262 / 263 lines) | 60.05 / 59.83 Hz | 357,630 / 358,995 |

## Frame execution order

`Console::run_frame` advances `262` or `263` scanlines (selected by VCE `$0400`
bit 2):

1. Latch vertical VDC timing at scanline 0 (`VPR`, `VDW`, `VCR`).
2. For each scanline:
   - Execute HuC6280 instructions until `1365` master cycles have elapsed
     (carrying any instruction overshoot as `cycle_debt` into the next line).
   - Step the HuC6280 internal timer after each instruction by the elapsed
     master cycles.
   - Advance the HuC6270 VDC (and VDC #2 on SuperGrafx) by one scanline: update
     the raster counter (`RCR`), assert `IRQ1` on `RCR` / `VD` / `DS` / `CR` /
     `OR` events, perform VRAM→SATB DMA at VBlank, and render the active line.
   - On SuperGrafx, composite VDC #1 and VDC #2 through the HuC6202 VPC; map
     9-bit palette indices to RGBA via the VCE lookup table.
3. Catch up the PSG lazily on every PSG register write (`$0800–$0BFF`) and at
   frame end, producing 44.1 kHz stereo PCM.

## Component boundaries

| Pair | Where they meet | Who holds up whom |
|---|---|---|
| HuC6280 ↔ HuCard / RAM / BRAM | 21-bit physical bus (`MPR0–7`) | Zero wait states |
| HuC6280 ↔ VDC / VCE | Bank `$FF` (`$0000–$07FF`) and `ST0`/`ST1`/`ST2` | +1 CPU wait-state cycle per VDC/VCE access; VDC asserts `IRQ1` |
| HuC6280 ↔ PSG | Bank `$FF` (`$0800–$0BFF`) | PSG catches up to `frame_master` on each write |
| HuC6280 ↔ Timer / IRQ | Internal to HuC6280 (`$0C00–$0FFF`, `$1400–$17FF`) | Timer asserts `TIQ` (priority over `IRQ1` and `IRQ2`) |
| HuC6280 ↔ Joypad | Bank `$FF` (`$1000–$13FF`) | `SEL`/`CLR` strobe multiplexes directions, buttons, Multitap, and Avenue Pad 6 |
| HuC6280 ↔ CD-ROM² / ADPCM / Arcade Card | Bank `$FF` (`$1800–$18FF`, `$1A00–$1AFF`), banks `$40–$43`, `$68–$87` | SCSI-1 and ADPCM assert `IRQ2`; CD-DA and ADPCM mix into 44.1 kHz stereo PCM at frame end |
| VDC #1 & #2 ↔ VPC ↔ VCE | Scanline pixel pipeline | VPC combines both VDCs per horizontal window before VCE GRB333 lookup |
