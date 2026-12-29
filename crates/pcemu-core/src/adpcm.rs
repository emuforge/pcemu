//! OKI MSM5205 4-bit ADPCM sound subsystem for the PC Engine CD-ROM² (`$1808`–`$180E`).
//!
//! Uses the standard 49-entry step-size table and differential decoding algorithm from the
//! OKI Semiconductor MSM5205 data sheet, paired with 64 KB of ADPCM sample RAM.

use forge_state::{StateIo, Stateful};

use crate::psg::{MASTER_CLOCK_HZ, SAMPLE_RATE};

/// OKI MSM5205 49-entry quantization step-size table (from the OKI MSM5205 data sheet).
const STEP_TABLE: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
    143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552,
];

/// OKI MSM5205 step-index adjustment per 3-bit magnitude (`0..=7`).
const INDEX_DELTA: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// Precomputed per-44.1kHz-sample ADPCM phase increments for all 16 divider values (`$180E`).
const PHASE_INC: [f64; 16] = {
    let mut table = [0.0; 16];
    let mut f = 0usize;
    while f < 16 {
        let adpcm_hz = 32_000.0 / (16 - f) as f64;
        table[f] = adpcm_hz / SAMPLE_RATE as f64;
        f += 1;
    }
    table
};

/// Complete state of the CD-ROM² OKI MSM5205 ADPCM unit and 64 KB sample RAM.
#[derive(Clone, Debug)]
pub struct Adpcm {
    /// 64 KB ADPCM sample RAM.
    pub ram: Vec<u8>,
    /// 16-bit address latch written via `$1808` (lo) and `$1809` (hi).
    pub addr_latch: u16,
    /// Current 16-bit RAM read pointer.
    pub read_addr: u16,
    /// Current 16-bit RAM write pointer.
    pub write_addr: u16,
    /// Number of valid bytes remaining in the ADPCM buffer (`0..=65536`).
    pub length: u32,
    /// Control register (`$180D`).
    pub control: u8,
    /// Playback frequency register (`$180E`, lower 4 bits: `rate = 32000 / (16 - freq)` Hz).
    pub freq: u8,
    /// DMA control register (`$180B`).
    pub dma_ctrl: u8,
    /// Active playback flag.
    pub playing: bool,
    /// End-of-buffer reached flag (`$180C` bit 0 / IRQ2 bit 2).
    pub end_reached: bool,
    /// Half-full flag (`length <= 32768`, IRQ2 bit 3).
    pub half_full: bool,
    /// Prefetched RAM byte for CPU reads via `$180A`.
    pub read_buf: u8,
    /// Remaining dummy reads required on `$180A` after setting `read_addr` (`$180D` bit 3).
    pub read_dummy: u8,
    /// Whether the next nibble to decode is the low nibble of `nibble_byte`.
    pub low_nibble: bool,
    /// Current byte being decoded into two 4-bit ADPCM nibbles.
    pub nibble_byte: u8,
    /// MSM5205 12-bit decoded accumulator (`0..=4095`, centered at `2048`).
    pub signal: i32,
    /// MSM5205 step-table index (`0..=48`).
    pub step_idx: i32,
    /// Fractional accumulator for ADPCM sample clock stepping from 44.1 kHz output ticks.
    pub sample_phase: f64,
    /// Current 16-bit signed output sample.
    pub current_sample: i16,
}

impl Default for Adpcm {
    fn default() -> Self {
        Self::new()
    }
}

