# HuC6280 CPU, MMU, timer, and interrupts

The Hudson Soft HuC6280 is a custom CMOS microprocessor based on the WDC 65C02,
with an integrated 21-bit Memory Management Unit (MMU), dual clock speeds, an
internal 7-bit countdown timer, an interrupt controller, and a 6-channel
wavetable PSG (documented in [sound](psg.md)).

## Registers and addressing

- **General registers:** 8-bit `A`, `X`, `Y`, `S`, `P` (`NVTBDIZC`), and 16-bit
  `PC`.
- **Zero page and stack:** Unlike a stock 6502/65C02, zero page maps to logical
  `$2000–$20FF` and the hardware stack maps to logical `$2100–$21FF` (both
  translated through `MPR[1]`, normally bank `$F8` work RAM).
- **Memory Paging Registers (`MPR0`–`MPR7`):** Eight 8-bit bank registers divide
  the 64 KB logical address space into eight 8 KB windows (`bits 15..13` select
  the MPR), forming a 21-bit physical address (`0x000000–0x1FFFFF`, 2 MB).
  - `TAM #imm` (`$53`) writes `A` to every MPR whose bit is set in `imm` and
    updates the internal MPR latch.
  - `TMA #imm` (`$43`) loads `A` with the bitwise OR of every MPR whose bit is
    set in `imm` (or the latched value when `imm == 0`).

## Clock speeds

The console master clock is **21.47727 MHz** (6 × NTSC colorburst).

- `CSH` (`$D4`) selects **high speed** (7.159 MHz, 3 master cycles per CPU cycle).
- `CSL` (`$54`) selects **low speed** (1.790 MHz, 12 master cycles per CPU cycle).
- Reset starts in low speed with `MPR7 = $00` and `PC` loaded from `$FFFE–$FFFF`.

## Instruction extensions over 65C02

- **Memory ALU (`T` flag, bit 5 of `P`):** `SET` (`$F4`) sets `P.T`. On the
  next instruction, `ORA`, `AND`, `EOR`, and `ADC` operate on `ZP[X]`
  (`$2000 + X`) in place rather than `A`, leaving `A` unchanged (+3 cycles).
  Every instruction other than `SET` clears `P.T`.
- **Block transfers:** `TII` (`$73`), `TDD` (`$C3`), `TIN` (`$D3`), `TIA`
  (`$E3`), and `TAI` (`$F3`) push `Y`, `A`, `X`, fetch `src`, `dst`, `len`
  (`0` = 65,536 bytes), copy bytes at 6 cycles/byte (`17 + 6 × len` total), and
  restore `X`, `A`, `Y`.
- **Direct VDC writes:** `ST0` (`$03`), `ST1` (`$13`), and `ST2` (`$23`) write
  an immediate byte directly to VDC ports `0`, `2`, and `3`, bypassing MPR
  translation.
- **Bit and register helpers:** `SXY`, `SAX`, `SAY`, `CLA`, `CLX`, `CLY`, `BSR`,
  `TST`, `RMB0–7`, `SMB0–7`, `BBR0–7`, `BBS0–7`.
- **Decimal mode & `BIT #imm`:** In BCD mode (`P.D = 1`), `ADC` and `SBC` take
  +1 cycle, set `N` and `Z` from the BCD result, and leave `V` unchanged.
  `BIT #imm` (`$89`) updates `N`, `V`, and `Z`.

## Internal timer (`$0C00–$0C01`)

The timer runs off the 7.159 MHz clock divided by 1024 (**3072 master cycles**
per tick), regardless of whether the CPU is in high or low speed:

- Writing `$0C00` sets the 7-bit reload latch (`0..=127`).
- Writing `$0C01` bit 0 enables/disables the timer; a `0 → 1` transition reloads
  the counter from the latch and resets the 1024-cycle prescaler.
- Underflow from `0` reloads the counter and latches `TIQ`.
- Reading `$0C00–$0FFF` returns `(counter & $7F) | (io_buffer & $80)`.

## Interrupt controller (`$1402–$1403`)

Three maskable interrupt lines exist, checked in priority order **TIQ > IRQ1 > IRQ2**
when `P.I = 0` (after non-maskable `NMI` at `$FFFC`):

| Bit | Line | Source | Vector |
|---|---|---|---|
| 0 | `IRQ2` | External / CD-ROM² (`BRK` also uses this vector) | `$FFF6` |
| 1 | `IRQ1` | HuC6270 VDC | `$FFF8` |
| 2 | `TIQ` | Internal countdown timer | `$FFFA` |

- `$1402` reads/writes the 3-bit disable mask (`1` = disabled).
- `$1403` reads the pending status of all three lines; writing `$1403` clears `TIQ`.
- `CLI`, `SEI`, and `PLP` delay their effect on IRQ recognition by one
  instruction (allowing `CLI; LDA $0000` inside an `IRQ1` handler to acknowledge
  the VDC before re-enabling interrupts); `RTI` takes effect immediately.

## Verification

`crates/pce-huc6280/tests/single_step.rs` verifies all 256 opcodes against
`SingleStepTests/huc6280` (MIT).
