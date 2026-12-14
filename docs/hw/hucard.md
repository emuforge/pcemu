# HuCard formats, mirroring, mappers, and BRAM

HuCards occupy the lower 1 MiB of the HuC6280's 21-bit physical address space (banks `$00`-`$7F`,
`0x000000`-`0x0FFFFF`), while battery-backed save memory (Ten no Koe 2 / CD-ROM2 / Duo BRAM) maps
into physical bank `$F7` (`crates/pcemu-core/src/hucard.rs`).

## File formats and preprocessing

- **Accepted extensions:** `.pce`, `.sgx`, or a `.zip` containing one. Files with `.sgx` auto-select
  SuperGrafx hardware when `Hardware = Auto`.
- **Copier header stripping (`strip_header`):** If `raw.len() > 512 && raw.len() % 8192 == 512`,
  the leading 512-byte Super Magic Drive / MagicEngine copier header is stripped before loading
  and hashing.
- **Title ID:** Lowercase SHA-1 of the headerless ROM payload (matching `pcemu-lab` and
  `forge-c`'s `identify`).
- **US TurboGrafx-16 bit-swap detection (`looks_bit_swapped`):** North American HuCards reversed
  the physical data bus (`D0 <-> D7`, `D1 <-> D6`, `D2 <-> D5`, `D3 <-> D4`), and some older
  dumps preserve that bit order. `HuCard::load` inspects the reset vector at `0x1FFE`-`0x1FFF`:
  if the raw vector falls outside `$E000`-`$FFEF` while the bit-reversed vector lands inside
  `$E000`-`$FFEF`, all ROM bytes are bit-reversed automatically.

## Mapper detection and physical ROM map (banks `$00`-`$7F`)

`HuCard::load` selects one of five board layouts and precomputes a 128-entry `bank_bases` offset
table for fast 8 KB bank reads:

| Mapper (`Mapper`) | Detection rule | Banks `$00`-`$3F` (`0x00000`-`0x7FFFF`) | Banks `$40`-`$7F` (`0x80000`-`0xFFFFF`) |
|---|---|---|---|
| `Standard` | Default (`<= 256 KB`, `512 KB`, `1 MB`) | Power-of-two (or modulo) mirrored ROM | Power-of-two (or modulo) mirrored ROM |
| `Rom384K` | `rom.len() == 384 KB` (`0x06_0000`) | 256 KB chip #1 mirrored twice (`addr & 0x3_FFFF`) | 128 KB chip #2 mirrored four times (`0x4_0000 + (addr & 0x1_FFFF)`) |
| `Rom768K` | `rom.len() == 768 KB` (`0x0C_0000`) | First 512 KB (`addr`) | Upper 256 KB mirrored twice (`0x8_0000 + (addr & 0x3_FFFF)`) |
| `Sf2` (Street Fighter II' 2.5 MB) | `rom.len() > 1 MB` (`> 0x10_0000`) | Fixed first 512 KB (`addr`) | Switchable 512 KB bank `0..=3` (`0x8_0000 + sf2_bank * 0x8_0000 + (addr & 0x7_FFFF)`) |
| `Populous` | `rom.len() == 512 KB` and bytes `0x1F26..0x1F2E == b"POPULOUS"` | 512 KB ROM | Banks `$40`-`$43` (`0x80000`-`0x87FFF`) map 32 KB writable on-card RAM; `$44`-`$7F` mirror ROM |

### Street Fighter II' bank switching (`$1FF0`-`$1FF3`)

Writing any value to physical addresses `$001FF0`-`$001FF3` (within bank `$00`) sets
`sf2_bank = (phys & 3) as u8` and calls `HuCard::rebuild_banks()` so subsequent reads in banks
`$40`-`$7F` immediately resolve to the new 512 KB slice through the fast bank table.

## Backup RAM (BRAM, physical bank `$F7`)

Ten no Koe 2, CD-ROM2, Super CD-ROM2, and PC Engine Duo provide **2 KB** (`2,048` bytes) of
battery-backed save RAM mapped at bank `$F7` (`0x1EE000`-`0x1EE7FF`):

1. **Initial formatting:** When no `.sav` file exists on disk, `Bram::format_default` writes the
   standard 16-byte PC Engine `"HUBM"` header (`"HUBM"`, end pointer `$8800`, free pointer
   `$8010`, zeros).
2. **Unlock/lock lifecycle:** BRAM starts locked (reads return `$FF`, writes ignored) to protect
   saves from accidental corruption. Writing `$1807` with bit 7 set (`0x80`) unlocks BRAM;
   reading `$1803` (CD-ROM2 IRQ status) locks BRAM again.
3. **Persistence:** Any unlocked write sets `bram.dirty = true`. On HuCard sessions, BRAM can be
   toggled via the `HuCard backup RAM` setting (enabled by default); in CD-ROM2 mode it is always
   enabled and managed by the System Card's `BM_*` routines.

## Sources and known gaps

- **Sources:** Charles MacDonald's `pcetech.txt` and public PCEdev HuCard/BRAM documentation
  (facts only).
- **Known gaps:** Board detection for `Populous` uses the ROM's header signature at `0x1F26`;
  obscure unlicensed or homebrew multi-cart bank mappers beyond `Sf2` and `Populous` are not
  implemented.
