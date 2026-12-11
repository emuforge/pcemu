//! HuC6270 Video Display Controller (VDC).
//!
//! Emulates the 64 KB (32,768 × 16-bit) VRAM, 512-byte Sprite Attribute Table Buffer (SATB),
//! 20 internal registers, VRAM↔VRAM and VRAM→SATB DMA, raster counter (`RCR`) and VBlank (`VD`)
//! interrupts, background scroll latching (`BYR` counter), and scanline rendering of background
//! tiles (via `forge-planar`) and up to 64 hardware sprites (16 sprite cells per scanline).

use forge_planar::planes4;
use forge_state::{StateIo, Stateful};

/// Status register (`port 0` read) bit masks.
pub mod status {
    /// Sprite #0 collision detected.
    pub const CR: u8 = 0x01;
    /// More than 16 sprite cells on a scanline.
    pub const OR: u8 = 0x02;
    /// Raster counter matched `RCR`.
    pub const RR: u8 = 0x04;
    /// VRAM-to-SATB DMA finished.
    pub const DS: u8 = 0x08;
    /// VRAM-to-VRAM DMA finished.
    pub const DV: u8 = 0x10;
    /// Vertical blanking period reached.
    pub const VD: u8 = 0x20;
    /// VDC busy (active VRAM DMA).
    pub const BSY: u8 = 0x40;
}

/// Control register (`reg 0x05`) bit masks.
pub mod cr {
    /// Sprite #0 collision IRQ enable.
    pub const CR_IRQ: u16 = 0x0001;
    /// Sprite overflow IRQ enable.
    pub const OR_IRQ: u16 = 0x0002;
    /// Raster counter IRQ enable.
    pub const RCR_IRQ: u16 = 0x0004;
    /// Vertical blanking IRQ enable.
    pub const VD_IRQ: u16 = 0x0008;
    /// Sprite display enable.
    pub const SB: u16 = 0x0040;
    /// Background display enable.
    pub const BB: u16 = 0x0080;
}

/// DMA Control Register (`reg 0x0F`) bit masks.
pub mod dcr {
    /// VRAM→SATB DMA completion IRQ enable.
    pub const DSC: u16 = 0x0001;
    /// VRAM→VRAM DMA completion IRQ enable.
    pub const DVC: u16 = 0x0002;
    /// Source address decrement (0 = +1, 1 = -1).
    pub const SI_DEC: u16 = 0x0004;
    /// Destination address decrement (0 = +1, 1 = -1).
    pub const DI_DEC: u16 = 0x0008;
    /// Auto-repeat VRAM→SATB DMA every VBlank.
    pub const DSR: u16 = 0x0010;
}

/// Per-pixel layer output produced by [`Vdc::render_scanline`] for VCE lookup or SuperGrafx VPC
/// compositing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VdcPixel {
    /// 9-bit VCE palette index (`0..=255` BG, `256..=511` sprite, `0` = transparent/overscan).
    pub index: u16,
    /// `true` if this pixel came from an opaque sprite, `false` if from BG or overscan.
    pub is_sprite: bool,
    /// `true` if this pixel is opaque (non-zero color index within its 16-color subpalette).
    pub opaque: bool,
}

