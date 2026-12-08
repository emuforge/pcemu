//! Open-source NEC Super System Card 3.0 BIOS replacement.
//!
//! Written from public PC Engine CD-ROM² System Card ABI documentation (`$E000`–`$E0E3` jump
//! table, zero-page `_al`–`_dh` pseudo-registers at `$20F8`–`$20FF`, and `$2200` RAM vectors)
//! and validated via `forge-firmware` boundary watching. Contains zero bytes from NEC/Hudson's
//! System Card ROM.

use pce_huc6280::{Bus, Huc6280, flag};

use crate::cdrom::{CdRom, CddaMode};
use crate::console::Hardware;
use crate::disc::{SECTOR, from_bcd, lba_to_bcd_msf, sector_user_data, to_bcd};
use crate::vdc::{cr, dcr};

/// Total number of `$E000` System Card 3.0 jump-table entries (`$E000`..=`$E0E3`),
/// plus 1 internal trap (`COLOR_CMD_ENTRY = 76`) invoked by our native VBlank `IRQ1` handler.
pub const NUM_ENTRIES: usize = 77;
const COLOR_CMD_ENTRY: usize = 76;
/// Logical base address of the built-in stub `RTS` instructions (`$E100`..`$E14C`).
pub const STUB_BASE: u16 = 0xE100;
/// Physical address of `STUB_BASE` in System Card bank `$00`.
pub const STUB_PHYS_BASE: u32 = 0x00_0100;
/// Logical address of the built-in `RESET` boot stub (`$E200`).
pub const RESET_STUB: u16 = 0xE200;
/// Physical address of `RESET_STUB` in System Card bank `$00`.
pub const RESET_STUB_PHYS: u32 = 0x00_0200;

/// Zero-page System Card variables and pseudo-registers (in bank `$F8` / logical `$2000..$20FF`).
mod zp {
    pub const VDC_CRL: usize = 0x00F3;
    pub const VDC_CRH: usize = 0x00F4;
    pub const VDC_REG: usize = 0x00F7;
    pub const AL: u16 = 0x20F8;
    pub const AH: u16 = 0x20F9;
    pub const BL: u16 = 0x20FA;
    pub const BH: u16 = 0x20FB;
    pub const CL: u16 = 0x20FC;
    pub const CH: u16 = 0x20FD;
    pub const DL: u16 = 0x20FE;
    pub const DH: u16 = 0x20FF;
}

/// Standard System Card RAM variables in bank `$F8` (`$2200..=$22FF`).
mod ram {
    pub const IRQ2_VEC: usize = 0x0200;
    pub const IRQ1_VEC: usize = 0x0202;
    pub const TIQ_VEC: usize = 0x0204;
    pub const NMI_VEC: usize = 0x0206;
    pub const VSYNC_VEC: usize = 0x0208;
    pub const HSYNC_VEC: usize = 0x020A;
    pub const IRQ_MASK: usize = 0x020C;
    pub const SOFT_RST_VEC: usize = 0x020D;
    pub const COLOR_CMD: usize = 0x021F;
    pub const BGC_PTR: usize = 0x0220;
    pub const BGC_LEN: usize = 0x0222;
    pub const SPRC_PTR: usize = 0x0223;
    pub const SPRC_LEN: usize = 0x0225;
    pub const JOY: usize = 0x0228;
    pub const JOY_TRG: usize = 0x022D;
    pub const JOY_OLD: usize = 0x0232;
    pub const VSYNC_CNT: usize = 0x0241;
    pub const VDC_MWR: usize = 0x0242;
    pub const SCR_W_TILES: usize = 0x0245;
    pub const SCR_H_TILES: usize = 0x0246;
    pub const VDC_SR: usize = 0x0249;
    pub const CD_BASE0: usize = 0x0274;
    pub const CD_BASE1: usize = 0x0277;
    pub const RND_SEED: usize = 0x0280;
    pub const CD_RAM_BANK: usize = 0x028B;
}

/// Minimal HuC6280 assembler helper so relative branch offsets are computed, never hand-counted.
struct Asm {
    code: Vec<u8>,
}

impl Asm {
    fn new() -> Self {
        Self { code: Vec::new() }
    }
    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }
    fn branch(&mut self, opcode: u8) -> usize {
        self.code.push(opcode);
        let patch = self.code.len();
        self.code.push(0);
        patch
    }
    fn patch(&mut self, patch: usize) {
        let rel = (self.code.len() as isize) - (patch as isize + 1);
        debug_assert!((-128..=127).contains(&rel));
        self.code[patch] = (rel as i8) as u8;
    }
}

