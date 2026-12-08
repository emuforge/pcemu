# PC Engine / TurboGrafx-16 games

pcemu plays PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM² / Super CD-ROM² /
Arcade Card games from HuCard images (`.pce`, `.sgx`, `.zip`) and optical disc
images (`.cue`/`.bin`, `.chd`, `.zip`), with its own open-source System Card 3.0
replacement so no proprietary BIOS file is required. [Status](status.md) says
how far along it is.

## Where it comes from

pcemu is our own implementation in Rust under MPL-2.0, written from public
hardware documentation, chip data sheets, licensed test suites, and black-box
observations of games. It is not ported from any other PC Engine emulator.
Thanks to Charles MacDonald, the Archaic Pixels / PCEdev community, the
SingleStepTests project, and the researchers whose public hardware notes made
this possible. [The credits](../ATTRIBUTION.md) and
[How it was made](how-it-was-made.md) have the details.

## What we added

- **Pure-Rust HuC6280, VDC, VCE, VPC, PSG, and CD-ROM² core**, built from
  scratch under MPL-2.0 with deterministic stepping and versioned savestates
  ([Architecture](architecture.md)).
- **Built-in Super System Card 3.0 replacement** for CD-ROM², Super CD-ROM², and
  Arcade Card discs, including a `"HUBM"` 2 KB BRAM filesystem, Sector 1 IPL
  splash loader, and original bitmap font renderer for `EX_GETFNT`, requiring
  only the game disc ([System Card replacement](hw/system-card.md)).
