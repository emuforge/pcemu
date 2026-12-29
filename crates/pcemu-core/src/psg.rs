//! HuC6280 6-channel wavetable Programmable Sound Generator (PSG).
//!
//! Clocked at `3.579545 MHz` (`21.47727 MHz / 6`). Supports 32×5-bit wavetable playback on all
//! six channels, Direct D/A (DDA) streaming, 18-bit LFSR noise on channels 4 and 5, LFO frequency
//! modulation of channel 0 by channel 1, and 1.5 dB logarithmic per-channel + global stereo
//! balance mixing into 44.1 kHz stereo PCM.

use forge_state::{StateIo, Stateful};

/// Output sample rate in Hz.
pub const SAMPLE_RATE: u32 = 44_100;
/// Master clock frequency in Hz (`21.477272... MHz`).
pub const MASTER_CLOCK_HZ: f64 = 21_477_272.727_272_727;
/// Master clock cycles per PSG tick (`21.47727 MHz / 3.579545 MHz = 6`).
pub const MASTER_PER_PSG_TICK: u32 = 6;
/// PSG ticks (`3.579545 MHz`) per 44.1 kHz output sample.
const TICKS_PER_SAMPLE: f64 = (MASTER_CLOCK_HZ / MASTER_PER_PSG_TICK as f64) / SAMPLE_RATE as f64;

/// Precomputed 1.5 dB/step volume table (`0` = loudest, `91` = quietest; `>= 92` = 0).
/// Computed from `10^(-step * 1.5 / 20)` scaled to 16-bit range for 6 channels.
fn build_volume_table() -> [i32; 96] {
    let mut table = [0i32; 96];
    for (step, slot) in table.iter_mut().enumerate().take(92) {
        let db = -(step as f64) * 1.5;
        let linear = 10.0_f64.powf(db / 20.0);
        // Scale so 6 full-volume channels with ±16 sample swing stay well within i16 without clipping.
        *slot = (linear * 240.0).round() as i32;
    }
    table
}

/// State of one HuC6280 PSG channel.
#[derive(Clone, Debug)]
pub struct Channel {
    /// 12-bit frequency period (`$0802`–`$0803`).
    pub freq: u16,
    /// Control byte (`$0804`): bit 7 = enable, bit 6 = DDA, bits 4..0 = volume (`0..=31`).
    pub control: u8,
    /// Stereo balance (`$0805`): bits 7..4 = left (`0..=15`), bits 3..0 = right (`0..=15`).
    pub balance: u8,
    /// 32 × 5-bit unsigned waveform samples (`0..=31`).
    pub wave: [u8; 32],
    /// Current waveform write/read index (`0..=31`).
    pub wave_idx: u8,
    /// Current output sample (`0..=31`, updated by wavetable, DDA, or noise).
    pub sample: u8,
    /// Period countdown in PSG ticks (`3.579545 MHz`).
    pub counter: i32,
    /// Noise control (`$0807`, channels 4 and 5 only): bit 7 = enable, bits 4..0 = freq.
    pub noise_ctrl: u8,
    /// Noise countdown in PSG ticks.
    pub noise_counter: i32,
    /// 18-bit LFSR state for noise generation.
    pub lfsr: u32,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            freq: 0,
            control: 0,
            balance: 0,
            wave: [0; 32],
            wave_idx: 0,
            sample: 0,
            counter: 1,
            noise_ctrl: 0,
            noise_counter: 1,
            lfsr: 1,
        }
    }
}

impl Channel {
    /// Returns the effective 12-bit period (`0` acts as `4096`).
    #[inline(always)]
    const fn effective_period(&self) -> i32 {
        if self.freq == 0 { 4096 } else { self.freq as i32 }
    }

    #[inline(always)]
    const fn enabled(&self) -> bool {
        (self.control & 0x80) != 0
    }

    #[inline(always)]
    const fn dda(&self) -> bool {
        (self.control & 0x40) != 0
    }

    #[inline(always)]
    const fn noise_enabled(&self) -> bool {
        (self.noise_ctrl & 0x80) != 0
    }
}

