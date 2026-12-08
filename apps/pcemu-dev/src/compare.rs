//! Boundary comparison against a developer's own NEC Super System Card 3.0 dump using
//! `forge-firmware` (`guides/firmware.md`).
//!
//! Compiled only when `--features firmware` is passed to `pcemu-dev`. Never enabled in default,
//! app, lab, or published builds.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use forge_firmware::{Call, Memory, Options, Register, Watched};
use pcemu_core::{Console, Disc, DiscTrack, Input, Settings};
use pcemu_disc::ForgeDisc;

/// Cloneable read-only disc wrapper so `forge-firmware` can clone consoles at each call boundary.
#[derive(Clone)]
pub struct SharedDisc(Arc<Mutex<ForgeDisc>>);

impl SharedDisc {
    pub fn new(disc: ForgeDisc) -> Self {
        Self(Arc::new(Mutex::new(disc)))
    }
}

impl Disc for SharedDisc {
    fn tracks(&self) -> Vec<DiscTrack> {
        self.0.lock().expect("disc lock").tracks()
    }

    fn read(&mut self, lba: u32, buf: &mut [u8; 2352]) -> bool {
        self.0.lock().expect("disc lock").read(lba, buf)
    }
}

/// A `Console` paired with a cloneable handle to its disc, implementing [`Watched`].
pub struct WatchedConsole {
    console: Console,
    disc: SharedDisc,
}

impl WatchedConsole {
    pub fn new(disc: SharedDisc, firmware_rom: &[u8], settings: Settings) -> Result<Self, String> {
        let mut console =
            Console::load_disc_with_firmware(Box::new(disc.clone()), firmware_rom, settings)?;
        console.set_headless(true);
        Ok(Self { console, disc })
    }
}

impl Clone for WatchedConsole {
    fn clone(&self) -> Self {
        Self {
            console: self.console.clone_with_disc(Some(Box::new(self.disc.clone()))),
            disc: self.disc.clone(),
        }
    }
}

impl Watched for WatchedConsole {
    fn begin_frame(&mut self, input: u32) -> u64 {
        let inp = Input { pads: [input as u16, 0, 0, 0, 0] };
        self.console.begin_step_frame(inp)
    }

    fn end_frame(&mut self) {
        self.console.end_step_frame();
    }

    fn step(&mut self) -> bool {
        self.console.step_instruction()
    }

    fn cycles(&self) -> u64 {
        self.console.total_master_cycles()
    }

    fn frame_cycles(&self) -> u64 {
        self.console.frame_master_cycles()
    }

    fn pc(&self) -> u32 {
        u32::from(self.console.cpu().pc)
    }

    fn sp(&self) -> u32 {
        0x2100 | u32::from(self.console.cpu().s)
    }

    fn in_firmware(&self, address: u32) -> bool {
        let phys = self.console.cpu().map_addr(address as u16);
        (phys >> 13) < 0x20
    }

    fn entered(&self, from: u32) -> Option<Call> {
        let entry = self.pc();
        // Public System Card API jump table lives at $E000..=$E0E3 (bank $00 mapped in MPR7).
        if (0xE000..=0xE0E3).contains(&entry) && self.in_firmware(entry) && from < 0xE000 {
            let back = 0x2100 | u32::from(self.console.cpu().s.wrapping_add(2));
            Some(Call { entry, from, back })
        } else {
            None
        }
    }

    fn registers(&self) -> Vec<Register> {
        let c = self.console.cpu();
        vec![
            Register { name: "A", value: u64::from(c.a), bytes: 1, compared: 0xFF },
            Register { name: "X", value: u64::from(c.x), bytes: 1, compared: 0xFF },
            Register { name: "Y", value: u64::from(c.y), bytes: 1, compared: 0xFF },
            Register { name: "S", value: u64::from(c.s), bytes: 1, compared: 0xFF },
            Register { name: "P", value: u64::from(c.p), bytes: 1, compared: 0xC3 }, // NVZC
            Register { name: "MPR2", value: u64::from(c.mpr[2]), bytes: 1, compared: 0xFF },
            Register { name: "MPR3", value: u64::from(c.mpr[3]), bytes: 1, compared: 0xFF },
            Register { name: "MPR4", value: u64::from(c.mpr[4]), bytes: 1, compared: 0xFF },
            Register { name: "MPR5", value: u64::from(c.mpr[5]), bytes: 1, compared: 0xFF },
            Register { name: "MPR6", value: u64::from(c.mpr[6]), bytes: 1, compared: 0xFF },
        ]
    }

    fn take_registers(&mut self, from: &Self) {
        let s = from.console.cpu();
        let d = self.console.cpu_mut();
        d.a = s.a;
        d.x = s.x;
        d.y = s.y;
        d.s = s.s;
        d.p = s.p;
        d.mpr = s.mpr;
    }

    fn memories(&self) -> Vec<Memory<'_>> {
        vec![
            Memory {
                name: "ram",
                base: 0x2000,
                bytes: Cow::Borrowed(self.console.ram()),
                stack: true,
                followed: true,
            },
            Memory {
                name: "cdram",
                base: 0x0000,
                bytes: Cow::Borrowed(self.console.cd_ram()),
                stack: false,
                followed: true,
            },
            Memory {
                name: "scdram",
                base: 0x0000,
                bytes: Cow::Borrowed(self.console.super_cd_ram()),
                stack: false,
                followed: true,
            },
            Memory {
                name: "vram",
                base: 0x0000,
                bytes: Cow::Owned(self.console.vram_bytes()),
                stack: false,
                followed: false,
            },
        ]
    }

    fn take_memory(&mut self, name: &str, from: &Self) {
        match name {
            "ram" => self.console.ram_mut().copy_from_slice(from.console.ram()),
            "cdram" => self.console.cd_ram_mut().copy_from_slice(from.console.cd_ram()),
            "scdram" => {
                self.console.super_cd_ram_mut().copy_from_slice(from.console.super_cd_ram())
            }
            _ => {}
        }
    }

    fn note_reads(&mut self) {
        self.console.note_firmware_reads();
    }

    fn take_reads(&mut self) -> Vec<u32> {
        self.console.take_firmware_reads()
    }

    fn firmware_byte(&self, address: u32) -> u8 {
        self.console.firmware_byte(address)
    }

    fn use_ours(&mut self) {
        self.console.use_builtin_bios();
    }
}

/// Runs `forge_firmware::compare` for `frames` frames and prints the summary report.
#[allow(clippy::too_many_arguments)]
pub fn run(
    disc: ForgeDisc,
    firmware_rom: &[u8],
    settings: Settings,
    holds: &[(usize, usize, Input)],
    frames: usize,
    detail: usize,
    only: Option<u32>,
    watch: Option<u32>,
) -> Result<(), String> {
    let mut machine = WatchedConsole::new(SharedDisc::new(disc), firmware_rom, settings)?;
    let opts = Options {
        frames,
        detail,
        only,
        watch: watch.map(|a| ("ram".into(), a)),
        budget: 120,
        follow: 30,
        followed: 2,
        digits: 4,
        ..Options::default()
    };
    let report = forge_firmware::compare(
        &mut machine,
        &|frame| {
            let f = frame.saturating_sub(1);
            let mut pad = 0u16;
            for &(from, to, inp) in holds {
                if f >= from && f <= to {
                    pad |= inp.pads[0];
                }
            }
            u32::from(pad)
        },
        &opts,
    );
    print!("{}", report.text());
    Ok(())
}
