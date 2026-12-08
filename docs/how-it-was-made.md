# How it was made

pcemu is our own implementation of the PC Engine / TurboGrafx-16, SuperGrafx,
and CD-ROM² family in Rust under MPL-2.0, written from public hardware
documentation, test suites, and boundary observations. See
[ATTRIBUTION.md](../ATTRIBUTION.md) for sources and
[the harness guide](https://github.com/emuforge/harness/blob/main/guides/from-scratch.md)
for the rules followed.

## Owner decisions and agent work

| Area | Owner decision | Agent work |
|---|---|---|
| Approach and license | Write from scratch under MPL-2.0 (no ported emulator base) | Hardware survey, license review, crate architecture, implementation, tests, documentation |
| Hardware scope | PC Engine / TurboGrafx-16, SuperGrafx, CD-ROM² / Super CD-ROM² / Arcade Card; retail licensed games in the compatibility database | HuC6280, VDC, VCE, VPC, PSG, HuCard mappers, CD-ROM² / ADPCM / Arcade Card |
| System Card BIOS | Own open-source replacement; developer's own Super System Card 3.0 dump watched only at the boundary via `pcemu-dev --features firmware` (`forge-firmware`); training guesses allowed only when proven by games | Boundary harness, BIOS replacement routines, per-routine evidence in `docs/hw/system-card.md` |
| Logo | Owner-provided `pcemu-text.svg`, `pcemu-icon.svg`, and `pcemu-mark.svg` | Installed SVGs and rendered Linux icon |

## Build order and verification

1. **Survey and scaffold:** Surveyed existing emulators, public hardware notes,
   and test suites; scaffolded `pcemu` and `pcemu-compatibility` under MPL-2.0.
2. **HuC6280 CPU:** Implemented in `crates/pce-huc6280` and verified against
   `SingleStepTests/huc6280` (MIT).
3. **HuCard & SuperGrafx core, apps, and lab:** Implemented in `crates/pcemu-core`
   and wired to `forge-app`, `forge-libretro`, `forge-wasm`, `forge-sweep`, and
   `pcemu-dev`.
4. **CD-ROM², Arcade Card, and System Card replacement:** Implemented over
   `forge-disc` and validated with `forge-firmware` boundary watching.

## What this can and cannot show

- CPU instruction and cycle verification rests on `SingleStepTests/huc6280`
  (which is generated from Mesen and covers flat 2 MB memory without peripheral
  wait states).
- The owner does not currently have a flash cart or hardware debug interface for
  their PC Engine console, so hardware edge cases have not been measured directly
  on real silicon yet.
- Automated lab sweeps verify boot, picture, responsiveness, determinism, and
  savestate reload; calling a game playable requires a human playtest or a movie
  verified to its ending.
