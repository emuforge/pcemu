# Status

What works today, and what does not. `ROADMAP.md` says what comes next.

## What works

- **HuC6280 CPU (`pce-huc6280`):** Full 256-opcode ISA, 8-bank MPR MMU, internal
  7-bit timer, IRQ2/IRQ1/TIQ/NMI controller with 1-instruction `CLI`/`SEI`/`PLP`
  delay, block transfers, and `ST0`/`ST1`/`ST2` direct VDC writes. Verified
  against `SingleStepTests/huc6280`.
- **HuCard & SuperGrafx hardware (`pcemu-core`):** HuC6270 VDC (single and dual),
  HuC6260 VCE, HuC6202 VPC priority window compositing, 6-channel wavetable PSG
  with DDA/noise/LFO, 2-button / 6-button Avenue Pad 6 / 5-player Multitap
  controllers, 2 KB BRAM, copier header stripping, US bit-swap detection,
  384 KB / 768 KB mirroring, Populous 32 KB RAM, and the 2.5 MB Street Fighter II'
  mapper.
- **CD-ROM², Super CD-ROM², and Arcade Card:** SCSI-1 controller over `forge-disc`
  (`CUE`/`BIN`, `CHD`, `ZIP`), 64 KB CD RAM + 192 KB Super CD RAM, CD-DA audio,
  OKI MSM5205 ADPCM with 64 KB RAM, and Arcade Card 2 MB DRAM with 4
  auto-incrementing ports and 32-bit shift register.
- **Built-in System Card 3.0 replacement:** Boots CD-ROM², Super CD-ROM², and
  Arcade Card discs directly with no proprietary BIOS file required.
- **Apps & determinism:** Standalone desktop app (`pcemu`), libretro core
  (`pcemu-libretro`), WebAssembly module (`pcemu-wasm`), compatibility lab
  (`pcemu-lab`), developer runner (`pcemu-dev`), versioned savestates
  (`forge-state`), and verified `pcemu-lab steady` determinism on both HuCards
  and CD-ROM² discs.

## Known gaps

- **System Card 3.0 built-in PSG sequencer (`PSG_BIOS` / `PSG_DRIVE`):** The
  120 Hz TIQ timer, bank/table pointers, and status queries are implemented so
  games using `PSG_BIOS` run cleanly, but the built-in MML playback synthesis
  engine is not implemented yet (games with their own PSG drivers or CD-DA /
  ADPCM audio play sound normally).
- **CD-ROM² `CD_READ` multi-frame latency timing:** Built-in `CD_READ` currently
  completes immediately rather than pacing across frames; a small number of
  titles whose custom `IRQ1` handlers expect VBlank ticks during initial disc
  loads depend on paced transfers.
- **PC Engine Mouse:** Planned.
- **Real silicon measurements:** The owner does not currently have a flash cart
  or hardware debug interface for their PC Engine, so edge-case timing has not
  yet been measured directly on real hardware.

## Commandments not kept yet

[What every core has to have](https://github.com/emuforge/harness/blob/main/guides/commandments.md),
and what is missing here. Take a row out when a test shows that it is kept.

| | Missing |
|---|---|
| 10 | Full automated compatibility sweep and published database in `pcemu-compatibility` (pending repository launch) |
