# Using pcemu

How to run HuCards and CD-ROM2 discs, configure controls and settings, manage savestates, and use
pcemu across supported platforms and front ends.

## Starting a game

pcemu opens PC Engine / TurboGrafx-16 and SuperGrafx HuCards (`.pce`, `.sgx`) and CD-ROM2 / Super
CD-ROM2 / Arcade Card discs (`.cue` with track files, or `.chd`), directly or inside `.zip`
archives. Optional 512-byte copier headers and US TurboGrafx-16 bit-swapped HuCards are detected
automatically. **No System Card BIOS ROM is required:** pcemu boots discs using its built-in
open-source Super System Card 3.0 replacement.

- **Graphical picker:** start `pcemu` with no arguments (from your desktop menu, Finder/Dock on
  macOS, or the app icon on Android/iOS) to open the system file picker.
- **Command line:**

```sh
pcemu path/to/game.pce [options]
pcemu path/to/disc.chd [options]
```

On Linux, make a downloaded AppImage executable first:

```sh
chmod +x pcemu-*.AppImage
./pcemu-*.AppImage path/to/game.zip
```

Common command-line options (shared across `forge-app` emulators):

| Option | Effect |
|---|---|
| `--data-dir DIR` | Override the data folder (saves, savestates, screenshots, settings) |
| `--fullscreen` | Start in fullscreen and save the setting |
| `--volume N` | Set output volume (`0` to `100`) for this run |
| `--state N\|FILE` | Start directly from savestate slot `0`..`9` or a `.state` file |
| `--log LEVEL` | Log verbosity: `off`, `error`, `warn`, `info` (default), `debug`, `trace` |
| `--frames N` | Exit after `N` frames (for automated runs) |
| `--screenshot-at N` | Save a screenshot at frame `N` |
| `--screenshot-dir DIR` | Directory for screenshots (default: `screenshots/` in the data folder) |
| `--control[=PATH]` | Open a local Unix control socket alongside the window |
| `--core` | Run headless-menu mode driven by JSON over stdin/stdout for a front end |
| `--install-desktop` | Install the Linux desktop entry and icon in `~/.local/share` |
| `--install-libretro DIR` | Copy the companion libretro core library and `.info` file into `DIR` |
| `--version`, `--help` | Print build version/commit or command-line help |

## Controls

pcemu supports standard 2-button PC Engine pads, 6-button Avenue Pad 6 controllers, and the
5-player Multitap via USB/Bluetooth gamepads (`gilrs`) or the keyboard (port 1). Every binding can
be customized from the menu's **Controls** page and is saved to `controls.txt`.

### Emulator hotkeys

| Key / Input | Action |
|---|---|
| `F1`, `Escape`, or gamepad Guide button | Open or close the menu (pauses the game) |
| `F2` / `F4` | Save / load state in the current slot |
| `F6` / `F7` | Previous / next savestate slot (`0` to `9`) |
| `Tab` (hold) | Fast forward |
| `F11`, `Alt+Enter`, or double-click | Toggle fullscreen |
| `F12` | Save a JPEG screenshot |

### Default PC Engine controller mapping

| Gamepad (by position) | PC Engine pad / Avenue Pad 6 |
|---|---|
| D-pad or left stick | D-pad |
| East / South | I / II |
| Start / Select | Run / Select |
| West / North | III / IV (Avenue Pad 6) |
| Left shoulder (`L1`) / Right shoulder (`R1`) | V / VI (Avenue Pad 6) |

Run `pcemu --help` to see the default keyboard bindings assigned by `forge-app`.

## Settings

The menu provides shared `forge-app` settings (Fullscreen, Aspect, VSync, Show FPS, Volume) plus
the PC Engine / SuperGrafx / CD-ROM2 settings below (defined in `apps/pcemu/src/lib.rs`). All
optional extras default to off / stock (`100%` for audio volumes).

| Setting | Values (default first unless noted) | Applies | Notes |
|---|---|---|---|
| Region | `Auto`, `Japan (PC Engine)`, `USA (TurboGrafx-16)` | On reset | Auto detects USA/Japan from filename; defaults to Japan |
| Hardware | `Auto`, `PC Engine`, `SuperGrafx` | On reset | Auto selects SuperGrafx for `.sgx` files |
| Port 1 | `2-Button Pad`, `6-Button (Avenue Pad 6)`, `PCE Mouse` | Immediately | On Controls page; core implements 2-button and 6-button pads |
| Port 2 | `2-Button Pad`, `6-Button (Avenue Pad 6)`, `PCE Mouse` | Immediately | On Controls page; core implements 2-button and 6-button pads |
| Multitap | `Off`, `On` | Immediately | On Controls page; enables 5-player controller multiplexing |
| TurboPad I | `Off`, `Slow`, `Medium`, `Fast` | Immediately | On Controls page; deterministic rapid-fire on button I |
| TurboPad II | `Off`, `Slow`, `Medium`, `Fast` | Immediately | On Controls page; deterministic rapid-fire on button II |
| Disable RUN+SELECT reset | `Off`, `On` | Immediately | On Controls page; blocks accidental soft-reset combo |
| Palette | `RGB`, `Composite` | Immediately | Linear RGB333 vs NTSC composite YUV palette matrix |
| Overscan | `Off`, `Vertical`, `Horizontal`, `Both` | Immediately | Crops border regions |
| Hi-res / NTSC blend | `Off`, `Color Bleed (Dither Blend)`, `Composite`, `S-Video`, `RGB` | Immediately | Post-process NTSC/dither-blending video filter |
| CPU overclock | `100% (Stock)`, `125%`, `150%`, `200%`, `300%`, `400%` | Immediately | Scales HuC6280 budget while locking PSG and TIQ timer to 1x master clock |
| Remove sprite limit | `Off`, `On` | Immediately | Lifts the 16 sprite-cells-per-scanline hardware cap on both VDCs |
| CD-DA volume | `0%` to `200%` in `10%` steps (default `100%`) | Immediately | CD-DA mix balance |
| ADPCM volume | `0%` to `200%` in `10%` steps (default `100%`) | Immediately | OKI MSM5205 ADPCM mix balance |
| PSG volume | `0%` to `200%` in `10%` steps (default `100%`) | Immediately | HuC6280 PSG mix balance |
| CD speed | `Console (1x)`, `2x`, `4x`, `8x`, `Fast` | Immediately | CD-ROM2 drive load speed |
| CD System Card | `Auto`, `System Card 3.0`, `System Card 2.0`, `System Card 1.0` | On reset | Selects Super CD 192 KB RAM availability (`3.0` / `Auto`) vs 64 KB (`1.0`/`2.0`) |
| Arcade Card | `Auto`, `On`, `Off` | On reset | Enables 2 MB Arcade Card DRAM on CD-ROM2 discs |
| PSG revision | `Auto`, `HuC6280`, `HuC6280A` | On reset | Auto selects HuC6280A on SuperGrafx, HuC6280 on PC Engine |
| HuCard backup RAM | `On`, `Off` | On reset | Enables 2 KB Ten no Koe 2 BRAM (`$F7`) for HuCards |

