# Releasing

What the repository's workflows build, what artifacts are published, and how to build release
packages locally.

## Pre-releases and stable releases

A push to `main` runs checks and release builds via `.github/workflows/ci.yml`, which delegates to
`emuforge/forge`'s shared `emulator.yml` and `emulator-release.yml` workflows. When every job
passes on `main`, it publishes a GitHub pre-release named by the commit's short hash (prefix
`pcemu-<commit>`). Pushing a version tag (such as `0.1.0` or `v0.1.0`) publishes a stable release
with clean filenames (prefix `pcemu`) so `/releases/latest/download/...` stays constant.

Release notes come from the annotated tag message on version tags (populated from
[Releases](releases.md) by `./harness release`), or the commit message on `main` pre-releases,
followed by the CI report. Published files (shown with `<prefix>` = `pcemu-<commit>` on `main` or
`pcemu` on a stable tag):

| File | What |
|---|---|
| `<prefix>-x86_64-linux-glibc.AppImage`, `.tar.gz` | standalone Linux x86-64 app (glibc 2.28+) |
| `<prefix>-x86_64-linux-lab.tar.gz` | compatibility lab (`pcemu-lab`) for Linux x86-64 (glibc 2.28+) |
| `<prefix>-x86_64-linux-libretro.zip` | libretro + `forge-c` core (`pcemu_libretro.so` and `.info`) for Linux x86-64 glibc |
| `<prefix>-aarch64-linux-glibc.AppImage`, `.tar.gz` | standalone Linux arm64 app (glibc 2.28+) |
| `<prefix>-aarch64-linux-lab.tar.gz` | compatibility lab (`pcemu-lab`) for Linux arm64 (glibc 2.28+) |
| `<prefix>-aarch64-linux-libretro.zip` | libretro + `forge-c` core (`pcemu_libretro.so` and `.info`) for Linux arm64 glibc |
| `<prefix>-x86_64-linux-musl.AppImage`, `.tar.gz` | standalone Linux x86-64 app (musl / Alpine) |
| `<prefix>-x86_64-linux-musl-lab.tar.gz` | compatibility lab (`pcemu-lab`) for Linux x86-64 (musl) |
| `<prefix>-x86_64-linux-musl-libretro.zip` | libretro + `forge-c` core (`pcemu_libretro.so` and `.info`) for Linux x86-64 musl |
| `<prefix>-aarch64-linux-musl.AppImage`, `.tar.gz` | standalone Linux arm64 app (musl / Alpine) |
| `<prefix>-aarch64-linux-musl-lab.tar.gz` | compatibility lab (`pcemu-lab`) for Linux arm64 (musl) |
| `<prefix>-aarch64-linux-musl-libretro.zip` | libretro + `forge-c` core (`pcemu_libretro.so` and `.info`) for Linux arm64 musl |
| `<prefix>-universal-macos.zip` | universal macOS app (`arm64` + `x86_64`, macOS 12+): unpack `pcemu.app` |
| `<prefix>-universal-macos-libretro.zip` | universal libretro + `forge-c` core (`pcemu_libretro.dylib` and `.info`) for macOS |
| `<prefix>-arm64-ios.ipa` | unsigned/ad-hoc iOS arm64 app for sideloading |
| `<prefix>-arm64-ios-core.zip` | `forge-c` core framework (`pcemu_core.framework`) for iOS arm64 |
| `<prefix>-x86_64-windows.zip` | portable Windows x86-64 app (`pcemu.exe` with static MSVC CRT and companion libretro DLL) |
| `<prefix>-x86_64-windows-libretro.zip` | standalone Windows x86-64 libretro + `forge-c` core (`pcemu_libretro.dll`, `.info`, and install script) |
| `<prefix>-arm64-android.apk` | signed Android app for arm64 devices |
| `<prefix>-arm64-android-libretro.zip` | Android arm64 libretro + `forge-c` core (`pcemu_libretro_android.so` and `.info`) |
| `<prefix>-wasm32.zip` | zero-import WebAssembly core (`pcemu.wasm`, `pcemu.json`, `emuforge-wasm.mjs`, `emuforge-wasm.d.ts`) published to [wasmemu](https://emuforge.org/web/) (`stable` and `nightly` channels at `wasmemu.emuforge.org`) |
| `SHA256SUMS` | SHA-256 checksums of all release artifacts above |
| `ci-report.json` | CI job summary and timings (added after publish; not in `SHA256SUMS` and not attested) |

Each artifact carries a GitHub build provenance attestation:

```sh
gh attestation verify <file> --repo emuforge/pcemu --signer-repo emuforge/forge
```

`pcemu --version` prints the version or commit the binary was built from.

## Linux builds

Both `glibc` and `musl` builds are produced for `x86_64` and `aarch64`:

- **glibc:** built inside `forge`'s `manylinux_2_28` container targeting glibc 2.28+ (Debian 10,
  Ubuntu 18.10, Fedora 29, RHEL 8, SteamOS 3). `package-linux.sh` rejects binaries linking newer
  glibc symbols.