/// Complete state of one HuC6270 Video Display Controller.
#[derive(Clone, Debug)]
pub struct Vdc {
    /// Currently selected register index (`0x00..=0x1F`).
    pub ar: u8,
    /// Status register (`bits 0..=6`).
    pub status: u8,
    /// 20 × 16-bit internal registers (`0x00..=0x13`).
    pub regs: [u16; 20],
    /// Low-byte write latch for register writes and `VWR`.
    pub write_latch: u8,
    /// Prefetched VRAM word for `VRR` reads.
    pub read_buffer: u16,
    /// 32,768 × 16-bit words (64 KB) of Video RAM.
    pub vram: Vec<u16>,
    /// 256 × 16-bit words (512 bytes) of Sprite Attribute Table Buffer (64 sprites).
    pub satb: [u16; 256],
    /// Internal active-line background Y scroll counter (reloaded on `BYR` write and `y == 0`).
    pub byr_counter: u16,
    /// Whether `BYR` was written since the previous scanline.
    pub byr_written: bool,
    /// Pending VRAM→SATB transfer scheduled by writing `DVSSR` high byte.
    pub satb_pending: bool,
    /// Active VRAM→VRAM DMA words remaining (0 = idle).
    pub vram_dma_rem: u32,
    /// Master cycles remaining until active VRAM→VRAM DMA finishes.
    pub vram_dma_cycles: u32,
    /// Pending SATB DMA completion countdown in scanlines (fires `DS` shortly after VBlank).
    pub satb_dma_lines: u8,
    /// Current vertical display line counter within the active/blanking frame (`0..=511`).
    pub v_line: u16,
    /// Latched `VSW`, `VDS`, `VDW`, `VCR` for the current frame.
    pub latched_vsw: u16,
    /// Latched vertical display start.
    pub latched_vds: u16,
    /// Latched vertical display height (`VDW & 0x1FF`).
    pub latched_vdw: u16,
    /// Latched vertical display end.
    pub latched_vcr: u16,
    /// Latched horizontal display width in tiles (`HDW & 0x7F`).
    pub latched_hdw: u16,
    /// Latched horizontal display start in tiles (`HDS & 0x7F`).
    pub latched_hds: u16,
    /// Whether this VDC is currently asserting its IRQ line.
    pub irq_pending: bool,
    /// Optional runtime flag lifting the 16 sprite-cells-per-scanline hardware cap (not serialized).
    pub no_sprite_limit: bool,
}

impl Default for Vdc {
    fn default() -> Self {
        Self::new()
    }
}

impl Vdc {
    /// Creates a reset HuC6270 VDC.
    #[must_use]
    pub fn new() -> Self {
        let mut vdc = Self {
            ar: 0,
            status: 0,
            regs: [0; 20],
            write_latch: 0,
            read_buffer: 0,
            vram: vec![0; 0x8000],
            satb: [0; 256],
            byr_counter: 0,
            byr_written: false,
            satb_pending: false,
            vram_dma_rem: 0,
            vram_dma_cycles: 0,
            satb_dma_lines: 0,
            v_line: 0,
            latched_vsw: 2,
            latched_vds: 0x17,
            latched_vdw: 239,
            latched_vcr: 3,
            latched_hdw: 31,
            latched_hds: 2,
            irq_pending: false,
            no_sprite_limit: false,
        };
        vdc.reset();
        vdc
    }

    /// Resets the VDC to power-on register defaults.
    pub fn reset(&mut self) {
        self.ar = 0;
        self.status = 0;
        self.regs = [0; 20];
        // Typical hardware defaults so early frames have valid geometry even before setup.
        self.regs[0x0A] = 0x0202; // HSR: HDS=2, HSW=2
        self.regs[0x0B] = 0x041F; // HDR: HDE=4, HDW=31 (256px)
        self.regs[0x0C] = 0x0F02; // VPR: VDS=15, VSW=2 (v_start=17, fits 240 lines in 262-line frame)
        self.regs[0x0D] = 0x00EF; // VDW: 240 lines
        self.regs[0x0E] = 0x0003; // VCR: 3
        self.write_latch = 0;
        self.read_buffer = 0;
        self.vram.fill(0);
        self.satb.fill(0);
        self.byr_counter = 0;
        self.byr_written = false;
        self.satb_pending = false;
        self.vram_dma_rem = 0;
        self.vram_dma_cycles = 0;
        self.satb_dma_lines = 0;
        self.v_line = 0;
        self.latch_vertical_timing();
        self.latch_horizontal_timing();
        self.irq_pending = false;
    }

    /// Returns the VRAM address auto-increment configured in `CR` bits 12..11.
    #[inline(always)]
    #[must_use]
    pub const fn vram_increment(&self) -> u16 {
        match (self.regs[0x05] >> 11) & 3 {
            0 => 1,
            1 => 32,
            2 => 64,
            _ => 128,
        }
    }

    /// Returns `(map_width_tiles, map_height_tiles)` from `MWR` (`reg 0x09`).
    #[inline(always)]
    #[must_use]
    pub const fn bg_map_size(&self) -> (usize, usize) {
        let mwr = self.regs[0x09];
        let w = match (mwr >> 4) & 3 {
            0 => 32,
            1 => 64,
            _ => 128,
        };
        let h = if (mwr & 0x40) != 0 { 64 } else { 32 };
        (w, h)
    }