/// Builds our 256 KB open-source System Card 3.0 ROM image in pure Rust.
///
/// Layout in bank `$00` (`$E000..=$FFFF`):
/// - `$E000..=$E0E3`: 76 `JMP` entries pointing to `$E100 + idx` (intercepted by [`dispatch`])
/// - `$E100..=$E14B`: 76 `RTS` stub targets
/// - `$E200`: `RESET` boot stub (calls `boot_disc`)
/// - `$E210`: `IRQ2` dispatcher (jumps to `($2200)` if installed in RAM and unmasked, else `RTI`)
/// - `$E230`: `IRQ1` dispatcher (jumps to `($2202)` if installed in RAM and unmasked, else handles
///   VDC status `$2249`, RCR `($220A)`, VBlank `$2241` + `$20F3` flush + `EX_JOYSNS` + `($2208)`,
///   and restores `$20F7` to `$0000`)
/// - `$E2A0`: `TIQ` dispatcher (jumps to `($2204)` if installed in RAM and unmasked, else acks `$1403`)
/// - `$E2C0`: `NMI` dispatcher (jumps to `($2206)` if installed in RAM and unmasked, else `RTI`)
/// - `$E2E0`: `EX_VSYNC` (`$E07B`) native loop waiting for `$2241` to change
/// - `$E2F0`: indirect `JSR` trampolines (`$E2F0`: HSync, `$E2F3`: VSync, `$E2F6`: `RTS`)
/// - `$FFF6..=$FFFF`: HuC6280 hardware vectors
#[must_use]
pub fn build_rom() -> Vec<u8> {
    let mut rom = vec![0xFFu8; 0x4_0000]; // 256 KB (banks $00..=$1F)

    // 1. $E000..=$E0E3 jump table -> JMP ($E100 + idx).
    for idx in 0..76 {
        let off = idx * 3;
        let target = STUB_BASE + idx as u16;
        rom[off] = 0x4C; // JMP abs
        rom[off + 1..off + 3].copy_from_slice(&target.to_le_bytes());
        rom[0x0100 + idx] = 0x60; // RTS (intercepted before execution)
    }
    rom[0x0100 + COLOR_CMD_ENTRY] = 0x60; // Internal VBlank color_cmd trap at $E14C

    // Native HuC6280 EX_VSYNC ($E07B, entry 41) at $E300:
    // If VD_IRQ ($20F3 bit 3) is disabled, return immediately without hanging (observed on
    // Cosmic Fantasy 2). Otherwise enable IRQs and wait for $2241 to increment.
    let vsync_off = 41 * 3;
    let mut av = Asm::new();
    av.emit(&[0xAD, 0xF3, 0x20, 0x29, 0x08]); // LDA $20F3; AND #$08
    let no_irq = av.branch(0xF0); // BEQ done
    av.emit(&[0x58, 0xAD, 0x41, 0x22, 0xCD, 0x41, 0x22, 0xF0, 0xFB]); // CLI; LDA $2241; CMP $2241; BEQ -5
    av.patch(no_irq);
    av.emit(&[0xAD, 0x41, 0x22, 0x60]); // LDA $2241; RTS
    debug_assert!(av.code.len() <= 0x40);
    rom[0x0300..0x0300 + av.code.len()].copy_from_slice(&av.code);
    rom[vsync_off + 1..vsync_off + 3].copy_from_slice(&0xE300u16.to_le_bytes());

    // Indirect JSR trampolines at $E2F0 (HSync), $E2F3 (VSync), and $E2F6 (default RTS).
    rom[0x02F0..0x02F3].copy_from_slice(&[0x6C, 0x0A, 0x22]); // JMP ($220A)
    rom[0x02F3..0x02F6].copy_from_slice(&[0x6C, 0x08, 0x22]); // JMP ($2208)
    rom[0x02F6] = 0x60; // RTS

    // 2. $E200: RESET stub (intercepted before execution; falls through to BRA -2 if boot fails).
    rom[0x0200] = 0xEA;
    rom[0x0201] = 0x80;
    rom[0x0202] = 0xFE;

    // 3. $E210: IRQ2 handler -> if ($220C & $01) == 0 && $2201 < $E0 { JMP ($2200) } else { RTI }
    let mut a = Asm::new();
    a.emit(&[0x48, 0xAD, 0x0C, 0x22, 0x29, 0x01]); // PHA; LDA $220C; AND #$01
    let b1 = a.branch(0xD0); // BNE default
    a.emit(&[0xAD, 0x01, 0x22, 0xC9, 0xE0]); // LDA $2201; CMP #$E0
    let b2 = a.branch(0xB0); // BCS default
    a.emit(&[0x68, 0x6C, 0x00, 0x22]); // PLA; JMP ($2200)
    a.patch(b1);
    a.patch(b2);
    a.emit(&[0x68, 0x40]); // PLA; RTI
    rom[0x0210..0x0210 + a.code.len()].copy_from_slice(&a.code);

    // 4. $E230: IRQ1 handler.
    let mut a = Asm::new();
    a.emit(&[0x48, 0xAD, 0x0C, 0x22, 0x29, 0x02]); // PHA; LDA $220C; AND #$02
    let skip_user = a.branch(0xD0); // BNE builtin
    a.emit(&[0xAD, 0x03, 0x22, 0xC9, 0xE0]); // LDA $2203; CMP #$E0
    let skip_rom = a.branch(0xB0); // BCS builtin
    a.emit(&[0x68, 0x6C, 0x02, 0x22]); // PLA; JMP ($2202)
    a.patch(skip_user);
    a.patch(skip_rom);
    // Built-in System Card IRQ1 handler:
    a.emit(&[0xDA, 0x5A]); // PHX; PHY
    a.emit(&[0xAD, 0x00, 0x00, 0x8D, 0x49, 0x22]); // LDA $0000; STA $2249 (vdc_sr)
    // Check RCR (bit 2): if set && ($220C & $20) == 0 && $220B < $E0 -> JSR $E2F0
    a.emit(&[0x29, 0x04]); // AND #$04
    let no_rcr = a.branch(0xF0); // BEQ skip_hsync
    a.emit(&[0xAD, 0x0C, 0x22, 0x29, 0x20]); // LDA $220C; AND #$20
    let hsync_dis = a.branch(0xD0); // BNE skip_hsync
    a.emit(&[0xAD, 0x0B, 0x22, 0xC9, 0xE0]); // LDA $220B; CMP #$E0
    let hsync_rom = a.branch(0xB0); // BCS skip_hsync
    a.emit(&[0x20, 0xF0, 0xE2]); // JSR $E2F0 -> JMP ($220A)
    a.patch(no_rcr);
    a.patch(hsync_dis);
    a.patch(hsync_rom);
    // Check VD / VBlank (bit 5):
    a.emit(&[0xAD, 0x49, 0x22, 0x29, 0x20]); // LDA $2249; AND #$20
    let no_vd = a.branch(0xF0); // BEQ done
    a.emit(&[0xEE, 0x41, 0x22]); // INC $2241 (vsync_cnt)
    // Flush $20F3 (vdc_crl) to VDC register $05 (CR):
    a.emit(&[0x03, 0x05, 0xAD, 0xF3, 0x20, 0x8D, 0x02, 0x00]); // ST0 #$05; LDA $20F3; STA $0002
    // Process queued System Card VCE color palette transfer ($221F..$2225) if $221F != 0:
    a.emit(&[0xAD, 0x1F, 0x22]); // LDA $221F
    let no_color = a.branch(0xF0); // BEQ skip_color
    a.emit(&[0x20, 0x4C, 0xE1]); // JSR $E14C (internal color_cmd trap)
    a.patch(no_color);
    // Poll joypads unless ($220C & $80) != 0:
    a.emit(&[0xAD, 0x0C, 0x22]); // LDA $220C
    let joy_dis = a.branch(0x30); // BMI skip_joy
    a.emit(&[0x20, 0x63, 0xE0]); // JSR EX_JOYSNS ($E063)
    a.patch(joy_dis);
    // Call user VSync ($2208) if ($220C & $10) == 0 && $2209 < $E0:
    a.emit(&[0xAD, 0x0C, 0x22, 0x29, 0x10]); // LDA $220C; AND #$10
    let vsync_dis = a.branch(0xD0); // BNE done
    a.emit(&[0xAD, 0x09, 0x22, 0xC9, 0xE0]); // LDA $2209; CMP #$E0
    let vsync_rom = a.branch(0xB0); // BCS done
    a.emit(&[0x20, 0xF3, 0xE2]); // JSR $E2F3 -> JMP ($2208)
    a.patch(no_vd);
    a.patch(vsync_dis);
    a.patch(vsync_rom);
    // Restore VDC register index from $20F7, restore Y/X/A, and RTI:
    a.emit(&[0xAD, 0xF7, 0x20, 0x8D, 0x00, 0x00]); // LDA $20F7; STA $0000
    a.emit(&[0x7A, 0xFA, 0x68, 0x40]); // PLY; PLX; PLA; RTI
    debug_assert!(a.code.len() <= 0x70);
    rom[0x0230..0x0230 + a.code.len()].copy_from_slice(&a.code);

    // 5. $E2A0: TIQ handler -> if ($220C & $04) == 0 && $2205 < $E0 { JMP ($2204) } else { ack; RTI }
    let mut a = Asm::new();
    a.emit(&[0x48, 0xAD, 0x0C, 0x22, 0x29, 0x04]);
    let b1 = a.branch(0xD0);
    a.emit(&[0xAD, 0x05, 0x22, 0xC9, 0xE0]);
    let b2 = a.branch(0xB0);
    a.emit(&[0x68, 0x6C, 0x04, 0x22]);
    a.patch(b1);
    a.patch(b2);
    a.emit(&[0x8D, 0x03, 0x14, 0x68, 0x40]); // STA $1403; PLA; RTI
    rom[0x02A0..0x02A0 + a.code.len()].copy_from_slice(&a.code);

    // 6. $E2C0: NMI handler -> if ($220C & $08) == 0 && $2207 < $E0 { JMP ($2206) } else { RTI }
    let mut a = Asm::new();
    a.emit(&[0x48, 0xAD, 0x0C, 0x22, 0x29, 0x08]);
    let b1 = a.branch(0xD0);
    a.emit(&[0xAD, 0x07, 0x22, 0xC9, 0xE0]);
    let b2 = a.branch(0xB0);
    a.emit(&[0x68, 0x6C, 0x06, 0x22]);
    a.patch(b1);
    a.patch(b2);
    a.emit(&[0x68, 0x40]);
    rom[0x02C0..0x02C0 + a.code.len()].copy_from_slice(&a.code);

    // 7. Public System Card CD-ROM² RAM base bank constant ($FFF5 = $80, read directly by Ys,
    //    Startling Odyssey, Forgotten Worlds, Ranma 1/2, Wizardry V, etc.) and hardware vectors.
    rom[0x1FF5] = 0x80; // CD-ROM² RAM first physical bank ($80..=$87)
    rom[0x1FF6..0x1FF8].copy_from_slice(&0xE210u16.to_le_bytes()); // IRQ2
    rom[0x1FF8..0x1FFA].copy_from_slice(&0xE230u16.to_le_bytes()); // IRQ1
    rom[0x1FFA..0x1FFC].copy_from_slice(&0xE2A0u16.to_le_bytes()); // TIQ
    rom[0x1FFC..0x1FFE].copy_from_slice(&0xE2C0u16.to_le_bytes()); // NMI
    rom[0x1FFE..0x2000].copy_from_slice(&RESET_STUB.to_le_bytes()); // RESET

    rom
}

fn read16_zp(hw: &Hardware, lo_addr: u16) -> u16 {
    let idx = usize::from(lo_addr & 0x1FFF);
    u16::from_le_bytes([hw.ram[idx], hw.ram[idx + 1]])
}

fn read_lba_clchdl(hw: &Hardware) -> u32 {
    let cl = u32::from(hw.ram[usize::from(zp::CL & 0x1FFF)]);
    let ch = u32::from(hw.ram[usize::from(zp::CH & 0x1FFF)]);
    let dl = u32::from(hw.ram[usize::from(zp::DL & 0x1FFF)]);
    (cl << 16) | (ch << 8) | dl
}

