//! HuCard ROM loading, copier-header stripping, US bit-swap detection, mirroring, special mappers
//! (Street Fighter II' 2.5 MB bank switcher, Populous 32 KB on-card RAM), and 2 KB BRAM.

use forge_state::{StateIo, Stateful};

/// HuCard hardware mapper type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mapper {
    /// Standard HuCard (<= 256 KB, 512 KB, or 1 MB).
    Standard,
    /// 384 KB HuCard (first 256 KB + 128 KB mirrored at `$20..=$3F` and `$60..=$7F`).
    Rom384K,
    /// 768 KB HuCard (first 512 KB + 256 KB mirrored at `$40..=$7F`).
    Rom768K,
    /// Street Fighter II' Champion Edition 2.5 MB bank-switched HuCard (`$1FF0`–`$1FF3`).
    Sf2,
    /// Populous 512 KB HuCard with 32 KB writable RAM at banks `$40..=$43`.
    Populous,
}

impl Mapper {
    /// Human-readable hardware board name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Standard => "Standard HuCard",
            Self::Rom384K => "384 KB HuCard",
            Self::Rom768K => "768 KB HuCard",
            Self::Sf2 => "SF2 2.5 MB Mapper",
            Self::Populous => "Populous 32 KB RAM",
        }
    }
}

/// Strips an optional 512-byte copier header (e.g. Super Magic Drive / MagicEngine).
#[must_use]
pub fn strip_header(raw: &[u8]) -> &[u8] {
    if raw.len() > 512 && raw.len() % 8192 == 512 { &raw[512..] } else { raw }
}

/// Checks whether a ROM image appears to be US TurboGrafx-16 data-bus bit-swapped (`D0↔D7`, etc.).
fn looks_bit_swapped(rom: &[u8]) -> bool {
    if rom.len() < 0x2000 {
        return false;
    }
    let reset_raw = u16::from_le_bytes([rom[0x1FFE], rom[0x1FFF]]);
    let reset_rev = u16::from_le_bytes([rom[0x1FFE].reverse_bits(), rom[0x1FFF].reverse_bits()]);
    let raw_valid = (0xE000..0xFFF0).contains(&reset_raw);
    let rev_valid = (0xE000..0xFFF0).contains(&reset_rev);
    !raw_valid && rev_valid
}

/// Loaded HuCard ROM and optional on-card mapper state.
#[derive(Clone, Debug)]
pub struct HuCard {
    /// Unswapped, headerless ROM bytes.
    pub rom: Vec<u8>,
    /// Detected mapper / board layout.
    pub mapper: Mapper,
    /// Active 512 KB upper bank for [`Mapper::Sf2`] (`0..=3`).
    pub sf2_bank: u8,
    /// 32 KB on-card RAM for [`Mapper::Populous`] (banks `$40..=$43`).
    pub card_ram: Vec<u8>,
    /// Whether the input file was detected as US bit-swapped.
    pub bit_swapped: bool,
    /// Precomputed byte offset into `rom` for each 8 KB physical bank `$00..=$7F`, or `usize::MAX`
    /// when reads must take the slow path (Populous RAM, unmapped SF2 bank, or unaligned ROM).
    bank_bases: [usize; 128],
}

impl HuCard {
    /// Parses a HuCard image (stripping any 512-byte copier header and undoing US bit-swapping).
    ///
    /// # Errors
    /// Returns an error if the image is smaller than one 8 KB bank.
    pub fn load(raw: &[u8]) -> Result<Self, String> {
        let stripped = strip_header(raw);
        if stripped.len() < 0x2000 {
            return Err("HuCard image is smaller than 8 KB".into());
        }

        let bit_swapped = looks_bit_swapped(stripped);
        let rom: Vec<u8> = if bit_swapped {
            stripped.iter().map(|b| b.reverse_bits()).collect()
        } else {
            stripped.to_vec()
        };

        let mapper = match rom.len() {
            0x06_0000 => Mapper::Rom384K,
            0x0C_0000 => Mapper::Rom768K,
            len if len > 0x10_0000 => Mapper::Sf2,
            0x08_0000 if rom.len() >= 0x1F30 && &rom[0x1F26..0x1F2E] == b"POPULOUS" => {
                Mapper::Populous
            }
            _ => Mapper::Standard,
        };

        let card_ram = if mapper == Mapper::Populous { vec![0; 0x8000] } else { Vec::new() };

        let mut card =
            Self { rom, mapper, sf2_bank: 0, card_ram, bit_swapped, bank_bases: [usize::MAX; 128] };
        card.rebuild_banks();
        Ok(card)
    }

