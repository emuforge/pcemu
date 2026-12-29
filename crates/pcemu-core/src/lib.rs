//! Pure-Rust PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM² emulator core.
//!
//! Written from scratch under MPL-2.0 using public hardware documentation, test suites, and
//! boundary observations. Exposes a deterministic, front-end-agnostic [`Console`] built on
//! [`pce_huc6280`], [`vdc::Vdc`], [`vce::Vce`], [`vpc::Vpc`], [`psg::Psg`], and
//! [`hucard::HuCard`].
#![forbid(unsafe_code)]

pub mod adpcm;
pub mod arcade;
pub mod cdrom;
pub mod console;
pub mod disc;
pub mod font;
pub mod grp_bios;
pub mod hucard;
pub mod input;
pub mod psg;
pub mod psg_driver;
pub mod syscard;
pub mod vce;
pub mod vdc;
pub mod vpc;

pub use adpcm::Adpcm;
pub use arcade::ArcadeCard;
pub use cdrom::{CdRom, CddaMode, ScsiPhase};
pub use console::{Console, Settings, System};
pub use disc::{Disc, DiscTrack, SECTOR, disc_id_data};
pub use hucard::{Bram, HuCard, Mapper, strip_header};
pub use input::{Input, Joypad, Region, button};
pub use psg::{MASTER_CLOCK_HZ, Psg, SAMPLE_RATE};
pub use vce::{DotClock, MASTER_PER_SCANLINE, Vce};
pub use vdc::Vdc;
pub use vpc::Vpc;

/// Helpers used by `pcemu-lab` and `pcemu-dev` for identifying games.
pub mod lab {
    use crate::hucard::strip_header;

    /// Returns the headerless ROM bytes hashed by `forge_app::files::game_id` for HuCards.
    #[must_use]
    pub fn cartridge_data(raw: &[u8]) -> &[u8] {
        strip_header(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a minimal 8 KB HuCard ROM that configures MPR0=$FF, MPR1=$F8, enables high speed,
    /// sets VCE color 0 and color 1, enables BG display, fills a solid tile in VRAM, and loops.
    fn minimal_test_hucard() -> Vec<u8> {
        let mut rom = vec![0xEA; 0x2000]; // NOP fill
        // Reset vector at $1FFE -> $E000
        rom[0x1FFE..0x2000].copy_from_slice(&0xE000u16.to_le_bytes());

        #[rustfmt::skip]
        let prog: &[u8] = &[
            0x78,                   // SEI
            0xD4,                   // CSH (7.16 MHz)
            0xA9, 0xFF, 0x53, 0x01, // LDA #$FF; TAM #$01 (MPR0 = I/O)
            0xA9, 0xF8, 0x53, 0x02, // LDA #$F8; TAM #$02 (MPR1 = RAM)
            0xA2, 0xFF, 0x9A,       // LDX #$FF; TXS
            // Set VCE backdrop color (entry 256) to bright green (GRB333 = 0x1C0)
            0xA9, 0x00, 0x8D, 0x02, 0x04, // STA $0402 (CTA lo = 0)
            0xA9, 0x01, 0x8D, 0x03, 0x04, // STA $0403 (CTA hi = 1 -> index 256)
            0xA9, 0xC0, 0x8D, 0x04, 0x04, // STA $0404 (data lo = $C0)
            0xA9, 0x01, 0x8D, 0x05, 0x04, // STA $0405 (data hi = $01 -> G=7,R=0,B=0)
            // Write RAM marker $42 to $2000
            0xA9, 0x42, 0x85, 0x00,       // LDA #$42; STA $00
            // Loop forever
            0x80, 0xFE,                   // BRA -2
        ];
        rom[..prog.len()].copy_from_slice(prog);
        rom
    }

    #[test]
    fn minimal_hucard_runs_renders_backdrop_and_roundtrips_savestate() {
        let rom = minimal_test_hucard();
        let mut console = Console::load_hucard(&rom, Settings::default()).unwrap();
        console.run_frame(Input::default());

        assert_eq!(console.ram()[0], 0x42);
        assert_eq!(console.width(), 256);
        assert_eq!(console.height(), 240);
        // Backdrop should be pure green [0, 255, 0, 255].
        assert_eq!(&console.picture_rgba()[0..4], &[0, 255, 0, 255]);
        assert!(!console.audio().is_empty());

        let state = console.save_state();
        console.run_frame(Input::default());
        let pic_after = console.picture_rgba().to_vec();

        console.load_state(&state).unwrap();
        console.run_frame(Input::default());
        assert_eq!(console.picture_rgba(), pic_after.as_slice());
    }

    #[test]
    fn copier_header_is_stripped_and_384k_mirroring_maps_upper_half() {
        let mut rom = vec![0u8; 0x06_0000 + 512];
        rom[512] = 0x12;
        rom[512 + 0x04_0000] = 0xAB;
        let card = HuCard::load(&rom).unwrap();
        assert_eq!(card.mapper, Mapper::Rom384K);
        assert_eq!(card.read(0x00_0000), 0x12);
        assert_eq!(card.read(0x04_0000), 0x12);
        assert_eq!(card.read(0x08_0000), 0xAB);
        assert_eq!(card.read(0x0A_0000), 0xAB);
        assert_eq!(card.read(0x0C_0000), 0xAB);
        assert_eq!(card.read(0x0E_0000), 0xAB);
    }

    #[test]
    fn us_bit_swapped_hucard_is_automatically_unswapped() {
        let raw = minimal_test_hucard();
        let swapped: Vec<u8> = raw.iter().map(|b| b.reverse_bits()).collect();
        let card = HuCard::load(&swapped).unwrap();
        assert!(card.bit_swapped);
        assert_eq!(card.rom, raw);
    }

    #[test]
    fn sf2_mapper_switches_upper_512k_bank() {
        let mut rom = vec![0u8; 0x28_0000]; // 2.5 MB
        rom[0x00_0000] = 0x10;
        rom[0x08_0000] = 0x20;
        rom[0x10_0000] = 0x30;
        rom[0x18_0000] = 0x40;
        rom[0x20_0000] = 0x50;
        let mut card = HuCard::load(&rom).unwrap();
        assert_eq!(card.mapper, Mapper::Sf2);
        assert_eq!(card.read(0x00_0000), 0x10);
        assert_eq!(card.read(0x08_0000), 0x20);
        card.write(0x00_1FF1, 0);
        assert_eq!(card.read(0x08_0000), 0x30);
        card.write(0x00_1FF2, 0);
        assert_eq!(card.read(0x08_0000), 0x40);
        card.write(0x00_1FF3, 0);
        assert_eq!(card.read(0x08_0000), 0x50);
    }

    #[test]
    fn writing_vdc_high_byte_preserves_register_low_byte() {
        let mut vdc = Vdc::new();
        // Set CR ($05) low byte to $CC (BB|SB|VD_IRQ|RCR_IRQ), high byte to $00.
        vdc.write(0, 0x05);
        vdc.write(2, 0xCC);
        vdc.write(3, 0x00);
        assert_eq!(vdc.regs[0x05], 0x00CC);

        // Write $00 to MAWR ($00) low byte, clobbering any shared write_latch.
        vdc.write(0, 0x00);
        vdc.write(2, 0x00);

        // Update only CR ($05) high byte to $10 (VRAM increment +64): low byte $CC must stay intact.
        vdc.write(0, 0x05);
        vdc.write(3, 0x10);
        assert_eq!(vdc.regs[0x05], 0x10CC);
    }

    #[test]
    fn disabled_vdc_irqs_do_not_latch_status_bits() {
        let mut vdc = Vdc::new();
        // Enable VD_IRQ only (bit 3); keep RCR_IRQ disabled (bit 2 = 0) with RCR = 0x40.
        vdc.write(0, 0x05);
        vdc.write(2, 0x08);
        vdc.write(3, 0x00);
        vdc.write(0, 0x06);
        vdc.write(2, 0x40);
        vdc.write(3, 0x00);
        vdc.start_frame();

        let mut line = [vdc::VdcPixel::default(); 256];
        for scanline in 0..262u16 {
            vdc.step_scanline(scanline, 262, &mut line, 256);
        }
        // Only VD (0x20) should be latched, never RR (0x04).
        let st = vdc.read(0);
        assert_eq!(st & vdc::status::RR, 0);
        assert_eq!(st & vdc::status::VD, vdc::status::VD);
    }

    #[test]
    fn arcade_card_ports_auto_increment_and_shift_register_work() {
        let mut ac = ArcadeCard::new(true);
        assert_eq!(ac.read_io(0x1AFE), 0x10);
        assert_eq!(ac.read_io(0x1AFF), 0x51);

        // Configure port 0: base=0x001000, inc=1, auto-inc base (bit 0 | bit 4 = 0x11).
        ac.write_io(0x1A02, 0x00);
        ac.write_io(0x1A03, 0x10);
        ac.write_io(0x1A04, 0x00);
        ac.write_io(0x1A07, 0x01);
        ac.write_io(0x1A08, 0x00);
        ac.write_io(0x1A09, 0x11);

        ac.write_port_data(0, 0xDE);
        ac.write_port_data(0, 0xAD);
        ac.write_io(0x1A02, 0x00);
        assert_eq!(ac.read_port_data(0), 0xDE);
        assert_eq!(ac.read_port_data(0), 0xAD);

        // 32-bit shift register: load 0x0000_0001, shift left by 4 -> 0x0000_0010.
        ac.write_io(0x1AE0, 0x01);
        ac.write_io(0x1AE1, 0x00);
        ac.write_io(0x1AE2, 0x00);
        ac.write_io(0x1AE3, 0x00);
        ac.write_io(0x1AE4, 0x04);
        assert_eq!(ac.read_io(0x1AE0), 0x10);
    }

    #[test]
    fn syscard_boots_mock_cd_ipl_without_external_bios() {
        struct MockDisc {
            ipl_code: Vec<u8>,
        }
        impl Disc for MockDisc {
            fn tracks(&self) -> Vec<DiscTrack> {
                vec![DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 16 }]
            }
            fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
                bytes.fill(0);
                let user = &mut bytes[16..2064];
                if sector == 1 {
                    // IPL header: offset=2, count=1, load=$4000, entry=$4000, MPR2..6=$02..$06
                    user[0..13].copy_from_slice(&[
                        0x00, 0x00, 0x02, 0x01, 0x00, 0x40, 0x00, 0x40, 0x02, 0x03, 0x04, 0x05,
                        0x06,
                    ]);
                    user[0x20..0x37].copy_from_slice(b"PC Engine CD-ROM SYSTEM");
                } else if sector == 2 {
                    let n = self.ipl_code.len().min(2048);
                    user[..n].copy_from_slice(&self.ipl_code[..n]);
                }
                true
            }
        }

        // IPL program calls EX_GETVER ($E05A), stores X (3) to $2010 and Y (0) to $2011, loops.
        #[rustfmt::skip]
        let ipl: Vec<u8> = vec![
            0x20, 0x5A, 0xE0, // JSR EX_GETVER
            0x86, 0x10,       // STX $10
            0x84, 0x11,       // STY $11
            0x80, 0xFE,       // BRA -2
        ];
        let disc = Box::new(MockDisc { ipl_code: ipl });
        let mut console = Console::load_disc(disc, Settings::default()).unwrap();
        console.run_frame(Input::default());
        assert_eq!(console.ram()[0x10], 3);
        assert_eq!(console.ram()[0x11], 0);

        // Verify CD savestate roundtrip determinism too.
        let st = console.save_state();
        console.run_frame(Input::default());
        let h1 = console.ram().to_vec();
        console.load_state(&st).unwrap();
        console.run_frame(Input::default());
        assert_eq!(console.ram(), h1.as_slice());
    }