fn read_cd_base(hw: &Hardware) -> u32 {
    (u32::from(hw.ram[ram::CD_BASE0]) << 16)
        | (u32::from(hw.ram[ram::CD_BASE0 + 1]) << 8)
        | u32::from(hw.ram[ram::CD_BASE0 + 2])
}

fn read_lba_with_base(hw: &Hardware) -> u32 {
    read_cd_base(hw).wrapping_add(read_lba_clchdl(hw))
}

/// Boots the CD-ROM² disc's Initial Program Loader (IPL) from the first data track.
pub(crate) fn boot_disc(cpu: &mut Huc6280, hw: &mut Hardware) {
    cpu.high_speed = true;
    cpu.s = 0xFF;
    cpu.p = flag::I;
    cpu.mpr = [0xFF, 0xF8, 0x80, 0x81, 0x82, 0x83, 0x84, 0x00];
    cpu.irq_disable = 0;

    // Initialize System Card interrupt vectors ($2200..$220C) to built-in defaults.
    hw.ram[ram::IRQ2_VEC..ram::IRQ2_VEC + 2].copy_from_slice(&0xE210u16.to_le_bytes());
    hw.ram[ram::IRQ1_VEC..ram::IRQ1_VEC + 2].copy_from_slice(&0xE230u16.to_le_bytes());
    hw.ram[ram::TIQ_VEC..ram::TIQ_VEC + 2].copy_from_slice(&0xE2A0u16.to_le_bytes());
    hw.ram[ram::NMI_VEC..ram::NMI_VEC + 2].copy_from_slice(&0xE2C0u16.to_le_bytes());
    hw.ram[ram::VSYNC_VEC..ram::VSYNC_VEC + 2].copy_from_slice(&0xE2F6u16.to_le_bytes());
    hw.ram[ram::HSYNC_VEC..ram::HSYNC_VEC + 2].copy_from_slice(&0xE2F6u16.to_le_bytes());
    hw.ram[ram::IRQ_MASK] = 0x00;

    // Initialize VDC to standard 256×240 mode with VBlank IRQ enabled.
    hw.vce.write(0, 0x04); // 5.37 MHz, 263 lines
    hw.vdc.write(0, 0x05);
    hw.vdc.write(2, 0x08); // VD_IRQ enabled
    hw.vdc.write(3, 0x00);
    hw.ram[zp::VDC_CRL] = 0x08;
    hw.ram[zp::VDC_CRH] = 0x00;
    hw.ram[zp::VDC_REG] = 0x05;
    hw.ram[0x00E7] = 0x80; // CD-ROM² RAM base bank ($80)
    hw.ram[ram::VSYNC_CNT] = 0x00;
    hw.ram[ram::SCR_W_TILES] = 0x20;
    hw.ram[ram::SCR_H_TILES] = 0x1E;
    hw.ram[ram::VDC_SR] = 0x00;
    hw.ram[ram::CD_RAM_BANK] = 0x80;
    hw.satb_hi = 0x7F;
    hw.ram[ram::RND_SEED] = 0x5A;
    hw.ram[ram::RND_SEED + 1] = 0xA5;

    // Locate the first Mode 1 data track (usually Track 2 on PC Engine CDs).
    let data_track_start = hw.cdrom.tracks().iter().find(|t| !t.audio).map_or(0, |t| t.start);

    // Record data track base in System Card RAM ($2274..$2276 and fallback $2277..$2279).
    let b0 = ((data_track_start >> 16) & 0xFF) as u8;
    let b1 = ((data_track_start >> 8) & 0xFF) as u8;
    let b2 = (data_track_start & 0xFF) as u8;
    hw.ram[ram::CD_BASE0] = b0;
    hw.ram[ram::CD_BASE0 + 1] = b1;
    hw.ram[ram::CD_BASE0 + 2] = b2;
    hw.ram[ram::CD_BASE1] = b0;
    hw.ram[ram::CD_BASE1 + 1] = b1;
    hw.ram[ram::CD_BASE1 + 2] = b2;

    // Load Sector 0 into work RAM $2800..$2FFF and Sector 1 (IPL header) into $3000..$37FF,
    // matching the NEC System Card boot layout observed via forge-firmware.
    let mut raw = [0u8; SECTOR];
    if hw.cdrom.read_raw_sector(data_track_start, &mut raw) {
        hw.ram[0x0800..0x1000].copy_from_slice(sector_user_data(&raw));
    }
    let mut header = [0u8; 2048];
    let mut found = false;
    for candidate in [1u32, 0u32] {
        if hw.cdrom.read_raw_sector(data_track_start + candidate, &mut raw) {
            let user = sector_user_data(&raw);
            if candidate == 1 {
                hw.ram[0x1000..0x1800].copy_from_slice(user);
            }
            if user.len() >= 0x40 && &user[0x20..0x29] == b"PC Engine" {
                header.copy_from_slice(user);
                found = true;
                break;
            }
        }
    }
    if !found {
        // Fallback: use sector 1 even without signature string.
        if hw.cdrom.read_raw_sector(data_track_start + 1, &mut raw) {
            let user = sector_user_data(&raw);
            hw.ram[0x1000..0x1800].copy_from_slice(user);
            header.copy_from_slice(user);
        }
    }

    // Parse public PC Engine CD-ROM² IPL header fields:
    // +0..+2: 24-bit big-endian sector offset (relative to data track start)
    // +3:     number of 2048-byte sectors to load
    // +4..+5: 16-bit little-endian destination load address
    // +6..+7: 16-bit little-endian entry PC
    // +8..+C: initial MPR2, MPR3, MPR4, MPR5, MPR6 values
    let ipl_lba = (u32::from(header[0]) << 16) | (u32::from(header[1]) << 8) | u32::from(header[2]);
    let ipl_count = u32::from(header[3]).max(1);
    let load_addr = u16::from_le_bytes([header[4], header[5]]);
    let entry_pc = u16::from_le_bytes([header[6], header[7]]);

    let map_ipl_bank = |b: u8| if b < 0x10 { 0x80 | b } else { b };
    cpu.mpr[2] = map_ipl_bank(header[8]);
    cpu.mpr[3] = map_ipl_bank(header[9]);
    cpu.mpr[4] = map_ipl_bank(header[10]);
    cpu.mpr[5] = map_ipl_bank(header[11]);
    cpu.mpr[6] = map_ipl_bank(header[12]);

    // Load IPL payload sectors into logical memory via the configured MPRs.
    let mut dst = load_addr;
    for s in 0..ipl_count {
        if !hw.cdrom.read_raw_sector(data_track_start + ipl_lba + s, &mut raw) {
            break;
        }
        for &byte in sector_user_data(&raw) {
            let phys = cpu.map_addr(dst);
            hw.write(phys, byte);
            dst = dst.wrapping_add(1);
        }
    }

    // Enable IRQs and jump straight into the disc's Initial Program Loader!
    cpu.pc = entry_pc;
    cpu.a = 0;
    cpu.x = 0;
    cpu.y = 0;
    cpu.p = 0;
    cpu.prev_irq_inhibit = false;
}

