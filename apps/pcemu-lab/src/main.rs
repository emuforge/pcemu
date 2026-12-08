//! The pcemu compatibility lab: forge's lab of stepped consoles for the PC Engine /
//! TurboGrafx-16, SuperGrafx, and CD-ROM².
#![forbid(unsafe_code)]

use std::path::Path;
use std::process::ExitCode;

use forge_app::files;
use forge_sweep::serde_json::json;
use forge_sweep::{Buttons, Lab, Machine, NotStarted, Notes, Picture};
use pcemu_core::{Console as Pce, Input, Region, Settings, button, disc_id_data};
use pcemu_disc::{ForgeDisc, is_disc};

/// HuCard file extensions recognised on disk and inside `.zip` archives.
const CARTRIDGES: &[&str] = &["pce", "sgx"];

static LAB: Lab = Lab {
    emulator: "pcemu",
    system: "pce",
    commit: env!("LAB_COMMIT"),
    games: include_str!("../games.tsv"),
    kinds: &["pce", "sgx", "cue", "chd"],
    identify,
    start,
};

fn region_from_name(name: &str) -> Region {
    let lower = name.to_ascii_lowercase();
    if lower.contains("(usa)") || lower.contains("(u)") || lower.contains("turbografx") {
        Region::Usa
    } else {
        Region::Japan
    }
}

fn identify(path: &Path) -> Result<String, String> {
    if is_disc(path) {
        let mut disc = ForgeDisc(forge_disc::Disc::open_start(path)?);
        return Ok(files::game_id(&disc_id_data(&mut disc)));
    }
    let raw = files::read_game(path, CARTRIDGES)?;
    Ok(files::game_id(pcemu_core::lab::cartridge_data(&raw)))
}

fn start(path: &Path) -> Result<Box<dyn Machine>, NotStarted> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let region = region_from_name(name);
    let console = if is_disc(path) {
        let disc = forge_disc::Disc::open(path).map_err(|_| NotStarted::File)?;
        let settings = Settings { region, ..Settings::default() };
        Pce::load_disc(Box::new(ForgeDisc(disc)), settings).map_err(NotStarted::Game)?
    } else {
        let raw = files::read_game(path, CARTRIDGES).map_err(|_| NotStarted::File)?;
        let settings =
            Settings { system: Pce::detect_system(Some(path)), region, ..Settings::default() };
        Pce::load_hucard(&raw, settings).map_err(NotStarted::Game)?
    };
    Ok(Box::new(Console { console }))
}

struct Console {
    console: Pce,
}

fn held(buttons: Buttons) -> Input {
    let Buttons { start, yes, no, right, left, up, down } = buttons;
    let mut pad = 0u16;
    if start {
        pad |= button::RUN;
    }
    if yes {
        pad |= button::I;
    }
    if no {
        pad |= button::II;
    }
    if up {
        pad |= button::UP;
    }
    if down {
        pad |= button::DOWN;
    }
    if left {
        pad |= button::LEFT;
    }
    if right {
        pad |= button::RIGHT;
    }
    Input { pads: [pad, 0, 0, 0, 0] }
}

impl Machine for Console {
    fn rate(&self) -> f64 {
        self.console.frame_rate()
    }

    fn run_frame(&mut self, buttons: Buttons) -> Result<(), String> {
        self.console.run_frame(held(buttons));
        Ok(())
    }

    fn picture(&self) -> Picture {
        Picture {
            width: self.console.width(),
            height: self.console.height(),
            rgb: self.console.picture_rgb(),
        }
    }

    fn save_state(&mut self) -> Vec<u8> {
        self.console.save_state()
    }

    fn load_state(&mut self, state: &[u8]) -> Result<(), String> {
        self.console.load_state(state)
    }

    fn notes(&self) -> Option<Notes> {
        let what = json!({
            "system": self.console.system().name(),
            "mapper": self.console.mapper_name(),
        });
        Some(Notes { look: false, what })
    }
}

fn main() -> ExitCode {
    forge_sweep::main(&LAB)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_list_is_valid() {
        forge_sweep::games::check(LAB.games).unwrap();
    }

    #[test]
    fn each_lab_button_maps_to_a_distinct_pad_bit() {
        let press = |f: fn(&mut Buttons)| {
            let mut b = Buttons::default();
            f(&mut b);
            held(b).pads[0]
        };
        let all = [
            press(|b| b.start = true),
            press(|b| b.yes = true),
            press(|b| b.no = true),
            press(|b| b.up = true),
            press(|b| b.down = true),
            press(|b| b.left = true),
            press(|b| b.right = true),
        ];
        let mut mask = 0u16;
        for bits in all {
            assert_eq!(bits.count_ones(), 1);
            assert_eq!(mask & bits, 0);
            mask |= bits;
        }
        assert_eq!(mask.count_ones(), 7);
    }
}
