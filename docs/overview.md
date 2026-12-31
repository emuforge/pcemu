# PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM2 games

pcemu plays PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM2 / Super CD-ROM2 / Arcade Card games
from HuCard images (`.pce`, `.sgx`) and optical disc images (`.cue`/`.bin`, `.chd`), directly or
inside `.zip` archives. **There is no System Card BIOS to supply:** pcemu includes our own
open-source Super System Card 3.0 replacement, so **your own game is the only file it needs.**

It is early. Builds are published for Linux (x86-64 and arm64, glibc and musl), macOS (universal),
iOS (arm64), Windows (x86-64), Android (arm64), and WebAssembly, including standalone apps,
libretro / `forge-c` cores, and a browser Wasm core. [Status](status.md) says what is implemented
and where the known gaps are.

## Where it comes from

pcemu is our own implementation written from scratch in pure Rust under MPL-2.0, from public
hardware documentation, chip data sheets, external CPU test suites, and black-box game and
boundary observations. It is not ported from any other PC Engine / TurboGrafx-16 emulator.

We thank Charles MacDonald (`pcetech.txt` / `cgtech.txt`), the Archaic Pixels / PCEdev and
HuC / MagicKit communities, OKI Semiconductor (MSM5205 data sheet), and the SingleStepTests
project (`SingleStepTests/huc6280`). Full source boundaries and credits are in
[Attribution](../ATTRIBUTION.md) and [How it was made](how-it-was-made.md).

## What we added

- **Pure-Rust PC Engine, SuperGrafx, CD-ROM2, and Arcade Card core.** HuC6280 CPU verified across
  all 256 opcodes against SingleStepTests, single and dual HuC6270 VDCs, HuC6260 VCE, SuperGrafx
  HuC6202 VPC priority windows, 6-channel wavetable PSG, HuCard mappers (including 384 KB, 768 KB,
  Populous 32 KB RAM, and 2.5 MB Street Fighter II'), SCSI-1 CD-ROM2 with CD-DA and OKI MSM5205
  ADPCM, and the 2 MB Arcade Card ([Architecture](architecture.md)).
- **Built-in Super System Card 3.0 replacement.** Boots CD-ROM2, Super CD-ROM2, and Arcade Card
  discs directly with a 77-entry `$E000`-`$E0E6` jump table, native HuC6280 interrupt dispatchers,
  Sector 1 IPL splash loader, `"HUBM"` 2 KB BRAM filesystem, a full JIS X 0208 12x12 and 16x16
  open-source bitmap font for `EX_GETFNT`, `PSG_BIOS`/`PSG_DRIVE` MML music and SFX sequencer,
  `GRP_BIOS` 2D bitmap/vector/font subsystem, continuous >64 KB `AD_CPLAY` ADPCM streaming, and
  VBlank-paced `CD_READ` ([System Card replacement](hw/system-card.md)).
- **Fast deterministic execution.** Instruction prefetch, precomputed 8 KB HuCard bank offset
  tables, dedicated HuCard and CD-ROM2 bus fast paths, pure-memory wait-loop skipping, `planes4`
  VDC tile and sprite rendering, direct-to-framebuffer scanlines, and cached lazy PSG/CD-ROM2 audio
  with versioned `forge-state` savestates ([Savestates](savestates.md)). Across 14 HuCard and
  CD-ROM2 benchmarks on a desktop CPU, the optimized core ran in 0.77 of its earlier time (1.30x
  geomean speedup, zero frame diffs; [Performance](performance.md)).
- **Shared emuforge app, front ends, and default-built extras.** Standalone app on `forge-app`
  with ten savestate slots, fast forward, dual-exported libretro + `forge-c` v0.2 core with
  controller assets, WebAssembly core, and default-built extras (off by default): deterministic
  TurboPad I/II autofire, RGB/Composite VCE palette, overscan cropping, Hi-res / NTSC blend
  filters, sprite-limit removal, CD-DA/ADPCM/PSG audio volume mixing, and HuC6280 CPU overclock
  (`125%` to `400%`) keeping PSG timestamps and the internal TIQ timer locked to 1x master clock
  ([Features](features.md)). Live per-game test results are published in the
  [compatibility database](https://emuforge.org/emulators/pcemu/compatibility/).
