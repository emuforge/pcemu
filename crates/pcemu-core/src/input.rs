//! PC Engine / TurboGrafx-16 controller port, 2-button / 6-button Avenue Pad 6, and 5-player
//! Multitap emulation (`$1000`–`$13FF`).

use forge_state::{StateIo, Stateful};

/// Console hardware region strapping on I/O port `$1000` bit 6.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Region {
    /// Japanese PC Engine.
    #[default]
    Japan,
    /// North American TurboGrafx-16.
    Usa,
}

/// Button bit masks for a PC Engine 2-button or 6-button (Avenue Pad 6) controller.
pub mod button {
    /// Button I (primary action, east on standard gamepad).
    pub const I: u16 = 0x0001;
    /// Button II (secondary action, south on standard gamepad).
    pub const II: u16 = 0x0002;
    /// Select button.
    pub const SELECT: u16 = 0x0004;
    /// Run (Start) button.
    pub const RUN: u16 = 0x0008;
    /// D-pad Up.
    pub const UP: u16 = 0x0010;
    /// D-pad Right.
    pub const RIGHT: u16 = 0x0020;
    /// D-pad Down.
    pub const DOWN: u16 = 0x0040;
    /// D-pad Left.
    pub const LEFT: u16 = 0x0080;
    /// Avenue Pad 6 Button III.
    pub const III: u16 = 0x0100;
    /// Avenue Pad 6 Button IV.
    pub const IV: u16 = 0x0200;
    /// Avenue Pad 6 Button V.
    pub const V: u16 = 0x0400;
    /// Avenue Pad 6 Button VI.
    pub const VI: u16 = 0x0800;
}

/// Input snapshot for up to five controllers (Multitap).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Input {
    /// Button bitmasks (`button::*`) for players 1..=5.
    pub pads: [u16; 5],
}

/// Controller port I/O state (`$1000`–`$13FF`).
#[derive(Clone, Debug)]
pub struct Joypad {
    /// Last written control bits (`bit 0 = SEL`, `bit 1 = CLR`).
    pub latch: u8,
    /// Current Multitap port index (`0..=4`, >=5 returns all released).
    pub port: u8,
    /// Whether Avenue Pad 6 mode is enabled (toggles I/II/Sel/Run vs III/IV/V/VI on CLR strobe).
    pub six_button: bool,
    /// Avenue Pad 6 alternate-bank toggle phase.
    pub six_phase: bool,
    /// Whether the 5-player Multitap is connected.
    pub multitap: bool,
    /// Hardware region strapping (`$1000` bit 6).
    pub region: Region,
    /// Whether a CD-ROM² unit is attached (`$1000` bit 7 active-low).
    pub cd_attached: bool,
    /// Current frame's button state.
    pub input: Input,
}

impl Default for Joypad {
    fn default() -> Self {
        Self::new()
    }
}

impl Joypad {
    /// Creates a default joypad controller state (Japan PC Engine, 2-button, single pad).
    #[must_use]
    pub fn new() -> Self {
        Self {
            latch: 0,
            port: 0,
            six_button: false,
            six_phase: false,
            multitap: false,
            region: Region::Japan,
            cd_attached: false,
            input: Input::default(),
        }
    }

    /// Resets port latching state.
    pub fn reset(&mut self) {
        self.latch = 0;
        self.port = 0;
        self.six_phase = false;
    }

    /// Writes to the joypad port (`$1000`–`$13FF`).
    pub fn write(&mut self, val: u8) {
        let prev_sel = (self.latch & 1) != 0;
        let prev_clr = (self.latch & 2) != 0;
        let sel = (val & 1) != 0;
        let clr = (val & 2) != 0;

        if clr {
            self.port = 0;
            if !prev_clr && self.six_button {
                self.six_phase = !self.six_phase;
            }
        } else if !prev_sel && sel && self.multitap {
            // Rising edge of SEL while CLR=0 advances the Multitap to the next controller.
            self.port = self.port.saturating_add(1).min(5);
        }
        self.latch = val & 3;
    }

    /// Reads from the joypad port (`$1000`–`$13FF`).
    #[must_use]
    pub fn read(&self) -> u8 {
        let sel = (self.latch & 1) != 0;
        let clr = (self.latch & 2) != 0;

        // Upper bits: bit 7 = !cd_attached, bit 6 = region (1 = Japan PC Engine, 0 = USA TG-16),
        // bits 5..4 = 1 (pull-ups).
        let mut upper = 0x30u8;
        if !self.cd_attached {
            upper |= 0x80;
        }
        if self.region == Region::Japan {
            upper |= 0x40;
        }

        if clr {
            // When CLR is high, controller lines are forced low (0x00 in lower nibble).
            return upper;
        }

        let idx = if self.multitap { usize::from(self.port) } else { 0 };
        let pressed = self.input.pads.get(idx).copied().unwrap_or(0);

        let nibble = if self.six_button && self.six_phase {
            if sel {
                // Avenue Pad 6 second-phase signature: all 4 direction bits read 0.
                0x00
            } else {
                // Buttons III, IV, V, VI active-low in bits 0..=3.
                (!(pressed >> 8) as u8) & 0x0F
            }
        } else if sel {
            // D-pad Up, Right, Down, Left active-low in bits 0..=3.
            (!(pressed >> 4) as u8) & 0x0F
        } else {
            // Buttons I, II, Select, Run active-low in bits 0..=3.
            (!pressed as u8) & 0x0F
        };

        upper | nibble
    }
}

impl Stateful for Joypad {
    fn state(&mut self, io: &mut StateIo) {
        io.section(*b"JOY0", 1, |io, _| {
            self.latch.state(io);
            self.port.state(io);
            self.six_button.state(io);
            self.six_phase.state(io);
            self.multitap.state(io);
            let mut reg = u8::from(self.region == Region::Usa);
            reg.state(io);
            self.region = if reg != 0 { Region::Usa } else { Region::Japan };
            self.cd_attached.state(io);
        });
    }
}
