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
pub mod hucard;
pub mod input;
pub mod psg;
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
        // 1. Reads $FFF5 -> stores in $2020 (must be $80)
        // 2. Calls EX_MEMOPEN ($E0DE) -> stores A ($68), X ($80), Y ($00) in $2021..$2023
        // 3. Sets up a 1-subpalette BG color table at $2400 with color 0 = $01FF (white)
        //    and queues $221F = 2, $2220/$2221 = $2400, $2222 = 1
        // 4. Calls EX_VSYNC ($E07B) so VBlank IRQ1 uploads the palette and clears $221F
        // 5. Disables VD_IRQ via EX_IRQOFF ($E087) and calls EX_VSYNC ($E07B) — must NOT hang!
        // 6. Writes $42 to $2024 to prove completion.
        #[rustfmt::skip]
        let ipl: Vec<u8> = vec![
            0xAD, 0xF5, 0xFF,       // LDA $FFF5
            0x85, 0x20,             // STA $20
            0x20, 0xDE, 0xE0,       // JSR EX_MEMOPEN
            0x85, 0x21,             // STA $21 ($68)
            0x86, 0x22,             // STX $22 ($80)
            0x84, 0x23,             // STY $23 ($00)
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
            // Disable VD_IRQ and call EX_VSYNC again (must return immediately)
            0x20, 0x87, 0xE0,       // JSR EX_IRQOFF
            0x20, 0x7B, 0xE0,       // JSR EX_VSYNC
            0xA9, 0x42, 0x85, 0x24, // LDA #$42; STA $24
            0x80, 0xFE,             // BRA -2
        ];
        let disc = Box::new(MockDisc { ipl_code: ipl });
        let mut console = Console::load_disc(disc, Settings::default()).unwrap();
        for _ in 0..3 {
            console.run_frame(Input::default());
        }
        assert_eq!(console.ram()[0x20], 0x80);
        assert_eq!(console.ram()[0x21], 0x68);
        assert_eq!(console.ram()[0x22], 0x80);
        assert_eq!(console.ram()[0x23], 0x00);
        assert_eq!(console.ram()[0x24], 0x42);
        assert_eq!(console.ram()[0x021F], 0x00); // cleared by VBlank IRQ1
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
}
