//! Complete PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM² / Arcade Card console orchestration.

use forge_state::{StateIo, Stateful};
use pce_huc6280::{Bus, Huc6280, irq};

use crate::arcade::ArcadeCard;
use crate::cdrom::CdRom;
use crate::disc::Disc;
use crate::grp_bios::GrpBios;
use crate::hucard::{Bram, HuCard};
use crate::input::{Input, Joypad, Region};
use crate::psg::{MASTER_CLOCK_HZ, Psg, SAMPLE_RATE};
use crate::psg_driver::PsgDriver;
use crate::syscard;
use crate::vce::{MASTER_PER_SCANLINE, Vce};
use crate::vdc::{Vdc, VdcPixel};
use crate::vpc::Vpc;

/// Console hardware model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum System {
    /// Standard PC Engine / TurboGrafx-16 (single VDC, 8 KB work RAM).
    #[default]
    PcEngine,
    /// NEC SuperGrafx (dual VDC, HuC6202 VPC, 32 KB work RAM).
    SuperGrafx,
}

impl System {
    /// Human-readable hardware name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::PcEngine => "PC Engine / TurboGrafx-16",
            Self::SuperGrafx => "SuperGrafx",
        }
    }
}

/// User-facing console configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Console model (`PcEngine` or `SuperGrafx`).
    pub system: System,
    /// Hardware region strapping on port `$1000` bit 6.
    pub region: Region,
    /// Avenue Pad 6 (6-button controller) mode.
    pub six_button: bool,
    /// 5-player Multitap attached.
    pub multitap: bool,
    /// Enable Super CD-ROM² 192 KB RAM (`System Card 3.0`, default `true`).
    pub super_cd: bool,
    /// Enable Arcade Card 2 MB RAM when running CD-ROM² discs (default `true`).
    pub arcade_card: bool,
    /// Fast CD-ROM² loading (default `true`).
    pub fast_load: bool,
    /// Enable 2 KB backup RAM (`$F7`) for HuCards (default `true`).
    pub hucard_bram: bool,
    /// Optional HuC6280 PSG revision (`None` = Auto, `Some(false)` = HuC6280, `Some(true)` = HuC6280A).
    pub psg_rev_a: Option<bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            system: System::PcEngine,
            region: Region::Japan,
            six_button: false,
            multitap: false,
            super_cd: true,
            arcade_card: true,
            fast_load: true,
            hucard_bram: true,
            psg_rev_a: None,
        }
    }
}

/// Hardware bus behind the HuC6280 CPU.
pub(crate) struct Hardware {
    pub(crate) system: System,
    pub(crate) hucard: HuCard,
    /// 32 KB work RAM buffer (standard PCE mirrors the lower 8 KB across `$F8..=$FB`).
    pub(crate) ram: Vec<u8>,
    pub(crate) bram: Bram,
    pub(crate) vce: Vce,
    pub(crate) vdc: Vdc,
    pub(crate) vdc2: Vdc,
    pub(crate) vpc: Vpc,
    pub(crate) psg: Psg,
    pub(crate) psg_driver: PsgDriver,
    pub(crate) grp_bios: GrpBios,
    pub(crate) joypad: Joypad,
    pub(crate) cdrom: CdRom,
    pub(crate) arcade: ArcadeCard,
    /// Running master cycle counter within the current frame for exact PSG lazy catch-up.
    pub(crate) frame_master: u32,
    /// Last master cycle timestamp synced to the PSG.
    pub(crate) psg_synced: u32,
    /// Number of 44.1 kHz stereo frames produced during the current video frame (even when headless).
    pub(crate) frame_audio_frames: usize,
    /// Extra CPU wait-state cycles accrued on VDC/VCE access.
    pub(crate) stall_cycles: u32,
    /// When true, skip framebuffer and audio sample writes (for headless speed/core checks).
    pub(crate) headless: bool,
    /// Developer-only: when true, record data reads from firmware banks (`$00..=$1F`).
    pub(crate) watch_reads: bool,
    /// Developer-only: physical ROM addresses read while `watch_reads` is active.
    pub(crate) watched_reads: Vec<u32>,
    /// Whether 2 KB backup RAM (`$F7`) is enabled for HuCard sessions.
    pub(crate) bram_enabled: bool,
}

impl Hardware {
    pub(crate) fn sync_psg(&mut self) {
        let delta = self.frame_master.saturating_sub(self.psg_synced);
        if delta > 0 {
            self.frame_audio_frames += self.psg.tick(delta, self.headless);
            self.psg_synced = self.frame_master;
        }
    }

    #[inline(always)]
    fn fast_rom_ok(&self) -> bool {
        !self.arcade.enabled && !self.cdrom.super_cd && !self.watch_reads
    }

    #[inline(always)]
    fn rom_bank_is_plain(&self, bank: usize) -> bool {
        !(self.arcade.enabled && (0x40..=0x43).contains(&bank))
            && !(self.cdrom.super_cd && (0x68..=0x7F).contains(&bank))
            && !(self.watch_reads && bank < 0x20)
    }

    #[cold]
    #[inline(never)]
    fn read_slow(&mut self, phys: u32) -> u8 {
        let bank = (phys >> 13) as u8;
        let off = (phys & 0x1FFF) as u16;
        match bank {
            0x40..=0x43 if self.arcade.enabled => {
                self.arcade.read_port_data(usize::from(bank - 0x40))
            }
            0x68..=0x7F if self.cdrom.super_cd => {
                let idx = (usize::from(bank - 0x68) << 13) | usize::from(off);
                self.cdrom.super_ram[idx]
            }
            0x00..=0x7F => {
                if self.watch_reads && bank < 0x20 {
                    self.watched_reads.push(phys);
                }
                self.hucard.read(phys)
            }
            0x80..=0x87 if self.cdrom.attached => {
                let idx = (usize::from(bank - 0x80) << 13) | usize::from(off);
                self.cdrom.cd_ram[idx]
            }
            0xF7 => {
                if self.bram_enabled {
                    self.bram.read(off)
                } else {
                    0xFF
                }
            }
            0xFF => match off {
                0x0000..=0x03FF => {
                    self.stall_cycles += 1;
                    if self.system == System::SuperGrafx {
                        match off & 0x1F {
                            0x00..=0x07 => self.vdc.read((off & 3) as u8),
                            0x08..=0x0F => self.vpc.read((off & 7) as u8),
                            0x10..=0x17 => self.vdc2.read((off & 3) as u8),
                            _ => 0xFF,
                        }
                    } else {
                        self.vdc.read((off & 3) as u8)
                    }
                }
                0x0400..=0x07FF => {
                    self.stall_cycles += 1;
                    self.vce.read(off)
                }
                0x1000..=0x13FF => self.joypad.read(),
                0x1800..=0x18FF => {
                    let (val, lock_bram) = self.cdrom.read_io(off);
                    if lock_bram {
                        self.bram.unlocked = false;
                    }
                    val
                }
                0x1A00..=0x1AFF => self.arcade.read_io(off),
                _ => 0xFF,
            },
            _ => 0xFF,
        }
    }

