# HuC6270 VDC, HuC6260 VCE, and SuperGrafx HuC6202 VPC

The PC Engine video pipeline consists of one HuC6270 Video Display Controller (VDC) feeding a
HuC6260 Video Color Encoder (VCE). On the NEC SuperGrafx, a second HuC6270 VDC is added and both
outputs pass through a HuC6202 Video Priority Controller (VPC) before VCE color lookup.

## HuC6270 VDC (`$0000`-`$03FF` in bank `$FF`)

### External I/O ports (`addr & 3`)

| Port | Read | Write |
|---|---|---|
| `0` | Status register (`CR`, `OR`, `RR`, `DS`, `DV`, `VD`, `BSY`); reading clears bits `0..5` and lowers `IRQ1` | Address Register (`AR`, bits `4..0`, selects internal register `0x00`-`0x13`) |
| `1` | `0x00` | Ignored |
| `2` | Low byte of `read_buffer` (`VRR`) | When `AR == 0x02`, updates `VWR`'s low-byte `write_latch`; otherwise writes low byte of `regs[AR]` (without clobbering `write_latch`). Writing `BYR` (`0x08`) immediately updates `byr_counter` |
| `3` | High byte of `read_buffer`; when `AR == 0x02`, prefetches next word at `MARR` and adds `vram_increment()` | Writes high byte of `regs[AR]`; triggers side effects for `MAWR`/`MARR`/`VWR`/`BYR`/`LENR`/`DVSSR` |

Every CPU access to the VDC or VCE accrues +1 CPU wait-state stall cycle (`Hardware::stall_cycles`).
`ST0`, `ST1`, and `ST2` write ports `0`, `2`, and `3` directly without going through `MPR`.

### Internal 16-bit registers (`crates/pcemu-core/src/vdc.rs`)

| Index | Name | Function |
|---|---|---|
| `0x00` | `MAWR` | Memory Address Write Register (VRAM word address for `VWR`) |
| `0x01` | `MARR` | Memory Address Read Register; writing high byte prefetches `vram[MARR & 0x7FFF]` into `read_buffer` and auto-increments `MARR` |
| `0x02` | `VWR` / `VRR` | VRAM Data Write/Read; writing high byte stores `(hi << 8) \| write_latch` to `vram[MAWR & 0x7FFF]` and auto-increments `MAWR` |
| `0x05` | `CR` | Control: bits `0..3` = `CR`/`OR`/`RCR`/`VD` IRQ enables; bit `6` = `SB` (sprites on); bit `7` = `BB` (background on); bits `12..11` = VRAM auto-increment (`1`, `32`, `64`, `128`) |
| `0x06` | `RCR` | Raster Counter Compare (10-bit; `$0040` = first active display scanline) |
| `0x07` | `BXR` | Background X Scroll (10-bit, read per scanline) |
| `0x08` | `BYR` | Background Y Scroll (9-bit); writing either byte immediately reloads `byr_counter` for mid-frame raster splits |
| `0x09` | `MWR` | Memory Access Width: bits `5..4` select BG virtual map width (`32`, `64`, `128` tiles), bit `6` selects height (`32` or `64` tiles) |
| `0x0A` | `HSR` | Horizontal Sync (`HSW` bits `4..0`, `HDS` bits `14..8`) |
| `0x0B` | `HDR` | Horizontal Display (`HDW` bits `6..0`, active width = `(HDW + 1) * 8`, clamped to `512`; `HDE` bits `14..8`) |
| `0x0C` | `VPR` | Vertical Sync/Start (`VSW` bits `4..0`, `VDS` bits `15..8`) |
| `0x0D` | `VDW` | Vertical Display Height (9-bit; active height = `VDW + 1`, clamped to `242`) |
| `0x0E` | `VCR` | Vertical Display End position |
| `0x0F` | `DCR` | DMA Control: `DSC` (bit 0, SATB IRQ), `DVC` (bit 1, VRAM DMA IRQ), `SI_DEC` (bit 2), `DI_DEC` (bit 3), `DSR` (bit 4, auto-repeat SATB every VBlank) |
| `0x10` | `SOUR` | VRAM-to-VRAM DMA source address |
| `0x11` | `DESR` | VRAM-to-VRAM DMA destination address |
| `0x12` | `LENR` | VRAM-to-VRAM DMA length (`LENR + 1` words); writing high byte executes the transfer and latches `DV` if `DCR.DVC` is set |
| `0x13` | `DVSSR` | VRAM-to-SATB source address (256 words); writing high byte schedules SATB transfer at VBlank |

Important hardware rule enforced in `vdc.rs`: status bits `CR`, `OR`, `RR`, `DS`, `DV`, and `VD`
only latch into `status` (and assert `IRQ1`) when their corresponding enable bit in `CR` or `DCR`
is set.

## HuC6260 VCE (`$0400`-`$07FF` in bank `$FF`, mirrored /8)