    #[test]
    fn syscard_ex_memopen_fff5_ex_vsync_and_vblank_color_cmd_work() {
        struct MockDisc {
            ipl_code: Vec<u8>,
        }
        impl Disc for MockDisc {
            fn tracks(&self) -> Vec<DiscTrack> {
                vec![DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 16 }]
            }
            fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
                bytes.fill(0);
                let user = &mut bytes[16..2064];
                if sector == 1 {
                    user[0..13].copy_from_slice(&[
                        0x00, 0x00, 0x02, 0x01, 0x00, 0x40, 0x00, 0x40, 0x00, 0x01, 0x02, 0x03,
                        0x04,
                    ]);
                    user[0x20..0x37].copy_from_slice(b"PC Engine CD-ROM SYSTEM");
                } else if sector == 2 {
                    let n = self.ipl_code.len().min(2048);
                    user[..n].copy_from_slice(&self.ipl_code[..n]);
                }
                true
            }
        }

        // IPL tests:
        // 1. Reads $FFF4 ($68) and $FFF5 ($80) -> stores in $2025 and $2020
        // 2. Sets Y=$5A and calls EX_MEMOPEN ($E0DE) -> stores A ($68), X ($03), Y ($5A preserved)
        // 3. Queues VBlank palette upload ($221F = 2) and waits on EX_VSYNC ($E07B)
        // 4. Calls EX_COLORCMD ($E0E4) directly and checks A=0, C=1, $221F=0
        // 5. Disables VD_IRQ via EX_IRQOFF ($E087) and calls EX_VSYNC ($E07B) — re-enables VD_IRQ
        #[rustfmt::skip]
        let ipl: Vec<u8> = vec![
            0xAD, 0xF5, 0xFF,       // LDA $FFF5 ($80)
            0x85, 0x20,             // STA $20
            0xAD, 0xF4, 0xFF,       // LDA $FFF4 ($68)
            0x85, 0x25,             // STA $25
            0xA0, 0x5A,             // LDY #$5A
            0x20, 0xDE, 0xE0,       // JSR EX_MEMOPEN (A=$68, X=$03, Y=$5A, C=0)
            0x85, 0x21,             // STA $21 ($68)
            0x86, 0x22,             // STX $22 ($03)
            0x84, 0x23,             // STY $23 ($5A)
            // Write white ($01FF) to $2400/$2401
            0xA9, 0xFF, 0x8D, 0x00, 0x24,
            0xA9, 0x01, 0x8D, 0x01, 0x24,
            // Queue color_cmd = 2 at $221F, bgc_ptr = $2400, bgc_len = 1
            0xA9, 0x00, 0x8D, 0x20, 0x22,
            0xA9, 0x24, 0x8D, 0x21, 0x22,
            0xA9, 0x01, 0x8D, 0x22, 0x22,
            0xA9, 0x00, 0x8D, 0x25, 0x22,
            0xA9, 0x02, 0x8D, 0x1F, 0x22,
            // Wait for VBlank (uploads VCE palette and clears $221F)
            0x20, 0x7B, 0xE0,       // JSR EX_VSYNC
            // Direct EX_COLORCMD ($E0E4)
            0xA9, 0x02, 0x8D, 0x1F, 0x22,
            0x38,                   // SEC (verify EX_COLORCMD clears Carry)
            0x20, 0xE4, 0xE0,       // JSR EX_COLORCMD -> A=0, C=0
            0x08, 0x68,             // PHP; PLA (capture flags)
            0x85, 0x26,             // STA $26
            // Disable VD_IRQ and call EX_VSYNC again (must re-enable VD_IRQ and return)
            0x20, 0x87, 0xE0,       // JSR EX_IRQOFF
            0x20, 0x7B, 0xE0,       // JSR EX_VSYNC
            0xA9, 0x42, 0x85, 0x24, // LDA #$42; STA $24
            0x80, 0xFE,             // BRA -2
        ];
        let disc = Box::new(MockDisc { ipl_code: ipl });
        let mut console = Console::load_disc(disc, Settings::default()).unwrap();
        for _ in 0..4 {
            console.run_frame(Input::default());
        }
        assert_eq!(console.ram()[0x20], 0x80);
        assert_eq!(console.ram()[0x25], 0x68);
        assert_eq!(console.ram()[0x21], 0x68);
        assert_eq!(console.ram()[0x22], 0x03);
        assert_eq!(console.ram()[0x23], 0x5A);
        assert_eq!(console.ram()[0x24], 0x42);
        assert_eq!(console.ram()[0x26] & 0x01, 0); // Carry cleared by EX_COLORCMD
        assert_eq!(console.ram()[0x021F], 0x00); // cleared by EX_COLORCMD / VBlank
    }

    #[test]
    fn syscard_irq_m_dispatches_vsync_hsync_and_ipl_splash_loads() {
        struct SplashDisc {
            ipl_code: Vec<u8>,
        }
        impl Disc for SplashDisc {
            fn tracks(&self) -> Vec<DiscTrack> {
                vec![DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 16 }]
            }
            fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
                bytes.fill(0);
                let user = &mut bytes[16..2064];
                match sector {
                    1 => {
                        // IPL at LBA 2 (1 sector -> $4000); splash flags $01 at LBA 4, 1 tile sector -> VRAM $1000
                        user[0..20].copy_from_slice(&[
                            0x00, 0x00, 0x02, 0x01, 0x00, 0x40, 0x00, 0x40, 0x00, 0x01, 0x02, 0x03,
                            0x04, 0x01, 0x00, 0x00, 0x04, 0x01, 0x00, 0x10,
                        ]);
                        user[0x20..0x37].copy_from_slice(b"PC Engine CD-ROM SYSTEM");
                    }
                    2 => {
                        let n = self.ipl_code.len().min(2048);
                        user[..n].copy_from_slice(&self.ipl_code[..n]);
                    }
                    4 => {
                        // Splash palette: color 0 = $01FF, color 1 = $0038
                        user[0..4].copy_from_slice(&[0xFF, 0x01, 0x38, 0x00]);
                    }
                    5 => {
                        // Splash BAT: tile $0100 (VRAM $1000)
                        user[0..2].copy_from_slice(&[0x00, 0x01]);
                    }
                    6 => {
                        // Splash tile data: solid color 1 on plane 0
                        user[0..16].fill(0xFF);
                    }
                    _ => {}
                }
                true
            }
        }

        // Code at $4000 installs VSync handler at $4040 and HSync handler at $4044,
        // sets RCR=$67 via EX_SETRCR, enables RCR via EX_RCRON, enables $20F5=$50 (bit 4 + bit 6),
        // also installs soft-reset vector (A=6) at $4050, and loops.
        let mut ipl = vec![0xEAu8; 0x60];
        #[rustfmt::skip]
        let main_code: &[u8] = &[
            0xA9, 0x04, 0xA2, 0x40, 0xA0, 0x40, 0x20, 0x5D, 0xE0, // EX_SETVEC(4, $4040) VSync
            0xA9, 0x05, 0xA2, 0x44, 0xA0, 0x40, 0x20, 0x5D, 0xE0, // EX_SETVEC(5, $4044) HSync
            0xA9, 0x06, 0xA2, 0x50, 0xA0, 0x40, 0x20, 0x5D, 0xE0, // EX_SETVEC(6, $4050) SoftReset
            0xA9, 0x67, 0xA2, 0x00, 0x20, 0xA8, 0xE0,             // EX_SETRCR($0067)
            0x20, 0x7E, 0xE0,                                     // EX_RCRON
            0xA9, 0x50, 0x85, 0xF5,                               // LDA #$50; STA $20F5 (VSync|HSync)
            0x58,                                                 // CLI
            0x80, 0xFE,                                           // BRA -2
        ];
        ipl[..main_code.len()].copy_from_slice(main_code);
        // $4040: INC $2030; RTS (VSync counter)
        ipl[0x40..0x44].copy_from_slice(&[0xEE, 0x30, 0x20, 0x60]);
        // $4044: INC $2031; RTS (HSync counter)
        ipl[0x44..0x48].copy_from_slice(&[0xEE, 0x31, 0x20, 0x60]);

        let disc = Box::new(SplashDisc { ipl_code: ipl });
        let mut console = Console::load_disc(disc, Settings::default()).unwrap();
        for _ in 0..3 {
            console.run_frame(Input::default());
        }
        // Verify IPL splash palette was copied to $3800..$3804 during boot_disc().
        assert_eq!(&console.ram()[0x1800..0x1804], &[0xFF, 0x01, 0x38, 0x00]);
        assert!(console.ram()[0x30] >= 2, "VSync ($20F5 bit 4) must fire");
        assert!(console.ram()[0x31] >= 2, "HSync ($20F5 bit 6) must fire");
        assert_eq!(console.ram()[0x0284], 0x50);
        assert_eq!(console.ram()[0x0285], 0x40);
    }

    #[test]
    fn syscard_bram_hubm_filesystem_and_font_scrmod_psg_work() {
        struct MockDisc {
            ipl_code: Vec<u8>,
        }
        impl Disc for MockDisc {
            fn tracks(&self) -> Vec<DiscTrack> {
                vec![DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 16 }]
            }
            fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
                bytes.fill(0);
                let user = &mut bytes[16..2064];
                if sector == 1 {
                    user[0..13].copy_from_slice(&[
                        0x00, 0x00, 0x02, 0x01, 0x00, 0x40, 0x00, 0x40, 0x00, 0x01, 0x02, 0x03,
                        0x04,
                    ]);
                    user[0x20..0x37].copy_from_slice(b"PC Engine CD-ROM SYSTEM");
                } else if sector == 2 {
                    let n = self.ipl_code.len().min(2048);
                    user[..n].copy_from_slice(&self.ipl_code[..n]);
                }
                true
            }
        }

        let mut ipl = vec![0xEAu8; 0x140];
        // Names at $4100 ("SAVE1       ") and $4110 ("SAVE2       "), payloads at $4120 and $4124.
        ipl[0x100..0x10C].copy_from_slice(b"SAVE1       ");
        ipl[0x110..0x11C].copy_from_slice(b"SAVE2       ");
        ipl[0x120..0x124].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        ipl[0x124..0x128].copy_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);

        #[rustfmt::skip]
        let code: &[u8] = &[
            // 1. BM_FORMAT ($E048) + BM_FREE ($E04B) -> store _cx to $2040..$2041
            0x20, 0x48, 0xE0,                   // JSR BM_FORMAT
            0x20, 0x4B, 0xE0,                   // JSR BM_FREE
            0xA5, 0xFC, 0x85, 0x40,             // LDA _cl; STA $40
            0xA5, 0xFD, 0x85, 0x41,             // LDA _ch; STA $41
            // 2. BM_WRITE SAVE1 (4 bytes from $4120)
            0xA9, 0x20, 0x85, 0xFA, 0xA9, 0x41, 0x85, 0xFB, // _bx = $4120
            0xA9, 0x00, 0x85, 0xF8, 0xA9, 0x41, 0x85, 0xF9, // _ax = $4100 (name)
            0xA9, 0x04, 0x85, 0xFC, 0xA9, 0x00, 0x85, 0xFD, // _cx = 4
            0x20, 0x51, 0xE0,                               // JSR BM_WRITE
            0x85, 0x42,                                     // STA $42 (expect 0)
            // 3. BM_WRITE SAVE2 (4 bytes from $4124)
            0xA9, 0x24, 0x85, 0xFA, 0xA9, 0x41, 0x85, 0xFB,
            0xA9, 0x10, 0x85, 0xF8, 0xA9, 0x41, 0x85, 0xF9,
            0xA9, 0x04, 0x85, 0xFC, 0xA9, 0x00, 0x85, 0xFD,
            0x20, 0x51, 0xE0,
            0x85, 0x43,                                     // STA $43 (expect 0)
            // 4. BM_FILES index 2 -> $2500, and index 3 (past end)
            0xA9, 0x02, 0x85, 0xF8,
            0xA9, 0x00, 0x85, 0xFA, 0xA9, 0x25, 0x85, 0xFB,
            0x20, 0x57, 0xE0,
            0x85, 0x44,                                     // STA $44 (expect 0)
            0xA5, 0xF8, 0x85, 0x45,                         // _al -> $45 (total = 2)
            0xA9, 0x03, 0x85, 0xF8,
            0x20, 0x57, 0xE0,
            0x85, 0x46,                                     // STA $46 (expect 1 = past end)
            // 5. BM_DELETE SAVE1, then BM_READ SAVE2 -> $2520
            0xA9, 0x00, 0x85, 0xF8, 0xA9, 0x41, 0x85, 0xF9,
            0x20, 0x54, 0xE0,
            0x85, 0x47,                                     // STA $47 (expect 0)
            0xA9, 0x20, 0x85, 0xFA, 0xA9, 0x25, 0x85, 0xFB, // _bx = $2520
            0xA9, 0x10, 0x85, 0xF8, 0xA9, 0x41, 0x85, 0xF9, // _ax = $4110 (SAVE2)
            0xA9, 0x04, 0x85, 0xFC, 0xA9, 0x00, 0x85, 0xFD, // _cx = 4
            0x20, 0x4E, 0xE0,
            0x85, 0x48,                                     // STA $48 (expect 0)
            // 6. EX_GETFNT ($E060) for 'A' ($0041) 16x16 -> $2540
            0xA9, 0x41, 0x85, 0xF8, 0xA9, 0x00, 0x85, 0xF9,
            0xA9, 0x40, 0x85, 0xFA, 0xA9, 0x25, 0x85, 0xFB,
            0xA9, 0x00, 0x85, 0xFF,
            0x20, 0x60, 0xE0,
            0x84, 0x49,                                     // STY $49 (expect 32)
            // 7. EX_SCRMOD valid (Y=$1C) then invalid (Y=$20) must preserve $2246=$1C
            0xA9, 0x00, 0xA2, 0x20, 0xA0, 0x1C, 0x20, 0x6F, 0xE0,
            0xA9, 0x00, 0xA2, 0x20, 0xA0, 0x20, 0x20, 0x6F, 0xE0,
            0x85, 0x4A,                                     // STA $4A (expect 1 = rejected)
            // 8. PSG_BIOS PSG_BANK (fn=3, _al=$12, _ah=$34) and PSG_MSTAT (fn=$0C)
            0xA9, 0x12, 0x85, 0xF8, 0xA9, 0x34, 0x85, 0xF9,
            0xA9, 0x03, 0x85, 0xFF, 0x20, 0xD8, 0xE0,
            0xA9, 0x0C, 0x85, 0xFF, 0x20, 0xD8, 0xE0,
            0x85, 0x4B,                                     // STA $4B (expect 0)
            0xA9, 0x77, 0x85, 0x4C,                         // done marker
            0x80, 0xFE,
        ];
        ipl[..code.len()].copy_from_slice(code);

        let disc = Box::new(MockDisc { ipl_code: ipl });
        let mut console = Console::load_disc(disc, Settings::default()).unwrap();
        console.run_frame(Input::default());

        assert_eq!(console.ram()[0x4C], 0x77);
        assert_eq!(u16::from_le_bytes([console.ram()[0x40], console.ram()[0x41]]), 0x07DE);
        assert_eq!(console.ram()[0x42], 0);
        assert_eq!(console.ram()[0x43], 0);
        assert_eq!(console.ram()[0x44], 0);
        assert_eq!(console.ram()[0x45], 2);
        assert_eq!(console.ram()[0x46], 1);
        assert_eq!(console.ram()[0x47], 0);
        assert_eq!(console.ram()[0x48], 0);
        assert_eq!(&console.ram()[0x0500..0x050C], b"SAVE2       ");
        assert_eq!(&console.ram()[0x0520..0x0524], &[0xAA, 0xBB, 0xCC, 0xDD]);
        assert_eq!(console.ram()[0x49], 32);
        assert!(console.ram()[0x0540..0x0560].iter().any(|&b| b != 0));
        assert_eq!(console.ram()[0x4A], 1);
        assert_eq!(console.ram()[0x0246], 0x1E);
        assert_eq!(console.ram()[0x02EB], 0x12);
        assert_eq!(console.ram()[0x02EC], 0x34);
        assert_eq!(console.ram()[0x4B], 0);
    }

    #[test]
    fn supergrafx_vpc_composites_dual_vdc_layers_and_routes_st_instructions() {
        let mut vpc = vpc::Vpc::new();
        // Window 1 covers x < 100 (stored as 100 + 64 = 164), Window 2 off.
        vpc.write(2, 164);
        vpc.write(3, 0);
        vpc.write(4, 0);
        vpc.write(5, 0);
        // Inside Window 1 only (nibble 1, bits 7..4 of reg 0): en1+en2, prio 0 (0x30).
        // Outside both windows (nibble 3, bits 7..4 of reg 1): en2 only (0x20).
        vpc.write(0, 0x30);
        vpc.write(1, 0x20);

        let p1 = vdc::VdcPixel { index: 11, opaque: true, is_sprite: false };
        let p2 = vdc::VdcPixel { index: 22, opaque: true, is_sprite: false };
        // Inside Window 1 (x = 10): VDC1 wins over VDC2.
        assert_eq!(vpc.mix_pixel(10, p1, p2), 11);
        // Outside Window 1 (x = 120): only VDC2 BG is enabled.
        assert_eq!(vpc.mix_pixel(120, p1, p2), 22);

        // ST0/1/2 routing bit via VPC register 6 ($000E):
        assert!(!vpc.st_vdc2);
        vpc.write(6, 0x01);
        assert!(vpc.st_vdc2);
        vpc.write(6, 0x00);
        assert!(!vpc.st_vdc2);
    }

    #[test]
    fn vdc_bg_edge_tile_peeling_matches_bit_by_bit_reference_for_all_scroll_and_widths() {
        let mut vdc = vdc::Vdc::new();
        vdc.regs[0x05] = vdc::cr::BB;
        // 32x32 map, place distinct 4bpp patterns in tiles 1..=16 (tile 0 stays all-zero).
        vdc.regs[0x09] = 0x0000;
        for tile in 1u16..=16 {
            let pat = usize::from(tile) << 4;
            for row in 0..8usize {
                vdc.vram[pat + row] = tile.wrapping_mul(0x1357) ^ (row as u16 * 0x2468);
                vdc.vram[pat + 8 + row] = tile.wrapping_mul(0x369C) ^ (row as u16 * 0x1111);
            }
        }
        for (tx, slot) in vdc.vram.iter_mut().enumerate().take(32) {
            let tile = if tx % 5 == 0 { 0u16 } else { ((tx % 16) + 1) as u16 };
            let pal = ((tx % 16) as u16) << 12;
            *slot = pal | tile;
        }
        vdc.regs[0x0C] = 0x0F02;
        vdc.regs[0x0D] = 0x00EF;
        vdc.regs[0x0B] = 0x041F; // HDW=31 -> 256px

        for fine_x in 0..8u16 {
            for &max_w in &[13usize, 16, 253, 256, 264] {
                vdc.regs[0x07] = 16 + fine_x;
                vdc.regs[0x08] = 3; // fine_y = 3
                vdc.start_frame();
                let mut line =
                    vec![vdc::VdcPixel { index: 99, is_sprite: true, opaque: true }; max_w];
                let active = vdc.step_scanline(17, 262, &mut line, max_w);
                assert_eq!(active, Some(0));

                let disp_w = vdc.display_width().min(max_w);
                let bxr = usize::from(vdc.regs[0x07] & 0x3FF);
                for (sx, px) in line.iter().enumerate() {
                    if sx >= disp_w {
                        assert_eq!(*px, vdc::VdcPixel::default(), "tail fine_x={fine_x} sx={sx}");
                        continue;
                    }
                    let world_x = bxr + sx;
                    let tx = (world_x >> 3) & 31;
                    let bit = 7 - (world_x & 7);
                    let bat = vdc.vram[tx];
                    let tile_idx = usize::from(bat & 0x0FFF);
                    let pal_base = (bat >> 12) << 4;
                    let pat = (tile_idx << 4) + 3;
                    let w01 = vdc.vram[pat];
                    let w23 = vdc.vram[pat + 8];
                    let c = (((w01 as u8) >> bit) & 1)
                        | ((((w01 >> 8) as u8 >> bit) & 1) << 1)
                        | ((((w23 as u8) >> bit) & 1) << 2)
                        | ((((w23 >> 8) as u8 >> bit) & 1) << 3);
                    let expected = if c != 0 {
                        vdc::VdcPixel {
                            index: pal_base | u16::from(c),
                            is_sprite: false,
                            opaque: true,
                        }
                    } else {
                        vdc::VdcPixel::default()
                    };
                    assert_eq!(*px, expected, "fine_x={fine_x} max_w={max_w} sx={sx}");
                }
            }
        }
    }

    #[test]
    fn vdc_planes4_sprites_match_bit_reference_with_flip_clip_collision_and_overflow() {
        let mut vdc = vdc::Vdc::new();
        vdc.regs[0x05] = vdc::cr::SB | vdc::cr::CR_IRQ | vdc::cr::OR_IRQ;
        vdc.regs[0x0B] = 0x041F; // 256px
        vdc.regs[0x0C] = 0x0F02;
        vdc.regs[0x0D] = 0x00EF;

        // Pattern 1 (word addr 64): row 0 has asymmetric 4-plane bits across both 8px halves.
        let pat_addr = 64usize;
        vdc.vram[pat_addr] = 0b1010_0101_1100_0011;
        vdc.vram[pat_addr + 16] = 0b0110_1001_0011_1010;
        vdc.vram[pat_addr + 32] = 0b1100_0011_0101_1100;
        vdc.vram[pat_addr + 48] = 0b0001_1110_1000_0111;

        // Sprite 0: left-clipped (x = -4 -> raw_x = 28), fg, unflipped, palette 2.
        vdc.satb[0] = 64; // y = 0
        vdc.satb[1] = 28; // x = -4
        vdc.satb[2] = 1 << 1; // pat 1
        vdc.satb[3] = 0x0080 | 2; // fg, pal 2

        // Sprite 1: flipped X, overlapping sprite 0 at x = 6 (raw_x = 38) -> triggers CR.
        vdc.satb[4] = 64;
        vdc.satb[5] = 38; // x = 6
        vdc.satb[6] = 1 << 1;
        vdc.satb[7] = 0x0880 | 5; // flip_x, fg, pal 5

        // Sprite 2: right-clipped at x = 250 (raw_x = 282), flipped X.
        vdc.satb[8] = 64;
        vdc.satb[9] = 282; // x = 250
        vdc.satb[10] = 1 << 1;
        vdc.satb[11] = 0x0880 | 3;

        // Sprites 3..=17 (15 offscreen cells) push total to 18 cells -> triggers OR on default limit.
        for s in 3..=17usize {
            vdc.satb[s * 4] = 64;
            vdc.satb[s * 4 + 1] = 400; // offscreen x = 368
            vdc.satb[s * 4 + 2] = 1 << 1;
            vdc.satb[s * 4 + 3] = 0x0080;
        }

        vdc.start_frame();
        let mut line = [vdc::VdcPixel::default(); 256];
        assert_eq!(vdc.step_scanline(17, 262, &mut line, 256), Some(0));
        assert_ne!(vdc.status & vdc::status::CR, 0, "sprite 0 collision must trigger");
        assert_ne!(vdc.status & vdc::status::OR, 0, "18 cells must trigger overflow");

        // Verify flipped sprite 2 pixel at x = 250 (px = 0 -> bit 0 of pattern planes).
        let bit0 = (vdc.vram[pat_addr] & 1)
            | ((vdc.vram[pat_addr + 16] & 1) << 1)
            | ((vdc.vram[pat_addr + 32] & 1) << 2)
            | ((vdc.vram[pat_addr + 48] & 1) << 3);
        assert_eq!(
            line[250],
            vdc::VdcPixel { index: (256 + (3 << 4)) | bit0, is_sprite: true, opaque: true }
        );

        // Lifting sprite limit eliminates overflow for 18 cells.
        vdc.no_sprite_limit = true;
        vdc.status = 0;
        vdc.start_frame();
        let mut line2 = [vdc::VdcPixel::default(); 256];
        assert_eq!(vdc.step_scanline(17, 262, &mut line2, 256), Some(0));
        assert_eq!(vdc.status & vdc::status::OR, 0);
        assert_eq!(line, line2);
    }

    #[test]
    fn psg_cached_gains_single_wrap_and_savestate_reload_are_bit_exact() {
        let mut psg = Psg::new();
        // Global balance max (0xFF), channel 0 enabled, freq = 5 (tests multi-wrap),
        // channel 1 enabled as LFO (tests LFO gain suppression on ch1), channel 2 freq = 100 (single-wrap).
        psg.write(1, 0xFF);
        for ch in 0..3u8 {
            psg.write(0, ch);
            psg.write(4, 0x00); // write waveform
            for s in 0..32u8 {
                psg.write(6, (s.wrapping_mul(3) + ch) & 0x1F);
            }
            psg.write(5, 0xF8);
        }
        psg.write(0, 0);
        psg.write(2, 5);
        psg.write(3, 0);
        psg.write(4, 0x9F); // enable ch0, vol 31

        psg.write(0, 1);
        psg.write(2, 12);
        psg.write(3, 0);
        psg.write(4, 0x9F); // enable ch1

        psg.write(0, 2);
        psg.write(2, 100);
        psg.write(3, 0);
        psg.write(4, 0x9A); // enable ch2, vol 26

        psg.write(8, 2); // LFO freq
        psg.write(9, 0x01); // LFO active mode 1

        psg.tick(30_000, false);
        assert!(!psg.buffer.is_empty());

        // Save state, reload into fresh Psg (verifying cached gain_l/gain_r/active_mask rebuild),
        // and confirm both produce identical output across subsequent ticks and register updates.
        use forge_state::Stateful;
        let mut save_io = forge_state::StateIo::save();
        psg.state(&mut save_io);
        let bytes = save_io.into_bytes();

        let mut restored = Psg::new();
        let mut load_io = forge_state::StateIo::load(bytes);
        restored.state(&mut load_io);
        assert!(load_io.failed().is_none());

        psg.clear_buffer();
        restored.clear_buffer();
        psg.tick(60_000, false);
        restored.tick(60_000, false);
        assert_eq!(psg.buffer, restored.buffer);

        // Disabling all channels must leave active_mask clean and still decay DC filter identically.
        for ch in 0..6u8 {
            psg.write(0, ch);
            psg.write(4, 0x00);
            restored.write(0, ch);
            restored.write(4, 0x00);
        }
        psg.write(9, 0x80);
        restored.write(9, 0x80);
        psg.clear_buffer();
        restored.clear_buffer();
        psg.tick(60_000, false);
        restored.tick(60_000, false);
        assert_eq!(psg.buffer, restored.buffer);
    }

    #[test]
    fn cdrom_mix_audio_idle_early_return_and_adpcm_phase_lut_are_exact() {
        let mut cd = cdrom::CdRom::detached();
        cd.attached = true;
        cd.cdda_peak_l = 1234;
        cd.cdda_peak_r = 5678;
        let mut pcm = vec![100i16, -200, 300, -400];
        let orig = pcm.clone();
        cd.mix_audio(&mut pcm);
        assert_eq!(pcm, orig);
        assert_eq!(cd.cdda_peak_l, 0);
        assert_eq!(cd.cdda_peak_r, 0);

        for freq in 0..16u8 {
            let mut adpcm = adpcm::Adpcm::new();
            adpcm.ram.fill(0x5A);
            adpcm.write_addr_lo(0);
            adpcm.write_addr_hi(0);
            adpcm.write_control(0x18); // latch read addr and length
            adpcm.length = 64;
            adpcm.write_freq(freq);
            adpcm.write_control(0x20); // start playing
            let _ = adpcm.step_sample_44k();
            let expected_phase = (32_000.0 / f64::from(16 - freq)) / f64::from(SAMPLE_RATE);
            assert_eq!(adpcm.sample_phase.to_bits(), expected_phase.to_bits());
        }
    }

    #[test]
    fn syscard_sprput_hmod_scrsiz_joy_mask_and_headless_adpcm_work() {
        struct SimpleDisc {
            ipl_code: Vec<u8>,
        }
        impl Disc for SimpleDisc {
            fn tracks(&self) -> Vec<DiscTrack> {
                vec![DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 8 }]
            }
            fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
                bytes.fill(0);
                let user = &mut bytes[16..2064];
                match sector {
                    1 => {
                        user[0..13].copy_from_slice(&[
                            0, 0, 2, 1, 0x00, 0x40, 0x00, 0x40, 0x80, 0x81, 0x82, 0x83, 0x84,
                        ]);
                        true
                    }
                    2 => {
                        user[..self.ipl_code.len()].copy_from_slice(&self.ipl_code);
                        true
                    }
                    _ => true,
                }
            }
        }

        #[rustfmt::skip]
        let ipl: Vec<u8> = vec![
            // 1. Disable EX_JOYSNS in VBlank via $20F5 bit 5 ($20) and seed $2228 = $77.
            0xA9, 0x20, 0x85, 0xF5,             // LDA #$20; STA $20F5
            0xA9, 0x77, 0x8D, 0x28, 0x22,       // LDA #$77; STA $2228
            0x20, 0x7B, 0xE0,                   // JSR EX_VSYNC (must NOT clobber $2228)
            // 2. EX_HMOD preserves non-IW bit 2 ($04) in $20F4.
            0xA9, 0x1C, 0x85, 0xF4,             // LDA #$1C; STA $20F4
            0x20, 0x78, 0xE0,                   // JSR EX_HMOD -> A=$04, $20F4=$04
            0x85, 0x30,                         // STA $30
            // 3. EX_SCRSIZ with MWR low nibble $0A and A=$01 returns Y=$10, A=$1A, C=0.
            0xA9, 0x0A, 0x20, 0x6C, 0xE0,       // LDA #$0A; JSR EX_DOTMOD
            0x38,                               // SEC
            0xA9, 0x01, 0x20, 0x69, 0xE0,       // LDA #$01; JSR EX_SCRSIZ
            0x85, 0x31, 0x84, 0x32,             // STA $31 ($1A); STY $32 ($10)
            // 4. EX_SATCLR then 2x EX_SPRPUT with A=$01 must append to slots 0 and 1 ($2216=2).
            0x20, 0xA2, 0xE0,                   // JSR EX_SATCLR
            0xA9, 0xAA, 0x8D, 0x17, 0x22,       // sprite 0 word0 lo
            0xA9, 0x11, 0x8D, 0x1E, 0x22,       // sprite 0 word3 hi ($11)
            0xA9, 0x01, 0x20, 0xA5, 0xE0,       // LDA #$01; JSR EX_SPRPUT -> slot 0, A=$11
            0x85, 0x33,                         // STA $33
            0xA9, 0xBB, 0x8D, 0x17, 0x22,       // sprite 1 word0 lo
            0xA9, 0x22, 0x8D, 0x1E, 0x22,       // sprite 1 word3 hi ($22)
            0xA9, 0x01, 0x20, 0xA5, 0xE0,       // LDA #$01; JSR EX_SPRPUT -> slot 1, A=$22
            0x85, 0x34,                         // STA $34
            0x80, 0xFE,                         // BRA -2
        ];

        let mut console =
            Console::load_disc(Box::new(SimpleDisc { ipl_code: ipl }), Settings::default())
                .unwrap();
        console.set_headless(true);
        for _ in 0..4 {
            console.run_frame(Input::default());
        }
        assert_eq!(console.ram()[0x0228], 0x77); // $20F5 bit 5 skipped EX_JOYSNS
        assert_eq!(console.ram()[0x30], 0x04);
        assert_eq!(console.ram()[0xF4], 0x04);
        assert_eq!(console.ram()[0x31], 0x1A);
        assert_eq!(console.ram()[0x32], 0x10);
        assert_eq!(console.ram()[0x33], 0x11);
        assert_eq!(console.ram()[0x34], 0x22);
        assert_eq!(console.ram()[0x0216], 2);
        let vram = console.vram_bytes();
        // SAT_ADR defaults to $1000 (byte offset $2000); slot 0 lo = $AA, slot 1 lo = $BB.
        assert_eq!(vram[0x2000], 0xAA);
        assert_eq!(vram[0x2008], 0xBB);

        // Verify headless audio advancement matches non-headless ADPCM completion.
        let mut cd_a = cdrom::CdRom::detached();
        cd_a.attached = true;
        cd_a.adpcm.length = 16;
        cd_a.adpcm.write_freq(0x0E);
        cd_a.adpcm.write_control(0x60); // play + auto-stop
        let mut cd_b = cd_a.clone_with_disc(None);
        let mut pcm = vec![0i16; 735 * 2];
        cd_a.mix_audio(&mut pcm);
        cd_b.advance_audio_headless(735);
        assert_eq!(cd_a.adpcm.playing, cd_b.adpcm.playing);
        assert_eq!(cd_a.adpcm.length, cd_b.adpcm.length);
        assert_eq!(cd_a.adpcm.read_addr, cd_b.adpcm.read_addr);
        assert!(!cd_b.adpcm.playing);
    }

    #[test]
    fn syscard_setdma_trig_cdstat_pcmrd_fade_and_dotmod_work() {
        struct AudioDisc {
            ipl_code: Vec<u8>,
        }
        impl Disc for AudioDisc {
            fn tracks(&self) -> Vec<DiscTrack> {
                vec![
                    DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 8 },
                    DiscTrack { number: 2, audio: true, pause: 8, start: 8, end: 300 },
                ]
            }
            fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
                bytes.fill(0);
                if sector < 8 {
                    let user = &mut bytes[16..2064];
                    match sector {
                        1 => {
                            user[0..13].copy_from_slice(&[
                                0, 0, 2, 1, 0x00, 0x40, 0x00, 0x40, 0x80, 0x81, 0x82, 0x83, 0x84,
                            ]);
                            true
                        }
                        2 => {
                            user[..self.ipl_code.len()].copy_from_slice(&self.ipl_code);
                            true
                        }
                        _ => true,
                    }
                } else {
                    // Non-zero stereo PCM audio for track 2
                    for chunk in bytes.as_chunks_mut::<4>().0 {
                        chunk[0..2].copy_from_slice(&0x1234i16.to_le_bytes());
                        chunk[2..4].copy_from_slice(&0x2345i16.to_le_bytes());
                    }
                    true
                }
            }
        }

        #[rustfmt::skip]
        let ipl: Vec<u8> = vec![
            // 1. CD_FADE preserves A=$0C
            0xA9, 0x0C, 0x20, 0x2D, 0xE0,       // LDA #$0C; JSR CD_FADE
            0x85, 0x40,                         // STA $40 ($0C)
            // 2. EX_DOTMOD returns Y = A & $0F
            0xA9, 0x0A, 0x20, 0x6C, 0xE0,       // LDA #$0A; JSR EX_DOTMOD
            0x84, 0x41,                         // STY $41 ($0A)
            // 3. MA_SIN(16) = $47 (X=$10), MA_COS(90) = $00 (X=$00), MA_SIN(60) = $DE
            0xA9, 0x10, 0x20, 0xCF, 0xE0,       // LDA #$10; JSR MA_SIN
            0x85, 0x42, 0x86, 0x43,             // STA $42 ($47); STX $43 ($10)
            0xA9, 0x5A, 0x20, 0xD2, 0xE0,       // LDA #$5A; JSR MA_COS
            0x85, 0x44, 0x86, 0x45,             // STA $44 ($00); STX $45 ($00)
            0xA9, 0x3C, 0x20, 0xCF, 0xE0,       // LDA #$3C; JSR MA_SIN
            0x85, 0x46,                         // STA $46 ($DE)
            // 4. CD_STAT(0) idle -> $00; start CD_PLAY track 2 loop -> CD_STAT(0) busy -> $80
            0xA9, 0x00, 0x20, 0x1B, 0xE0,       // LDA #0; JSR CD_STAT -> $00
            0x85, 0x47,
            0xA9, 0x02, 0x85, 0xF8,             // _al = track 2
            0xA9, 0x80, 0x85, 0xFB,             // _bh = $80 (track)
            0xA9, 0x81, 0x85, 0xFF,             // _dh = $81 (track loop)
            0xA9, 0x03, 0x85, 0xFC,             // _cl = track 3
            0x20, 0x12, 0xE0,                   // JSR CD_PLAY
            0xA9, 0x00, 0x20, 0x1B, 0xE0,       // LDA #0; JSR CD_STAT -> $80
            0x85, 0x48,
            // 5. CD_PCMRD alternates channel 0/1 in A
            0x20, 0x2A, 0xE0, 0x85, 0x49,       // JSR CD_PCMRD -> A=0
            0x20, 0x2A, 0xE0, 0x85, 0x4A,       // JSR CD_PCMRD -> A=1
            // 6. EX_SETDMA copies LENR+1 (2) words from $0100 to $0200 and restores $20F7 ($0F)
            0xA9, 0x00, 0xA2, 0x01, 0x20, 0xAE, 0xE0, // EX_SETWRT $0100
            0x13, 0x34, 0x23, 0x12,             // ST1 #$34; ST2 #$12 (word 0 = $1234)
            0x13, 0x78, 0x23, 0x56,             // ST1 #$78; ST2 #$56 (word 1 = $5678)
            0xA9, 0x00, 0x20, 0x9C, 0xE0,       // EX_DMAMOD 0 -> sets $20F7 = $0F
            0xA9, 0x00, 0x85, 0xFA, 0xA9, 0x01, 0x85, 0xFB, // _bx = $0100 (SOUR)
            0xA9, 0x01, 0x85, 0xFC, 0xA9, 0x00, 0x85, 0xFD, // _cx = $0001 (LENR -> 2 words)
            0xA9, 0x00, 0x85, 0xFE, 0xA9, 0x02, 0x85, 0xFF, // _dx = $0200 (DESR)
            0x20, 0xB1, 0xE0,                   // JSR EX_SETDMA -> A=$0F
            0x85, 0x4B,
            0x80, 0xFE,                         // BRA -2
        ];

        let mut console =
            Console::load_disc(Box::new(AudioDisc { ipl_code: ipl }), Settings::default()).unwrap();
        console.run_frame(Input::default());

        assert_eq!(console.ram()[0x40], 0x0C);
        assert_eq!(console.ram()[0x41], 0x0A);
        assert_eq!(console.ram()[0x42], 0x47);
        assert_eq!(console.ram()[0x43], 0x10);
        assert_eq!(console.ram()[0x44], 0x00);
        assert_eq!(console.ram()[0x45], 0x00);
        assert_eq!(console.ram()[0x46], 0xDE);
        assert_eq!(console.ram()[0x47], 0x00);
        assert_eq!(console.ram()[0x48], 0x80);
        assert_eq!(console.ram()[0x49], 0x00);
        assert_eq!(console.ram()[0x4A], 0x01);
        assert_eq!(console.ram()[0x4B], 0x0F);
        let vram = console.vram_bytes();
        // Destination word $0200 = byte offset $0400 (2 words = $1234, $5678).
        assert_eq!(&vram[0x0400..0x0404], &[0x34, 0x12, 0x78, 0x56]);
    }

    #[test]
    fn syscard_ad_cplay_streams_past_64kb_and_roundtrips_savestate() {
        struct StreamDisc {
            ipl_code: Vec<u8>,
        }
        impl Disc for StreamDisc {
            fn tracks(&self) -> Vec<DiscTrack> {
                vec![DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 64 }]
            }
            fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
                bytes.fill(0);
                let user = &mut bytes[16..2064];
                match sector {
                    1 => {
                        user[0..13].copy_from_slice(&[
                            0, 0, 2, 1, 0x00, 0x40, 0x00, 0x40, 0x80, 0x81, 0x82, 0x83, 0x84,
                        ]);
                        true
                    }
                    2 => {
                        user[..self.ipl_code.len()].copy_from_slice(&self.ipl_code);
                        true
                    }
                    4..=43 => {
                        // Alternating non-zero MSM5205 nibbles across 40 sectors (80 KB > 64 KB RAM).
                        for (i, b) in user.iter_mut().enumerate() {
                            *b = if (i & 1) == 0 { 0x3B } else { 0xC4 };
                        }
                        true
                    }
                    _ => true,
                }
            }
        }

        // Call AD_CPLAY ($E03F) with 40 sectors (80 KB) from LBA 4 at 16 kHz (_dh = $0E = 14).
        // At 16 kHz (8000 bytes/s), 64 KB is ~8.19s (491 frames) and 80 KB is ~10.24s (614 frames).
        // Use 32 kHz (_dh = $0F = 15 -> 16000 bytes/s): 64 KB is ~4.10s (246 frames) and 80 KB is
        // ~5.12s (307 frames), so frame 260 is squarely inside the streamed >64 KB tail!
        #[rustfmt::skip]
        let ipl: Vec<u8> = vec![
            0xA9, 40,   0x85, 0xF8, // _al = 40 sectors
            0xA9, 0x00, 0x85, 0xF9, // _ah = 0
            0xA9, 0x00, 0x85, 0xFA, // _bl = 0
            0xA9, 0x00, 0x85, 0xFC, // _cl = 0
            0xA9, 0x00, 0x85, 0xFD, // _ch = 0
            0xA9, 0x04, 0x85, 0xFE, // _dl = 4 (LBA 4)
            0xA9, 0x0F, 0x85, 0xFF, // _dh = 15 (32 kHz -> 16 KB/s)
            0x20, 0x3F, 0xE0,       // JSR AD_CPLAY
            0x85, 0x40,             // STA $40 (0 = ok)
            0x80, 0xFE,             // BRA -2
        ];

        let mut console =
            Console::load_disc(Box::new(StreamDisc { ipl_code: ipl }), Settings::default())
                .unwrap();

        // Run to frame 120 (mid-stream, before refill completes) and snapshot savestate.
        for _ in 0..120 {
            console.run_frame(Input::default());
        }
        assert_eq!(console.ram()[0x40], 0);
        let saved = console.save_state();

        // Continue past 64 KB (frames 120..280) and verify non-zero ADPCM audio at frames 260..280.
        let mut tail_peak = 0i32;
        for f in 120..280 {
            console.run_frame(Input::default());
            if f >= 260 {
                for &s in console.audio() {
                    tail_peak = tail_peak.max(i32::from(s).abs());
                }
            }
        }
        assert!(tail_peak > 100, "AD_CPLAY must keep streaming past 64 KB (peak={tail_peak})");
        let audio_at_280 = console.audio().to_vec();

        // Reload mid-stream savestate at frame 120 and verify bit-exact replay through frame 280.
        console.load_state(&saved).unwrap();
        for _ in 120..280 {
            console.run_frame(Input::default());
        }
        assert_eq!(console.audio(), audio_at_280.as_slice());

        // Run past 80 KB (frames 280..360) and verify playback stops cleanly to silence.
        for _ in 280..360 {
            console.run_frame(Input::default());
        }
        assert!(console.audio().iter().all(|&s| s == 0));
    }

    #[test]
    fn syscard_paced_cd_read_irq1_chain_e3b8_e509_and_grp_bios_work() {
        struct PacedDisc {
            ipl_code: Vec<u8>,
        }
        impl Disc for PacedDisc {
            fn tracks(&self) -> Vec<DiscTrack> {
                vec![DiscTrack { number: 1, audio: false, pause: 0, start: 0, end: 20 }]
            }
            fn read(&mut self, sector: u32, bytes: &mut [u8; SECTOR]) -> bool {
                bytes.fill(0);
                let user = &mut bytes[16..2064];
                match sector {
                    1 => {
                        user[0..13].copy_from_slice(&[
                            0, 0, 2, 1, 0x00, 0x40, 0x00, 0x40, 0x80, 0x81, 0x82, 0x83, 0x84,
                        ]);
                        true
                    }
                    2 => {
                        user[..self.ipl_code.len()].copy_from_slice(&self.ipl_code);
                        true
                    }
                    4..=10 => {
                        user.fill(0x5A);
                        true
                    }
                    _ => true,
                }
            }
        }

        // Custom IRQ1 handler at $4080:
        //   INC $50; JSR $E509; JMP ($2060) [saved boot $2202 = IRQ1_BUILTIN]
        // Main IPL at $4000:
        //   1. Save boot $2202/$2203 into $2060/$2061, install $4080 via EX_SETVEC(1), set $20F5=$02.
        //   2. Queue a VCE color command ($221F=2, $2222=0, $2225=0) so $E509 clears $221F.
        //   3. Call CD_READ ($E009) for 4 sectors -> $5000; record $50 count right after CD_READ in $52
        //      and return regs A/X/Y in $53/$54/$55.
        //   4. Call direct VSync alias `JSR $E3B8` and store $51 = $AA.
        //   5. Call GRP_BIOS ($E0DB): GR_INIT ($1000) and GR_PSET (x=$CD, y=$05, color=$05).
        #[rustfmt::skip]
        let mut ipl: Vec<u8> = vec![
            // Save original $2202/$2203 -> $2060/$2061
            0xAD, 0x02, 0x22, 0x85, 0x60,
            0xAD, 0x03, 0x22, 0x85, 0x61,
            // EX_SETVEC(A=1, X=$80, Y=$40) and enable user IRQ1 ($20F5 = $02)
            0xA9, 0x01, 0xA2, 0x80, 0xA0, 0x40, 0x20, 0x5D, 0xE0,
            0xA9, 0x02, 0x85, 0xF5,
            // Queue $221F = 2 (zero lengths, harmless no-op that clears $221F via $E509)
            0xA9, 0x02, 0x8D, 0x1F, 0x22,
            // CD_READ: 4 sectors from LBA 4 -> $5000 (_dh = $01)
            0xA9, 0x04, 0x85, 0xF8, // _al = 4
            0xA9, 0x00, 0x85, 0xFA, // _bl = $00
            0xA9, 0x50, 0x85, 0xFB, // _bh = $50
            0xA9, 0x00, 0x85, 0xFC, // _cl = 0
            0xA9, 0x00, 0x85, 0xFD, // _ch = 0
            0xA9, 0x04, 0x85, 0xFE, // _dl = 4
            0xA9, 0x01, 0x85, 0xFF, // _dh = 1
            0x20, 0x09, 0xE0,       // JSR CD_READ
            0x85, 0x53, 0x86, 0x54, 0x84, 0x55, // save A, X, Y
            0xA5, 0x50, 0x85, 0x52, // snapshot IRQ1 count right after CD_READ returned
            // Call $E3B8 direct VSync alias
            0x20, 0xB8, 0xE3,
            0xA9, 0xAA, 0x85, 0x51,
            // GRP_BIOS GR_INIT ($1000) and GR_PSET (x=$CD, y=$05, color=$05)
            0xA9, 0x00, 0x85, 0xF8, 0xA9, 0x10, 0x85, 0xF9, // _ax = $1000
            0xA9, 0x00, 0x85, 0xFF,                         // _dh = 0 (GR_INIT)
            0x20, 0xDB, 0xE0,
            0xA9, 0x05, 0x85, 0xF8, 0xA9, 0xCD, 0x85, 0xF9, // _al=y=5, _ah=x=$CD
            0xA9, 0x05, 0x85, 0xFE, 0xA9, 0x05, 0x85, 0xFF, // _dl=color=5, _dh=5 (GR_PSET)
            0x20, 0xDB, 0xE0,
            0x80, 0xFE, // BRA -2
        ];
        assert!(ipl.len() <= 0x80);
        ipl.resize(0x80, 0xEA);
        // $4080: custom IRQ1 handler -> INC $50; JSR $E509; JMP ($2060)
        ipl.extend_from_slice(&[0xE6, 0x50, 0x20, 0x09, 0xE5, 0x6C, 0x60, 0x20]);

        let mut console =
            Console::load_disc(Box::new(PacedDisc { ipl_code: ipl }), Settings::default()).unwrap();
        for _ in 0..5 {
            console.run_frame(Input::default());
        }

        // Custom IRQ1 ticked at least once *during* CD_READ and chained cleanly without recursing.
        assert!(console.ram()[0x52] >= 1, "IRQ1 did not tick during paced CD_READ");
        assert_eq!(console.ram()[0x53], 0x00); // CD_READ A
        assert_eq!(console.ram()[0x54], 0x01); // CD_READ X
        assert_eq!(console.ram()[0x55], 0xFF); // CD_READ Y
        assert_eq!(console.ram()[0x021F], 0x00); // $E509 processed and cleared $221F
        assert_eq!(console.ram()[0x51], 0xAA); // $E3B8 VSync alias returned cleanly
        // CD_READ wrote 4 sectors of $5A into CD-RAM at $5000 (offset $1000 of bank $80).
        assert_eq!(console.cd_ram()[0x1000], 0x5A);
        // GRP_BIOS plotted (x=$CD, y=5) color 5 into VRAM word $1195 (byte $232A) and $119D ($233A).
        let vram = console.vram_bytes();
        assert_eq!(vram[0x232A], 0x04);
        assert_eq!(vram[0x233A], 0x04);
    }
}
