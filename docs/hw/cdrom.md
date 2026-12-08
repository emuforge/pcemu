# CD-ROM², Super CD-ROM², ADPCM, and Arcade Card

pcemu emulates the NEC CD-ROM² unit, Super CD-ROM² memory expansion, OKI
MSM5205 ADPCM audio, CD-DA playback, and the NEC Arcade Card Pro / Duo.

## Memory map

| Physical banks | Size | Hardware |
|---|---|---|
| `$00–$1F` | 256 KB | Built-in open-source System Card 3.0 replacement |
| `$40–$43` | 4 ports | Arcade Card direct data windows (ports 0–3) |
| `$68–$7F` | 192 KB | Super CD-ROM² RAM |
| `$80–$87` | 64 KB | Standard CD-ROM² RAM |
| `$F7` | 2 KB | Battery-backed BRAM (unlocked via `$1807` bit 7, locked on `$1803` read) |

## SCSI-1 controller (`$1800–$180F`, `$18C1–$18C3`)

- `$1800` reports SCSI bus phase signals (`BSY`, `REQ`, `MSG`, `CD`, `IO`) and
  selects the drive on write.
- `$1801` holds the SCSI data bus; `$1802` carries `ACK` (bit 7) and the CD/ADPCM
  `IRQ2` enable mask (bits 6..2); `$1803` reports active `IRQ2` flags and toggles
  the L/R CD-DA peak meter (`$1805–$1806`).
- `$1808` reads `DATA_IN` with automatic `ACK` handshaking for burst `TIN`/`TIA`
  sector transfers.
- `$18C1–$18C3` return `0xAA, 0x55, 0x00` and `$18C5–$18C7` return
  `0xAA, 0x55, 0x03` to identify Super CD-ROM² / System Card 3.0 RAM.
- Supported SCSI commands: `0x00` (`TEST UNIT READY`), `0x03` (`REQUEST SENSE`),
  `0x08` (`READ(6)`), `0xD8` (`AUDIO START`), `0xD9` (`AUDIO STOP`), `0xDA`
  (`PAUSE`), `0xDD` (`READ SUBCHANNEL Q`), and `0xDE` (`GET DIR INFO`).
- Optical disc images are opened by the front end or lab through `forge-disc`
  (`.cue`/`.bin`, `.chd`, or `.zip` containing one).

## OKI MSM5205 ADPCM (`$1808–$180E`)

- 64 KB sample RAM with independent 16-bit read/write pointers, 16-bit byte
  length counter, half-full and end `IRQ2` flags, and SCSI→ADPCM DMA (`$180B`).
- Playback rate is `32000 / (16 - (freq & 15))` Hz using the OKI MSM5205
  49-entry step-size table, mixed into 44.1 kHz stereo PCM alongside PSG and
  CD-DA.

## Arcade Card (`$1A00–$1AFF`)

- 2 MB DRAM accessed through four independent ports (`$1A00`, `$1A10`, `$1A20`,
  `$1A30`, mirrored in banks `$40–$43`), each with 24-bit base, 16-bit offset
  (optional sign-extension and add-to-base triggers), and 16-bit auto-increment.
- 32-bit shift and rotate register (`$1AE0–$1AE5`) and signature bytes
  (`$1AFE = $10`, `$1AFF = $51`).