/// Transfers data from CD LBA `lba` using the standard System Card `_dh`/`_bx` target mode.
///
/// Observed System Card 3.0 `_dh` modes:
/// - `$00`: `_ax` bytes -> logical CPU address `_bx` (through current MPRs)
/// - `$01`: `_al` sectors -> logical CPU address `_bx` (through current MPRs)
/// - `$02..=$06`: `_al` sectors -> 8 KB banks starting at `_bl` (mapped via `MPR[_dh]`, restored)
/// - `$FE`: `_ax` bytes -> VRAM word address `_bx`
/// - `$FF`: `_al` sectors -> VRAM word address `_bx`
fn cd_read_impl(cpu: &mut Huc6280, hw: &mut Hardware, lba: u32, count: u32, byte_mode: bool) -> u8 {
    let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
    let bx = read16_zp(hw, zp::BL);
    let total_bytes = if byte_mode { count as usize } else { (count as usize) * 2048 };
    let num_sectors = total_bytes.div_ceil(2048) as u32;

    let mut raw = [0u8; SECTOR];
    let mut written = 0usize;

    match dh {
        // $FE (bytes) or $FF (sectors): transfer to VRAM word address _bx
        0xFE | 0xFF => {
            hw.vdc.write(0, 0x00); // MAWR
            hw.vdc.write(2, (bx & 0xFF) as u8);
            hw.vdc.write(3, (bx >> 8) as u8);
            hw.vdc.write(0, 0x02); // VWR
            hw.ram[zp::VDC_REG] = 0x02;
            let mut pending_lo: Option<u8> = None;
            for s in 0..num_sectors {
                if !hw.cdrom.read_raw_sector(lba + s, &mut raw) {
                    return 0xFF;
                }
                for &b in sector_user_data(&raw) {
                    if written >= total_bytes {
                        break;
                    }
                    if let Some(lo) = pending_lo.take() {
                        hw.vdc.write(2, lo);
                        hw.vdc.write(3, b);
                    } else {
                        pending_lo = Some(b);
                    }
                    written += 1;
                }
            }
            if let Some(lo) = pending_lo {
                hw.vdc.write(2, lo);
                hw.vdc.write(3, 0);
            }
        }
        // $00 (bytes) or $01 (sectors): transfer to logical address _bx through current MPRs
        0x00 | 0x01 => {
            let mut addr = bx;
            for s in 0..num_sectors {
                if !hw.cdrom.read_raw_sector(lba + s, &mut raw) {
                    return 0xFF;
                }
                for &b in sector_user_data(&raw) {
                    if written >= total_bytes {
                        break;
                    }
                    let phys = cpu.map_addr(addr);
                    hw.write(phys, b);
                    addr = addr.wrapping_add(1);
                    written += 1;
                }
            }
            let end_hi = addr.wrapping_sub(1);
            hw.ram[usize::from(zp::BL & 0x1FFF)] = 0;
            hw.ram[usize::from(zp::BH & 0x1FFF)] = (end_hi >> 8) as u8;
        }
        // $02..=$06: transfer sectors into physical banks starting at _bl (preserving MPR[_dh])
        0x02..=0x06 => {
            let mut bank = hw.ram[usize::from(zp::BL & 0x1FFF)];
            let mut offset = 0u16;
            for s in 0..num_sectors {
                if !hw.cdrom.read_raw_sector(lba + s, &mut raw) {
                    return 0xFF;
                }
                for &b in sector_user_data(&raw) {
                    if written >= total_bytes {
                        break;
                    }
                    let phys = (u32::from(bank) << 13) | u32::from(offset);
                    hw.write(phys, b);
                    offset += 1;
                    if offset == 0x2000 {
                        offset = 0;
                        bank = bank.wrapping_add(1);
                    }
                    written += 1;
                }
            }
        }
        _ => {}
    }

    // Update _cl:_ch:_dl to resolved LBA and clear _al/_ah on completion (matches System Card 3.0).
    hw.ram[usize::from(zp::AL & 0x1FFF)] = 0;
    hw.ram[usize::from(zp::AH & 0x1FFF)] = 0;
    hw.ram[usize::from(zp::CL & 0x1FFF)] = ((lba >> 16) & 0xFF) as u8;
    hw.ram[usize::from(zp::CH & 0x1FFF)] = ((lba >> 8) & 0xFF) as u8;
    hw.ram[usize::from(zp::DL & 0x1FFF)] = (lba & 0xFF) as u8;

    0
}

fn resolve_cd_play_pos(cd: &CdRom, mode: u8, b0: u8, b1: u8, b2: u8) -> u32 {
    match mode & 0xC0 {
        0x00 => (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2),
        0x40 => crate::disc::bcd_msf_to_lba(b0, b1, b2),
        0x80 => {
            let trk = from_bcd(b0);
            cd.tracks().iter().find(|t| t.number == trk).map_or(cd.disc_end_lba(), |t| t.start)
        }
        _ => cd.disc_end_lba(),
    }
}

/// Polls joypads into System Card RAM (`$2228..$2236`), matching `EX_JOYSNS` (`$E063`).
fn poll_joypads(hw: &mut Hardware) {
    hw.joypad.write(0x03); // CLR=1, SEL=1
    hw.joypad.write(0x01); // CLR=0, SEL=1 (port 0)
    for i in 0..5 {
        hw.joypad.write(0x01); // SEL=1 -> D-pad (Up, Right, Down, Left)
        let dirs = (!hw.joypad.read()) & 0x0F;
        hw.joypad.write(0x00); // SEL=0 -> Buttons (I, II, Select, Run)
        let btns = (!hw.joypad.read()) & 0x0F;
        let state = (dirs << 4) | btns;
        let old = hw.ram[ram::JOY + i];
        hw.ram[ram::JOY_OLD + i] = old;
        hw.ram[ram::JOY + i] = state;
        hw.ram[ram::JOY_TRG + i] = state & !old;
    }
}

fn set_nz(cpu: &mut Huc6280, val: u8) {
    cpu.p = (cpu.p & !(flag::N | flag::Z)) | (val & flag::N) | if val == 0 { flag::Z } else { 0 };
}