| Offset (`addr & 7`) | Access | Function |
|---|---|---|
| `0` | Write | Control: bits `1..0` = dot clock (`00` = 5.37 MHz / 256 px, `01` = 7.16 MHz / 341 px, `10`/`11` = 10.74 MHz / 512 px); bit `2` = frame length (`0` = 262 lines, `1` = 263 lines); bit `7` = grayscale / colorburst strip |
| `2` / `3` | Write | Color Table Address (`CTA`) low byte / high bit (`0..=511`) |
| `4` / `5` | Read / Write | 9-bit GRB333 palette data at `cram[CTA]` (`bits 8..6 = G`, `5..3 = R`, `2..0 = B`); reading or writing port `5` auto-increments `CTA` (wrapping at 512) |

`Vce` maintains a precomputed 512-entry `rgba_lut` (`0..=255` background palettes, `256..=511`
sprite palettes and overscan backdrop `lut[256]`) supporting both linear RGB333 expansion and an
optional NTSC composite YUV matrix (`Palette = Composite`).

## SuperGrafx HuC6202 VPC (`$0008`-`$000F`, repeating every 32 bytes in `$0000`-`$03FF`)

In SuperGrafx mode, `$0000`-`$03FF` repeats every 32 bytes: `$00`-`$07` = VDC #1, `$08`-`$0F` =
VPC, and `$10`-`$17` = VDC #2.

| Register (`off & 7`) | Function |
|---|---|
| `0` / `1` | 16-bit `control`: four 4-bit nibbles for `(in_w1 && in_w2)`, `(in_w1 && !in_w2)`, `(!in_w1 && in_w2)`, and `(!in_w1 && !in_w2)`. In each nibble: bit 0 = VDC1 enable, bit 1 = VDC2 enable, bits 3..2 = priority (`0`/`3`: SP1 > BG1 > SP2 > BG2; `1`: SP1 > SP2 > BG1 > BG2; `2`: BG1 > SP2 and BG2 > SP1) |
| `2` / `3` | 10-bit Window 1 threshold (`coord = x + 64 < window1`) |
| `4` / `5` | 10-bit Window 2 threshold (`coord = x + 64 < window2`) |
| `6` (`$0E`) | Bit 0 selects `ST0`/`ST1`/`ST2` destination (`0` = VDC1, `1` = VDC2) |

## Step-by-step walkthrough: rendering one active scanline

1. **Frame start (`scanline == 0`):** `Vdc::start_frame` latches `VSW`, `VDS`, `VDW`, `VCR`,
   `HDS`, and `HDW` from registers.
2. **Timing & IRQs:** At the end of the scanline's 1,365-cycle CPU budget, `Vdc::step_scanline`
   latches horizontal timing, computes `v_start = (VSW + VDS).clamp(14, 48)` and
   `v_end = (v_start + VDW + 1).min(total_lines - 1)`, checks `RCR` (`scanline + 64 - v_start`),
   and at `scanline == v_end` fires `VD` and performs the 256-word VRAM-to-SATB transfer (which
   raises `DS` 4 scanlines later if `DCR.DSC` is set).
3. **Background fetch:** On active lines, `byr_counter` loads `BYR` on `active_y == 0` or
   increments by 1 unless `BYR` was written during the line. For each 8-pixel tile column, the
   16-bit BAT word (`12-bit tile index`, `4-bit subpalette`) locates two 16-byte planar pairs in
   VRAM, decoded into 8 four-bit pixels by `forge_planar::planes4`.
4. **Sprite evaluation:** All 64 SATB entries (`16`/`32` px wide by `16`/`32`/`64` px tall, X/Y
   flip, FG/BG priority) are tested against `active_y`; up to 16 16-pixel sprite cells are drawn
   per scanline (latching `OR` on overflow unless `Remove sprite limit` is enabled), and opaque
   overlap between sprite #0 and any other sprite latches `CR`.
5. **VPC & VCE lookup:** On standard PC Engine, each opaque `VdcPixel` indexes `vce.rgba_lut`
   (transparent pixels use `lut[0]` when display is enabled, or overscan `lut[256]` when
   blanked). On SuperGrafx, `Vpc::mix_pixel` resolves priority between `line1[x]` and `line2[x]`
   before the VCE lookup.

## Sources and known gaps

- **Sources:** Charles MacDonald's `pcetech.txt` / `cgtech.txt` and public PCEdev VDC/VCE/VPC
  descriptions (facts only).
- **Known gaps:** Scanline-level rendering rather than dot-by-dot stepping (mid-scanline `BXR`
  or CRAM changes within a single scanline take effect at scanline granularity); VRAM-to-VRAM DMA
  completes immediately rather than stalling across multiple scanlines (`BSY` duration is not
  timed cycle-by-cycle); exact VCE horizontal/vertical border offsets (`HDS`/`VDS`) are clamped
  to standard visible windows (`256`-`512` x `192`-`242`).
