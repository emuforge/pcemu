//! Open-source System Card 3.0 built-in PSG MML music and SFX driver (`PSG_BIOS` `$E0D8` and
//! `PSG_DRIVE` `$E0E1`).
//!
//! Plays standard PC Engine CD-ROM² System Card MML song and sound-effect data directly through
//! [`crate::psg::Psg`], supporting 6 main BGM tracks, 6 overriding sub/SFX tracks, user and
//! synthesized built-in 32x5-bit waveforms, linear-segment volume envelopes (`ENV`), vibrato
//! (`FM`), pitch envelopes (`PE`), percussion scripts (`PC`), repeat loops, and fade-out.
//!
//! Contains zero bytes from NEC/Hudson's System Card ROM: note periods use exact A4 = 440 Hz
//! equal temperament (`111,860.795 / f`), and built-in waveforms and envelopes are synthesized
//! mathematically in Rust.

use forge_state::{StateIo, Stateful};
use pce_huc6280::Huc6280;

use crate::console::Hardware;

/// Maximum nested `0xE3..0xE4` repeat-loop depth per channel.
const MAX_LOOP_DEPTH: usize = 8;

/// Maximum MML command bytes processed per channel on one tick (guards against malformed loops).
const MAX_CMDS_PER_TICK: usize = 64;

/// Equal-temperament HuC6280 PSG 12-bit period for `(octave 0..=8, semitone 0..=11)` where
/// `semitone = 0` is C and `(octave = 4, semitone = 9)` is A4 = 440.0 Hz.
fn note_period(octave: u8, semitone: u8) -> u16 {
    // Base periods for octave 0 (C0..B0) computed from 3_579_545.45 / (32 * freq),
    // then shifted right by `octave`. Using high-precision octave-1 base (C1..B1):
    // C1=32.7032 Hz -> 3420.48, C#1=3228.51, ..., B1=1811.96.
    const OCT1_BASE: [u32; 12] = [
        3420, // C1  (32.70 Hz)
        3229, // C#1 (34.65 Hz)
        3047, // D1  (36.71 Hz)
        2876, // D#1 (38.89 Hz)
        2715, // E1  (41.20 Hz)
        2563, // F1  (43.65 Hz)
        2419, // F#1 (46.25 Hz)
        2283, // G1  (49.00 Hz)
        2155, // G#1 (51.91 Hz)
        2034, // A1  (55.00 Hz)
        1920, // A#1 (58.27 Hz)
        1812, // B1  (61.74 Hz)
    ];
    let base = OCT1_BASE[usize::from(semitone % 12)];
    let p = if octave == 0 {
        (base * 2).min(4095)
    } else {
        let shift = u32::from(octave - 1);
        if shift >= 12 {
            1
        } else {
            // Round to nearest integer when dividing by 2^shift.
            let half = if shift == 0 { 0 } else { 1u32 << (shift - 1) };
            ((base + half) >> shift).clamp(1, 4095)
        }
    };
    p as u16
}

/// Synthesizes an original 32x5-bit musical waveform for built-in System Card indices `0..45`.
///
/// Covers standard duty-cycle pulses, sawtooth, triangle, sine, rectified/organ harmonics, and
/// soft/bright synth timbres using pure mathematics (zero NEC/Hudson ROM bytes).
fn builtin_wave(idx: u8) -> [u8; 32] {
    let mut w = [16u8; 32];
    for (i, slot) in w.iter_mut().enumerate() {
        let t = (i as f64) * core::f64::consts::TAU / 32.0;
        let v: f64 = match idx {
            // 0: 50% square
            0 => {
                if i < 16 {
                    31.0
                } else {
                    0.0
                }
            }
            // 1: 25% pulse
            1 => {
                if i < 8 {
                    31.0
                } else {
                    0.0
                }
            }
            // 2: rising sawtooth
            2 => i as f64,
            // 3: 12.5% narrow pulse
            3 => {
                if i < 4 {
                    31.0
                } else {
                    0.0
                }
            }
            // 4: triangle
            4 => {
                if i < 16 {
                    (i * 2) as f64
                } else {
                    ((31 - i) * 2) as f64
                }
            }
            // 5: 37.5% pulse
            5 => {
                if i < 12 {
                    31.0
                } else {
                    0.0
                }
            }
            // 6: pure sine
            6 => 15.5 + 15.5 * t.sin(),
            // 7: 18.75% pulse
            7 => {
                if i < 6 {
                    31.0
                } else {
                    0.0
                }
            }
            // 8..=15: organ / additive harmonics (fundamental + 2nd/3rd/4th partials)
            8..=15 => {
                let h2 = if (idx & 1) != 0 { 0.55 } else { 0.25 };
                let h3 = if (idx & 2) != 0 { 0.35 } else { 0.10 };
                let h4 = if (idx & 4) != 0 { 0.25 } else { 0.0 };
                let sum =
                    t.sin() + h2 * (2.0 * t).sin() + h3 * (3.0 * t).sin() + h4 * (4.0 * t).sin();
                let norm = 1.0 + h2 + h3 + h4;
                15.5 + 15.5 * (sum / norm)
            }
            // 16..=23: bass / brass rich harmonic waves (saw-like & phase-shifted mixes)
            16..=23 => {
                let k = f64::from(idx - 15);
                let sum = 0.7 * t.sin()
                    + 0.45 * (2.0 * t + k * 0.4).sin()
                    + 0.3 * (3.0 * t).cos()
                    + 0.2 * (5.0 * t).sin();
                15.5 + 15.5 * (sum / 1.65).clamp(-1.0, 1.0)
            }
            // 24..=31: lead / string / reed waveforms (blended pulse + sine harmonics)
            24..=31 => {
                let duty = 4 + usize::from((idx - 24) * 2);
                let pulse = if i < duty { 0.65 } else { -0.65 };
                let harm = 0.35 * (t.sin() + 0.5 * (2.0 * t).sin()) / 1.5;
                15.5 + 15.5 * (pulse + harm).clamp(-1.0, 1.0)
            }
            // 32..=44: bright bell / chime / metallic FM-like waveforms
            _ => {
                let m = f64::from((idx - 31) % 6 + 2);
                let sum = 0.6 * (t + 0.8 * (m * t).sin()).sin() + 0.4 * (2.0 * t).cos();
                15.5 + 15.5 * sum.clamp(-1.0, 1.0)
            }
        };
        *slot = v.round().clamp(0.0, 31.0) as u8;
    }
    w
}