/// Complete state of the HuC6280 6-channel PSG.
#[derive(Clone, Debug)]
pub struct Psg {
    /// Selected channel (`$0800` bits 2..0, valid `0..=5`).
    pub select: u8,
    /// Global stereo balance (`$0801`): bits 7..4 = left, bits 3..0 = right.
    pub global_balance: u8,
    /// LFO frequency (`$0808`).
    pub lfo_freq: u8,
    /// LFO control (`$0809`): bit 7 = halt/reset, bits 1..0 = modulation shift mode.
    pub lfo_ctrl: u8,
    /// Six wavetable/DDA channels (4 and 5 also support LFSR noise).
    pub channels: [Channel; 6],
    /// Residual master clock cycles not yet converted to PSG ticks.
    pub master_rem: u32,
    /// Fractional accumulator for 44.1 kHz stereo resampling (in units of `MASTER_CLOCK_HZ`).
    pub sample_accum: f64,
    /// Running box-filter accumulators over the current output sample interval.
    pub mix_left: i64,
    /// Running box-filter accumulator (right).
    pub mix_right: i64,
    /// Number of PSG ticks accumulated into `mix_left`/`mix_right`.
    pub mix_count: u32,
    /// DC-blocking high-pass filter state (left/right prev input & output).
    pub dc_in_l: f32,
    /// DC-blocking high-pass filter state (right prev input).
    pub dc_in_r: f32,
    /// DC-blocking high-pass filter state (left prev output).
    pub dc_out_l: f32,
    /// DC-blocking high-pass filter state (right prev output).
    pub dc_out_r: f32,
    /// Precomputed 1.5 dB volume attenuation table.
    vol_table: [i32; 96],
    /// Cached per-channel left gain (updated on register 1, 4, 5, 9 writes and state load).
    gain_l: [i32; 6],
    /// Cached per-channel right gain (updated on register 1, 4, 5, 9 writes and state load).
    gain_r: [i32; 6],
    /// Bitmask of channels currently producing audio (`bit i` = enabled and not used as LFO).
    active_mask: u8,
    /// Interleaved stereo 16-bit PCM buffer for the current frame.
    pub buffer: Vec<i16>,
    /// Whether HuC6280A PSG revision behavior is selected (`false` = original HuC6280).
    pub rev_a: bool,
}

impl Default for Psg {
    fn default() -> Self {
        Self::new()
    }
}

impl Psg {
    /// Creates a reset HuC6280 PSG.
    #[must_use]
    pub fn new() -> Self {
        Self {
            select: 0,
            global_balance: 0,
            lfo_freq: 0,
            lfo_ctrl: 0,
            channels: core::array::from_fn(|_| Channel::default()),
            master_rem: 0,
            sample_accum: 0.0,
            mix_left: 0,
            mix_right: 0,
            mix_count: 0,
            dc_in_l: 0.0,
            dc_in_r: 0.0,
            dc_out_l: 0.0,
            dc_out_r: 0.0,
            vol_table: build_volume_table(),
            gain_l: [0; 6],
            gain_r: [0; 6],
            active_mask: 0,
            buffer: Vec::with_capacity(2048),
            rev_a: false,
        }
    }

    /// Resets all PSG registers and clears the audio buffer.
    pub fn reset(&mut self) {
        self.select = 0;
        self.global_balance = 0;
        self.lfo_freq = 0;
        self.lfo_ctrl = 0;
        for ch in &mut self.channels {
            *ch = Channel::default();
        }
        self.master_rem = 0;
        self.sample_accum = 0.0;
        self.mix_left = 0;
        self.mix_right = 0;
        self.mix_count = 0;
        self.dc_in_l = 0.0;
        self.dc_in_r = 0.0;
        self.dc_out_l = 0.0;
        self.dc_out_r = 0.0;
        self.gain_l = [0; 6];
        self.gain_r = [0; 6];
        self.active_mask = 0;
        self.buffer.clear();
    }

    #[inline(always)]
    const fn lfo_active(&self) -> bool {
        (self.lfo_ctrl & 3) != 0 && (self.lfo_ctrl & 0x80) == 0
    }

    fn recompute_channel_gain(&mut self, i: usize) {
        let lfo_active = self.lfo_active();
        let ch = &self.channels[i];
        if !ch.enabled() || (i == 1 && lfo_active) {
            self.gain_l[i] = 0;
            self.gain_r[i] = 0;
            self.active_mask &= !(1 << i);
            return;
        }
        let global_l = usize::from(15 - ((self.global_balance >> 4) & 0x0F)) * 2;
        let global_r = usize::from(15 - (self.global_balance & 0x0F)) * 2;
        let vol = usize::from(31 - (ch.control & 0x1F));
        let ch_l = usize::from(15 - ((ch.balance >> 4) & 0x0F)) * 2;
        let ch_r = usize::from(15 - (ch.balance & 0x0F)) * 2;
        self.gain_l[i] = self.vol_table[(vol + global_l + ch_l).min(95)];
        self.gain_r[i] = self.vol_table[(vol + global_r + ch_r).min(95)];
        self.active_mask |= 1 << i;
    }

