//! Built-in System Card 3.0 `GRP_BIOS` (`$E0DB`) 2D bitmap/vector/font graphics subsystem.
//!
//! Written from scratch from public PC Engine Super System Card 3.0 ABI specifications and
//! boundary observations on *Kid's Station Vol. 2*, *KO Seiki Beast Sanjuushi*, *PC Engine Fan
//! Special Vol. 1*, *Ultra Box 4-gou*, *Develo Starter Kit*, and *Go! Go! Birdie Chance*.
//! Contains zero bytes from NEC/Hudson's System Card ROM.
//!
//! The virtual 256x256 4bpp bitmap screen lives in VDC VRAM starting at `vram_base` (set by
//! `GR_INIT` `_dh = $00`), laid out in standard row-major 8x8 planar tiles (32 tiles wide per row,
//! 32 rows tall = 16,384 words). Each 8x8 tile occupies 16 words (words 0..8 = planes 0 and 1,
//! words 8..16 = planes 2 and 3). Coordinate parameters follow the System Card 3.0 `GRP_BIOS`
//! register convention where `_ah`/`_bh` hold X and `_al`/`_bl` hold Y.

use forge_state::{StateIo, Stateful};
use pce_huc6280::{Huc6280, flag};

use crate::console::Hardware;
use crate::font;

/// Persistent state of the System Card 3.0 `GRP_BIOS` (`$E0DB`) graphics subsystem.
#[derive(Clone, Debug)]
pub struct GrpBios {
    /// Base VRAM word address of the 256x256 column-major 4bpp bitmap (default `$1000`).
    pub vram_base: u16,
    /// Work/BAT address supplied to `GR_INIT` (`_bx`).
    pub work_addr: u16,
    /// `true` for 12x12 font mode (`GR_FSET` `_al & 1 == 1`), `false` for 16x16.
    pub font_12x12: bool,
    /// Logical draw mode (`0` = replace, `1` = OR, `2` = AND, `3` = XOR).
    pub draw_mode: u8,
    /// Inclusive left X bound of the clipping rectangle.
    pub clip_x0: u8,
    /// Inclusive top Y bound of the clipping rectangle.
    pub clip_y0: u8,
    /// Inclusive right X bound of the clipping rectangle.
    pub clip_x1: u8,
    /// Inclusive bottom Y bound of the clipping rectangle.
    pub clip_y1: u8,
}

impl Default for GrpBios {
    fn default() -> Self {
        Self::new()
    }
}

