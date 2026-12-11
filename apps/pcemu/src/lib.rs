//! pcemu's standalone mode. The app is forge's: this describes the PC Engine / TurboGrafx-16,
//! SuperGrafx, and CD-ROM² and joins the core to it.
#![deny(unsafe_code)]

use std::path::Path;

use forge_app::screen::Screen;
use forge_app::standalone::{
    Button, Console, Core, Emulator, Input, Opens, PLAYERS, Setting, Start, Values,
};
#[cfg(feature = "autofire")]
use forge_extra_autofire::{Autofire, TurboRate};
#[cfg(feature = "ntsc")]
use forge_extra_ntsc::{NtscFilter, NtscMode};
#[cfg(feature = "overscan")]
use forge_extra_overscan::OverscanPreset;
#[cfg(feature = "speed")]
use forge_extra_speed::PercentOverclock;
use pcemu_core::{Console as Pce, Input as Held, Region, Settings, System, button, disc_id_data};
use pcemu_disc::ForgeDisc;

const fn btn(name: &'static str, pad: &'static str) -> Button {
    Button { name, pad }
}

/// Standard PC Engine 2-button pad + Avenue Pad 6 buttons (III to VI).
static BUTTONS: [Button; 12] = [
    btn("up", "up"),
    btn("down", "down"),
    btn("left", "left"),
    btn("right", "right"),
    btn("I", "east"),
    btn("II", "south"),
    btn("select", "select"),
    btn("run", "start"),
    btn("III", "west"),
    btn("IV", "north"),
    btn("V", "l1"),
    btn("VI", "r1"),
];

const BUTTON_BITS: [u16; 12] = [
    button::UP,
    button::DOWN,
    button::LEFT,
    button::RIGHT,
    button::I,
    button::II,
    button::SELECT,
    button::RUN,
    button::III,
    button::IV,
    button::V,
    button::VI,
];

/// Controller port device choices.
const PORT_DEVICES: Values =
    Values::Choice(&["2-Button Pad", "6-Button (Avenue Pad 6)", "PCE Mouse"]);

const fn setting(
    name: &'static str,
    label: &'static str,
    values: Values,
    default: i32,
    at_reset: bool,
    on_controls: bool,
) -> Setting {
    Setting { name, label, values, default, at_reset, on_controls, excludes: "", per_game: false }
}

/// Flat settings list ordered from most-used player options to advanced hardware options.
static SETTINGS: &[Setting] = &[
    setting(
        "region",
        "Region",
        Values::Choice(&["Auto", "Japan (PC Engine)", "USA (TurboGrafx-16)"]),
        0,
        true,
        false,
    ),
    setting(
        "system",
        "Hardware",
        Values::Choice(&["Auto", "PC Engine", "SuperGrafx"]),
        0,
        true,
        false,
    ),
    setting("port_1", "Port 1", PORT_DEVICES, 0, false, true),
    setting("port_2", "Port 2", PORT_DEVICES, 0, false, true),
    setting("multitap", "Multitap", Values::Toggle, 0, false, true),
    #[cfg(feature = "autofire")]
    setting("turbo_i", "TurboPad I", Values::Choice(&TurboRate::CHOICES), 0, false, true),
    #[cfg(feature = "autofire")]
    setting("turbo_ii", "TurboPad II", Values::Choice(&TurboRate::CHOICES), 0, false, true),
    setting("disable_soft_reset", "Disable RUN+SELECT reset", Values::Toggle, 0, false, true),
    #[cfg(feature = "palette")]
    setting("palette", "Palette", Values::Choice(&["RGB", "Composite"]), 0, false, false),
    #[cfg(feature = "overscan")]
    setting(
        "overscan",
        "Overscan",
        Values::Choice(forge_extra_overscan::STANDARD_CHOICES),
        0,
        false,
        false,
    ),
    #[cfg(feature = "ntsc")]
    setting(
        "hires_blend",
        "Hi-res / NTSC blend",
        Values::Choice(forge_extra_ntsc::BLEED_CHOICES),
        0,
        false,
        false,
    ),
    #[cfg(feature = "speed")]
    setting(
        "cpu_overclock",
        "CPU overclock",
        Values::Choice(&forge_extra_speed::PERCENT_CHOICES),
        0,
        false,
        false,
    ),
    #[cfg(feature = "speed")]
    setting("no_sprite_limit", "Remove sprite limit", Values::Toggle, 0, false, false),
    #[cfg(feature = "audio_mix")]
    setting("cdda_volume", "CD-DA volume", Values::Range(0, 200, 10, "%"), 100, false, false),
    #[cfg(feature = "audio_mix")]
    setting("adpcm_volume", "ADPCM volume", Values::Range(0, 200, 10, "%"), 100, false, false),
    #[cfg(feature = "audio_mix")]
    setting("psg_volume", "PSG volume", Values::Range(0, 200, 10, "%"), 100, false, false),
    setting(
        "cd_speed",
        "CD speed",
        Values::Choice(&["Console (1x)", "2x", "4x", "8x", "Fast"]),
        0,
        false,
        false,
    ),
    setting(
        "cd_card",
        "CD System Card",
        Values::Choice(&["Auto", "System Card 3.0", "System Card 2.0", "System Card 1.0"]),
        0,
        true,
        false,
    ),
    setting("arcade_card", "Arcade Card", Values::Choice(&["Auto", "On", "Off"]), 0, true, false),
    setting(
        "psg_revision",
        "PSG revision",
        Values::Choice(&["Auto", "HuC6280", "HuC6280A"]),
        0,
        true,
        false,
    ),
    setting("hucard_bram", "HuCard backup RAM", Values::Choice(&["On", "Off"]), 0, true, false),
];

