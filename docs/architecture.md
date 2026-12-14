# Architecture

pcemu is a deterministic, front-end-agnostic stepped PC Engine / TurboGrafx-16, SuperGrafx,
CD-ROM2, Super CD-ROM2, and Arcade Card emulator written from scratch in pure Rust.

## Crates and applications

| Crate / App | Role | Dependencies / Notes |
|---|---|---|
| `crates/pce-huc6280` | Standalone Hudson Soft HuC6280 CPU core: 256-opcode ISA, 8-bank MPR MMU, dual 7.16/1.79 MHz speeds, 7-bit countdown timer, IRQ2/IRQ1/TIQ/NMI controller, wait-loop skipping, and savestates (`H628`, `TIMR`) | `#![forbid(unsafe_code)]`; depends only on `forge-state` |
| `crates/pcemu-core` | Complete stepped console: `Hardware` / `CdBus` 21-bit bus, HuC6270 VDC (single and dual), HuC6260 VCE, HuC6202 VPC, 6-channel PSG, HuCard mappers & BRAM, controllers, SCSI-1 CD-ROM2, OKI MSM5205 ADPCM, Arcade Card, built-in Super System Card 3.0 replacement (`syscard.rs`, `font.rs`), and savestates (`PCE0`) | `#![forbid(unsafe_code)]`; depends on `pce-huc6280`, `forge-planar`, `forge-state` |
| `crates/pcemu-disc` | Thin adapter implementing `pcemu_core::Disc` over `forge-disc` (`.cue`/`.bin`, `.chd`, `.zip`) | `#![forbid(unsafe_code)]` |
| `apps/pcemu` | Standalone desktop and mobile app (`EMULATOR`, `CORE`, `DESKTOP`, `android_main`) on `forge-app` with default-built optional extras | `#![deny(unsafe_code)]` (only `android_main` export) |
| `apps/pcemu-libretro` | Dual-export dynamic core library exporting both libretro (`retro_*`) and `forge-c` v0.2 (`emuforge_*`) with embedded controller assets and game identification | Wraps `pcemu::CORE` via `forge-libretro` and `forge-c` |
| `apps/pcemu-wasm` | Zero-import WebAssembly core for browser play | Wraps `pcemu::CORE` via `forge-wasm` |
| `apps/pcemu-dev` | Developer runner (`run`, `verify`, `core`, `reload`, `shot`, `wav`, `info`) plus optional `--features firmware` (`compare`, `boundary`, `romreads`) | `#![forbid(unsafe_code)]` |
| `apps/pcemu-lab` | Automated headless compatibility lab (`forge-sweep`) with retail `games.tsv` and `steady` determinism verification | `#![forbid(unsafe_code)]` |

## Clocks and timing

Every chip in the console is clocked as an exact integer divisor of the **21.477272... MHz**
master clock (`6 * NTSC colorburst`):

| Component | Frequency | Master cycles per tick | Notes |
|---|---|---|---|
| Master clock | 21.47727 MHz | 1 | Common base for all subsystems |
| HuC6280 CPU (high speed, `CSH`) | 7.15909 MHz | 3 | Selected by `$D4` |
| HuC6280 CPU (low speed, `CSL`) | 1.78977 MHz | 12 | Power-on/reset default; selected by `$54` |
| HuC6280 internal timer (`TIQ`) | 6.9913 kHz (`7.159 MHz / 1024`) | 3,072 | Fixed master divisor regardless of `CSH`/`CSL` |
| HuC6280 PSG | 3.579545 MHz | 6 | Lazy catch-up on writes and frame end; resampled to 44.1 kHz |
| HuC6260 VCE 5 MHz dot clock | 5.36932 MHz | 4 | 256 px standard visible width (`$0400` bits 1..0 = `00`) |
| HuC6260 VCE 7 MHz dot clock | 7.15909 MHz | 3 | 341 px visible width (`$0400` bits 1..0 = `01`) |
| HuC6260 VCE 10 MHz dot clock | 10.73864 MHz | 2 | 512 px visible width (`$0400` bits 1..0 = `10`/`11`) |
| One scanline | 15.734 kHz | 1,365 | `MASTER_PER_SCANLINE` |
| One frame (262 lines) | 60.054 Hz | 357,630 | VCE `$0400` bit 2 = `0` |
| One frame (263 lines) | 59.826 Hz | 358,995 | VCE `$0400` bit 2 = `1` |
| CD-DA / output PCM | 44,100 Hz | ~487.01 | 75 sectors/s (`588` stereo samples/sector) |
| OKI MSM5205 ADPCM | `32,000 / (16 - freq)` Hz | varies (`2..32 kHz`) | Stepped per 44.1 kHz output sample via fractional phase |