    /// Active display width in pixels (`(HDW + 1) * 8`, clamped to 512).
    #[inline(always)]
    #[must_use]
    pub const fn display_width(&self) -> usize {
        let px = (self.latched_hdw as usize + 1) * 8;
        if px > 512 { 512 } else { px }
    }

    /// Active display height in scanlines (`VDW + 1`, clamped to 242).
    #[inline(always)]
    #[must_use]
    pub const fn display_height(&self) -> usize {
        let lines = self.latched_vdw as usize + 1;
        if lines > 242 { 242 } else { lines }
    }

    /// Reads one of the 4 VDC I/O ports (`addr & 3`).
    pub fn read(&mut self, port: u8) -> u8 {
        match port & 3 {
            0 => {
                let s = self.status;
                // Reading port 0 clears interrupt flags (bits 0..=5) and lowers IRQ1.
                self.status &= status::BSY;
                self.irq_pending = false;
                s
            }
            1 => 0x00,
            2 => (self.read_buffer & 0xFF) as u8,
            _ => {
                let hi = (self.read_buffer >> 8) as u8;
                if self.ar == 0x02 {
                    let addr = self.regs[0x01];
                    self.read_buffer = self.vram[usize::from(addr & 0x7FFF)];
                    self.regs[0x01] = addr.wrapping_add(self.vram_increment());
                }
                hi
            }
        }
    }

    /// Writes one of the 4 VDC I/O ports (`addr & 3`).
    pub fn write(&mut self, port: u8, val: u8) {
        match port & 3 {
            0 => {
                self.ar = val & 0x1F;
            }
            1 => {}
            2 => {
                self.write_latch = val;
                let r = usize::from(self.ar);
                if r < 20 && r != 0x02 {
                    self.regs[r] = (self.regs[r] & 0xFF00) | u16::from(val);
                    if r == 0x08 {
                        // Writing BYR low byte updates the internal Y scroll counter.
                        self.byr_counter = self.regs[0x08] & 0x1FF;
                        self.byr_written = true;
                    }
                }
            }
            3 => {
                let r = usize::from(self.ar);
                match r {
                    0x02 => {
                        let word = (u16::from(val) << 8) | u16::from(self.write_latch);
                        let addr = self.regs[0x00];
                        self.vram[usize::from(addr & 0x7FFF)] = word;
                        self.regs[0x00] = addr.wrapping_add(self.vram_increment());
                    }
                    0x01 => {
                        let word = (self.regs[0x01] & 0x00FF) | (u16::from(val) << 8);
                        self.read_buffer = self.vram[usize::from(word & 0x7FFF)];
                        self.regs[0x01] = word.wrapping_add(self.vram_increment());
                    }
                    0x08 => {
                        let word = ((self.regs[0x08] & 0x00FF) | (u16::from(val) << 8)) & 0x1FF;
                        self.regs[0x08] = word;
                        self.byr_counter = word;
                        self.byr_written = true;
                    }
                    0x12 => {
                        self.regs[0x12] = (self.regs[0x12] & 0x00FF) | (u16::from(val) << 8);
                        self.execute_vram_dma();
                    }
                    0x13 => {
                        self.regs[0x13] = (self.regs[0x13] & 0x00FF) | (u16::from(val) << 8);
                        self.satb_pending = true;
                    }
                    r if r < 20 => {
                        self.regs[r] = (self.regs[r] & 0x00FF) | (u16::from(val) << 8);
                    }
                    _ => {}
                }
            }
            _ => unreachable!(),
        }
    }

    fn latch_vertical_timing(&mut self) {
        self.latched_vsw = self.regs[0x0C] & 0x001F;
        self.latched_vds = (self.regs[0x0C] >> 8) & 0x00FF;
        self.latched_vdw = self.regs[0x0D] & 0x01FF;
        self.latched_vcr = self.regs[0x0E] & 0x00FF;
    }