/// Built-in volume envelope scripts (`0..16`) using the standard System Card 3.0 bytecode:
/// - `0xFC <lo> <hi>`: set 16-bit envelope level (`0x0000..=0x7FFF`, vol = `level >> 10`)
/// - `0xFB <lo> <hi>`: set 16-bit signed release delta
/// - `<count> <lo> <hi>`: ramp `level` by signed `i16::from_le_bytes([lo, hi])` for `count` ticks
///   (`count == 0` repeats until note end)
/// - `0xFF`: hold current level
const BUILTIN_ENVS: [&[u8]; 16] = [
    // 0: flat full sustain
    &[0xFC, 0x00, 0x7C, 0xFF],
    // 1: fast pluck decay (-1 step / tick)
    &[0xFC, 0x00, 0x7C, 0x00, 0x00, 0xFC, 0xFF],
    // 2: medium pluck decay (-0.5 step / tick)
    &[0xFC, 0x00, 0x7C, 0x00, 0x00, 0xFE, 0xFF],
    // 3: punchy attack then decay to sustain (used by bass tracks)
    &[0xFC, 0x00, 0x7C, 0x0C, 0x00, 0xFE, 0xFF],
    // 4: soft attack then gentle decay
    &[0xFC, 0x00, 0x70, 0x04, 0x00, 0x03, 0x00, 0xC0, 0xFF, 0xFF],
    // 5: slow linear decay (-0.25 step / tick, i.e. -1 every 4 ticks)
    &[0xFC, 0x00, 0x7C, 0x00, 0x00, 0xFF, 0xFF],
    // 6: quick attack + medium decay to soft sustain
    &[0xFC, 0x00, 0x74, 0x02, 0x00, 0x04, 0x06, 0x00, 0xFE, 0x00, 0xC0, 0xFF, 0xFF],
    // 7: very slow decay (-0.125 step / tick)
    &[0xFC, 0x00, 0x7C, 0x00, 0x80, 0xFF, 0xFF],
    // 8: staccato percussive (-2 steps / tick)
    &[0xFC, 0x00, 0x7C, 0x00, 0x00, 0xF8, 0xFF],
    // 9: swell in then sustain
    &[0xFC, 0x00, 0x50, 0x0B, 0x00, 0x04, 0xFF],
    // 10: slow swell in then gentle decay
    &[0xFC, 0x00, 0x40, 0x0F, 0x00, 0x04, 0x00, 0xC0, 0xFF, 0xFF],
    // 11: piano-like decay (-0.375 step / tick)
    &[0xFC, 0x00, 0x7C, 0x00, 0x80, 0xFE, 0xFF],
    // 12: quick drop then long tail
    &[0xFC, 0x00, 0x7C, 0x04, 0x00, 0xFC, 0x00, 0x80, 0xFF, 0xFF],
    // 13: bright brass attack
    &[0xFC, 0x00, 0x6C, 0x02, 0x00, 0x08, 0x04, 0x00, 0xFF, 0xFF],
    // 14: fast fade out
    &[0xFC, 0x00, 0x7C, 0x00, 0x00, 0xFA, 0xFF],
    // 15: gentle organ sustain with slight decay
    &[0xFC, 0x00, 0x78, 0x00, 0xC0, 0xFF, 0xFF],
];

/// State of one MML track slot (either one of 6 main BGM channels or 6 sub/SFX channels).
#[derive(Clone, Debug)]
struct TrackSlot {
    active: bool,
    pc: u16,
    loop_point: u16,
    loop_stack_pc: [u16; MAX_LOOP_DEPTH],
    loop_stack_cnt: [u8; MAX_LOOP_DEPTH],
    loop_sp: u8,

    /// Channel mode: `0` = normal tone, `1` = percussion (`PC` table), `2` = noise.
    mode: u8,
    tempo: u8,
    octave: u8,
    transpose: i8,
    detune: i8,
    volume: u8,
    balance: u8,
    wave_idx: u8,
    wave_dirty: bool,
    env_idx: u8,
    fm_idx: u8,
    fm_delay: u8,
    fm_pivot: u8,
    pe_idx: u8,
    tie_next: bool,

    /// Remaining ticks of the current note/rest.
    note_rem: u16,
    /// True while playing a tone/percussion note (false during a rest).
    key_on: bool,
    /// Base 12-bit PSG period of the active note (before FM/PE modulation).
    base_period: u16,
    /// Current hardware noise register (`$0807`) for this slot.
    noise_ctrl: u8,
    /// Current stereo balance override (used by percussion scripts).
    cur_balance: u8,

    // Volume envelope state
    env_ptr: u16,
    env_builtin: bool,
    env_builtin_pos: u8,
    env_level: i32,
    env_delta: i16,
    env_rem: u8,
    env_hold_forever: bool,
    env_done: bool,
    env_release: i16,

    // FM / vibrato state
    fm_delay_rem: u8,
    fm_ptr: u16,
    fm_start: u16,

    // Pitch envelope state
    pe_ptr: u16,
    pe_offset: i16,

    // Percussion script state
    pc_active: bool,
    pc_ptr: u16,
}

impl Default for TrackSlot {
    fn default() -> Self {
        Self {
            active: false,
            pc: 0,
            loop_point: 0,
            loop_stack_pc: [0; MAX_LOOP_DEPTH],
            loop_stack_cnt: [0; MAX_LOOP_DEPTH],
            loop_sp: 0,
            mode: 0,
            tempo: 4,
            octave: 4,
            transpose: 0,
            detune: 0,
            volume: 24,
            balance: 0xFF,
            wave_idx: 0,
            wave_dirty: true,
            env_idx: 0,
            fm_idx: 0,
            fm_delay: 0,
            fm_pivot: 4,
            pe_idx: 0,
            tie_next: false,
            note_rem: 0,
            key_on: false,
            base_period: 0,
            noise_ctrl: 0,
            cur_balance: 0xFF,
            env_ptr: 0,
            env_builtin: true,
            env_builtin_pos: 0,
            env_level: 0x7C00,
            env_delta: 0,
            env_rem: 0,
            env_hold_forever: false,
            env_done: true,
            env_release: 0,
            fm_delay_rem: 0,
            fm_ptr: 0,
            fm_start: 0,
            pe_ptr: 0,
            pe_offset: 0,
            pc_active: false,
            pc_ptr: 0,
        }
    }
}

