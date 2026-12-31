# Features

pcemu implements the
[emuforge base](https://github.com/emuforge/harness/blob/main/guides/commandments.md#the-base)
and emulates PC Engine / TurboGrafx-16, SuperGrafx, CD-ROM2, Super CD-ROM2, and Arcade Card
hardware. **State** is *done*, *started*, *planned*, or *not for this console* with the reason.

## The base

| Feature | State |
|---|---|
| Standard wrapping: standalone, `--core`, `--control`, `forge-c` v0.2 C API, libretro, and WebAssembly | started: standalone, `--core`, and `--control` in `apps/pcemu`; dual-exported libretro + `forge-c` v0.2 in `apps/pcemu-libretro` ([Using pcemu](using.md#in-a-libretro-front-end)); zero-import browser core in `apps/pcemu-wasm` |
| Game loading from command line, file picker, and ZIP archives | done (HuCards and `.cue`/`.chd` discs via `forge-app`, `forge-disc`, and `forge-wasm`) |
| Menu overlay: pause, savestates, controls, settings, reset, and quit | done (via `forge-app`) |
| Window and fullscreen, aspect ratio, integer scaling, VSync, FPS counter, screenshots | done (via `forge-app`) |
| Sound and volume | done (44.1 kHz stereo PSG, CD-DA, and ADPCM via `forge-app`) |
| Gamepads on every port, hotplug, and keyboard | done (via `forge-app` / `gilrs`) |
| Standard button mapping with full remapping | done (via `forge-app`, plus embedded PC Engine controller SVG/layout assets in `forge-c`) |
| Console saves (2 KB `"HUBM"` BRAM / Ten no Koe 2) | done (both HuCard BRAM and CD-ROM2 BRAM) |
| Ten savestate slots with thumbnails and `--state` boot | done: nested versioned `forge-state` format ([Savestates](savestates.md)) |
| Persistent settings applied live or on reset | done (see [Settings](using.md#settings)) |
| Fast forward and rewind | started: fast forward (`Tab`) works in standalone; interactive rewind buffer in `forge-app` is planned |
| CD-ROM2 drive speed (`Console (1x)`, `2x`, `4x`, `8x`, `Fast`) | done |
| 3D picture options, widescreen, rumble, host performance profile | not for this console (2D console with fixed NTSC timing and no rumble hardware) |

## The console's hardware

| Hardware | State |
|---|---|
| HuC6280 CPU (65C02 + HuC6280 extensions, MPR MMU, block transfers, timer, IRQ controller) | done |
| HuC6270 VDC (BG tiles, 64 sprites, VRAM/SATB DMA, RCR and VBlank IRQs) | done |
| HuC6260 VCE (512-color GRB333 palette, 5.37 / 7.16 / 10.74 MHz dot clocks, 262/263 lines) | done |
| HuC6280 6-channel wavetable PSG (DDA, LFO, noise, stereo panning, HuC6280/HuC6280A) | done |
| HuCard formats (`.pce`, `.sgx`, `.zip`, optional 512-byte copier header, US bit-swapped ROMs) | done |
| Special HuCards (384 KB, 768 KB, Street Fighter II' 2.5 MB mapper, Populous 32 KB RAM, Ten no Koe 2 BRAM) | done |
| SuperGrafx (dual HuC6270 VDC, HuC6202 VPC priority windows, 32 KB work RAM) | done |
| Controllers: 2-button pad, 6-button Avenue Pad 6, 5-player Multitap | done |
| Controller: PC Engine Mouse | planned (port selector exposed in Controls menu; core protocol planned) |
| CD-ROM2 / Super CD-ROM2 (SCSI-1 over `.cue`/`.bin`/`.chd`/`.zip`, 64 KB + 192 KB RAM, CD-DA, OKI MSM5205 ADPCM) | done |
| Arcade Card Pro / Duo (2 MB DRAM, 4 auto-incrementing ports, 32-bit shift/rotate register) | done |
| Built-in open-source Super System Card 3.0 BIOS replacement | done (boots discs with 77-entry jump table, BRAM filesystem, IPL splash, JIS X 0208 12x12 and 16x16 `EX_GETFNT` bitmap font, `PSG_BIOS`/`PSG_DRIVE` MML music/SFX sequencer, `GRP_BIOS` 2D bitmap/font subsystem, continuous >64 KB `AD_CPLAY` streaming, and VBlank-paced `CD_READ`) |

## Extras

Optional crates and features plugged into `apps/pcemu` while leaving `crates/pcemu-core` pure.
All extras are compiled in by default and **default to off / stock**:

| Extra | Crate / Feature | What it does |
|---|---|---|
| TurboPad I / II autofire | `forge-extra-autofire` (`autofire`) | Deterministic frame-counted rapid-fire (`Slow`, `Medium`, `Fast`) on buttons I and II |
| Composite NTSC palette | `palette` | Switches VCE LUT between linear RGB333 and an NTSC composite YUV color matrix |
| Overscan crop | `forge-extra-overscan` (`overscan`) | Live vertical, horizontal, or combined border cropping |
| Hi-res / NTSC blend | `forge-extra-ntsc` (`ntsc`) | Color Bleed (Dither Blend), Composite, S-Video, and RGB post-processing |
| CPU overclock and sprite-limit removal | `forge-extra-speed` (`speed`) | HuC6280 CPU overclock (`125%` to `400%`) keeping PSG and TIQ timer locked to 1x master clock, plus lifting the 16 sprite-cells-per-scanline cap |
| Audio mix controls | `audio_mix` | Independent CD-DA, ADPCM, and PSG mix volumes (`0%` to `200%`) |