- **musl:** built inside `forge`'s Alpine 3.21 container with dynamic musl linking
  (`-C target-feature=-crt-static`) so `dlopen` and `pcemu_libretro.so` work on Alpine and Void
  musl.

To build and verify locally from a checkout (requires Docker or Podman and a sibling `forge`
checkout):

```sh
../forge/release/build-linux.sh .
../forge/release/check-linux.sh pcemu target/release-linux/dist "$(git rev-parse --short=7 HEAD)-local"

LIBC=musl ../forge/release/build-linux.sh .
LIBC=musl ../forge/release/check-linux.sh pcemu target/release-linux-musl/dist "$(git rev-parse --short=7 HEAD)-local"
```

## macOS, iOS, Windows, Android, and WebAssembly builds

- **macOS (`universal`):** built on `macos-15` via `../forge/release/build-macos.sh .` combining
  `aarch64-apple-darwin` and `x86_64-apple-darwin` into `pcemu.app` and `pcemu_libretro.dylib`.
  Pre-releases are ad-hoc signed.
- **iOS (`arm64`):** built on `macos-15` via `../forge/release/build-ios.sh .` targeting
  `aarch64-apple-ios`, packaging an unsigned/ad-hoc `.ipa` and `pcemu_core.framework`.
- **Windows (`x86_64`):** built on `windows-latest` via `../forge/release/build-windows.sh .` with
  static MSVC CRT linking (`+crt-static`) and verified in-box system DLL imports.
- **Android (`arm64`):** built on `ubuntu-latest` via `../forge/release/build-android.sh .`,
  signed with emuforge's keystore on `main` and version tags.
- **WebAssembly (`wasm32`):** built via `../forge/release/build-wasm.sh .` with `opt-level=3`, fat
  LTO, `wasm-opt`, and a zero-host-import smoke test.

## Workflows

| Workflow | Runs on | Does |
|---|---|---|
| `ci.yml` | pull requests, pushes to `main`, version tags (`[0-9].*`, `v[0-9].*`) | calls `emuforge/forge`'s `emulator.yml` (format, clippy, workspace tests, binary smoke checks, `forge-docs check`, `cargo-deny`) and `emulator-release.yml` (Linux x86-64/arm64 glibc + musl, macOS universal, iOS arm64, Windows x86-64, Android arm64, WebAssembly, and GitHub release publishing) |
| `report.yml` | completion of `ci.yml` | calls `emuforge/forge`'s `build-report.yml` to attach `ci-report.json`, post a Discord notification, and trigger refreshes of `hub`, `wasmemu`, and `emuforge.org` |

CI has no game files, System Card dumps, or external SingleStepTests datasets; tests requiring
external data print a skip notice and pass.