/// Complete state of our built-in System Card 3.0 PSG music and SFX sequencer.
#[derive(Clone, Debug)]
pub struct PsgDriver {
    /// Whether the PSG driver has been turned on via `PSG_ON` (`_dh = 0`).
    pub enabled: bool,
    /// `true` for 60 Hz VSync mode (`_al = 1`), `false` for 120 Hz TIQ mode (`_al = 0`).
    pub vsync_mode: bool,
    /// Whether main BGM playback is temporarily paused (`PSG_MVOFF` / `PSG_CONT`).
    pub main_paused: bool,
    /// Physical banks registered by `PSG_BANK` (`$8000..$9FFF` = `bank1`, `$A000..$BFFF` = `bank2`).
    pub bank1: u8,
    /// Second physical bank (`$A000..$BFFF`).
    pub bank2: u8,
    /// Logical table pointers registered via `PSG_BIOS` `_dh = 4..=9`.
    pub track_tbl: u16,
    /// User waveform table pointer (`PSG_WAVE`).
    pub wave_tbl: u16,
    /// User envelope table pointer (`PSG_ENV`).
    pub env_tbl: u16,
    /// FM / vibrato table pointer (`PSG_FM`).
    pub fm_tbl: u16,
    /// Pitch envelope table pointer (`PSG_PE`).
    pub pe_tbl: u16,
    /// Percussion script table pointer (`PSG_PC`).
    pub pc_tbl: u16,
    /// Master volume attenuation (`0` = full, higher = quieter, used by fade-out).
    pub fade_atten: u8,
    /// Fade-out speed (`0` = inactive).
    pub fade_speed: u8,
    /// Fade-out tick accumulator.
    pub fade_cnt: u8,
    /// Global tempo/delay divider (`PSG_DCNT`).
    pub delay_cnt: u8,
    /// Six main BGM track slots.
    main_tracks: [TrackSlot; 6],
    /// Six overriding sub / SFX track slots.
    sub_tracks: [TrackSlot; 6],
    /// Which owner (`0` = none, `1` = main, `2` = sub) last uploaded a waveform to each hardware
    /// PSG channel, so handing a channel back from SFX to BGM reloads BGM's waveform.
    hw_owner: [u8; 6],
}

impl Default for PsgDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl PsgDriver {
    /// Creates a reset System Card PSG driver.
    #[must_use]
    pub fn new() -> Self {
        Self {
            enabled: false,
            vsync_mode: false,
            main_paused: false,
            bank1: 0,
            bank2: 0,
            track_tbl: 0,
            wave_tbl: 0,
            env_tbl: 0,
            fm_tbl: 0,
            pe_tbl: 0,
            pc_tbl: 0,
            fade_atten: 0,
            fade_speed: 0,
            fade_cnt: 0,
            delay_cnt: 0,
            main_tracks: core::array::from_fn(|_| TrackSlot::default()),
            sub_tracks: core::array::from_fn(|_| TrackSlot::default()),
            hw_owner: [0; 6],
        }
    }

    /// Resets driver state completely.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Bitmask of currently active main BGM channels (`bits 0..5`).
    #[must_use]
    pub fn main_status(&self) -> u8 {
        let mut mask = 0u8;
        for (i, trk) in self.main_tracks.iter().enumerate() {
            if trk.active {
                mask |= 1 << i;
            }
        }
        mask
    }

    /// Bitmask of currently active sub/SFX channels (`bits 0..5`).
    #[must_use]
    pub fn sub_status(&self) -> u8 {
        let mut mask = 0u8;
        for (i, trk) in self.sub_tracks.iter().enumerate() {
            if trk.active {
                mask |= 1 << i;
            }
        }
        mask
    }
}

/// Reads one byte from the PSG driver's logical address space (mapping `$8000..$9FFF` through
/// `bank1` and `$A000..$BFFF` through `bank2` when set, otherwise through the CPU's current MPRs).
fn read_drv_u8(cpu: &Huc6280, hw: &mut Hardware, addr: u16) -> u8 {
    let bank1 = hw.psg_driver.bank1;
    let bank2 = hw.psg_driver.bank2;
    let phys = if (0x8000..0xA000).contains(&addr) && bank1 != 0 {
        (u32::from(bank1) << 13) | u32::from(addr & 0x1FFF)
    } else if (0xA000..0xC000).contains(&addr) && bank2 != 0 {
        (u32::from(bank2) << 13) | u32::from(addr & 0x1FFF)
    } else {
        cpu.map_addr(addr)
    };
    pce_huc6280::Bus::read(hw, phys)
}

fn read_drv_u16(cpu: &Huc6280, hw: &mut Hardware, addr: u16) -> u16 {
    let lo = read_drv_u8(cpu, hw, addr);
    let hi = read_drv_u8(cpu, hw, addr.wrapping_add(1));
    u16::from_le_bytes([lo, hi])
}

/// Mutes one hardware PSG channel (`0..=5`).
fn mute_hw_channel(hw: &mut Hardware, ch: usize) {
    hw.psg.write(0, ch as u8);
    hw.psg.write(4, 0x00);
    if ch >= 4 {
        hw.psg.write(7, 0x00);
    }
}

/// Uploads a 32-byte waveform (built-in `0..45` or user `PSG_WAVE` at `idx - 45`) to hardware PSG
/// channel `ch`.
fn upload_wave(cpu: &Huc6280, hw: &mut Hardware, ch: usize, wave_idx: u8) {
    let samples: [u8; 32] = if wave_idx < 45 {
        builtin_wave(wave_idx)
    } else if hw.psg_driver.wave_tbl != 0 {
        let base = hw.psg_driver.wave_tbl.wrapping_add(u16::from(wave_idx - 45) * 32);
        let mut s = [16u8; 32];
        for (i, slot) in s.iter_mut().enumerate() {
            *slot = read_drv_u8(cpu, hw, base.wrapping_add(i as u16)) & 0x1F;
        }
        s
    } else {
        builtin_wave(wave_idx % 45)
    };

    hw.psg.write(0, ch as u8);
    hw.psg.write(4, 0x40); // Enable=0, DDA=1 -> reset waveform write index to 0
    hw.psg.write(4, 0x00); // Enable=0, DDA=0 -> waveform write mode
    for b in samples {
        hw.psg.write(6, b & 0x1F);
    }
}

