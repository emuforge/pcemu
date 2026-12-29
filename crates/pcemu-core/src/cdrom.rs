//! NEC CD-ROM² and Super CD-ROM² SCSI-1 controller, CD-DA playback, 64 KB + 192 KB RAM, and
//! audio fader (`$1800`–`$180F`, `$18C1`–`$18C3`).

use forge_state::{StateIo, Stateful};

use crate::adpcm::Adpcm;
use crate::disc::{
    Disc, DiscTrack, SECTOR, SECTORS_PER_SECOND, bcd_msf_to_lba, from_bcd, lba_to_bcd_msf,
    sector_user_data, sectors_to_bcd_msf, to_bcd,
};
use crate::psg::SAMPLE_RATE;

/// SCSI-1 bus phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScsiPhase {
    /// Bus idle (BSY=0).
    #[default]
    BusFree,
    /// Host sending command bytes (`BSY | REQ | CD`, `0xD0`).
    Command,
    /// Drive sending data bytes to host (`BSY | REQ | IO`, `0xC8`).
    DataIn,
    /// Drive sending status byte to host (`BSY | REQ | CD | IO`, `0xD8`).
    Status,
    /// Drive sending message byte to host (`BSY | REQ | MSG | CD | IO`, `0xF8`).
    MessageIn,
}

/// CD-DA audio playback end mode (set by NEC SCSI command `0xD9`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CddaMode {
    /// Stopped / paused.
    #[default]
    Stopped,
    /// Loop back to start LBA when reaching end LBA.
    Loop,
    /// Stop and raise IRQ2 (`DATA_TRANSFER_DONE`) on end LBA.
    IrqOnEnd,
    /// Play once and stop silently on end LBA.
    PlayOnce,
}

/// IRQ2 flag bits shared by `$1802` (enable) and `$1803` (status).
pub mod cd_irq {
    /// ADPCM end of playback reached (bit 2).
    pub const ADPCM_END: u8 = 0x04;
    /// ADPCM buffer half-full or less (bit 3).
    pub const ADPCM_HALF: u8 = 0x08;
    /// Subchannel / Q-data ready (bit 4).
    pub const SUBQ: u8 = 0x10;
    /// Data transfer done / Status phase reached (bit 5).
    pub const DATA_DONE: u8 = 0x20;
    /// Data byte ready in `DATA_IN` phase (bit 6).
    pub const DATA_READY: u8 = 0x40;
}

/// Complete state of the NEC CD-ROM² / Super CD-ROM² hardware unit.
pub struct CdRom {
    /// Whether the CD-ROM² unit is attached.
    pub attached: bool,
    /// Whether Super CD-ROM² 192 KB RAM (`$68..=$7F`) and `$18C1..=$18C3` signature are enabled.
    pub super_cd: bool,
    /// Fast loading (skip simulated 1× seek delays).
    pub fast_load: bool,
    /// Attached optical disc image (read-only media, not serialized in savestates).
    disc: Option<Box<dyn Disc>>,
    /// Cached TOC tracks from `disc`.
    tracks: Vec<DiscTrack>,
    /// 64 KB CD-ROM² RAM (physical banks `$80..=$87`).
    pub cd_ram: Vec<u8>,
    /// 192 KB Super CD-ROM² RAM (physical banks `$68..=$7F`).
    pub super_ram: Vec<u8>,
    /// Embedded OKI MSM5205 ADPCM unit and 64 KB ADPCM RAM.
    pub adpcm: Adpcm,

    /// Current SCSI bus phase.
    pub phase: ScsiPhase,
    /// Latched byte written to `$1801`.
    pub data_latch: u8,
    /// IRQ2 enable mask (`$1802` bits 6..2).
    pub irq_enable: u8,
    /// Active IRQ2 flags (`$1803` bits 6..2).
    pub irq_status: u8,
    /// Previous SCSI `ACK` bit (`$1802` bit 7).
    pub ack: bool,
    /// Active SCSI command buffer.
    pub cmd_buf: [u8; 16],
    /// Bytes received in `cmd_buf`.
    pub cmd_len: usize,
    /// Expected length of the current SCSI command.
    pub cmd_expected: usize,
    /// Status byte returned in `ScsiPhase::Status`.
    pub scsi_status: u8,
    /// Message byte returned in `ScsiPhase::MessageIn`.
    pub scsi_message: u8,
    /// Pending `DATA_IN` bytes (from `READ(6)`, `SUBQ`, or `GET DIR INFO`).
    pub data_in: Vec<u8>,
    /// Read cursor inside `data_in`.
    pub data_pos: usize,
    /// Remaining sectors to stream for multi-sector `READ(6)`.
    pub read_lba: u32,
    /// Remaining sector count for multi-sector `READ(6)`.
    pub read_rem: u32,
    /// Whether `REQ` is currently asserted on the SCSI bus.
    pub req: bool,
    /// Whether `$1803` bit 1 toggles L/R audio peak meter channel.
    pub cdda_peak_right: bool,
    /// Audio fader control (`$180F`).
    pub fader: u8,

