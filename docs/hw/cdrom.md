# CD-ROM2, Super CD-ROM2, ADPCM, and Arcade Card

pcemu emulates the NEC CD-ROM2 unit (`crates/pcemu-core/src/cdrom.rs`), Super CD-ROM2 memory
expansion, CD-DA audio playback, the OKI MSM5205 ADPCM subsystem (`crates/pcemu-core/src/adpcm.rs`),
and the NEC Arcade Card Pro / Duo (`crates/pcemu-core/src/arcade.rs`). Optical disc images
(`.cue`/`.bin`, `.chd`, or `.zip`) are read through `crates/pcemu-disc` and `forge-disc`.

## Expansion memory map

| Physical banks | Size | Hardware |
|---|---|---|
| `$00`-`$1F` | 256 KB | Built-in open-source Super System Card 3.0 replacement ([System Card replacement](system-card.md)) |
| `$40`-`$43` | 4 windows | Arcade Card direct data windows for ports 0-3 (when enabled) |
| `$68`-`$7F` | 192 KB | Super CD-ROM2 RAM (when `super_cd` is enabled) |
| `$80`-`$87` | 64 KB | Standard CD-ROM2 RAM |
| `$F7` | 2 KB | Battery-backed `"HUBM"` BRAM (unlocked by `$1807` bit 7; locked on `$1803` read) |

## CD-ROM2 and ADPCM register map (`$1800`-`$18FF` in bank `$FF`)

| Offset | Read | Write |
|---|---|---|
| `$1800` | SCSI bus phase (`BSY` `$80`, `REQ` `$40`, `MSG` `$20`, `CD` `$10`, `IO` `$08`) | SCSI select: enters `Command` phase, asserts `REQ`, clears command buffer |
| `$1801` | Current SCSI data bus byte (`DATA_IN`, `Status`, or `MessageIn`) | Latches outgoing SCSI command byte (`data_latch`) |
| `$1802` | `irq_enable \| (ack << 7)` | Sets `irq_enable` (`bits 6..2`) and `ACK` (bit 7); falling edge of `ACK` consumes current SCSI byte |
| `$1803` | Active `IRQ2` flags (`bits 6..2`), L/R peak toggle (bit 1), bit 0 = `1`; **reading locks BRAM** | Ignored |
| `$1804` | `$00` | Bit 1 (`$02`): resets SCSI bus to `BusFree` |
| `$1805` / `$1806` | CD-DA peak amplitude low/high byte (alternates L/R via `$1803` read) | Ignored |
| `$1807` | `$FF` | Bit 7 (`$80`): unlocks (`1`) or locks (`0`) 2 KB BRAM in bank `$F7` |
| `$1808` | Auto-handshake SCSI `DATA_IN` byte read (for `TIN`/`TIA` sector bursts) | ADPCM `addr_latch` low byte |
| `$1809` | `$FF` | ADPCM `addr_latch` high byte |
| `$180A` | Reads 64 KB ADPCM RAM with 2-byte dummy-read pipeline after `$180D` bit 3 sets `read_addr` (advances `read_addr`, decrements `length`) | Writes byte to 64 KB ADPCM RAM (advances `write_addr`, increments `length`) |
| `$180B` | ADPCM `dma_ctrl` | Writes `dma_ctrl`; if armed during `DATA_IN`, runs SCSI-to-ADPCM DMA |
| `$180C` | ADPCM status: bit 0 = `end_reached`, bit 3 = `playing` | Ignored |
| `$180D` | ADPCM `control` | Bit 7 = soft reset (keeps RAM); bit 1 = load `write_addr`; bit 3 = load `read_addr`; bit 4 = load `length`; bit 5 = play; bit 6 = auto-stop at end |
| `$180E` | ADPCM `freq` | Playback rate divider (`bits 3..0`): `rate = 32,000 / (16 - freq)` Hz |
| `$180F` | Audio `fader` | Stores audio fader control byte |
| `$18C1`-`$18C3`, `$18C5`-`$18C7` | Super CD-ROM2 ID bytes: `AA 55 00` and `AA 55 03` (when `super_cd` enabled) | Ignored |

`IRQ2` mask/status bits shared by `$1802` and `$1803`: bit 2 = `ADPCM_END`, bit 3 = `ADPCM_HALF`
(`length <= 32768`), bit 4 = `SUBQ`, bit 5 = `DATA_DONE`, bit 6 = `DATA_READY`.

### Supported SCSI-1 commands