impl GrpBios {
    /// Creates a freshly initialized `GRP_BIOS` state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            vram_base: 0x1000,
            work_addr: 0x0000,
            font_12x12: false,
            draw_mode: 0,
            clip_x0: 0,
            clip_y0: 0,
            clip_x1: 255,
            clip_y1: 255,
        }
    }

    /// Resets `GRP_BIOS` state to power-on defaults.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Computes `(word0, word2, bit_mask)` in VDC VRAM for virtual bitmap pixel `(x, y)`.
    #[inline]
    fn pixel_addr(&self, x: u8, y: u8) -> (usize, usize, u8) {
        let tx = u16::from(x >> 3);
        let ty = u16::from(y >> 3);
        let py = u16::from(y & 7);
        let tile_idx = ty * 32 + tx;
        let word0 = self.vram_base.wrapping_add(tile_idx * 16 + py) & 0x7FFF;
        let word2 = word0.wrapping_add(8) & 0x7FFF;
        let mask = 0x80u8 >> (x & 7);
        (usize::from(word0), usize::from(word2), mask)
    }

    /// Reads the 4-bit color index (`0..=15`) of pixel `(x, y)` from VDC VRAM.
    #[must_use]
    pub fn get_pixel(&self, vram: &[u16], x: u8, y: u8) -> u8 {
        let (w0, w2, mask) = self.pixel_addr(x, y);
        let p01 = vram[w0];
        let p23 = vram[w2];
        let b0 = u8::from(((p01 & 0xFF) as u8 & mask) != 0);
        let b1 = u8::from((((p01 >> 8) as u8) & mask) != 0);
        let b2 = u8::from(((p23 & 0xFF) as u8 & mask) != 0);
        let b3 = u8::from((((p23 >> 8) as u8) & mask) != 0);
        b0 | (b1 << 1) | (b2 << 2) | (b3 << 3)
    }

    /// Plots a 4-bit pixel at `(x, y)` in VDC VRAM according to `clip_*` and `draw_mode`.
    pub fn put_pixel(&self, vram: &mut [u16], x: u8, y: u8, color: u8) {
        if x < self.clip_x0 || x > self.clip_x1 || y < self.clip_y0 || y > self.clip_y1 {
            return;
        }
        let c = match self.draw_mode & 3 {
            1 => self.get_pixel(vram, x, y) | (color & 0x0F),
            2 => self.get_pixel(vram, x, y) & (color & 0x0F),
            3 => self.get_pixel(vram, x, y) ^ (color & 0x0F),
            _ => color & 0x0F,
        };
        let (w0, w2, mask) = self.pixel_addr(x, y);
        let inv = !mask;
        let mut p0 = (vram[w0] & 0xFF) as u8;
        let mut p1 = (vram[w0] >> 8) as u8;
        let mut p2 = (vram[w2] & 0xFF) as u8;
        let mut p3 = (vram[w2] >> 8) as u8;

        if (c & 1) != 0 {
            p0 |= mask;
        } else {
            p0 &= inv;
        }
        if (c & 2) != 0 {
            p1 |= mask;
        } else {
            p1 &= inv;
        }
        if (c & 4) != 0 {
            p2 |= mask;
        } else {
            p2 &= inv;
        }
        if (c & 8) != 0 {
            p3 |= mask;
        } else {
            p3 &= inv;
        }

        vram[w0] = u16::from(p0) | (u16::from(p1) << 8);
        vram[w2] = u16::from(p2) | (u16::from(p3) << 8);
    }

    /// Draws an integer Bresenham line from `(x0, y0)` to `(x1, y1)`.
    pub fn draw_line(&self, vram: &mut [u16], x0: u8, y0: u8, x1: u8, y1: u8, color: u8) {
        let mut x = i32::from(x0);
        let mut y = i32::from(y0);
        let tx = i32::from(x1);
        let ty = i32::from(y1);
        let dx = (tx - x).abs();
        let sx = if x < tx { 1 } else { -1 };
        let dy = -(ty - y).abs();
        let sy = if y < ty { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.put_pixel(vram, x as u8, y as u8, color);
            if x == tx && y == ty {
                break;
            }
            let e2 = err * 2;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Draws a rectangle outline from `(x0, y0)` to `(x1, y1)`.
    pub fn draw_box(&self, vram: &mut [u16], x0: u8, y0: u8, x1: u8, y1: u8, color: u8) {
        let (lx, rx) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let (ty, by) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        for x in lx..=rx {
            self.put_pixel(vram, x, ty, color);
            self.put_pixel(vram, x, by, color);
        }
        for y in ty..=by {
            self.put_pixel(vram, lx, y, color);
            self.put_pixel(vram, rx, y, color);
        }
    }

    /// Draws a filled rectangle from `(x0, y0)` to `(x1, y1)`.
    pub fn draw_boxf(&self, vram: &mut [u16], x0: u8, y0: u8, x1: u8, y1: u8, color: u8) {
        let (lx, rx) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let (ty, by) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        for y in ty..=by {
            for x in lx..=rx {
                self.put_pixel(vram, x, y, color);
            }
        }
    }

    /// Draws a midpoint circle centered at `(cx, cy)` with radius `r`.
    pub fn draw_circle(&self, vram: &mut [u16], cx: u8, cy: u8, r: u8, color: u8) {
        let cxi = i32::from(cx);
        let cyi = i32::from(cy);
        let mut x = i32::from(r);
        let mut y = 0i32;
        let mut err = 1 - x;
        let mut plot = |px: i32, py: i32| {
            if (0..=255).contains(&px) && (0..=255).contains(&py) {
                self.put_pixel(vram, px as u8, py as u8, color);
            }
        };
        while x >= y {
            plot(cxi + x, cyi + y);
            plot(cxi + y, cyi + x);
            plot(cxi - y, cyi + x);
            plot(cxi - x, cyi + y);
            plot(cxi - x, cyi - y);
            plot(cxi - y, cyi - x);
            plot(cxi + y, cyi - x);
            plot(cxi + x, cyi - y);
            y += 1;
            if err < 0 {
                err += 2 * y + 1;
            } else {
                x -= 1;
                err += 2 * (y - x) + 1;
            }
        }
    }

    /// Performs an iterative boundary/region flood fill starting at `(sx, sy)`.
    pub fn paint(&self, vram: &mut [u16], sx: u8, sy: u8, fill: u8, border: u8) {
        let fill = fill & 0x0F;
        let border = border & 0x0F;
        let start = self.get_pixel(vram, sx, sy);
        if start == fill || (border != fill && start == border) {
            return;
        }
        let use_border = border != fill;
        let mut stack = vec![(sx, sy)];
        let mut visited = vec![false; 256 * 256];
        while let Some((x, y)) = stack.pop() {
            if x < self.clip_x0 || x > self.clip_x1 || y < self.clip_y0 || y > self.clip_y1 {
                continue;
            }
            let idx = (usize::from(y) << 8) | usize::from(x);
            if visited[idx] {
                continue;
            }
            let cur = self.get_pixel(vram, x, y);
            if use_border {
                if cur == border || cur == fill {
                    continue;
                }
            } else if cur != start {
                continue;
            }
            visited[idx] = true;
            self.put_pixel(vram, x, y, fill);
            if x > self.clip_x0 {
                stack.push((x - 1, y));
            }
            if x < self.clip_x1 {
                stack.push((x + 1, y));
            }
            if y > self.clip_y0 {
                stack.push((x, y - 1));
            }
            if y < self.clip_y1 {
                stack.push((x, y + 1));
            }
        }
    }

    /// Clears the entire 256x256 virtual bitmap screen at `vram_base` to solid 4-bit `color`.
    pub fn clear_screen(&self, vram: &mut [u16], color: u8) {
        let c = color & 0x0F;
        let p0 = if (c & 1) != 0 { 0xFFu16 } else { 0x00 };
        let p1 = if (c & 2) != 0 { 0xFF00u16 } else { 0x00 };
        let p2 = if (c & 4) != 0 { 0xFFu16 } else { 0x00 };
        let p3 = if (c & 8) != 0 { 0xFF00u16 } else { 0x00 };
        let w01 = p0 | p1;
        let w23 = p2 | p3;
        for tile in 0..1024u16 {
            let base = self.vram_base.wrapping_add(tile * 16);
            for row in 0..8u16 {
                vram[usize::from(base.wrapping_add(row) & 0x7FFF)] = w01;
                vram[usize::from(base.wrapping_add(row + 8) & 0x7FFF)] = w23;
            }
        }
    }

    /// Renders a 12x12 or 16x16 Shift-JIS/ASCII glyph onto the virtual bitmap at `(x, y)`.
    pub fn draw_glyph(&self, vram: &mut [u16], x: u8, y: u8, code: u16, color_byte: u8) {
        let fg = color_byte & 0x0F;
        let bg = (color_byte >> 4) & 0x0F;
        let draw_bg = bg != 0;
        if self.font_12x12 {
            let glyph = font::render_12x12(code);
            for row in 0..12usize {
                let bits = u16::from_be_bytes([glyph[row * 2], glyph[row * 2 + 1]]);
                let py = y.wrapping_add(row as u8);
                for col in 0..12usize {
                    let px = x.wrapping_add(col as u8);
                    if (bits & (0x8000 >> col)) != 0 {
                        self.put_pixel(vram, px, py, fg);
                    } else if draw_bg {
                        self.put_pixel(vram, px, py, bg);
                    }
                }
            }
        } else {
            let glyph = font::render_16x16(code);
            for row in 0..16usize {
                let bits = u16::from_be_bytes([glyph[row * 2], glyph[row * 2 + 1]]);
                let py = y.wrapping_add(row as u8);
                for col in 0..16usize {
                    let px = x.wrapping_add(col as u8);
                    if (bits & (0x8000 >> col)) != 0 {
                        self.put_pixel(vram, px, py, fg);
                    } else if draw_bg {
                        self.put_pixel(vram, px, py, bg);
                    }
                }
            }
        }
    }
}

impl Stateful for GrpBios {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"GRPB", 1, |io, _| {
            self.vram_base.state(io);
            self.work_addr.state(io);
            self.font_12x12.state(io);
            self.draw_mode.state(io);
            self.clip_x0.state(io);
            self.clip_y0.state(io);
            self.clip_x1.state(io);
            self.clip_y1.state(io);
        });
    }
}

