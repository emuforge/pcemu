//! NEC Arcade Card Pro / Duo (2 MB DRAM, 4 auto-incrementing ports, 32-bit shifter).
//!
//! Mapped at hardware page `$FF` offsets `$1A00`–`$1AFF` and direct port windows in physical
//! banks `$40`–`$43`.

use forge_state::{StateIo, Stateful};

/// One of the four Arcade Card memory access ports (`$1A00`, `$1A10`, `$1A20`, `$1A30`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ArcadePort {
    /// 24-bit base address (`0..=0xFF_FFFF`, masked to 21-bit 2 MB DRAM on access).
    pub base: u32,
    /// 16-bit offset register.
    pub offset: u16,
    /// 16-bit auto-increment value.
    pub increment: u16,
    /// Control register (`+9`):
    /// - bit 0: auto-increment enable
    /// - bit 1: add `offset` to `base` when forming effective address
    /// - bit 3: sign-extend `offset`
    /// - bit 4: increment `base` (1) vs `offset` (0)
    /// - bits 6..5: add-offset trigger (`01`=+5 write, `10`=+6 write, `11`=+A write)
    pub control: u8,
}

impl ArcadePort {
    /// Effective 21-bit DRAM address for the next data read or write.
    #[inline(always)]
    fn effective_addr(&self) -> usize {
        let mut addr = self.base;
        if (self.control & 0x02) != 0 {
            let off = if (self.control & 0x08) != 0 {
                i32::from(self.offset as i16) as u32
            } else {
                u32::from(self.offset)
            };
            addr = addr.wrapping_add(off);
        }
        (addr & 0x1F_FFFF) as usize
    }

    /// Applies post-access auto-increment if enabled (`control` bit 0).
    #[inline(always)]
    fn auto_increment(&mut self) {
        if (self.control & 0x01) != 0 {
            if (self.control & 0x10) != 0 {
                self.base = self.base.wrapping_add(u32::from(self.increment)) & 0xFF_FFFF;
            } else {
                self.offset = self.offset.wrapping_add(self.increment);
            }
        }
    }

    /// Adds `offset` into `base` (triggered by `+5`, `+6`, or `+A` according to `control` bits 6..5).
    #[inline(always)]
    fn add_offset(&mut self) {
        let off = if (self.control & 0x08) != 0 {
            i32::from(self.offset as i16) as u32
        } else {
            u32::from(self.offset)
        };
        self.base = self.base.wrapping_add(off) & 0xFF_FFFF;
    }
}

/// Complete state of the NEC Arcade Card (2 MB DRAM + 4 ports + 32-bit shifter).
#[derive(Clone, Debug)]
pub struct ArcadeCard {
    /// Whether the Arcade Card hardware is enabled.
    pub enabled: bool,
    /// 2 MB Arcade Card DRAM.
    pub ram: Vec<u8>,
    /// Four independent address/auto-increment ports.
    pub ports: [ArcadePort; 4],
    /// 32-bit shift/rotate register (`$1AE0`–`$1AE3`).
    pub shift_reg: u32,
    /// Last shift amount written to `$1AE4`.
    pub shift_amount: u8,
    /// Last rotate amount written to `$1AE5`.
    pub rotate_amount: u8,
}

impl Default for ArcadeCard {
    fn default() -> Self {
        Self::new(false)
    }
}