/// Looks up the index of a setting in [`SETTINGS`] by its key name.
fn setting_index(name: &str) -> Option<usize> {
    SETTINGS.iter().position(|s| s.name == name)
}

/// Reads a setting's current integer value from `settings`, falling back to its default.
fn setting_value(settings: &[i32], name: &str) -> i32 {
    setting_index(name)
        .map(|i| settings.get(i).copied().unwrap_or(SETTINGS[i].default))
        .unwrap_or(0)
}

/// What forge-app runs.
pub static EMULATOR: Emulator = Emulator {
    name: "pcemu",
    version: env!("CARGO_PKG_VERSION"),
    commit: option_env!("EMUFORGE_BUILD_COMMIT"),
    files: &["pce", "sgx"],
    buttons: &BUTTONS,
    own_screen: false,
    settings: SETTINGS,
    help: "\
Gamepad: D-pad or left stick, right button (I), bottom button (II), Start (Run), Select
6-Button: left (III), top (IV), L1 (V), R1 (VI)",
    load: |game, start| Ok(Box::new(Game::load(game, start)?)),
};

fn region_from_name(name: &str) -> Option<Region> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("(usa)") || lower.contains("(u)") || lower.contains("turbografx") {
        Some(Region::Usa)
    } else if lower.contains("(japan)") || lower.contains("(j)") {
        Some(Region::Japan)
    } else {
        None
    }
}

fn cd_speed_multiplier(choice: i32) -> u8 {
    match choice {
        1 => 2,
        2 => 4,
        3 => 8,
        4 => 0, // Fast
        _ => 1, // Console (1x)
    }
}

fn build_core_settings(settings: &[i32], name: Option<&str>, is_disc: bool) -> Settings {
    let region = match setting_value(settings, "region") {
        1 => Region::Japan,
        2 => Region::Usa,
        _ => name.and_then(region_from_name).unwrap_or(Region::Japan),
    };
    let system = match setting_value(settings, "system") {
        1 => System::PcEngine,
        2 => System::SuperGrafx,
        _ if is_disc => System::PcEngine,
        _ => Pce::detect_system(name.map(Path::new)),
    };
    let six_button =
        setting_value(settings, "port_1") == 1 || setting_value(settings, "port_2") == 1;
    let multitap = setting_value(settings, "multitap") != 0;
    let super_cd = !matches!(setting_value(settings, "cd_card"), 2 | 3);
    let arcade_card = setting_value(settings, "arcade_card") != 2;
    let fast_load = setting_value(settings, "cd_speed") != 0;
    let hucard_bram = setting_value(settings, "hucard_bram") == 0;
    let psg_rev_a = match setting_value(settings, "psg_revision") {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    };
    Settings {
        system,
        region,
        six_button,
        multitap,
        super_cd,
        arcade_card,
        fast_load,
        hucard_bram,
        psg_rev_a,
    }
}