When the optional `CPU overclock` setting (`125%`-`400%`) is enabled, `Console::run_frame`
scales the per-scanline CPU budget proportionally while `Huc6280::scale_master` scales elapsed
cycles back down to 1x master clock for both the internal TIQ timer and `Hardware::frame_master`
(PSG timestamps), keeping music pitch, tempo, and timer rates unchanged.

## 21-bit physical memory map

The HuC6280 maps each 8 KiB logical page (`0x0000`-`0xFFFF`) through `MPR0`-`MPR7` into 256
physical banks (`$00`-`$FF`, 2 MiB total):

| Physical banks | Physical range | Size | Mapped hardware |
|---|---|---|---|
| `$00`-`$3F` | `0x000000`-`0x07FFFF` | 512 KB | Lower HuCard ROM (or banks `$00`-`$1F` built-in System Card 3.0 ROM in CD mode) |
| `$40`-`$43` | `0x080000`-`0x087FFF` | 32 KB | Upper HuCard ROM, Populous 32 KB on-card RAM, or Arcade Card direct data windows (ports 0-3 when enabled) |
| `$44`-`$67` | `0x088000`-`0x0CFFFF` | 288 KB | Upper HuCard ROM (standard mirroring, 384/768 KB, or SF2 switchable bank) |
| `$68`-`$7F` | `0x0D0000`-`0x0FFFFF` | 192 KB | Upper HuCard ROM, or Super CD-ROM2 192 KB RAM (when `super_cd` is enabled) |
| `$80`-`$87` | `0x100000`-`0x10FFFF` | 64 KB | Standard CD-ROM2 64 KB RAM (when CD-ROM2 is attached; open bus `$FF` otherwise) |
| `$88`-`$F6` | `0x110000`-`0x1EDFFF` | - | Unmapped (reads return `$FF`) |
| `$F7` | `0x1EE000`-`0x1EFFFF` | 2 KB | Battery-backed BRAM (first 2 KB active when unlocked via `$1807` bit 7 and enabled; otherwise `$FF`) |
| `$F8`-`$FB` | `0x1F0000`-`0x1F7FFF` | 8 KB / 32 KB | Main Work RAM: 8 KB mirrored 4x on standard PC Engine, or full 32 KB on SuperGrafx |
| `$FC`-`$FE` | `0x1F8000`-`0x1FDFFF` | - | Unmapped (reads return `$FF`) |
| `$FF` | `0x1FE000`-`0x1FFFFF` | 8 KB | Hardware I/O page (`$0000`-`$1FFF` offsets; see below) |

### Hardware I/O page (bank `$FF`)

| Offset in bank `$FF` | Hardware | Notes |
|---|---|---|
| `$0000`-`$03FF` | HuC6270 VDC (or VDC1 / VPC / VDC2 on SuperGrafx) | +1 CPU wait-state stall cycle; SGX repeats every 32 bytes: `$00`-`$07` VDC1, `$08`-`$0F` VPC, `$10`-`$17` VDC2 |
| `$0400`-`$07FF` | HuC6260 VCE | +1 CPU wait-state stall cycle; mirrored every 8 bytes |
| `$0800`-`$0BFF` | HuC6280 PSG (write-only; reads return CPU `io_buffer`) | Mirrored every 16 bytes; catches PSG up to `frame_master` on every write |
| `$0C00`-`$0FFF` | HuC6280 internal timer | Internal to `pce-huc6280`; mirrored every 2 bytes |
| `$1000`-`$13FF` | Joypad / Multitap / region / CD strap port | Updates CPU `io_buffer` on write |
| `$1400`-`$17FF` | HuC6280 IRQ disable (`$1402`) and status/TIQ ack (`$1403`) | Internal to `pce-huc6280`; mirrored every 4 bytes |
| `$1800`-`$18FF` | CD-ROM2 SCSI-1, ADPCM (`$1808`-`$180E`), fader (`$180F`), BRAM unlock (`$1807`), Super CD ID (`$18C1`-`$18C7`) | Reading `$1803` locks BRAM; writing `$1807` bit 7 unlocks BRAM |
| `$1A00`-`$1AFF` | Arcade Card ports (`$1A00`-`$1A3F`), 32-bit shifter (`$1AE0`-`$1AE5`), ID (`$1AFE`-`$1AFF`) | Active only when Arcade Card is enabled |