/// Dispatches `GRP_BIOS` (`$E0DB`, entry 73) according to `_dh` (`$20FF`).
pub(crate) fn dispatch(cpu: &mut Huc6280, hw: &mut Hardware) {
    let al = hw.ram[0x00F8];
    let ah = hw.ram[0x00F9];
    let bl = hw.ram[0x00FA];
    let bh = hw.ram[0x00FB];
    let cl = hw.ram[0x00FC];
    let dl = hw.ram[0x00FE];
    let dh = hw.ram[0x00FF];
    let ax = u16::from_le_bytes([al, ah]);
    let bx = u16::from_le_bytes([bl, bh]);

    let ret_a = cpu.mpr[6];
    let mut set_carry = false;

    match dh {
        // $00: GR_INIT - set VRAM base (_ax) and work address (_bx), reset clip rectangle.
        0x00 => {
            hw.grp_bios.vram_base = ax;
            hw.grp_bios.work_addr = bx;
            hw.grp_bios.clip_x0 = 0;
            hw.grp_bios.clip_y0 = 0;
            hw.grp_bios.clip_x1 = 255;
            hw.grp_bios.clip_y1 = 255;
            hw.ram[0x00E4] = bl;
            hw.ram[0x00E5] = bh;
            hw.ram[0x0617] = ah;
            cpu.x = 0x00;
        }
        // $01..=$03: GR_VIEW / GR_WINDOW / GR_CLIP - configure clipping rectangle.
        0x01..=0x03 => {
            let (x0, x1) = if ah <= bh { (ah, bh) } else { (bh, ah) };
            let (y0, y1) = if al <= bl { (al, bl) } else { (bl, al) };
            hw.grp_bios.clip_x0 = x0;
            hw.grp_bios.clip_y0 = y0;
            hw.grp_bios.clip_x1 = x1;
            hw.grp_bios.clip_y1 = y1;
            cpu.x = 0x00;
        }
        // $04: GR_CLS - clear virtual bitmap screen in VRAM to color _al.
        0x04 => {
            hw.grp_bios.clear_screen(&mut hw.vdc.vram, al);
            cpu.x = 0x00;
        }
        // $05: GR_PSET - plot pixel (x=_ah, y=_al) in color _dl.
        0x05 => {
            hw.grp_bios.put_pixel(&mut hw.vdc.vram, ah, al, dl);
        }
        // $06: GR_POINT - read pixel (x=_ah, y=_al) color into X.
        0x06 => {
            cpu.x = hw.grp_bios.get_pixel(&hw.vdc.vram, ah, al);
        }
        // $07: GR_LINE - draw Bresenham line (x0=_ah, y0=_al)-(x1=_bh, y1=_bl) in color _dl.
        0x07 => {
            hw.grp_bios.draw_line(&mut hw.vdc.vram, ah, al, bh, bl, dl);
        }
        // $08: GR_BOX - draw rectangle outline (x0=_ah, y0=_al)-(x1=_bh, y1=_bl) in color _dl.
        0x08 => {
            hw.grp_bios.draw_box(&mut hw.vdc.vram, ah, al, bh, bl, dl);
        }
        // $09: GR_BOXF - draw filled rectangle (x0=_ah, y0=_al)-(x1=_bh, y1=_bl) in color _dl.
        0x09 => {
            hw.grp_bios.draw_boxf(&mut hw.vdc.vram, ah, al, bh, bl, dl);
        }
        // $0A: GR_CIRCLE - draw circle at (cx=_ah, cy=_al) radius _bl in color _dl.
        0x0A => {
            hw.grp_bios.draw_circle(&mut hw.vdc.vram, ah, al, bl, dl);
        }
        // $0B: GR_PAINT - flood fill from (x=_ah, y=_al) with color _dl bounded by _cl.
        0x0B => {
            hw.grp_bios.paint(&mut hw.vdc.vram, ah, al, dl, cl);
        }
        // $0C: GR_GMODE / GR_VSET - set draw mode.
        0x0C => {
            hw.grp_bios.draw_mode = al & 0x03;
            cpu.x = 0x0B;
        }
        // $0D: GR_FSET - select 16x16 (_al=0) or 12x12 (_al=1) font mode.
        0x0D => {
            hw.grp_bios.font_12x12 = (al & 0x01) != 0;
            hw.ram[0x0618] = al;
            cpu.x = 0x1A;
        }
        // $0E: GR_PUTC - render Shift-JIS/ASCII glyph _bx at (x=_ah, y=_al) in color _dl.
        0x0E => {
            hw.grp_bios.draw_glyph(&mut hw.vdc.vram, ah, al, bx, dl);
            let mode = u8::from(hw.grp_bios.font_12x12);
            hw.ram[0x00FF] = mode;
            cpu.x = if hw.grp_bios.font_12x12 { 0x18 } else { 0x20 };
            cpu.y = 0x02;
            set_carry = true;
        }
        _ => {
            cpu.x = 0x00;
        }
    }

    cpu.a = ret_a;
    if set_carry {
        cpu.p |= flag::C;
    } else {
        cpu.p &= !flag::C;
    }
    cpu.p &= !(flag::N | flag::Z);
    if ret_a == 0 {
        cpu.p |= flag::Z;
    }
    if (ret_a & 0x80) != 0 {
        cpu.p |= flag::N;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grp_bios_pixel_addressing_matches_row_major_vram_layout() {
        let grp = GrpBios::new(); // vram_base = $1000 (byte offset $2000)
        let mut vram = vec![0u16; 0x8000];

        // Pixel (x=205=$CD, y=5) with color 5 (planes 0 and 2) writes tile 25, row 5:
        // VRAM word $1195 (byte $232A) and word $119D (byte $233A), bit 2 (0x80 >> 5 = 0x04).
        grp.put_pixel(&mut vram, 0xCD, 5, 0x05);
        assert_eq!(vram[0x1195] & 0xFF, 0x04);
        assert_eq!(vram[0x1195] >> 8, 0x00);
        assert_eq!(vram[0x119D] & 0xFF, 0x04);
        assert_eq!(vram[0x119D] >> 8, 0x00);
        assert_eq!(grp.get_pixel(&vram, 0xCD, 5), 0x05);

        // Pixel (x=206=$CE, y=5) lies in the same tile 25, row 5 (byte $232A), bit 1 (0x02).
        grp.put_pixel(&mut vram, 0xCE, 5, 0x05);
        assert_eq!(vram[0x1195] & 0xFF, 0x06);
        assert_eq!(vram[0x119D] & 0xFF, 0x06);

        // Pixel (x=0, y=8) lies in row 1 (tile 32 = word $1000 + 32*16 = $1200, byte $2400).
        grp.put_pixel(&mut vram, 0, 8, 0x0F);
        assert_eq!(vram[0x1200], 0x8080);
        assert_eq!(vram[0x1208], 0x8080);
        assert_eq!(grp.get_pixel(&vram, 0, 8), 0x0F);

        // Bresenham line and boxf draw expected endpoints and interior.
        grp.draw_line(&mut vram, 10, 10, 14, 14, 0x0A);
        for d in 0..=4u8 {
            assert_eq!(grp.get_pixel(&vram, 10 + d, 10 + d), 0x0A);
        }
        grp.draw_boxf(&mut vram, 20, 20, 22, 22, 0x03);
        assert_eq!(grp.get_pixel(&vram, 21, 21), 0x03);
    }
}