struct Game {
    console: Pce,
    id_data: Vec<u8>,
    port_modes: [i32; 2],
    multitap: bool,
    disable_soft_reset: bool,
    /// Scratch RGBA frame buffer allocated only when video filters or overscan are active.
    video_buf: Vec<u8>,
    #[cfg(feature = "overscan")]
    overscan: OverscanPreset,
    #[cfg(feature = "overscan")]
    crop_buf: Vec<u8>,
    #[cfg(feature = "ntsc")]
    ntsc_mode: NtscMode,
    #[cfg(feature = "ntsc")]
    ntsc_filter: NtscFilter,
    #[cfg(feature = "autofire")]
    turbo_i: TurboRate,
    #[cfg(feature = "autofire")]
    turbo_ii: TurboRate,
    #[cfg(feature = "autofire")]
    autofire: [Autofire; PLAYERS],
    #[cfg(feature = "audio_mix")]
    cdda_volume: u16,
    #[cfg(feature = "audio_mix")]
    adpcm_volume: u16,
    #[cfg(feature = "audio_mix")]
    psg_volume: u16,
}

impl Game {
    fn from_console(console: Pce, id_data: Vec<u8>, settings: &[i32]) -> Self {
        let port_modes = [setting_value(settings, "port_1"), setting_value(settings, "port_2")];
        let multitap = setting_value(settings, "multitap") != 0;
        let mut game = Self {
            console,
            id_data,
            port_modes,
            multitap,
            disable_soft_reset: false,
            video_buf: Vec::new(),
            #[cfg(feature = "overscan")]
            overscan: OverscanPreset::Off,
            #[cfg(feature = "overscan")]
            crop_buf: Vec::new(),
            #[cfg(feature = "ntsc")]
            ntsc_mode: NtscMode::Off,
            #[cfg(feature = "ntsc")]
            ntsc_filter: NtscFilter::new(),
            #[cfg(feature = "autofire")]
            turbo_i: TurboRate::Off,
            #[cfg(feature = "autofire")]
            turbo_ii: TurboRate::Off,
            #[cfg(feature = "autofire")]
            autofire: [Autofire::new(); PLAYERS],
            #[cfg(feature = "audio_mix")]
            cdda_volume: 100,
            #[cfg(feature = "audio_mix")]
            adpcm_volume: 100,
            #[cfg(feature = "audio_mix")]
            psg_volume: 100,
        };
        for (idx, s) in SETTINGS.iter().enumerate() {
            if !s.at_reset {
                let value = settings.get(idx).copied().unwrap_or(s.default);
                game.set(idx, value);
            }
        }
        game
    }

    fn load_disc(disc: forge_disc::Disc, start: &Start) -> Result<Box<dyn Console>, String> {
        let mut disc = ForgeDisc(disc);
        let id_data = disc_id_data(&mut disc);
        let settings = build_core_settings(start.settings(), start.game_name(), true);
        let mut console = Pce::load_disc(Box::new(disc), settings)?;
        if let Some(save) = start.battery(&id_data)? {
            console.load_battery(&save);
        }
        Ok(Box::new(Self::from_console(console, id_data, start.settings())))
    }

    fn load(game: &[u8], start: &Start) -> Result<Self, String> {
        let settings = build_core_settings(start.settings(), start.game_name(), false);
        let id_data = pcemu_core::lab::cartridge_data(game).to_vec();
        let mut console = Pce::load_hucard(game, settings)?;
        if let Some(save) = start.battery(&id_data)? {
            console.load_battery(&save);
        }
        Ok(Self::from_console(console, id_data, start.settings()))
    }

