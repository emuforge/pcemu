//! Front-end-agnostic CD-ROM disc interface and MSF/LBA utilities for PC Engine CD-ROM².

/// Bytes in a raw CD-ROM sector (Mode 1 or CD-DA audio).
pub const SECTOR: usize = 2352;
/// Standard CD-ROM lead-in offset (2 seconds = 150 sectors).
pub const LEAD_IN: u32 = 150;
/// Sectors per second (1× CD-ROM).
pub const SECTORS_PER_SECOND: u32 = 75;

/// Metadata for one track on a CD-ROM disc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiscTrack {
    /// Track number (`1..=99`).
    pub number: u8,
    /// `true` for CD-DA audio tracks, `false` for Mode 1 data tracks.
    pub audio: bool,
    /// First sector of index 0 pregap (or `start` when there is none).
    pub pause: u32,
    /// First sector of index 1 (LBA).
    pub start: u32,
    /// First sector after this track (exclusive LBA).
    pub end: u32,
}

/// Abstract CD-ROM image read by [`crate::Console`]; front ends wrap `forge-disc`.
pub trait Disc: Send {
    /// Returns all tracks in ascending track order.
    fn tracks(&self) -> Vec<DiscTrack>;
    /// Reads one raw 2352-byte sector at `sector` (LBA, 0-based after lead-in).
    fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool;
}

/// Converts a binary integer `0..=99` to 2-digit BCD.
#[inline(always)]
#[must_use]
pub const fn to_bcd(val: u8) -> u8 {
    ((val / 10) << 4) | (val % 10)
}

/// Converts a 2-digit BCD byte to binary (`0..=99`).
#[inline(always)]
#[must_use]
pub const fn from_bcd(bcd: u8) -> u8 {
    (bcd >> 4) * 10 + (bcd & 0x0F)
}

/// Converts a relative sector count (no 2-second lead-in) into BCD `(minute, second, frame)`.
#[must_use]
pub const fn sectors_to_bcd_msf(sectors: u32) -> (u8, u8, u8) {
    let f = (sectors % SECTORS_PER_SECOND) as u8;
    let secs = sectors / SECTORS_PER_SECOND;
    let s = (secs % 60) as u8;
    let m = (secs / 60) as u8;
    (to_bcd(m), to_bcd(s), to_bcd(f))
}

/// Converts a 0-based LBA (after 2-second lead-in) into BCD `(minute, second, frame)`.
#[must_use]
pub const fn lba_to_bcd_msf(lba: u32) -> (u8, u8, u8) {
    sectors_to_bcd_msf(lba + LEAD_IN)
}

/// Converts BCD `(minute, second, frame)` into a 0-based LBA (saturating at 0).
#[must_use]
pub const fn bcd_msf_to_lba(m: u8, s: u8, f: u8) -> u32 {
    let total = (from_bcd(m) as u32) * 60 * SECTORS_PER_SECOND
        + (from_bcd(s) as u32) * SECTORS_PER_SECOND
        + (from_bcd(f) as u32);
    total.saturating_sub(LEAD_IN)
}

/// Extracts the 2048-byte Mode 1 user payload from a raw 2352-byte CD-ROM sector.
#[inline(always)]
#[must_use]
pub fn sector_user_data(raw: &[u8; SECTOR]) -> &[u8] {
    &raw[16..2064]
}

/// Builds a canonical byte sequence identifying a PC Engine CD disc from its TOC and first
/// 16 sectors of its first data track (used for SHA-1 title IDs without reading the whole disc).
#[must_use]
pub fn disc_id_data(disc: &mut dyn Disc) -> Vec<u8> {
    let tracks = disc.tracks();
    let mut data = Vec::with_capacity(tracks.len() * 14 + 16 * 2048);
    for t in &tracks {
        data.extend([t.number, u8::from(t.audio)]);
        for pos in [t.pause, t.start, t.end] {
            data.extend(pos.to_be_bytes());
        }
    }
    let data_start = tracks.iter().find(|t| !t.audio).map_or(0, |t| t.start);
    let mut raw = [0u8; SECTOR];
    for i in 0..16u32 {
        if disc.read(data_start + i, &mut raw) {
            data.extend_from_slice(sector_user_data(&raw));
        }
    }
    data
}
