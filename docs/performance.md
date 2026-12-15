# Performance

pcemu emulates the PC Engine / TurboGrafx-16, SuperGrafx, and CD-ROM2 to the scanline and master
clock cycle while keeping per-frame CPU cost low. **Every optimization produces the exact same
output as the unoptimized path, to the last bit.** Each shortcut is applied only where nothing in
the console can observe a difference, and unit tests plus frame-by-frame hash comparisons lock down
both correctness and savestate roundtrips. The core is pure safe Rust (`#![forbid(unsafe_code)]`),
single-threaded, deterministic, and built as one standard configuration.

## How the core is kept cheap

| What is done | Why the result is the same |
|---|---|
| **Precomputed 8 KB HuCard bank offset tables and dedicated bus fast paths** (`HuCard`, `Hardware`, `CdBus`) | Bank offsets only change on mapper writes or resets; splitting the HuCard-only bus from the CD-ROM2 wrapper avoids CD checks when no disc is attached |
| **Pure-memory HuC6280 wait-loop skipping** (`pce-huc6280`) | Only skips tight polling loops that read RAM/ROM without side effects until the next scanline or timer event, verified by `run_budget_wait_loop_skipping_matches_single_step_across_timer_irq` |
| **VDC background edge tile peeling without full-line pre-clear** (`vdc.rs`) | Peels the leading and trailing partial tiles when `BXR` is unaligned so interior 8-pixel tiles write directly with `forge-planar::planes4`, filling blank pixels inline and zero-skipping empty tiles. Verified against a bit-by-bit reference in `vdc_bg_edge_tile_peeling_matches_bit_by_bit_reference_for_all_scroll_and_widths` |
| **VDC sprites: 16-cell default stack buffer, `planes4` decoding, and pre-clipping** (`vdc.rs`) | Uses a compact 16-cell array when `no_sprite_limit` is off (128 when lifted), skips empty `(p0 \| p1 \| p2 \| p3) == 0` rows and offscreen cells after counting overflow, decodes 16-pixel rows with two `planes4` calls (`.reverse_bits()` for horizontal flip), pre-clips to `0..disp_w`, and clears only `spr_hit[..disp_w]`. Verified by `vdc_planes4_sprites_match_bit_reference_with_flip_clip_collision_and_overflow` |
| **Direct-to-framebuffer scanline rendering and unused `line2` skip** (`console.rs`) | Writes active scanlines straight into the output RGBA framebuffer whenever horizontal display width stays constant (falling back to row-wise `copy_from_slice` from `staging` only if `HDW` changes mid-frame), masks VCE LUT indices with `& 0x1FF`, and leaves the SuperGrafx VDC #2 line buffer empty on standard PC Engine |
| **Lazy PSG catch-up with cached channel gains, active mask, and single-wrap fast path** (`psg.rs`) | PSG ticks only when registers are written or at frame end; left/right gains and the active-channel bitmask are updated on register 1, 4, 5, and 9 writes and rebuilt on savestate load; single counter wraps add `period` without integer division. Verified by `psg_cached_gains_single_wrap_and_savestate_reload_are_bit_exact` |
| **CD-ROM2 `mix_audio` idle early-return and ADPCM `PHASE_INC` table** (`cdrom.rs`, `adpcm.rs`) | Skips iterating stereo PCM pairs when both CD-DA and ADPCM are idle (zeroing CD-DA peak meters identically), and replaces per-sample `f64` frequency divisions with a 16-entry compile-time `PHASE_INC` table. Verified by `cdrom_mix_audio_idle_early_return_and_adpcm_phase_lut_are_exact` |

### How it was checked

Every change was compared frame by frame against baseline commit `24322ed` using forge's
`tools/builds.py compare --headless` and `builds.py reload` (checking memory, picture, sound,
savestate, and headless core hashes on every frame):

- **Benchmark suite (14 titles, 2,000 frames each):** 12 HuCards (including the 2.5 MB *Street
  Fighter II'* mapper) and 2 CD-ROM2 titles. All 14 matched bit-for-bit (`same`) and passed
  mid-run savestate `reload` with zero differences.
- **Broader quick check:** 24 sampled HuCards (600 frames), 5 CD-ROM2 discs (300 frames), and 5
  SuperGrafx (`--sgx`, 300 frames) runs all matched with zero differences and zero `reload`
  failures.
- **Core and CPU tests:** `tools/check.sh` (`format`, `clippy`, `tests`, `markdown`) passes,
  including all unit tests for the fast paths and savestate caches.

## Measured speed

### The core alone

Per-frame CPU time (`pcemu-dev run GAME --frames 2400`) comparing baseline `24322ed` against
`98cdaa5` on an **AMD Ryzen 9 5950X** (pinned to CPU 4 with `taskset -c 4`, 3 alternating rounds
under `--quiet` idle CPU on 2026-12-15; self-check noise floor `1.001x`):

| Run | Before | After | Of the old time | Speedup |
|---|---:|---:|---:|---:|
| *Blazing Lazers* (HuCard) | 247.2 us | 193.8 us | 0.78 | 1.275x |
| *Bonk 3* (HuCard) | 195.1 us | 132.7 us | 0.68 | 1.470x |
| *R-Type* (HuCard) | 250.6 us | 185.0 us | 0.74 | 1.355x |
| *Neutopia* (HuCard) | 268.9 us | 217.8 us | 0.81 | 1.235x |
| *Splatterhouse* (HuCard) | 280.1 us | 256.3 us | 0.91 | 1.093x |
| *Military Madness* (HuCard) | 386.1 us | 336.9 us | 0.87 | 1.146x |
| *Bomberman '93* (HuCard) | 284.8 us | 223.7 us | 0.79 | 1.273x |
| *Soldier Blade* (HuCard) | 279.4 us | 220.0 us | 0.79 | 1.270x |
| *Devil's Crush* (HuCard) | 202.4 us | 145.5 us | 0.72 | 1.391x |
| *Street Fighter II' CE* (HuCard) | 318.2 us | 240.4 us | 0.76 | 1.324x |
| *Air Zonk* (HuCard) | 282.8 us | 226.7 us | 0.80 | 1.247x |
| *Ninja Spirit* (HuCard) | 270.5 us | 215.2 us | 0.80 | 1.257x |
| *Ys Book I & II* (CD-ROM2) | 171.6 us | 113.9 us | 0.66 | 1.507x |
| *Dracula X: Rondo of Blood* (CD-ROM2) | 180.7 us | 130.7 us | 0.72 | 1.383x |

Across all 14 titles, the optimized core takes **0.771 of its old time** (**1.297x** geometric mean
speedup, median **1.274x**, range **1.093x** to **1.507x**), with **-18.45%** fewer retired user
instructions (`perf stat -e instructions:u`) and zero regressions. The speedup is universal across
both HuCards (~1.275x geomean) and CD-ROM2 discs (1.38x to 1.51x). At 16.7 ms per console frame,
the core uses roughly 0.7% to 2.0% of one desktop CPU core for real-time emulation.

**What these numbers do not show.** They measure the core without the standalone window or audio
device, on one fast desktop CPU, over 2,400 frames per title. Modest hardware and full-app CPU
usage were not measured in this round.

## What is not measured yet

- **The standalone app in use** (window, renderer, and audio thread together) and modest/mobile
  hardware.
- **An automated speed standard** in CI with fixed workloads and limits.
