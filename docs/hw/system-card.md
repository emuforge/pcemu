# System Card 3.0 BIOS replacement

pcemu includes its own open-source replacement for the NEC Super System Card 3.0
(`crates/pcemu-core/src/syscard.rs`, with original bitmap glyphs in
`crates/pcemu-core/src/font.rs`, MML music sequencer in `crates/pcemu-core/src/psg_driver.rs`, and
2D bitmap graphics subsystem in `crates/pcemu-core/src/grp_bios.rs`), so CD-ROM2, Super CD-ROM2,
and Arcade Card discs boot directly with no proprietary BIOS file required.

## Memory layout and trap architecture

`syscard::build_rom()` constructs a 256 KB ROM image mapped into physical banks `$00`-`$1F`
(mapped at `$E000`-`$FFFF` in `MPR7`):

| Address (in `MPR7`) | Contents |
|---|---|
| `$E000`-`$E0E6` | Standard 77-entry 3-byte `JMP` table (`CD_BOOT`, `CD_RESET`, `CD_BASE`, `CD_READ`, `CD_SEEK`, `CD_EXEC`, `CD_PLAY`, `CD_SEARCH`, `CD_PAUSE`, `CD_STAT`, `CD_SUBQ`, `CD_DINFO`, `CD_CONTNTS`, `CD_PCMRD`, `CD_FADE`, `AD_*`, `BM_*`, `EX_*`, `MA_*`, `PSG_BIOS`, `GRP_BIOS`, `EX_MEMOPEN`, `PSG_DRIVE`, `EX_COLORCMD`) pointing to 1-byte trap stubs at physical `0x0100`-`0x014C` |
| `$E1FC` | Paced `CD_READ` VBlank-yield loop (`NOP; BRA -3`) intercepted once `cd_read_wait_frames == 0` and no VDC IRQ is pending |
| `$E210`, `$E2C0`, `$E300`, `$E3B8`, `$E400`, `$E509`, `$E700` | Native HuC6280 code for `IRQ2`, `NMI`, `EX_VSYNC` (with `$E3B8` direct alias), `IRQ1` dispatcher + post-dispatch body (`$E420`), `$E509` VBlank color-command helper, and `TIQ` dispatcher + post-dispatch body (`$E720`) |
| `$FFF4` / `$FFF5` | Public RAM base bank constants: `$FFF4 = $68` (Super CD 192 KB RAM), `$FFF5 = $80` (CD-ROM2 64 KB RAM) |
| `$FFF6`-`$FFFF` | Hardware vectors (`IRQ2`, `IRQ1`, `TIQ`, `NMI`, `RESET` -> `RESET_STUB_PHYS`) |

Inside `Console::run_frame`, `Huc6280::run_budget_with_trap` intercepts execution whenever `PC`
maps to `phys <= 0x0200` (calling `syscard::boot_disc` on `RESET_STUB_PHYS` or `syscard::dispatch`
on the 77 API stubs at 18 master cycles per trap) while running native HuC6280 interrupt handlers
and game code at full speed with instruction prefetch and wait-loop skipping.

### Zero-page and System Card RAM conventions (`$20E0`-`$22FF`)