    fn recompute_all_gains(&mut self) {
        self.active_mask = 0;
        for i in 0..6 {
            self.recompute_channel_gain(i);
        }
    }

    /// Clears the output PCM buffer at the beginning of a frame.
    pub fn clear_buffer(&mut self) {
        self.buffer.clear();
    }

    /// Writes a PSG register (`$0800`–`$0BFF`, mirrored every 16 bytes).
    pub fn write(&mut self, addr: u16, val: u8) {
        match addr & 0x0F {
            0 => self.select = val & 0x07,
            1 => {
                self.global_balance = val;
                self.recompute_all_gains();
            }
            2 => {
                if let Some(ch) = self.channels.get_mut(usize::from(self.select)) {
                    ch.freq = (ch.freq & 0x0F00) | u16::from(val);
                }
            }
            3 => {
                if let Some(ch) = self.channels.get_mut(usize::from(self.select)) {
                    ch.freq = (ch.freq & 0x00FF) | (u16::from(val & 0x0F) << 8);
                }
            }
            4 => {
                let idx = usize::from(self.select);
                if let Some(ch) = self.channels.get_mut(idx) {
                    // Writing enable=0, DDA=1 resets the waveform pointer to 0.
                    if (val & 0xC0) == 0x40 {
                        ch.wave_idx = 0;
                    }
                    ch.control = val;
                    self.recompute_channel_gain(idx);
                }
            }
            5 => {
                let idx = usize::from(self.select);
                if let Some(ch) = self.channels.get_mut(idx) {
                    ch.balance = val;
                    self.recompute_channel_gain(idx);
                }
            }
            6 => {
                if let Some(ch) = self.channels.get_mut(usize::from(self.select)) {
                    let s = val & 0x1F;
                    if !ch.enabled() && !ch.dda() {
                        ch.wave[usize::from(ch.wave_idx)] = s;
                        ch.wave_idx = (ch.wave_idx + 1) & 0x1F;
                    } else if ch.enabled() && ch.dda() {
                        ch.sample = s;
                    }
                }
            }
            7 => {
                if self.select == 4 || self.select == 5 {
                    self.channels[usize::from(self.select)].noise_ctrl = val;
                }
            }
            8 => self.lfo_freq = val,
            9 => {
                self.lfo_ctrl = val;
                if (val & 0x80) != 0 {
                    self.channels[1].wave_idx = 0;
                }
                self.recompute_channel_gain(1);
            }
            _ => {}
        }
    }

