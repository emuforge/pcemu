# Attribution

**pcemu is our own implementation, written from public documentation, tests, and
boundary observations**, under MPL-2.0 (`COPYING`). It is not called a clean room:
AI agents wrote it with a person, and what they learned in their training cannot
be ruled out. It is not ported from any other PC Engine / TurboGrafx-16 emulator's
source code. The way it is made is in
[the harness](https://github.com/emuforge/harness/blob/main/guides/from-scratch.md),
and [How it was made](docs/how-it-was-made.md) records the decisions and steps.

It rests on the research of many people. They have no part in pcemu: please report
its problems here, and not to them.

## Sources used (facts only)

- **Charles MacDonald**, *PC Engine Technical Documentation* (`pcetech.txt` /
  `cgtech.txt`): HuC6280 memory map, HuC6270 VDC registers and DMA, HuC6260 VCE
  palette and dot clocks, HuC6202 VPC priority windows, PSG registers, and
  controller port multiplexing (facts only).
- **Archaic Pixels / PCEdev community documentation**, **HuC / MagicKit**, and
  publicly documented HuC6280 / HuC6270 / HuC6260 / CD-ROM² hardware descriptions:
  instruction set, MPR bank mapping, VDC sprite/BG layout, SCSI-1 CD-ROM² port
  map, OKI MSM5205 ADPCM datasheet, Arcade Card memory window registers, and
  System Card `$E000` jump table specifications (facts only).
- **OKI Semiconductor**, *MSM5205 ADPCM Speech Synthesis LSI* data sheet: 4-bit
  ADPCM step-size table and differential decoding algorithm.
- **System Card BIOS replacement:** Written in Rust/assembly source from public
  System Card API documentation, observed game calls, and boundary watching of a
  developer's own Super System Card 3.0 dump via `pcemu-dev --features firmware`
  and `forge-firmware` (`docs/hw/system-card.md`). Never disassembled; none of
  the original ROM's bytes are in this repository. Only known-good SHA-1 hashes
  of System Card dumps are kept as facts for `pcemu-dev`.
- **VL Gothic font (`VL-Gothic-Regular.ttf`):** Used by `tools/gen-font.py` to
  generate the open-source 12x12 and 16x16 Shift-JIS / JIS X 0208 bitmap font
  table (`crates/pcemu-core/src/font_jis.bin`) for System Card `EX_GETFNT`
  (`$E060`). Copyright 1990-2003 Wada Laboratory, the University of Tokyo;
  2003-2004 Electronic Font Open Laboratory (`/efont/`); 2003-2014 M+ FONTS
  PROJECT; 2006-2014 Daisuke SUZUKI and Project Vine (BSD-3-Clause, M+Font, and
  SazanamiFont licenses).

## What was not used

- The source code of Mednafen, ares, Mesen2, Geargrafx, jgenesis, BizHawk/PCEHawk,
  Ootake, Hu-Go!, or any other PC Engine / TurboGrafx-16 / HuC6280 emulator, in
  any language or form (including HDL/FPGA cores).
- Confidential or leaked console-maker manuals or SDKs.
- Any disassembly, listing, or bytes of NEC/Hudson's System Card BIOS ROMs.

## Test suites and tools

| What | By | License | Used for |
|---|---|---|---|
| [SingleStepTests/huc6280](https://github.com/SingleStepTests/huc6280) | the SingleStepTests project (generated with Mesen) | MIT | HuC6280 CPU opcode and bus-cycle tests, read from outside this repository |
| [forge](https://github.com/emuforge/forge) | emuforge contributors | MPL-2.0 | App shell, menu, savestates, disc reader (`forge-disc`), planar decoder (`forge-planar`), firmware watcher (`forge-firmware`), lab (`forge-sweep`), libretro, and WebAssembly adapters |
| **No-Intro** (<https://no-intro.org>) and **Redump** (<http://redump.org>) | No-Intro and Redump contributors | names only | Release names in `apps/pcemu-lab/games.tsv`; hashes are computed from a person's own files |

- **The `pulseaudio` crate** by Colin Marc (MIT) is used via `forge` for Linux sound.
- **The gamepad mappings** in `gilrs` come from the SDL game controller database.
- This software is based in part on the work of the Independent JPEG Group (through
  the `jpeg-encoder` crate, which writes screenshots).