    fn latch_horizontal_timing(&mut self) {
        self.latched_hds = (self.regs[0x0A] >> 8) & 0x007F;
        self.latched_hdw = self.regs[0x0B] & 0x007F;
    }

    /// Runs a VRAM→VRAM DMA transfer triggered by writing `LENR` high byte.
    fn execute_vram_dma(&mut self) {
        let dcr = self.regs[0x0F];
        let src_step: u16 = if (dcr & dcr::SI_DEC) != 0 { 0xFFFF } else { 1 };
        let dst_step: u16 = if (dcr & dcr::DI_DEC) != 0 { 0xFFFF } else { 1 };
        let count = u32::from(self.regs[0x12]) + 1;
        let mut src = self.regs[0x10];
        let mut dst = self.regs[0x11];

        for _ in 0..count {
            let word = if src < 0x8000 { self.vram[usize::from(src)] } else { 0 };
            if dst < 0x8000 {
                self.vram[usize::from(dst)] = word;
            }
            src = src.wrapping_add(src_step);
            dst = dst.wrapping_add(dst_step);
        }

        self.regs[0x10] = src;
        self.regs[0x11] = dst;
        self.regs[0x12] = 0xFFFF;
        if (dcr & dcr::DVC) != 0 {
            self.status |= status::DV;
            self.irq_pending = true;
        }
    }

    /// Performs VRAM→SATB transfer (256 words) at VBlank when scheduled or auto-repeated.
    fn execute_satb_dma(&mut self) {
        let mut src = self.regs[0x13];
        for slot in &mut self.satb {
            *slot = if src < 0x8000 { self.vram[usize::from(src)] } else { 0 };
            src = src.wrapping_add(1);
        }
        self.satb_pending = false;
        self.satb_dma_lines = 4;
    }

    /// Starts a new VCE frame (called at scanline 0 of each frame).
    pub fn start_frame(&mut self) {
        self.latch_vertical_timing();
        self.latch_horizontal_timing();
    }

    /// Advances the VDC by one scanline (`scanline` in `0..262|263`), firing `RCR`, `VD`, and
    /// `DS` interrupts as appropriate, and renders the visible line into `out` if this scanline
    /// falls inside the active display window.
    ///
    /// Returns `Some(active_y)` when `out` was populated for an active scanline.
    pub fn step_scanline(
        &mut self,
        scanline: u16,
        total_lines: u16,
        out: &mut [VdcPixel],
        max_width: usize,
    ) -> Option<usize> {
        self.latch_horizontal_timing();

        if self.satb_dma_lines > 0 {
            self.satb_dma_lines -= 1;
            if self.satb_dma_lines == 0 && (self.regs[0x0F] & dcr::DSC) != 0 {
                self.status |= status::DS;
                self.irq_pending = true;
            }
        }

        // Standard NTSC VCE active window starts around scanline VSW + VDS.
        let v_start = (self.latched_vsw + self.latched_vds).clamp(14, 48);
        let v_height = (self.latched_vdw + 1).min(242);
        let v_end = (v_start + v_height).min(total_lines - 1);

        // Raster counter (`RCR`) is 0x40 on the first active line (`scanline == v_start`).
        // On HuC6270 hardware, status flags (RR/VD/DS/DV/CR/OR) only latch when enabled.
        if scanline + 64 >= v_start {
            let rcr_val = (scanline + 64).saturating_sub(v_start);
            if rcr_val == (self.regs[0x06] & 0x3FF) && (self.regs[0x05] & cr::RCR_IRQ) != 0 {
                self.status |= status::RR;
                self.irq_pending = true;
            }
        }

        // VBlank triggers on the scanline immediately following the last active display line.
        if scanline == v_end {
            if (self.regs[0x05] & cr::VD_IRQ) != 0 {
                self.status |= status::VD;
                self.irq_pending = true;
            }
            if self.satb_pending || (self.regs[0x0F] & dcr::DSR) != 0 {
                self.execute_satb_dma();
            }
        }

        if scanline >= v_start && scanline < v_end {
            let active_y = usize::from(scanline - v_start);
            if active_y == 0 {
                self.byr_counter = self.regs[0x08] & 0x1FF;
            } else if !self.byr_written {
                self.byr_counter = (self.byr_counter + 1) & 0x1FF;
            }
            self.byr_written = false;

            self.render_active_line(active_y, out, max_width);
            Some(active_y)
        } else {
            self.byr_written = false;
            None
        }
    }