## Data directory and savestates

Default location: `$XDG_DATA_HOME/pcemu` (or `~/.local/share/pcemu`) on Linux,
`~/Library/Application Support/pcemu` on macOS, standard app data storage on Windows, and
app-private storage on Android and iOS. Use `--data-dir DIR` to override.

| Path | Contents |
|---|---|
| `settings.txt`, `controls.txt` | Saved menu settings and controller bindings (`name = value`) |
| `saves/<game id>.sav` | 2 KB `"HUBM"` formatted BRAM save data (when modified) |
| `states/<game id>/` | Ten savestate slots (`slotN.state`, `slotN.bmp`) |
| `screenshots/` | Screenshots captured with `F12` |

See [Savestates](savestates.md) for section details and limitations.

## Platform notes and the emuforge ecosystem

- **Standalone app (`forge-app`):** Ships `forge-app`'s shared mini-frontend in-game pause menu
  (`F1` / `Escape`), automatically matching the OS locale across 16 languages, with DPI-aware
  landscape and portrait layouts, savestate slot cards with thumbnails, and full mouse, keyboard,
  gamepad, and touch navigation.
- **[emuforge frontend](https://emuforge.org/frontend/):** Multi-system app for Linux, macOS,
  Windows, Android, and iOS that downloads SHA-256-verified `forge-c` cores on demand and shares
  BRAM saves and savestates with standalone builds.
- **[emuserver](https://emuforge.org/server/):** Self-hosted personal game library server with
  in-browser play, server streaming, on-demand disc streaming for CD-ROM2 discs, cross-device save
  and savestate sync, and pairing with the emuforge app.
- **[wasmemu](https://emuforge.org/web/):** Embeddable WebAssembly player (`<emuforge-player>`
  and `wasmemu-pack`) serving pcemu's `stable` and `nightly` cores at `wasmemu.emuforge.org` on
  `forge`'s shared `emuforge-worker.mjs` runtime and `wasmemu-ui.wasm` overlay.
- **Linux (x86-64 and arm64, glibc and musl):** Published as `.AppImage` and `.tar.gz` standalone
  packages, plus libretro/`forge-c` zips and lab tarballs.
- **macOS (universal arm64 + x86-64, macOS 12+):** Unpack `pcemu.app` from
  `pcemu-universal-macos.zip`. Pre-releases are ad-hoc signed; allow once in System Settings >
  Privacy & Security or run `xattr -dr com.apple.quarantine /Applications/pcemu.app`.
- **iOS (arm64):** Published as an unsigned/ad-hoc `.ipa` for sideloading plus
  `pcemu_core.framework` (`forge-c`) for multi-system front ends.
- **Windows (x86-64):** Portable `.zip` with `pcemu.exe` (static MSVC CRT) and companion
  `pcemu_libretro.dll`.
- **Android (arm64):** Install the signed `.apk`. For CD-ROM2 discs via Android's document picker,
  use `.chd` or `.zip` (a bare `.cue` cannot read sibling track files through the document
  provider).
- **WebAssembly (`wasm32`):** Zero-import browser Wasm core (`pcemu.wasm`, `pcemu.json`,
  `emuforge-wasm.mjs`, `emuforge-wasm.d.ts`) published in `pcemu-wasm32.zip` and served via
  `wasmemu.emuforge.org`.

## In a libretro front end

`apps/pcemu-libretro` builds a single dynamic library exporting both libretro (`retro_*`) and
emuforge C v0.2 (`emuforge_*`) interfaces, with embedded PC Engine controller SVG/layout assets
and HuCard/disc identification.

To install the companion libretro library and `.info` file from a desktop package into RetroArch:

```sh
pcemu --install-libretro ~/.config/retroarch/cores
```

Standalone libretro archives are also published on the
[releases page](https://github.com/emuforge/pcemu/releases) for Linux (x86-64 and arm64, glibc
and musl), macOS (universal), Windows (x86-64), and Android (arm64), alongside the iOS
`pcemu_core.framework` (`forge-c`) archive.

In libretro mode, the front end owns the window, sound, gamepads, savestates, and menu; pcemu's
settings appear as core options, and no System Card BIOS file is needed in the front end's system
directory. BRAM saves live under `pcemu/saves` in the front end's save directory.
