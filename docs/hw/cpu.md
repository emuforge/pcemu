# HuC6280 CPU, MMU, timer, and interrupts

The Hudson Soft HuC6280 (`crates/pce-huc6280`) is a custom CMOS microprocessor based on the WDC
65C02, adding an integrated 21-bit Memory Management Unit (MMU), software-selectable high/low
clock speeds, block memory transfers, direct VDC port writes, an internal 7-bit countdown timer,
a 3-line maskable interrupt controller, and a 6-channel wavetable PSG (documented in
[PSG sound](psg.md)).

## Architectural registers and addressing

| Register | Width | Purpose |
|---|---|---|
| `A`, `X`, `Y` | 8-bit | Accumulator and index registers |
| `S` | 8-bit | Stack pointer, indexing logical `$2100`-`$21FF` (via `MPR1`) |
| `P` | 8-bit | Status flags: `N` (`$80`), `V` (`$40`), `T` (`$20`), `B` (`$10`), `D` (`$08`), `I` (`$04`), `Z` (`$02`), `C` (`$01`) |
| `PC` | 16-bit | Logical program counter (`$0000`-`$FFFF`) |
| `MPR0`-`MPR7` | 8 x 8-bit | Maps each 8 KB logical page (`bits 15..13`) to one of 256 physical banks (`0x000000`-`0x1FFFFF`) |
| `mpr_latch` | 8-bit | Last non-zero MPR value latched by `TAM`/`TMA` (returned by `TMA #$00`) |

- **Zero page and stack:** Zero page accesses logical `$2000`-`$20FF` and the hardware stack
  accesses `$2100`-`$21FF`, both translated through `MPR1` (normally physical bank `$F8` work
  RAM).
- **Reset state:** `S = $FF`, `P = flag::I` (`$04`), `high_speed = false` (1.79 MHz), `MPR0`-
  `MPR7 = $00`, and `PC` is fetched from `$FFFE`-`$FFFF` in bank `$00`.
- **MPR instructions:**
  - `TAM #imm` (`$53`) writes `A` to every `MPR[n]` whose bit `n` is set in `imm` and updates
    `mpr_latch`.
  - `TMA #imm` (`$43`) loads `A` with the bitwise OR of every `MPR[n]` whose bit is set in `imm`
    (or returns `mpr_latch` when `imm == 0`).

## Clock speeds

The console master clock is **21.477272... MHz** (`6 * NTSC colorburst`):

| Mode | Instruction | CPU frequency | Master cycles per CPU cycle |
|---|---|---|---|
| High speed | `CSH` (`$D4`) | 7.15909 MHz | 3 |
| Low speed (reset default) | `CSL` (`$54`) | 1.78977 MHz | 12 |

## Instruction extensions over WDC 65C02

- **Memory ALU (`T` flag, `P` bit 5):** `SET` (`$F4`) sets `P.T`. On the immediately following
  instruction, `ORA`, `AND`, `EOR`, and `ADC` read from and write back to `ZP[X]` (`$2000 + X`)
  in place rather than `A`, leaving `A` unchanged (+3 CPU cycles). Every instruction other than
  `SET` clears `P.T`.
- **Block transfers:** `TII` (`$73`, src++/dst++), `TDD` (`$C3`, src--/dst--), `TIN` (`$D3`,
  src++/dst fixed), `TIA` (`$E3`, src++/dst alternates +0/+1), and `TAI` (`$F3`, src alternates
  +0/+1 / dst++) push `Y`, `A`, `X`, read 16-bit `src`, `dst`, and `len` (`0` = 65,536 bytes),
  copy at 6 CPU cycles/byte (`17 + 6 * len` CPU cycles total), and restore `X`, `A`, `Y`.
