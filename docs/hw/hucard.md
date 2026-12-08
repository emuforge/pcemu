# HuCard formats, mirroring, mappers, and BRAM

## File formats and identification

- Accepted HuCard extensions: `.pce`, `.sgx`, and `.zip`.
- **Copier headers:** if `size % 8192 == 512`, the leading 512-byte copier
  header is stripped before loading and hashing.
- **Title ID:** lowercase SHA-1 of the headerless ROM payload.
- **US TurboGrafx-16 bit-swap:** older dumps of North American HuCards preserve
  NEC's physical data-bus bit reversal (`D0↔D7`, etc.). pcemu detects this via
  reset vector validity and un-swaps automatically.

## Physical ROM mapping (banks `$00–$7F`, 1 MB)

| ROM size / board | Mapping |
|---|---|
| `<= 256 KB`, `512 KB`, `1 MB` | Power-of-two mirrored across `$00–$7F` |
| `384 KB` (`Rom384K`) | A19 chip select: `$00–$3F` = 256 KB chip #1 mirrored twice; `$40–$7F` = 128 KB chip #2 mirrored four times |
| `768 KB` (`Rom768K`) | `$00–$3F` = first 512 KB; `$40–$5F` and `$60–$7F` = upper 256 KB |
| `2.5 MB` (`Sf2`, Street Fighter II') | `$00–$3F` = fixed first 512 KB; `$40–$7F` = switchable 512 KB bank selected by writes to `$1FF0–$1FF3` |
| `512 KB + 32 KB RAM` (`Populous`) | `$00–$3F` = 512 KB ROM; `$40–$43` = 32 KB writable on-card RAM |

## Backup RAM (BRAM, bank `$F7`)

2 KB of battery-backed save memory (`Ten no Koe 2` / `CD-ROM²` / `Duo`) mapped
at physical bank `$F7` (`0x1EE000–0x1EE7FF`). Unlocked by writing bit 7 to
`$1807`, pre-formatted with the standard `"HUBM"` header when empty, and saved
by `forge-app` when modified.