    fn pad_bits(buttons: u32) -> u16 {
        BUTTON_BITS
            .iter()
            .enumerate()
            .fold(0u16, |all, (i, &bit)| if buttons & (1 << i) != 0 { all | bit } else { all })
    }

    fn sync_controllers(&mut self) {
        let six_button = self.port_modes[0] == 1 || self.port_modes[1] == 1;
        self.console.set_controllers(six_button, self.multitap);
    }

    fn video_postprocess_active(&self) -> bool {
        #[cfg(feature = "ntsc")]
        if !self.ntsc_mode.is_off() {
            return true;
        }
        #[cfg(feature = "overscan")]
        if !self.overscan.is_off() {
            return true;
        }
        false
    }
}

impl Console for Game {
    fn data(&self) -> Vec<u8> {
        self.id_data.clone()
    }

    fn about(&self) -> (&'static str, String) {
        let region = match self.console.region() {
            Region::Japan => "Japan",
            Region::Usa => "USA",
        };
        (
            "System",
            format!("{} ({region}, {})", self.console.system().name(), self.console.mapper_name()),
        )
    }

    fn step(&mut self, input: &[Input; PLAYERS]) -> Result<(), String> {
        let mut pads = [0u16; 5];
        for (dst, src) in pads.iter_mut().zip(input.iter()) {
            let mut bits = Self::pad_bits(src.buttons);
            if self.disable_soft_reset
                && (bits & (button::RUN | button::SELECT)) == (button::RUN | button::SELECT)
            {
                // Suppress SELECT when held with RUN to prevent accidental RUN+SELECT soft reset.
                bits &= !button::SELECT;
            }
            *dst = bits;
        }

        #[cfg(feature = "autofire")]
        if !self.turbo_i.is_off() || !self.turbo_ii.is_off() {
            let rates =
                [(u32::from(button::I), self.turbo_i), (u32::from(button::II), self.turbo_ii)];
            for (slot, af) in pads.iter_mut().take(PLAYERS).zip(self.autofire.iter_mut()) {
                *slot = af.apply_per_button(u32::from(*slot), &rates) as u16;
            }
        }

        self.console.run_frame(Held { pads });
        Ok(())
    }

    fn reset(&mut self) -> bool {
        self.console.reset();
        #[cfg(feature = "autofire")]
        for af in &mut self.autofire {
            af.reset();
        }
        true
    }

    fn present(&mut self, screen: &mut Screen<'_>) -> Result<(), String> {
        let w = self.console.width();
        let h = self.console.height();

        if !self.video_postprocess_active() {
            let dst = screen.pixels(w as u32, h as u32);
            dst.copy_from_slice(self.console.picture_rgba());
            return Ok(());
        }

        let raw = self.console.picture_rgba();
        self.video_buf.resize(raw.len(), 0);
        self.video_buf.copy_from_slice(raw);

        #[cfg(feature = "ntsc")]
        if !self.ntsc_mode.is_off() {
            self.ntsc_filter.apply_rgba(&mut self.video_buf, w, h, self.ntsc_mode);
        }

        #[cfg(feature = "overscan")]
        if !self.overscan.is_off() {
            let crop = self.overscan.crop_for_dimensions(w, h);
            if !crop.is_empty() {
                let (cw, ch) = forge_extra_overscan::crop_rgba(
                    &self.video_buf,
                    w,
                    h,
                    crop,
                    &mut self.crop_buf,
                );
                let dst = screen.pixels(cw as u32, ch as u32);
                dst.copy_from_slice(&self.crop_buf);
                return Ok(());
            }
        }

        let dst = screen.pixels(w as u32, h as u32);
        dst.copy_from_slice(&self.video_buf);
        Ok(())
    }

    fn square(&self) -> f64 {
        4.0 / 3.0
    }

    fn sound(&self) -> &[i16] {
        self.console.audio()
    }

    fn sound_rate(&self) -> f64 {
        self.console.sound_rate()
    }

    fn frame_rate(&self) -> f64 {
        self.console.frame_rate()
    }