    #[cold]
    #[inline(never)]
    fn write_slow(&mut self, phys: u32, val: u8) {
        let bank = (phys >> 13) as u8;
        let off = (phys & 0x1FFF) as u16;
        match bank {
            0x40..=0x43 if self.arcade.enabled => {
                self.arcade.write_port_data(usize::from(bank - 0x40), val);
            }
            0x68..=0x7F if self.cdrom.super_cd => {
                let idx = (usize::from(bank - 0x68) << 13) | usize::from(off);
                self.cdrom.super_ram[idx] = val;
            }
            0x00..=0x7F => self.hucard.write(phys, val),
            0x80..=0x87 if self.cdrom.attached => {
                let idx = (usize::from(bank - 0x80) << 13) | usize::from(off);
                self.cdrom.cd_ram[idx] = val;
            }
            0xF7 => {
                if self.bram_enabled {
                    self.bram.write(off, val);
                }
            }
            0xFF => match off {
                0x0000..=0x03FF => {
                    self.stall_cycles += 1;
                    if self.system == System::SuperGrafx {
                        match off & 0x1F {
                            0x00..=0x07 => self.vdc.write((off & 3) as u8, val),
                            0x08..=0x0F => self.vpc.write((off & 7) as u8, val),
                            0x10..=0x17 => self.vdc2.write((off & 3) as u8, val),
                            _ => {}
                        }
                    } else {
                        self.vdc.write((off & 3) as u8, val);
                    }
                }
                0x0400..=0x07FF => {
                    self.stall_cycles += 1;
                    self.vce.write(off, val);
                }
                0x0800..=0x0BFF => {
                    self.sync_psg();
                    self.psg.write(off, val);
                }
                0x1000..=0x13FF => self.joypad.write(val),
                0x1807 => {
                    // Writing bit 7 to $1807 unlocks Ten no Koe 2 / CD-ROM² 2 KB BRAM.
                    self.bram.unlocked = (val & 0x80) != 0;
                    self.cdrom.write_io(off, val);
                }
                0x1800..=0x18FF => self.cdrom.write_io(off, val),
                0x1A00..=0x1AFF => self.arcade.write_io(off, val),
                _ => {}
            },
            _ => {}
        }
    }
}

impl Bus for Hardware {
    #[inline(always)]
    fn read(&mut self, phys: u32) -> u8 {
        let bank = (phys >> 13) as usize;
        let off = (phys & 0x1FFF) as usize;
        if bank < 0x80 && self.fast_rom_ok() {
            if let Some(byte) = self.hucard.read_bank_fast(bank, off) {
                return byte;
            }
        } else if (0xF8..=0xFB).contains(&bank) {
            let idx =
                if self.system == System::SuperGrafx { ((bank - 0xF8) << 13) | off } else { off };
            return self.ram[idx];
        }
        self.read_slow(phys)
    }

    #[inline(always)]
    fn write(&mut self, phys: u32, val: u8) {
        let bank = (phys >> 13) as usize;
        if (0xF8..=0xFB).contains(&bank) {
            let off = (phys & 0x1FFF) as usize;
            let idx =
                if self.system == System::SuperGrafx { ((bank - 0xF8) << 13) | off } else { off };
            self.ram[idx] = val;
            return;
        }
        self.write_slow(phys, val);
    }

    #[inline(always)]
    fn program_ahead(&self, phys: u32) -> Option<&[u8; 4]> {
        let bank = (phys >> 13) as usize;
        let off = (phys & 0x1FFF) as usize;
        if bank < 0x80 && self.fast_rom_ok() {
            return self.hucard.bank_ahead(bank, off);
        }
        if off > 0x2000 - 4 {
            return None;
        }
        if (0xF8..=0xFB).contains(&bank) {
            let idx =
                if self.system == System::SuperGrafx { ((bank - 0xF8) << 13) | off } else { off };
            return self.ram.get(idx..)?.first_chunk();
        }
        if (0x80..=0xF6).contains(&bank) || (0xFC..=0xFE).contains(&bank) {
            static OPEN_BUS: [u8; 4] = [0xFF; 4];
            return Some(&OPEN_BUS);
        }
        None
    }

    #[inline(always)]
    fn read_is_pure(&self, phys: u32) -> bool {
        let bank = (phys >> 13) as usize;
        if bank < 0x80 {
            return self.fast_rom_ok();
        }
        (0xF8..=0xFB).contains(&bank)
            || (0x80..=0xF6).contains(&bank)
            || (0xFC..=0xFE).contains(&bank)
    }

    #[inline(always)]
    fn advance_master(&mut self, delta: u32) {
        self.frame_master += delta;
    }

    #[inline(always)]
    fn write_vdc(&mut self, port: u8, val: u8) {
        self.stall_cycles += 1;
        if self.system == System::SuperGrafx && self.vpc.st_vdc2 {
            self.vdc2.write(port, val);
        } else {
            self.vdc.write(port, val);
        }
    }

    #[inline(always)]
    fn take_stall_cycles(&mut self) -> u32 {
        let s = self.stall_cycles;
        self.stall_cycles = 0;
        s
    }

    #[inline(always)]
    fn irq_lines(&self) -> u8 {
        let mut lines = 0u8;
        let vdc_irq =
            self.vdc.irq_pending || (self.system == System::SuperGrafx && self.vdc2.irq_pending);
        if vdc_irq {
            lines |= irq::IRQ1;
        }
        if self.cdrom.irq_pending() {
            lines |= irq::IRQ2;
        }
        lines
    }
}

/// CD-ROM² / Super CD-ROM² / Arcade Card bus view with inline fast paths for CD RAM (`$80..=$87`),
/// Super CD RAM (`$68..=$7F`), main RAM, and plain ROM banks, kept separate from [`Hardware`]'s
/// HuCard fast path so HuCard execution stays branch-minimal.
struct CdBus<'a>(&'a mut Hardware);

