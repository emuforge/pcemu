# System Card 3.0 BIOS replacement

pcemu includes its own open-source replacement for the NEC Super System Card 3.0
(`crates/pcemu-core/src/syscard.rs`), so CD-ROM², Super CD-ROM², and Arcade Card
games run directly from their disc image with no proprietary BIOS file required.

## How it works

The replacement builds a 256 KB ROM image at banks `$00–$1F` containing:

- The standard 76-entry jump table at `$E000–$E0E3` (`CD_BOOT`, `CD_RESET`,
  `CD_BASE`, `CD_READ`, `CD_SEEK`, `CD_EXEC`, `CD_PLAY`, `CD_SEARCH`,
  `CD_PAUSE`, `CD_STAT`, `CD_SUBQ`, `CD_DINFO`, `CD_CONTNTS`, `CD_PCMRD`,
  `CD_FADE`, `AD_*`, `BM_*`, `EX_*`, `MA_*`, `PSG_BIOS`, `EX_MEMOPEN`,
  `PSG_DRIVE`).
- The public CD-ROM² RAM base bank constant at `$FFF5` (`$80`).
- Native HuC6280 interrupt dispatchers at `$FFF6–$FFFF` routing `IRQ2`, `IRQ1`,
  `TIQ`, and `NMI` through the `$2200–$220C` RAM vector table, with built-in
  `IRQ1` handling VDC status (`$2249`), RCR hook (`$220A`), VBlank counter
  (`$2241`), `$20F3` `CR` flush, queued VCE palette transfer (`$221F–$2225`),
  joypad polling (`$2228–$2236`), VSync hook (`$2208`), and `$20F7` VDC
  register restoration.
- A native HuC6280 `EX_VSYNC` (`$E07B`) loop that checks `VD_IRQ` (`$20F3` bit 3)
  and waits on `$2241`.
- Direct IPL boot from the first Mode 1 data track: loads Sector 0 to
  `$2800–$2FFF` and Sector 1 (IPL header) to `$3000–$37FF`, configures
  `MPR2–MPR6` and Base 1/Base 2 (`$2274–$2279`), loads the IPL payload, and
  jumps to the IPL entry point.

## Sources and boundary record

Written from public PC Engine CD-ROM² ABI documentation (`$E000` jump table,
`$20F8–$20FF` `_al–_dh` pseudo-registers, `$2200` RAM vectors, and IPL header
format), game observations (`pcemu-dev romreads`), and boundary watching against
the developer's own Super System Card 3.0 dump using `pcemu-dev --features firmware`
(`forge-firmware`, see `guides/firmware.md`). Zero bytes from NEC/Hudson's ROM
exist in this repository.

Each behavior below was confirmed at the game↔BIOS boundary:

| Routine / Location | Observed behavior | How it was found |
|---|---|---|
| `$FFF5` constant | Holds `$80` (first physical bank of 64 KB CD-ROM² RAM). | `pcemu-dev romreads` on *Startling Odyssey*, *Forgotten Worlds*, *Ys Book I & II*, and *Ranma 1/2* showed game code reading `$FFF5` directly to compute `MPR` banks and `CD_READ` `_bl` targets. |
| IPL boot RAM (`$2800–$37FF`, `$2274–$2279`, `$20E7`) | Sector 0 of the first data track is loaded at `$2800–$2FFF`, Sector 1 (IPL header) at `$3000–$37FF`, Base 1 & Base 2 (`$2274–$2279`) initialized to `data_track_start`, and `$20E7`/`$228B` set to `$80`. | `pcemu-dev compare --watch` on *Ys Book I & II* before its first BIOS call. |
| `CD_BASE` (`$E006`) | `A = 1` (or `0`) sets Base 1 (`$2274–$2276`), `A = 2` sets Base 2 (`$2277–$2279`); `_bh` bits 7–6 select addressing mode (`$00` LBA in `_al:_ah:_bl`, `$40` BCD MSF, `$80` BCD track in `_al`); writes resolved 24-bit LBA back to `_al:_ah:_bl` and returns low byte in `A`. | `pcemu-dev boundary --firmware` on *Akumajou Dracula X*, *Ys Book I & II*, *Lords of Thunder*, and *Garou Densetsu Special*. |
| `CD_READ` (`$E009`) | Adds Base 1 to `_cl:_ch:_dl`. `_dh` modes: `$00` = `_ax` bytes to RAM `_bx`; `$01` = `_al` sectors to RAM `_bx`; `$02–$06` = `_al` sectors to physical banks starting at `_bl` (preserving `MPR[_dh]`); `$FE` = `_ax` bytes to VRAM `_bx`; `$FF` = `_al` sectors to VRAM `_bx`. Updates `_cl:_ch:_dl` to resolved LBA and clears `_al`/`_ah`. | `pcemu-dev boundary --firmware` on *Akumajou Dracula X* (`$01`), *Addams Family* (`$01`, `$FE`), *Lords of Thunder* (`$06`), and *Cosmic Fantasy 2* (`$00`, `$FF`). |
| `AD_READ` / `AD_WRITE` (`$E036` / `$E039`) | `_dh` selects target/source mode: `$00` = logical `_bx`, `$02–$06` = 8 KB banks starting at `_bl`, `$FF` = VRAM `_bx`. | `pcemu-dev boundary --firmware` on *Lords of Thunder* (`AD_WRITE` with `_dh = $05`, `_bl = $7C`) and *Ys Book I & II* (`AD_READ`). |
| `AD_CPLAY` (`$E03F`) | Streams ADPCM sectors from `Base 1 + _cl:_ch:_dl`, length `_al:_ah`, frequency `_dh`. | `pcemu-dev boundary --firmware` on *Addams Family*. |
| `EX_GETVER` (`$E05A`) | Returns `X = 3, Y = 0` and preserves `A`. | `pcemu-dev compare` on *Akumajou Dracula X*, *3x3 Eyes*, and *Ys Book I & II*. |
| `EX_MEMOPEN` (`$E0DE`) | Returns `A = $68` (first Super CD RAM bank), `X = $80` (end bank + 1), `Y = $00`, Carry clear. | `pcemu-dev compare` on *Akumajou Dracula X*, *3x3 Eyes*, *Lords of Thunder*, and *Garou Densetsu Special* (matched 1/1). |
| `EX_SETVEC` (`$E05D`) & `$2200–$220E` | `A = 0–5` writes `X`/`Y` to `$2200 + A*2`, `A = 6` writes `$220D–$220E`, without modifying `$220C`. At boot `$2200–$220B` point to default handlers/RTS and `$220C = $00` (0 = enabled, 1 = disabled). | `pcemu-dev compare --watch 2208` on *Akumajou Dracula X*, *Lords of Thunder*, and *Ys Book I & II* (matched 1/1 on *Tengai Makyou* and *Ranma 1/2*). |
| Zero-page & RAM VDC shadows (`$20F3`, `$20F4`, `$20F7`, `$2241`, `$2242`, `$2249`) | `$20F3` = `vdc_crl`, `$20F4` = `vdc_crh`, `$20F7` = selected VDC register (restored at end of BIOS `IRQ1`), `$2241` = VBlank counter (`EX_VSYNC`), `$2242` = `MWR` shadow, `$2249` = saved VDC status. | `pcemu-dev compare` on *Lords of Thunder* (`EX_DSPON`, `EX_RCRON`, `EX_SCRSIZ`, `EX_VSYNC`) and *Ys Book I & II* (`EX_SETWRT` VRAM corruption disappeared once `$20F7` was maintained). |
| `EX_VSYNC` (`$E07B`) | Returns immediately with `A = $2241` if `VD_IRQ` (`$20F3` bit 3) is disabled; otherwise enables IRQs and waits for `$2241` to increment. | `pcemu-dev boundary --firmware` on *Cosmic Fantasy 2* (calls `EX_IRQOFF` then `EX_VSYNC`). |
| VBlank palette queue (`$221F–$2225`) | On VBlank in BIOS `IRQ1`, if `$221F == 1` reads VCE CRAM into RAM or if `$221F == 2` writes BG (`$2220/$2221`, `$2222 * 16` colors) and SPR (`$2223/$2224`, `$2225 * 16` colors) palettes to VCE CRAM, then clears `$221F = 0`. | `pcemu-dev compare --watch 221F` on *Tengai Makyou* frame 107; unlocked palettes on *Tengai Makyou*, *Bishoujo Senshi Sailor Moon*, *Ranma 1/2*, *The Manhole*, and others. |
| `EX_JOYSNS` (`$E063`) | Polls hardware joypad ports as configured (without forcing Multitap), writing current (`$2228–$222C`), newly pressed (`$222D–$2231`), and previous (`$2232–$2236`). | `pcemu-dev compare` on *Akumajou Dracula X* (119/119 matched) and *Ys Book I & II*. |
| `EX_SCRMOD` (`$E06F`), `EX_SATCLR` (`$E0A2`), `EX_SPRDMA` (`$E09F`), `EX_SETRCR` (`$E0A8`), `EX_SETRED`/`EX_SETWRT` (`$E0AB`/`$E0AE`) | `EX_SCRMOD` configures VCE dot clock `A` and `X×Y` tile screen size (`$2245/$2246`), returning `X = hdw, Y = 0`. `EX_SATCLR` clears 256 words at `A << 8`, records `satb_hi`, preserves `Y`, and returns `A = 2, X = 0`. `EX_SPRDMA` triggers SATB DMA from `satb_hi << 8` and returns `A = satb_hi`. `EX_SETRCR`/`EX_SETRED`/`EX_SETWRT` take 16-bit `(X << 8) | A`. | `pcemu-dev compare` on *Lords of Thunder*, *Ys Book I & II*, *3x3 Eyes*, and *Ranma 1/2* (64/64 `EX_SETWRT` matched). |
| `PSG_BIOS` (`$E0D8`) & `PSG_DRIVE` (`$E0E1`) | `PSG_ON` (`_dh = 0`) enables the HuC6280 internal timer at ~118 Hz (`reload = $3A`) and clears the TIQ mask so games ticking `PSG_DRIVE` from TIQ advance normally. | `pcemu-dev boundary --firmware` on *3x3 Eyes* and *Garou Densetsu Special*. |

## Still to be verified / implemented

- Full `"HUBM"` linked-record filesystem inside `BM_READ`, `BM_WRITE`,
  `BM_DELETE`, and `BM_FILES` (currently `BM_FORMAT` and `BM_FREE` use real BRAM;
  file lookup returns not-found on clean BRAM).
- Built-in System Card MML sound sequencer in `PSG_BIOS` / `PSG_DRIVE` (would
  be verified on *3x3 Eyes* and *Wizardry V*).
- Built-in open-source 8×8 / 16×16 glyph table for `EX_GETFNT` (`$E075`).
- Continuous >64 KB streaming in `AD_CPLAY` (`$E03F`).
