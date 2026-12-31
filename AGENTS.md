# pcemu: rules for agents and humans

pcemu is a PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM² emulator in Rust,
written from scratch under **MPL-2.0**, part of [emuforge](https://emuforge.org).
Start from the [harness](https://github.com/emuforge/harness): it has
[the ten commandments](https://github.com/emuforge/harness/blob/main/guides/commandments.md)
that every core keeps, the
[spec](https://github.com/emuforge/harness/blob/main/guides/spec.md) every
emulator meets, the
[rules](https://github.com/emuforge/harness/blob/main/guides/rules.md), how an
emulator is
[written from scratch](https://github.com/emuforge/harness/blob/main/guides/from-scratch.md),
how a console's own program is
[replaced](https://github.com/emuforge/harness/blob/main/guides/firmware.md),
how it is tested with
[movies](https://github.com/emuforge/harness/blob/main/guides/movies.md), and how
[cores and front ends](https://github.com/emuforge/harness/blob/main/guides/frontends.md)
work together. They all hold here. MUST, SHOULD and MAY are used as in RFC 2119.

- Keep `docs/` (including `docs/overview.md`, `docs/using.md`, `docs/status.md`, `docs/features.md`,
  `docs/development.md`, `docs/releasing.md`, `docs/releases.md`, `docs/architecture.md`,
  `docs/savestates.md`, `docs/how-it-was-made.md`, and `docs/hw/*.md`) and `ROADMAP.md` in sync
  with code changes in the same piece of work (no HTML, no em dashes, no per-game compatibility
  counts, verified with `forge-docs check .`). Always update `docs/releases.md` on `main` before
  cutting a version tag
  ([documentation](https://github.com/emuforge/harness/blob/main/guides/documentation.md)).
- `ATTRIBUTION.md` names the public documents, test suites, and tools that pcemu
  rests on, and what was not used.

## From-scratch source boundaries

pcemu is **our own implementation, written from public documentation, tests, and
boundary observations**, under MPL-2.0. Pass these limits to every agent or
subagent that works on it:

- **Never read the source code of any other PC Engine / TurboGrafx-16 / SuperGrafx /
  CD-ROM² / HuC6280 / HuC6270 / HuC6260 emulator**, in any language or form
  (including HDL/FPGA cores), regardless of its license.
- **Never use confidential or leaked manuals, SDKs, or console maker ROMs/disassemblies.**
- **Allowed sources:** public hardware documentation and data sheets (facts only,
  never copying text or tables), licensed test data and test programs (such as
  `SingleStepTests/huc6280` under MIT, read from outside this repository), and
  black-box observations of games.
- **System Card BIOS replacement:** HuCards need no BIOS. For CD-ROM² / Super CD-ROM² /
  Arcade Card games, pcemu includes its own open-source System Card replacement.
  Never disassemble, decompile, or copy bytes from NEC/Hudson's System Card ROM.
  Boundary-only watching of a developer's own Super System Card 3.0 dump is done
  exclusively via `pcemu-dev --features firmware` using `forge-firmware`, and
  every observed behavior is documented in `docs/hw/system-card.md`.

## Code

- Every crate has `#![forbid(unsafe_code)]`, except `apps/pcemu` (`#![deny(unsafe_code)]`
  solely for the `#[unsafe(no_mangle)]` `android_main` entry point, as in `forge-app`).
- `crates/pcemu-core` is a core that others build on, through emuforge's own
  interface. It has no code for libretro or any other front end. Its settings are
  data. A game can be unloaded and another loaded, and several cores can run at
  once.
- It is published as one binary for each platform: standalone, `--core`, a library
  with the C API, libretro (`apps/pcemu-libretro`), and WebAssembly (`apps/pcemu-wasm`).
  The modes, the app's basics, the menu, the wrapping and the button mapping are
  forge's, and pcemu has none of its own.
- The core has the
  [base](https://github.com/emuforge/harness/blob/main/guides/commandments.md#the-base)
  and stays pure. Anything else (shaders, overclocking, cheats) is an optional
  extra in `extras/<name>` with its own workspace.
- There is one standard build. No Cargo feature or environment variable may change
  what the core does or how fast it is. Developer switches (such as `firmware` in
  `pcemu-dev`) are off by default and never in published or measured builds.
- The core is deterministic. It reads no clock, random source, file or
  environment variable.
- Savestates use forge's `forge-state`. Each section has a version, and older ones
  are still read. A test records each layout.
- Emulate the hardware. Never recognise a game to treat it specially.
- `//!` on every module and `///` on every public item. Comments say what is
  true now, not how it came to be.

## Tests

- Named as a sentence that must be true. A fix has a test that fails without it.
  No test is weakened to make a check pass.
- Test programs are in git only with a license that allows it, which goes beside them.
- A test that needs external test data or a person's own game passes with a printed
  note when it is not there.

## Working

- What knows no console and the next emulator needs is made in forge or the
  harness, in the same piece of work, and not here.
- Commit each milestone as it is built (scaffold and license, CPU/bus, each
  hardware subsystem with its `docs/hw/` page, BIOS or firmware replacement,
  app/lab/packages, playtest fixes, and each optimization pass) once its tests
  pass. Never squash or bundle the build into a single commit.
- `tools/check.sh` (format, clippy, tests, bins, licenses, markdown) MUST pass
  before every push. Say which checks ran, and which did not.
- Documentation and comments describe what is there, without diaries.
- No AI attribution lines in commits. No comparison with another project.
