//! pcemu's standalone mode. The app is forge's: this describes the PC Engine / TurboGrafx-16,
//! SuperGrafx, and CD-ROM² and joins the core to it.
#![deny(unsafe_code)]

use std::path::Path;

use forge_app::files;
use forge_app::screen::Screen;
use forge_app::standalone::{
    Button, Console, Core, Emulator, Input, Opens, PLAYERS, Setting, Start, Values,
};
use pcemu_core::{Console as Pce, Input as Held, Region, Settings, System, button, disc_id_data};
use pcemu_disc::{ForgeDisc, is_disc};

const fn btn(name: &'static str, pad: &'static str) -> Button {
    Button { name, pad }
}

/// HuCard file extensions recognised on disk and inside `.zip` archives.
const EXTENSIONS: &[&str] = &["pce", "sgx"];

/// Standard PC Engine 2-button pad + Avenue Pad 6 buttons (III–VI).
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

const SETTING_REGION: usize = 0;
const SETTING_SYSTEM: usize = 1;
const SETTING_CONTROLLER: usize = 2;
const SETTING_MULTITAP: usize = 3;

static SETTINGS: [Setting; 4] = [
    Setting {
        name: "region",
        label: "Region",
        values: Values::Choice(&["Auto", "Japan (PC Engine)", "USA (TurboGrafx-16)"]),
        default: 0,
        at_reset: true,
        on_controls: false,
        excludes: "",
    },
    Setting {
        name: "system",
        label: "Hardware",
        values: Values::Choice(&["Auto", "PC Engine", "SuperGrafx"]),
        default: 0,
        at_reset: true,
        on_controls: false,
        excludes: "",
    },
    Setting {
        name: "controller",
        label: "Controller",
        values: Values::Choice(&["2-Button Pad", "6-Button (Avenue Pad 6)"]),
        default: 0,
        at_reset: false,
        on_controls: true,
        excludes: "",
    },
    Setting {
        name: "multitap",
        label: "Multitap",
        values: Values::Toggle,
        default: 0,
        at_reset: false,
        on_controls: true,
        excludes: "",
    },
];

/// What forge-app runs.
pub static EMULATOR: Emulator = Emulator {
    name: "pcemu",
    version: env!("CARGO_PKG_VERSION"),
    commit: option_env!("EMUFORGE_BUILD_COMMIT"),
    files: &["pce", "sgx", "cue", "chd", "zip"],
    buttons: &BUTTONS,
    own_screen: false,
    settings: &SETTINGS,
    help: "\
Gamepad: D-pad or left stick, right button (I), bottom button (II), Start (Run), Select
6-Button: left (III), top (IV), L1 (V), R1 (VI)",
    load: |game, start| Ok(Box::new(Game::load(game, start, None)?)),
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

struct Game {
    console: Pce,
    id_data: Vec<u8>,
    six_button: bool,
    multitap: bool,
}

impl Game {
    fn open(path: &Path, start: &Start) -> Result<Box<dyn Console>, String> {
        if is_disc(path) {
            let mut disc = ForgeDisc(forge_disc::Disc::open(path)?);
            let id_data = disc_id_data(&mut disc);
            let name = path.file_name().and_then(|n| n.to_str());
            let region = match start.settings()[SETTING_REGION] {
                1 => Region::Japan,
                2 => Region::Usa,
                _ => name.and_then(region_from_name).unwrap_or(Region::Japan),
            };
            let system = match start.settings()[SETTING_SYSTEM] {
                2 => System::SuperGrafx,
                _ => System::PcEngine,
            };
            let six_button = start.settings()[SETTING_CONTROLLER] != 0;
            let multitap = start.settings()[SETTING_MULTITAP] != 0;
            let settings = Settings { system, region, six_button, multitap, ..Settings::default() };
            let mut console = Pce::load_disc(Box::new(disc), settings)?;
            if let Some(save) = start.battery(&id_data)? {
                console.load_battery(&save);
            }
            return Ok(Box::new(Self { console, id_data, six_button, multitap }));
        }
        let game = files::read_game(path, EXTENSIONS)?;
        Ok(Box::new(Self::load(&game, start, Some(path))?))
    }

    fn load(game: &[u8], start: &Start, path: Option<&Path>) -> Result<Self, String> {
        let name = path.and_then(|p| p.file_name()).and_then(|n| n.to_str());
        let region = match start.settings()[SETTING_REGION] {
            1 => Region::Japan,
            2 => Region::Usa,
            _ => name.and_then(region_from_name).unwrap_or(Region::Japan),
        };
        let system = match start.settings()[SETTING_SYSTEM] {
            1 => System::PcEngine,
            2 => System::SuperGrafx,
            _ => Pce::detect_system(path),
        };
        let six_button = start.settings()[SETTING_CONTROLLER] != 0;
        let multitap = start.settings()[SETTING_MULTITAP] != 0;
        let settings = Settings { system, region, six_button, multitap, ..Settings::default() };
        let id_data = pcemu_core::lab::cartridge_data(game).to_vec();
        let mut console = Pce::load_hucard(game, settings)?;
        if let Some(save) = start.battery(&id_data)? {
            console.load_battery(&save);
        }
        Ok(Self { console, id_data, six_button, multitap })
    }

    fn pad_bits(buttons: u32) -> u16 {
        BUTTON_BITS
            .iter()
            .enumerate()
            .fold(0u16, |all, (i, &bit)| if buttons & (1 << i) != 0 { all | bit } else { all })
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
            *dst = Self::pad_bits(src.buttons);
        }
        self.console.run_frame(Held { pads });
        Ok(())
    }

    fn reset(&mut self) -> bool {
        self.console.reset();
        true
    }

    fn present(&mut self, screen: &mut Screen<'_>) -> Result<(), String> {
        let w = self.console.width() as u32;
        let h = self.console.height() as u32;
        let dst = screen.pixels(w, h);
        dst.copy_from_slice(self.console.picture_rgba());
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
        match setting {
            SETTING_CONTROLLER => {
                self.six_button = value != 0;
                self.console.set_controllers(self.six_button, self.multitap);
            }
            SETTING_MULTITAP => {
                self.multitap = value != 0;
                self.console.set_controllers(self.six_button, self.multitap);
            }
            _ => {}
        }
    }

    fn save_state(&mut self) -> Vec<u8> {
        self.console.save_state()
    }

    fn load_state(&mut self, state: &[u8]) -> Result<(), String> {
        self.console.load_state(state)
    }

    fn battery(&self) -> Option<&[u8]> {
        self.console.battery()
    }
}

/// The core as a front end takes it.
pub static CORE: Core = Core { emulator: &EMULATOR, opens: Opens::Paths(Game::open) };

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
    forge_app::standalone::main_with_paths(&EMULATOR, Game::open)
}

/// Android entry point.
#[cfg(all(target_os = "android", feature = "activity"))]
#[allow(unsafe_code, reason = "the activity finds the app by this name")]
#[unsafe(no_mangle)]
fn android_main(app: forge_app::standalone::AndroidApp) {
    forge_app::standalone::android_main_with_paths(&EMULATOR, Game::open, app);
}