    fn set(&mut self, setting: usize, value: i32) {
        let Some(info) = SETTINGS.get(setting) else {
            return;
        };
        match info.name {
            "port_1" => {
                self.port_modes[0] = value;
                self.sync_controllers();
            }
            "port_2" => {
                self.port_modes[1] = value;
                self.sync_controllers();
            }
            "multitap" => {
                self.multitap = value != 0;
                self.sync_controllers();
            }
            "disable_soft_reset" => {
                self.disable_soft_reset = value != 0;
            }
            "cd_speed" => {
                self.console.set_cd_speed(cd_speed_multiplier(value));
            }
            #[cfg(feature = "autofire")]
            "turbo_i" => {
                self.turbo_i = TurboRate::from_index(usize::try_from(value).unwrap_or(0));
                if self.turbo_i.is_off() && self.turbo_ii.is_off() {
                    for af in &mut self.autofire {
                        af.reset();
                    }
                }
            }
            #[cfg(feature = "autofire")]
            "turbo_ii" => {
                self.turbo_ii = TurboRate::from_index(usize::try_from(value).unwrap_or(0));
                if self.turbo_i.is_off() && self.turbo_ii.is_off() {
                    for af in &mut self.autofire {
                        af.reset();
                    }
                }
            }
            #[cfg(feature = "palette")]
            "palette" => {
                self.console.set_composite_palette(value == 1);
            }
            #[cfg(feature = "overscan")]
            "overscan" => {
                self.overscan =
                    OverscanPreset::from_standard_index(usize::try_from(value).unwrap_or(0));
            }
            #[cfg(feature = "ntsc")]
            "hires_blend" => {
                self.ntsc_mode = NtscMode::from_bleed_index(usize::try_from(value).unwrap_or(0));
                if self.ntsc_mode.is_off() {
                    self.ntsc_filter.reset();
                }
            }
            #[cfg(feature = "speed")]
            "cpu_overclock" => {
                let oc = PercentOverclock::from_index(usize::try_from(value).unwrap_or(0));
                self.console.set_cpu_overclock(oc.percent());
            }
            #[cfg(feature = "speed")]
            "no_sprite_limit" => {
                self.console.set_no_sprite_limit(value != 0);
            }
            #[cfg(feature = "audio_mix")]
            "cdda_volume" => {
                self.cdda_volume = value.clamp(0, 200) as u16;
                self.console.set_audio_volumes(
                    self.cdda_volume,
                    self.adpcm_volume,
                    self.psg_volume,
                );
            }
            #[cfg(feature = "audio_mix")]
            "adpcm_volume" => {
                self.adpcm_volume = value.clamp(0, 200) as u16;
                self.console.set_audio_volumes(
                    self.cdda_volume,
                    self.adpcm_volume,
                    self.psg_volume,
                );
            }
            #[cfg(feature = "audio_mix")]
            "psg_volume" => {
                self.psg_volume = value.clamp(0, 200) as u16;
                self.console.set_audio_volumes(
                    self.cdda_volume,
                    self.adpcm_volume,
                    self.psg_volume,
                );
            }
            _ => {}
        }
    }

    fn shows_setting(&self, setting: usize) -> bool {
        let Some(info) = SETTINGS.get(setting) else {
            return true;
        };
        let is_cd = self.console.is_cd();
        match info.name {
            "cd_speed" | "cd_card" | "arcade_card" | "cdda_volume" | "adpcm_volume" => is_cd,
            "hucard_bram" => !is_cd,
            _ => true,
        }
    }

    fn save_state(&mut self) -> Vec<u8> {
        self.console.save_state()
    }

    fn load_state(&mut self, state: &[u8]) -> Result<(), String> {
        let res = self.console.load_state(state);
        #[cfg(feature = "autofire")]
        if res.is_ok() {
            for af in &mut self.autofire {
                af.reset();
            }
        }
        res
    }

    fn battery(&self) -> Option<&[u8]> {
        self.console.battery()
    }

    fn system_ram(&mut self) -> Option<&mut [u8]> {
        Some(self.console.ram_mut())
    }
}

/// The core as a front end takes it: HuCards are read whole, and discs are opened.
pub static CORE: Core = Core { emulator: &EMULATOR, opens: Opens::Discs(Game::load_disc) };

