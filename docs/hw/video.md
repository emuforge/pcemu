# HuC6270 VDC, HuC6260 VCE, and SuperGrafx HuC6202 VPC

## HuC6260 Video Color Encoder (VCE, `$0400–$07FF`)

- **Palette:** 512 × 9-bit GRB333 entries (`0..=255` for background tiles,
  `256..=511` for sprites and overscan backdrop). Writing or reading `$0405`
  auto-increments the 9-bit Color Table Address (`CTA`).
- **Dot clocks (`$0400` bits 1..0):** `5.37 MHz` (256px), `7.16 MHz` (341px),
  and `10.74 MHz` (512px).
- **Frame length (`$0400` bit 2):** `262` lines (`0`) or `263` lines (`1`).
- **Colorburst strip (`$0400` bit 7):** converts palette output to NTSC
  luminance grayscale.

## HuC6270 Video Display Controller (VDC, `$0000–$03FF`)

- **Memory:** 64 KB (`32,768 × 16-bit`) VRAM and 512-byte (`256 × 16-bit`)
  Sprite Attribute Table Buffer (SATB) holding 64 sprites.
- **Background plane:** Virtual tilemap of `32/64/128 × 32/64` tiles (`MWR`),
  16-bit BAT entries (`12-bit tile index`, `4-bit palette`), 4bpp planar 8×8
  tiles decoded via `forge-planar`.
- **Scroll latching:** `BXR` latches per scanline; `BYR` drives an internal
  incrementing counter that reloads on active line 0 and immediately whenever
  `BYR` is written mid-frame (supporting raster splits and parallax).
- **Sprites:** 64 sprites in SATB (`16/32px` wide × `16/32/64px` tall, X/Y flip,
  foreground/background priority over BG), max 16 × 16px sprite cells per
  scanline (`OR` overflow flag and IRQ) and sprite #0 pixel collision (`CR` flag
  and IRQ).
- **DMA:** Immediate VRAM→VRAM copy on `LENR` high-byte write (`DV` flag/IRQ)
  and VBlank VRAM→SATB transfer triggered by `DVSSR` high-byte write or `DCR.DSR`
  auto-repeat (`DS` flag/IRQ).
- **Interrupts:** Each status flag (`CR`, `OR`, `RR`, `DS`, `DV`, `VD`) only
  latches into the status register when its corresponding interrupt enable bit
  in `CR` or `DCR` is set. Reading port 0 returns status flags and acknowledges
  bits 0..5, lowering `IRQ1`.

## SuperGrafx HuC6202 VPC (`$0008–$000F`)

In SuperGrafx mode, `$0000–$03FF` repeats every 32 bytes: VDC #1 (`$00–$07`),
VPC (`$08–$0F`), and VDC #2 (`$10–$17`). The VPC defines two horizontal windows
(`W1`, `W2`) and four 4-bit region configs selecting VDC #1/#2 enable and layer
priority order, plus register `$0E` to route `ST0`/`ST1`/`ST2` to VDC #1 or #2.
