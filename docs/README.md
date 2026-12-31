# pcemu

pcemu is a PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM2 / Super CD-ROM2 / Arcade Card
emulator core written from scratch in pure Rust under MPL-2.0, part of
[emuforge](https://emuforge.org). It includes our own open-source Super System Card 3.0
replacement so optical disc games run directly without any proprietary BIOS file.

These pages are built from the `docs/` folder of
[the repository](https://github.com/emuforge/pcemu) at `main`. Per-game test results live in the
[compatibility database](https://emuforge.org/emulators/pcemu/compatibility/), never in these
pages.

## Ecosystem

pcemu runs standalone and across the broader [emuforge](https://emuforge.org) ecosystem:

- **Standalone app:** uses `forge-app`'s shared mini-frontend in-game pause menu with 16 languages
  matching the OS locale automatically, DPI-aware landscape and portrait layouts, savestate slot
  cards with thumbnails, and mouse, keyboard, gamepad, and touch navigation.
- **[emuforge frontend](https://emuforge.org/frontend/):** one multi-system app for Linux, macOS,
  Windows, Android, and iOS that downloads SHA-256-verified `forge-c` cores on demand and shares
  BRAM saves and savestates with standalone builds.
- **[emuserver](https://emuforge.org/server/):** self-hosted personal game library server with
  in-browser play, server streaming, on-demand disc streaming for CD-ROM2 images, cross-device save
  and savestate sync, and pairing with the emuforge app.
- **[wasmemu](https://emuforge.org/web/):** embeddable WebAssembly player (`<emuforge-player>`
  and `wasmemu-pack`) serving pcemu's `stable` and `nightly` browser cores at `wasmemu.emuforge.org`
  using `forge`'s shared `emuforge-worker.mjs` runtime and `wasmemu-ui.wasm` overlay.

## Using and building

- **[Using pcemu](using.md)**: running HuCards and CD discs, controls, menu settings, extras, data
  directory, platform notes, and libretro / `forge-c` usage.
- **[Status](status.md)**: implemented console and CD add-on hardware, apps and front ends,
  commandments remaining, and known gaps and guesses.
- **[Features](features.md)**: emuforge base features, PC Engine / SuperGrafx / CD-ROM2 hardware
  coverage, and optional extras.
- **[Development](development.md)**: building, `tools/check.sh`, SingleStepTests for HuC6280,
  `pcemu-dev`, `pcemu-lab`, boundary firmware watching, and Android/Wasm builds.
- **[Releasing](releasing.md)**: CI workflows, published artifacts for each platform, build
  attestation, and local release builds.
- **[Releases](releases.md)**: versioned release notes and milestone summaries.

## Design

- **[Architecture](architecture.md)**: crates and layers, master clock and subsystem timing,
  scanline execution order, physical memory map, bus fast paths, and lazy catch-up.
- **[Savestates](savestates.md)**: `forge-state` file wrapper, ordered nested section table,
  save/load validation, versioning, and limitations.
- **[Performance](performance.md)**: bit-exact VDC, framebuffer, PSG, and CD-ROM2 optimizations and
  measured core benchmarks.
- **[How it was made](how-it-was-made.md)**: owner decisions, agent work, from-scratch hardware
  implementation, System Card boundary methodology, and caveats.

## Hardware and formats

- **[The hardware](hw/README.md)**: system overview linking [HuC6280 CPU](hw/cpu.md),
  [VDC, VCE, and VPC](hw/video.md), [PSG sound](hw/psg.md), [HuCards and BRAM](hw/hucard.md),
  [Controllers](hw/input.md), [CD-ROM2 and Arcade Card](hw/cdrom.md), and
  [System Card replacement](hw/system-card.md).

pcemu is written from scratch under MPL-2.0. Full credits and source boundaries are in
[Attribution](../ATTRIBUTION.md). No game or proprietary BIOS ROM data is included.