| Opcode | Length | Command | Behavior |
|---|---|---|---|
| `0x00` | 6 | `TEST UNIT READY` | Clears `sense_key`, enters `Status` (`0x00`) |
| `0x03` | 6 | `REQUEST SENSE` | Returns 18-byte sense packet (`resp[0] = 0x70`, `resp[2] = sense_key`) |
| `0x08` | 6 | `READ(6)` | Stops CD-DA (shared laser head), streams `cmd[4]` 2048-byte Mode 1 sectors from 21-bit LBA into `DATA_IN` (or straight to ADPCM RAM if DMA is armed) |
| `0xD8` | 10 | `NEC AUDIO START` | Resolves LBA / BCD MSF / BCD track (`cmd[9] >> 6`), sets `cdda_start`/`cdda_lba`, plays or pauses |
| `0xD9` | 10 | `NEC AUDIO STOP` | Sets `cdda_end` and end mode (`0` Stop, `1` Loop, `2` IRQ on end, `3` Play once) |
| `0xDA` | 10 | `NEC PAUSE` | Pauses CD-DA playback |
| `0xDD` | 10 | `READ SUBCHANNEL Q` | Returns 10-byte audio status, track type, BCD track, index, relative and absolute BCD MSF |
| `0xDE` | 10 | `GET DIR INFO` | Returns 4-byte TOC query (`cmd[1] = 0` track range, `1` disc end MSF, `2` track start MSF and type) |

## Step-by-step walkthrough: a sector's path from disc to RAM or ADPCM

1. **Selection and command:** The CPU writes `$1800` to enter `Command` phase, then sends a
   6-byte `READ(6)` command (`0x08`, 21-bit LBA, sector count) by writing each byte to `$1801`
   and toggling `ACK` (`$1802` bit 7).
2. **Sector read:** When the 6th command byte completes, `CdRom::execute_scsi_command` stops any
   active CD-DA track, reads the 2,352-byte raw sector from `forge-disc`, extracts the 2,048-byte
   Mode 1 user data payload (`sector_user_data`), enters `DataIn` phase, and asserts `DATA_READY`
   (raising `IRQ2` if enabled in `$1802`).
3. **Transfer to CPU RAM or ADPCM RAM:**
   - **CPU burst:** Software executes `TIN $1808, dst, $0800`; each read from `$1808` returns the
     next byte and automatically advances the SCSI state machine. When a sector empties and
     `read_rem > 0`, the next sector loads seamlessly; after the final sector, the drive enters
     `Status` (`0x00`, asserting `DATA_DONE`) and then `MessageIn` (`0x00`) -> `BusFree`.
   - **ADPCM DMA:** If `$180B` arms DMA, `run_adpcm_dma()` streams the entire `DATA_IN` sector(s)
     directly into 64 KB ADPCM RAM via `adpcm.write_data`, updating `half_full`/`end_reached`.
4. **Audio playback and mixing:** At the end of each frame, `CdRom::mix_audio` steps the OKI
   MSM5205 4-bit differential decoder (using the 49-entry OKI step-size table at
   `32,000 / (16 - freq)` Hz) and reads 44.1 kHz stereo Red Book CD-DA samples (588 stereo frames
   per 2,352-byte sector), updates `$1805`/`$1806` peak meters, applies optional `cdda_volume` /
   `adpcm_volume` mix percentages, and sums them into `psg.buffer` with `i16` saturation.

## Arcade Card (`$1A00`-`$1AFF` in bank `$FF` and banks `$40`-`$43`)

The Arcade Card provides **2 MiB** of DRAM accessed through four independent register ports
(`$1A00`, `$1A10`, `$1A20`, `$1A30`, plus direct data mirrors in physical banks `$40`-`$43`):

| Offset (`$1Ax0`-`$1AxA`) | Purpose |
|---|---|
| `+0`, `+1` (or bank `$40 + x`) | Data port read/write at effective 21-bit address `(base + optional offset) & 0x1FFFFF`, then auto-increment |
| `+2`, `+3`, `+4` | 24-bit `base` address (low, mid, high) |
| `+5`, `+6` | 16-bit `offset` register (low, high) |
| `+7`, `+8` | 16-bit `increment` step (low, high) |
| `+9` | `control` (bits `6..0`): bit 0 = auto-increment enable; bit 1 = add `offset` to effective address; bit 3 = sign-extend `offset`; bit 4 = increment `base` (`1`) vs `offset` (`0`); bits `6..5` = add-offset-to-base trigger (`01` on `+5` write, `10` on `+6` write, `11` on `+A` write) |
| `+A` | Explicit add-offset trigger when `control` bits `6..5 == 11` |
| `$1AE0`-`$1AE3` | 32-bit `shift_reg` (little-endian) |
| `$1AE4` / `$1AE5` | Signed shift (`$1AE4`) and rotate (`$1AE5`) trigger registers |
| `$1AFC`-`$1AFF` | Identification: `$00`, `$00`, `$10` (version), `$51` (Arcade Card signature) |

## Sources and known gaps

- **Sources:** Public PC Engine CD-ROM2 / Arcade Card hardware documentation, OKI Semiconductor
  *MSM5205 ADPCM Speech Synthesis LSI* data sheet, and SCSI-1 command specifications (facts only).
- **Known gaps:** Seek/transfer latencies are currently immediate (even at `Console (1x)` speed
  for SCSI/System Card reads); the `$180F` audio fader register is stored without progressive
  attenuation ramp mixing; continuous >64 KB ADPCM streaming via `AD_CPLAY` is not implemented yet.
