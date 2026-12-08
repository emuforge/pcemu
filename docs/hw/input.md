# Controllers, Avenue Pad 6, and Multitap

Controllers are read through HuC6280 I/O port `$1000` (mirrored across
`$1000–$13FF`):

- **Writes:** bit 0 = `SEL` (selects D-pad when `1`, action buttons when `0`),
  bit 1 = `CLR` (resets Multitap to port 0 and toggles Avenue Pad 6 bank).
- **Reads:**
  - Bits `3..0` (active-low): when `SEL = 1`, Up / Right / Down / Left; when
    `SEL = 0`, I / II / Select / Run.
  - Bit `6`: hardware region strapping (`1` = Japan PC Engine, `0` = USA
    TurboGrafx-16).
  - Bit `7`: CD-ROM² expansion unit attached (`0` = attached, `1` = detached).
- **Avenue Pad 6:** alternating `CLR` strobes switch between standard I/II/Select/Run
  and buttons III/IV/V/VI (returning `$00` on the `SEL = 1` nibble as the
  6-button hardware signature).
- **5-player Multitap:** rising edges on `SEL` while `CLR = 0` advance through
  controller ports `0..=4`.
