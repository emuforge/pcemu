# The hardware

How the PC Engine / TurboGrafx-16, SuperGrafx, CD-ROM2, Super CD-ROM2, and Arcade Card work,
what registers and memory each chip exposes, and how pcemu models them. Start with
[Architecture](../architecture.md) for the crate layout, master clock table, 21-bit physical
memory map, scanline order, and lazy catch-up rules.

## Subsystems and formats

| Page | Covers |
|---|---|
| [HuC6280 CPU](cpu.md) | 65C02 + HuC6280 ISA extensions, 8-bank MPR MMU, dual 7.16 / 1.79 MHz clocks, 7-bit countdown timer, IRQ2/IRQ1/TIQ/NMI controller, wait-loop skipping, and SingleStepTests coverage |
| [VDC, VCE, and VPC](video.md) | HuC6270 VDC registers, VRAM/SATB DMA, background/sprite scanline pipeline, HuC6260 VCE palette and dot clocks, and SuperGrafx HuC6202 VPC priority windows |
| [PSG sound](psg.md) | HuC6280 6-channel wavetable PSG register map, DDA, 18-bit LFSR noise, LFO modulation, HuC6280 vs HuC6280A behavior, and lazy 44.1 kHz resampling |
| [HuCards and BRAM](hucard.md) | `.pce`/`.sgx` header stripping, US bit-swap detection, ROM mirroring, 384/768 KB dual-chip layouts, Populous RAM, Street Fighter II' 2.5 MB mapper, and 2 KB `"HUBM"` BRAM |
| [Controllers](input.md) | Joypad port `$1000` register bits, active-low nibbles, 2-button pad, 6-button Avenue Pad 6 phase switching, 5-player Multitap scanning, and region/CD strapping |
| [CD-ROM2 and Arcade Card](cdrom.md) | SCSI-1 controller phases and commands over `forge-disc`, 64 KB + 192 KB RAM, CD-DA audio, OKI MSM5205 ADPCM and DMA, and 2 MB Arcade Card ports and 32-bit shifter |
| [System Card replacement](system-card.md) | Built-in open-source Super System Card 3.0 replacement: `$E000`-`$E0E6` jump table, IPL boot and splash loader, `$20F5` interrupt dispatch, `"HUBM"` BRAM API, `EX_GETFNT` font, and boundary evidence |
