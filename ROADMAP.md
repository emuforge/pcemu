# Roadmap

Planned milestones for pcemu, from initial bring-up to full PC Engine /
TurboGrafx-16, SuperGrafx, and CD-ROM² / Super CD-ROM² / Arcade Card support.

## Completed

1. **HuC6280 CPU (`pce-huc6280`):** Full 256-opcode ISA, MPR MMU, timer, IRQ
   controller, block transfers, and `ST0`/`ST1`/`ST2` verified against
   `SingleStepTests/huc6280`.
2. **HuCard & SuperGrafx core (`pcemu-core`):** HuC6270 VDC (single and dual),
   HuC6260 VCE, HuC6202 VPC, 6-channel PSG, 2-button / 6-button / Multitap
   controllers, 2 KB BRAM, copier header / US bit-swap detection, SF2' 2.5 MB
   mapper, and Populous 32 KB RAM.
3. **Apps, wrappers, and lab (`apps/*`):** Standalone app (`pcemu`), libretro
   (`pcemu-libretro`), WebAssembly (`pcemu-wasm`), compatibility lab
   (`pcemu-lab` with retail `games.tsv` and `steady` determinism), and developer
   runner (`pcemu-dev` including `forge-firmware` boundary comparison).
4. **CD-ROM² / Super CD-ROM² / Arcade Card & System Card 3.0 replacement:**
   SCSI-1 over `forge-disc` (`CUE`/`BIN`, `CHD`, `ZIP`), CD-DA, OKI MSM5205
   ADPCM, 64 KB + 192 KB + 2 MB Arcade Card RAM, and our open-source built-in
   Super System Card 3.0 replacement (77-entry `$E000–$E0E6` jump table,
   `$FFF4`/`$FFF5` RAM base constants, `$20F5` VSync/HSync interrupt dispatch,
   Sector 1 IPL splash loader, full `"HUBM"` 2 KB BRAM filesystem, and original
   16×16 / 12×12 `EX_GETFNT` font rendering).

## Next

5. **Full compatibility sweep:** Publish the initial HuCard, SuperGrafx, and
   CD-ROM² compatibility database to `pcemu-compatibility` and emuforge.org.
6. **System Card 3.0 audio & timing:** Built-in `PSG_BIOS` MML sequencer
   synthesis, continuous >64 KB `AD_CPLAY` streaming, and paced multi-frame
   `CD_READ` timing for custom `IRQ1` loaders.
7. **Accuracy & peripherals:** Per-cycle VDC/CPU bus wait states, fine-grained
   mid-scanline RCR/scroll effects, PC Engine Mouse support, and real-hardware
   verification once a flash cart / debug interface is available.
8. **Performance:** Profile and optimize hot scanline/CPU paths using `pcemu-dev`
   and TAS movie playback while preserving bit-identical output.
