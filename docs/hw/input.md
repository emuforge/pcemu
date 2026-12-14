# Controllers, Avenue Pad 6, and Multitap

The PC Engine has a single 8-pin controller port multiplexed in software through HuC6280 I/O
port `$1000` (mirrored across `$1000`-`$13FF` in bank `$FF`, `crates/pcemu-core/src/input.rs`).
Multi-player support uses a 5-player Multitap attached to that single port.

## Register map (`$1000`-`$13FF` in bank `$FF`)

### Writes (`Joypad::write`)

| Bit | Signal | Function |
|---|---|---|
| `0` | `SEL` | `1` selects D-pad (Up/Right/Down/Left); `0` selects action buttons (I/II/Select/Run, or III/IV/V/VI in Avenue Pad 6 phase 2). A `0 -> 1` rising edge while `CLR = 0` advances the Multitap to the next controller port (`0..=4`) |
| `1` | `CLR` | `1` resets Multitap `port = 0` and forces the read nibble to `0x00`. On a `0 -> 1` rising edge when `six_button = true`, toggles `six_phase` between standard buttons and Avenue Pad 6 buttons |

Writing `$1000`-`$13FF` also updates the HuC6280's shared `io_buffer`.

### Reads (`Joypad::read`)

| Bit(s) | Signal | Meaning |
|---|---|---|
| `7` | `!CD` | Active-low CD-ROM2 detect: `0` = CD-ROM2 unit attached, `1` = detached |
| `6` | `REGION` | Hardware region strapping: `1` = Japan (PC Engine), `0` = USA (TurboGrafx-16) |
| `5..4` | Pull-ups | Always read as `11` (`0x30`) |
| `3..0` | Data nibble | Active-low (`0` = pressed, `1` = released); forced to `0000` while `CLR = 1` |

### Data nibble layout (active-low, `CLR = 0`)

| Mode / Phase | `SEL = 1` (bits `3..0`) | `SEL = 0` (bits `3..0`) |
|---|---|---|
| Standard 2-button pad / Avenue Pad 6 phase 0 | Bit 3: Left, Bit 2: Down, Bit 1: Right, Bit 0: Up | Bit 3: Run, Bit 2: Select, Bit 1: II, Bit 0: I |
| Avenue Pad 6 phase 1 | `0000` (hardware 6-button detection signature) | Bit 3: VI, Bit 2: V, Bit 1: IV, Bit 0: III |

## Step-by-step walkthrough: reading 5 players and Avenue Pad 6

1. **Reset scan:** Software writes `$03` (`CLR = 1, SEL = 1`) then `$01` (`CLR = 0, SEL = 1`).
   The `CLR = 1` pulse resets `port = 0` (and toggles `six_phase` if Avenue Pad 6 is enabled).
2. **Read one controller:**
   - With `SEL = 1, CLR = 0`, software reads `$1000` to obtain D-pad bits `3..0` (or `0000` in
     Avenue Pad 6 second phase, telling the game that a 6-button pad is present).
   - Software writes `$00` (`SEL = 0, CLR = 0`) and reads `$1000` to obtain buttons I/II/Select/Run
     (or III/IV/V/VI in second phase).
3. **Advance Multitap:** Writing `$01` (`SEL = 1, CLR = 0`) creates a rising edge on `SEL` while
   `CLR = 0`, incrementing `port` (`0 -> 1 -> 2 -> 3 -> 4 -> 5`). Reading beyond port 4 returns
   `0x0F` (all released).
4. **Six-button scan:** Avenue Pad 6 games perform two full scan passes per frame separated by a
   `CLR` strobe, identifying the pass whose `SEL = 1` nibble reads `0x00` as buttons III-VI.

## Sources and known gaps

- **Sources:** Charles MacDonald's `pcetech.txt` and public PCEdev joypad/Multitap/Avenue Pad 6
  documentation (facts only).
- **Known gaps:** PC Engine Mouse protocol is exposed in the standalone Controls port selector
  but is not yet implemented inside `crates/pcemu-core/src/input.rs`. Per-port mixed 2-button and
  6-button detection on a single Multitap currently uses one shared `six_button` flag across ports.