## Frame and scanline execution order

`Console::run_frame` (`crates/pcemu-core/src/console.rs`) advances one complete NTSC frame
(`262` or `263` scanlines from `Vce::scanlines_per_frame()`):

1. **Frame start:** Snapshot controller `Input`, clear the PSG stereo output buffer, reset
   `frame_master = 0` and `psg_synced = 0`, and call `Vdc::start_frame()` on VDC #1 (and VDC #2
   on SuperGrafx) to latch `VSW`, `VDS`, `VDW`, `VCR`, `HDS`, and `HDW`.
2. **Per-scanline loop (`scanline` in `0..total_lines`):**
   - **CPU budget (`1,365` master cycles at 1x):** Subtract `cycle_debt` carried over from the
     previous scanline and run the HuC6280 via one of three specialized dispatch paths:
     - `Hardware` (`run_budget`) for HuCards (branch-minimal bank-table fast path).
     - `CdBus` (`run_budget`) for CD-ROM2 with external firmware.
     - `CdBus` (`run_budget_with_trap`) for CD-ROM2 with our built-in System Card 3.0, trapping
       physical stub addresses `<= 0x0200` (`RESET_STUB_PHYS` and 77 `$E000`-`$E0E6` stubs) into
       `syscard::boot_disc` / `syscard::dispatch` at 18 master cycles per trap while running
       native HuC6280 interrupt handlers and game code at full speed.
     - Any instruction overshoot is saved back into `cycle_debt`.
   - **Internal timer & interrupts:** Inside the CPU loop, every instruction advances the 7-bit
     countdown timer and `frame_master`, checking pending interrupts (`NMI` > `TIQ` > `IRQ1` >
     `IRQ2`) with 1-instruction `CLI`/`SEI`/`PLP` delay.
   - **VDC scanline step:** `Vdc::step_scanline` latches horizontal timing, decrements any
     pending 4-scanline SATB DMA completion countdown (`DS`), checks raster counter match (`RCR`
     -> `RR`), fires VBlank (`VD`) and executes VRAM-to-SATB DMA on `scanline == v_end`, updates
     `byr_counter`, and renders background tiles (`forge-planar`) and sprites into a temporary
     `VdcPixel` line buffer.
   - **VPC & VCE pixel composition (when not `--headless`):** On SuperGrafx, `Vpc::mix_pixel`
     combines VDC #1 and VDC #2 using horizontal windows `W1`/`W2` and the active 4-bit region
     priority nibble; `Vce::rgba_lut` then converts 9-bit palette indices to RGBA8888 into the
     242 x 512 `staging` buffer.
3. **End of frame:**
   - Flush remaining master cycles into the PSG (`sync_psg()`), apply optional `psg_volume`
     scaling, and mix CD-DA and OKI MSM5205 ADPCM audio into the 44.1 kHz stereo buffer
     (`CdRom::mix_audio`).
   - Pack active rows from `staging` into `framebuffer` (`out_w` x `out_h`, padding narrower rows
     with VCE overscan color `lut[256]`).

## Subsystem interaction matrix

