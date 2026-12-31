<p align="center">
  <img src="assets/logo/pcemu-text.svg" alt="pcemu" width="420">
</p>

A PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM² emulator in Rust, written
from scratch as part of [emuforge](https://emuforge.org).

`docs/status.md` says what works today.

- **Documentation:** <https://emuforge.org/emulators/pcemu/docs/>
- **What games do on it:** <https://emuforge.org/emulators/pcemu/compatibility/>
- **All-in-one app:** [emuforge](https://emuforge.org/frontend/) runs pcemu and every other emuforge core on Linux, macOS, Windows, Android, and iOS.
- **Self-hosted library:** [emuserver](https://emuforge.org/server/) serves your games in any browser, streams from your server (including on-demand disc streaming for CD-ROM2), and syncs saves with the emuforge app.
- **In the browser:** [wasmemu](https://emuforge.org/web/) embeds WebAssembly emuforge cores on websites and web apps via hosted `stable` and `nightly` channels at `wasmemu.emuforge.org`.
- **To help,** with an agent or without, start from the
  [harness](https://github.com/emuforge/harness).

pcemu builds on public hardware research and test suites, which `ATTRIBUTION.md`
credits. You need your own games. None are here, and please do not ask for any.

MPL-2.0 (`COPYING`).