| Address | Role |
|---|---|
| `$20E7`, `$228B` | Boot/system status byte (initialized to `$80`) |
| `$20F3`, `$20F4` | VDC `CR` low/high byte shadows (`vdc_crl`, `vdc_crh`) |
| `$20F5` (`irq_m`) | Active-HIGH user vector enable mask: `$01` IRQ2, `$02` IRQ1, `$04` TIQ, `$08` NMI, `$10` VSync (`$2208`), `$40` HSync (`$220A`), `$80` skip `EX_JOYSNS` |
| `$20F6`, `$2249` | Saved VDC status register written by built-in `IRQ1` |
| `$20F7` | Selected VDC register index restored before returning from built-in `IRQ1` |
| `$20F8`-`$20FF` | System Card pseudo-registers `_al`, `_ah`, `_bl`, `_bh`, `_cl`, `_ch`, `_dl`, `_dh` |
| `$2200`-`$220B` | User RAM interrupt vectors: `IRQ2` (`$2200`), `IRQ1` (`$2202`), `TIQ` (`$2204`), `NMI` (`$2206`), VSync (`$2208`), HSync (`$220A`) |
| `$2214`-`$2215` | 16-bit `SAT_ADR` shared by `EX_SATCLR`, `EX_SPRDMA`, `EX_SPRPUT` (default `$1000`) |
| `$221F`-`$2225` | VBlank VCE palette transfer queue executed by built-in `IRQ1` or `EX_COLORCMD` (`$E0E4`) |
| `$2228`-`$2236` | Joypad state written by `EX_JOYSNS`: current (`$2228`-`$222C`), newly pressed (`$222D`-`$2231`), previous (`$2232`-`$2236`) |
| `$2241`, `$2242` | VBlank counter (`EX_VSYNC`) and `MWR` shadow |
| `$2274`-`$2279` | 24-bit `Base 1` (`$2274`-`$2276`) and `Base 2` (`$2277`-`$2279`) disc LBA offsets |
| `$2284`-`$2285` | Soft-reset vector configured by `EX_SETVEC` (`A = 6`, default `$E000`) |

## Step-by-step walkthrough: IPL boot and built-in `IRQ1`

1. **Direct IPL boot (`syscard::boot_disc`):** On reset, the CPU traps at `RESET_STUB_PHYS`. The
   loader locates the first Mode 1 data track, reads Sector 0 to `$2800`-`$2FFF` and Sector 1
   (IPL header) to `$3000`-`$37FF`, initializes `Base 1` and `Base 2` to `data_track_start` and
   `$20E7`/`$228B = $80`.
2. **Optional IPL splash screen:** If Sector 1 byte `+0x0D` has bit 0 set, the loader blanks the
   display, loads 512 bytes from `splash_lba + 0` into `$3800`-`$39FF` and VCE BG CRAM, loads 1
   BAT sector to VRAM `$0000`, loads `header[0x11]` tile sectors to the header's VRAM address,
   and re-enables BG display.
3. **Program handoff:** Configures `MPR2`-`MPR6` from the IPL header, loads the IPL program
   sectors into RAM, and sets `PC` to the IPL entry point.
4. **Built-in `IRQ1` (`$E400`):** On every VDC interrupt, saves VDC status to `$20F6` and
   `$2249`; if `RR` is set and `$20F5` bit 6 is set, calls user HSync (`$220A`); if `VD` is set,
   increments `$2241`, flushes `$20F3` to VDC `CR`, processes any queued `$221F`-`$2225` VCE
   palette transfer, polls joypads (`$2228`-`$2236`) unless `$20F5` bit 7 is set, and calls user
   VSync (`$2208`) when `$20F5` bit 4 is set; finally restores the VDC address register from
   `$20F7`.

## Sources and boundary record