impl Bus for CdBus<'_> {
    #[inline(always)]
    fn read(&mut self, phys: u32) -> u8 {
        let bank = (phys >> 13) as usize;
        let off = (phys & 0x1FFF) as usize;
        if bank < 0x80 {
            if self.0.cdrom.super_cd && bank >= 0x68 {
                let idx = ((bank - 0x68) << 13) | off;
                return self.0.cdrom.super_ram[idx];
            }
            if self.0.rom_bank_is_plain(bank)
                && let Some(byte) = self.0.hucard.read_bank_fast(bank, off)
            {
                return byte;
            }
        } else if (0xF8..=0xFB).contains(&bank) {
            let idx =
                if self.0.system == System::SuperGrafx { ((bank - 0xF8) << 13) | off } else { off };
            return self.0.ram[idx];
        } else if bank <= 0x87 {
            let idx = ((bank - 0x80) << 13) | off;
            return self.0.cdrom.cd_ram[idx];
        }
        self.0.read_slow(phys)
    }

    #[inline(always)]
    fn write(&mut self, phys: u32, val: u8) {
        let bank = (phys >> 13) as usize;
        let off = (phys & 0x1FFF) as usize;
        if (0xF8..=0xFB).contains(&bank) {
            let idx =
                if self.0.system == System::SuperGrafx { ((bank - 0xF8) << 13) | off } else { off };
            self.0.ram[idx] = val;
            return;
        }
        if (0x68..=0x7F).contains(&bank) && self.0.cdrom.super_cd {
            let idx = ((bank - 0x68) << 13) | off;
            self.0.cdrom.super_ram[idx] = val;
            return;
        }
        if (0x80..=0x87).contains(&bank) {
            let idx = ((bank - 0x80) << 13) | off;
            self.0.cdrom.cd_ram[idx] = val;
            return;
        }
        self.0.write_slow(phys, val);
    }

    #[inline(always)]
    fn program_ahead(&self, phys: u32) -> Option<&[u8; 4]> {
        let bank = (phys >> 13) as usize;
        let off = (phys & 0x1FFF) as usize;
        if off > 0x2000 - 4 {
            return None;
        }
        if bank < 0x80 {
            if self.0.cdrom.super_cd && bank >= 0x68 {
                let idx = ((bank - 0x68) << 13) | off;
                return self.0.cdrom.super_ram.get(idx..)?.first_chunk();
            }
            if self.0.rom_bank_is_plain(bank) {
                return self.0.hucard.bank_ahead(bank, off);
            }
            return None;
        }
        if (0xF8..=0xFB).contains(&bank) {
            let idx =
                if self.0.system == System::SuperGrafx { ((bank - 0xF8) << 13) | off } else { off };
            return self.0.ram.get(idx..)?.first_chunk();
        }
        if bank <= 0x87 {
            let idx = ((bank - 0x80) << 13) | off;
            return self.0.cdrom.cd_ram.get(idx..)?.first_chunk();
        }
        if bank <= 0xF6 || (0xFC..=0xFE).contains(&bank) {
            static OPEN_BUS: [u8; 4] = [0xFF; 4];
            return Some(&OPEN_BUS);
        }
        None
    }

    #[inline(always)]
    fn read_is_pure(&self, phys: u32) -> bool {
        let bank = (phys >> 13) as usize;
        if bank < 0x80 {
            return (self.0.cdrom.super_cd && bank >= 0x68) || self.0.rom_bank_is_plain(bank);
        }
        (0xF8..=0xFB).contains(&bank) || bank <= 0xF6 || (0xFC..=0xFE).contains(&bank)
    }

    #[inline(always)]
    fn advance_master(&mut self, delta: u32) {
        self.0.advance_master(delta);
    }

    #[inline(always)]
    fn write_vdc(&mut self, port: u8, val: u8) {
        self.0.write_vdc(port, val);
    }

    #[inline(always)]
    fn take_stall_cycles(&mut self) -> u32 {
        self.0.take_stall_cycles()
    }

    #[inline(always)]
    fn irq_lines(&self) -> u8 {
        self.0.irq_lines()
    }
}

/// Complete stepped PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM² console.
pub struct Console {
    cpu: Huc6280,
    hw: Hardware,
    /// `true` when running our built-in open-source System Card 3.0 replacement.
    using_builtin_bios: bool,
    /// Master cycle carry-over between scanlines.
    cycle_debt: u32,
    /// Current frame's output RGBA8888 framebuffer.
    framebuffer: Vec<u8>,
    /// Staging buffer holding up to 242 × 512 RGBA pixels for frames whose width changes mid-frame.
    staging: Vec<[u8; 4]>,
    /// Reusable scanline buffer for SuperGrafx VDC #2 (empty on standard PC Engine).
    line2: Vec<VdcPixel>,
    /// Active width of each staging row (handles dynamic width changes cleanly).
    row_widths: [u16; 242],
    /// Output width in pixels of the completed frame.
    width: usize,
    /// Output height in pixels of the completed frame.
    height: usize,
    /// Cumulative master cycles run across single-stepped frames (for `forge-firmware`).
    total_master: u64,
    /// Scanline cursor for single-instruction stepping (used by `forge-firmware`).
    step_scanline: u16,
    /// Master cycles spent in the current scanline during single-instruction stepping.
    step_line_spent: u32,
    /// Optional CPU overclock percentage (`100` = stock hardware, not serialized).
    overclock_percent: u32,
    /// Optional PSG mix volume percentage (`100` = stock hardware, not serialized).
    psg_volume: u16,
}

impl Console {
    /// Detects whether a file path or extension indicates a SuperGrafx HuCard.
    #[must_use]
    pub fn detect_system(path: Option<&std::path::Path>) -> System {
        if let Some(ext) = path.and_then(|p| p.extension()).and_then(|e| e.to_str())
            && ext.eq_ignore_ascii_case("sgx")
        {
            return System::SuperGrafx;
        }
        System::PcEngine
    }

    /// Loads a HuCard image into a fresh console and resets the hardware.
    ///
    /// # Errors
    /// Returns an error if the HuCard image is invalid.
    pub fn load_hucard(raw: &[u8], settings: Settings) -> Result<Self, String> {
        let hucard = HuCard::load(raw)?;
        Ok(Self::build(hucard, CdRom::detached(), ArcadeCard::new(false), settings, false))
    }

    /// Loads a CD-ROM² / Super CD-ROM² / Arcade Card disc image using pcemu's built-in
    /// open-source System Card 3.0 replacement (no proprietary BIOS required).
    ///
    /// # Errors
    /// Returns an error if the disc has no tracks.
    pub fn load_disc(disc: Box<dyn Disc>, settings: Settings) -> Result<Self, String> {
        if disc.tracks().is_empty() {
            return Err("disc image has no tracks".into());
        }
        let bios = HuCard::load(&syscard::build_rom())?;
        let cdrom = CdRom::new(disc, settings.super_cd, settings.fast_load);
        let arcade = ArcadeCard::new(settings.arcade_card);
        Ok(Self::build(bios, cdrom, arcade, settings, true))
    }

    /// Developer-only constructor that runs a developer's own System Card ROM dump in place of
    /// our replacement (used exclusively by `pcemu-dev --features firmware` for boundary watching).
    ///
    /// # Errors
    /// Returns an error if the disc or System Card image is invalid.
    pub fn load_disc_with_firmware(
        disc: Box<dyn Disc>,
        firmware_rom: &[u8],
        settings: Settings,
    ) -> Result<Self, String> {
        if disc.tracks().is_empty() {
            return Err("disc image has no tracks".into());
        }
        let bios = HuCard::load(firmware_rom)?;
        let cdrom = CdRom::new(disc, settings.super_cd, settings.fast_load);
        let arcade = ArcadeCard::new(settings.arcade_card);
        Ok(Self::build(bios, cdrom, arcade, settings, false))
    }