    /// Advances the PSG by `master_cycles` ticks of the 21.47727 MHz master clock and appends
    /// resampled stereo 44.1 kHz PCM samples to [`Psg::buffer`]. Returns the number of stereo
    /// sample frames produced (even when `headless` skips buffer writes).
    pub fn tick(&mut self, master_cycles: u32, headless: bool) -> usize {
        let total = self.master_rem + master_cycles;
        let psg_ticks = total / MASTER_PER_PSG_TICK;
        self.master_rem = total % MASTER_PER_PSG_TICK;
        if psg_ticks == 0 {
            return 0;
        }
        let mut produced = 0usize;

        let lfo_mode = self.lfo_ctrl & 3;
        let lfo_active = self.lfo_active();
        let lfo_shift = match lfo_mode {
            1 => 0,
            2 => 4,
            3 => 8,
            _ => 0,
        };
        let active_mask = self.active_mask;

        let mut remaining = psg_ticks as i32;
        while remaining > 0 {
            // Find how many PSG ticks until the next output sample boundary.
            let to_sample = ((TICKS_PER_SAMPLE - self.sample_accum).ceil() as i32).max(1);
            let step = remaining.min(to_sample);

            // Advance each active channel by `step` ticks.
            let mut ch1_mod = 0i32;
            if lfo_active {
                let ch1 = &mut self.channels[1];
                let period = (ch1.effective_period() * i32::from(self.lfo_freq.max(1))).max(1);
                ch1.counter -= step;
                if ch1.counter <= 0 {
                    ch1.counter += period;
                    if ch1.counter <= 0 {
                        let wraps = 1 + (-ch1.counter) / period;
                        ch1.counter += wraps * period;
                        ch1.wave_idx = ch1.wave_idx.wrapping_add((wraps + 1) as u8) & 0x1F;
                    } else {
                        ch1.wave_idx = (ch1.wave_idx + 1) & 0x1F;
                    }
                }
                let s = i32::from(ch1.wave[usize::from(ch1.wave_idx)]) - 16;
                ch1_mod = s << lfo_shift;
            }

            let mut out_l = 0i32;
            let mut out_r = 0i32;

            let mut mask = active_mask;
            while mask != 0 {
                let i = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let ch = &mut self.channels[i];

                if i >= 4 && ch.noise_enabled() {
                    let nf = i32::from(ch.noise_ctrl & 0x1F);
                    let n_period = if nf == 0x1F { 32 } else { (31 - nf) * 64 }.max(32);
                    ch.noise_counter -= step;
                    while ch.noise_counter <= 0 {
                        ch.noise_counter += n_period;
                        let bit = ((ch.lfsr)
                            ^ (ch.lfsr >> 1)
                            ^ (ch.lfsr >> 11)
                            ^ (ch.lfsr >> 12)
                            ^ (ch.lfsr >> 17))
                            & 1;
                        ch.lfsr = (ch.lfsr >> 1) | (bit << 17);
                        if ch.lfsr == 0 {
                            ch.lfsr = 1;
                        }
                        ch.sample = if (ch.lfsr & 1) != 0 { 31 } else { 0 };
                    }
                } else if !ch.dda() {
                    let mut period = ch.effective_period();
                    if i == 0 && lfo_active {
                        period = (period + ch1_mod).clamp(1, 4096);
                    }
                    ch.counter -= step;
                    if ch.counter <= 0 {
                        ch.counter += period;
                        if ch.counter <= 0 {
                            let wraps = 1 + (-ch.counter) / period;
                            ch.counter += wraps * period;
                            ch.wave_idx = ch.wave_idx.wrapping_add((wraps + 1) as u8) & 0x1F;
                        } else {
                            ch.wave_idx = (ch.wave_idx + 1) & 0x1F;
                        }
                    }
                    ch.sample = ch.wave[usize::from(ch.wave_idx)];
                }

                let centered = i32::from(ch.sample) - 16;
                out_l += centered * self.gain_l[i];
                out_r += centered * self.gain_r[i];
            }

            self.mix_left += i64::from(out_l) * i64::from(step);
            self.mix_right += i64::from(out_r) * i64::from(step);
            self.mix_count += step as u32;
            self.sample_accum += f64::from(step);
            remaining -= step;

            if self.sample_accum >= TICKS_PER_SAMPLE {
                self.sample_accum -= TICKS_PER_SAMPLE;
                let denom = i64::from(self.mix_count.max(1));
                let raw_l = (self.mix_left / denom) as f32;
                let raw_r = (self.mix_right / denom) as f32;
                self.mix_left = 0;
                self.mix_right = 0;
                self.mix_count = 0;

                // Gentle DC blocker (cutoff ~20 Hz at 44.1 kHz).
                const R: f32 = 0.996;
                let y_l = raw_l - self.dc_in_l + R * self.dc_out_l;
                let y_r = raw_r - self.dc_in_r + R * self.dc_out_r;
                self.dc_in_l = raw_l;
                self.dc_in_r = raw_r;
                self.dc_out_l = y_l;
                self.dc_out_r = y_r;

                if !headless {
                    self.buffer.push(y_l.clamp(-32768.0, 32767.0) as i16);
                    self.buffer.push(y_r.clamp(-32768.0, 32767.0) as i16);
                }
                produced += 1;
            }
        }
        produced
    }
}

impl Stateful for Channel {
    fn state(&mut self, io: &mut StateIo) {
        self.freq.state(io);
        self.control.state(io);
        self.balance.state(io);
        self.wave.state(io);
        self.wave_idx.state(io);
        self.sample.state(io);
        self.counter.state(io);
        self.noise_ctrl.state(io);
        self.noise_counter.state(io);
        self.lfsr.state(io);
    }
}

impl Stateful for Psg {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"PSG0", 1, |io, _| {
            self.select.state(io);
            self.global_balance.state(io);
            self.lfo_freq.state(io);
            self.lfo_ctrl.state(io);
            for ch in &mut self.channels {
                ch.state(io);
            }
            self.master_rem.state(io);
            let mut accum_bits = self.sample_accum.to_bits();
            accum_bits.state(io);
            self.sample_accum = f64::from_bits(accum_bits);
            self.mix_left.state(io);
            self.mix_right.state(io);
            self.mix_count.state(io);
            let mut dc = [
                self.dc_in_l.to_bits(),
                self.dc_in_r.to_bits(),
                self.dc_out_l.to_bits(),
                self.dc_out_r.to_bits(),
            ];
            for d in &mut dc {
                d.state(io);
            }
            self.dc_in_l = f32::from_bits(dc[0]);
            self.dc_in_r = f32::from_bits(dc[1]);
            self.dc_out_l = f32::from_bits(dc[2]);
            self.dc_out_r = f32::from_bits(dc[3]);
            self.recompute_all_gains();
        });
    }
}