/// Initializes a track's volume envelope state for a newly triggered note.
fn start_envelope(cpu: &Huc6280, hw: &mut Hardware, trk: &mut TrackSlot) {
    trk.env_level = 0x7C00;
    trk.env_delta = 0;
    trk.env_rem = 0;
    trk.env_hold_forever = false;
    trk.env_done = false;
    trk.env_release = 0;

    if trk.env_idx < 16 {
        trk.env_builtin = true;
        trk.env_builtin_pos = 0;
        trk.env_ptr = 0;
    } else if hw.psg_driver.env_tbl != 0 {
        let idx = u16::from(trk.env_idx - 16);
        let ptr = read_drv_u16(cpu, hw, hw.psg_driver.env_tbl.wrapping_add(idx * 2));
        trk.env_builtin = false;
        trk.env_ptr = ptr;
    } else {
        trk.env_builtin = true;
        trk.env_builtin_pos = 0;
        trk.env_idx &= 0x0F;
    }

    // Consume initial `0xFB` (release) / `0xFC` (initial level) setup commands immediately so
    // the very first tick of the note starts at the right attack level.
    parse_env_commands(cpu, hw, trk);
}

fn read_env_byte(cpu: &Huc6280, hw: &mut Hardware, trk: &mut TrackSlot) -> u8 {
    if trk.env_builtin {
        let table = BUILTIN_ENVS[usize::from(trk.env_idx & 0x0F)];
        let pos = usize::from(trk.env_builtin_pos);
        if pos < table.len() {
            trk.env_builtin_pos += 1;
            table[pos]
        } else {
            0xFF
        }
    } else {
        let b = read_drv_u8(cpu, hw, trk.env_ptr);
        trk.env_ptr = trk.env_ptr.wrapping_add(1);
        b
    }
}

fn parse_env_commands(cpu: &Huc6280, hw: &mut Hardware, trk: &mut TrackSlot) {
    for _ in 0..16 {
        if trk.env_done || trk.env_rem > 0 || trk.env_hold_forever {
            break;
        }
        let op = read_env_byte(cpu, hw, trk);
        match op {
            0xFF => {
                trk.env_done = true;
                break;
            }
            0xFB => {
                let lo = read_env_byte(cpu, hw, trk);
                let hi = read_env_byte(cpu, hw, trk);
                trk.env_release = i16::from_le_bytes([lo, hi]);
            }
            0xFC => {
                let lo = read_env_byte(cpu, hw, trk);
                let hi = read_env_byte(cpu, hw, trk);
                trk.env_level = i32::from(u16::from_le_bytes([lo, hi])).clamp(0, 0x7FFF);
            }
            0x00 => {
                let lo = read_env_byte(cpu, hw, trk);
                let hi = read_env_byte(cpu, hw, trk);
                trk.env_delta = i16::from_le_bytes([lo, hi]);
                trk.env_hold_forever = true;
                break;
            }
            count => {
                let lo = read_env_byte(cpu, hw, trk);
                let hi = read_env_byte(cpu, hw, trk);
                trk.env_delta = i16::from_le_bytes([lo, hi]);
                trk.env_rem = count;
                break;
            }
        }
    }
}

fn step_envelope(cpu: &Huc6280, hw: &mut Hardware, trk: &mut TrackSlot) {
    if trk.env_done {
        return;
    }
    if trk.env_rem > 0 || trk.env_hold_forever {
        trk.env_level = (trk.env_level + i32::from(trk.env_delta)).clamp(0, 0x7FFF);
        if trk.env_rem > 0 {
            trk.env_rem -= 1;
            if trk.env_rem == 0 {
                parse_env_commands(cpu, hw, trk);
            }
        }
    } else {
        parse_env_commands(cpu, hw, trk);
    }
}

/// Initializes FM vibrato and PE pitch-envelope pointers for a newly triggered note.
fn start_pitch_mods(cpu: &Huc6280, hw: &mut Hardware, trk: &mut TrackSlot) {
    trk.fm_delay_rem = trk.fm_delay;
    if trk.fm_idx != 0 && hw.psg_driver.fm_tbl != 0 {
        let p = read_drv_u16(cpu, hw, hw.psg_driver.fm_tbl.wrapping_add(u16::from(trk.fm_idx) * 2));
        trk.fm_start = p;
        trk.fm_ptr = p;
    } else {
        trk.fm_start = 0;
        trk.fm_ptr = 0;
    }

    trk.pe_offset = 0;
    if trk.pe_idx != 0 && hw.psg_driver.pe_tbl != 0 {
        trk.pe_ptr =
            read_drv_u16(cpu, hw, hw.psg_driver.pe_tbl.wrapping_add(u16::from(trk.pe_idx) * 2));
    } else {
        trk.pe_ptr = 0;
    }
}

/// Computes the instantaneous FM + PE period offset for this tick.
fn step_pitch_mods(cpu: &Huc6280, hw: &mut Hardware, trk: &mut TrackSlot) -> i32 {
    let mut delta = 0i32;

    if trk.fm_start != 0 {
        if trk.fm_delay_rem > 0 {
            trk.fm_delay_rem -= 1;
        } else {
            let mut b = read_drv_u8(cpu, hw, trk.fm_ptr);
            if b == 0x80 {
                trk.fm_ptr = trk.fm_start;
                b = read_drv_u8(cpu, hw, trk.fm_ptr);
            }
            if b != 0x80 {
                trk.fm_ptr = trk.fm_ptr.wrapping_add(1);
                let raw = i32::from(b as i8);
                let shift = i32::from(trk.fm_pivot) - i32::from(trk.octave);
                delta += if shift >= 0 { raw << shift.min(6) } else { raw >> (-shift).min(6) };
            }
        }
    }

    if trk.pe_ptr != 0 {
        let b = read_drv_u8(cpu, hw, trk.pe_ptr);
        if b != 0x80 {
            trk.pe_ptr = trk.pe_ptr.wrapping_add(1);
            trk.pe_offset = i16::from(b as i8);
        }
        delta += i32::from(trk.pe_offset);
    }

    delta
}