| Pair | Interface | Who holds up whom / Ordering rule |
|---|---|---|
| HuC6280 <-> HuCard / Work RAM / CD RAM / Super CD RAM | 21-bit `MPR0`-`MPR7` physical bus (`Hardware` / `CdBus`) | Zero wait states; ROM reads use precomputed 8 KB `bank_bases` offsets |
| HuC6280 <-> HuC6270 VDC & HuC6260 VCE | Bank `$FF` `$0000`-`$07FF`, plus `ST0`/`ST1`/`ST2` bypassing MPR | +1 CPU wait-state stall cycle per access (`stall_cycles`); VDC asserts `IRQ1`; `VPC $0E` routes `ST0`-`ST2` on SuperGrafx |
| HuC6280 <-> HuC6280 PSG | Bank `$FF` `$0800`-`$0BFF` (write-only; reads return CPU `io_buffer`) | PSG runs lazily: catches up to exact `frame_master` before every register write and at frame end |
| HuC6280 <-> Timer & IRQ controller | Internal to `pce-huc6280` (`$0C00`-`$0FFF`, `$1400`-`$17FF`) | Timer runs off 21.48 MHz / 3,072 regardless of CPU speed and asserts `TIQ` (highest maskable priority) |
| HuC6280 <-> Joypad / Multitap | Bank `$FF` `$1000`-`$13FF` | `SEL`/`CLR` transitions step Multitap port (`0..=4`) and Avenue Pad 6 phase synchronously on write |
| HuC6280 <-> CD-ROM2 / ADPCM / BRAM | Bank `$FF` `$1800`-`$18FF`, bank `$F7` | SCSI `DATA_READY`/`DATA_DONE` and ADPCM `HALF`/`END` assert `IRQ2`; `$1807` bit 7 unlocks BRAM, `$1803` read locks BRAM; `$1808` auto-handshakes SCSI `DATA_IN` for `TIN`/`TIA` bursts |
| HuC6280 <-> Arcade Card | Bank `$FF` `$1A00`-`$1AFF` and banks `$40`-`$43` | Reading/writing `$40`-`$43` or `$1Ax0`/`$1Ax1` accesses 2 MB DRAM and applies port auto-increment immediately |
| HuC6280 <-> Built-in System Card | Physical banks `$00`-`$1F` (`MPR7` `$E000`-`$FFFF`) | Trapped stubs at `phys <= 0x0200` call Rust handlers in `syscard.rs`; interrupt handlers (`$E210`-`$E400`) and `EX_VSYNC` (`$E300`) execute as native HuC6280 code |
| VDC #1 & #2 <-> VPC <-> VCE | Per-scanline `VdcPixel` buffers | Both VDCs render into 512-pixel line buffers; VPC selects winning index per horizontal pixel before VCE GRB333 LUT lookup |

## What runs late and why nothing can observe it

- **PSG audio generation:** The PSG is write-only on the HuC6280 bus (`$0800`-`$0BFF` reads return
  the CPU's `io_buffer`, never PSG state) and raises no interrupts. Catching it up only on PSG
  writes and at frame end produces sample-identical 44.1 kHz output while avoiding per-instruction
  audio stepping.
- **4-byte instruction prefetch (`Ahead`):** When `PC` resides in pure memory (ROM, Work RAM, or
  CD RAM with at least 4 bytes left in the 8 KB bank), `Huc6280::run_budget` fetches up to 4 bytes
  directly without re-translating `MPR` on every operand byte.
- **Pure-memory wait-loop skipping:** Inside `run_budget`, if a backward branch repeats the exact
  same CPU registers, MPRs, and flags with `stirred == false` (no writes, no I/O reads, no
  non-pure bus reads, no pending enabled IRQs), the CPU fast-forwards remaining whole loop
  iterations up to the scanline budget or next timer underflow, preserving exact cycle counts and
  interrupt timing.
- **CD-DA and ADPCM mixing:** Mixed once at frame end into the frame's stereo PCM buffer,
  updating `$1805`/`$1806` CD-DA peak amplitudes and ADPCM half-full/end flags deterministically.

## Savestates

All console state is plain data serialized under a single `PCE0` (v1) `forge-state` envelope
nesting `H628` (`TIMR`), `CARD`, `BRAM`, `VCE0`, `VDC0` (twice on SuperGrafx plus `VPC0`),
`PSG0`, `JOY0`, `CDRM` (`ADPC`), and `ARCD`. See [Savestates](savestates.md) for the exact
section table, validation rules, and limitations.
