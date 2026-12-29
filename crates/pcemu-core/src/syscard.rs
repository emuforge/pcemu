//! Open-source NEC Super System Card 3.0 BIOS replacement.
//!
//! Written from public PC Engine CD-ROM² System Card ABI documentation (`$E000`–`$E0E3` jump
//! table, zero-page `_al`–`_dh` pseudo-registers at `$20F8`–`$20FF`, and `$2200` RAM vectors)
//! and validated via `forge-firmware` boundary watching. Contains zero bytes from NEC/Hudson's
//! System Card ROM.

use pce_huc6280::{Bus, Huc6280, flag};

use crate::cdrom::{CdRom, CddaMode};
use crate::console::Hardware;
use crate::disc::{SECTOR, from_bcd, lba_to_bcd_msf, sector_user_data, sectors_to_bcd_msf, to_bcd};
use crate::font;
use crate::grp_bios;
use crate::psg_driver;
use crate::vdc::{cr, dcr};

/// Total number of `$E000` System Card 3.0 jump-table entries (`$E000`..=`$E0E6`, including
/// `$E0E4` `EX_COLORCMD` at entry 76).
pub const NUM_ENTRIES: usize = 77;
/// Logical base address of the built-in stub `RTS` instructions (`$E100`..`$E14C`).
pub const STUB_BASE: u16 = 0xE100;
/// Physical address of `STUB_BASE` in System Card bank `$00`.
pub const STUB_PHYS_BASE: u32 = 0x00_0100;
/// Logical address of the built-in paced `CD_READ` VBlank-yield stub (`$E1FC`).
pub const CD_WAIT_STUB: u16 = 0xE1FC;
/// Physical address of `CD_WAIT_STUB` in System Card bank `$00` (`<= RESET_STUB_PHYS`).
pub const CD_WAIT_STUB_PHYS: u32 = 0x00_01FC;
/// Built-in default IRQ2 body address (post-dispatch, safe for games to chain to).
const IRQ2_BUILTIN: u16 = 0xE224;
/// Built-in default IRQ1 body address (post-dispatch, safe for games to chain to via saved `$2202`).
const IRQ1_BUILTIN: u16 = 0xE420;
/// Built-in default TIQ body address (post-dispatch, safe for games to chain to via saved `$2204`).
const TIQ_BUILTIN: u16 = 0xE720;
/// Built-in default NMI body address (post-dispatch, safe for games to chain to).
const NMI_BUILTIN: u16 = 0xE2D4;

/// Logical address of the built-in `RESET` boot stub (`$E200`).
pub const RESET_STUB: u16 = 0xE200;
/// Physical address of `RESET_STUB` in System Card bank `$00`.
pub const RESET_STUB_PHYS: u32 = 0x00_0200;

/// Zero-page System Card variables and pseudo-registers (in bank `$F8` / logical `$2000..$20FF`).
mod zp {
    pub const VDC_CRL: usize = 0x00F3;
    pub const VDC_CRH: usize = 0x00F4;
    pub const IRQ_MASK: usize = 0x00F5;
    pub const VDC_SR: usize = 0x00F6;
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
    pub const SAT_ADR: usize = 0x0214;
    pub const SPR_IDX: usize = 0x0216;
    pub const SPR_BUF: usize = 0x0217;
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
    pub const VDC_DCR: usize = 0x0243;
    pub const DOT_CLOCK: usize = 0x0244;
    pub const SCR_W_TILES: usize = 0x0245;
    pub const SCR_H_TILES: usize = 0x0246;
    pub const VDC_SR: usize = 0x0249;
    pub const RND_SEED: usize = 0x0249;
    pub const CD_BASE0: usize = 0x0274;
    pub const CD_BASE1: usize = 0x0277;
    pub const SOFT_RST_VEC: usize = 0x0284;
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

    // 1. $E000..=$E0E6 jump table -> JMP ($E100 + idx) (77 entries including $E0E4 EX_COLORCMD).
    for idx in 0..NUM_ENTRIES {
        let off = idx * 3;
        let target = STUB_BASE + idx as u16;
        rom[off] = 0x4C; // JMP abs
        rom[off + 1..off + 3].copy_from_slice(&target.to_le_bytes());
        rom[0x0100 + idx] = 0x60; // RTS (intercepted before execution)
    }

    // Native HuC6280 EX_VSYNC ($E07B, entry 41) at $E300:
    // Ensures VD_IRQ ($08) is enabled in $20F3 and VDC CR ($05) (observed via forge-firmware on
    // Cosmic Fantasy 4 after EX_IRQOFF), enables IRQs, and waits for $2241 to increment.
    let vsync_off = 41 * 3;
    let mut av = Asm::new();
    av.emit(&[0xAD, 0xF3, 0x20, 0x89, 0x08]); // LDA $20F3; BIT #$08
    let already_on = av.branch(0xD0); // BNE wait_init
    av.emit(&[
        0x09, 0x08, // ORA #$08
        0x8D, 0xF3, 0x20, // STA $20F3
        0x03, 0x05, // ST0 #$05
        0x8D, 0x02, 0x00, // STA $0002
        0xAD, 0xF7, 0x20, // LDA $20F7
        0x8D, 0x00, 0x00, // STA $0000
    ]);
    av.patch(already_on);
    av.emit(&[
        0x58, // CLI
        0xAD, 0x41, 0x22, // LDA $2241
        0xCD, 0x41, 0x22, // CMP $2241 (exits with A = old $2241 and N=1, Z=0, C=0)
        0xF0, 0xFB, // BEQ -5
        0x60, // RTS
    ]);
    debug_assert!(av.code.len() <= 0x40);
    rom[0x0300..0x0300 + av.code.len()].copy_from_slice(&av.code);
    rom[vsync_off + 1..vsync_off + 3].copy_from_slice(&0xE300u16.to_le_bytes());

    // Indirect JSR trampolines at $E2F0 (HSync), $E2F3 (VSync), and $E2F6 (default RTS).
    rom[0x02F0..0x02F3].copy_from_slice(&[0x6C, 0x0A, 0x22]); // JMP ($220A)
    rom[0x02F3..0x02F6].copy_from_slice(&[0x6C, 0x08, 0x22]); // JMP ($2208)
    rom[0x02F6] = 0x60; // RTS

    // Paced CD_READ VBlank-yield loop at $E1FC: NOP; BRA -3 (intercepted at $E1FC once
    // `cd_read_wait_frames == 0`, allowing IRQ1/VSync/TIQ to run naturally while waiting).
    rom[0x01FC] = 0xEA; // NOP
    rom[0x01FD] = 0x80; // BRA -3
    rom[0x01FE] = 0xFD;

    // 2. $E200: RESET stub (intercepted before execution; falls through to BRA -2 if boot fails).
    rom[0x0200] = 0xEA;
    rom[0x0201] = 0x80;
    rom[0x0202] = 0xFE;

    // 3. $E210: IRQ2 handler -> if ($20F5 & $01) != 0 && $2201 < $E0 { JMP ($2200) } else { RTI }
    //    Built-in chain target at $E224 is `RTI`.
    let mut a = Asm::new();
    a.emit(&[0x48, 0xAD, 0xF5, 0x20, 0x29, 0x01]); // PHA; LDA $20F5; AND #$01
    let b1 = a.branch(0xF0); // BEQ default
    a.emit(&[0xAD, 0x01, 0x22, 0xC9, 0xE0]); // LDA $2201; CMP #$E0
    let b2 = a.branch(0xB0); // BCS default
    a.emit(&[0x68, 0x6C, 0x00, 0x22]); // PLA; JMP ($2200)
    a.patch(b1);
    a.patch(b2);
    a.emit(&[0x68, 0x40]); // PLA; RTI
    debug_assert_eq!(0xE210 + a.code.len() as u16 - 1, IRQ2_BUILTIN);
    rom[0x0210..0x0210 + a.code.len()].copy_from_slice(&a.code);

    // 4. $E400: IRQ1 dispatcher -> jumps to user ($2202) if enabled and in RAM, else jumps to
    //    built-in IRQ1 body at $E420 (IRQ1_BUILTIN). Putting $E420 in $2202 at boot allows games
    //    like A.III. - A Ressha de Ikou III to save $2202 before EX_SETVEC and chain to it without
    //    recursing back into their own user handler.
    let mut a = Asm::new();
    a.emit(&[0x48, 0xAD, 0xF5, 0x20, 0x29, 0x02]); // PHA; LDA $20F5; AND #$02
    let skip_user = a.branch(0xF0); // BEQ builtin
    a.emit(&[0xAD, 0x03, 0x22, 0xC9, 0xE0]); // LDA $2203; CMP #$E0
    let skip_rom = a.branch(0xB0); // BCS builtin
    a.emit(&[0x68, 0x6C, 0x02, 0x22]); // PLA; JMP ($2202)
    a.patch(skip_user);
    a.patch(skip_rom);
    a.emit(&[0x68, 0x4C, (IRQ1_BUILTIN & 0xFF) as u8, (IRQ1_BUILTIN >> 8) as u8]); // PLA; JMP $E420
    debug_assert!(a.code.len() <= 0x20);
    rom[0x0400..0x0400 + a.code.len()].copy_from_slice(&a.code);

