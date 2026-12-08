# Features

pcemu has the
[base](https://github.com/emuforge/harness/blob/main/guides/commandments.md#the-base)
that every emuforge core has, and emulates the PC Engine / TurboGrafx-16,
SuperGrafx, and CD-ROM² hardware. **State** is *done*, *in progress*, *planned*,
or *not for this console* with the reason.

## The base

| Feature | State |
|---|---|
| One binary with standard wrapping: standalone, `--core`, C API, libretro and WebAssembly | done |
| A game from its file on the command line, and the base's options | done |
| The menu overlay, from forge: pause, savestates, controls, settings, reset and quit | done |
| Window and fullscreen, aspect ratio, integer scaling, VSync, frame rate on screen, screenshots | done |
| Sound and volume | done |
| Gamepads on every port, plugged in at any time, and the keyboard | done |
| Standard button mapping, with every control able to be mapped again | done |
| The console's own saves (2 KB BRAM / Ten no Koe 2) | done |
| Ten savestate slots for each game, with pictures, and starting from a state | done |
| Settings kept between runs, and changed while a game runs | done |
| Rewind and fast forward, from forge | done |
| CD-ROM² drive speed (authentic vs fast loading) | done |
| 3D picture options, widescreen, rumble, CPU choice, host performance profile | not for this console (2D console with fixed NTSC timing and no rumble hardware) |

## The console's hardware

| Hardware | State |
|---|---|
| HuC6280 CPU (65C02 + HuC6280 extensions, MPR MMU, block transfers, timer, IRQ controller) | done |
| HuC6270 VDC (BG tiles, 64 sprites, VRAM/SATB DMA, RCR and VBLANK IRQs) | done |
| HuC6260 VCE (512-color RGB333 palette, 5.37 / 7.16 / 10.74 MHz dot clocks) | done |
| HuC6280 6-channel wavetable PSG (DDA, LFO, noise, stereo panning) | done |
| HuCard formats (`.pce`, `.sgx`, `.zip`, optional 512-byte copier header, US bit-swapped ROMs) | done |
| Special HuCards (Street Fighter II' 2.5 MB mapper, Populous 32 KB RAM, Ten no Koe 2 BRAM) | done |
| SuperGrafx (dual HuC6270 VDC, HuC6202 VPC priority windows, 32 KB work RAM) | done |
| Controllers: 2-button pad, 6-button Avenue Pad 6, 5-player Multitap | done |
| Controller: PC Engine Mouse | planned |
| CD-ROM² / Super CD-ROM² (SCSI-1 controller over CUE/BIN/CHD/ZIP, 64 KB + 192 KB RAM, CD-DA, OKI MSM5205 ADPCM) | done |
| Arcade Card Pro / Duo (2 MB RAM, 4 auto-incrementing ports, 32-bit shift register) | done |
| Built-in open-source System Card 3.0 BIOS replacement | in progress |

## Extras

Everything else is an
[extra](https://github.com/emuforge/harness/blob/main/guides/commandments.md#extras):
an optional crate that plugs in. There are none yet.