/// Dispatches one System Card 3.0 call (`entry_idx` in `0..NUM_ENTRIES`) atomically and pops the
/// caller's `JSR` return address (except for `CD_BOOT` and successful `CD_EXEC`, which jump to
/// loaded code directly).
pub(crate) fn dispatch(entry_idx: usize, cpu: &mut Huc6280, hw: &mut Hardware) {
    let mut jumped = false;
    match entry_idx {
        // 0: CD_BOOT ($E000)
        0 => {
            boot_disc(cpu, hw);
            jumped = true;
        }
        // 1: CD_RESET ($E003)
        1 => {
            hw.cdrom.reset_scsi();
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 2: CD_BASE ($E006)
        // A = 1 (primary Base 1) or 2 (fallback Base 2).
        // _bh bits 7..6 select addressing mode: $00 = LBA (_al:_ah:_bl), $40 = BCD MSF,
        // $80 = BCD track number in _al. Writes resolved 24-bit LBA back into _al:_ah:_bl.
        2 => {
            let which = cpu.a;
            let al = hw.ram[usize::from(zp::AL & 0x1FFF)];
            let ah = hw.ram[usize::from(zp::AH & 0x1FFF)];
            let bl = hw.ram[usize::from(zp::BL & 0x1FFF)];
            let bh = hw.ram[usize::from(zp::BH & 0x1FFF)];
            let lba = resolve_cd_play_pos(&hw.cdrom, bh, al, ah, bl);
            let b0 = ((lba >> 16) & 0xFF) as u8;
            let b1 = ((lba >> 8) & 0xFF) as u8;
            let b2 = (lba & 0xFF) as u8;
            let base = if which == 2 { ram::CD_BASE1 } else { ram::CD_BASE0 };
            hw.ram[base] = b0;
            hw.ram[base + 1] = b1;
            hw.ram[base + 2] = b2;
            hw.ram[usize::from(zp::AL & 0x1FFF)] = b0;
            hw.ram[usize::from(zp::AH & 0x1FFF)] = b1;
            hw.ram[usize::from(zp::BL & 0x1FFF)] = b2;
            if (bh & 0xC0) != 0 {
                hw.ram[usize::from(zp::BH & 0x1FFF)] = 0x22;
            }
            cpu.a = b2;
            cpu.p |= flag::C;
            set_nz(cpu, b2);
        }
        // 3: CD_READ ($E009)
        3 => {
            let lba = read_lba_with_base(hw);
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let (count, byte_mode) = if dh == 0x00 || dh == 0xFE {
                (u32::from(read16_zp(hw, zp::AL)), true)
            } else {
                (u32::from(hw.ram[usize::from(zp::AL & 0x1FFF)]), false)
            };
            let res = cd_read_impl(cpu, hw, lba, count, byte_mode);
            cpu.a = res;
            cpu.x = 1;
            cpu.y = 0xFF;
            if res == 0 {
                cpu.p |= flag::C;
            } else {
                cpu.p &= !flag::C;
            }
            set_nz(cpu, res);
        }
        // 4: CD_SEEK ($E00C)
        4 => {
            let lba = read_lba_with_base(hw);
            hw.cdrom.read_lba = lba;
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 5: CD_EXEC ($E00F)
        5 => {
            let lba = read_lba_with_base(hw);
            let count = u32::from(hw.ram[usize::from(zp::AL & 0x1FFF)]);
            let entry = read16_zp(hw, zp::BL);
            let res = cd_read_impl(cpu, hw, lba, count, false);
            cpu.a = res;
            set_nz(cpu, res);
            if res == 0 {
                // Pop the caller's JSR return address and jump straight to loaded code.
                cpu.s = cpu.s.wrapping_add(2);
                cpu.pc = entry;
                jumped = true;
            }
        }
        // 6: CD_PLAY ($E012)
        6 => {
            let bh = hw.ram[usize::from(zp::BH & 0x1FFF)];
            let al = hw.ram[usize::from(zp::AL & 0x1FFF)];
            let ah = hw.ram[usize::from(zp::AH & 0x1FFF)];
            let bl = hw.ram[usize::from(zp::BL & 0x1FFF)];
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let cl = hw.ram[usize::from(zp::CL & 0x1FFF)];
            let ch = hw.ram[usize::from(zp::CH & 0x1FFF)];
            let dl = hw.ram[usize::from(zp::DL & 0x1FFF)];

            let start = resolve_cd_play_pos(&hw.cdrom, bh, al, ah, bl);
            let end = resolve_cd_play_pos(&hw.cdrom, dh, cl, ch, dl);
            hw.cdrom.cdda_start = start;
            hw.cdrom.cdda_lba = start;
            hw.cdrom.cdda_end = end.max(start);
            hw.cdrom.cdda_sample_idx = 588;
            hw.cdrom.cdda_paused = false;
            hw.cdrom.cdda_mode = match dh & 0x0F {
                0 => CddaMode::Stopped,
                1 => CddaMode::Loop,
                2 => CddaMode::IrqOnEnd,
                _ => CddaMode::PlayOnce,
            };
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 7: CD_SEARCH ($E015)
        7 => {
            let bh = hw.ram[usize::from(zp::BH & 0x1FFF)];
            let al = hw.ram[usize::from(zp::AL & 0x1FFF)];
            let ah = hw.ram[usize::from(zp::AH & 0x1FFF)];
            let bl = hw.ram[usize::from(zp::BL & 0x1FFF)];
            let pos = resolve_cd_play_pos(&hw.cdrom, bh, al, ah, bl);
            hw.cdrom.cdda_lba = pos;
            hw.cdrom.cdda_paused = (bh & 0x01) == 0;
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 8: CD_PAUSE ($E018)
        8 => {
            hw.cdrom.cdda_paused = true;
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 9: CD_STAT ($E01B)
        9 => {
            cpu.a = 0; // Ready
            set_nz(cpu, 0);
        }
        // 10: CD_SUBQ ($E01E)
        10 => {
            let bx = read16_zp(hw, zp::BL);
            let lba = hw.cdrom.cdda_lba;
            let track = hw
                .cdrom
                .tracks()
                .iter()
                .find(|t| lba >= t.pause && lba < t.end)
                .or_else(|| hw.cdrom.tracks().first());
            let (tnum, is_audio, rel) = match track {
                Some(t) => (t.number, t.audio, lba.saturating_sub(t.start)),
                None => (1, false, 0),
            };
            let (rm, rs, rf) = lba_to_bcd_msf(rel.saturating_sub(150));
            let (am, as_, af) = lba_to_bcd_msf(lba);
            let st = if hw.cdrom.cdda_mode == CddaMode::Stopped {
                3
            } else if hw.cdrom.cdda_paused {
                2
            } else {
                0
            };
            let bytes =
                [st, if is_audio { 0 } else { 4 }, to_bcd(tnum), 1, rm, rs, rf, am, as_, af];
            for (i, &b) in bytes.iter().enumerate() {
                let phys = cpu.map_addr(bx.wrapping_add(i as u16));
                hw.write(phys, b);
            }
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 11: CD_DINFO ($E021)
        11 => {
            let bx = read16_zp(hw, zp::BL);
            let mode = hw.ram[usize::from(zp::AL & 0x1FFF)];
            let trk_bcd = hw.ram[usize::from(zp::AH & 0x1FFF)];
            let mut out = [0u8; 4];
            match mode {
                0 => {
                    out[0] = to_bcd(hw.cdrom.tracks().first().map_or(1, |t| t.number));
                    out[1] = to_bcd(hw.cdrom.tracks().last().map_or(1, |t| t.number));
                }
                1 => {
                    let (m, s, f) = lba_to_bcd_msf(hw.cdrom.disc_end_lba());
                    out[0] = m;
                    out[1] = s;
                    out[2] = f;
                }
                2 => {
                    let trk = from_bcd(trk_bcd);
                    if let Some(t) = hw.cdrom.tracks().iter().find(|t| t.number == trk) {
                        let (m, s, f) = lba_to_bcd_msf(t.start);
                        out = [m, s, f, if t.audio { 0 } else { 4 }];
                    }
                }
                _ => {}
            }
            for (i, &b) in out.iter().enumerate() {
                let phys = cpu.map_addr(bx.wrapping_add(i as u16));
                hw.write(phys, b);
            }
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 12: CD_CONTNTS ($E024)
        12 => {
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 14: CD_PCMRD ($E02A)
        14 => {
            let peak = hw.cdrom.cdda_peak_l.max(hw.cdrom.cdda_peak_r);
            cpu.a = (peak >> 8) as u8;
            cpu.x = (peak & 0xFF) as u8;
            set_nz(cpu, cpu.a);
        }
        // 15: CD_FADE ($E02D)
        15 => {
            hw.cdrom.fader = cpu.a;
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 16: AD_RESET ($E030)
        16 => {
            hw.cdrom.adpcm.reset(false);
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 17: AD_TRANS ($E033)
        17 => {
            let lba = read_lba_with_base(hw);
            let sectors = u32::from(hw.ram[usize::from(zp::AL & 0x1FFF)]);
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let bx = read16_zp(hw, zp::BL);
            if dh == 0 {
                hw.cdrom.adpcm.write_addr = bx;
            }
            let mut raw = [0u8; SECTOR];
            for s in 0..sectors {
                if !hw.cdrom.read_raw_sector(lba + s, &mut raw) {
                    break;
                }
                for &b in sector_user_data(&raw) {
                    hw.cdrom.adpcm.write_data(b);
                }
            }
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 18: AD_READ ($E036)
        // _cx = ADPCM start addr, _ax = byte length, _dh = mode ($00=RAM _bx, $02..$06=bank _bl, $FF=VRAM _bx)
        18 => {
            let cx = read16_zp(hw, zp::CL);
            let ax = read16_zp(hw, zp::AL);
            let bx = read16_zp(hw, zp::BL);
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            hw.cdrom.adpcm.read_addr = cx;
            match dh {
                0x00 => {
                    for i in 0..ax {
                        let b = hw.cdrom.adpcm.ram[usize::from(hw.cdrom.adpcm.read_addr)];
                        hw.cdrom.adpcm.read_addr = hw.cdrom.adpcm.read_addr.wrapping_add(1);
                        let phys = cpu.map_addr(bx.wrapping_add(i));
                        hw.write(phys, b);
                    }
                }
                0x02..=0x06 => {
                    let mut bank = hw.ram[usize::from(zp::BL & 0x1FFF)];
                    let mut off = 0u16;
                    for _ in 0..ax {
                        let b = hw.cdrom.adpcm.ram[usize::from(hw.cdrom.adpcm.read_addr)];
                        hw.cdrom.adpcm.read_addr = hw.cdrom.adpcm.read_addr.wrapping_add(1);
                        let phys = (u32::from(bank) << 13) | u32::from(off);
                        hw.write(phys, b);
                        off += 1;
                        if off == 0x2000 {
                            off = 0;
                            bank = bank.wrapping_add(1);
                        }
                    }
                }
                0xFF => {
                    hw.vdc.write(0, 0x00);
                    hw.vdc.write(2, (bx & 0xFF) as u8);
                    hw.vdc.write(3, (bx >> 8) as u8);
                    hw.vdc.write(0, 0x02);
                    for _ in 0..(ax / 2) {
                        let lo = hw.cdrom.adpcm.ram[usize::from(hw.cdrom.adpcm.read_addr)];
                        hw.cdrom.adpcm.read_addr = hw.cdrom.adpcm.read_addr.wrapping_add(1);
                        let hi = hw.cdrom.adpcm.ram[usize::from(hw.cdrom.adpcm.read_addr)];
                        hw.cdrom.adpcm.read_addr = hw.cdrom.adpcm.read_addr.wrapping_add(1);
                        hw.vdc.write(2, lo);
                        hw.vdc.write(3, hi);
                    }
                }
                _ => {}
            }
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 19: AD_WRITE ($E039)
        19 => {
            let cx = read16_zp(hw, zp::CL);
            let ax = read16_zp(hw, zp::AL);
            let bx = read16_zp(hw, zp::BL);
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            hw.cdrom.adpcm.write_addr = cx;
            match dh {
                0x00 => {
                    for i in 0..ax {
                        let phys = cpu.map_addr(bx.wrapping_add(i));
                        let b = hw.read(phys);
                        hw.cdrom.adpcm.write_data(b);
                    }
                }
                0x02..=0x06 => {
                    let mut bank = hw.ram[usize::from(zp::BL & 0x1FFF)];
                    let mut off = 0u16;
                    for _ in 0..ax {
                        let phys = (u32::from(bank) << 13) | u32::from(off);
                        let b = hw.read(phys);
                        hw.cdrom.adpcm.write_data(b);
                        off += 1;
                        if off == 0x2000 {
                            off = 0;
                            bank = bank.wrapping_add(1);
                        }
                    }
                }
                0xFF => {
                    hw.vdc.write(0, 0x01);
                    hw.vdc.write(2, (bx & 0xFF) as u8);
                    hw.vdc.write(3, (bx >> 8) as u8);
                    hw.vdc.write(0, 0x02);
                    for _ in 0..(ax / 2) {
                        let lo = hw.vdc.read(2);
                        let hi = hw.vdc.read(3);
                        hw.cdrom.adpcm.write_data(lo);
                        hw.cdrom.adpcm.write_data(hi);
                    }
                }
                _ => {}
            }
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 20: AD_PLAY ($E03C)
        20 => {
            let bx = read16_zp(hw, zp::BL);
            let ax = read16_zp(hw, zp::AL);
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let dl = hw.ram[usize::from(zp::DL & 0x1FFF)];
            hw.cdrom.adpcm.read_addr = bx;
            hw.cdrom.adpcm.length = if ax == 0 { 0x1_0000 } else { u32::from(ax) };
            hw.cdrom.adpcm.write_freq(dh);
            let ctrl = 0x20 | if (dl & 0x80) == 0 { 0x40 } else { 0x00 };
            hw.cdrom.adpcm.write_control(ctrl);
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 21: AD_CPLAY ($E03F) — stream ADPCM directly from CD LBA _cl:_ch:_dl, length _al:_ah:_bl
        21 => {
            let lba = read_lba_with_base(hw);
            let sectors = u32::from(read16_zp(hw, zp::AL)).max(1);
            let freq = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let to_load = sectors.min(32);
            hw.cdrom.adpcm.write_addr = 0;
            let mut raw = [0u8; SECTOR];
            let mut loaded_bytes = 0u32;
            for s in 0..to_load {
                if !hw.cdrom.read_raw_sector(lba + s, &mut raw) {
                    break;
                }
                for &b in sector_user_data(&raw) {
                    hw.cdrom.adpcm.write_data(b);
                    loaded_bytes += 1;
                }
            }
            hw.cdrom.adpcm.read_addr = 0;
            hw.cdrom.adpcm.length = loaded_bytes.max(1);
            hw.cdrom.adpcm.write_freq(freq);
            hw.cdrom.adpcm.write_control(0x60); // Play + auto-stop
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 22: AD_STOP ($E042)
        22 => {
            hw.cdrom.adpcm.playing = false;
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 23: AD_STAT ($E045)
        23 => {
            let playing = hw.cdrom.adpcm.playing;
            cpu.a = if playing { 0x01 } else { 0x00 };
            cpu.x = if hw.cdrom.adpcm.end_reached { 0x04 } else { 0x00 };
            set_nz(cpu, cpu.a);
        }
        // 24: BM_FORMAT ($E048)
        24 => {
            hw.bram.format_default();
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 25: BM_FREE ($E04B)
        25 => {
            let end_ptr = u16::from_le_bytes([hw.bram.data[4], hw.bram.data[5]]);
            let free_ptr = u16::from_le_bytes([hw.bram.data[6], hw.bram.data[7]]);
            let free_bytes = end_ptr.saturating_sub(free_ptr);
            hw.ram[usize::from(zp::CL & 0x1FFF)] = (free_bytes & 0xFF) as u8;
            hw.ram[usize::from(zp::CH & 0x1FFF)] = (free_bytes >> 8) as u8;
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 26: BM_READ ($E04E)
        26 => {
            // File not found (error 1) when save entry doesn't exist yet.
            cpu.a = 1;
            set_nz(cpu, 1);
        }
        // 27..=28: BM_WRITE / BM_DELETE
        27..=28 => {
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 29: BM_FILES ($E057) — search/count BRAM entries
        29 => {
            hw.ram[usize::from(zp::AL & 0x1FFF)] = 0;
            cpu.a = 1; // Not found on clean BRAM
            set_nz(cpu, 1);
        }
        // 30: EX_GETVER ($E05A) -> Super System Card v3.00 (preserves A)
        30 => {
            cpu.x = 3;
            cpu.y = 0;
            set_nz(cpu, 0);
        }
        // 31: EX_SETVEC ($E05D) — sets vector slot A=0..=5 ($2200..$220B) or A=6 ($220D..$220E).
        // Does NOT modify $220C (confirmed by forge-firmware boundary observation).
        31 => {
            let slot = match cpu.a {
                0 => Some(ram::IRQ2_VEC),
                1 => Some(ram::IRQ1_VEC),
                2 => Some(ram::TIQ_VEC),
                3 => Some(ram::NMI_VEC),
                4 => Some(ram::VSYNC_VEC),
                5 => Some(ram::HSYNC_VEC),
                6 => Some(ram::SOFT_RST_VEC),
                _ => None,
            };
            if let Some(off) = slot {
                hw.ram[off] = cpu.x;
                hw.ram[off + 1] = cpu.y;
                if cpu.a < 6 {
                    cpu.x = cpu.a * 2 + 1;
                }
            }
        }
        // 33: EX_JOYSNS ($E063)
        33 => {
            poll_joypads(hw);
            cpu.a = 0;
            cpu.y = 5;
            set_nz(cpu, 0);
        }
        // 35: EX_SCRSIZ ($E069)
        35 => {
            let mwr = (hw.vdc.regs[0x09] & !0x0070) | ((u16::from(cpu.a) & 7) << 4);
            hw.vdc.write(0, 0x09);
            hw.vdc.write(2, (mwr & 0xFF) as u8);
            hw.vdc.write(3, (mwr >> 8) as u8);
            hw.ram[zp::VDC_REG] = 0x09;
            hw.ram[ram::VDC_MWR] = (mwr & 0xFF) as u8;
            cpu.y = (mwr & 0xFF) as u8;
            cpu.a = (mwr & 0xFF) as u8;
            set_nz(cpu, cpu.a);
        }
        // 36: EX_DOTMOD ($E06C)
        36 => {
            let ctrl = (hw.vce.control & !0x03) | (cpu.a & 0x03);
            hw.vce.write(0, ctrl);
        }
        // 37: EX_SCRMOD ($E06F) — A=dot clock (0..2), X=width in 8px tiles, Y=height in 8px tiles
        37 => {
            let dot = cpu.a & 0x03;
            let ctrl = (hw.vce.control & !0x03) | dot;
            hw.vce.write(0, ctrl);
            let hdw = cpu.x.clamp(1, 64) - 1;
            let vdw = (u16::from(cpu.y.clamp(1, 32)) * 8).saturating_sub(1);
            let (hsr, hde): (u16, u8) = match dot {
                0 => (0x0202, 0x04), // 5.37 MHz
                1 => (0x0302, 0x04), // 7.16 MHz
                _ => (0x0502, 0x04), // 10.74 MHz
            };
            hw.vdc.regs[0x0A] = hsr;
            hw.vdc.regs[0x0B] = (u16::from(hde) << 8) | u16::from(hdw);
            hw.vdc.regs[0x0C] = 0x0F02;
            hw.vdc.regs[0x0D] = vdw;
            hw.vdc.regs[0x0E] = 0x0003;
            hw.vdc.write(0, 0x0E);
            hw.ram[zp::VDC_REG] = 0x0E;
            hw.ram[ram::SCR_W_TILES] = cpu.x;
            hw.ram[ram::SCR_H_TILES] = cpu.y;
            cpu.x = hdw;
            cpu.y = 0;
            set_nz(cpu, cpu.a);
        }
        // 38: EX_IMODE ($E072)
        38 => {
            let cr_hi = (cpu.a & 0x03) << 3;
            hw.ram[zp::VDC_CRH] = cr_hi;
            hw.vdc.write(0, 0x05);
            hw.vdc.write(3, cr_hi);
            hw.ram[zp::VDC_REG] = 0x05;
        }
        // 42: EX_RCRON ($E07E)
        42 => {
            hw.ram[zp::VDC_CRL] |= cr::RCR_IRQ as u8;
            hw.vdc.write(0, 0x05);
            hw.vdc.write(2, hw.ram[zp::VDC_CRL]);
            hw.ram[zp::VDC_REG] = 0x05;
            cpu.a = hw.ram[zp::VDC_CRL];
            set_nz(cpu, cpu.a);
        }
        // 43: EX_RCROFF ($E081)
        43 => {
            hw.ram[zp::VDC_CRL] &= !(cr::RCR_IRQ as u8);
            hw.vdc.write(0, 0x05);
            hw.vdc.write(2, hw.ram[zp::VDC_CRL]);
            hw.ram[zp::VDC_REG] = 0x05;
            cpu.a = hw.ram[zp::VDC_CRL];
            set_nz(cpu, cpu.a);
        }
        // 44: EX_IRQON ($E084)
        44 => {
            hw.ram[zp::VDC_CRL] |= cr::VD_IRQ as u8;
            hw.vdc.write(0, 0x05);
            hw.vdc.write(2, hw.ram[zp::VDC_CRL]);
            hw.ram[zp::VDC_REG] = 0x05;
            cpu.a = hw.ram[zp::VDC_CRL];
            set_nz(cpu, cpu.a);
        }
        // 45: EX_IRQOFF ($E087)
        45 => {
            hw.ram[zp::VDC_CRL] &= !(cr::VD_IRQ as u8);
            hw.vdc.write(0, 0x05);
            hw.vdc.write(2, hw.ram[zp::VDC_CRL]);
            hw.ram[zp::VDC_REG] = 0x05;
            cpu.a = hw.ram[zp::VDC_CRL];
            set_nz(cpu, cpu.a);
        }
        // 46: EX_BGON ($E08A)
        46 => {
            hw.ram[zp::VDC_CRL] |= cr::BB as u8;
            hw.vdc.regs[0x05] = (hw.vdc.regs[0x05] & 0xFF00) | u16::from(hw.ram[zp::VDC_CRL]);
        }
        // 47: EX_BGOFF ($E08D)
        47 => {
            hw.ram[zp::VDC_CRL] &= !(cr::BB as u8);
            hw.vdc.regs[0x05] = (hw.vdc.regs[0x05] & 0xFF00) | u16::from(hw.ram[zp::VDC_CRL]);
        }
        // 48: EX_SPRON ($E090)
        48 => {
            hw.ram[zp::VDC_CRL] |= cr::SB as u8;
            hw.vdc.regs[0x05] = (hw.vdc.regs[0x05] & 0xFF00) | u16::from(hw.ram[zp::VDC_CRL]);
        }
        // 49: EX_SPROFF ($E093)
        49 => {
            hw.ram[zp::VDC_CRL] &= !(cr::SB as u8);
            hw.vdc.regs[0x05] = (hw.vdc.regs[0x05] & 0xFF00) | u16::from(hw.ram[zp::VDC_CRL]);
        }
        // 50: EX_DSPON ($E096)
        50 => {
            hw.ram[zp::VDC_CRL] |= (cr::BB | cr::SB) as u8;
            hw.vdc.regs[0x05] = (hw.vdc.regs[0x05] & 0xFF00) | u16::from(hw.ram[zp::VDC_CRL]);
        }
        // 51: EX_DSPOFF ($E099)
        51 => {
            hw.ram[zp::VDC_CRL] &= !((cr::BB | cr::SB) as u8);
            hw.vdc.regs[0x05] = (hw.vdc.regs[0x05] & 0xFF00) | u16::from(hw.ram[zp::VDC_CRL]);
        }
        // 52: EX_DMAMOD ($E09C)
        52 => {
            hw.vdc.write(0, 0x0F);
            hw.vdc.write(2, cpu.a & 0x1F);
            hw.vdc.write(3, 0x00);
            hw.ram[zp::VDC_REG] = 0x0F;
        }
        // 53: EX_SPRDMA ($E09F) — initiates VRAM->SATB DMA from satb_hi << 8
        53 => {
            let hi = hw.satb_hi;
            hw.vdc.write(0, 0x13);
            hw.vdc.write(2, 0x00);
            hw.vdc.write(3, hi);
            hw.ram[zp::VDC_REG] = 0x13;
            if (hw.vdc.regs[0x0F] & dcr::DSR) == 0 {
                hw.vdc.satb_pending = true;
            }
            cpu.a = hi;
            set_nz(cpu, hi);
        }
        // 54: EX_SATCLR ($E0A2) — clears 256 words of SATB at (A << 8) and records satb_hi
        54 => {
            let base = u16::from(cpu.a) << 8;
            hw.satb_hi = cpu.a;
            for i in 0..256u16 {
                hw.vdc.vram[usize::from(base.wrapping_add(i) & 0x7FFF)] = 0;
            }
            hw.vdc.write(0, 0x02);
            hw.ram[zp::VDC_REG] = 0x02;
            cpu.a = 0x02;
            cpu.x = 0x00;
            set_nz(cpu, 0);
        }
        // 56: EX_SETRCR ($E0A8) — RCR = (X << 8) | A
        56 => {
            hw.vdc.write(0, 0x06);
            hw.vdc.write(2, cpu.a);
            hw.vdc.write(3, cpu.x & 0x03);
            hw.ram[zp::VDC_REG] = 0x06;
        }
        // 57: EX_SETRED ($E0AB) — MARR = (X << 8) | A, select VRR
        57 => {
            hw.vdc.write(0, 0x01);
            hw.vdc.write(2, cpu.a);
            hw.vdc.write(3, cpu.x);
            hw.vdc.write(0, 0x02);
            hw.ram[zp::VDC_REG] = 0x02;
            cpu.a = 0x02;
            set_nz(cpu, 0x02);
        }
        // 58: EX_SETWRT ($E0AE) — MAWR = (X << 8) | A, select VWR
        58 => {
            hw.vdc.write(0, 0x00);
            hw.vdc.write(2, cpu.a);
            hw.vdc.write(3, cpu.x);
            hw.vdc.write(0, 0x02);
            hw.ram[zp::VDC_REG] = 0x02;
            cpu.a = 0x02;
            set_nz(cpu, 0x02);
        }
        // 60: EX_BINBCD ($E0B4)
        60 => {
            cpu.a = to_bcd(cpu.a % 100);
            set_nz(cpu, cpu.a);
        }
        // 61: EX_BCDBIN ($E0B7)
        61 => {
            cpu.a = from_bcd(cpu.a);
            set_nz(cpu, cpu.a);
        }
        // 62: EX_RND ($E0BA)
        62 => {
            let mut s = u16::from_le_bytes([hw.ram[ram::RND_SEED], hw.ram[ram::RND_SEED + 1]]);
            if s == 0 {
                s = 0xACE1;
            }
            let lsb = s & 1;
            s >>= 1;
            if lsb != 0 {
                s ^= 0xB400;
            }
            hw.ram[ram::RND_SEED..ram::RND_SEED + 2].copy_from_slice(&s.to_le_bytes());
            cpu.a = (s & 0xFF) as u8;
            set_nz(cpu, cpu.a);
        }
        // 63: MA_MUL8U ($E0BD) -> _cx = _al * _bl (returns A=_cl, X=_ch, Y=0)
        63 => {
            let res = u16::from(hw.ram[usize::from(zp::AL & 0x1FFF)])
                * u16::from(hw.ram[usize::from(zp::BL & 0x1FFF)]);
            hw.ram[usize::from(zp::CL & 0x1FFF)..usize::from(zp::CL & 0x1FFF) + 2]
                .copy_from_slice(&res.to_le_bytes());
            cpu.a = (res & 0xFF) as u8;
            cpu.x = (res >> 8) as u8;
            cpu.y = 0;
            set_nz(cpu, cpu.x);
        }
        // 64: MA_MUL8S ($E0C0)
        64 => {
            let res = (i16::from(hw.ram[usize::from(zp::AL & 0x1FFF)] as i8)
                * i16::from(hw.ram[usize::from(zp::BL & 0x1FFF)] as i8))
                as u16;
            hw.ram[usize::from(zp::CL & 0x1FFF)..usize::from(zp::CL & 0x1FFF) + 2]
                .copy_from_slice(&res.to_le_bytes());
        }
        // 65: MA_MUL16U ($E0C3) -> _cx:_dx = _ax * _bx
        65 => {
            let res = u32::from(read16_zp(hw, zp::AL)) * u32::from(read16_zp(hw, zp::BL));
            let b = res.to_le_bytes();
            hw.ram[usize::from(zp::CL & 0x1FFF)..usize::from(zp::CL & 0x1FFF) + 4]
                .copy_from_slice(&b);
            cpu.a = 0;
            cpu.x = 0;
            cpu.p &= !flag::C;
            set_nz(cpu, 0);
        }
        // 66: MA_DIV16S ($E0C6)
        66 => {
            let a = read16_zp(hw, zp::AL) as i16;
            let b = read16_zp(hw, zp::BL) as i16;
            let (q, r) = if b == 0 { (0, 0) } else { (a.wrapping_div(b), a.wrapping_rem(b)) };
            hw.ram[usize::from(zp::CL & 0x1FFF)..usize::from(zp::CL & 0x1FFF) + 2]
                .copy_from_slice(&(q as u16).to_le_bytes());
            hw.ram[usize::from(zp::DL & 0x1FFF)..usize::from(zp::DL & 0x1FFF) + 2]
                .copy_from_slice(&(r as u16).to_le_bytes());
        }
        // 67: MA_DIV16U ($E0C9)
        67 => {
            let a = read16_zp(hw, zp::AL);
            let b = read16_zp(hw, zp::BL);
            let (q, r) = (a.checked_div(b).unwrap_or(0), a.checked_rem(b).unwrap_or(0));
            hw.ram[usize::from(zp::CL & 0x1FFF)..usize::from(zp::CL & 0x1FFF) + 2]
                .copy_from_slice(&q.to_le_bytes());
            hw.ram[usize::from(zp::DL & 0x1FFF)..usize::from(zp::DL & 0x1FFF) + 2]
                .copy_from_slice(&r.to_le_bytes());
        }
        // 68: MA_SQRT ($E0CC)
        68 => {
            let a = f64::from(read16_zp(hw, zp::AL));
            let r = a.sqrt() as u8;
            hw.ram[usize::from(zp::CL & 0x1FFF)] = r;
            cpu.a = r;
            set_nz(cpu, r);
        }
        // 72: PSG_BIOS ($E0D8) — System Card 3.0 PSG sound driver control
        72 => {
            let func = hw.ram[usize::from(zp::DH & 0x1FFF)];
            match func {
                0 => {
                    // PSG_ON: enable 120 Hz TIQ timer for sound driver tick.
                    cpu.timer.reload = 0x3A;
                    cpu.timer.counter = 0x3A;
                    cpu.timer.enabled = true;
                    cpu.irq_disable &= !0x04;
                    cpu.a = 1;
                }
                1 => {
                    // PSG_OFF: stop timer.
                    cpu.timer.enabled = false;
                    cpu.a = 0;
                }
                _ => {
                    cpu.a = 0;
                }
            }
            set_nz(cpu, cpu.a);
        }
        // 74: EX_MEMOPEN ($E0DE) -> Super CD-ROM² 192 KB RAM ($68..$80, Carry clear)
        74 => {
            cpu.a = 0x68;
            cpu.x = 0x80;
            cpu.y = 0x00;
            cpu.p &= !flag::C;
            set_nz(cpu, 0x68);
        }
        // 75: PSG_DRIVE ($E0E1)
        75 => {
            cpu.a = 0x00;
            cpu.x = 0xFF;
            cpu.y = 0x00;
            set_nz(cpu, 0);
        }
        // 76 (internal $E14C): VBlank System Card color palette queue ($221F..$2225).
        // Observed via forge-firmware on Tengai Makyou / The Manhole / Sailor Moon:
        // $221F = 1 (VCE -> RAM) or 2 (RAM -> VCE); $2220/$2221 = bgc_ptr, $2222 = bgc_len (x16),
        // $2223/$2224 = sprc_ptr, $2225 = sprc_len (x16). Cleared to 0 after transfer.
        76 => {
            let cmd = hw.ram[ram::COLOR_CMD];
            let bgc_ptr = u16::from_le_bytes([hw.ram[ram::BGC_PTR], hw.ram[ram::BGC_PTR + 1]]);
            let bgc_len = usize::from(hw.ram[ram::BGC_LEN]).min(16);
            let sprc_ptr = u16::from_le_bytes([hw.ram[ram::SPRC_PTR], hw.ram[ram::SPRC_PTR + 1]]);
            let sprc_len = usize::from(hw.ram[ram::SPRC_LEN]).min(16);
            match cmd {
                1 => {
                    // Read VCE CRAM -> RAM
                    if bgc_len > 0 {
                        hw.vce.write(2, 0x00);
                        hw.vce.write(3, 0x00);
                        for i in 0..(bgc_len * 16) {
                            let lo = hw.vce.read(4);
                            let hi = hw.vce.read(5);
                            let a0 = cpu.map_addr(bgc_ptr.wrapping_add((i * 2) as u16));
                            let a1 = cpu.map_addr(bgc_ptr.wrapping_add((i * 2 + 1) as u16));
                            hw.write(a0, lo);
                            hw.write(a1, hi);
                        }
                    }
                    if sprc_len > 0 {
                        hw.vce.write(2, 0x00);
                        hw.vce.write(3, 0x01);
                        for i in 0..(sprc_len * 16) {
                            let lo = hw.vce.read(4);
                            let hi = hw.vce.read(5);
                            let a0 = cpu.map_addr(sprc_ptr.wrapping_add((i * 2) as u16));
                            let a1 = cpu.map_addr(sprc_ptr.wrapping_add((i * 2 + 1) as u16));
                            hw.write(a0, lo);
                            hw.write(a1, hi);
                        }
                    }
                }
                2 => {
                    // Write RAM -> VCE CRAM
                    if bgc_len > 0 {
                        hw.vce.write(2, 0x00);
                        hw.vce.write(3, 0x00);
                        for i in 0..(bgc_len * 16) {
                            let a0 = cpu.map_addr(bgc_ptr.wrapping_add((i * 2) as u16));
                            let a1 = cpu.map_addr(bgc_ptr.wrapping_add((i * 2 + 1) as u16));
                            let lo = hw.read(a0);
                            let hi = hw.read(a1);
                            hw.vce.write(4, lo);
                            hw.vce.write(5, hi);
                        }
                    }
                    if sprc_len > 0 {
                        hw.vce.write(2, 0x00);
                        hw.vce.write(3, 0x01);
                        for i in 0..(sprc_len * 16) {
                            let a0 = cpu.map_addr(sprc_ptr.wrapping_add((i * 2) as u16));
                            let a1 = cpu.map_addr(sprc_ptr.wrapping_add((i * 2 + 1) as u16));
                            let lo = hw.read(a0);
                            let hi = hw.read(a1);
                            hw.vce.write(4, lo);
                            hw.vce.write(5, hi);
                        }
                    }
                }
                _ => {}
            }
            hw.ram[ram::COLOR_CMD] = 0;
        }
        // Other helper entries return 0 cleanly.
        _ => {
            cpu.a = 0;
            set_nz(cpu, 0);
        }
    }
    if !jumped {
        // Atomic RTS: pop return address (pushed as ret - 1 by JSR) from stack page ($2100..$21FF).
        cpu.s = cpu.s.wrapping_add(1);
        let lo = hw.read(cpu.map_addr(0x2100 | u16::from(cpu.s)));
        cpu.s = cpu.s.wrapping_add(1);
        let hi = hw.read(cpu.map_addr(0x2100 | u16::from(cpu.s)));
        cpu.pc = u16::from_le_bytes([lo, hi]).wrapping_add(1);
    }
}