    /// Recomputes the 128-entry 8 KB bank offset table for fast direct ROM reads.
    pub(crate) fn rebuild_banks(&mut self) {
        let len = self.rom.len();
        self.bank_bases.fill(usize::MAX);
        if len < 0x2000 || !len.is_multiple_of(0x2000) {
            return;
        }
        for (bank, slot) in self.bank_bases.iter_mut().enumerate() {
            let addr = bank << 13;
            let off = match self.mapper {
                Mapper::Rom384K => {
                    if addr < 0x8_0000 {
                        addr & 0x3_FFFF
                    } else {
                        0x4_0000 + (addr & 0x1_FFFF)
                    }
                }
                Mapper::Rom768K => {
                    if addr < 0x8_0000 {
                        addr
                    } else {
                        0x8_0000 + (addr & 0x3_FFFF)
                    }
                }
                Mapper::Sf2 => {
                    if addr < 0x8_0000 {
                        addr
                    } else {
                        let o =
                            0x8_0000 + usize::from(self.sf2_bank) * 0x8_0000 + (addr & 0x7_FFFF);
                        if o + 0x2000 <= len { o } else { usize::MAX }
                    }
                }
                Mapper::Populous => {
                    if (0x8_0000..0x8_8000).contains(&addr) {
                        usize::MAX
                    } else {
                        addr % len
                    }
                }
                Mapper::Standard => {
                    if len.is_power_of_two() {
                        addr & (len - 1)
                    } else {
                        addr % len
                    }
                }
            };
            if off != usize::MAX && off + 0x2000 <= len {
                *slot = off;
            }
        }
    }

    /// Fast direct read from a precomputed 8 KB ROM bank, or `None` if slow handling is needed.
    #[inline(always)]
    #[must_use]
    pub fn read_bank_fast(&self, bank: usize, off: usize) -> Option<u8> {
        let base = *self.bank_bases.get(bank)?;
        if base != usize::MAX { Some(self.rom[base + off]) } else { None }
    }

    /// Returns 4 contiguous bytes from a precomputed 8 KB ROM bank when they stay inside one bank.
    #[inline(always)]
    #[must_use]
    pub fn bank_ahead(&self, bank: usize, off: usize) -> Option<&[u8; 4]> {
        if off > 0x2000 - 4 {
            return None;
        }
        let base = *self.bank_bases.get(bank)?;
        if base == usize::MAX {
            return None;
        }
        self.rom.get(base + off..)?.first_chunk()
    }

    /// Resets mapper registers (e.g. SF2 bank) without erasing ROM.
    pub fn reset(&mut self) {
        self.sf2_bank = 0;
        self.card_ram.fill(0);
        self.rebuild_banks();
    }

    /// Reads one byte from HuCard space (`phys` in `0x00_0000..=0x0F_FFFF`, banks `$00..=$7F`).
    #[inline(always)]
    #[must_use]
    pub fn read(&self, phys: u32) -> u8 {
        let addr = (phys & 0x0F_FFFF) as usize;
        match self.mapper {
            Mapper::Rom384K => {
                // 384 KB dual-chip HuCard (A19 selects chip):
                // 0x00000..0x7FFFF (banks $00..=$3F) -> 256 KB chip #1 mirrored twice
                // 0x80000..0xFFFFF (banks $40..=$7F) -> 128 KB chip #2 mirrored four times
                let off =
                    if addr < 0x8_0000 { addr & 0x3_FFFF } else { 0x4_0000 + (addr & 0x1_FFFF) };
                self.rom[off]
            }
            Mapper::Rom768K => {
                // 768 KB:
                // 0x00000..0x7FFFF -> ROM 0x00000..0x7FFFF
                // 0x80000..0xBFFFF -> ROM 0x80000..0xBFFFF
                // 0xC0000..0xFFFFF -> ROM 0x80000..0xBFFFF (mirror of upper 256 KB)
                let off = if addr < 0x8_0000 { addr } else { 0x8_0000 + (addr & 0x3_FFFF) };
                self.rom[off]
            }
            Mapper::Sf2 => {
                if addr < 0x8_0000 {
                    self.rom[addr]
                } else {
                    let off = 0x8_0000 + usize::from(self.sf2_bank) * 0x8_0000 + (addr & 0x7_FFFF);
                    self.rom.get(off).copied().unwrap_or(0xFF)
                }
            }
            Mapper::Populous => {
                if (0x8_0000..0x8_8000).contains(&addr) {
                    self.card_ram[addr - 0x8_0000]
                } else {
                    self.rom[addr % self.rom.len()]
                }
            }
            Mapper::Standard => {
                let len = self.rom.len();
                if len.is_power_of_two() {
                    self.rom[addr & (len - 1)]
                } else {
                    self.rom[addr % len]
                }
            }
        }
    }