impl Adpcm {
    /// Creates a reset ADPCM unit with 64 KB zeroed RAM.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ram: vec![0; 0x1_0000],
            addr_latch: 0,
            read_addr: 0,
            write_addr: 0,
            length: 0,
            control: 0,
            freq: 0,
            dma_ctrl: 0,
            playing: false,
            end_reached: false,
            half_full: true,
            read_buf: 0,
            read_dummy: 0,
            low_nibble: false,
            nibble_byte: 0,
            signal: 2048,
            step_idx: 0,
            sample_phase: 0.0,
            current_sample: 0,
        }
    }

    /// Resets the MSM5205 decoder and pointers (RAM contents are preserved on soft reset).
    pub fn reset(&mut self, clear_ram: bool) {
        if clear_ram {
            self.ram.fill(0);
        }
        self.addr_latch = 0;
        self.read_addr = 0;
        self.write_addr = 0;
        self.length = 0;
        self.control = 0;
        self.dma_ctrl = 0;
        self.playing = false;
        self.end_reached = false;
        self.half_full = true;
        self.read_buf = 0;
        self.read_dummy = 0;
        self.low_nibble = false;
        self.nibble_byte = 0;
        self.signal = 2048;
        self.step_idx = 0;
        self.sample_phase = 0.0;
        self.current_sample = 0;
    }

    /// Updates `half_full` and `end_reached` flags from `self.length`.
    #[inline(always)]
    fn update_flags(&mut self) {
        self.half_full = self.length <= 0x8000;
        if self.length == 0 {
            self.end_reached = true;
        }
    }

    /// Writes `$1808` (address latch low).
    pub fn write_addr_lo(&mut self, val: u8) {
        self.addr_latch = (self.addr_latch & 0xFF00) | u16::from(val);
    }

    /// Writes `$1809` (address latch high).
    pub fn write_addr_hi(&mut self, val: u8) {
        self.addr_latch = (self.addr_latch & 0x00FF) | (u16::from(val) << 8);
    }

    /// Reads one byte from ADPCM RAM via `$180A` (2-byte hardware dummy-read pipeline after
    /// `$180D` bit 3 sets the read address).
    pub fn read_data(&mut self) -> u8 {
        if self.read_dummy > 0 {
            self.read_dummy -= 1;
            return self.read_buf;
        }
        let out = self.ram[usize::from(self.read_addr)];
        self.read_buf = out;
        self.read_addr = self.read_addr.wrapping_add(1);
        if self.length > 0 {
            self.length -= 1;
            self.update_flags();
        }
        out
    }

    /// Writes one byte to ADPCM RAM via `$180A` (or SCSI→ADPCM DMA).
    pub fn write_data(&mut self, val: u8) {
        self.ram[usize::from(self.write_addr)] = val;
        self.write_addr = self.write_addr.wrapping_add(1);
        self.length = (self.length + 1).min(0x1_0000);
        self.half_full = self.length <= 0x8000;
        if self.length > 0 {
            self.end_reached = false;
        }
    }

    /// Reads `$180C` (ADPCM status).
    #[must_use]
    pub fn read_status(&self) -> u8 {
        let mut s = 0u8;
        if self.end_reached {
            s |= 0x01;
        }
        if self.playing {
            s |= 0x08;
        }
        s
    }

    /// Writes `$180D` (ADPCM control).
    pub fn write_control(&mut self, val: u8) {
        if (val & 0x80) != 0 {
            self.reset(false);
            return;
        }
        if (val & 0x02) != 0 {
            self.write_addr = self.addr_latch;
        }
        if (val & 0x08) != 0 {
            self.read_addr = self.addr_latch;
            self.read_dummy = 2;
            self.low_nibble = false;
        }
        if (val & 0x10) != 0 {
            // Length latch counts bytes; 0 means 65536 if non-empty or 0 until written.
            self.length = u32::from(self.addr_latch);
            self.end_reached = false;
            self.half_full = self.length <= 0x8000;
        }
        let prev_play = self.playing;
        self.playing = (val & 0x20) != 0;
        if self.playing && !prev_play {
            self.signal = 2048;
            self.step_idx = 0;
            self.low_nibble = false;
            self.end_reached = false;
        }
        self.control = val;
    }

    /// Writes `$180E` (playback rate divider).
    pub fn write_freq(&mut self, val: u8) {
        self.freq = val & 0x0F;
    }

    /// Decodes one 4-bit OKI MSM5205 nibble and updates `self.signal`, `self.step_idx`, and
    /// `self.current_sample`.
    fn decode_nibble(&mut self, nibble: u8) {
        let step = STEP_TABLE[self.step_idx as usize];
        let mag = nibble & 7;
        let mut diff = step >> 3;
        if (mag & 4) != 0 {
            diff += step;
        }
        if (mag & 2) != 0 {
            diff += step >> 1;
        }
        if (mag & 1) != 0 {
            diff += step >> 2;
        }
        if (nibble & 8) != 0 {
            self.signal = (self.signal - diff).max(0);
        } else {
            self.signal = (self.signal + diff).min(4095);
        }
        self.step_idx = (self.step_idx + INDEX_DELTA[usize::from(mag)]).clamp(0, 48);
        // Scale 12-bit centered sample (-2048..+2047) to 16-bit signed audio.
        self.current_sample = ((self.signal - 2048) * 10).clamp(-32768, 32767) as i16;
    }

    /// Steps the MSM5205 decoder by one 44.1 kHz output sample interval and returns the mono
    /// 16-bit sample.
    pub fn step_sample_44k(&mut self) -> i16 {
        if !self.playing {
            return 0;
        }
        self.sample_phase += PHASE_INC[usize::from(self.freq & 0x0F)];
        while self.sample_phase >= 1.0 {
            self.sample_phase -= 1.0;
            if !self.low_nibble {
                if self.length == 0 {
                    self.end_reached = true;
                    if (self.control & 0x40) != 0 {
                        self.playing = false;
                        self.control &= !0x60;
                        self.current_sample = 0;
                        return 0;
                    }
                    self.nibble_byte = 0;
                } else {
                    self.nibble_byte = self.ram[usize::from(self.read_addr)];
                    self.read_addr = self.read_addr.wrapping_add(1);
                    self.length -= 1;
                    self.update_flags();
                }
                let hi = (self.nibble_byte >> 4) & 0x0F;
                self.low_nibble = true;
                self.decode_nibble(hi);
            } else {
                let lo = self.nibble_byte & 0x0F;
                self.low_nibble = false;
                self.decode_nibble(lo);
            }
        }
        let _ = MASTER_CLOCK_HZ;
        self.current_sample
    }
}

