# Status

What pcemu implements today, what remains against the emuforge commandments, and where the known
gaps and guesses are. See [ROADMAP.md](../ROADMAP.md) for upcoming milestones. Live per-game test
results are published in the
[compatibility database](https://emuforge.org/emulators/pcemu/compatibility/), never in these
pages.

**pcemu is early software.** Core PC Engine / TurboGrafx-16, SuperGrafx, CD-ROM2, Super CD-ROM2,
Arcade Card, and built-in Super System Card 3.0 functionality (including JIS X 0208 `EX_GETFNT`
fonts, `PSG_BIOS`/`PSG_DRIVE` MML music/SFX sequencer, `GRP_BIOS` 2D bitmap/font graphics,
continuous >64 KB `AD_CPLAY` streaming, and VBlank-paced `CD_READ` timing) are implemented from
scratch in Rust, while real-hardware timing measurements and dot-level VDC granularity remain in
progress.

## The console

| Subsystem | Status |
|---|---|
| HuC6280 CPU (`crates/pce-huc6280`) | Full 256-opcode ISA, 8-bank MPR MMU, dual 7.16 / 1.79 MHz speeds, internal 7-bit timer, IRQ2/IRQ1/TIQ/NMI priority with 1-instruction `CLI`/`SEI`/`PLP` delay, block transfers, and `ST0`/`ST1`/`ST2` direct VDC writes. Verified against `SingleStepTests/huc6280`. |
| HuC6270 VDC, HuC6260 VCE, HuC6202 VPC (`crates/pcemu-core`) | Single and dual VDCs (64 KB VRAM, 64 sprites, BG planes, VRAM/SATB DMA, RCR/VBlank/CR/OR/DS/DV IRQs), VCE (512-color GRB333 palette, 5.37 / 7.16 / 10.74 MHz dot clocks, 262/263 lines, grayscale mode), and SuperGrafx VPC priority windows and `ST0`-`ST2` routing. |
| HuC6280 6-channel PSG (`crates/pcemu-core/src/psg.rs`) | 32x5-bit wavetable, DDA, 18-bit LFSR noise (channels 4-5), LFO modulation (channel 1 -> 0), 1.5 dB attenuation table, HuC6280 / HuC6280A option, lazy catch-up to 44.1 kHz stereo PCM with DC blocker. |
| HuCards and BRAM (`crates/pcemu-core/src/hucard.rs`) | `.pce` / `.sgx` / `.zip`, automatic 512-byte copier header stripping, US bit-swap detection, 384 KB and 768 KB dual-chip mirroring, Populous 32 KB RAM, 2.5 MB Street Fighter II' bank mapper, and 2 KB `"HUBM"` BRAM (`$F7`). |
| Controllers (`crates/pcemu-core/src/input.rs`) | 2-button pad, 6-button Avenue Pad 6, 5-player Multitap, and region/CD strapping on `$1000`. PC Engine Mouse protocol is not implemented yet. |
| CD-ROM2, Super CD-ROM2, ADPCM, Arcade Card (`cdrom.rs`, `adpcm.rs`, `arcade.rs`) | SCSI-1 controller over `forge-disc` (`.cue`/`.bin`, `.chd`, `.zip`), 64 KB CD RAM, 192 KB Super CD RAM, CD-DA audio playback and peak meters, OKI MSM5205 ADPCM with 64 KB RAM and SCSI DMA, and 2 MB Arcade Card with 4 auto-incrementing ports and 32-bit shifter. |
| Built-in Super System Card 3.0 replacement (`syscard.rs`, `font.rs`, `psg_driver.rs`, `grp_bios.rs`) | Boots CD-ROM2, Super CD-ROM2, and Arcade Card discs with no external BIOS: 77-entry `$E000`-`$E0E6` jump table, native interrupt dispatchers, Sector 1 IPL splash loader, `"HUBM"` BRAM filesystem, 16x16 / 12x12 JIS X 0208 `EX_GETFNT` font renderer, `PSG_BIOS`/`PSG_DRIVE` MML sequencer, `GRP_BIOS` 2D bitmap/font subsystem, continuous >64 KB `AD_CPLAY` streaming, and VBlank-paced `CD_READ` ([System Card replacement](hw/system-card.md)). |
| Savestates | Full-machine nested `forge-state` sections (`PCE0`) across PC Engine, SuperGrafx, CD-ROM2, and Arcade Card ([Savestates](savestates.md)). |

## The app

| Target / Tool | Status |
|---|---|
| Standalone app (`apps/pcemu`) | Runs on Linux (x86-64/arm64, glibc and musl), macOS (universal), iOS (arm64), Windows (x86-64), and Android (arm64) via `forge-app`. Supports `forge-app`'s shared 16-language mini-frontend pause menu, 21 settings, controls, ten savestate slots with thumbnails, fast forward, BRAM saves, `--core`, `--control`, and default-built extras (TurboPad I/II autofire, RGB/Composite palette, overscan, Hi-res/NTSC blend, CPU overclock with 1x PSG/TIQ lock, sprite-limit removal, CD-DA/ADPCM/PSG mix volumes). |
| Libretro + `forge-c` core (`apps/pcemu-libretro`) | Dual-exports libretro (`retro_*`) and `forge-c` v0.2 (`emuforge_*`) with embedded controller assets and HuCard/disc identification; published for Linux, macOS, Windows, Android, and iOS (`pcemu_core.framework`). |
| WebAssembly core (`apps/pcemu-wasm`) | Zero-import browser Wasm build supporting `.pce`, `.sgx`, `.chd`, and `.zip`. |
| Developer tool (`apps/pcemu-dev`) | Headless `run`, `verify`, `core`, `reload`, `shot`, `wav`, and `info` commands, plus dev-only `--features firmware` (`compare`, `boundary`, `romreads`). |
| Compatibility lab (`apps/pcemu-lab`) | Built on `forge-sweep` with retail `games.tsv` and `steady` determinism verification. |

## Commandments not kept yet

Against [the ten commandments](https://github.com/emuforge/harness/blob/main/guides/commandments.md):

| Commandment | What remains |
|---|---|
| 1, 2 (Single binary packaging) | Standalone, `--core`, and `--control` are in one binary, and `apps/pcemu-libretro` dual-exports libretro and `forge-c` v0.2, but desktop packages still ship the dynamic library beside the executable rather than as a single file. |
| 5 (Rewind) | Fast forward is implemented in `forge-app`; an interactive rewind buffer in the standalone app is not yet implemented. |
| 8 (Standard speed benchmark) | Automated cross-emulator benchmark standard is not yet finalized in `forge`. |
| 10 (Published compatibility database) | Initial automated sweep publication to `pcemu-compatibility` and `emuforge.org` is pending repository launch. |

## Known gaps and guesses

- **CD-ROM2 seek/transfer model:** Built-in `CD_READ` paces across VBlank frames scaled by
  `speed_multiplier` (or yields 1 VBlank in Fast mode), while raw SCSI `READ(6)` and `CD_SEEK`
  still complete without exact rotational/seek latency curves.
- **Scanline-level VDC granularity:** Video rendering and CPU budgets step scanline-by-scanline
  (1,365 master cycles) rather than dot-by-dot; mid-scanline horizontal scroll or palette splits
  within a single scanline, exact VDC/CPU bus slot contention, and VRAM-to-VRAM DMA cycle duration
  are simplified (VDC/VCE accesses currently add a flat +1 CPU stall cycle, and VRAM-to-VRAM DMA
  executes immediately).
- **Audio fader (`$180F`) and Composite palette matrix:** The `$180F` CD-ROM2 audio fader register
  is stored and readable/writable, but progressive fade attenuation curves are not applied to
  CD-DA/ADPCM samples yet. The optional Composite palette uses an analytical NTSC YUV matrix
  approximation rather than a hardware-captured LUT.
- **PC Engine Mouse:** Exposed in the Controls port menu, but mouse hardware protocol is not yet
  wired in `pcemu-core`.
- **Real-silicon verification:** Edge-case timings have not yet been measured directly on a
  physical PC Engine console (no flash cart / hardware debug interface available yet).