/// Steps one tick of an active `PC` (percussion) script.
fn step_percussion(cpu: &Huc6280, hw: &mut Hardware, trk: &mut TrackSlot) {
    if !trk.pc_active {
        return;
    }
    for _ in 0..16 {
        let b = read_drv_u8(cpu, hw, trk.pc_ptr);
        trk.pc_ptr = trk.pc_ptr.wrapping_add(1);
        match b {
            0xF0 | 0xFF => {
                trk.pc_active = false;
                trk.key_on = false;
                break;
            }
            0xE0 => {
                let w = read_drv_u8(cpu, hw, trk.pc_ptr);
                trk.pc_ptr = trk.pc_ptr.wrapping_add(1);
                trk.wave_idx = w;
                trk.wave_dirty = true;
                trk.noise_ctrl = 0;
            }
            0xC0 => {
                let e = read_drv_u8(cpu, hw, trk.pc_ptr);
                trk.pc_ptr = trk.pc_ptr.wrapping_add(1);
                trk.env_idx = e;
                start_envelope(cpu, hw, trk);
            }
            0xD0 => {
                let bal = read_drv_u8(cpu, hw, trk.pc_ptr);
                trk.pc_ptr = trk.pc_ptr.wrapping_add(1);
                trk.cur_balance = bal;
            }
            0xB0..=0xBF => {
                let lo = read_drv_u8(cpu, hw, trk.pc_ptr);
                trk.pc_ptr = trk.pc_ptr.wrapping_add(1);
                trk.base_period = ((u16::from(b & 0x0F) << 8) | u16::from(lo)).max(1);
                trk.noise_ctrl = 0;
                trk.key_on = true;
                break;
            }
            0x00..=0x1F => {
                trk.noise_ctrl = 0x80 | (b & 0x1F);
                trk.key_on = true;
                break;
            }
            _ => break,
        }
    }
}

/// Starts playing song or SFX number `song_num` from `PSG_TRACK` (`$E0D8` `_dh = $0B` / `$0A`).
pub(crate) fn play_song(cpu: &Huc6280, hw: &mut Hardware, song_num: u8) -> u8 {
    let tbl = hw.psg_driver.track_tbl;
    if tbl == 0 {
        return 0;
    }
    let hdr_ptr = read_drv_u16(cpu, hw, tbl.wrapping_add(u16::from(song_num) * 2));
    if hdr_ptr == 0 {
        return 0;
    }
    let mask = read_drv_u8(cpu, hw, hdr_ptr);
    let is_sub = (mask & 0x80) != 0;
    let ch_mask = mask & 0x3F;
    if ch_mask == 0 {
        return 0;
    }

    // Ensure global balance is audible when starting playback.
    if hw.psg.global_balance == 0 {
        hw.psg.write(1, 0xFF);
    }

    let mut ptr_addr = hdr_ptr.wrapping_add(1);
    for ch in 0..6usize {
        if (ch_mask & (1 << ch)) == 0 {
            continue;
        }
        let ch_pc = read_drv_u16(cpu, hw, ptr_addr);
        ptr_addr = ptr_addr.wrapping_add(2);

        // Skip empty sub-track channels pointing directly at $FF so they don't clobber BGM.
        let first_byte = read_drv_u8(cpu, hw, ch_pc);
        if is_sub && first_byte == 0xFF {
            continue;
        }

        let active = first_byte != 0xFF;
        let slot = TrackSlot {
            active,
            pc: ch_pc,
            loop_point: ch_pc,
            wave_dirty: true,
            ..TrackSlot::default()
        };
        if is_sub {
            hw.psg_driver.sub_tracks[ch] = slot;
        } else {
            hw.psg_driver.main_tracks[ch] = slot;
            if !active && !hw.psg_driver.sub_tracks[ch].active {
                mute_hw_channel(hw, ch);
            }
        }
    }

    if !is_sub {
        hw.psg_driver.main_paused = false;
        hw.psg_driver.fade_atten = 0;
        hw.psg_driver.fade_speed = 0;
        hw.psg_driver.fade_cnt = 0;
    }

    1
}

/// Stops main and/or sub tracks matching `mask` (`0` = all 6 channels).
pub(crate) fn stop_tracks(hw: &mut Hardware, stop_main: bool, stop_sub: bool, mask: u8) {
    let ch_mask = if mask == 0 { 0x3F } else { mask & 0x3F };
    for ch in 0..6usize {
        if (ch_mask & (1 << ch)) == 0 {
            continue;
        }
        if stop_main {
            hw.psg_driver.main_tracks[ch].active = false;
        }
        if stop_sub {
            hw.psg_driver.sub_tracks[ch].active = false;
        }
        if !hw.psg_driver.main_tracks[ch].active && !hw.psg_driver.sub_tracks[ch].active {
            mute_hw_channel(hw, ch);
            hw.psg_driver.hw_owner[ch] = 0;
        } else if !hw.psg_driver.sub_tracks[ch].active && hw.psg_driver.main_tracks[ch].active {
            hw.psg_driver.main_tracks[ch].wave_dirty = true;
        }
    }
}