    /// CD-DA current playback sector LBA.
    pub cdda_lba: u32,
    /// CD-DA start LBA (for loop mode).
    pub cdda_start: u32,
    /// CD-DA end LBA (exclusive).
    pub cdda_end: u32,
    /// CD-DA playback mode.
    pub cdda_mode: CddaMode,
    /// CD-DA paused flag.
    pub cdda_paused: bool,
    /// Current CD-DA raw sector buffer (2352 bytes = 588 stereo 16-bit samples).
    cdda_sector: [u8; SECTOR],
    /// Current stereo sample index inside `cdda_sector` (`0..588`).
    pub cdda_sample_idx: usize,
    /// Cached L/R peak amplitudes for `$1805`/`$1806`.
    pub cdda_peak_l: u16,
    /// Cached R peak amplitude.
    pub cdda_peak_r: u16,
    /// Sense key for `REQUEST SENSE` (`0x03`).
    pub sense_key: u8,
    /// Next disc LBA for continuous `AD_CPLAY` (`$E03F`) streaming beyond 64 KB.
    pub adpcm_stream_lba: u32,
    /// Remaining sectors to stream for continuous `AD_CPLAY`.
    pub adpcm_stream_rem: u32,
    /// Whether continuous `AD_CPLAY` streaming is currently active.
    pub adpcm_stream_active: bool,
    /// Remaining video frames to yield inside paced built-in `CD_READ` (`$E009`).
    pub cd_read_wait_frames: u8,
    /// Saved `[A, X, Y, P]` registers restored when paced built-in `CD_READ` returns.
    pub cd_read_saved: [u8; 4],
    /// Optional CD-DA mix volume percentage (`100` = stock balance, not serialized).
    pub cdda_volume: u16,
    /// Optional ADPCM mix volume percentage (`100` = stock balance, not serialized).
    pub adpcm_volume: u16,
    /// Configured CD drive speed multiplier (`1`, `2`, `4`, `8`, or `0` = Fast; not serialized).
    pub speed_multiplier: u8,
}

impl Default for CdRom {
    fn default() -> Self {
        Self::detached()
    }
}

impl CdRom {
    /// Clones the CD-ROM² hardware state while attaching a new handle to the same disc image.
    #[must_use]
    pub fn clone_with_disc(&self, disc: Option<Box<dyn Disc>>) -> Self {
        Self {
            attached: self.attached,
            super_cd: self.super_cd,
            fast_load: self.fast_load,
            disc,
            tracks: self.tracks.clone(),
            cd_ram: self.cd_ram.clone(),
            super_ram: self.super_ram.clone(),
            adpcm: self.adpcm.clone(),
            phase: self.phase,
            data_latch: self.data_latch,
            irq_enable: self.irq_enable,
            irq_status: self.irq_status,
            ack: self.ack,
            cmd_buf: self.cmd_buf,
            cmd_len: self.cmd_len,
            cmd_expected: self.cmd_expected,
            scsi_status: self.scsi_status,
            scsi_message: self.scsi_message,
            data_in: self.data_in.clone(),
            data_pos: self.data_pos,
            read_lba: self.read_lba,
            read_rem: self.read_rem,
            req: self.req,
            cdda_peak_right: self.cdda_peak_right,
            fader: self.fader,
            cdda_lba: self.cdda_lba,
            cdda_start: self.cdda_start,
            cdda_end: self.cdda_end,
            cdda_mode: self.cdda_mode,
            cdda_paused: self.cdda_paused,
            cdda_sector: self.cdda_sector,
            cdda_sample_idx: self.cdda_sample_idx,
            cdda_peak_l: self.cdda_peak_l,
            cdda_peak_r: self.cdda_peak_r,
            sense_key: self.sense_key,
            adpcm_stream_lba: self.adpcm_stream_lba,
            adpcm_stream_rem: self.adpcm_stream_rem,
            adpcm_stream_active: self.adpcm_stream_active,
            cd_read_wait_frames: self.cd_read_wait_frames,
            cd_read_saved: self.cd_read_saved,
            cdda_volume: self.cdda_volume,
            adpcm_volume: self.adpcm_volume,
            speed_multiplier: self.speed_multiplier,
        }
    }

