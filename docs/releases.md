# Releases

Versioned release notes for pcemu. Live per-game test results are maintained separately in the
[compatibility database](https://emuforge.org/emulators/pcemu/compatibility/).

## 0.1.2

Major built-in Super System Card 3.0 upgrades (`GRP_BIOS`, `PSG_BIOS`/`PSG_DRIVE` MML sequencer,
full JIS X 0208 bitmap font, >64 KB `AD_CPLAY` streaming, VBlank-paced `CD_READ`, `PCE0` v3
savestates), VDC/VCE/ADPCM/CD-ROM2 accuracy fixes, and shared `forge` platform upgrades.

### Built-in Super System Card 3.0 and CD-ROM2

- **`GRP_BIOS` (`$E0DB`) 2D graphics subsystem:** Added built-in 2D bitmap, vector, and
  Shift-JIS/ASCII font rendering (`GR_INIT` through `GR_PUTC`) over row-major 8x8 planar VRAM,
  serialized in `GRPB` v1 inside `PCE0` v3 savestates (older `PCE0` v1/v2 states remain loadable).
- **`PSG_BIOS` / `PSG_DRIVE` MML music and SFX sequencer:** Implemented the built-in System Card
  3.0 MML driver (`PSGD` v1 savestate section) so CD titles driven by the System Card PSG
  sequencer play music and sound effects.
- **Full JIS X 0208 bitmap font for `EX_GETFNT`:** Added a complete open-source 12x12 and 16x16
  JIS X 0208 bitmap font for Shift-JIS and kanji text rendering.
- **Continuous >64 KB `AD_CPLAY` streaming and VBlank-paced `CD_READ`:** Supported >64 KB ADPCM
  streaming with 24-bit sector counts and ring-buffer refilling in both audio and headless modes
  (`CDRM` v2 savestates, backward-compatible with v1), paced built-in `CD_READ` across VBlank
  frames according to the configured CD speed, exposed post-dispatch IRQ1/TIQ bodies for safe
  chaining, and added VSync and VBlank color-command helpers.
- **System Card call and math fixes:** Fixed `EX_VSYNC`, `EX_SATCLR`, `EX_SCRMOD` (including
  fallback behavior), `EX_SPRPUT`, `EX_HMOD`, `EX_SCRSIZ`, `EX_COLORCMD`, `EX_DOTMOD`, `EX_SETDMA`,
  `AD_READ`, `AD_PLAY`, `AD_STAT`, `CD_STAT`, `CD_PCMRD`, `CD_FADE`, `MA_SIN`/`MA_COS`/`MA_ATN`,
  IRQ1 joypad masking, and CD/math return flags.

### Core hardware fixes

- **VDC, VCE, ADPCM, and SubQ accuracy:** Isolated the VDC `VWR` low-byte latch from other
  register writes, fixed the ADPCM 2-byte read pipeline (`ADPC` v2, backward-compatible with v1)
  and auto-stop control bits, fixed SubQ relative MSF reporting, fixed VCE composite palette
  writes, and advanced CD-ROM2 audio in headless mode while wrapping scanlines cleanly in
  `step_instruction`.

### Platform and ecosystem (`forge` `33bd5a5`)

- **Shared mini-frontend pause menu:** Standalone builds use `forge-app`'s shared in-game pause
  menu with 16 languages matching the OS locale automatically, DPI-aware landscape and portrait
  layouts, savestate slot cards with thumbnails, and mouse, keyboard, gamepad, and touch
  navigation.
- **Cross-platform savestates (`forge-state` / `EMUFORG`):** Updated shared savestate packaging for
  interoperability across standalone builds, the [emuforge frontend](https://emuforge.org/frontend/),
  [emuserver](https://emuforge.org/server/), and [wasmemu](https://emuforge.org/web/).
- **Android ADPF performance hints:** Reports frame timing to Android's Performance Hint Manager
  for steadier frame pacing on mobile devices.
- **WebAssembly and `wasmemu`:** Uses `forge`'s shared `emuforge-worker.mjs` runtime with a 180 ms
  audio latency cap and `wasmemu-ui.wasm` overlay, with automatic `stable` and `nightly` channel
  publishing to `wasmemu.emuforge.org`.
- **Verification and documentation:** Added binary smoke checks (`bins`) to `tools/check.sh` and
  updated repository documentation for the full emuforge ecosystem (`emuforge` frontend,
  `emuserver` with on-demand CD-ROM2 disc streaming, and `wasmemu`).

## 0.1.1

The same emulation as 0.1.0, with the newer shared app and core interface from `forge`.

- **Discs from a server:** in a browser, a disc is read as it is needed and not downloaded first.
- **Smaller downloads:** the Linux programs, libraries and AppImages have no debug information. CI keeps
  it apart, for reading crash reports.
- **Every button has a default key,** also one that a gamepad does not have.
- **For front ends:** core interface 0.3. A page is told the exact shape of the picture, so a game in a
  browser looks as it does in the app.
- **The app** looks at gamepads less often while there is none, which uses less of the processor.

## 0.1.0 - Alpha baseline

First standardized 0.1.0 alpha baseline release of pcemu. pcemu is early software written from
scratch in pure Rust under MPL-2.0 covering the PC Engine / TurboGrafx-16, SuperGrafx, CD-ROM2,
Super CD-ROM2, and Arcade Card, with our own built-in Super System Card 3.0 replacement so no
proprietary BIOS file is needed.

### Supported consoles and formats

- **Consoles:** PC Engine (Japan), TurboGrafx-16 (USA), SuperGrafx, CD-ROM2, Super CD-ROM2, and
  Arcade Card Pro / Duo.
- **HuCard formats:** `.pce` and `.sgx` (directly or in `.zip`), with automatic 512-byte copier
  header stripping, US bit-swap detection, 384 KB and 768 KB dual-chip mirroring, Populous 32 KB
  on-card RAM, 2.5 MB Street Fighter II' bank mapper, and 2 KB `"HUBM"` BRAM.
- **Disc formats:** `.cue`/`.bin` and `.chd` (directly or in `.zip`), booted directly via our
  built-in Super System Card 3.0 replacement.

### Published platforms and packaging

Built and attested by CI (see [Releasing](releasing.md) for exact filenames and verification):

- **Linux (`x86_64` and `aarch64`, glibc 2.28+ and Alpine musl):** standalone `.AppImage` and
  `.tar.gz`, `pcemu-lab` tarball, and libretro/`forge-c` core zip.
- **macOS (`universal` arm64 + x86-64, macOS 12+):** `pcemu.app` zip and universal
  libretro/`forge-c` core zip.
- **iOS (`arm64`):** unsigned/ad-hoc `.ipa` for sideloading and `pcemu_core.framework`
  (`forge-c`) zip.
- **Windows (`x86_64`):** portable `.zip` with static MSVC CRT and standalone libretro/`forge-c`
  core zip.
- **Android (`arm64`):** signed `.apk` and libretro/`forge-c` core zip.
- **WebAssembly (`wasm32`):** zero-import browser Wasm bundle (`pcemu.wasm`, metadata JSON, and
  JS/TS bindings).

### Implemented hardware, built-in System Card, and features

- **HuC6280 CPU (`crates/pce-huc6280`):** full 256-opcode ISA verified against
  `SingleStepTests/huc6280`, 8-bank MPR MMU, dual 7.16 / 1.79 MHz speeds, internal 7-bit timer,
  IRQ2/IRQ1/TIQ/NMI priority with 1-instruction `CLI`/`SEI`/`PLP` delay, block transfers, and
  `ST0`/`ST1`/`ST2` direct VDC writes.
- **Video and audio (`crates/pcemu-core`):** single and dual HuC6270 VDCs, HuC6260 VCE (512-color
  GRB333 palette, 5.37 / 7.16 / 10.74 MHz dot clocks, 262/263 lines), SuperGrafx HuC6202 VPC
  priority windows, and 6-channel wavetable PSG (DDA, LFSR noise, LFO, HuC6280/HuC6280A option).
- **CD-ROM2, ADPCM, Arcade Card, and System Card 3.0 replacement:** SCSI-1 over `forge-disc`,
  64 KB CD RAM + 192 KB Super CD RAM, CD-DA playback, OKI MSM5205 ADPCM with 64 KB RAM, 2 MB
  Arcade Card with 4 auto-incrementing ports and 32-bit shifter, plus our built-in Super System
  Card 3.0 replacement (77-entry `$E000`-`$E0E6` jump table, native interrupt dispatch, Sector 1
  IPL splash loader, `"HUBM"` BRAM filesystem, and original 16x16 / 12x12 `EX_GETFNT` font).
- **App, front ends, and extras:** `forge-app` standalone menu with ten savestate slots and
  thumbnails, fast forward, 2-button / 6-button Avenue Pad 6 / 5-player Multitap controllers,
  dual-exported libretro + `forge-c` v0.2 core with controller assets, and default-built extras
  (off by default): deterministic TurboPad I/II autofire, RGB/Composite palette, overscan crop,
  Hi-res / NTSC blend filter, sprite-limit removal, CD-DA/ADPCM/PSG mix volumes, and HuC6280 CPU
  overclock (`125%`-`400%`) keeping PSG and TIQ timer locked to 1x master clock.

### Known limitations

- Built-in `PSG_BIOS` / `PSG_DRIVE` implements timer, bank/table pointers, and status queries,
  but does not yet synthesize MML music driven solely by the System Card's built-in sequencer.
- Built-in `CD_READ` currently completes immediately rather than pacing across multiple frames,
  and continuous >64 KB `AD_CPLAY` streaming is not implemented yet.
- PC Engine Mouse protocol is not implemented in the core yet (port selector is present in menu).
- Per-cycle VDC/CPU bus contention and mid-scanline dot-level effects are simplified to scanline
  granularity; hardware edge cases have not yet been measured directly on real silicon.
- Standalone rewind buffer is not yet implemented in `forge-app`.

### Links

- [Using pcemu](using.md) | [Status](status.md) | [Features](features.md) |
  [Architecture](architecture.md) | [Savestates](savestates.md) | [Releasing](releasing.md) |
  [Attribution](../ATTRIBUTION.md)
- [Compatibility database](https://emuforge.org/emulators/pcemu/compatibility/)

## 0.0.1

Early pre-baseline tag exporting the `forge-c` v0.2 ABI alongside libretro (`retro_*` and
`emuforge_*`), embedded PC Engine controller SVG/layout assets, and lab-matching HuCard and disc
identification, following expanded player settings, default-built extras, CPU overclock with 1x
PSG/TIQ lock, Windows x86-64 support, and HuCard/CD-ROM2 execution-path optimizations.