    /// Writes one byte to HuCard space (`phys` in `0x00_0000..=0x0F_FFFF`).
    #[inline(always)]
    pub fn write(&mut self, phys: u32, val: u8) {
        let addr = (phys & 0x0F_FFFF) as usize;
        match self.mapper {
            Mapper::Sf2 if (addr & 0x1FFC) == 0x1FF0 => {
                let bank = (addr & 3) as u8;
                if self.sf2_bank != bank {
                    self.sf2_bank = bank;
                    self.rebuild_banks();
                }
            }
            Mapper::Populous if (0x8_0000..0x8_8000).contains(&addr) => {
                self.card_ram[addr - 0x8_0000] = val;
            }
            _ => {}
        }
    }
}

impl Stateful for HuCard {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"CARD", 1, |io, _| {
            self.sf2_bank.state(io);
            let mut has_ram = !self.card_ram.is_empty();
            has_ram.state(io);
            if has_ram {
                if self.card_ram.len() != 0x8000 {
                    self.card_ram.resize(0x8000, 0);
                }
                self.card_ram.state(io);
            }
        });
        self.rebuild_banks();
    }
}

/// 2 KB battery-backed Backup RAM (BRAM, physical bank `$F7`).
#[derive(Clone, Debug)]
pub struct Bram {
    /// 2048 bytes of persistent backup memory.
    pub data: [u8; 2048],
    /// Whether BRAM reads/writes are currently unlocked (`$1807` bit 7).
    pub unlocked: bool,
    /// Whether BRAM was written since load (so front ends know whether to persist).
    pub dirty: bool,
}

impl Default for Bram {
    fn default() -> Self {
        Self::new()
    }
}

impl Bram {
    /// Creates freshly formatted 2 KB BRAM with the standard PC Engine `"HUBM"` filesystem header.
    #[must_use]
    pub fn new() -> Self {
        let mut bram = Self { data: [0; 2048], unlocked: false, dirty: false };
        bram.format_default();
        bram
    }

    /// Writes the standard 16-byte PC Engine BRAM header (`"HUBM"`).
    pub fn format_default(&mut self) {
        self.data.fill(0);
        // Header: "HUBM", end pointer $8800, free space pointer $8010, reserved zeros.
        self.data[0..8].copy_from_slice(&[b'H', b'U', b'B', b'M', 0x00, 0x88, 0x10, 0x80]);
    }

    /// Loads external 2 KB save data into BRAM.
    pub fn load_bytes(&mut self, bytes: &[u8]) {
        if bytes.len() == self.data.len() {
            self.data.copy_from_slice(bytes);
            self.dirty = false;
        }
    }

    /// Reads one byte from physical bank `$F7` (`0x1EE000..=0x1EFFFF`).
    #[inline(always)]
    #[must_use]
    pub fn read(&self, offset: u16) -> u8 {
        if self.unlocked && offset < 2048 { self.data[usize::from(offset)] } else { 0xFF }
    }

    /// Writes one byte to physical bank `$F7`.
    #[inline(always)]
    pub fn write(&mut self, offset: u16, val: u8) {
        if self.unlocked && offset < 2048 {
            self.data[usize::from(offset)] = val;
            self.dirty = true;
        }
    }
}

impl Stateful for Bram {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"BRAM", 1, |io, _| {
            self.unlocked.state(io);
            self.data.state(io);
        });
    }
}