    /// Creates a detached CD-ROM² unit (for HuCard-only sessions, zero memory allocated).
    #[must_use]
    pub fn detached() -> Self {
        Self {
            attached: false,
            super_cd: false,
            fast_load: true,
            disc: None,
            tracks: Vec::new(),
            cd_ram: Vec::new(),
            super_ram: Vec::new(),
            adpcm: Adpcm::new(),
            phase: ScsiPhase::BusFree,
            data_latch: 0,
            irq_enable: 0,
            irq_status: 0,
            ack: false,
            cmd_buf: [0; 16],
            cmd_len: 0,
            cmd_expected: 0,
            scsi_status: 0,
            scsi_message: 0,
            data_in: Vec::new(),
            data_pos: 0,
            read_lba: 0,
            read_rem: 0,
            req: false,
            cdda_peak_right: false,
            fader: 0,
            cdda_lba: 0,
            cdda_start: 0,
            cdda_end: 0,
            cdda_mode: CddaMode::Stopped,
            cdda_paused: false,
            cdda_sector: [0; SECTOR],
            cdda_sample_idx: 588,
            cdda_peak_l: 0,
            cdda_peak_r: 0,
            sense_key: 0,
            adpcm_stream_lba: 0,
            adpcm_stream_rem: 0,
            adpcm_stream_active: false,
            cd_read_wait_frames: 0,
            cd_read_saved: [0; 4],
            cdda_volume: 100,
            adpcm_volume: 100,
            speed_multiplier: 1,
        }
    }

    /// Creates an attached Super CD-ROM² unit loaded with `disc`.
    #[must_use]
    pub fn new(disc: Box<dyn Disc>, super_cd: bool, fast_load: bool) -> Self {
        let tracks = disc.tracks();
        let mut cd = Self::detached();
        cd.attached = true;
        cd.super_cd = super_cd;
        cd.fast_load = fast_load;
        cd.tracks = tracks;
        cd.disc = Some(disc);
        cd.cd_ram = vec![0; 0x1_0000];
        if super_cd {
            cd.super_ram = vec![0; 0x3_0000];
        }
        cd
    }

    /// Resets CD-ROM² controller, SCSI bus, ADPCM, and RAM.
    pub fn reset(&mut self) {
        self.cd_ram.fill(0);
        self.super_ram.fill(0);
        self.adpcm.reset(true);
        self.reset_scsi();
        self.irq_enable = 0;
        self.irq_status = 0;
        self.fader = 0;
        self.cdda_mode = CddaMode::Stopped;
        self.cdda_paused = false;
        self.cdda_sample_idx = 588;
        self.cdda_peak_l = 0;
        self.cdda_peak_r = 0;
        self.adpcm_stream_lba = 0;
        self.adpcm_stream_rem = 0;
        self.adpcm_stream_active = false;
        self.cd_read_wait_frames = 0;
        self.cd_read_saved = [0; 4];
        self.sense_key = 0;
    }

    /// Resets the SCSI state machine to `BusFree`.
    pub fn reset_scsi(&mut self) {
        self.phase = ScsiPhase::BusFree;
        self.req = false;
        self.ack = false;
        self.cmd_len = 0;
        self.cmd_expected = 0;
        self.data_in.clear();
        self.data_pos = 0;
        self.read_rem = 0;
        self.irq_status &= !(cd_irq::DATA_READY | cd_irq::DATA_DONE);
    }

    /// Returns the tracks of the loaded disc.
    #[must_use]
    pub fn tracks(&self) -> &[DiscTrack] {
        &self.tracks
    }