    fn build(
        hucard: HuCard,
        cdrom: CdRom,
        arcade: ArcadeCard,
        settings: Settings,
        using_builtin_bios: bool,
    ) -> Self {
        let mut joypad = Joypad::new();
        joypad.region = settings.region;
        joypad.six_button = settings.six_button;
        joypad.multitap = settings.multitap;
        joypad.cd_attached = cdrom.attached;

        let mut cpu = Huc6280::new();
        cpu.internal_io = true;

        let mut psg = Psg::new();
        psg.rev_a = settings.psg_rev_a.unwrap_or(settings.system == System::SuperGrafx);
        let bram_enabled = cdrom.attached || settings.hucard_bram;

        let mut hw = Hardware {
            system: settings.system,
            hucard,
            ram: vec![0; 0x8000],
            bram: Bram::new(),
            vce: Vce::new(),
            vdc: Vdc::new(),
            vdc2: Vdc::new(),
            vpc: Vpc::new(),
            psg,
            psg_driver: PsgDriver::new(),
            grp_bios: GrpBios::new(),
            joypad,
            cdrom,
            arcade,
            frame_master: 0,
            psg_synced: 0,
            frame_audio_frames: 0,
            stall_cycles: 0,
            headless: false,
            watch_reads: false,
            watched_reads: Vec::new(),
            bram_enabled,
        };
        cpu.reset(&mut hw);

        let mut framebuffer = Vec::with_capacity(512 * 242 * 4);
        framebuffer.resize(256 * 240 * 4, 0);
        let line2 = if settings.system == System::SuperGrafx {
            vec![VdcPixel::default(); 512]
        } else {
            Vec::new()
        };

        Self {
            cpu,
            hw,
            using_builtin_bios,
            cycle_debt: 0,
            framebuffer,
            staging: vec![[0, 0, 0, 255]; 512 * 242],
            line2,
            row_widths: [256; 242],
            width: 256,
            height: 240,
            total_master: 0,
            step_scanline: 0,
            step_line_spent: 0,
            overclock_percent: 100,
            psg_volume: 100,
        }
    }

    /// Resets the console (CPU, VDC, VCE, VPC, PSG, joypad, CD-ROM², Arcade Card; keeps BRAM).
    pub fn reset(&mut self) {
        self.hw.ram.fill(0);
        self.hw.hucard.reset();
        self.hw.vce.reset();
        self.hw.vdc.reset();
        self.hw.vdc2.reset();
        self.hw.vpc.reset();
        self.hw.psg.reset();
        self.hw.psg_driver.reset();
        self.hw.grp_bios.reset();
        self.hw.joypad.reset();
        self.hw.cdrom.reset();
        self.hw.arcade.reset();
        self.hw.bram.unlocked = false;
        self.hw.frame_master = 0;
        self.hw.psg_synced = 0;
        self.hw.stall_cycles = 0;
        self.cycle_debt = 0;
        self.cpu.reset(&mut self.hw);
    }

    /// Enables or disables headless mode (skips framebuffer and PCM writes without affecting state).
    pub fn set_headless(&mut self, headless: bool) {
        self.hw.headless = headless;
    }

    /// Updates live controller settings (6-button Avenue Pad 6 and Multitap).
    pub fn set_controllers(&mut self, six_button: bool, multitap: bool) {
        self.hw.joypad.six_button = six_button;
        self.hw.joypad.multitap = multitap;
    }

    /// Sets the HuC6280 CPU overclock percentage (`100` = stock hardware).
    pub fn set_cpu_overclock(&mut self, percent: u32) {
        let clamped = percent.max(100);
        self.overclock_percent = clamped;
        self.cpu.set_overclock_percent(clamped);
    }

    /// Lifts or restores the 16 sprite-cells-per-scanline hardware limit on both VDCs.
    pub fn set_no_sprite_limit(&mut self, enabled: bool) {
        self.hw.vdc.no_sprite_limit = enabled;
        self.hw.vdc2.no_sprite_limit = enabled;
    }

    /// Selects Composite NTSC (`true`) or linear RGB (`false`) VCE palette output.
    pub fn set_composite_palette(&mut self, composite: bool) {
        self.hw.vce.set_composite_palette(composite);
    }

    /// Sets CD drive speed multiplier (`1`, `2`, `4`, `8`, or `0` = Fast).
    pub fn set_cd_speed(&mut self, multiplier: u8) {
        self.hw.cdrom.speed_multiplier = multiplier;
        self.hw.cdrom.fast_load = multiplier != 1;
    }

    /// Sets CD-DA, ADPCM, and PSG mix volume percentages (`100` = stock balance).
    pub fn set_audio_volumes(&mut self, cdda_percent: u16, adpcm_percent: u16, psg_percent: u16) {
        self.hw.cdrom.cdda_volume = cdda_percent;
        self.hw.cdrom.adpcm_volume = adpcm_percent;
        self.psg_volume = psg_percent;
    }