impl ArcadeCard {
    /// Creates an Arcade Card (allocates 2 MB DRAM only when enabled).
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ram: if enabled { vec![0; 0x20_0000] } else { Vec::new() },
            ports: [ArcadePort::default(); 4],
            shift_reg: 0,
            shift_amount: 0,
            rotate_amount: 0,
        }
    }

    /// Resets all Arcade Card ports and clears its 2 MB DRAM.
    pub fn reset(&mut self) {
        self.ram.fill(0);
        self.ports = [ArcadePort::default(); 4];
        self.shift_reg = 0;
        self.shift_amount = 0;
        self.rotate_amount = 0;
    }

    /// Reads one byte from Arcade Card port `port_idx` (`0..=3`, used by `$40..=$43` windows and
    /// `$1A00/$1A01` registers).
    #[inline(always)]
    pub fn read_port_data(&mut self, port_idx: usize) -> u8 {
        if !self.enabled {
            return 0xFF;
        }
        let addr = self.ports[port_idx].effective_addr();
        let val = self.ram[addr];
        self.ports[port_idx].auto_increment();
        val
    }

    /// Writes one byte to Arcade Card port `port_idx` (`0..=3`).
    #[inline(always)]
    pub fn write_port_data(&mut self, port_idx: usize, val: u8) {
        if !self.enabled {
            return;
        }
        let addr = self.ports[port_idx].effective_addr();
        self.ram[addr] = val;
        self.ports[port_idx].auto_increment();
    }

    /// Reads an Arcade Card I/O register (`$1A00`–`$1AFF`).
    pub fn read_io(&mut self, off: u16) -> u8 {
        if !self.enabled {
            return 0xFF;
        }
        match off {
            0x1A00..=0x1A3F => {
                let idx = usize::from((off >> 4) & 3);
                match off & 0x0F {
                    0 | 1 => self.read_port_data(idx),
                    2 => (self.ports[idx].base & 0xFF) as u8,
                    3 => ((self.ports[idx].base >> 8) & 0xFF) as u8,
                    4 => ((self.ports[idx].base >> 16) & 0xFF) as u8,
                    5 => (self.ports[idx].offset & 0xFF) as u8,
                    6 => (self.ports[idx].offset >> 8) as u8,
                    7 => (self.ports[idx].increment & 0xFF) as u8,
                    8 => (self.ports[idx].increment >> 8) as u8,
                    9 => self.ports[idx].control,
                    _ => 0x00,
                }
            }
            0x1AE0 => (self.shift_reg & 0xFF) as u8,
            0x1AE1 => ((self.shift_reg >> 8) & 0xFF) as u8,
            0x1AE2 => ((self.shift_reg >> 16) & 0xFF) as u8,
            0x1AE3 => ((self.shift_reg >> 24) & 0xFF) as u8,
            0x1AE4 => self.shift_amount,
            0x1AE5 => self.rotate_amount,
            0x1AFC | 0x1AFD => 0x00,
            0x1AFE => 0x10, // Version
            0x1AFF => 0x51, // Arcade Card signature byte
            _ => 0xFF,
        }
    }

    /// Writes an Arcade Card I/O register (`$1A00`–`$1AFF`).
    pub fn write_io(&mut self, off: u16, val: u8) {
        if !self.enabled {
            return;
        }
        match off {
            0x1A00..=0x1A3F => {
                let idx = usize::from((off >> 4) & 3);
                let p = &mut self.ports[idx];
                match off & 0x0F {
                    0 | 1 => self.write_port_data(idx, val),
                    2 => p.base = (p.base & 0xFF_FF00) | u32::from(val),
                    3 => p.base = (p.base & 0xFF_00FF) | (u32::from(val) << 8),
                    4 => p.base = (p.base & 0x00_FFFF) | (u32::from(val) << 16),
                    5 => {
                        p.offset = (p.offset & 0xFF00) | u16::from(val);
                        if (p.control & 0x60) == 0x20 {
                            p.add_offset();
                        }
                    }
                    6 => {
                        p.offset = (p.offset & 0x00FF) | (u16::from(val) << 8);
                        if (p.control & 0x60) == 0x40 {
                            p.add_offset();
                        }
                    }
                    7 => p.increment = (p.increment & 0xFF00) | u16::from(val),
                    8 => p.increment = (p.increment & 0x00FF) | (u16::from(val) << 8),
                    9 => p.control = val & 0x7F,
                    0x0A if (p.control & 0x60) == 0x60 => {
                        p.add_offset();
                    }
                    _ => {}
                }
            }
            0x1AE0 => self.shift_reg = (self.shift_reg & 0xFFFF_FF00) | u32::from(val),
            0x1AE1 => self.shift_reg = (self.shift_reg & 0xFFFF_00FF) | (u32::from(val) << 8),
            0x1AE2 => self.shift_reg = (self.shift_reg & 0xFF00_FFFF) | (u32::from(val) << 16),
            0x1AE3 => self.shift_reg = (self.shift_reg & 0x00FF_FFFF) | (u32::from(val) << 24),
            0x1AE4 => {
                self.shift_amount = val;
                let amt = (val & 0x0F) as i8;
                let signed = if amt >= 8 { amt - 16 } else { amt };
                if signed >= 0 {
                    self.shift_reg = self.shift_reg.wrapping_shl(signed as u32);
                } else {
                    self.shift_reg = self.shift_reg.wrapping_shr((-signed) as u32);
                }
            }
            0x1AE5 => {
                self.rotate_amount = val;
                let amt = (val & 0x0F) as i8;
                let signed = if amt >= 8 { amt - 16 } else { amt };
                if signed >= 0 {
                    self.shift_reg = self.shift_reg.rotate_left(signed as u32);
                } else {
                    self.shift_reg = self.shift_reg.rotate_right((-signed) as u32);
                }
            }
            _ => {}
        }
    }
}

impl Stateful for ArcadeCard {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"ARCD", 1, |io, _| {
            self.enabled.state(io);
            if self.enabled {
                if self.ram.len() != 0x20_0000 {
                    self.ram.resize(0x20_0000, 0);
                }
                self.ram.state(io);
                for p in &mut self.ports {
                    p.base.state(io);
                    p.offset.state(io);
                    p.increment.state(io);
                    p.control.state(io);
                }
                self.shift_reg.state(io);
                self.shift_amount.state(io);
                self.rotate_amount.state(io);
            }
        });
    }
}