/// Desktop metadata (icon and desktop entry).
pub const DESKTOP: forge_app::desktop::App = forge_app::desktop::App {
    id: "pcemu",
    icon: Some(include_bytes!("../../../packaging/linux/pcemu.png")),
    entry: Some(include_str!("../../../packaging/linux/pcemu.desktop")),
};

/// Desktop standalone entry point.
#[cfg(not(target_os = "android"))]
pub fn main() -> std::process::ExitCode {
    forge_app::desktop::set(DESKTOP);
    forge_app::standalone::main_with_discs(&EMULATOR, Game::load_disc)
}

/// Android entry point.
#[cfg(all(target_os = "android", feature = "activity"))]
#[allow(unsafe_code, reason = "the activity finds the app by this name")]
#[unsafe(no_mangle)]
fn android_main(app: forge_app::standalone::AndroidApp) {
    forge_app::standalone::android_main_with_discs(&EMULATOR, Game::load_disc, app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_values() -> Vec<i32> {
        SETTINGS.iter().map(|s| s.default).collect()
    }

    fn minimal_hucard() -> Vec<u8> {
        let mut rom = vec![0xEA; 0x2000];
        rom[0x1FFE..0x2000].copy_from_slice(&0xE000u16.to_le_bytes());
        // SEI; BRA -2
        rom[0..3].copy_from_slice(&[0x78, 0x80, 0xFE]);
        rom
    }

    #[test]
    fn defaults_are_zero_or_100_and_hucard_visibility_is_accurate() {
        for s in SETTINGS {
            match s.values {
                Values::Range(_, _, _, _) => assert_eq!(s.default, 100, "{}", s.name),
                _ => assert_eq!(s.default, 0, "{}", s.name),
            }
        }
        assert!(SETTINGS[setting_index("port_1").unwrap()].on_controls);
        assert!(SETTINGS[setting_index("port_2").unwrap()].on_controls);
        assert!(SETTINGS[setting_index("disable_soft_reset").unwrap()].on_controls);

        let mut game =
            Game::load(&minimal_hucard(), &Start::for_tests(&default_values())).expect("loads");
        assert!(!game.video_postprocess_active());
        assert_eq!(game.system_ram().unwrap().len(), 0x2000);
        assert!(!game.shows_setting(setting_index("cd_speed").unwrap()));
        assert!(!game.shows_setting(setting_index("cd_card").unwrap()));
        assert!(!game.shows_setting(setting_index("arcade_card").unwrap()));
        assert!(game.shows_setting(setting_index("hucard_bram").unwrap()));
    }

    #[test]
    fn disable_soft_reset_and_turbopad_switches_work_deterministically() {
        let mut game =
            Game::load(&minimal_hucard(), &Start::for_tests(&default_values())).expect("loads");
        game.set(setting_index("disable_soft_reset").unwrap(), 1);
        assert!(game.disable_soft_reset);

        // Press RUN + SELECT (bits 7 and 6 in BUTTONS) and step without error.
        let mut input = [Input::default(); PLAYERS];
        input[0].buttons = (1 << 6) | (1 << 7);
        game.step(&input).unwrap();

        #[cfg(feature = "autofire")]
        {
            game.set(setting_index("turbo_i").unwrap(), 3); // Fast (2-frame half-cycle)
            game.set(setting_index("turbo_ii").unwrap(), 1); // Slow (6-frame half-cycle)
            assert_eq!(game.turbo_i, TurboRate::Fast);
            assert_eq!(game.turbo_ii, TurboRate::Slow);
            input[0].buttons = (1 << 4) | (1 << 5); // I and II
            game.step(&input).unwrap();
            assert_eq!(game.autofire[0].frame(), 1);
        }
    }

    #[test]
    fn supergrafx_exposes_32kb_system_ram() {
        let mut vals = default_values();
        vals[setting_index("system").unwrap()] = 2; // SuperGrafx
        let mut sgx = Game::load(&minimal_hucard(), &Start::for_tests(&vals)).expect("loads");
        assert_eq!(sgx.system_ram().unwrap().len(), 0x8000);
    }
}