    /// Reads one raw sector directly from the disc (used by our System Card replacement and SCSI).
    pub fn read_raw_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.disc.as_mut().is_some_and(|d| d.read(lba, out))
    }

    /// Returns whether CD-ROM² or ADPCM is currently asserting `IRQ2`.
    #[must_use]
    pub fn irq_pending(&self) -> bool {
        let mut flags = self.irq_status;
        if self.adpcm.half_full {
            flags |= cd_irq::ADPCM_HALF;
        }
        if self.adpcm.end_reached {
            flags |= cd_irq::ADPCM_END;
        }
        (flags & self.irq_enable & 0x7C) != 0
    }

    /// Total sectors on the disc (end of last track).
    #[must_use]
    pub fn disc_end_lba(&self) -> u32 {
        self.tracks.last().map_or(0, |t| t.end)
    }

    /// Resolves a NEC audio position (`cmd[2..5]` + `cmd[9]` addressing mode) into an LBA.
    fn resolve_nec_position(&self, cmd: &[u8]) -> u32 {
        match (cmd[9] >> 6) & 3 {
            // 00: 24-bit LBA in cmd[2..=4]
            0 => (u32::from(cmd[2]) << 16) | (u32::from(cmd[3]) << 8) | u32::from(cmd[4]),
            // 01: BCD MSF in cmd[2..=4]
            1 => bcd_msf_to_lba(cmd[2], cmd[3], cmd[4]),
            // 10: BCD track number in cmd[2]
            2 => {
                let trk = from_bcd(cmd[2]);
                self.tracks
                    .iter()
                    .find(|t| t.number == trk)
                    .map_or(self.disc_end_lba(), |t| t.start)
            }
            _ => 0,
        }
    }

    fn scsi_cmd_length(opcode: u8) -> usize {
        match opcode {
            0x00 | 0x03 | 0x08 | 0x15 => 6,
            0xD8..=0xDF => 10,
            _ => 6,
        }
    }

    fn enter_status(&mut self, status: u8) {
        self.scsi_status = status;
        self.scsi_message = 0x00;
        self.phase = ScsiPhase::Status;
        self.req = true;
        self.irq_status &= !cd_irq::DATA_READY;
        self.irq_status |= cd_irq::DATA_DONE;
    }

    fn enter_data_in(&mut self, bytes: Vec<u8>) {
        self.data_in = bytes;
        self.data_pos = 0;
        self.phase = ScsiPhase::DataIn;
        self.req = true;
        self.irq_status |= cd_irq::DATA_READY;
        self.irq_status &= !cd_irq::DATA_DONE;
    }

    /// Loads the next sector of an ongoing `READ(6)` into `data_in`.
    fn load_next_read_sector(&mut self) {
        let mut raw = [0u8; SECTOR];
        let _ = self.read_raw_sector(self.read_lba, &mut raw);
        self.read_lba += 1;
        self.read_rem -= 1;
        self.enter_data_in(sector_user_data(&raw).to_vec());
    }

    /// Executes a complete SCSI command in `self.cmd_buf[..self.cmd_len]`.
    fn execute_scsi_command(&mut self) {
        let cmd = self.cmd_buf;
        match cmd[0] {
            // 0x00: TEST UNIT READY
            0x00 => {
                self.sense_key = 0;
                self.enter_status(0x00);
            }
            // 0x03: REQUEST SENSE
            0x03 => {
                let mut resp = vec![0u8; usize::from(cmd[4]).max(18)];
                resp[0] = 0x70;
                resp[2] = self.sense_key;
                self.sense_key = 0;
                self.enter_data_in(resp);
            }
            // 0x08: READ(6)
            0x08 => {
                // Stop CD-DA playback during data reads (hardware shares one laser head).
                self.cdda_mode = CddaMode::Stopped;
                let lba =
                    (u32::from(cmd[1] & 0x1F) << 16) | (u32::from(cmd[2]) << 8) | u32::from(cmd[3]);
                let count = u32::from(cmd[4]);
                if count == 0 {
                    self.enter_status(0x00);
                } else {
                    self.read_lba = lba;
                    self.read_rem = count;
                    self.load_next_read_sector();
                    // If ADPCM DMA is armed, stream sectors into ADPCM RAM immediately.
                    self.run_adpcm_dma();
                }
            }
            // 0xD8: NEC AUDIO START POSITION
            0xD8 => {
                let pos = self.resolve_nec_position(&cmd);
                self.cdda_start = pos;
                self.cdda_lba = pos;
                self.cdda_end = self.disc_end_lba();
                self.cdda_sample_idx = 588;
                self.cdda_paused = cmd[1] == 0;
                self.cdda_mode = if cmd[1] == 0 { CddaMode::Stopped } else { CddaMode::PlayOnce };
                self.enter_status(0x00);
            }
            // 0xD9: NEC AUDIO STOP POSITION
            0xD9 => {
                let end_pos = self.resolve_nec_position(&cmd);
                self.cdda_end = end_pos;
                self.cdda_paused = false;
                self.cdda_mode = match cmd[1] & 3 {
                    0 => CddaMode::Stopped,
                    1 => CddaMode::Loop,
                    2 => CddaMode::IrqOnEnd,
                    _ => CddaMode::PlayOnce,
                };
                self.enter_status(0x00);
            }
            // 0xDA: NEC PAUSE
            0xDA => {
                self.cdda_paused = true;
                self.enter_status(0x00);
            }
            // 0xDD: NEC READ SUBCHANNEL Q
            0xDD => {
                let lba = self.cdda_lba;
                let track = self
                    .tracks
                    .iter()
                    .find(|t| lba >= t.pause && lba < t.end)
                    .or_else(|| self.tracks.first());
                let (tnum, is_audio, rel_lba) = match track {
                    Some(t) => (t.number, t.audio, lba.saturating_sub(t.start)),
                    None => (1, false, 0),
                };
                let (rm, rs, rf) = sectors_to_bcd_msf(rel_lba);
                let (am, as_, af) = lba_to_bcd_msf(lba);
                let audio_st = if self.cdda_mode == CddaMode::Stopped {
                    0x03 // stopped
                } else if self.cdda_paused {
                    0x02 // paused
                } else {
                    0x00 // playing
                };
                let resp = vec![
                    audio_st,
                    if is_audio { 0x00 } else { 0x04 },
                    to_bcd(tnum),
                    0x01, // index 1
                    rm,
                    rs,
                    rf,
                    am,
                    as_,
                    af,
                ];
                self.enter_data_in(resp);
            }
            // 0xDE: NEC GET DIR INFO (TOC)
            0xDE => {
                let mut resp = vec![0u8; 4];
                match cmd[1] {
                    0 => {
                        let first = self.tracks.first().map_or(1, |t| t.number);
                        let last = self.tracks.last().map_or(1, |t| t.number);
                        resp[0] = to_bcd(first);
                        resp[1] = to_bcd(last);
                    }
                    1 => {
                        let (m, s, f) = lba_to_bcd_msf(self.disc_end_lba());
                        resp[0] = m;
                        resp[1] = s;
                        resp[2] = f;
                    }
                    2 => {
                        let trk = from_bcd(cmd[2]);
                        if let Some(t) = self.tracks.iter().find(|t| t.number == trk) {
                            let (m, s, f) = lba_to_bcd_msf(t.start);
                            resp[0] = m;
                            resp[1] = s;
                            resp[2] = f;
                            resp[3] = if t.audio { 0x00 } else { 0x04 };
                        } else {
                            let (m, s, f) = lba_to_bcd_msf(self.disc_end_lba());
                            resp[0] = m;
                            resp[1] = s;
                            resp[2] = f;
                        }
                    }
                    _ => {}
                }
                self.enter_data_in(resp);
            }
            _ => {
                self.enter_status(0x00);
            }
        }
    }

    /// Consumes the current SCSI byte when the host pulses `ACK` (or reads `$1808`).
    fn advance_scsi_byte(&mut self) {
        match self.phase {
            ScsiPhase::BusFree => {}
            ScsiPhase::Command => {
                if self.cmd_len < self.cmd_buf.len() {
                    self.cmd_buf[self.cmd_len] = self.data_latch;
                    self.cmd_len += 1;
                    if self.cmd_len == 1 {
                        self.cmd_expected = Self::scsi_cmd_length(self.cmd_buf[0]);
                    }
                    if self.cmd_len >= self.cmd_expected {
                        self.execute_scsi_command();
                    }
                }
            }
            ScsiPhase::DataIn => {
                self.data_pos += 1;
                if self.data_pos >= self.data_in.len() {
                    if self.read_rem > 0 {
                        self.load_next_read_sector();
                    } else {
                        self.enter_status(0x00);
                    }
                }
            }
            ScsiPhase::Status => {
                self.phase = ScsiPhase::MessageIn;
                self.req = true;
            }
            ScsiPhase::MessageIn => {
                self.phase = ScsiPhase::BusFree;
                self.req = false;
                self.irq_status &= !(cd_irq::DATA_READY | cd_irq::DATA_DONE);
            }
        }
    }

    /// Streams pending `DATA_IN` bytes into ADPCM RAM when `$180B` DMA is active.
    fn run_adpcm_dma(&mut self) {
        if (self.adpcm.dma_ctrl & 0x03) == 0 {
            return;
        }
        while self.phase == ScsiPhase::DataIn {
            let byte = self.data_in.get(self.data_pos).copied().unwrap_or(0);
            self.adpcm.write_data(byte);
            self.advance_scsi_byte();
        }
        // Single-shot DMA clears bit 0 upon completion.
        self.adpcm.dma_ctrl &= !0x01;
    }

    /// Reads the current byte on the SCSI data bus (`$1801`).
    fn current_scsi_data(&self) -> u8 {
        match self.phase {
            ScsiPhase::DataIn => self.data_in.get(self.data_pos).copied().unwrap_or(0),
            ScsiPhase::Status => self.scsi_status,
            ScsiPhase::MessageIn => self.scsi_message,
            _ => self.data_latch,
        }
    }

    /// Reads a CD-ROM² / ADPCM I/O register (`$1800`–`$18FF`).
    /// Returns `(value, lock_bram)` where `lock_bram` is `true` on `$1803` reads.
    pub fn read_io(&mut self, off: u16) -> (u8, bool) {
        if !self.attached {
            return (0xFF, false);
        }
        match off {
            0x1800 => {
                let mut st = 0u8;
                match self.phase {
                    ScsiPhase::BusFree => {}
                    ScsiPhase::Command => st = 0x90,   // BSY | CD
                    ScsiPhase::DataIn => st = 0x88,    // BSY | IO
                    ScsiPhase::Status => st = 0x98,    // BSY | CD | IO
                    ScsiPhase::MessageIn => st = 0xB8, // BSY | MSG | CD | IO
                }
                if self.req && !self.ack {
                    st |= 0x40; // REQ
                }
                (st, false)
            }
            0x1801 => (self.current_scsi_data(), false),
            0x1802 => (self.irq_enable | if self.ack { 0x80 } else { 0 }, false),
            0x1803 => {
                let mut flags = self.irq_status & 0x7C;
                if self.adpcm.half_full {
                    flags |= cd_irq::ADPCM_HALF;
                }
                if self.adpcm.end_reached {
                    flags |= cd_irq::ADPCM_END;
                }
                let lr_bit = if self.cdda_peak_right { 0x02 } else { 0x00 };
                self.cdda_peak_right = !self.cdda_peak_right;
                (flags | lr_bit | 0x01, true)
            }
            0x1804 => (0x00, false),
            0x1805 => {
                let v = if self.cdda_peak_right { self.cdda_peak_r } else { self.cdda_peak_l };
                ((v & 0xFF) as u8, false)
            }
            0x1806 => {
                let v = if self.cdda_peak_right { self.cdda_peak_r } else { self.cdda_peak_l };
                ((v >> 8) as u8, false)
            }
            0x1808 => {
                // Auto-handshake SCSI data read (used by TIN/TIA bursts).
                let byte = self.current_scsi_data();
                if self.phase == ScsiPhase::DataIn {
                    self.advance_scsi_byte();
                }
                (byte, false)
            }
            0x180A => (self.adpcm.read_data(), false),
            0x180B => (self.adpcm.dma_ctrl, false),
            0x180C => (self.adpcm.read_status(), false),
            0x180D => (self.adpcm.control, false),
            0x180E => (self.adpcm.freq, false),
            0x180F => (self.fader, false),
            // Super CD-ROM² / PC Engine Duo identification bytes ($18C1..=$18C3, $18C5..=$18C7).
            0x18C1 if self.super_cd => (0xAA, false),
            0x18C2 if self.super_cd => (0x55, false),
            0x18C3 if self.super_cd => (0x00, false),
            0x18C5 if self.super_cd => (0xAA, false),
            0x18C6 if self.super_cd => (0x55, false),
            0x18C7 if self.super_cd => (0x03, false),
            _ => (0xFF, false),
        }
    }

    /// Writes a CD-ROM² / ADPCM I/O register (`$1800`–`$18FF`).
    pub fn write_io(&mut self, off: u16, val: u8) {
        if !self.attached {
            return;
        }
        match off {
            0x1800 => {
                // SCSI select: enters Command phase.
                self.phase = ScsiPhase::Command;
                self.req = true;
                self.cmd_len = 0;
                self.cmd_expected = 0;
                self.irq_status &= !(cd_irq::DATA_READY | cd_irq::DATA_DONE);
            }
            0x1801 => {
                self.data_latch = val;
            }
            0x1802 => {
                self.irq_enable = val & 0x7C;
                let new_ack = (val & 0x80) != 0;
                if new_ack && !self.ack && self.req {
                    self.ack = true;
                } else if !new_ack && self.ack {
                    self.ack = false;
                    self.advance_scsi_byte();
                }
            }
            0x1804 => {
                if (val & 0x02) != 0 {
                    self.reset_scsi();
                }
            }
            0x1808 => self.adpcm.write_addr_lo(val),
            0x1809 => self.adpcm.write_addr_hi(val),
            0x180A => self.adpcm.write_data(val),
            0x180B => {
                self.adpcm.dma_ctrl = val;
                self.run_adpcm_dma();
            }
            0x180D => self.adpcm.write_control(val),
            0x180E => self.adpcm.write_freq(val),
            0x180F => self.fader = val,
            _ => {}
        }
    }

    /// Stops any active continuous `AD_CPLAY` (`$E03F`) streaming transfer.
    pub fn stop_adpcm_stream(&mut self) {
        self.adpcm_stream_active = false;
        self.adpcm_stream_rem = 0;
    }

    /// Refills the 64 KB ADPCM RAM ring buffer from disc while continuous `AD_CPLAY` streaming
    /// is active and at least 32 KB (16 sectors) of buffer space is free.
    pub fn refill_adpcm_stream(&mut self) {
        if !self.adpcm_stream_active {
            return;
        }
        if !self.adpcm.playing || self.adpcm_stream_rem == 0 {
            self.adpcm_stream_active = false;
            self.adpcm_stream_rem = 0;
            return;
        }
        let mut raw = [0u8; SECTOR];
        while self.adpcm_stream_rem > 0 && self.adpcm.length <= 0x8000 {
            if !self.read_raw_sector(self.adpcm_stream_lba, &mut raw) {
                self.adpcm_stream_active = false;
                self.adpcm_stream_rem = 0;
                break;
            }
            for &b in sector_user_data(&raw) {
                self.adpcm.write_data(b);
            }
            self.adpcm_stream_lba += 1;
            self.adpcm_stream_rem -= 1;
        }
        if self.adpcm_stream_rem == 0 {
            self.adpcm_stream_active = false;
        }
    }

    /// Mixes CD-DA and ADPCM audio into the frame's 44.1 kHz stereo PCM buffer.
    pub fn mix_audio(&mut self, stereo_pcm: &mut [i16]) {
        if !self.attached {
            return;
        }
        self.refill_adpcm_stream();
        let adpcm_idle = !self.adpcm.playing;
        let cdda_idle = self.cdda_mode == CddaMode::Stopped || self.cdda_paused;
        if adpcm_idle && cdda_idle {
            self.cdda_peak_l = 0;
            self.cdda_peak_r = 0;
            return;
        }
        let mut peak_l = 0u16;
        let mut peak_r = 0u16;

        let custom_vol = self.cdda_volume != 100 || self.adpcm_volume != 100;
        let cd_vol = i32::from(self.cdda_volume);
        let ad_vol = i32::from(self.adpcm_volume);

        for frame in stereo_pcm.as_chunks_mut::<2>().0 {
            let mut ad = i32::from(self.adpcm.step_sample_44k());
            let (cd_l, cd_r) = self.next_cdda_sample();
            peak_l = peak_l.max(cd_l.unsigned_abs());
            peak_r = peak_r.max(cd_r.unsigned_abs());

            let mut cd_l_mix = i32::from(cd_l) >> 1;
            let mut cd_r_mix = i32::from(cd_r) >> 1;
            if custom_vol {
                ad = ad * ad_vol / 100;
                cd_l_mix = cd_l_mix * cd_vol / 100;
                cd_r_mix = cd_r_mix * cd_vol / 100;
            }

            let l = (i32::from(frame[0]) + ad + cd_l_mix).clamp(-32768, 32767) as i16;
            let r = (i32::from(frame[1]) + ad + cd_r_mix).clamp(-32768, 32767) as i16;
            frame[0] = l;
            frame[1] = r;
        }

        self.cdda_peak_l = peak_l;
        self.cdda_peak_r = peak_r;
        let _ = (SAMPLE_RATE, SECTORS_PER_SECOND);
    }

    /// Advances CD-DA and ADPCM state by `stereo_frames` 44.1 kHz frames without writing PCM
    /// output, keeping headless runs bit-identical to audio-enabled runs.
    pub fn advance_audio_headless(&mut self, stereo_frames: usize) {
        if !self.attached {
            return;
        }
        self.refill_adpcm_stream();
        let adpcm_idle = !self.adpcm.playing;
        let cdda_idle = self.cdda_mode == CddaMode::Stopped || self.cdda_paused;
        if adpcm_idle && cdda_idle {
            self.cdda_peak_l = 0;
            self.cdda_peak_r = 0;
            return;
        }
        let mut peak_l = 0u16;
        let mut peak_r = 0u16;
        for _ in 0..stereo_frames {
            let _ = self.adpcm.step_sample_44k();
            let (cd_l, cd_r) = self.next_cdda_sample();
            peak_l = peak_l.max(cd_l.unsigned_abs());
            peak_r = peak_r.max(cd_r.unsigned_abs());
        }
        self.cdda_peak_l = peak_l;
        self.cdda_peak_r = peak_r;
    }

    fn next_cdda_sample(&mut self) -> (i16, i16) {
        if self.cdda_mode == CddaMode::Stopped || self.cdda_paused {
            return (0, 0);
        }
        if self.cdda_sample_idx >= 588 {
            if self.cdda_lba >= self.cdda_end {
                match self.cdda_mode {
                    CddaMode::Loop => {
                        self.cdda_lba = self.cdda_start;
                    }
                    CddaMode::IrqOnEnd => {
                        self.cdda_mode = CddaMode::Stopped;
                        self.irq_status |= cd_irq::DATA_DONE;
                        return (0, 0);
                    }
                    CddaMode::PlayOnce | CddaMode::Stopped => {
                        self.cdda_mode = CddaMode::Stopped;
                        return (0, 0);
                    }
                }
            }
            let mut raw = [0u8; SECTOR];
            if !self.read_raw_sector(self.cdda_lba, &mut raw) {
                self.cdda_mode = CddaMode::Stopped;
                return (0, 0);
            }
            self.cdda_sector = raw;
            self.cdda_lba += 1;
            self.cdda_sample_idx = 0;
        }
        let off = self.cdda_sample_idx * 4;
        self.cdda_sample_idx += 1;
        let l = i16::from_le_bytes([self.cdda_sector[off], self.cdda_sector[off + 1]]);
        let r = i16::from_le_bytes([self.cdda_sector[off + 2], self.cdda_sector[off + 3]]);
        (l, r)
    }
}