    /// Runs one complete video frame (`262` or `263` scanlines of `1365` master cycles each).
    pub fn run_frame(&mut self, input: Input) {
        self.hw.joypad.input = input;
        self.hw.psg.clear_buffer();
        self.hw.frame_master = 0;
        self.hw.psg_synced = 0;

        self.hw.vdc.start_frame();
        if self.hw.system == System::SuperGrafx {
            self.hw.vdc2.start_frame();
        }

        let is_sgx = self.hw.system == System::SuperGrafx;
        let total_lines = self.hw.vce.scanlines_per_frame();
        let mut line1 = [VdcPixel::default(); 512];
        let mut max_w = 0usize;
        let mut max_y = 0usize;

        // Render active lines directly into `self.framebuffer` when width stays constant across
        // the frame (the common case), falling back to `self.staging` only if HDW changes
        // mid-frame or active lines arrive out of sequence.
        let direct_w = self.hw.vdc.display_width().clamp(256, 512);
        let mut direct = !self.hw.headless;
        if direct {
            let expected_h = self.height.clamp(192, 242);
            let need = direct_w * expected_h * 4;
            if self.framebuffer.len() < need {
                self.framebuffer.resize(need, 0);
            }
        }

        let line_budget = if self.overclock_percent <= 100 {
            MASTER_PER_SCANLINE
        } else {
            ((u64::from(MASTER_PER_SCANLINE) * u64::from(self.overclock_percent)) / 100) as u32
        };

        for scanline in 0..total_lines {
            if self.cycle_debt >= line_budget {
                self.cycle_debt -= line_budget;
            } else {
                let budget = line_budget - self.cycle_debt;
                let spent = if !self.hw.cdrom.attached && !self.using_builtin_bios {
                    self.cpu.run_budget(&mut self.hw, budget)
                } else if !self.using_builtin_bios {
                    let mut bus = CdBus(&mut self.hw);
                    self.cpu.run_budget(&mut bus, budget)
                } else {
                    let mut bus = CdBus(&mut self.hw);
                    self.cpu.run_budget_with_trap(
                        &mut bus,
                        budget,
                        syscard::RESET_STUB_PHYS,
                        |cpu, bus, phys| {
                            if phys == syscard::RESET_STUB_PHYS {
                                syscard::boot_disc(cpu, bus.0);
                                Some(18)
                            } else if phys == syscard::CD_WAIT_STUB_PHYS {
                                if syscard::finish_cd_wait(cpu, bus.0) { Some(18) } else { None }
                            } else if (syscard::STUB_PHYS_BASE
                                ..syscard::STUB_PHYS_BASE + syscard::NUM_ENTRIES as u32)
                                .contains(&phys)
                            {
                                let idx = (phys - syscard::STUB_PHYS_BASE) as usize;
                                syscard::dispatch(idx, cpu, bus.0);
                                Some(18)
                            } else {
                                None
                            }
                        },
                    )
                };
                self.cycle_debt = spent - budget;
            }

            let disp_w = self.hw.vdc.display_width().clamp(256, 512);
            let active1 = self.hw.vdc.step_scanline(scanline, total_lines, &mut line1, disp_w);
            let active2 = if is_sgx {
                self.hw.vdc2.step_scanline(scanline, total_lines, &mut self.line2, disp_w)
            } else {
                None
            };

            if scanline == self.hw.vdc.vblank_line(total_lines) {
                self.hw.cdrom.cd_read_wait_frames =
                    self.hw.cdrom.cd_read_wait_frames.saturating_sub(1);
            }
            if !self.hw.headless
                && let Some(y) = active1.or(active2)
                && y < 242
            {
                if direct && (disp_w != direct_w || y != max_y) {
                    let fb_px = self.framebuffer[..max_y * direct_w * 4].as_chunks::<4>().0;
                    for prev_y in 0..max_y {
                        let src = &fb_px[prev_y * direct_w..(prev_y + 1) * direct_w];
                        self.staging[prev_y * 512..prev_y * 512 + direct_w].copy_from_slice(src);
                        self.row_widths[prev_y] = direct_w as u16;
                    }
                    direct = false;
                }

                let lut = &self.hw.vce.rgba_lut;
                let display_on = (self.hw.vdc.regs[0x05]
                    & (crate::vdc::cr::BB | crate::vdc::cr::SB))
                    != 0
                    || (is_sgx
                        && (self.hw.vdc2.regs[0x05] & (crate::vdc::cr::BB | crate::vdc::cr::SB))
                            != 0);
                let backdrop = if display_on { lut[0] } else { lut[256] };

                let row: &mut [[u8; 4]] = if direct {
                    let need = (y + 1) * direct_w * 4;
                    if self.framebuffer.len() < need {
                        self.framebuffer.resize(direct_w * 242 * 4, 0);
                    }
                    self.framebuffer[y * direct_w * 4..need].as_chunks_mut::<4>().0
                } else {
                    self.row_widths[y] = disp_w as u16;
                    &mut self.staging[y * 512..y * 512 + disp_w]
                };

                if is_sgx {
                    let line2 = &self.line2[..disp_w];
                    for (x, dst) in row.iter_mut().enumerate() {
                        let idx = self.hw.vpc.mix_pixel(x, line1[x], line2[x]);
                        *dst = if idx == 0 { backdrop } else { lut[usize::from(idx) & 0x1FF] };
                    }
                } else {
                    for (dst, &px) in row.iter_mut().zip(&line1[..disp_w]) {
                        *dst =
                            if px.opaque { lut[usize::from(px.index) & 0x1FF] } else { backdrop };
                    }
                }

                if disp_w > max_w {
                    max_w = disp_w;
                }
                if y + 1 > max_y {
                    max_y = y + 1;
                }
            }
        }

        // Flush remaining PSG cycles and mix CD-DA + ADPCM audio for the frame.
        self.hw.sync_psg();
        let audio_frames = std::mem::take(&mut self.hw.frame_audio_frames);
        if !self.hw.headless {
            if self.psg_volume != 100 {
                let vol = i32::from(self.psg_volume);
                for sample in &mut self.hw.psg.buffer {
                    *sample = (i32::from(*sample) * vol / 100).clamp(-32768, 32767) as i16;
                }
            }
            self.hw.cdrom.mix_audio(&mut self.hw.psg.buffer);
        } else {
            self.hw.cdrom.advance_audio_headless(audio_frames);
        }

        if !self.hw.headless {
            let out_w = if max_w == 0 { 256 } else { max_w };
            let out_h = if max_y == 0 { 240 } else { max_y.clamp(192, 242) };
            self.width = out_w;
            self.height = out_h;
            let total_bytes = out_w * out_h * 4;
            let backdrop = self.hw.vce.rgba_lut[256];
            if direct && max_y > 0 {
                self.framebuffer.resize(total_bytes, 0);
                if max_y < out_h {
                    self.framebuffer[max_y * out_w * 4..total_bytes]
                        .as_chunks_mut::<4>()
                        .0
                        .fill(backdrop);
                }
            } else if direct {
                self.framebuffer.resize(total_bytes, 0);
                self.framebuffer.as_chunks_mut::<4>().0.fill(backdrop);
            } else {
                self.framebuffer.resize(total_bytes, 0);
                for y in 0..out_h {
                    let dst_row = &mut self.framebuffer[y * out_w * 4..(y + 1) * out_w * 4];
                    if y < max_y {
                        let rw = usize::from(self.row_widths[y]).min(out_w);
                        let src_row = &self.staging[y * 512..y * 512 + rw];
                        dst_row[..rw * 4].copy_from_slice(src_row.as_flattened());
                        if rw < out_w {
                            dst_row[rw * 4..].as_chunks_mut::<4>().0.fill(backdrop);
                        }
                    } else {
                        dst_row.as_chunks_mut::<4>().0.fill(backdrop);
                    }
                }
            }
        }
    }

    /// Returns the active console model.
    #[must_use]
    pub const fn system(&self) -> System {
        self.hw.system
    }

    /// Returns whether a CD-ROM² disc is loaded.
    #[must_use]
    pub const fn is_cd(&self) -> bool {
        self.hw.cdrom.attached
    }

    /// Returns the hardware region strapping.
    #[must_use]
    pub const fn region(&self) -> Region {
        self.hw.joypad.region
    }

