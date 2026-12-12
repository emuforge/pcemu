//! pcemu as a dual-export core library: `forge-libretro` (`retro_*`) and `forge-c` (`emuforge_*`).

use std::path::Path;

use forge_c::{Assets, Identity};
use pcemu_core::disc_id_data;
use pcemu_disc::{ForgeDisc, is_disc};

fn identify(path: &Path) -> Result<Identity, String> {
    if is_disc(path) {
        let mut disc = ForgeDisc(forge_disc::Disc::open_start(path)?);
        return Ok(Identity {
            id: forge_c::forge_app::files::game_id(&disc_id_data(&mut disc)),
            ..Identity::default()
        });
    }
    let raw = forge_c::forge_app::files::read_game(path, pcemu::EMULATOR.files)?;
    let data = pcemu_core::lab::cartridge_data(&raw);
    Ok(Identity {
        id: forge_c::forge_app::files::game_id(data),
        header_skip: raw.len() - data.len(),
        ..Identity::default()
    })
}

const ASSETS: Assets = Assets {
    system_id: "pcengine",
    system_name: "PC Engine / TurboGrafx-16",
    controller_svg: Some(include_str!("../../../assets/controller/pcemu-controller.svg")),
    controller_layout: Some(include_str!("../../../assets/controller/pcemu-layout.toml")),
    icon_png: Some(include_bytes!("../../../packaging/linux/pcemu.png")),
    license: "MPL-2.0",
    repository: "emuforge/pcemu",
    identify: Some(identify),
};

forge_libretro::export!(pcemu::CORE);
forge_c::export!(pcemu::CORE, ASSETS);