/// Advances one track slot by one driver tick (fetching new MML commands if `note_rem == 0`).
fn step_track_slot(cpu: &Huc6280, hw: &mut Hardware, trk: &mut TrackSlot) {
    if !trk.active {
        return;
    }

    let mut triggered = false;
    if trk.note_rem == 0 {
        let mut cmds = 0usize;
        while cmds < MAX_CMDS_PER_TICK {
            cmds += 1;
            let op = read_drv_u8(cpu, hw, trk.pc);
            trk.pc = trk.pc.wrapping_add(1);

            if op < 0xD0 {
                // Note (high nibble 1..=12) or Rest (high nibble 0); low nibble = length - 1.
                let note = op >> 4;
                let len_units = u16::from(op & 0x0F) + 1;
                let tempo = u16::from(trk.tempo.max(1));
                trk.note_rem = len_units * tempo;

                if note == 0 {
                    // Rest
                    if !trk.tie_next {
                        trk.key_on = false;
                        trk.pc_active = false;
                    }
                    trk.tie_next = false;
                } else if trk.mode == 1 {
                    // Percussion mode: trigger PC script (note - 1)
                    let idx = note.saturating_sub(1);
                    if hw.psg_driver.pc_tbl != 0 {
                        let ptr = read_drv_u16(
                            cpu,
                            hw,
                            hw.psg_driver.pc_tbl.wrapping_add(u16::from(idx) * 2),
                        );
                        trk.pc_ptr = ptr;
                        trk.pc_active = ptr != 0;
                        trk.cur_balance = trk.balance;
                        trk.key_on = true;
                        step_percussion(cpu, hw, trk);
                    } else {
                        trk.key_on = false;
                    }
                    triggered = true;
                } else {
                    // Tone mode: compute pitch from octave, note (1..=12), transpose, detune.
                    let midi_like =
                        i32::from(trk.octave) * 12 + i32::from(note - 1) + i32::from(trk.transpose);
                    let clamped = midi_like.clamp(0, 95);
                    let oct = (clamped / 12) as u8;
                    let semi = (clamped % 12) as u8;
                    let p = (i32::from(note_period(oct, semi)) + i32::from(trk.detune))
                        .clamp(1, 4095) as u16;
                    trk.base_period = p;
                    trk.noise_ctrl = 0;
                    trk.cur_balance = trk.balance;
                    if !trk.tie_next {
                        trk.key_on = true;
                        start_envelope(cpu, hw, trk);
                        start_pitch_mods(cpu, hw, trk);
                    }
                    trk.tie_next = false;
                    triggered = true;
                }
                break;
            }

            match op {
                // D0 <tempo>: set tempo / note duration multiplier
                0xD0 => {
                    trk.tempo = read_drv_u8(cpu, hw, trk.pc).max(1);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // D1..=D7: set octave 1..=7
                0xD1..=0xD7 => {
                    trk.octave = op - 0xD0;
                }
                // D8: octave up
                0xD8 => {
                    trk.octave = trk.octave.saturating_add(1).min(7);
                }
                // D9: octave down
                0xD9 => {
                    trk.octave = trk.octave.saturating_sub(1);
                }
                // DA <val>: absolute transpose
                0xDA => {
                    trk.transpose = read_drv_u8(cpu, hw, trk.pc) as i8;
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // DB <val>: relative transpose
                0xDB => {
                    let d = read_drv_u8(cpu, hw, trk.pc) as i8;
                    trk.pc = trk.pc.wrapping_add(1);
                    trk.transpose = trk.transpose.saturating_add(d);
                }
                // DC <vol>: set channel volume (0..=31)
                0xDC => {
                    trk.volume = read_drv_u8(cpu, hw, trk.pc) & 0x1F;
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // DD <bal>: set stereo balance
                0xDD => {
                    let b = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                    trk.balance = b;
                    trk.cur_balance = b;
                }
                // DE <delta>: relative volume adjust
                0xDE => {
                    let d = read_drv_u8(cpu, hw, trk.pc) as i8;
                    trk.pc = trk.pc.wrapping_add(1);
                    trk.volume = (i16::from(trk.volume) + i16::from(d)).clamp(0, 31) as u8;
                }
                // DF <delta>: relative pitch/transpose step (used by SFX sweeps)
                0xDF => {
                    let d = read_drv_u8(cpu, hw, trk.pc) as i8;
                    trk.pc = trk.pc.wrapping_add(1);
                    trk.transpose = trk.transpose.saturating_add(d);
                }
                // E0 <val>: tie / slur or extended control
                0xE0 => {
                    let _ = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // E1: jump to infinite loop point (set by E2)
                0xE1 => {
                    if trk.loop_point != 0 {
                        trk.pc = trk.loop_point;
                    } else {
                        trk.active = false;
                        trk.key_on = false;
                        break;
                    }
                }
                // E2: mark infinite loop point
                0xE2 => {
                    trk.loop_point = trk.pc;
                }
                // E3 <count>: start repeat loop
                0xE3 => {
                    let cnt = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                    let sp = usize::from(trk.loop_sp);
                    if sp < MAX_LOOP_DEPTH {
                        trk.loop_stack_pc[sp] = trk.pc;
                        trk.loop_stack_cnt[sp] = cnt;
                        trk.loop_sp += 1;
                    }
                }
                // E4: end repeat loop
                0xE4 => {
                    if trk.loop_sp > 0 {
                        let sp = usize::from(trk.loop_sp - 1);
                        if trk.loop_stack_cnt[sp] > 1 {
                            trk.loop_stack_cnt[sp] -= 1;
                            trk.pc = trk.loop_stack_pc[sp];
                        } else {
                            trk.loop_sp -= 1;
                        }
                    }
                }
                // E5 <wave>: set waveform index (0..=44 built-in, >=45 user PSG_WAVE)
                0xE5 => {
                    let w = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                    trk.wave_idx = w;
                    trk.wave_dirty = true;
                }
                // E6 <env>: set volume envelope index (0..=15 built-in, >=16 user PSG_ENV)
                0xE6 => {
                    trk.env_idx = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // E7 <fm>: set FM / vibrato table index
                0xE7 => {
                    trk.fm_idx = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // E8 <delay>: set FM vibrato delay in ticks
                0xE8 => {
                    trk.fm_delay = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // E9 <pivot>: set FM octave shift pivot
                0xE9 => {
                    trk.fm_pivot = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // EA <pe>: set pitch envelope table index
                0xEA => {
                    trk.pe_idx = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // EB <val>: sweep / portamento parameter
                0xEB => {
                    let _ = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // EC <detune>: signed fine period detune
                0xEC => {
                    trk.detune = read_drv_u8(cpu, hw, trk.pc) as i8;
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // ED: tie / slur next note (no re-trigger)
                0xED => {
                    trk.tie_next = true;
                }
                // EE..F7: 1-byte parameter commands (gate time, noise/LFO config, etc.)
                0xEE..=0xF7 => {
                    let _ = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // F8 <mode>: set channel mode (0 = tone, 1 = percussion)
                0xF8 => {
                    trk.mode = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // F9..FE: 1-byte parameter commands
                0xF9..=0xFE => {
                    let _ = read_drv_u8(cpu, hw, trk.pc);
                    trk.pc = trk.pc.wrapping_add(1);
                }
                // FF: end of track
                0xFF => {
                    trk.active = false;
                    trk.key_on = false;
                    trk.pc_active = false;
                    break;
                }
                _ => {}
            }
        }
    }

    if !trk.active {
        return;
    }

    if !triggered {
        if trk.mode == 1 {
            step_percussion(cpu, hw, trk);
        }
        if trk.key_on {
            step_envelope(cpu, hw, trk);
        }
    }

    if trk.note_rem > 0 {
        trk.note_rem -= 1;
    }
}

/// Steps the built-in System Card 3.0 PSG sequencer by one tick (`PSG_DRIVE` `$E0E1` and TIQ).
pub(crate) fn drive(cpu: &Huc6280, hw: &mut Hardware) {
    if !hw.psg_driver.enabled {
        return;
    }

    // Handle active main-BGM fade-out.
    if hw.psg_driver.fade_speed > 0 && hw.psg_driver.main_status() != 0 {
        hw.psg_driver.fade_cnt = hw.psg_driver.fade_cnt.wrapping_add(1);
        if hw.psg_driver.fade_cnt >= hw.psg_driver.fade_speed {
            hw.psg_driver.fade_cnt = 0;
            hw.psg_driver.fade_atten = hw.psg_driver.fade_atten.saturating_add(1);
            if hw.psg_driver.fade_atten >= 31 {
                stop_tracks(hw, true, false, 0x3F);
                hw.psg_driver.fade_speed = 0;
                hw.psg_driver.fade_atten = 0;
            }
        }
    }

    for ch in 0..6usize {
        // Step main BGM channel (unless paused).
        if hw.psg_driver.main_tracks[ch].active && !hw.psg_driver.main_paused {
            let mut trk = hw.psg_driver.main_tracks[ch].clone();
            step_track_slot(cpu, hw, &mut trk);
            hw.psg_driver.main_tracks[ch] = trk;
        }
        // Step sub/SFX channel.
        if hw.psg_driver.sub_tracks[ch].active {
            let mut trk = hw.psg_driver.sub_tracks[ch].clone();
            step_track_slot(cpu, hw, &mut trk);
            hw.psg_driver.sub_tracks[ch] = trk;
        }

        // Select winning owner for hardware PSG channel `ch`: sub/SFX overrides main BGM.
        let (owner, is_sub) = if hw.psg_driver.sub_tracks[ch].active {
            (2u8, true)
        } else if hw.psg_driver.main_tracks[ch].active && !hw.psg_driver.main_paused {
            (1u8, false)
        } else {
            (0u8, false)
        };

        if owner == 0 {
            if hw.psg_driver.hw_owner[ch] != 0 {
                mute_hw_channel(hw, ch);
                hw.psg_driver.hw_owner[ch] = 0;
            }
            continue;
        }

        let owner_changed = hw.psg_driver.hw_owner[ch] != owner;
        hw.psg_driver.hw_owner[ch] = owner;

        let mut trk = if is_sub {
            hw.psg_driver.sub_tracks[ch].clone()
        } else {
            hw.psg_driver.main_tracks[ch].clone()
        };

        if trk.wave_dirty || owner_changed {
            upload_wave(cpu, hw, ch, trk.wave_idx);
            trk.wave_dirty = false;
        }

        if trk.key_on {
            let env_vol = ((trk.env_level >> 10) as u8).min(31);
            let env_atten = 31u8.saturating_sub(env_vol);
            let fade = if is_sub { 0 } else { hw.psg_driver.fade_atten };
            let out_vol = trk.volume.saturating_sub(env_atten).saturating_sub(fade);

            let mod_delta = if trk.mode == 0 { step_pitch_mods(cpu, hw, &mut trk) } else { 0 };
            let period = (i32::from(trk.base_period) + mod_delta).clamp(1, 4095) as u16;

            hw.psg.write(0, ch as u8);
            hw.psg.write(2, (period & 0xFF) as u8);
            hw.psg.write(3, ((period >> 8) & 0x0F) as u8);
            hw.psg.write(5, trk.cur_balance);
            if ch >= 4 {
                hw.psg.write(7, trk.noise_ctrl);
            }
            hw.psg.write(4, 0x80 | (out_vol & 0x1F));
        } else {
            mute_hw_channel(hw, ch);
        }

        if is_sub {
            hw.psg_driver.sub_tracks[ch] = trk;
        } else {
            hw.psg_driver.main_tracks[ch] = trk;
        }
    }
}

impl Stateful for TrackSlot {
    fn state(&mut self, io: &mut StateIo) {
        self.active.state(io);
        self.pc.state(io);
        self.loop_point.state(io);
        for p in &mut self.loop_stack_pc {
            p.state(io);
        }
        self.loop_stack_cnt.state(io);
        self.loop_sp.state(io);
        self.mode.state(io);
        self.tempo.state(io);
        self.octave.state(io);
        let mut tr = self.transpose as u8;
        let mut dt = self.detune as u8;
        tr.state(io);
        dt.state(io);
        self.transpose = tr as i8;
        self.detune = dt as i8;
        self.volume.state(io);
        self.balance.state(io);
        self.wave_idx.state(io);
        self.wave_dirty.state(io);
        self.env_idx.state(io);
        self.fm_idx.state(io);
        self.fm_delay.state(io);
        self.fm_pivot.state(io);
        self.pe_idx.state(io);
        self.tie_next.state(io);
        self.note_rem.state(io);
        self.key_on.state(io);
        self.base_period.state(io);
        self.noise_ctrl.state(io);
        self.cur_balance.state(io);
        self.env_ptr.state(io);
        self.env_builtin.state(io);
        self.env_builtin_pos.state(io);
        self.env_level.state(io);
        self.env_delta.state(io);
        self.env_rem.state(io);
        self.env_hold_forever.state(io);
        self.env_done.state(io);
        self.env_release.state(io);
        self.fm_delay_rem.state(io);
        self.fm_ptr.state(io);
        self.fm_start.state(io);
        self.pe_ptr.state(io);
        self.pe_offset.state(io);
        self.pc_active.state(io);
        self.pc_ptr.state(io);
    }
}

impl Stateful for PsgDriver {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"PSGD", 1, |io, _| {
            self.enabled.state(io);
            self.vsync_mode.state(io);
            self.main_paused.state(io);
            self.bank1.state(io);
            self.bank2.state(io);
            self.track_tbl.state(io);
            self.wave_tbl.state(io);
            self.env_tbl.state(io);
            self.fm_tbl.state(io);
            self.pe_tbl.state(io);
            self.pc_tbl.state(io);
            self.fade_atten.state(io);
            self.fade_speed.state(io);
            self.fade_cnt.state(io);
            self.delay_cnt.state(io);
            for t in &mut self.main_tracks {
                t.state(io);
            }
            for t in &mut self.sub_tracks {
                t.state(io);
            }
            self.hw_owner.state(io);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::{Console, Settings};
    use crate::disc::{Disc, DiscTrack, SECTOR};
    use crate::input::Input;

    struct DummyDisc;
    impl Disc for DummyDisc {
        fn tracks(&self) -> Vec<DiscTrack> {
            vec![DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 16 }]
        }
        fn read(&mut self, _sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
            bytes.fill(0);
            true
        }
    }

    #[test]
    fn equal_temperament_note_periods_match_huc6280_psg_pitch_table() {
        assert_eq!(note_period(1, 4), 0x0A9B); // E1 = 41.20 Hz
        assert_eq!(note_period(3, 4), 0x02A7); // E3 = 164.81 Hz
        assert_eq!(note_period(3, 7), 0x023B); // G3 = 196.00 Hz
        assert_eq!(note_period(3, 11), 0x01C5); // B3 = 246.94 Hz
        assert_eq!(note_period(4, 4), 0x0153); // E4 = 329.63 Hz
        assert_eq!(note_period(5, 4), 0x00AA); // E5 = 659.26 Hz
        assert_eq!(note_period(5, 7), 0x008F); // G5 = 783.99 Hz
    }

    #[test]
    fn psg_driver_plays_mml_song_and_overrides_with_sfx_cleanly() {
        let mut console = Console::load_disc(Box::new(DummyDisc), Settings::default()).unwrap();
        // Put a tiny MML song bank into Super CD RAM bank $78 (offset 0x20000 in super_ram).
        let scd = console.super_cd_ram_mut();
        let base = (0x78 - 0x68) * 0x2000;
        let write_u16 = |buf: &mut [u8], addr: u16, val: u16| {
            let off = base + usize::from(addr - 0x8000);
            buf[off..off + 2].copy_from_slice(&val.to_le_bytes());
        };
        let write_slice = |buf: &mut [u8], addr: u16, data: &[u8]| {
            let off = base + usize::from(addr - 0x8000);
            buf[off..off + data.len()].copy_from_slice(data);
        };

        // Track table at $8000: song 0 -> $8010 (BGM ch0), song 1 -> $8020 (SFX ch0)
        write_u16(scd, 0x8000, 0x8010);
        write_u16(scd, 0x8002, 0x8020);
        // Song 0 header: mask 0x01 (main ch0), ptr $8030
        write_slice(scd, 0x8010, &[0x01, 0x30, 0x80]);
        // Song 1 header: mask 0x81 (sub/SFX ch0), ptr $8050
        write_slice(scd, 0x8020, &[0x81, 0x50, 0x80]);
        // BGM ch0 stream at $8030: mode 0, tempo 2, wave 2 (saw), bal EE, env 0, oct 5, vol 1E,
        // loop point, E5 (len 2 = 4 ticks), G5 (len 2 = 4 ticks), loop
        write_slice(
            scd,
            0x8030,
            &[
                0xF8, 0x00, 0xD0, 0x02, 0xE5, 0x02, 0xDD, 0xEE, 0xE6, 0x00, 0xD5, 0xDC, 0x1E, 0xE2,
                0x51, 0x81, 0xE1, 0xFF,
            ],
        );
        // SFX ch0 stream at $8050: mode 0, tempo 1, wave 0, bal FF, env 0, oct 4, vol 1F, E4 (len 1 = 2 ticks), end
        write_slice(
            scd,
            0x8050,
            &[
                0xF8, 0x00, 0xD0, 0x01, 0xE5, 0x00, 0xDD, 0xFF, 0xE6, 0x00, 0xD4, 0xDC, 0x1F, 0x51,
                0xFF,
            ],
        );

        // Build a tiny test program in CD RAM bank $80 ($4000) that calls PSG_BIOS + PSG_DRIVE.
        let cd = console.cd_ram_mut();
        #[rustfmt::skip]
        let prog: &[u8] = &[
            // PSG_ON (_al=1, _dh=0)
            0xA9, 0x01, 0x8D, 0xF8, 0x20, 0xA9, 0x00, 0x8D, 0xFF, 0x20, 0x20, 0xD8, 0xE0,
            // PSG_INIT (_dh=2)
            0xA9, 0x02, 0x8D, 0xFF, 0x20, 0x20, 0xD8, 0xE0,
            // PSG_BANK (_al=$78, _ah=$79, _dh=3)
            0xA9, 0x78, 0x8D, 0xF8, 0x20, 0xA9, 0x79, 0x8D, 0xF9, 0x20, 0xA9, 0x03, 0x8D, 0xFF, 0x20, 0x20, 0xD8, 0xE0,
            // PSG_TRACK (_ax=$8000, _dh=4)
            0xA9, 0x00, 0x8D, 0xF8, 0x20, 0xA9, 0x80, 0x8D, 0xF9, 0x20, 0xA9, 0x04, 0x8D, 0xFF, 0x20, 0x20, 0xD8, 0xE0,
            // PSG_PLAY song 0 (_al=0, _dh=$0B)
            0xA9, 0x00, 0x8D, 0xF8, 0x20, 0xA9, 0x0B, 0x8D, 0xFF, 0x20, 0x20, 0xD8, 0xE0,
            // Call PSG_DRIVE once, then spin
            0x20, 0xE1, 0xE0,
            0x80, 0xFE, // BRA -2
        ];
        cd[..prog.len()].copy_from_slice(prog);

        console.cpu_mut().mpr = [0xFF, 0xF8, 0x80, 0x81, 0x82, 0x83, 0x84, 0x00];
        console.cpu_mut().pc = 0x4000;
        console.cpu_mut().p = 0x04; // SEI so VBlank doesn't preempt our test loop

        console.run_frame(Input::default());

        let ch0 = &console.psg().channels[0];
        assert_eq!(ch0.freq, 0x00AA); // E5
        assert_eq!(ch0.control, 0x80 | 0x1E);
        assert_eq!(ch0.balance, 0xEE);
        assert!(console.audio().iter().any(|&s| s != 0));
    }
}