    /// Returns the detected HuCard board/mapper or CD-ROM² configuration name.
    #[must_use]
    pub const fn mapper_name(&self) -> &'static str {
        if self.hw.cdrom.attached {
            if self.hw.arcade.enabled { "Super CD-ROM2 + Arcade Card" } else { "Super CD-ROM2" }
        } else {
            self.hw.hucard.mapper.name()
        }
    }

    /// Width of the current framebuffer in pixels.
    #[must_use]
    pub const fn width(&self) -> usize {
        self.width
    }

    /// Height of the current framebuffer in pixels.
    #[must_use]
    pub const fn height(&self) -> usize {
        self.height
    }

    /// Current RGBA8888 framebuffer (`width * height * 4` bytes).
    #[must_use]
    pub fn picture_rgba(&self) -> &[u8] {
        &self.framebuffer
    }

    /// Current RGB888 framebuffer (`width * height * 3` bytes) for lab snapshots.
    #[must_use]
    pub fn picture_rgb(&self) -> Vec<u8> {
        let mut rgb = Vec::with_capacity(self.width * self.height * 3);
        for px in self.framebuffer.as_chunks::<4>().0 {
            rgb.extend_from_slice(&px[..3]);
        }
        rgb
    }

    /// Interleaved stereo 16-bit PCM audio samples for the last frame.
    #[must_use]
    pub fn audio(&self) -> &[i16] {
        &self.hw.psg.buffer
    }

    /// Output audio sample rate in Hz (`44100.0`).
    #[must_use]
    pub const fn sound_rate(&self) -> f64 {
        SAMPLE_RATE as f64
    }

    /// Exact frame rate in Hz for the current VCE scanline mode (`262` or `263` lines).
    #[must_use]
    pub fn frame_rate(&self) -> f64 {
        let lines = f64::from(self.hw.vce.scanlines_per_frame());
        MASTER_CLOCK_HZ / (f64::from(MASTER_PER_SCANLINE) * lines)
    }

    /// Work RAM slice (`8 KB` on standard PCE, `32 KB` on SuperGrafx) for deterministic hashing.
    #[must_use]
    pub fn ram(&self) -> &[u8] {
        if self.hw.system == System::SuperGrafx { &self.hw.ram } else { &self.hw.ram[..0x2000] }
    }

    /// Mutable slice to work RAM (`8 KB` on standard PCE, `32 KB` on SuperGrafx).
    #[must_use]
    pub fn ram_mut(&mut self) -> &mut [u8] {
        if self.hw.system == System::SuperGrafx {
            &mut self.hw.ram
        } else {
            &mut self.hw.ram[..0x2000]
        }
    }

    /// Battery-backed 2 KB BRAM if written by the game.
    #[must_use]
    pub fn battery(&self) -> Option<&[u8]> {
        if self.hw.bram.dirty { Some(&self.hw.bram.data) } else { None }
    }

    /// Loads external 2 KB BRAM save data.
    pub fn load_battery(&mut self, bytes: &[u8]) {
        self.hw.bram.load_bytes(bytes);
    }

    /// Returns `(pc, a, x, y, s, p, mpr)` of the HuC6280 CPU (for developer diagnostics and
    /// `forge-firmware` boundary watching).
    #[must_use]
    pub const fn cpu_state(&self) -> (u16, u8, u8, u8, u8, u8, [u8; 8]) {
        (self.cpu.pc, self.cpu.a, self.cpu.x, self.cpu.y, self.cpu.s, self.cpu.p, self.cpu.mpr)
    }

    /// Returns the 8 System Card zero-page parameter bytes (`$20F8..=$20FF`, `_al`..=`_dh`).
    #[must_use]
    pub fn zp_params(&self) -> [u8; 8] {
        let mut out = [0u8; 8];
        out.copy_from_slice(&self.hw.ram[0xF8..0x100]);
        out
    }

    /// Runs one frame, invoking `on_step` before each HuC6280 instruction with
    /// `(logical_pc, phys_pc, s, a, x, y, p, mpr, zp_params)`. Used by `pcemu-dev` for
    /// boundary-only observation (never logs instructions inside firmware ROM).
    pub fn run_frame_observed<F>(&mut self, input: Input, mut on_step: F)
    where
        F: FnMut(u16, u32, u8, u8, u8, u8, u8, [u8; 8], [u8; 8]),
    {
        self.hw.joypad.input = input;
        self.hw.psg.clear_buffer();
        self.hw.frame_master = 0;
        self.hw.psg_synced = 0;

        self.hw.vdc.start_frame();
        if self.hw.system == System::SuperGrafx {
            self.hw.vdc2.start_frame();
        }

        let total_lines = self.hw.vce.scanlines_per_frame();
        let mut line1 = [VdcPixel::default(); 512];
        let mut line2 = [VdcPixel::default(); 512];

        for scanline in 0..total_lines {
            if self.cycle_debt >= MASTER_PER_SCANLINE {
                self.cycle_debt -= MASTER_PER_SCANLINE;
            } else {
                let budget = MASTER_PER_SCANLINE - self.cycle_debt;
                let mut spent = 0u32;
                while spent < budget {
                    let pc = self.cpu.pc;
                    let phys = self.cpu.map_addr(pc);
                    let mut zp = [0u8; 8];
                    zp.copy_from_slice(&self.hw.ram[0xF8..0x100]);
                    on_step(
                        pc,
                        phys,
                        self.cpu.s,
                        self.cpu.a,
                        self.cpu.x,
                        self.cpu.y,
                        self.cpu.p,
                        self.cpu.mpr,
                        zp,
                    );
                    if self.using_builtin_bios {
                        if phys == syscard::RESET_STUB_PHYS {
                            syscard::boot_disc(&mut self.cpu, &mut self.hw);
                            spent += 18;
                            self.hw.frame_master += 18;
                            continue;
                        } else if phys == syscard::CD_WAIT_STUB_PHYS
                            && syscard::finish_cd_wait(&mut self.cpu, &mut self.hw)
                        {
                            spent += 18;
                            self.hw.frame_master += 18;
                            continue;
                        } else if (syscard::STUB_PHYS_BASE
                            ..syscard::STUB_PHYS_BASE + syscard::NUM_ENTRIES as u32)
                            .contains(&phys)
                        {
                            let idx = (phys - syscard::STUB_PHYS_BASE) as usize;
                            syscard::dispatch(idx, &mut self.cpu, &mut self.hw);
                            spent += 18;
                            self.hw.frame_master += 18;
                            continue;
                        }
                    }
                    let ran = self.cpu.step(&mut self.hw);
                    spent += ran;
                    self.hw.frame_master += ran;
                }
                self.cycle_debt = spent - budget;
            }

            let disp_w = self.hw.vdc.display_width().clamp(256, 512);
            let _ = self.hw.vdc.step_scanline(scanline, total_lines, &mut line1, disp_w);
            if self.hw.system == System::SuperGrafx {
                let _ = self.hw.vdc2.step_scanline(scanline, total_lines, &mut line2, disp_w);
            }
            if scanline == self.hw.vdc.vblank_line(total_lines) {
                self.hw.cdrom.cd_read_wait_frames =
                    self.hw.cdrom.cd_read_wait_frames.saturating_sub(1);
            }
        }
        self.hw.sync_psg();
        let frames = std::mem::take(&mut self.hw.frame_audio_frames);
        self.hw.cdrom.advance_audio_headless(frames);
    }

    /// Clones the complete console state while attaching a new handle to the same disc image.
    ///
    /// Used by `pcemu-dev --features firmware` (`forge-firmware`) to run our built-in System Card
    /// replacement from the exact state of a developer's System Card dump at each call boundary.
    #[must_use]
    pub fn clone_with_disc(&self, disc: Option<Box<dyn Disc>>) -> Self {
        let hw = Hardware {
            system: self.hw.system,
            hucard: self.hw.hucard.clone(),
            ram: self.hw.ram.clone(),
            bram: self.hw.bram.clone(),
            vce: self.hw.vce.clone(),
            vdc: self.hw.vdc.clone(),
            vdc2: self.hw.vdc2.clone(),
            vpc: self.hw.vpc.clone(),
            psg: self.hw.psg.clone(),
            psg_driver: self.hw.psg_driver.clone(),
            grp_bios: self.hw.grp_bios.clone(),
            joypad: self.hw.joypad.clone(),
            cdrom: self.hw.cdrom.clone_with_disc(disc),
            arcade: self.hw.arcade.clone(),
            frame_master: self.hw.frame_master,
            psg_synced: self.hw.psg_synced,
            frame_audio_frames: self.hw.frame_audio_frames,
            stall_cycles: self.hw.stall_cycles,
            headless: self.hw.headless,
            watch_reads: false,
            watched_reads: Vec::new(),
            bram_enabled: self.hw.bram_enabled,
        };
        Self {
            cpu: self.cpu.clone(),
            hw,
            using_builtin_bios: self.using_builtin_bios,
            cycle_debt: self.cycle_debt,
            framebuffer: self.framebuffer.clone(),
            staging: self.staging.clone(),
            line2: self.line2.clone(),
            row_widths: self.row_widths,
            width: self.width,
            height: self.height,
            total_master: self.total_master,
            step_scanline: self.step_scanline,
            step_line_spent: self.step_line_spent,
            overclock_percent: self.overclock_percent,
            psg_volume: self.psg_volume,
        }
    }

    /// Replaces the currently loaded System Card ROM with our built-in open-source System Card 3.0.
    pub fn use_builtin_bios(&mut self) {
        if let Ok(bios) = HuCard::load(&syscard::build_rom()) {
            self.hw.hucard = bios;
            self.using_builtin_bios = true;
        }
    }

    /// Begins a single-instruction-stepped frame (used by `forge-firmware::Watched`).
    /// Returns the cumulative master cycle count at the end of this frame.
    pub fn begin_step_frame(&mut self, input: Input) -> u64 {
        self.hw.joypad.input = input;
        self.hw.psg.clear_buffer();
        self.hw.frame_master = 0;
        self.hw.psg_synced = 0;
        self.hw.frame_audio_frames = 0;
        self.hw.vdc.start_frame();
        if self.hw.system == System::SuperGrafx {
            self.hw.vdc2.start_frame();
        }
        self.step_scanline = 0;
        self.step_line_spent = self.cycle_debt;
        let total_lines = u64::from(self.hw.vce.scanlines_per_frame());
        self.total_master + total_lines * u64::from(MASTER_PER_SCANLINE)
    }

    /// Steps one CPU instruction (or built-in System Card trap) and advances VDC scanlines as
    /// master cycles accumulate. Returns `true` if a hardware interrupt was entered.
    pub fn step_instruction(&mut self) -> bool {
        let total_lines = self.hw.vce.scanlines_per_frame();
        let mut line1 = [VdcPixel::default(); 512];
        let mut line2 = [VdcPixel::default(); 512];

        let prev_s = self.cpu.s;
        let prev_pc = self.cpu.pc;
        let ran = if self.using_builtin_bios {
            let phys = self.cpu.map_addr(self.cpu.pc);
            if phys == syscard::RESET_STUB_PHYS {
                syscard::boot_disc(&mut self.cpu, &mut self.hw);
                18
            } else if phys == syscard::CD_WAIT_STUB_PHYS
                && syscard::finish_cd_wait(&mut self.cpu, &mut self.hw)
            {
                18
            } else if (syscard::STUB_PHYS_BASE
                ..syscard::STUB_PHYS_BASE + syscard::NUM_ENTRIES as u32)
                .contains(&phys)
            {
                let idx = (phys - syscard::STUB_PHYS_BASE) as usize;
                syscard::dispatch(idx, &mut self.cpu, &mut self.hw);
                18
            } else {
                self.cpu.step(&mut self.hw)
            }
        } else {
            self.cpu.step(&mut self.hw)
        };

        self.total_master += u64::from(ran);
        self.hw.frame_master += ran;
        self.step_line_spent += ran;
        while self.step_line_spent >= MASTER_PER_SCANLINE {
            self.step_line_spent -= MASTER_PER_SCANLINE;
            if self.step_scanline >= total_lines {
                self.hw.sync_psg();
                let frames = std::mem::take(&mut self.hw.frame_audio_frames);
                self.hw.cdrom.advance_audio_headless(frames);
                self.hw.frame_master = 0;
                self.hw.psg_synced = 0;
                self.step_scanline = 0;
                self.hw.vdc.start_frame();
                if self.hw.system == System::SuperGrafx {
                    self.hw.vdc2.start_frame();
                }
            }
            let disp_w = self.hw.vdc.display_width().clamp(256, 512);
            let _ = self.hw.vdc.step_scanline(self.step_scanline, total_lines, &mut line1, disp_w);
            if self.hw.system == System::SuperGrafx {
                let _ =
                    self.hw.vdc2.step_scanline(self.step_scanline, total_lines, &mut line2, disp_w);
            }
            if self.step_scanline == self.hw.vdc.vblank_line(total_lines) {
                self.hw.cdrom.cd_read_wait_frames =
                    self.hw.cdrom.cd_read_wait_frames.saturating_sub(1);
            }
            self.step_scanline += 1;
        }

        // Heuristic for interrupt entry: stack grew by 3 bytes and PC jumped to a hardware vector
        // target while previous instruction was not BRK ($00).
        let pushed_3 = prev_s.wrapping_sub(self.cpu.s) == 3;
        pushed_3 && self.cpu.pc != prev_pc.wrapping_add(2)
    }

    /// Finishes a single-instruction-stepped frame.
    pub fn end_step_frame(&mut self) {
        let total_lines = self.hw.vce.scanlines_per_frame();
        let mut line1 = [VdcPixel::default(); 512];
        let mut line2 = [VdcPixel::default(); 512];
        while self.step_scanline < total_lines {
            let disp_w = self.hw.vdc.display_width().clamp(256, 512);
            let _ = self.hw.vdc.step_scanline(self.step_scanline, total_lines, &mut line1, disp_w);
            if self.hw.system == System::SuperGrafx {
                let _ =
                    self.hw.vdc2.step_scanline(self.step_scanline, total_lines, &mut line2, disp_w);
            }
            if self.step_scanline == self.hw.vdc.vblank_line(total_lines) {
                self.hw.cdrom.cd_read_wait_frames =
                    self.hw.cdrom.cd_read_wait_frames.saturating_sub(1);
            }
            self.step_scanline += 1;
        }
        self.cycle_debt = self.step_line_spent;
        self.hw.sync_psg();
        let frames = std::mem::take(&mut self.hw.frame_audio_frames);
        self.hw.cdrom.advance_audio_headless(frames);
    }

    /// Cumulative master cycles run in single-stepped mode.
    #[must_use]
    pub const fn total_master_cycles(&self) -> u64 {
        self.total_master
    }

    /// Approximate master cycles per frame (`263 * 1365`).
    #[must_use]
    pub const fn frame_master_cycles(&self) -> u64 {
        263 * MASTER_PER_SCANLINE as u64
    }

    /// Read-only access to the HuC6280 CPU state.
    #[must_use]
    pub const fn cpu(&self) -> &Huc6280 {
        &self.cpu
    }

    /// Mutable access to the HuC6280 CPU state (for `forge-firmware` following).
    pub const fn cpu_mut(&mut self) -> &mut Huc6280 {
        &mut self.cpu
    }

    /// Read-only access to the HuC6280 PSG state (for developer diagnostics).
    #[must_use]
    pub const fn psg(&self) -> &Psg {
        &self.hw.psg
    }

    /// Read-only access to the 64 KB CD-ROM² RAM (`$80..=$87`).
    #[must_use]
    pub fn cd_ram(&self) -> &[u8] {
        &self.hw.cdrom.cd_ram
    }

    /// Mutable access to the 64 KB CD-ROM² RAM (`$80..=$87`).
    pub fn cd_ram_mut(&mut self) -> &mut [u8] {
        &mut self.hw.cdrom.cd_ram
    }

    /// Read-only access to the 192 KB Super CD-ROM² RAM (`$68..=$7F`).
    #[must_use]
    pub fn super_cd_ram(&self) -> &[u8] {
        &self.hw.cdrom.super_ram
    }

    /// Mutable access to the 192 KB Super CD-ROM² RAM (`$68..=$7F`).
    pub fn super_cd_ram_mut(&mut self) -> &mut [u8] {
        &mut self.hw.cdrom.super_ram
    }

    /// Copies the 64 KB VDC VRAM as little-endian bytes (for `forge-firmware` comparison).
    #[must_use]
    pub fn vram_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.hw.vdc.vram.len() * 2);
        for &w in &self.hw.vdc.vram {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out
    }

    /// Reads one byte from the loaded System Card ROM (used solely by `forge-firmware` to redact
    /// values equal to firmware ROM bytes; never printed).
    #[must_use]
    pub fn firmware_byte(&self, phys: u32) -> u8 {
        self.hw.hucard.read(phys)
    }

    /// Enables recording of physical ROM reads (`$00..=$1F`) for `forge-firmware` redaction.
    pub fn note_firmware_reads(&mut self) {
        self.hw.watched_reads.clear();
        self.hw.watch_reads = true;
    }

    /// Stops recording physical ROM reads and returns the recorded physical addresses.
    pub fn take_firmware_reads(&mut self) -> Vec<u32> {
        self.hw.watch_reads = false;
        std::mem::take(&mut self.hw.watched_reads)
    }

    /// Returns a human-readable snapshot of CPU/VDC/VCE/IRQ registers for diagnostics.
    #[must_use]
    pub fn debug_snapshot(&self) -> String {
        format!(
            "PC={:04X} A={:02X} X={:02X} Y={:02X} S={:02X} P={:02X} hi={} MPR={:02X?} \
             irq_dis={:02X} tiq={} tmr(en={},cnt={},rel={}) \
             vdc(CR={:04X} RCR={:04X} VPR={:04X} VDW={:04X} DCR={:04X} st={:02X} irq={}) \
             vce(ctrl={:02X} c0={:03X} c256={:03X}) cd(ph={:?} ie={:02X} is={:02X})",
            self.cpu.pc,
            self.cpu.a,
            self.cpu.x,
            self.cpu.y,
            self.cpu.s,
            self.cpu.p,
            self.cpu.high_speed,
            self.cpu.mpr,
            self.cpu.irq_disable,
            self.cpu.tiq_pending,
            self.cpu.timer.enabled,
            self.cpu.timer.counter,
            self.cpu.timer.reload,
            self.hw.vdc.regs[0x05],
            self.hw.vdc.regs[0x06],
            self.hw.vdc.regs[0x0C],
            self.hw.vdc.regs[0x0D],
            self.hw.vdc.regs[0x0F],
            self.hw.vdc.status,
            self.hw.vdc.irq_pending,
            self.hw.vce.control,
            self.hw.vce.cram[0],
            self.hw.vce.cram[256],
            self.hw.cdrom.phase,
            self.hw.cdrom.irq_enable,
            self.hw.cdrom.irq_status,
        )
    }

    /// Serializes the full machine state using `forge-state`.
    #[must_use]
    pub fn save_state(&mut self) -> Vec<u8> {
        let mut io = StateIo::save();
        self.state(&mut io);
        io.into_bytes()
    }

    /// Restores machine state from bytes produced by [`Console::save_state`].
    ///
    /// # Errors
    /// Returns an error if the state is malformed, truncated, or for another console model.
    pub fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let mut check_io = StateIo::load(bytes.to_vec());
        let mut sys_byte = u8::from(self.hw.system == System::SuperGrafx);
        let mut cd_flag = self.hw.cdrom.attached;
        check_io.section(*b"PCE0", 3, |io, _| {
            sys_byte.state(io);
            cd_flag.state(io);
        });
        if let Some(err) = check_io.failed() {
            return Err(format!("invalid pcemu savestate: {err}"));
        }
        let want_sys = if sys_byte != 0 { System::SuperGrafx } else { System::PcEngine };
        if want_sys != self.hw.system || cd_flag != self.hw.cdrom.attached {
            return Err("savestate is for a different PC Engine hardware configuration".into());
        }

        let mut io = StateIo::load(bytes.to_vec());
        self.state(&mut io);
        if let Some(err) = io.failed() {
            return Err(format!("failed to load pcemu savestate: {err}"));
        }
        Ok(())
    }
}