impl Stateful for CdRom {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"CDRM", 2, |io, ver| {
            self.attached.state(io);
            self.super_cd.state(io);
            if self.attached {
                if self.cd_ram.len() != 0x1_0000 {
                    self.cd_ram.resize(0x1_0000, 0);
                }
                self.cd_ram.state(io);
                if self.super_cd {
                    if self.super_ram.len() != 0x3_0000 {
                        self.super_ram.resize(0x3_0000, 0);
                    }
                    self.super_ram.state(io);
                }
                self.adpcm.state(io);
                let mut ph = self.phase as u8;
                ph.state(io);
                self.phase = match ph {
                    1 => ScsiPhase::Command,
                    2 => ScsiPhase::DataIn,
                    3 => ScsiPhase::Status,
                    4 => ScsiPhase::MessageIn,
                    _ => ScsiPhase::BusFree,
                };
                self.data_latch.state(io);
                self.irq_enable.state(io);
                self.irq_status.state(io);
                self.ack.state(io);
                self.cmd_buf.state(io);
                let mut clen = self.cmd_len as u8;
                let mut cexp = self.cmd_expected as u8;
                clen.state(io);
                cexp.state(io);
                self.cmd_len = usize::from(clen).min(16);
                self.cmd_expected = usize::from(cexp).min(16);
                self.scsi_status.state(io);
                self.scsi_message.state(io);
                self.data_in.state(io);
                let mut dpos = self.data_pos as u32;
                dpos.state(io);
                self.data_pos = (dpos as usize).min(self.data_in.len());
                self.read_lba.state(io);
                self.read_rem.state(io);
                self.req.state(io);
                self.cdda_peak_right.state(io);
                self.fader.state(io);
                self.cdda_lba.state(io);
                self.cdda_start.state(io);
                self.cdda_end.state(io);
                let mut cm = self.cdda_mode as u8;
                cm.state(io);
                self.cdda_mode = match cm {
                    1 => CddaMode::Loop,
                    2 => CddaMode::IrqOnEnd,
                    3 => CddaMode::PlayOnce,
                    _ => CddaMode::Stopped,
                };
                self.cdda_paused.state(io);
                let mut sidx = self.cdda_sample_idx as u16;
                sidx.state(io);
                self.cdda_sample_idx = usize::from(sidx).min(588);
                self.cdda_peak_l.state(io);
                self.cdda_peak_r.state(io);
                self.sense_key.state(io);
                if ver >= 2 {
                    self.adpcm_stream_lba.state(io);
                    self.adpcm_stream_rem.state(io);
                    self.adpcm_stream_active.state(io);
                    self.cd_read_wait_frames.state(io);
                    self.cd_read_saved.state(io);
                } else if io.loading() {
                    self.adpcm_stream_lba = 0;
                    self.adpcm_stream_rem = 0;
                    self.adpcm_stream_active = false;
                    self.cd_read_wait_frames = 0;
                    self.cd_read_saved = [0; 4];
                }
            }
        });
    }
}