Written from public PC Engine CD-ROM2 ABI documentation (`$E000` jump table, `_al`-`_dh`
pseudo-registers, `$2200` RAM vectors, `"HUBM"` BRAM record format, and IPL header layout),
black-box observations (`pcemu-dev romreads`), and boundary watching against the developer's own
Super System Card 3.0 dump via `pcemu-dev --features firmware` (`forge-firmware`, see
[the firmware rules](https://github.com/emuforge/harness/blob/main/guides/firmware.md)). Zero
bytes from NEC/Hudson's ROM exist in this repository.

Each behavior below was confirmed at the game-to-BIOS boundary:

| Routine / Location | Observed behavior | How it was found |
|---|---|---|
| `$FFF4` & `$FFF5` constants | `$FFF4 = $68` (first physical bank of 192 KB Super CD-ROM2 RAM, `$68`-`$7F`); `$FFF5 = $80` (first physical bank of 64 KB CD-ROM2 RAM, `$80`-`$87`). | `pcemu-dev romreads` and `pcemu-dev boundary --firmware` on *Yuu Yuu Hakusho*, *Nemurenu Yoru no Chiisana Ohanashi*, *Renny Blaster* (`$FFF4`), and *Startling Odyssey*, *Forgotten Worlds*, *Ys Book I & II*, *Ranma 1/2* (`$FFF5`). |
| IPL boot RAM (`$2800`-`$37FF`, `$2274`-`$2279`, `$20E7`) | Sector 0 of the first data track is loaded at `$2800`-`$2FFF`, Sector 1 (IPL header) at `$3000`-`$37FF`, Base 1 & Base 2 (`$2274`-`$2279`) initialized to `data_track_start`, and `$20E7`/`$228B` set to `$80`. | `pcemu-dev compare --watch` on *Ys Book I & II* before its first BIOS call. |
| IPL boot splash loader (`+0x0D` bit 0) | When Sector 1 byte `+0x0D` has bit 0 set: disables display (`EX_DSPOFF`), reads 512 bytes from `splash_lba + 0` (`+0x0E..+0x10`) to `$3800`-`$39FF` and uploads 256 BG colors to VCE CRAM, reads 1 sector from `splash_lba + 1` to VRAM `$0000` (BAT), reads `header[0x11]` sectors from `splash_lba + 2` to VRAM `u16::from_le_bytes(header[0x12..0x14])`, and enables BG (`EX_BGON`). | `pcemu-dev boundary --firmware` on *CAL III*, *Ginga Fukei Densetsu Sapphire*, *Nemurenu Yoru no Chiisana Ohanashi*, *F1 Circus Special*, and *Madou Monogatari I*. |
| `CD_BASE` (`$E006`) | Selects Base 2 (`$2277`-`$2279`) when `(_cl & 3) == 2`, `(_bh & 3) == 2`, or `(_cl == 0 && A == 2)`; otherwise Base 1 (`$2274`-`$2276`). `_bh` bits 7-6 select addressing mode (`$00` LBA in `_al:_ah:_bl`, `$40` BCD MSF, `$80` BCD track in `_al`); writes resolved 24-bit LBA back to `_al:_ah:_bl` and returns low byte in `A`. | `pcemu-dev boundary --firmware` on *Akumajou Dracula X*, *Ys Book I & II*, *Lords of Thunder*, *Garou Densetsu Special*, and *Shadow of the Beast*. |
| `CD_READ` (`$E009`) | Adds Base 1 to `_cl:_ch:_dl`. `_dh` modes: `$00` = `_ax` bytes to RAM `_bx`; `$01` = `_al` sectors to RAM `_bx`; `$02`-`$06` = `_al` sectors to physical banks starting at `_bl` (preserving `MPR[_dh]`); `$FE` = `_ax` bytes to VRAM `_bx`; `$FF` = `_al` sectors to VRAM `_bx`. Updates `_cl:_ch:_dl` to resolved LBA and clears `_al`/`_ah`. When IRQs and VDC `VD_IRQ` are enabled, yields VBlank frames via `$E1FC` (1 VBlank in Fast mode, or paced by sector count / `speed_multiplier` in `1x`/`2x`/`4x`/`8x` modes) so custom `IRQ1`/VSync and `TIQ` handlers tick naturally during loads. | `pcemu-dev boundary --firmware` and `pcemu-dev compare` on *Akumajou Dracula X* (`$01`), *Addams Family* (`$01`, `$FE`), *Lords of Thunder* (`$06`), *Cosmic Fantasy 2* (`$00`, `$FF`), *Renny Blaster* (`$02`), and *A.III. - A Ressha de Ikou III* (paced VBlank yield). |
| `CD_EXEC` (`$E00F`) | Loads the target program like `CD_READ`, resets the CPU stack pointer `S = $FF`, and jumps to the loaded entry point (handling both `JSR $E00F` and `JMP $E00F`). | `pcemu-dev boundary --firmware` on *Riot Zone* and *Ultra Box 3-gou*. |
| `AD_READ` / `AD_WRITE` (`$E036` / `$E039`) | `_dh` selects target/source mode: `$00` = logical `_bx` (`AD_READ` clears `_ax` and advances `_bx` by `_ax`), `$02`-`$06` = 8 KB banks starting at `_bl`, `$FF` = VRAM `_bx`. | `pcemu-dev boundary --firmware` on *Lords of Thunder* (`AD_WRITE` with `_dh = $05`, `_bl = $7C`), *Ys Book I & II*, and *Might and Magic III* (`AD_READ`). |
| `AD_PLAY` / `AD_STOP` / `AD_STAT` (`$E03C`, `$E042`, `$E045`) | `AD_PLAY` starts ADPCM playback and returns `A = 0, X = _al, Y = _ah` with `N=V=Z=C=0`; `AD_STOP` and hardware auto-stop clear `$180D` play bits (`&$9F`); `AD_STAT` returns `A = $20` while playing else `$00`, and `X = $01` if ADPCM end (`$180C` bit 0) is set else `$00`. | `pcemu-dev compare` on *Buster Bros.*, *BuilderLand*, *Ruin*, *Quiz Avenue*, and *Tenchi o Kurau*. |
| `AD_CPLAY` (`$E03F`) | Streams arbitrarily long ADPCM clips (>64 KB) from `Base 1 + _cl:_ch:_dl` with 24-bit sector count `_al:_ah:_bl` and frequency `_dh`: preloads up to 32 sectors (64 KB) into ADPCM RAM and refills in 2 KB chunks via a ring-buffer streamer during `mix_audio` and `advance_audio_headless` until all sectors finish (stopped cleanly on `CD_RESET`/`CD_READ`/`CD_PLAY`/`AD_RESET`/`AD_TRANS`/`AD_PLAY`/`AD_STOP`). | `pcemu-dev boundary --firmware`, `pcemu-dev wav`, and `pcemu-dev reload` on *Addams Family* (322 sectors = 644 KB) and *Laser Soft Visual Collection Vol. 2* (121 sectors = 242 KB). |
| `BM_FORMAT` / `BM_FREE` / `BM_READ` / `BM_WRITE` / `BM_DELETE` / `BM_FILES` (`$E048`-`$E057`) | Full `"HUBM"` 2 KB BRAM linked-record filesystem with 16-byte record headers (`u16` length, `u16` additive checksum, 12-byte key), free-space reporting in `_cx`, in-place update/compaction on write/delete, 1-based directory iteration (`BM_FILES` writes total file count to `_al` and 14-byte entry to `_bx`, returning `A = 1, C = 1` past end), and `CLI` on return. | `pcemu-dev compare` and `pcemu-dev boundary --firmware` on *Madou Monogatari I*, *F1 Circus Special*, *PopfulMail*, *Shin Megami Tensei*, and *Mahjong Clinic Special*. |
| `EX_GETVER` (`$E05A`) | Returns `X = 3, Y = 0` and preserves `A`. | `pcemu-dev compare` on *Akumajou Dracula X*, *3x3 Eyes*, and *Ys Book I & II*. |
| `EX_MEMOPEN` (`$E0DE`) | Returns `A = $68` (first Super CD RAM bank), `X = $03`, preserves `Y`, Carry clear, NZ from `A`. | `pcemu-dev compare` on *Akumajou Dracula X*, *3x3 Eyes*, *Lords of Thunder*, *Patlabor*, and *Garou Densetsu Special*. |
| `$20F5` (`irq_m`), `$20F6` (`vdc_sr`), & `EX_SETVEC` (`$E05D`) | `$20F5` holds active-HIGH user vector enables (`$01` IRQ2, `$02` IRQ1, `$04` TIQ, `$08` NMI, `$10` VSync, `$20` skip `EX_JOYSNS`, `$40` HSync, `$80` disable soft reset). Built-in `IRQ1` saves VDC status to both `$20F6` and `$2249`. `EX_SETVEC` writes `X`/`Y` to `$2200 + A*2` for `A = 0..=5` and to `$2284..$2285` (soft-reset vector) for `A = 6`, without modifying `$20F5`. | `pcemu-dev compare --watch 20F3`, `--watch 20F5`, and `--watch 2208` on *Patlabor*, *Shin Megami Tensei*, *Lady Phantom*, *Renny Blaster*, *CAL III*, *Atlas*, and *A.III.*. |
| `EX_GETFNT` (`$E060`) | Renders Shift-JIS/JIS/ASCII glyph code `_ax` into RAM `_bx`: 16x16 (`32` bytes BE) when `(_dh & 1) == 0`, 12x12 (`24` bytes BE) when `(_dh & 1) == 1`; returns `A = 0, Y = bytes_written, C = 1`. Backed by our open-source JIS X 0208 Level 1 & 2 bitmap font table (`font.rs`, `font_jis.bin`, generated by `tools/gen-font.py` from VL Gothic). | `pcemu-dev boundary --firmware` on *Master of Monsters*, *Shadow of the Beast*, and *Akumajou Dracula X*. |
| Zero-page & RAM VDC shadows (`$20F3`, `$20F4`, `$20F6`, `$20F7`, `$2241`, `$2242`, `$2249`) | `$20F3` = `vdc_crl`, `$20F4` = `vdc_crh`, `$20F6`/`$2249` = saved VDC status, `$20F7` = selected VDC register (restored at end of BIOS `IRQ1`), `$2241` = VBlank counter (`EX_VSYNC`), `$2242` = `MWR` shadow. | `pcemu-dev compare` on *Lords of Thunder*, *Ys Book I & II*, *Patlabor*, and *Renny Blaster*. |
| `EX_VSYNC` (`$E07B`) | Ensures `VD_IRQ` (`$08`) is enabled in `$20F3` and VDC `CR`, clears `I`, waits for `$2241` to change, and returns with `A` holding the previous `$2241` value and `N=1, Z=0, C=0` (`CMP $2241`). | `pcemu-dev compare --watch 20F3` and `--only E07B` on *Patlabor*, *CAL III*, *Renny Blaster*, *Fighting Street*, *Bomberman '94 Demo*, and *Bishoujo Senshi Sailor Moon*. |
| VBlank palette queue (`$221F`-`$2225`) & `EX_COLORCMD` (`$E0E4`) | On VBlank in BIOS `IRQ1` (when `$221F != 0`) or directly via `EX_COLORCMD` (`$E0E4`), executes `$221F == 1` (read VCE CRAM to RAM) or `$221F == 2` (write BG `$2220/$2221`, `$2222 * 16` colors and SPR `$2223/$2224`, `$2225 * 16` colors to VCE CRAM), clears `$221F = 0`, and `EX_COLORCMD` returns `A = 0, C = 0`. | `pcemu-dev compare --watch 221F` on *Tengai Makyou* and `pcemu-dev boundary --firmware` on *PopfulMail*, *Bakuden*, *Faceball*, and *Hypernova Blast*. |
| `EX_JOYSNS` (`$E063`) | Polls hardware joypad ports as configured (without forcing Multitap), writing current (`$2228`-`$222C`), newly pressed (`$222D`-`$2231`), and previous (`$2232`-`$2236`). | `pcemu-dev compare` on *Akumajou Dracula X* and *Ys Book I & II*. |
| `CD_STAT` (`$E01B`), `CD_PCMRD` (`$E02A`), `CD_FADE` (`$E02D`) | `CD_STAT` with `A = 0` returns `$80` (`N=1, C=1`) while CD-DA audio is playing and `$00` when idle; `CD_PCMRD` toggles the `$1803` L/R peak channel and returns `A = channel (0/1)`, `X = peak lo`, `Y = peak hi`, `C = 0`; `CD_FADE` writes `A` to `$180F` while preserving `A` and setting `NZ`. | `pcemu-dev compare` and `pcemu-dev boundary --firmware` on *Cardangels*, *Bakushou Yoshimoto Shinkigeki*, *It Came from the Desert*, *Record of Lodoss War II*, and *Develo Starter Kit*. |
| `EX_SCRSIZ`, `EX_DOTMOD`, `EX_SCRMOD`, `EX_IMODE`, `EX_VMOD`, `EX_HMOD`, `EX_DMAMOD`, `EX_SPRDMA`, `EX_SATCLR`, `EX_SPRPUT`, `EX_SETRCR`, `EX_SETRED`, `EX_SETWRT`, `EX_SETDMA` | `EX_SCRSIZ` updates `MWR` bits 6..4, returning `Y = (A & 7) << 4` with Carry clear. `EX_DOTMOD` updates `MWR` bits 3..0 and returns `Y = A & $0F`. `EX_SCRMOD` configures VCE dot clock `A` (`0..=2`; values `> 2` use `0`) and `X x Y` tile screen size (`$2245/$2246`), enforcing per-clock max widths (`$20`/`$2C`/`$40`) and `1 <= Y <= $1E`; out-of-range inputs fall back to default 5.37 MHz `32 x 30` (`$2245=$20, $2246=$1E`) and return `A = 1, X = $1F, Y = 0, C = 1, V = 0`. `EX_IMODE`/`EX_VMOD`/`EX_HMOD` preserve non-IW bits (`&$E7`) in `$20F4`. `EX_SATCLR`, `EX_SPRDMA`, and `EX_SPRPUT` share 16-bit `SAT_ADR` at `$2214..$2215` (default `$1000`); `EX_SATCLR` resets `SPR_IDX` (`$2216 = 0`), while `EX_SPRPUT` always appends at `$2216` without resetting it and returns `A = $221E, C = 1, V = 0`. `EX_SETRCR` writes `RCR = (X << 8) \| A` and sets NZ from `A`. `EX_SETRED`/`EX_SETWRT` set `MARR`/`MAWR` to `(X << 8) \| A` and select `VRR`/`VWR`. `EX_SETDMA` (`$E0B1`) triggers VDC VRAM-to-VRAM DMA from `SOUR = _bx`, `DESR = _dx`, `LENR = _cx` (`LENR + 1` words) and restores `$20F7` into `A`. | `pcemu-dev compare` on *Lords of Thunder*, *Ys Book I & II*, *3x3 Eyes*, *Ranma 1/2*, *Renny Blaster*, *CAL III*, *Fighting Street*, *Brandish*, *Cosmic Fantasy*, *Cosmic Fantasy 4*, *Nobunaga no Yabou*, *Doukyuusei*, *Quiz Tonosama no Yabou*, *Godzilla*, *Shin Megami Tensei*, *Dragon Knight II*, *Madou Monogatari I*, *The TV Show*, *Mahjong Sword*, and *Super Schwarzschild*. |
| `MA_SIN`, `MA_COS`, `MA_ATN` (`$E0CF`-`$E0D5`) | Fixed-point degree trig helpers: `MA_SIN` returns `round(256 * sin(A))` (clamped to `255`) with `X = A`, `MA_COS` returns `sin(90 - A)` with `X = 90 - A`, and `MA_ATN` returns `atan(_ax / _bx)` in degrees (`0..=90`), clearing `C` and `V`. | `pcemu-dev compare` and `pcemu-dev boundary --firmware` on *Puyo Puyo CD* and *Develo Starter Kit*. |
| `PSG_BIOS` (`$E0D8`) & `PSG_DRIVE` (`$E0E1`) | Built-in System Card 3.0 MML music & SFX sequencer (`crates/pcemu-core/src/psg_driver.rs`): `PSG_ON` (`_dh = 0`) enables TIQ (~118 Hz, `reload = $3A`, driven by `$E700`) or VSync mode; `PSG_OFF`/`PSG_INIT`/`PSG_BANK`/`PSG_TRACK`/`PSG_WAVE`/`PSG_ENV`/`PSG_FM`/`PSG_PE`/`PSG_PC` register banks and tables; `PSG_SET`/`PSG_PLAY` (`_dh = $0A/$0B`) start 6-channel BGM or overriding SFX tracks; `PSG_MSTAT`/`PSG_SSTAT` (`_dh = $0C/$0D`) report active channel bitmasks; `PSG_MSTOP`/`PSG_SSTOP`/`PSG_ASTOP`/`PSG_MVOFF`/`PSG_CONT`/`PSG_FDOUT`/`PSG_DCNT` control playback and fade-out; `PSG_DRIVE` steps MML streams, volume envelopes, FM vibrato, pitch envelopes, and percussion scripts into `Psg` using exact A4=440 Hz periods and mathematically synthesized built-in waveforms/envelopes. | `pcemu-dev compare`, `pcemu-dev boundary --firmware --only E0D8`, and `pcemu-dev wav` on *Dungeon Explorer II*, *3x3 Eyes*, *Garou Densetsu Special*, *Hyper Wars*, and *Patlabor*. |
| `GRP_BIOS` (`$E0DB`) | Built-in System Card 3.0 2D bitmap/vector/font graphics subsystem (`crates/pcemu-core/src/grp_bios.rs`) operating on a 256x256 row-major 8x8 planar 4bpp virtual screen at `vram_base` with `_ah`/`_bh` = X and `_al`/`_bl` = Y: `GR_INIT` (`$00`), `GR_VIEW`/`GR_WINDOW`/`GR_CLIP` (`$01`-`$03`), `GR_CLS` (`$04`), `GR_PSET` (`$05`), `GR_POINT` (`$06`), `GR_LINE` (`$07`), `GR_BOX` (`$08`), `GR_BOXF` (`$09`), `GR_CIRCLE` (`$0A`), `GR_PAINT` (`$0B`), `GR_GMODE` (`$0C`), `GR_FSET` (`$0D`, 16x16 vs 12x12), and `GR_PUTC` (`$0E`, rendering Shift-JIS/ASCII glyphs via `font.rs`). | `pcemu-dev compare --only E0DB` (0/1,545 VRAM diffs on *Kid's Station Vol. 2*) and `pcemu-dev shot` on *Kid's Station Vol. 2*, *KO Seiki Beast Sanjuushi*, and *Ultra Box 2-gou*. |
| Direct internal compatibility entry points (`$E3B8`, `$E509`, post-dispatch `$2200`-`$2207`) | Boot initializes `$2200`-`$2207` to the post-dispatch built-in handlers (`$E224`, `$E420`, `$E720`, `$E2D4`) so custom `IRQ1`/`TIQ` handlers that save and chain to the boot vector do not recurse. `$E3B8` aliases `EX_VSYNC` (`JMP $E07B`) and `$E509` runs any queued `$221F` VCE palette transfer and returns via `RTS`. | `pcemu-dev boundary --firmware` and `pcemu-dev shot` on *A.III. - A Ressha de Ikou III*. |

## Known gaps and open items

- Progressive hardware audio fade ramp curves for `$180F` (`CD_FADE` currently latches the control
  register without applying a time-varying volume ramp).
- Exact hardware seek and rotational latency curves for SCSI `READ(6)` and `CD_SEEK` (built-in
  `CD_READ` uses an approximate per-sector VBlank pace scaled by `speed_multiplier`).
