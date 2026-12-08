//! SuperGrafx HuC6202 Video Priority Controller (VPC).
//!
//! Combines the pixel outputs of two HuC6270 VDCs using two configurable horizontal windows
//! (`W1` and `W2`) and four 4-bit region priority descriptors (`CR` bits 0..15), and routes
//! HuC6280 `ST0`/`ST1`/`ST2` direct writes to either VDC #1 or VDC #2.

use forge_state::{StateIo, Stateful};

use crate::vdc::VdcPixel;

/// Complete state of the SuperGrafx HuC6202 Video Priority Controller.
#[derive(Clone, Debug)]
pub struct Vpc {
    /// 16-bit window control register (`$08` low, `$09` high).
    ///
    /// Four 4-bit nibbles correspond to window combinations:
    /// - nibble 0 (`bits 3..0`): inside W1 and W2 (`in_w1 && in_w2`)
    /// - nibble 1 (`bits 7..4`): inside W1 only (`in_w1 && !in_w2`)
    /// - nibble 2 (`bits 11..8`): inside W2 only (`!in_w1 && in_w2`)
    /// - nibble 3 (`bits 15..12`): outside both windows (`!in_w1 && !in_w2`)
    pub control: u16,
    /// 10-bit Window 1 width threshold (`$0A`–`$0B`).
    pub window1: u16,
    /// 10-bit Window 2 width threshold (`$0C`–`$0D`).
    pub window2: u16,
    /// `ST0`/`ST1`/`ST2` destination select (`$0E` bit 0: `false` = VDC1, `true` = VDC2).
    pub st_vdc2: bool,
}

impl Default for Vpc {
    fn default() -> Self {
        Self::new()
    }
}

impl Vpc {
    /// Creates a reset VPC (both VDCs enabled in all regions, `ST0`/`ST1`/`ST2` -> VDC1).
    #[must_use]
    pub fn new() -> Self {
        Self { control: 0x1111, window1: 0, window2: 0, st_vdc2: false }
    }

    /// Resets the VPC to power-on state.
    pub fn reset(&mut self) {
        self.control = 0x1111;
        self.window1 = 0;
        self.window2 = 0;
        self.st_vdc2 = false;
    }

    /// Reads a VPC register (`$08`..=`$0F`).
    #[must_use]
    pub fn read(&self, reg: u8) -> u8 {
        match reg & 7 {
            0 => (self.control & 0xFF) as u8,
            1 => (self.control >> 8) as u8,
            2 => (self.window1 & 0xFF) as u8,
            3 => ((self.window1 >> 8) & 0x03) as u8,
            4 => (self.window2 & 0xFF) as u8,
            5 => ((self.window2 >> 8) & 0x03) as u8,
            6 => u8::from(self.st_vdc2),
            _ => 0xFF,
        }
    }

    /// Writes a VPC register (`$08`..=`$0F`).
    pub fn write(&mut self, reg: u8, val: u8) {
        match reg & 7 {
            0 => self.control = (self.control & 0xFF00) | u16::from(val),
            1 => self.control = (self.control & 0x00FF) | (u16::from(val) << 8),
            2 => self.window1 = (self.window1 & 0x0300) | u16::from(val),
            3 => self.window1 = (self.window1 & 0x00FF) | (u16::from(val & 3) << 8),
            4 => self.window2 = (self.window2 & 0x0300) | u16::from(val),
            5 => self.window2 = (self.window2 & 0x00FF) | (u16::from(val & 3) << 8),
            6 => self.st_vdc2 = (val & 1) != 0,
            _ => {}
        }
    }

    /// Composites one pixel at horizontal display coordinate `x` from `vdc1` and `vdc2` into a
    /// 9-bit VCE palette index.
    #[inline(always)]
    #[must_use]
    pub fn mix_pixel(&self, x: usize, p1: VdcPixel, p2: VdcPixel) -> u16 {
        // VPC window comparisons use display coordinate + 64 (0x40).
        let coord = (x as u16).saturating_add(64);
        let in_w1 = coord < self.window1;
        let in_w2 = coord < self.window2;
        let shift = match (in_w1, in_w2) {
            (true, true) => 0,
            (true, false) => 4,
            (false, true) => 8,
            (false, false) => 12,
        };
        let cfg = ((self.control >> shift) & 0x0F) as u8;
        let en1 = (cfg & 1) != 0;
        let en2 = (cfg & 2) != 0;
        let prio = (cfg >> 2) & 3;

        let a = if en1 && p1.opaque { Some(p1) } else { None };
        let b = if en2 && p2.opaque { Some(p2) } else { None };

        match (a, b) {
            (None, None) => 0,
            (Some(v1), None) => v1.index,
            (None, Some(v2)) => v2.index,
            (Some(v1), Some(v2)) => match prio {
                // Mode 0 / 3: SP1 > BG1 > SP2 > BG2 (VDC1 always ahead of VDC2).
                0 | 3 => v1.index,
                // Mode 1: SP1 > SP2 > BG1 > BG2 (VDC2 sprites beat VDC1 BG).
                1 => {
                    if !v1.is_sprite && v2.is_sprite {
                        v2.index
                    } else {
                        v1.index
                    }
                }
                // Mode 2: VDC1 BG beats VDC2 SP, VDC2 BG beats VDC1 SP.
                _ => {
                    if v1.is_sprite && !v2.is_sprite {
                        v2.index
                    } else {
                        v1.index
                    }
                }
            },
        }
    }
}

impl Stateful for Vpc {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"VPC0", 1, |io, _| {
            self.control.state(io);
            self.window1.state(io);
            self.window2.state(io);
            self.st_vdc2.state(io);
        });
    }
}