impl Stateful for Console {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"PCE0", 3, |io, ver| {
            let mut sys_byte = u8::from(self.hw.system == System::SuperGrafx);
            sys_byte.state(io);
            let mut cd_flag = self.hw.cdrom.attached;
            cd_flag.state(io);
            self.cycle_debt.state(io);
            self.hw.frame_master.state(io);
            self.hw.psg_synced.state(io);
            self.hw.stall_cycles.state(io);
            self.cpu.state(io);
            if self.hw.ram.len() != 0x8000 {
                self.hw.ram.resize(0x8000, 0);
            }
            self.hw.ram.state(io);
            self.hw.hucard.state(io);
            self.hw.bram.state(io);
            self.hw.vce.state(io);
            self.hw.vdc.state(io);
            if self.hw.system == System::SuperGrafx {
                self.hw.vdc2.state(io);
                self.hw.vpc.state(io);
            }
            self.hw.psg.state(io);
            self.hw.joypad.state(io);
            self.hw.cdrom.state(io);
            self.hw.arcade.state(io);
            if ver >= 2 {
                self.hw.psg_driver.state(io);
            } else if io.loading() {
                self.hw.psg_driver.reset();
            }
            if ver >= 3 {
                self.hw.grp_bios.state(io);
            } else if io.loading() {
                self.hw.grp_bios.reset();
            }
        });
    }
}
