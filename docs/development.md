# Development

You need the Rust toolchain pinned in `rust-toolchain.toml`.

```sh
cargo build --release
cargo test --workspace
tools/check.sh          # everything CI runs; run before every push
tools/check.sh clippy   # single check: format, clippy, tests, bins, licenses, or markdown
```

`tools/check.sh` also requires two tools:

```sh
cargo install --locked cargo-deny
cargo install --locked --git https://github.com/emuforge/forge forge-docs
```

On Linux, building the standalone app requires `libasound2-dev` and `libudev-dev`.

## Running apps, libretro, and WebAssembly

Standalone app:

```sh
cargo run --release -p pcemu -- path/to/game.pce
cargo run --release -p pcemu -- path/to/disc.chd
```

Libretro and `forge-c` dynamic library:

```sh
cargo build --release -p pcemu-libretro
# Produces target/release/libpcemu_libretro.so on Linux (or .dylib / .dll)
forge-libretro-check target/release/libpcemu_libretro.so path/to/game.pce
```

WebAssembly core (requires `rustup target add wasm32-unknown-unknown`):

```sh
cargo build --release --target wasm32-unknown-unknown -p pcemu-wasm
```

## HuC6280 SingleStepTests

`crates/pce-huc6280/tests/single_step.rs` verifies all 256 HuC6280 opcodes and bus cycles against
`SingleStepTests/huc6280` (MIT, stored outside this repository). Set `HUC6280_TESTS` to the `v1/`
directory containing `.json.bin` test files:

```sh
HUC6280_TESTS=/path/to/huc6280/v1 cargo test --release -p pce-huc6280 --test single_step -- --nocapture
```

Without `HUC6280_TESTS` (or `/tmp/chip-tests/huc6280/v1`), the test prints a skip notice and
passes so CI runs cleanly without external datasets.

## Developer runner (`pcemu-dev`) and compatibility lab (`pcemu-lab`)

`apps/pcemu-dev` runs `pcemu-core` headlessly for verification, benchmarking, screenshots, and
audio dumps alongside forge's `tools/builds.py`:

| Subcommand | Purpose |
|---|---|
| `pcemu-dev run GAME [--frames N] [--headless]` | Prints JSON with `us`/frame and final RAM hash |
| `pcemu-dev verify GAME --out FILE [--frames N]` | Writes 32 bytes/frame (memory, picture, sound, savestate hashes) |
| `pcemu-dev core GAME --out FILE [--frames N] [--headless]` | Writes 8 bytes/frame (memory + sound hash, invariant under `--headless`) |
| `pcemu-dev reload GAME [--frames N]` | Verifies mid-run savestate round-trip determinism |
| `pcemu-dev shot GAME --at A,B,... --out PREFIX` | Writes PPM screenshots at specified frames |
| `pcemu-dev wav GAME --out FILE [--frames N]` | Writes 44.1 kHz stereo 16-bit WAV audio |
| `pcemu-dev info GAME` | Prints detected hardware, mapper, region, and SHA-1 ID |

Common flags: `--hold F:NAMES` (or `F-G:NAMES`), `--sgx`, `--usa`, `--japan`, `--headless`.

Example comparison between two builds (`OLD` and `NEW`):

```sh
../forge/tools/builds.py cases games.json --games GAMES --end .zip -- --frames 1800
../forge/tools/builds.py compare OLD NEW games.json --out results.jsonl
../forge/tools/builds.py reload NEW games.json
../forge/tools/builds.py times OLD NEW games.json --quiet
```

`apps/pcemu-lab` runs unattended library sweeps and `steady` determinism verification over
`apps/pcemu-lab/games.tsv`:

```sh
cargo build --release -p pcemu-lab
target/release/pcemu-lab steady path/to/game.pce
```

## Watching the original

With a dump of **your own** NEC Super System Card 3.0, `pcemu-dev` (built with `--features
firmware`, off by default and never in published builds) can run the original System Card and
observe strictly the public game-to-BIOS boundary via `forge-firmware`
([the firmware rules](https://github.com/emuforge/harness/blob/main/guides/firmware.md)):

```sh
cargo build --release -p pcemu-dev --features firmware --target-dir target/firmware
FW=target/firmware/release/pcemu-dev

$FW compare DISC.chd --firmware DUMP.pce --frames 2400
$FW boundary DISC.chd --firmware DUMP.pce --frames 2400
$FW romreads DISC.chd --firmware DUMP.pce --frames 2400
```

- `compare` runs both the original System Card and our replacement at each `$E000`-`$E0FF` call
  from the exact same machine state and reports register/RAM/VRAM divergences (`--detail`,
  `--only`, `--watch`).
- `boundary` logs public call entries, arguments, and return registers.
- `romreads` records which fixed ROM addresses games read directly (such as `$FFF4`/`$FFF5`).
- `run` refuses `--firmware` so no timing or compatibility result ever comes from a proprietary
  ROM. Known System Card dump SHA-1s live in `apps/pcemu-dev/src/main.rs` as facts only.
- Over a library of discs, forge's `tools/firmware.py` ranks routines by how many discs diverge.
  Every observed rule must be recorded in [System Card replacement](hw/system-card.md).

## Android APK build

`apps/pcemu` exposes `EMULATOR`, `CORE`, and (under the default `activity` feature) `android_main`
for `forge-app`'s `ForgeActivity`. To build locally (requires Android SDK, NDK,
`aarch64-linux-android` target, and `cargo-ndk`):

```sh
../forge/tools/android-apk.sh pcemu org.emuforge.pcemu pcemu target/android/pcemu.apk
adb install -r target/android/pcemu.apk
```

## This documentation

All documentation lives in `docs/` as plain Markdown and is checked by `forge-docs check .`.
Follow [the documentation guide](https://github.com/emuforge/harness/blob/main/guides/documentation.md),
and keep `docs/` and `docs/releases.md` updated in the same piece of work as code or release
changes. To browse Rustdoc locally:

```sh
cargo doc --workspace --no-deps --open
```
