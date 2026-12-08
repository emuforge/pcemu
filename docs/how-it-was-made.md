# How it was made

AI agents wrote pcemu together with a person, in December 2026. It is not a port
of another PC Engine / TurboGrafx-16 emulator: the HuC6280 CPU
(`crates/pce-huc6280`), the HuCard, SuperGrafx, CD-ROM², and Arcade Card core
(`crates/pcemu-core`), our original bitmap font (`crates/pcemu-core/src/font.rs`),
and the built-in Super System Card 3.0 BIOS replacement
(`crates/pcemu-core/src/syscard.rs`) are all written from scratch in Rust under
MPL-2.0. This page is for people who want to do the same for another console, or
who want to check how it was done.

The general rules are in
[the harness](https://github.com/emuforge/harness/blob/main/guides/from-scratch.md),
and the full source list is in [ATTRIBUTION.md](../ATTRIBUTION.md).

## What the person decided, and what agents did

| The person (an owner of emuforge) | Agents |
|---|---|
| Write pcemu from scratch under **MPL-2.0** rather than porting an existing emulator | Surveyed existing emulators, public hardware notes, and test suites; designed and built the workspace crates |
| Cover PC Engine / TurboGrafx-16, SuperGrafx, CD-ROM², Super CD-ROM², and Arcade Card, with retail licensed games in the compatibility lab | Implemented `pce-huc6280`, HuC6270 VDC (single and dual), HuC6260 VCE, HuC6202 VPC, 6-channel PSG, HuCard mappers, SCSI-1 CD-ROM², OKI MSM5205 ADPCM, Arcade Card, and `pcemu-lab` |
| Build our own open-source **Super System Card 3.0** replacement, watching the developer's own System Card dump strictly at the game↔BIOS boundary (`forge-firmware`) and never disassembling or copying bytes from it | Built `pcemu-dev` (`boundary`, `romreads`, `compare`), implemented the 77-entry System Card replacement, original 16×16 / 12×12 glyph generator, and `"HUBM"` BRAM filesystem, and recorded every observed behavior in [System Card replacement](hw/system-card.md) |
| Provided the finished **pcemu** logo SVGs (`pcemu-text.svg`, `pcemu-icon.svg`, `pcemu-mark.svg`) | Installed the SVGs and generated the Linux and Android app icons |
| Playtested games directly on the release binary and chose when to expand BIOS coverage before launching | Ran automated HuCard and CD-ROM² sweeps, fixed boundary gaps across the library, added unit and determinism tests, and wrote the documentation |

The games and System Card dump are the person's own. They stay where they are
and are only read.

## Which sources, and why

| Used | Not used |
|---|---|
| Charles MacDonald's *PC Engine Technical Documentation* (`pcetech.txt` / `cgtech.txt`) for HuC6280, VDC, VCE, VPC, PSG, and controller port facts | The source code or HDL of Mednafen, ares, Mesen2, Geargrafx, jgenesis, BizHawk/PCEHawk, Ootake, Hu-Go!, or any other PC Engine emulator |
| Archaic Pixels / PCEdev / MagicKit public hardware descriptions for HuC6280 instructions, CD-ROM² SCSI-1 ports, Arcade Card windows, and the `$E000` System Card ABI | Confidential or leaked console-maker manuals or SDKs |
| OKI Semiconductor's *MSM5205 ADPCM* data sheet for the 4-bit ADPCM step table and decoder | Any disassembly, listing, internal instruction trace, or raw bytes of NEC/Hudson's System Card BIOS ROMs |
| `SingleStepTests/huc6280` (MIT) as an external test suite for all 256 HuC6280 opcodes and bus cycles | |
| The developer's own Super System Card 3.0 dump, watched strictly at the public API boundary via `pcemu-dev --features firmware` (`forge-firmware`) | |

## How the hardware was built and verified

1. **HuC6280 CPU (`crates/pce-huc6280`):** Built first as a standalone crate
   implementing the full 256-opcode 65C02 + HuC6280 instruction set (MPR bank
   mapping, block transfers `TII`/`TDD`/`TIN`/`TIA`/`TAI`, `ST0`/`ST1`/`ST2`
   direct VDC writes, internal 7-bit timer, and IRQ2/IRQ1/TIQ/NMI priority with
   1-instruction `CLI`/`SEI`/`PLP` delay). Verified against the external
   `SingleStepTests/huc6280` suite covering all 256 opcodes.
2. **HuCard, SuperGrafx, and video/audio core (`crates/pcemu-core`):** Built the
   HuC6270 VDC (with `forge-planar` 4bpp planar decoding, 64 sprites, VRAM/SATB
   DMA, and RCR/VBlank interrupts), HuC6260 VCE (512-color GRB333 palette and
   three dot clocks), HuC6202 VPC priority windows for SuperGrafx, 6-channel
   wavetable PSG with DDA/noise/LFO, 2-button / Avenue Pad 6 / 5-player Multitap
   controllers, and 2 KB BRAM. Real games surfaced subtle hardware rules that
   were locked down with unit tests:
   - Automatic detection of 512-byte copier headers and US bit-swapped HuCards.
   - Upper-half mirroring for 384 KB and 768 KB HuCards, Populous 32 KB RAM, and
     the 2.5 MB *Street Fighter II'* bank mapper.
   - Writing a VDC register high byte must preserve the register's low byte;
     disabled VDC IRQs must not latch status bits.
3. **CD-ROM², ADPCM, and Arcade Card:** Built SCSI-1 disc handling over
   `forge-disc` (`.cue`/`.bin`, `.chd`, `.zip`), 64 KB CD RAM, 192 KB Super CD
   RAM, CD-DA audio playback, OKI MSM5205 ADPCM with 64 KB sample RAM, and the
   2 MB Arcade Card with four auto-incrementing ports and 32-bit shift register.
4. **Apps, wrappers, and determinism:** Wired the core to `forge-app`
   (standalone desktop & Android), `forge-libretro`, `forge-wasm`,
   `forge-sweep` (`pcemu-lab`), and `pcemu-dev`, and verified bit-exact replay
   and savestate roundtrip determinism with `pcemu-lab steady`.

## How the System Card 3.0 replacement was built

PC Engine CD-ROM², Super CD-ROM², and Arcade Card games expect NEC's System Card
ROM in physical banks `$00–$1F` (mapped to `$E000–$FFFF` in `MPR7`) with a
77-entry jump table at `$E000–$E0E6`, pseudo-registers in zero page
(`$20F8–$20FF`), and interrupt vectors and state in `$2200–$22FF`.

Because banks `$00–$1F` provide 256 KB of ROM space and our emulator can trap
jump-table stubs cleanly into Rust while running native HuC6280 interrupt
handlers directly in ROM (`$E210`, `$E2A0`, `$E2C0`, `$E300`, `$E400`), we had
no ROM-size constraint. Instead, accuracy depended on getting every ABI detail
right where games meet the BIOS.

With the developer's own Super System Card 3.0 dump passed to `pcemu-dev`
(`--features firmware`, built on `forge-firmware`), we used three boundary tools
that never display or leak original ROM bytes:

- `pcemu-dev romreads` to see which fixed BIOS addresses games read directly.
- `pcemu-dev boundary` to log public `$E000–$E0FF` calls, arguments, and return
  registers.
- `pcemu-dev compare` to run the same call through both the original System Card
  and our replacement from the exact same machine state and flag any divergence
  in registers, RAM, or VRAM.

That boundary work caught several critical details that public summaries leave
incomplete or ambiguous (documented with per-routine evidence in
[System Card replacement](hw/system-card.md)):

- **`$20F5` (`irq_m`) polarity and bit layout:** Active-HIGH user vector enables
  live at zero-page `$20F5` (not `$220C`), with bit 4 (`$10`) enabling user
  VSync (`$2208`) and **bit 6 (`$40`)** enabling user HSync (`$220A`), proven by
  *Patlabor*, *Shin Megami Tensei*, *Renny Blaster*, and *CAL III*.
- **`$FFF4 = $68` and `$FFF5 = $80`:** Games read `$FFF4` directly for the first
  Super CD-ROM² RAM bank (`$68`) and `$FFF5` for the first CD-ROM² RAM bank
  (`$80`), proven by *Yuu Yuu Hakusho*, *Nemurenu Yoru no Chiisana Ohanashi*,
  *Renny Blaster*, *Ys Book I & II*, and *Startling Odyssey*.
- **Sector 1 IPL boot splash loader:** When Sector 1 byte `+0x0D` has bit 0 set,
  the IPL loads a 512-byte BG palette to `$3800–$39FF` and VCE CRAM, a 1-sector
  BAT to VRAM `$0000`, and tile sectors to the header's VRAM address before
  entering game code (*Ginga Fukei Densetsu Sapphire*, *CAL III*, *Nemurenu
  Yoru*).
- **VBlank palette queue & `EX_COLORCMD` (`$E0E4`):** Built-in `IRQ1` executes
  queued `$221F–$2225` VCE palette transfers on VBlank, and `$E0E4` exposes the
  same transfer directly (*Tengai Makyou*, *PopfulMail*, *Bakuden*).
- **`"HUBM"` BRAM filesystem & original font:** Implemented the full 2 KB BRAM
  linked-record filesystem (`BM_FORMAT`, `BM_FREE`, `BM_READ`, `BM_WRITE`,
  `BM_DELETE`, `BM_FILES`) with checksums and compaction, and wrote an original
  16×16 / 12×12 glyph generator (`crates/pcemu-core/src/font.rs`) for
  `EX_GETFNT` (`$E060`).

## What this approach shows, and what it cannot

- **CPU test coverage:** `SingleStepTests/huc6280` validates all 256 opcodes and
  flat 2 MB memory cycles, but it is generated from Mesen and does not cover
  peripheral wait states or real-silicon bus contention.
- **No direct silicon measurements yet:** The owner does not currently have a
  flash cart or hardware debug interface for their PC Engine console, so
  hardware edge cases have not been measured directly on physical silicon.
- **Unexercised BIOS behavior:** Any System Card routine or side effect not
  exercised by tested games can still differ from NEC's ROM; the built-in
  `PSG_BIOS` MML synthesizer and multi-frame `CD_READ` pacing remain open work.
- **Automated sweeps vs. playtesting:** Automated lab runs check boot, picture,
  responsiveness, determinism, and savestate reload; calling a game playable
  requires a human playtest or a movie verified to its ending.
