//! Adapts [`forge_disc::Disc`] to [`pcemu_core::Disc`] for pcemu's apps and lab.
#![forbid(unsafe_code)]

use std::path::Path;

use forge_disc::TrackKind;
use pcemu_core::{DiscTrack, SECTOR};

/// Wraps a [`forge_disc::Disc`] for [`pcemu_core::Console`].
pub struct ForgeDisc(pub forge_disc::Disc);

impl pcemu_core::Disc for ForgeDisc {
    fn tracks(&self) -> Vec<DiscTrack> {
        self.0
            .tracks()
            .iter()
            .map(|t| DiscTrack {
                number: t.number,
                audio: t.kind == TrackKind::Audio,
                pause: t.pause,
                start: t.start,
                end: t.end,
            })
            .collect()
    }

    fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
        self.0.read(sector, bytes).is_ok()
    }
}

/// Returns whether `path` is a CD-ROM image (`.cue`, `.chd`, or a `.zip` containing one).
#[must_use]
pub fn is_disc(path: &Path) -> bool {
    let ext = path.extension().unwrap_or_default();
    ["cue", "chd"].iter().any(|k| ext.eq_ignore_ascii_case(k)) || forge_disc::Disc::is_in_zip(path)
}