    // Built-in System Card IRQ1 handler at $E420 (IRQ1_BUILTIN):
    let mut a = Asm::new();
    a.emit(&[0x48, 0xDA, 0x5A]); // PHA; PHX; PHY
    a.emit(&[0xAD, 0x00, 0x00, 0x8D, 0xF6, 0x20, 0x8D, 0x49, 0x22]); // LDA $0000; STA $20F6; STA $2249
    // Check RCR (bit 2): if set && ($20F5 & $40) != 0 && $220B < $E0 -> JSR $E2F0
    a.emit(&[0x29, 0x04]); // AND #$04
    let no_rcr = a.branch(0xF0); // BEQ skip_hsync
    a.emit(&[0xAD, 0xF5, 0x20, 0x29, 0x40]); // LDA $20F5; AND #$40
    let hsync_dis = a.branch(0xF0); // BEQ skip_hsync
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
    // Poll joypads unless ($20F5 & $20) != 0 (confirmed via forge-firmware on Atlas where
    // $20F5=$30 enables user VSync and disables built-in EX_JOYSNS polling):
    a.emit(&[0xAD, 0xF5, 0x20, 0x29, 0x20]); // LDA $20F5; AND #$20
    let joy_dis = a.branch(0xD0); // BNE skip_joy
    a.emit(&[0x20, 0x63, 0xE0]); // JSR EX_JOYSNS ($E063)
    a.patch(joy_dis);
    // Call user VSync ($2208) if ($20F5 & $10) != 0 && $2209 < $E0:
    a.emit(&[0xAD, 0xF5, 0x20, 0x29, 0x10]); // LDA $20F5; AND #$10
    let vsync_dis = a.branch(0xF0); // BEQ done
    a.emit(&[0xAD, 0x09, 0x22, 0xC9, 0xE0]); // LDA $2209; CMP #$E0
    let vsync_rom = a.branch(0xB0); // BCS done
    a.emit(&[0xA9, 0x00, 0x20, 0xF3, 0xE2]); // LDA #$00; JSR $E2F3 -> JMP ($2208)
    a.patch(no_vd);
    a.patch(vsync_dis);
    a.patch(vsync_rom);
    // Restore VDC register index from $20F7, restore Y/X/A, and RTI:
    a.emit(&[0xAD, 0xF7, 0x20, 0x8D, 0x00, 0x00]); // LDA $20F7; STA $0000
    a.emit(&[0x7A, 0xFA, 0x68, 0x40]); // PLY; PLX; PLA; RTI
    debug_assert!(a.code.len() <= 0xE0);
    rom[0x0420..0x0420 + a.code.len()].copy_from_slice(&a.code);

    // 5. $E700: TIQ dispatcher -> jumps to user ($2204) if enabled and in RAM, else jumps to
    //    built-in TIQ body at $E720 (TIQ_BUILTIN). Kept clear of $E500..$E5FF so games that call
    //    into the $E509 VBlank helper slot (such as A.III. - A Ressha de Ikou III) do not land
    //    inside the TIQ handler and execute RTI on a JSR stack frame.
    let mut a = Asm::new();
    a.emit(&[0x48, 0xAD, 0xF5, 0x20, 0x29, 0x04]);
    let b1 = a.branch(0xF0);
    a.emit(&[0xAD, 0x05, 0x22, 0xC9, 0xE0]);
    let b2 = a.branch(0xB0);
    a.emit(&[0x68, 0x6C, 0x04, 0x22]);
    a.patch(b1);
    a.patch(b2);
    a.emit(&[0x68, 0x4C, (TIQ_BUILTIN & 0xFF) as u8, (TIQ_BUILTIN >> 8) as u8]); // PLA; JMP $E720
    debug_assert!(a.code.len() <= 0x20);
    rom[0x0700..0x0700 + a.code.len()].copy_from_slice(&a.code);

    // Built-in TIQ handler at $E720 (TIQ_BUILTIN):
    let mut a = Asm::new();
    a.emit(&[0x48]); // PHA
    a.emit(&[0x8D, 0x03, 0x14]); // STA $1403 (ack TIQ)
    a.emit(&[0xAD, 0xE7, 0x20]); // LDA $20E7 (bit 7 = stopped, bit 0 = vsync mode)
    let skip_drv = a.branch(0xD0); // BNE done (only drive on TIQ when $20E7 == 0)
    a.emit(&[0xDA, 0x5A, 0x20, 0xE1, 0xE0, 0x7A, 0xFA]); // PHX; PHY; JSR PSG_DRIVE; PLY; PLX
    a.patch(skip_drv);
    a.emit(&[0x68, 0x40]); // PLA; RTI
    debug_assert!(a.code.len() <= 0xE0);
    rom[0x0720..0x0720 + a.code.len()].copy_from_slice(&a.code);

    // $E3B8: Direct VSync entry alias (`JMP $E07B`) for games that call `JSR $E3B8` instead of
    // the `$E07B` jump-table slot (observed in A.III. - A Ressha de Ikou III, which calls
    // `JSR $E3B8` with no `$E07B` calls and waits for VBlank `$2241`).
    rom[0x03B8..0x03BB].copy_from_slice(&[0x4C, 0x7B, 0xE0]); // JMP $E07B

    // $E509: VBlank color-command helper for games whose custom IRQ1 handler calls `JSR $E509`
    // (observed in A.III. - A Ressha de Ikou III, which handles VBlank itself and expects queued
    // $221F VCE palette transfers to run and return via RTS with registers preserved).
    let mut ac = Asm::new();
    ac.emit(&[0x48, 0xAD, 0x1F, 0x22]); // PHA; LDA $221F
    let skip_cc = ac.branch(0xF0); // BEQ done
    ac.emit(&[0xDA, 0x5A, 0x20, 0x4C, 0xE1, 0x7A, 0xFA]); // PHX; PHY; JSR $E14C; PLY; PLX
    ac.patch(skip_cc);
    ac.emit(&[0x68, 0x60]); // PLA; RTS
    rom[0x0509..0x0509 + ac.code.len()].copy_from_slice(&ac.code);

    // 6. $E2C0: NMI handler -> if ($20F5 & $08) != 0 && $2207 < $E0 { JMP ($2206) } else { RTI }
    //    Built-in chain target at $E2D4 is `RTI`.
    let mut a = Asm::new();
    a.emit(&[0x48, 0xAD, 0xF5, 0x20, 0x29, 0x08]);
    let b1 = a.branch(0xF0);
    a.emit(&[0xAD, 0x07, 0x22, 0xC9, 0xE0]);
    let b2 = a.branch(0xB0);
    a.emit(&[0x68, 0x6C, 0x06, 0x22]);
    a.patch(b1);
    a.patch(b2);
    a.emit(&[0x68, 0x40]);
    debug_assert_eq!(0xE2C0 + a.code.len() as u16 - 1, NMI_BUILTIN);
    rom[0x02C0..0x02C0 + a.code.len()].copy_from_slice(&a.code);

    // 7. Public System Card RAM base bank constants:
    //    $FFF4 = $68 (Super CD-ROM² 192 KB RAM first physical bank, $68..=$7F; read directly by
    //                 Yuu Yuu Hakusho, Nemurenu Yoru, Renny Blaster, etc.)
    //    $FFF5 = $80 (CD-ROM² 64 KB RAM first physical bank, $80..=$87; read directly by Ys,
    //                 Startling Odyssey, Forgotten Worlds, Ranma 1/2, Wizardry V, etc.)
    //    followed by the 6502/HuC6280 hardware vectors.
    rom[0x1FF4] = 0x68; // Super CD-ROM² RAM first physical bank ($68..=$7F)
    rom[0x1FF5] = 0x80; // CD-ROM² RAM first physical bank ($80..=$87)
    rom[0x1FF6..0x1FF8].copy_from_slice(&0xE210u16.to_le_bytes()); // IRQ2
    rom[0x1FF8..0x1FFA].copy_from_slice(&0xE400u16.to_le_bytes()); // IRQ1
    rom[0x1FFA..0x1FFC].copy_from_slice(&0xE700u16.to_le_bytes()); // TIQ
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
    hw.psg_driver.reset();

    // Initialize System Card interrupt vectors ($2200..$220C) to post-dispatch built-in bodies
    // so games that save $2200..$2207 before EX_SETVEC and chain to them do not recurse.
    hw.ram[ram::IRQ2_VEC..ram::IRQ2_VEC + 2].copy_from_slice(&IRQ2_BUILTIN.to_le_bytes());
    hw.ram[ram::IRQ1_VEC..ram::IRQ1_VEC + 2].copy_from_slice(&IRQ1_BUILTIN.to_le_bytes());
    hw.ram[ram::TIQ_VEC..ram::TIQ_VEC + 2].copy_from_slice(&TIQ_BUILTIN.to_le_bytes());
    hw.ram[ram::NMI_VEC..ram::NMI_VEC + 2].copy_from_slice(&NMI_BUILTIN.to_le_bytes());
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
    hw.ram[zp::IRQ_MASK] = 0x00;
    hw.ram[zp::VDC_SR] = 0x20;
    hw.ram[zp::VDC_REG] = 0x05;
    hw.ram[0x00E7] = 0x80; // CD-ROM² RAM base bank ($80)
    hw.ram[ram::VSYNC_CNT] = 0x00;
    hw.ram[ram::VDC_MWR] = 0x00;
    hw.ram[ram::VDC_DCR] = 0x00;
    hw.ram[ram::DOT_CLOCK] = 0x00;
    hw.ram[ram::SCR_W_TILES] = 0x20;
    hw.ram[ram::SCR_H_TILES] = 0x1E;
    hw.ram[ram::VDC_SR] = 0x00;
    hw.ram[ram::SAT_ADR..ram::SAT_ADR + 2].copy_from_slice(&0x1000u16.to_le_bytes());
    hw.ram[ram::SOFT_RST_VEC..ram::SOFT_RST_VEC + 2].copy_from_slice(&0xE000u16.to_le_bytes());
    hw.ram[ram::CD_RAM_BANK] = 0x80;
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