    /// Renders one active display scanline (background + sprites) into `out[..max_width]`.
    fn render_active_line(&mut self, active_y: usize, out: &mut [VdcPixel], max_width: usize) {
        let disp_w = self.display_width().min(max_width);
        let blank = VdcPixel { index: 0, is_sprite: false, opaque: false };
        for px in &mut out[..max_width] {
            *px = blank;
        }

        let cr_reg = self.regs[0x05];

        // 1. Background layer (4bpp planar 8x8 tiles via forge-planar).
        if (cr_reg & cr::BB) != 0 {
            let (map_w, map_h) = self.bg_map_size();
            let bxr = usize::from(self.regs[0x07] & 0x3FF);
            let by = usize::from(self.byr_counter & 0x1FF);
            let tile_y = (by >> 3) & (map_h - 1);
            let fine_y = by & 7;
            let row_base = tile_y * map_w;

            let fine_x0 = bxr & 7;
            let mut screen_x = 0usize;
            let mut tile_x = (bxr >> 3) & (map_w - 1);

            while screen_x < disp_w {
                let bat = self.vram[(row_base + tile_x) & 0x7FFF];
                let tile_idx = usize::from(bat & 0x0FFF);
                let pal_base = (bat >> 12) << 4;
                let pat = (tile_idx << 4) + fine_y;
                let w01 = self.vram[pat & 0x7FFF];
                let w23 = self.vram[(pat + 8) & 0x7FFF];
                let dots = planes4([
                    (w01 & 0xFF) as u8,
                    (w01 >> 8) as u8,
                    (w23 & 0xFF) as u8,
                    (w23 >> 8) as u8,
                ])
                .to_le_bytes();

                let start_dot = if screen_x == 0 { fine_x0 } else { 0 };
                for &c in &dots[start_dot..] {
                    if screen_x >= disp_w {
                        break;
                    }
                    if c != 0 {
                        out[screen_x] = VdcPixel {
                            index: pal_base | u16::from(c),
                            is_sprite: false,
                            opaque: true,
                        };
                    }
                    screen_x += 1;
                }
                tile_x = (tile_x + 1) & (map_w - 1);
            }
        }

        // 2. Hardware sprites (64 entries in SATB, max 16 × 16px cells per scanline).
        if (cr_reg & cr::SB) == 0 {
            return;
        }

        // Collect up to 16 sprite cells visible on this scanline in priority order (0..63).
        #[derive(Clone, Copy)]
        struct Cell {
            x: i32,
            pat_addr: usize,
            row_in_cell: usize,
            pal_base: u16,
            fg: bool,
            flip_x: bool,
            is_sprite0: bool,
        }

        let mut cells = [Cell {
            x: 0,
            pat_addr: 0,
            row_in_cell: 0,
            pal_base: 0,
            fg: false,
            flip_x: false,
            is_sprite0: false,
        }; 128];
        let max_cells = if self.no_sprite_limit { 128 } else { 16 };
        let mut cell_count = 0usize;
        let mut overflow = false;

        let line_y = active_y as i32;
        for spr in 0..64usize {
            let base = spr * 4;
            let raw_y = i32::from(self.satb[base] & 0x3FF) - 64;
            let attr = self.satb[base + 3];
            let height: i32 = match (attr >> 12) & 3 {
                0 => 16,
                1 => 32,
                _ => 64,
            };
            if line_y < raw_y || line_y >= raw_y + height {
                continue;
            }

            let raw_x = i32::from(self.satb[base + 1] & 0x3FF) - 32;
            let width_cells = if (attr & 0x0100) != 0 { 2 } else { 1 };
            let flip_x = (attr & 0x0800) != 0;
            let flip_y = (attr & 0x8000) != 0;
            let fg = (attr & 0x0080) != 0;
            let pal_base = 256 + ((attr & 0x000F) << 4);

            // Pattern index masking per HuC6270 hardware rules for multi-cell sprites.
            let mut pat_num = usize::from((self.satb[base + 2] >> 1) & 0x3FF);
            if width_cells == 2 {
                pat_num &= !1;
            }
            match height {
                32 => pat_num &= !2,
                64 => pat_num &= !6,
                _ => {}
            }

            let mut sy = (line_y - raw_y) as usize;
            if flip_y {
                sy = (height as usize - 1) - sy;
            }
            let cell_y = sy >> 4;
            let row_in_cell = sy & 15;

            for cx in 0..width_cells {
                if cell_count >= max_cells {
                    overflow = true;
                    break;
                }
                let pat_cx = if flip_x { width_cells - 1 - cx } else { cx };
                let cell_pat = (pat_num + (cell_y << 1) + pat_cx) & 0x3FF;
                cells[cell_count] = Cell {
                    x: raw_x + (cx as i32) * 16,
                    pat_addr: cell_pat << 6,
                    row_in_cell,
                    pal_base,
                    fg,
                    flip_x,
                    is_sprite0: spr == 0,
                };
                cell_count += 1;
            }
            if overflow {
                break;
            }
        }

        if overflow && (cr_reg & cr::OR_IRQ) != 0 {
            self.status |= status::OR;
            self.irq_pending = true;
        }

        if cell_count == 0 {
            return;
        }

        // Per-pixel sprite occupancy flags: bit 0 = sprite drawn, bit 1 = sprite #0 drawn.
        let mut spr_hit = [0u8; 512];
        let mut collision = false;

        for cell in &cells[..cell_count] {
            let p0 = self.vram[(cell.pat_addr + cell.row_in_cell) & 0x7FFF];
            let p1 = self.vram[(cell.pat_addr + 16 + cell.row_in_cell) & 0x7FFF];
            let p2 = self.vram[(cell.pat_addr + 32 + cell.row_in_cell) & 0x7FFF];
            let p3 = self.vram[(cell.pat_addr + 48 + cell.row_in_cell) & 0x7FFF];

            for px in 0..16i32 {
                let sx = cell.x + px;
                if sx < 0 || (sx as usize) >= disp_w {
                    continue;
                }
                let bit = if cell.flip_x { px as u32 } else { (15 - px) as u32 };
                let c = ((p0 >> bit) & 1)
                    | (((p1 >> bit) & 1) << 1)
                    | (((p2 >> bit) & 1) << 2)
                    | (((p3 >> bit) & 1) << 3);
                if c == 0 {
                    continue;
                }
                let ux = sx as usize;
                let prev = spr_hit[ux];
                if cell.is_sprite0 {
                    spr_hit[ux] |= 3;
                } else {
                    if (prev & 2) != 0 {
                        collision = true;
                    }
                    if (prev & 1) != 0 {
                        continue;
                    }
                    spr_hit[ux] |= 1;
                }
                if cell.fg || !out[ux].opaque {
                    out[ux] = VdcPixel { index: cell.pal_base | c, is_sprite: true, opaque: true };
                }
            }
        }

        if collision && (cr_reg & cr::CR_IRQ) != 0 {
            self.status |= status::CR;
            self.irq_pending = true;
        }
    }
}

impl Stateful for Vdc {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"VDC0", 1, |io, _| {
            self.ar.state(io);
            self.status.state(io);
            for r in &mut self.regs {
                r.state(io);
            }
            self.write_latch.state(io);
            self.read_buffer.state(io);
            if self.vram.len() != 0x8000 {
                self.vram.resize(0x8000, 0);
            }
            for w in &mut self.vram {
                w.state(io);
            }
            for w in &mut self.satb {
                w.state(io);
            }
            self.byr_counter.state(io);
            self.byr_written.state(io);
            self.satb_pending.state(io);
            self.vram_dma_rem.state(io);
            self.vram_dma_cycles.state(io);
            self.satb_dma_lines.state(io);
            self.v_line.state(io);
            self.latched_vsw.state(io);
            self.latched_vds.state(io);
            self.latched_vdw.state(io);
            self.latched_vcr.state(io);
            self.latched_hdw.state(io);
            self.latched_hds.state(io);
            self.irq_pending.state(io);
        });
    }
}