impl Stateful for Adpcm {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"ADPC", 2, |io, ver| {
            if self.ram.len() != 0x1_0000 {
                self.ram.resize(0x1_0000, 0);
            }
            self.ram.state(io);
            self.addr_latch.state(io);
            self.read_addr.state(io);
            self.write_addr.state(io);
            self.length.state(io);
            self.control.state(io);
            self.freq.state(io);
            self.dma_ctrl.state(io);
            self.playing.state(io);
            self.end_reached.state(io);
            self.half_full.state(io);
            self.read_buf.state(io);
            if ver >= 2 {
                self.read_dummy.state(io);
            } else if io.loading() {
                self.read_dummy = 0;
            }
            self.low_nibble.state(io);
            self.nibble_byte.state(io);
            self.signal.state(io);
            self.step_idx.state(io);
            let mut phase_bits = self.sample_phase.to_bits();
            phase_bits.state(io);
            self.sample_phase = f64::from_bits(phase_bits);
            self.current_sample.state(io);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adpcm_read_after_setting_read_addr_requires_two_dummy_reads() {
        let mut adpcm = Adpcm::new();
        adpcm.ram[0x2000] = 0x11;
        adpcm.ram[0x2001] = 0x22;
        adpcm.ram[0x2002] = 0x33;

        adpcm.write_addr_lo(0x00);
        adpcm.write_addr_hi(0x20);
        adpcm.write_control(0x08); // SET_READ_ADDR

        // Two hardware dummy reads before the first real byte at $2000.
        let _ = adpcm.read_data();
        let _ = adpcm.read_data();
        assert_eq!(adpcm.read_data(), 0x11);
        assert_eq!(adpcm.read_data(), 0x22);
        assert_eq!(adpcm.read_data(), 0x33);
    }

    #[test]
    fn adpcm_auto_stop_clears_control_play_bits() {
        let mut adpcm = Adpcm::new();
        adpcm.length = 2;
        adpcm.write_freq(0x0E);
        adpcm.write_control(0x60); // play + auto-stop
        assert_eq!(adpcm.control & 0x60, 0x60);
        for _ in 0..100 {
            let _ = adpcm.step_sample_44k();
        }
        assert!(!adpcm.playing);
        assert!(adpcm.end_reached);
        assert_eq!(adpcm.control & 0x60, 0);
    }
}