    // Optional Sector 1 IPL boot splash graphic (+0x0D bit 0):
    // +0x0D:      flags (bit 0 = load & display boot splash screen)
    // +0x0E..+10: 24-bit big-endian LBA offset (relative to data track start)
    //             sector +0: 512-byte BG palette -> RAM $3800..$39FF & VCE CRAM 0..255
    //             sector +1: 1 sector (1024 words) BAT -> VDC VRAM $0000
    //             sector +2..: tile_sectors sectors -> VDC VRAM tile_vram_addr
    // +0x11:      tile_sectors count
    // +0x12..+13: 16-bit little-endian VRAM destination word address for tiles
    if (header[0x0D] & 0x01) != 0 {
        let splash_lba = (u32::from(header[0x0E]) << 16)
            | (u32::from(header[0x0F]) << 8)
            | u32::from(header[0x10]);
        let tile_sectors = u32::from(header[0x11]);
        let tile_vram_addr = u16::from_le_bytes([header[0x12], header[0x13]]);

        // EX_DSPOFF
        hw.ram[zp::VDC_CRL] &= !0xC0;
        hw.vdc.write(0, 0x05);
        hw.vdc.write(2, hw.ram[zp::VDC_CRL]);
        hw.vdc.write(3, hw.ram[zp::VDC_CRH]);

        // Sector +0: 512-byte palette -> RAM $3800..$39FF and VCE BG CRAM 0..255
        if hw.cdrom.read_raw_sector(data_track_start + splash_lba, &mut raw) {
            let pal = &sector_user_data(&raw)[..512];
            hw.ram[0x1800..0x1A00].copy_from_slice(pal);
            hw.vce.write(2, 0x00);
            hw.vce.write(3, 0x00);
            for &[lo, hi] in pal.as_chunks::<2>().0 {
                hw.vce.write(4, lo);
                hw.vce.write(5, hi);
            }
        }

        // Sector +1: 1 sector BAT -> VDC VRAM $0000
        if hw.cdrom.read_raw_sector(data_track_start + splash_lba + 1, &mut raw) {
            hw.vdc.write(0, 0x00);
            hw.vdc.write(2, 0x00);
            hw.vdc.write(3, 0x00);
            hw.vdc.write(0, 0x02);
            for &[lo, hi] in sector_user_data(&raw).as_chunks::<2>().0 {
                hw.vdc.write(2, lo);
                hw.vdc.write(3, hi);
            }
        }

        // Sector +2..: tile_sectors -> VDC VRAM tile_vram_addr
        if tile_sectors > 0 {
            hw.vdc.write(0, 0x00);
            hw.vdc.write(2, (tile_vram_addr & 0xFF) as u8);
            hw.vdc.write(3, (tile_vram_addr >> 8) as u8);
            hw.vdc.write(0, 0x02);
            for s in 0..tile_sectors {
                if !hw.cdrom.read_raw_sector(data_track_start + splash_lba + 2 + s, &mut raw) {
                    break;
                }
                for &[lo, hi] in sector_user_data(&raw).as_chunks::<2>().0 {
                    hw.vdc.write(2, lo);
                    hw.vdc.write(3, hi);
                }
            }
        }

        // EX_BGON
        hw.ram[zp::VDC_CRL] |= 0x80;
        hw.vdc.write(0, 0x05);
        hw.vdc.write(2, hw.ram[zp::VDC_CRL]);
        hw.vdc.write(3, hw.ram[zp::VDC_CRH]);
        hw.ram[zp::VDC_REG] = 0x05;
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
    // Hardware CD-ROM² uses a single laser head, so data reads stop active CD-DA playback.
    hw.cdrom.cdda_mode = CddaMode::Stopped;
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

/// Validates the 16-byte `"HUBM"` BRAM header and returns `(free_off, end_off)` in `0..=2048`.
fn bram_bounds(data: &[u8; 2048]) -> Option<(usize, usize)> {
    if &data[0..4] != b"HUBM" {
        return None;
    }
    let end_ptr = u16::from_le_bytes([data[4], data[5]]);
    let free_ptr = u16::from_le_bytes([data[6], data[7]]);
    if !(0x8010..=0x8800).contains(&end_ptr) || !(0x8010..=end_ptr).contains(&free_ptr) {
        return None;
    }
    Some((usize::from(free_ptr - 0x8000), usize::from(end_ptr - 0x8000)))
}

/// Computes the standard 16-bit additive BRAM record checksum over `record[4..rec_len]`.
fn bram_checksum(bytes: &[u8]) -> u16 {
    let mut sum = 0u16;
    for &b in bytes {
        sum = sum.wrapping_add(u16::from(b));
    }
    sum
}

/// Reads a 12-byte BRAM file key (2-byte user ID + 10-byte name) from logical CPU address `addr`.
fn read_bram_key(cpu: &Huc6280, hw: &mut Hardware, addr: u16) -> [u8; 12] {
    let mut key = [0u8; 12];
    for (i, slot) in key.iter_mut().enumerate() {
        let phys = cpu.map_addr(addr.wrapping_add(i as u16));
        *slot = hw.read(phys);
    }
    key
}

/// Locates a record matching `key` in BRAM, returning `(record_offset, record_total_len)`.
fn bram_find(data: &[u8; 2048], free_off: usize, key: &[u8; 12]) -> Option<(usize, usize)> {
    let mut pos = 16usize;
    while pos + 16 <= free_off {
        let rec_len = usize::from(u16::from_le_bytes([data[pos], data[pos + 1]]));
        if rec_len < 16 || pos + rec_len > free_off {
            break;
        }
        if &data[pos + 4..pos + 16] == key {
            return Some((pos, rec_len));
        }
        pos += rec_len;
    }
    None
}

/// Deletes the record at `(pos, rec_len)` by compacting subsequent records and updating `free_ptr`.
fn bram_remove_at(data: &mut [u8; 2048], free_off: usize, pos: usize, rec_len: usize) -> usize {
    let tail_start = pos + rec_len;
    data.copy_within(tail_start..free_off, pos);
    let new_free = free_off - rec_len;
    data[new_free..free_off].fill(0);
    if new_free + 2 <= data.len() {
        data[new_free] = 0;
        data[new_free + 1] = 0;
    }
    let free_ptr = 0x8000u16 + new_free as u16;
    data[6..8].copy_from_slice(&free_ptr.to_le_bytes());
    new_free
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
            hw.cdrom.stop_adpcm_stream();
            hw.cdrom.reset_scsi();
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 2: CD_BASE ($E006)
        // Base selector: _cl or _bh low bits (1 = primary Base 1 at $2274, 2 = fallback Base 2
        // at $2277; falls back to A when _cl is 0).
        // _bh bits 7..6 select addressing mode: $00 = LBA (_al:_ah:_bl), $40 = BCD MSF,
        // $80 = BCD track number in _al. Writes resolved 24-bit LBA back into _al:_ah:_bl.
        2 => {
            let al = hw.ram[usize::from(zp::AL & 0x1FFF)];
            let ah = hw.ram[usize::from(zp::AH & 0x1FFF)];
            let bl = hw.ram[usize::from(zp::BL & 0x1FFF)];
            let bh = hw.ram[usize::from(zp::BH & 0x1FFF)];
            let cl = hw.ram[usize::from(zp::CL & 0x1FFF)];
            let is_base2 = (cl & 0x03) == 2 || (bh & 0x03) == 2 || (cl == 0 && cpu.a == 2);
            let lba = resolve_cd_play_pos(&hw.cdrom, bh, al, ah, bl);
            let b0 = ((lba >> 16) & 0xFF) as u8;
            let b1 = ((lba >> 8) & 0xFF) as u8;
            let b2 = (lba & 0xFF) as u8;
            let base = if is_base2 { ram::CD_BASE1 } else { ram::CD_BASE0 };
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
            hw.cdrom.stop_adpcm_stream();
            let lba = read_lba_with_base(hw);
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let (count, byte_mode) = if dh == 0x00 || dh == 0xFE {
                (u32::from(read16_zp(hw, zp::AL)), true)
            } else {
                (u32::from(hw.ram[usize::from(zp::AL & 0x1FFF)]), false)
            };
            let num_sectors = if byte_mode { count.div_ceil(2048) } else { count };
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
            // Yield VBlank frame(s) so games whose IRQ1/VSync or TIQ handlers expect to tick
            // during multi-sector CD reads (such as A.III. - A Ressha de Ikou III) stay in sync.
            // Never wait when IRQs or VDC VBlank IRQ are disabled.
            let irq_ok =
                res == 0 && (cpu.p & flag::I) == 0 && (hw.vdc.regs[0x05] & cr::VD_IRQ) != 0;
            let wait_frames = if !irq_ok || num_sectors == 0 {
                0
            } else if !hw.cdrom.fast_load {
                ((num_sectors * 4) / 5).clamp(1, 45) as u8
            } else if hw.cdrom.speed_multiplier >= 2 {
                ((num_sectors * 4) / (5 * u32::from(hw.cdrom.speed_multiplier))).clamp(1, 15) as u8
            } else {
                1
            };
            if wait_frames > 0 {
                hw.cdrom.cd_read_saved = [cpu.a, cpu.x, cpu.y, cpu.p];
                hw.cdrom.cd_read_wait_frames = wait_frames;
                cpu.pc = CD_WAIT_STUB;
                jumped = true;
            }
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
                // Reset stack pointer to $FF (matches both JSR $E00F and JMP $E00F callers such
                // as Nemurenu Yoru and Lady Phantom) and jump straight to loaded code.
                cpu.s = 0xFF;
                cpu.pc = entry;
                jumped = true;
            }
        }
        // 6: CD_PLAY ($E012)
        6 => {
            hw.cdrom.stop_adpcm_stream();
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
            cpu.p |= flag::C;
            set_nz(cpu, 0);
        }
        // 7: CD_SEARCH ($E015)
        7 => {
            let bh = hw.ram[usize::from(zp::BH & 0x1FFF)];
            let al = hw.ram[usize::from(zp::AL & 0x1FFF)];
            let ah = hw.ram[usize::from(zp::AH & 0x1FFF)];
            let bl = hw.ram[usize::from(zp::BL & 0x1FFF)];
            let pos = resolve_cd_play_pos(&hw.cdrom, bh, al, ah, bl);
            hw.cdrom.cdda_start = pos;
            hw.cdrom.cdda_lba = pos;
            hw.cdrom.cdda_end = hw.cdrom.disc_end_lba();
            hw.cdrom.cdda_sample_idx = 588;
            let play = (bh & 0x01) != 0;
            hw.cdrom.cdda_paused = !play;
            hw.cdrom.cdda_mode = if play { CddaMode::PlayOnce } else { CddaMode::Stopped };
            cpu.a = 0;
            cpu.p |= flag::C;
            set_nz(cpu, 0);
        }
        // 8: CD_PAUSE ($E018)
        8 => {
            hw.cdrom.cdda_paused = true;
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 9: CD_STAT ($E01B) — A=0 checks busy (returns $80, N=1, C=1 while CD-DA is playing;
        // $00 otherwise); A!=0 checks drive ready ($00). Confirmed on Cardangels and Bakushou.
        9 => {
            if cpu.a == 0 && hw.cdrom.cdda_mode != CddaMode::Stopped && !hw.cdrom.cdda_paused {
                cpu.a = 0x80;
                cpu.p |= flag::C;
                set_nz(cpu, 0x80);
            } else {
                cpu.a = 0x00;
                cpu.p &= !flag::C;
                set_nz(cpu, 0);
            }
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
            let (rm, rs, rf) = sectors_to_bcd_msf(rel);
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
        // 14: CD_PCMRD ($E02A) — toggles L/R peak channel (like reading $1803) and returns
        // A=channel (0=L, 1=R), X=peak lo, Y=peak hi, C=0 (confirmed on It Came from the Desert).
        14 => {
            let right = hw.cdrom.cdda_peak_right;
            hw.cdrom.cdda_peak_right = !right;
            let peak = if right { hw.cdrom.cdda_peak_r } else { hw.cdrom.cdda_peak_l };
            cpu.a = u8::from(right);
            cpu.x = (peak & 0xFF) as u8;
            cpu.y = (peak >> 8) as u8;
            cpu.p &= !flag::C;
            set_nz(cpu, cpu.a);
        }
        // 15: CD_FADE ($E02D) — writes A directly to CD fader ($180F), preserving A and setting NZ
        // from A (confirmed via forge-firmware on Record of Lodoss War II and Develo Starter Kit).
        15 => {
            hw.cdrom.fader = cpu.a;
            set_nz(cpu, cpu.a);
        }
        // 16: AD_RESET ($E030)
        16 => {
            hw.cdrom.stop_adpcm_stream();
            hw.cdrom.adpcm.reset(false);
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 17: AD_TRANS ($E033)
        17 => {
            hw.cdrom.stop_adpcm_stream();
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
            cpu.p |= flag::C;
            set_nz(cpu, 0);
        }
        // 18: AD_READ ($E036)
        // _cx = ADPCM start addr, _ax = byte length (0 = 65536), _dh = mode ($00=RAM _bx, $02..$06=bank _bl, $FF=VRAM _bx)
        18 => {
            let cx = read16_zp(hw, zp::CL);
            let ax = read16_zp(hw, zp::AL);
            let len = if ax == 0 { 0x1_0000usize } else { usize::from(ax) };
            let bx = read16_zp(hw, zp::BL);
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            hw.cdrom.adpcm.read_addr = cx;
            hw.cdrom.adpcm.read_dummy = 0;
            match dh {
                0x00 => {
                    for i in 0..len {
                        let b = hw.cdrom.adpcm.read_data();
                        let phys = cpu.map_addr(bx.wrapping_add(i as u16));
                        hw.write(phys, b);
                    }
                    let end = bx.wrapping_add(ax);
                    hw.ram[usize::from(zp::BL & 0x1FFF)] = (end & 0xFF) as u8;
                    hw.ram[usize::from(zp::BH & 0x1FFF)] = (end >> 8) as u8;
                }
                0x02..=0x06 => {
                    let mut bank = hw.ram[usize::from(zp::BL & 0x1FFF)];
                    let mut off = 0u16;
                    for _ in 0..len {
                        let b = hw.cdrom.adpcm.read_data();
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
                    for _ in 0..(len / 2) {
                        let lo = hw.cdrom.adpcm.read_data();
                        let hi = hw.cdrom.adpcm.read_data();
                        hw.vdc.write(2, lo);
                        hw.vdc.write(3, hi);
                    }
                }
                _ => {}
            }
            hw.ram[usize::from(zp::AL & 0x1FFF)] = 0;
            hw.ram[usize::from(zp::AH & 0x1FFF)] = 0;
            cpu.a = 0;
            cpu.x = (cx & 0xFF) as u8;
            cpu.y = (cx >> 8) as u8;
            cpu.p &= !flag::C;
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
            hw.cdrom.stop_adpcm_stream();
            let bx = read16_zp(hw, zp::BL);
            let ax = read16_zp(hw, zp::AL);
            let dh = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let dl = hw.ram[usize::from(zp::DL & 0x1FFF)];
            if (dl & 0x01) == 0 {
                hw.cdrom.adpcm.read_addr = bx;
                hw.cdrom.adpcm.read_dummy = 0;
                hw.cdrom.adpcm.length = if ax == 0 { 0x1_0000 } else { u32::from(ax) };
                hw.cdrom.adpcm.half_full = hw.cdrom.adpcm.length <= 0x8000;
                hw.cdrom.adpcm.end_reached = false;
                hw.cdrom.adpcm.low_nibble = false;
                hw.cdrom.adpcm.signal = 2048;
                hw.cdrom.adpcm.step_idx = 0;
                hw.cdrom.adpcm.sample_phase = 0.0;
            }
            hw.cdrom.adpcm.write_freq(dh);
            let ctrl = 0x20 | if (dl & 0x80) == 0 { 0x40 } else { 0x00 };
            hw.cdrom.adpcm.write_control(ctrl);
            cpu.a = 0;
            cpu.x = (ax & 0xFF) as u8;
            cpu.y = (ax >> 8) as u8;
            cpu.p &= !(flag::N | flag::V | flag::Z | flag::C);
        }
        // 21: AD_CPLAY ($E03F) - stream ADPCM directly from CD LBA _cl:_ch:_dl, 24-bit sector
        // count _al:_ah:_bl, frequency _dh. Preloads up to 32 sectors (64 KB) into ADPCM RAM and
        // streams any remaining sectors via the CdRom ring-buffer refiller during playback.
        21 => {
            hw.cdrom.cdda_mode = CddaMode::Stopped;
            hw.cdrom.stop_adpcm_stream();
            let lba = read_lba_with_base(hw);
            let al = u32::from(hw.ram[usize::from(zp::AL & 0x1FFF)]);
            let ah = u32::from(hw.ram[usize::from(zp::AH & 0x1FFF)]);
            let bl = u32::from(hw.ram[usize::from(zp::BL & 0x1FFF)]);
            let sectors = (al | (ah << 8) | (bl << 16)).max(1);
            let freq = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let initial = sectors.min(32);
            hw.cdrom.adpcm.reset(false);
            hw.cdrom.adpcm.write_addr = 0;
            let mut raw = [0u8; SECTOR];
            let mut loaded_sectors = 0u32;
            let mut loaded_bytes = 0u32;
            for s in 0..initial {
                if !hw.cdrom.read_raw_sector(lba + s, &mut raw) {
                    break;
                }
                for &b in sector_user_data(&raw) {
                    hw.cdrom.adpcm.write_data(b);
                    loaded_bytes += 1;
                }
                loaded_sectors += 1;
            }
            if loaded_sectors == initial && sectors > initial {
                hw.cdrom.adpcm_stream_lba = lba + initial;
                hw.cdrom.adpcm_stream_rem = sectors - initial;
                hw.cdrom.adpcm_stream_active = true;
            }
            hw.cdrom.adpcm.read_addr = 0;
            hw.cdrom.adpcm.read_dummy = 0;
            hw.cdrom.adpcm.length = loaded_bytes.max(1);
            hw.cdrom.adpcm.half_full = hw.cdrom.adpcm.length <= 0x8000;
            hw.cdrom.adpcm.end_reached = false;
            hw.cdrom.adpcm.low_nibble = false;
            hw.cdrom.adpcm.signal = 2048;
            hw.cdrom.adpcm.step_idx = 0;
            hw.cdrom.adpcm.sample_phase = 0.0;
            hw.cdrom.adpcm.write_freq(freq);
            hw.cdrom.adpcm.write_control(0x60); // Play + auto-stop
            hw.ram[usize::from(zp::AL & 0x1FFF)] = 0x20;
            hw.ram[usize::from(zp::DH & 0x1FFF)] = 0x00;
            cpu.a = 0;
            cpu.p |= flag::C;
            cpu.p &= !(flag::N | flag::Z);
        }
        // 22: AD_STOP ($E042)
        22 => {
            hw.cdrom.stop_adpcm_stream();
            hw.cdrom.adpcm.playing = false;
            hw.cdrom.adpcm.control &= !0x60;
            cpu.a = 0;
            set_nz(cpu, 0);
        }
        // 23: AD_STAT ($E045) — returns A=$20 if playing else $00, X=$01 if ADPCM end flag
        // ($180C bit 0) is set else $00 (confirmed on Ruin, BuilderLand, and Quiz Avenue).
        23 => {
            let playing = hw.cdrom.adpcm.playing;
            cpu.a = if playing { 0x20 } else { 0x00 };
            cpu.x = if hw.cdrom.adpcm.end_reached { 0x01 } else { 0x00 };
            set_nz(cpu, cpu.a);
        }
        // 24: BM_FORMAT ($E048)
        24 => {
            hw.bram.format_default();
            hw.bram.dirty = true;
            cpu.a = 0;
            cpu.p &= !(flag::C | flag::I);
            set_nz(cpu, 0);
        }
        // 25: BM_FREE ($E04B) — returns usable free bytes in _cx (end - free - 18).
        25 => {
            cpu.p &= !flag::I;
            if let Some((free_off, end_off)) = bram_bounds(&hw.bram.data) {
                let usable = end_off.saturating_sub(free_off).saturating_sub(18) as u16;
                hw.ram[usize::from(zp::CL & 0x1FFF)] = (usable & 0xFF) as u8;
                hw.ram[usize::from(zp::CH & 0x1FFF)] = (usable >> 8) as u8;
                cpu.a = 0;
                cpu.x = 0xFF;
                cpu.p |= flag::C;
                set_nz(cpu, 0);
            } else {
                hw.ram[usize::from(zp::CL & 0x1FFF)] = 0;
                hw.ram[usize::from(zp::CH & 0x1FFF)] = 0;
                cpu.a = 2; // Unformatted
                cpu.p |= flag::C;
                set_nz(cpu, 2);
            }
        }
        // 26: BM_READ ($E04E) — _ax = 12-byte key ptr, _bx = dest ptr, _cx = len, _dx = offset
        26 => {
            cpu.p &= !flag::I;
            let key_addr = read16_zp(hw, zp::AL);
            let dst_addr = read16_zp(hw, zp::BL);
            let req_len = usize::from(read16_zp(hw, zp::CL));
            let offset = usize::from(read16_zp(hw, zp::DL));
            let key = read_bram_key(cpu, hw, key_addr);
            match bram_bounds(&hw.bram.data) {
                None => {
                    cpu.a = 2; // Unformatted
                    cpu.p |= flag::C;
                    set_nz(cpu, 2);
                }
                Some((free_off, _)) => match bram_find(&hw.bram.data, free_off, &key) {
                    None => {
                        cpu.a = 1; // File not found
                        cpu.p |= flag::C;
                        set_nz(cpu, 1);
                    }
                    Some((pos, rec_len)) => {
                        let payload_len = rec_len.saturating_sub(16);
                        let copy_len = if req_len == 0 {
                            payload_len.saturating_sub(offset)
                        } else {
                            req_len.min(payload_len.saturating_sub(offset))
                        };
                        for i in 0..copy_len {
                            let b = hw.bram.data[pos + 16 + offset + i];
                            let phys = cpu.map_addr(dst_addr.wrapping_add(i as u16));
                            hw.write(phys, b);
                        }
                        cpu.a = 0;
                        cpu.x = 1;
                        cpu.y = (copy_len & 0xFF) as u8;
                        cpu.p &= !flag::C;
                        set_nz(cpu, 0);
                    }
                },
            }
        }
        // 27: BM_WRITE ($E051) — _ax = 12-byte key ptr, _bx = src ptr, _cx = len, _dx = offset
        27 => {
            cpu.p &= !flag::I;
            let key_addr = read16_zp(hw, zp::AL);
            let src_addr = read16_zp(hw, zp::BL);
            let req_len = usize::from(read16_zp(hw, zp::CL));
            let offset = usize::from(read16_zp(hw, zp::DL));
            let key = read_bram_key(cpu, hw, key_addr);
            match bram_bounds(&hw.bram.data) {
                None => {
                    cpu.a = 2; // Unformatted
                    cpu.p |= flag::C;
                    set_nz(cpu, 2);
                }
                Some((mut free_off, end_off)) => {
                    let mut payload = vec![0u8; req_len];
                    for (i, slot) in payload.iter_mut().enumerate() {
                        let phys = cpu.map_addr(src_addr.wrapping_add(i as u16));
                        *slot = hw.read(phys);
                    }
                    let needed_payload = offset.saturating_add(req_len);
                    let existing = bram_find(&hw.bram.data, free_off, &key);
                    if let Some((pos, rec_len)) = existing
                        && needed_payload <= rec_len.saturating_sub(16)
                    {
                        // Overwrite in place and update checksum.
                        hw.bram.data[pos + 16 + offset..pos + 16 + offset + req_len]
                            .copy_from_slice(&payload);
                        let csum = bram_checksum(&hw.bram.data[pos + 4..pos + rec_len]);
                        hw.bram.data[pos + 2..pos + 4].copy_from_slice(&csum.to_le_bytes());
                        hw.bram.dirty = true;
                        cpu.a = 0;
                        cpu.p &= !flag::C;
                        set_nz(cpu, 0);
                    } else {
                        // Preserve any prefix bytes from an existing shorter record, then replace.
                        let mut prefix = Vec::new();
                        if let Some((pos, rec_len)) = existing {
                            let old_len = rec_len.saturating_sub(16);
                            if offset > 0 {
                                let keep = offset.min(old_len);
                                prefix.extend_from_slice(&hw.bram.data[pos + 16..pos + 16 + keep]);
                            }
                            free_off = bram_remove_at(&mut hw.bram.data, free_off, pos, rec_len);
                        }
                        let new_rec_len = 16 + needed_payload;
                        if free_off + new_rec_len + 2 > end_off {
                            cpu.a = 3; // BRAM full
                            cpu.p |= flag::C;
                            set_nz(cpu, 3);
                        } else {
                            let pos = free_off;
                            hw.bram.data[pos..pos + 2]
                                .copy_from_slice(&(new_rec_len as u16).to_le_bytes());
                            hw.bram.data[pos + 4..pos + 16].copy_from_slice(&key);
                            hw.bram.data[pos + 16..pos + new_rec_len].fill(0);
                            if !prefix.is_empty() {
                                hw.bram.data[pos + 16..pos + 16 + prefix.len()]
                                    .copy_from_slice(&prefix);
                            }
                            hw.bram.data[pos + 16 + offset..pos + 16 + offset + req_len]
                                .copy_from_slice(&payload);
                            let csum = bram_checksum(&hw.bram.data[pos + 4..pos + new_rec_len]);
                            hw.bram.data[pos + 2..pos + 4].copy_from_slice(&csum.to_le_bytes());
                            let new_free = pos + new_rec_len;
                            hw.bram.data[new_free] = 0;
                            hw.bram.data[new_free + 1] = 0;
                            let free_ptr = 0x8000u16 + new_free as u16;
                            hw.bram.data[6..8].copy_from_slice(&free_ptr.to_le_bytes());
                            hw.bram.dirty = true;
                            cpu.a = 0;
                            cpu.p &= !flag::C;
                            set_nz(cpu, 0);
                        }
                    }
                }
            }
        }
        // 28: BM_DELETE ($E054) — _ax = 12-byte key ptr
        28 => {
            cpu.p &= !flag::I;
            let key_addr = read16_zp(hw, zp::AL);
            let key = read_bram_key(cpu, hw, key_addr);
            match bram_bounds(&hw.bram.data) {
                None => {
                    cpu.a = 2; // Unformatted
                    cpu.p |= flag::C;
                    set_nz(cpu, 2);
                }
                Some((free_off, _)) => match bram_find(&hw.bram.data, free_off, &key) {
                    None => {
                        cpu.a = 1; // Not found
                        cpu.p |= flag::C;
                        set_nz(cpu, 1);
                    }
                    Some((pos, rec_len)) => {
                        bram_remove_at(&mut hw.bram.data, free_off, pos, rec_len);
                        hw.bram.dirty = true;
                        cpu.a = 0;
                        cpu.p &= !flag::C;
                        set_nz(cpu, 0);
                    }
                },
            }
        }
        // 29: BM_FILES ($E057) — 1-based directory iterator:
        // Input: _al = 1-based file index, _bx = 14-byte destination buffer (12-byte key + u16 size).
        // Output: _al = total files in BRAM; A = 0, C = 0 if entry existed, A = 1, C = 1 if past end.
        29 => {
            cpu.p &= !flag::I;
            let req_idx = hw.ram[usize::from(zp::AL & 0x1FFF)];
            let dst_addr = read16_zp(hw, zp::BL);
            match bram_bounds(&hw.bram.data) {
                None => {
                    hw.ram[usize::from(zp::AL & 0x1FFF)] = 0;
                    cpu.a = 2;
                    cpu.p |= flag::C;
                    set_nz(cpu, 2);
                }
                Some((free_off, _)) => {
                    let mut total = 0u8;
                    let mut found_rec: Option<(usize, usize)> = None;
                    let mut pos = 16usize;
                    while pos + 16 <= free_off {
                        let rec_len = usize::from(u16::from_le_bytes([
                            hw.bram.data[pos],
                            hw.bram.data[pos + 1],
                        ]));
                        if rec_len < 16 || pos + rec_len > free_off {
                            break;
                        }
                        total = total.saturating_add(1);
                        if total == req_idx {
                            found_rec = Some((pos, rec_len));
                        }
                        pos += rec_len;
                    }
                    hw.ram[usize::from(zp::AL & 0x1FFF)] = total;
                    if let Some((rec_pos, rec_len)) = found_rec {
                        let key = hw.bram.data[rec_pos + 4..rec_pos + 16].to_vec();
                        let payload_len = (rec_len.saturating_sub(16) as u16).to_le_bytes();
                        for (i, &b) in key.iter().enumerate() {
                            let phys = cpu.map_addr(dst_addr.wrapping_add(i as u16));
                            hw.write(phys, b);
                        }
                        let p12 = cpu.map_addr(dst_addr.wrapping_add(12));
                        let p13 = cpu.map_addr(dst_addr.wrapping_add(13));
                        hw.write(p12, payload_len[0]);
                        hw.write(p13, payload_len[1]);
                        cpu.a = 0;
                        cpu.p &= !flag::C;
                        set_nz(cpu, 0);
                    } else {
                        cpu.a = 1; // Not found / past end of directory
                        cpu.x = 0xFF;
                        cpu.y = 1;
                        cpu.p |= flag::C;
                        set_nz(cpu, 1);
                    }
                }
            }
        }
        // 30: EX_GETVER ($E05A) -> Super System Card v3.00 (preserves A)
        30 => {
            cpu.x = 3;
            cpu.y = 0;
            set_nz(cpu, 0);
        }
        // 31: EX_SETVEC ($E05D) — sets vector slot A=0..=5 ($2200..$220B) or A=6 ($2284..$2285).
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
        // 32: EX_GETFNT ($E060) — renders Shift-JIS/ASCII glyph _ax into RAM _bx
        // _dh = 0: 16×16 (32 bytes), _dh = 1: 12×12 (24 bytes).
        32 => {
            let code = read16_zp(hw, zp::AL);
            let dst = read16_zp(hw, zp::BL);
            let mode = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let written: u8 = if (mode & 0x01) != 0 {
                let glyph = font::render_12x12(code);
                for (i, &b) in glyph.iter().enumerate() {
                    let phys = cpu.map_addr(dst.wrapping_add(i as u16));
                    hw.write(phys, b);
                }
                24
            } else {
                let glyph = font::render_16x16(code);
                for (i, &b) in glyph.iter().enumerate() {
                    let phys = cpu.map_addr(dst.wrapping_add(i as u16));
                    hw.write(phys, b);
                }
                32
            };
            cpu.a = 0;
            cpu.y = written;
            cpu.p |= flag::C;
            set_nz(cpu, 0);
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
            let size_bits = (cpu.a & 7) << 4;
            let mwr = (hw.vdc.regs[0x09] & !0x0070) | u16::from(size_bits);
            hw.vdc.write(0, 0x09);
            hw.vdc.write(2, (mwr & 0xFF) as u8);
            hw.vdc.write(3, (mwr >> 8) as u8);
            hw.ram[zp::VDC_REG] = 0x09;
            hw.ram[ram::VDC_MWR] = (mwr & 0xFF) as u8;
            cpu.y = size_bits;
            cpu.a = (mwr & 0xFF) as u8;
            cpu.p &= !flag::C;
            set_nz(cpu, cpu.a);
        }
        // 36: EX_DOTMOD ($E06C) — updates MWR bits 3..0 (VDC VRAM/CG access width) in $2242 & reg $09
        36 => {
            let low = cpu.a & 0x0F;
            let mwr_lo = (hw.ram[ram::VDC_MWR] & 0xF0) | low;
            hw.ram[ram::VDC_MWR] = mwr_lo;
            hw.vdc.write(0, 0x09);
            hw.vdc.write(2, mwr_lo);
            hw.vdc.write(3, 0x00);
            hw.ram[zp::VDC_REG] = 0x09;
            cpu.a = mwr_lo;
            cpu.y = low;
            set_nz(cpu, mwr_lo);
        }
        // 37: EX_SCRMOD ($E06F) — A=dot clock (0..2, >2 treated as 0), X=width, Y=height in 8px tiles
        37 => {
            let dot = if cpu.a <= 2 { cpu.a } else { 0 };
            let max_x = match dot {
                0 => 0x20, // 5.37 MHz: max 32 tiles (256px)
                1 => 0x2C, // 7.16 MHz: max 44 tiles (352px)
                _ => 0x40, // 10.74 MHz: max 64 tiles (512px)
            };
            if cpu.x == 0 || cpu.x > max_x || cpu.y == 0 || cpu.y > 0x1E {
                // Out-of-range dimensions fall back to default 5.37 MHz 32x30 mode and return
                // A=1, X=$1F, Y=$00, C=1, V=0 (confirmed via forge-firmware on Godzilla,
                // Shin Megami Tensei, Dragon Knight II, Madou Monogatari I, and Jantei Monogatari 3).
                let ctrl = hw.vce.control & !0x03;
                hw.vce.write(0, ctrl);
                let mwr_lo = hw.ram[ram::VDC_MWR] & 0xF0;
                hw.ram[ram::VDC_MWR] = mwr_lo;
                hw.ram[ram::DOT_CLOCK] = 0;
                hw.ram[ram::SCR_W_TILES] = 0x20;
                hw.ram[ram::SCR_H_TILES] = 0x1E;
                hw.vdc.regs[0x09] = u16::from(mwr_lo);
                hw.vdc.regs[0x0A] = 0x0202;
                hw.vdc.regs[0x0B] = 0x041F;
                hw.vdc.regs[0x0C] = 0x0F02;
                hw.vdc.regs[0x0D] = 0x00EF;
                hw.vdc.regs[0x0E] = 0x0003;
                hw.ram[zp::VDC_REG] = 0x09;
                cpu.a = 0x01;
                cpu.x = 0x1F;
                cpu.y = 0x00;
                cpu.p |= flag::C;
                cpu.p &= !flag::V;
                set_nz(cpu, 0x01);
            } else {
                let ctrl = (hw.vce.control & !0x03) | dot;
                hw.vce.write(0, ctrl);
                let (hsr, hde, dot_mwr): (u16, u8, u8) = match dot {
                    0 => (0x0202, 0x04, 0x00), // 5.37 MHz
                    1 => (0x0302, 0x04, 0x0A), // 7.16 MHz
                    _ => (0x0502, 0x04, 0x0A), // 10.74 MHz
                };
                let mwr_lo = (hw.ram[ram::VDC_MWR] & 0xF0) | dot_mwr;
                let hdw = cpu.x - 1;
                let vdw = (u16::from(cpu.y) * 8).saturating_sub(1);
                hw.ram[ram::VDC_MWR] = mwr_lo;
                hw.ram[ram::DOT_CLOCK] = dot;
                hw.ram[ram::SCR_W_TILES] = cpu.x;
                hw.ram[ram::SCR_H_TILES] = cpu.y;
                hw.vdc.regs[0x09] = u16::from(mwr_lo);
                hw.vdc.regs[0x0A] = hsr;
                hw.vdc.regs[0x0B] = (u16::from(hde) << 8) | u16::from(hdw);
                hw.vdc.regs[0x0C] = 0x0F02;
                hw.vdc.regs[0x0D] = vdw;
                hw.vdc.regs[0x0E] = 0x0003;
                hw.ram[zp::VDC_REG] = 0x09;
                cpu.a = mwr_lo;
                cpu.x = hdw;
                cpu.y = dot_mwr;
                cpu.p &= !flag::C;
                set_nz(cpu, mwr_lo);
            }
        }
        // 38: EX_IMODE ($E072) — sets VDC VRAM auto-increment (0=+1, 1=+32, 2=+64, 3=+128),
        // preserving non-IW bits in $20F4 (VDC_CRH).
        38 => {
            let cr_hi = (hw.ram[zp::VDC_CRH] & !0x18) | ((cpu.a & 0x03) << 3);
            hw.ram[zp::VDC_CRH] = cr_hi;
            hw.vdc.write(0, 0x05);
            hw.vdc.write(3, cr_hi);
            hw.ram[zp::VDC_REG] = 0x05;
            cpu.a = cr_hi;
            set_nz(cpu, cr_hi);
        }
        // 39: EX_VMOD ($E075) — sets vertical VRAM auto-increment from BAT width in $2242,
        // preserving non-IW bits in $20F4 (VDC_CRH).
        39 => {
            let iw = match (hw.ram[ram::VDC_MWR] >> 4) & 0x03 {
                0 => 0x08, // 32 tiles wide -> +32
                1 => 0x10, // 64 tiles wide -> +64
                _ => 0x18, // 128 tiles wide -> +128
            };
            let cr_hi = (hw.ram[zp::VDC_CRH] & !0x18) | iw;
            hw.ram[zp::VDC_CRH] = cr_hi;
            hw.vdc.write(0, 0x05);
            hw.vdc.write(3, cr_hi);
            hw.ram[zp::VDC_REG] = 0x05;
            cpu.a = cr_hi;
            set_nz(cpu, cr_hi);
        }
        // 40: EX_HMOD ($E078) — sets horizontal (+1) VRAM auto-increment, preserving non-IW bits
        // in $20F4 (confirmed via forge-firmware on Doukyuusei where $20F4 bit 2 stays set).
        40 => {
            let cr_hi = hw.ram[zp::VDC_CRH] & !0x18;
            hw.ram[zp::VDC_CRH] = cr_hi;
            hw.vdc.write(0, 0x05);
            hw.vdc.write(3, cr_hi);
            hw.ram[zp::VDC_REG] = 0x05;
            cpu.a = cr_hi;
            set_nz(cpu, cr_hi);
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
        // 52: EX_DMAMOD ($E09C) — writes DCR to VDC reg $0F and shadows it in $2243
        52 => {
            let dcr_val = cpu.a & 0x1F;
            hw.ram[ram::VDC_DCR] = dcr_val;
            hw.vdc.write(0, 0x0F);
            hw.vdc.write(2, dcr_val);
            hw.vdc.write(3, 0x00);
            hw.ram[zp::VDC_REG] = 0x0F;
            cpu.a = dcr_val;
            set_nz(cpu, dcr_val);
        }
        // 53: EX_SPRDMA ($E09F) — initiates VRAM->SATB DMA from SAT_ADR ($2214..$2215)
        53 => {
            let sat_lo = hw.ram[ram::SAT_ADR];
            let sat_hi = hw.ram[ram::SAT_ADR + 1];
            hw.vdc.write(0, 0x13);
            hw.vdc.write(2, sat_lo);
            hw.vdc.write(3, sat_hi);
            hw.ram[zp::VDC_REG] = 0x13;
            if (hw.vdc.regs[0x0F] & dcr::DSR) == 0 {
                hw.vdc.satb_pending = true;
            }
            cpu.a = sat_hi;
            set_nz(cpu, sat_hi);
        }
        // 54: EX_SATCLR ($E0A2) — clears 256 words of SATB at SAT_ADR ($2214..$2215) and resets
        // SPR_IDX ($2216 = 0, confirmed via forge-firmware on Fighting Street and Cosmic Fantasy).
        54 => {
            let base = u16::from_le_bytes([hw.ram[ram::SAT_ADR], hw.ram[ram::SAT_ADR + 1]]);
            for i in 0..256u16 {
                hw.vdc.vram[usize::from(base.wrapping_add(i) & 0x7FFF)] = 0;
            }
            hw.ram[ram::SPR_IDX] = 0;
            hw.vdc.write(0, 0x02);
            hw.ram[zp::VDC_REG] = 0x02;
            cpu.a = 0x02;
            cpu.x = 0x00;
            set_nz(cpu, 0);
        }
        // 55: EX_SPRPUT ($E0A5) — appends 4-word sprite at $2217..=$221E into SATB[$2216].
        // Never resets $2216 (only EX_SATCLR resets it; confirmed via forge-firmware on
        // Cosmic Fantasy and Nobunaga no Yabou). Returns A=$221E, C=1, V=0 when appended.
        55 => {
            let idx = hw.ram[ram::SPR_IDX];
            if idx < 64 {
                let sat_base = u16::from_le_bytes([hw.ram[ram::SAT_ADR], hw.ram[ram::SAT_ADR + 1]]);
                let dst = sat_base.wrapping_add(u16::from(idx) * 4);
                hw.vdc.write(0, 0x00); // MAWR
                hw.vdc.write(2, (dst & 0xFF) as u8);
                hw.vdc.write(3, (dst >> 8) as u8);
                hw.vdc.write(0, 0x02); // VWR
                hw.ram[zp::VDC_REG] = 0x02;
                let mut last_hi = 0u8;
                for w in 0..4 {
                    let lo = hw.ram[ram::SPR_BUF + w * 2];
                    let hi = hw.ram[ram::SPR_BUF + w * 2 + 1];
                    hw.vdc.write(2, lo);
                    hw.vdc.write(3, hi);
                    last_hi = hi;
                }
                let next_idx = idx + 1;
                hw.ram[ram::SPR_IDX] = next_idx;
                cpu.a = last_hi;
                cpu.p |= flag::C;
                cpu.p &= !flag::V;
                set_nz(cpu, next_idx);
            } else {
                cpu.a = 0x00;
                cpu.p &= !flag::C;
                set_nz(cpu, 0);
            }
        }
        // 56: EX_SETRCR ($E0A8) — RCR = (X << 8) | A
        56 => {
            hw.vdc.write(0, 0x06);
            hw.vdc.write(2, cpu.a);
            hw.vdc.write(3, cpu.x & 0x03);
            hw.ram[zp::VDC_REG] = 0x06;
            set_nz(cpu, cpu.a);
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
        // 59: EX_SETDMA ($E0B1) — triggers VDC VRAM-to-VRAM DMA: SOUR=_bx, DESR=_dx, LENR=_cx
        // (copies LENR+1 words) and restores selected VDC register from $20F7 into A (confirmed
        // via forge-firmware on Mahjong Sword, Cosmic Fantasy 4, and Super Schwarzschild).
        59 => {
            let sour = read16_zp(hw, zp::BL);
            let desr = read16_zp(hw, zp::DL);
            let lenr = read16_zp(hw, zp::CL);
            hw.vdc.write(0, 0x10); // SOUR
            hw.vdc.write(2, (sour & 0xFF) as u8);
            hw.vdc.write(3, (sour >> 8) as u8);
            hw.vdc.write(0, 0x11); // DESR
            hw.vdc.write(2, (desr & 0xFF) as u8);
            hw.vdc.write(3, (desr >> 8) as u8);
            hw.vdc.write(0, 0x12); // LENR (triggers VRAM->VRAM DMA of LENR+1 words)
            hw.vdc.write(2, (lenr & 0xFF) as u8);
            hw.vdc.write(3, (lenr >> 8) as u8);
            let prev_reg = hw.ram[zp::VDC_REG];
            hw.vdc.write(0, prev_reg);
            cpu.a = prev_reg;
            set_nz(cpu, prev_reg);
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
            cpu.a = 0;
            cpu.x = 0;
            set_nz(cpu, 0);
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
            cpu.a = 0;
            cpu.x = 0;
            set_nz(cpu, 0);
        }
        // 68: MA_SQRT ($E0CC)
        68 => {
            let a = f64::from(read16_zp(hw, zp::AL));
            let r = a.sqrt() as u8;
            hw.ram[usize::from(zp::CL & 0x1FFF)] = r;
            cpu.a = r;
            set_nz(cpu, r);
        }
        // 69: MA_SIN ($E0CF) — A=angle in degrees (0..=90), returns round(256 * sin(A)) in A
        // (clamped to 255) and X=angle, C=0, V=0 (confirmed on Puyo Puyo CD).
        69 => {
            let deg = cpu.a.min(90);
            let val = (f64::from(deg).to_radians().sin() * 256.0).round().clamp(0.0, 255.0) as u8;
            cpu.x = deg;
            cpu.a = val;
            cpu.p &= !(flag::C | flag::V);
            set_nz(cpu, val);
        }
        // 70: MA_COS ($E0D2) — A=angle in degrees (0..=90), returns sin(90 - A) in A and
        // X=90-A, C=0, V=0 (confirmed on Develo Starter Kit).
        70 => {
            let deg = 90u8.saturating_sub(cpu.a);
            let val = (f64::from(deg).to_radians().sin() * 256.0).round().clamp(0.0, 255.0) as u8;
            cpu.x = deg;
            cpu.a = val;
            cpu.p &= !(flag::C | flag::V);
            set_nz(cpu, val);
        }
        // 71: MA_ATN ($E0D5) — returns arctan(_ax / _bx) in degrees (0..=90) in A.
        71 => {
            let num = f64::from(read16_zp(hw, zp::AL));
            let den = f64::from(read16_zp(hw, zp::BL));
            let deg = if den == 0.0 {
                if num == 0.0 { 0 } else { 90 }
            } else {
                (num / den).atan().to_degrees().round().clamp(0.0, 90.0) as u8
            };
            cpu.a = deg;
            cpu.p &= !(flag::C | flag::V);
            set_nz(cpu, deg);
        }
        // 72: PSG_BIOS ($E0D8) — System Card 3.0 PSG sound driver control
        72 => {
            hw.sync_psg();
            let func = hw.ram[usize::from(zp::DH & 0x1FFF)];
            let al = hw.ram[usize::from(zp::AL & 0x1FFF)];
            let ah = hw.ram[usize::from(zp::AH & 0x1FFF)];
            let ax = u16::from_le_bytes([al, ah]);
            match func {
                0 => {
                    // PSG_ON: _al = 0 -> TIQ timer (~120 Hz), _al = 1 -> VSync/IRQ1 driven (no TIQ).
                    hw.psg_driver.enabled = true;
                    hw.psg_driver.vsync_mode = (al & 0x01) != 0;
                    hw.ram[0x00E7] = 0x80 | (al & 0x01);
                    if al == 0 {
                        cpu.timer.reload = 0x3A;
                        cpu.timer.counter = 0x3A;
                        cpu.timer.enabled = true;
                        cpu.irq_disable &= !0x04;
                    } else {
                        cpu.timer.enabled = false;
                    }
                    cpu.a = 1;
                    set_nz(cpu, 1);
                }
                1 => {
                    // PSG_OFF: stop timer and mute all PSG channels.
                    cpu.timer.enabled = false;
                    hw.psg_driver.enabled = false;
                    psg_driver::stop_tracks(hw, true, true, 0x3F);
                    hw.ram[0x00E7] |= 0x80;
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
                2 => {
                    // PSG_INIT: clear PSG driver workspace ($22D4..=$22EA), mute channels, set Carry.
                    psg_driver::stop_tracks(hw, true, true, 0x3F);
                    hw.psg.write(1, 0xFF); // Global stereo balance full
                    hw.psg_driver.main_paused = false;
                    hw.psg_driver.fade_atten = 0;
                    hw.psg_driver.fade_speed = 0;
                    hw.psg_driver.fade_cnt = 0;
                    hw.ram[0x02D4..=0x02EA].fill(0);
                    cpu.p |= flag::C;
                    set_nz(cpu, cpu.a);
                }
                3 => {
                    // PSG_BANK: record data banks in $22EB/$22EC, return A = _ah.
                    hw.psg_driver.bank1 = al;
                    hw.psg_driver.bank2 = ah;
                    hw.ram[0x02EB] = al;
                    hw.ram[0x02EC] = ah;
                    cpu.a = ah;
                    set_nz(cpu, ah);
                }
                4..=9 => {
                    // PSG_TRACK ($04) -> $22D0/$22D1, PSG_WAVE ($05) -> $22D2/$22D3,
                    // PSG_ENV ($06) -> $22D5/$22D6, PSG_FM ($07) -> $22D7/$22D8,
                    // PSG_PE ($08) -> $22D9/$22DA, PSG_PC ($09) -> $22DB/$22DC.
                    let off = match func {
                        4 => {
                            hw.psg_driver.track_tbl = ax;
                            0x02D0
                        }
                        5 => {
                            hw.psg_driver.wave_tbl = ax;
                            0x02D2
                        }
                        6 => {
                            hw.psg_driver.env_tbl = ax;
                            0x02D5
                        }
                        7 => {
                            hw.psg_driver.fm_tbl = ax;
                            0x02D7
                        }
                        8 => {
                            hw.psg_driver.pe_tbl = ax;
                            0x02D9
                        }
                        _ => {
                            hw.psg_driver.pc_tbl = ax;
                            0x02DB
                        }
                    };
                    hw.ram[off] = al;
                    hw.ram[off + 1] = ah;
                    cpu.a = ah;
                    set_nz(cpu, ah);
                }
                0x0A | 0x0B => {
                    // PSG_SET ($0A) / PSG_PLAY ($0B): start BGM or SFX track `_al`.
                    let started = psg_driver::play_song(cpu, hw, al);
                    if started != 0 {
                        hw.ram[0x00E7] &= !0x80;
                        hw.ram[0x02E1] = al;
                    }
                    cpu.a = started;
                    set_nz(cpu, started);
                }
                0x0C => {
                    // PSG_MSTAT: return bitmask of active main BGM channels.
                    let st = hw.psg_driver.main_status();
                    cpu.a = st;
                    set_nz(cpu, st);
                }
                0x0D => {
                    // PSG_SSTAT: return bitmask of active sub / SFX channels.
                    let st = hw.psg_driver.sub_status();
                    cpu.a = st;
                    set_nz(cpu, st);
                }
                0x0E => {
                    // PSG_MSTOP: stop main BGM channels.
                    psg_driver::stop_tracks(hw, true, false, al);
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
                0x0F => {
                    // PSG_SSTOP: stop sub / SFX channels.
                    psg_driver::stop_tracks(hw, false, true, al);
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
                0x10 => {
                    // PSG_ASTOP: stop all main and sub channels.
                    psg_driver::stop_tracks(hw, true, true, al);
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
                0x11 => {
                    // PSG_MVOFF: pause/mute main BGM channels.
                    hw.psg_driver.main_paused = true;
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
                0x12 => {
                    // PSG_CONT: resume paused main BGM channels.
                    hw.psg_driver.main_paused = false;
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
                0x13 => {
                    // PSG_FDOUT: fade out main BGM at speed `_al`.
                    hw.psg_driver.fade_speed = al.max(1);
                    hw.psg_driver.fade_cnt = 0;
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
                0x14 => {
                    // PSG_DCNT: set delay counter.
                    hw.psg_driver.delay_cnt = al;
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
                _ => {
                    cpu.a = 0;
                    set_nz(cpu, 0);
                }
            }
        }
        // 73: GRP_BIOS ($E0DB) - System Card 3.0 2D bitmap/line/font graphics subsystem.
        73 => {
            grp_bios::dispatch(cpu, hw);
        }
        // 74: EX_MEMOPEN ($E0DE) -> Super CD-ROM² 192 KB RAM ($68..$80):
        // Sets A=$68, X=$03, preserves Y, Carry clear (confirmed on Sapphire, Doukyuusei,
        // Bakuden, Patlabor, Shin Megami Tensei, and Yuna HuVIDEO).
        74 => {
            cpu.a = 0x68;
            cpu.x = 0x03;
            cpu.p &= !flag::C;
            set_nz(cpu, 0x68);
        }
        // 75: PSG_DRIVE ($E0E1) — step built-in System Card 3.0 PSG sequencer by one tick.
        75 => {
            hw.sync_psg();
            psg_driver::drive(cpu, hw);
            cpu.a = 0x00;
            cpu.x = 0xFF;
            cpu.y = 0x00;
            cpu.p |= flag::C;
            cpu.p &= !flag::V;
            set_nz(cpu, 0);
        }
        // 76: EX_COLORCMD ($E0E4, also invoked by VBlank IRQ1): System Card VCE color palette
        // queue ($221F..$2225). Observed via forge-firmware on Tengai Makyou, Lord of Wars,
        // Might and Magic III, and The Pro Yakyuu:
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
            cpu.a = 0;
            cpu.p &= !flag::C;
            set_nz(cpu, 0);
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

/// Finishes a paced built-in `CD_READ` wait when `cd_read_wait_frames == 0`, restoring saved
/// return registers and popping the caller's `JSR` return address. Returns `true` if finished.
pub(crate) fn finish_cd_wait(cpu: &mut Huc6280, hw: &mut Hardware) -> bool {
    if hw.cdrom.cd_read_wait_frames > 0
        || ((cpu.p & flag::I) == 0 && (hw.vdc.irq_pending || hw.vdc2.irq_pending))
    {
        return false;
    }
    let [a, x, y, p] = hw.cdrom.cd_read_saved;
    cpu.a = a;
    cpu.x = x;
    cpu.y = y;
    cpu.p = p;
    cpu.s = cpu.s.wrapping_add(1);
    let lo = hw.read(cpu.map_addr(0x2100 | u16::from(cpu.s)));
    cpu.s = cpu.s.wrapping_add(1);
    let hi = hw.read(cpu.map_addr(0x2100 | u16::from(cpu.s)));
    cpu.pc = u16::from_le_bytes([lo, hi]).wrapping_add(1);
    true
}