- **Direct VDC writes:** `ST0` (`$03`), `ST1` (`$13`), and `ST2` (`$23`) write an immediate byte
  directly to VDC ports `0`, `2`, and `3`, bypassing `MPR` translation (routed to VDC #1 or VDC
  #2 by SuperGrafx `VPC $0E`).
- **Register and bit helpers:** `SXY`, `SAX`, `SAY`, `CLA`, `CLX`, `CLY`, `BSR`, `TST`,
  `RMB0`-`RMB7`, `SMB0`-`SMB7`, `BBR0`-`BBR7`, `BBS0`-`BBS7`.
- **BCD arithmetic and `BIT #imm`:** With `P.D = 1`, `ADC` and `SBC` take +1 CPU cycle, set `N`
  and `Z` from the BCD result, and leave `V` unchanged. `BIT #imm` (`$89`) updates `N`, `V`, and
  `Z`.

## Internal I/O registers (physical bank `$FF`)

When `internal_io = true` (normal console execution), accesses to physical bank `$FF` intercept
on-chip peripherals directly inside `Huc6280`:

| Bank `$FF` offset | Read | Write |
|---|---|---|
| `$0800`-`$0BFF` | Returns CPU `io_buffer` (PSG is write-only) | Updates `io_buffer` and forwards write to PSG |
| `$0C00`-`$0FFF` (mirrored /2) | `(timer.counter & $7F) \| (io_buffer & $80)` | Even (`$0C00`): 7-bit timer reload latch (`0..=127`). Odd (`$0C01`): bit 0 enables/disables timer (`0 -> 1` reloads `counter` and resets 3,072-cycle prescaler) |
| `$1000`-`$13FF` | Forwarded to joypad port | Updates `io_buffer` and forwards to joypad port |
| `$1400`-`$17FF` (mirrored /4) | `$1402`: `(irq_disable & $07) \| (io_buffer & $F8)`. `$1403`: `(pending & $07) \| (io_buffer & $F8)` | `$1402`: sets 3-bit IRQ disable mask (`1` = masked). `$1403`: acknowledges and clears `TIQ` |

## Step-by-step walkthrough: interrupt recognition and `CLI` delay

1. **Priority order:** Non-maskable `NMI` (`$FFFC`) is checked first. If no NMI is pending and
   the effective IRQ inhibit bit is `0`, maskable lines are masked by `!irq_disable` and checked
   in fixed priority order:
   1. `TIQ` (bit 2, `$FFFA`) - internal 7-bit timer underflow (`3,072` master cycles per tick,
      fixed to 7.159 MHz / 1024 regardless of `CSH`/`CSL`).
   2. `IRQ1` (bit 1, `$FFF8`) - HuC6270 VDC (or VDC #2 on SuperGrafx).
   3. `IRQ2` (bit 0, `$FFF6`) - CD-ROM2 SCSI-1 / ADPCM (shared with `BRK`).
2. **One-instruction `CLI` / `SEI` / `PLP` delay:** Inside an `IRQ1` handler, games commonly
   execute `CLI` immediately followed by `LDA $0000` (acknowledging the VDC status register).
   Because `prev_irq_inhibit` holds the previous `P.I` value across the boundary after `CLI`,
   `SEI`, or `PLP`, the `LDA $0000` executes before the CPU samples `IRQ1` again, preventing a
   spurious re-entry loop. `RTI` updates `P.I` immediately with no delay.
3. **Service sequence:** Taking an interrupt pushes `PC` (high then low) and `P` (with `B = 0`,
   `T = 0`), sets `P.I = 1`, clears `P.D` and `P.T`, fetches the 16-bit vector from `$FFF6`-
   `$FFFC` via `MPR7`, and charges 8 CPU cycles.

## Execution optimizations (`run_budget`)

- **4-byte prefetch (`Ahead`):** When `PC` is in a pure memory bank with at least 4 bytes before
  the 8 KB boundary, instruction bytes are read from a 4-byte slice without re-evaluating `MPR`.
- **Wait-loop skipping:** When a backward branch returns to the exact same CPU registers, flags,
  and MPRs without setting `stirred` (no writes, no I/O accesses, no pending enabled IRQs),
  whole loop iterations are skipped directly up to the scanline budget or next timer underflow.
- **Overclock scaling:** When `overclock_percent > 100`, `scale_master` scales elapsed CPU master
  cycles back to 1x master time (with fractional remainder tracking) before ticking the internal
  timer and `Hardware::frame_master`, keeping timer and PSG rates at stock speed.

## Sources, verification, and known gaps

- **Sources:** Charles MacDonald's *PC Engine Technical Documentation* (`pcetech.txt`), public
  HuC6280 / WDC 65C02 instruction tables, and Archaic Pixels / PCEdev notes (facts only).
- **Verification:** `crates/pce-huc6280/tests/single_step.rs` tests all 256 opcodes and bus
  cycles against `SingleStepTests/huc6280` (MIT).
- **Known gaps:** Exact sub-instruction peripheral wait-state insertion during block transfers
  (`TII`/`TIN`/`TIA`) and real-silicon open-bus edge cases have not yet been measured on a
  physical console.
