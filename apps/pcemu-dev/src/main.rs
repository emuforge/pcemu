//! Developer runner for pcemu: implements forge's `tools/builds.py` commands (`verify`, `core`,
//! `reload`, `run`) as well as `shot`, `wav`, and `info`.
#![forbid(unsafe_code)]

#[cfg(feature = "firmware")]
mod compare;

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use forge_app::files;
use pcemu_core::{Console, Input, Region, Settings, System, button, disc_id_data};
use pcemu_disc::{ForgeDisc, is_disc};

/// Known-good PC Engine System Card dump SHA-1s (facts only; no ROM bytes are in this repository).
#[cfg(feature = "firmware")]
const KNOWN_SYSTEM_CARDS: &[forge_firmware::Known] = &[
    forge_firmware::Known {
        sha1: "79f5ff55dd10187c7fd7b8daab0b3ffbd1f56a2c",
        name: "Super CD-ROM2 System V3.00 (Japan)",
    },
    forge_firmware::Known {
        sha1: "b88c0f0255d6d964521825e1e3633229e6946094",
        name: "Super CD-ROM2 System V3.01 (USA)",
    },
];

const EXTENSIONS: &[&str] = &["pce", "sgx"];

const USAGE: &str = "\
usage: pcemu-dev COMMAND GAME [options]

  run      runs frames and prints JSON with us/frame and RAM hash (for forge tools/builds.py)
  verify   writes 32 bytes/frame (memory, picture, sound, state hashes) to --out FILE
  core     writes 8 bytes/frame (memory+sound hash, invariant under --headless) to --out FILE
  reload   verifies savestate roundtrip determinism midway through the run
  shot     writes PPM pictures at frames --at (comma-separated) to --out-N.ppm
  wav      writes stereo 16-bit WAV audio to --out FILE
  info     prints detected hardware, mapper, region, and SHA-1 ID

  --frames N      number of frames (default 600)
  --out PATH      output file or prefix
  --at A,B,...    frames to capture for `shot`
  --hold F:NAMES  hold controls from frame F (or F-G): up,down,left,right,i,ii,select,run
  --sgx           force SuperGrafx mode
  --usa           force USA (TurboGrafx-16) region
  --japan         force Japan (PC Engine) region
  --headless      skip framebuffer/PCM writes (for `core` and timing checks)

Exits with status 3 when the core refuses the game.
";

struct Options {
    frames: usize,
    out: Option<String>,
    at: Vec<usize>,
    holds: Vec<(usize, usize, Input)>,
    system: Option<System>,
    region: Option<Region>,
    headless: bool,
    #[cfg(feature = "firmware")]
    firmware: Option<String>,
    #[cfg(feature = "firmware")]
    detail: usize,
    #[cfg(feature = "firmware")]
    only: Option<u32>,
    #[cfg(feature = "firmware")]
    watch: Option<u32>,
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

fn fnv1a_i16(samples: &[i16]) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for &s in samples {
        for b in s.to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    h
}

fn parse_holds(text: &str) -> Result<Vec<(usize, usize, Input)>, String> {
    let mut holds = Vec::new();
    for span in text.split(';').filter(|s| !s.is_empty()) {
        let (frames, names) = span.split_once(':').ok_or("--hold F:NAMES")?;
        let (from, to) = match frames.split_once('-') {
            Some((a, b)) => (a.parse().map_err(|_| "frame")?, b.parse().map_err(|_| "frame")?),
            None => (frames.parse().map_err(|_| "frame")?, usize::MAX),
        };
        let mut pad = 0u16;
        for name in names.split(',') {
            match name.trim().to_ascii_lowercase().as_str() {
                "up" => pad |= button::UP,
                "down" => pad |= button::DOWN,
                "left" => pad |= button::LEFT,
                "right" => pad |= button::RIGHT,
                "i" | "fire" | "a" => pad |= button::I,
                "ii" | "b" => pad |= button::II,
                "select" => pad |= button::SELECT,
                "run" | "start" => pad |= button::RUN,
                other => return Err(format!("unknown control {other}")),
            }
        }
        holds.push((from, to, Input { pads: [pad, 0, 0, 0, 0] }));
    }
    Ok(holds)
}

fn input_at(holds: &[(usize, usize, Input)], frame: usize) -> Input {
    let mut pads = [0u16; 5];
    for &(from, to, inp) in holds {
        if frame >= from && frame <= to {
            for (d, s) in pads.iter_mut().zip(inp.pads) {
                *d |= s;
            }
        }
    }
    Input { pads }
}

fn write_ppm(path: &Path, width: usize, height: usize, rgba: &[u8]) -> Result<(), String> {
    let mut out = Vec::with_capacity(32 + width * height * 3);
    out.extend_from_slice(format!("P6\n{width} {height}\n255\n").as_bytes());
    for px in rgba.as_chunks::<4>().0 {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write(path, out).map_err(|e| e.to_string())
}

fn write_wav(path: &Path, rate: u32, samples: &[i16]) -> Result<(), String> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, out).map_err(|e| e.to_string())
}

fn load_console(path: &Path, opts: &Options) -> Result<(Console, Vec<u8>), String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let region = opts.region.unwrap_or_else(|| {
        let lower = name.to_ascii_lowercase();
        if lower.contains("(usa)") || lower.contains("(u)") || lower.contains("turbografx") {
            Region::Usa
        } else {
            Region::Japan
        }
    });
    if is_disc(path) {
        let mut disc = ForgeDisc(forge_disc::Disc::open(path)?);
        let id_bytes = disc_id_data(&mut disc);
        let settings = Settings {
            system: opts.system.unwrap_or(System::PcEngine),
            region,
            ..Settings::default()
        };
        #[cfg(feature = "firmware")]
        let mut console = if let Some(fw_path) = &opts.firmware {
            let fw = std::fs::read(fw_path).map_err(|e| format!("{fw_path}: {e}"))?;
            match forge_firmware::identify(&fw, KNOWN_SYSTEM_CARDS) {
                Ok(known) => eprintln!("firmware: {known}"),
                Err(sha1) => eprintln!("warning: unknown System Card dump (sha1={sha1})"),
            }
            Console::load_disc_with_firmware(Box::new(disc), &fw, settings)?
        } else {
            Console::load_disc(Box::new(disc), settings)?
        };
        #[cfg(not(feature = "firmware"))]
        let mut console = Console::load_disc(Box::new(disc), settings)?;
        console.set_headless(opts.headless);
        return Ok((console, id_bytes));
    }
    let raw = files::read_game(path, EXTENSIONS)?;
    let system = opts.system.unwrap_or_else(|| Console::detect_system(Some(path)));
    let mut console =
        Console::load_hucard(&raw, Settings { system, region, ..Settings::default() })?;
    console.set_headless(opts.headless);
    Ok((console, pcemu_core::lab::cartridge_data(&raw).to_vec()))
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(cmd) = args.next() else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    if cmd == "-h" || cmd == "--help" {
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let Some(game_arg) = args.next() else {
        eprintln!("missing GAME\n{USAGE}");
        return ExitCode::from(2);
    };

    let mut opts = Options {
        frames: 600,
        out: None,
        at: Vec::new(),
        holds: Vec::new(),
        system: None,
        region: None,
        headless: false,
        #[cfg(feature = "firmware")]
        firmware: None,
        #[cfg(feature = "firmware")]
        detail: 5,
        #[cfg(feature = "firmware")]
        only: None,
        #[cfg(feature = "firmware")]
        watch: None,
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--frames" => {
                let Some(v) = args.next().and_then(|s| s.parse().ok()) else {
                    eprintln!("bad --frames");
                    return ExitCode::from(2);
                };
                opts.frames = v;
            }
            "--out" => opts.out = args.next(),
            "--at" => {
                let Some(v) = args.next() else {
                    eprintln!("missing --at");
                    return ExitCode::from(2);
                };
                for part in v.split(',') {
                    match part.trim().parse::<usize>() {
                        Ok(n) => opts.at.push(n),
                        Err(_) => {
                            eprintln!("bad --at value: {part}");
                            return ExitCode::from(2);
                        }
                    }
                }
            }
            "--hold" => {
                let Some(v) = args.next() else {
                    eprintln!("missing --hold");
                    return ExitCode::from(2);
                };
                match parse_holds(&v) {
                    Ok(h) => opts.holds.extend(h),
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(2);
                    }
                }
            }
            "--sgx" => opts.system = Some(System::SuperGrafx),
            "--usa" => opts.region = Some(Region::Usa),
            "--japan" => opts.region = Some(Region::Japan),
            "--headless" => opts.headless = true,
            #[cfg(feature = "firmware")]
            "--firmware" => opts.firmware = args.next(),
            #[cfg(feature = "firmware")]
            "--detail" => {
                opts.detail = args.next().and_then(|s| s.parse().ok()).unwrap_or(5);
            }
            #[cfg(feature = "firmware")]
            "--only" => {
                opts.only = args
                    .next()
                    .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok());
            }
            #[cfg(feature = "firmware")]
            "--watch" => {
                opts.watch = args
                    .next()
                    .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok());
            }
            other => {
                eprintln!("unknown option: {other}");
                return ExitCode::from(2);
            }
        }
    }

    #[cfg(feature = "firmware")]
    if cmd == "run" && opts.firmware.is_some() {
        eprintln!("refusing to run timed benchmark with --firmware enabled");
        return ExitCode::from(2);
    }

    let path = Path::new(&game_arg);

    #[cfg(feature = "firmware")]
    if cmd == "compare" {
        let Some(fw_path) = &opts.firmware else {
            eprintln!("compare requires --firmware PATH");
            return ExitCode::from(2);
        };
        if !is_disc(path) {
            eprintln!("compare requires a CD-ROM2 disc image");
            return ExitCode::from(2);
        }
        let fw = match std::fs::read(fw_path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{fw_path}: {e}");
                return ExitCode::from(1);
            }
        };
        match forge_firmware::identify(&fw, KNOWN_SYSTEM_CARDS) {
            Ok(known) => eprintln!("firmware: {known}"),
            Err(sha1) => eprintln!("warning: unknown System Card dump (sha1={sha1})"),
        }
        let disc = match forge_disc::Disc::open(path) {
            Ok(d) => ForgeDisc(d),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(1);
            }
        };
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let lower = name.to_ascii_lowercase();
        let region = opts.region.unwrap_or_else(|| {
            if lower.contains("(usa)") || lower.contains("(u)") || lower.contains("turbografx") {
                Region::Usa
            } else {
                Region::Japan
            }
        });
        let settings = Settings {
            system: opts.system.unwrap_or(System::PcEngine),
            region,
            ..Settings::default()
        };
        if let Err(e) = compare::run(
            disc,
            &fw,
            settings,
            &opts.holds,
            opts.frames,
            opts.detail,
            opts.only,
            opts.watch,
        ) {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    let (mut console, id_data) = match load_console(path, &opts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(3);
        }
    };

    match cmd.as_str() {
        #[cfg(feature = "firmware")]
        "boundary" => {
            // Logs ONLY game <-> System Card public API ($E000..=$E0FF) boundary crossings.
            // Never logs internal BIOS addresses, instructions, or bytes inside ROM.
            let mut in_rom = true;
            let mut in_public_api = false;
            let mut game_booted = false;
            let mut call_entry = 0u16;
            let mut call_from = 0u16;
            let mut call_s = 0u8;
            let mut last_game_pc = 0u16;
            let mut logged = 0usize;
            let only_entry = opts.only.map(|v| v as u16);
            let max_logs = if only_entry.is_some() { 400 } else { 160 };
            for f in 0..opts.frames {
                let inp = input_at(&opts.holds, f);
                console.run_frame_observed(inp, |pc, phys, s, a, x, y, p, mpr, zp| {
                    let is_rom = (phys >> 13) < 0x20;
                    if !in_rom && is_rom {
                        in_rom = true;
                        call_entry = pc;
                        call_from = last_game_pc;
                        call_s = s;
                        if (0xE000..=0xE0FF).contains(&pc)
                            && only_entry.is_none_or(|want| want == pc)
                        {
                            in_public_api = true;
                            if logged < max_logs {
                                println!(
                                    "f={f:03} CALL  ${call_entry:04X} from ${call_from:04X} S={s:02X} A={a:02X} X={x:02X} Y={y:02X} ZP={zp:02X?} MPR={mpr:02X?}"
                                );
                                logged += 1;
                            }
                        }
                    } else if in_rom && !is_rom {
                        in_rom = false;
                        last_game_pc = pc;
                        if in_public_api {
                            in_public_api = false;
                            if logged < max_logs {
                                println!(
                                    "f={f:03} RET-> ${pc:04X} (from ${call_entry:04X} S:{call_s:02X}->{s:02X}) A={a:02X} X={x:02X} Y={y:02X} P={p:02X} ZP={zp:02X?} MPR={mpr:02X?}"
                                );
                                logged += 1;
                            }
                        } else if !game_booted && (0x3000..0xE000).contains(&pc) {
                            game_booted = true;
                            println!(
                                "f={f:03} BOOT-> ${pc:04X} S={s:02X} A={a:02X} X={x:02X} Y={y:02X} P={p:02X} ZP={zp:02X?} MPR={mpr:02X?}"
                            );
                        }
                    } else if !is_rom {
                        last_game_pc = pc;
                    }
                });
            }
        }
        "romreads" => {
            use std::collections::BTreeMap;
            let mut counts: BTreeMap<(u16, u32), usize> = BTreeMap::new();
            for f in 0..opts.frames {
                let until = console.begin_step_frame(input_at(&opts.holds, f));
                while console.total_master_cycles() < until {
                    let pc = console.cpu().pc;
                    let phys_pc = console.cpu().map_addr(pc);
                    let in_rom = (phys_pc >> 13) < 0x20;
                    if !in_rom {
                        console.note_firmware_reads();
                    }
                    let _ = console.step_instruction();
                    if !in_rom {
                        for addr in console.take_firmware_reads() {
                            *counts.entry((pc, addr)).or_insert(0) += 1;
                        }
                    }
                }
                console.end_step_frame();
            }
            for ((pc, addr), n) in counts.iter().take(40) {
                println!(
                    "game PC=${pc:04X} read ROM phys=${addr:05X} (bank=${:02X} off=${:04X}) x{n}",
                    addr >> 13,
                    addr & 0x1FFF
                );
            }
        }
        "diag" => {
            for f in 0..opts.frames {
                console.run_frame(input_at(&opts.holds, f));
            }
            println!("{}", console.debug_snapshot());
        }
        "info" => {
            let id = files::game_id(&id_data);
            println!(
                "id={id} system={} mapper={} region={:?} bytes={}",
                console.system().name(),
                console.mapper_name(),
                console.region(),
                id_data.len()
            );
        }
        "run" => {
            let t0 = Instant::now();
            for f in 0..opts.frames {
                console.run_frame(input_at(&opts.holds, f));
            }
            let elapsed_us = t0.elapsed().as_secs_f64() * 1_000_000.0;
            let us_per_frame = elapsed_us / (opts.frames.max(1) as f64);
            let ram_hash = fnv1a(console.ram());
            println!(
                "{{\"frames\":{},\"us\":{us_per_frame:.2},\"ram\":\"{ram_hash:016x}\"}}",
                opts.frames
            );
        }
        "verify" => {
            let Some(out_path) = opts.out else {
                eprintln!("verify requires --out FILE");
                return ExitCode::from(2);
            };
            let mut buf = Vec::with_capacity(opts.frames * 32);
            for f in 0..opts.frames {
                console.run_frame(input_at(&opts.holds, f));
                let mem_h = fnv1a(console.ram());
                let pic_h = fnv1a(console.picture_rgba());
                let snd_h = fnv1a_i16(console.audio());
                let st_h = fnv1a(&console.save_state());
                buf.extend_from_slice(&mem_h.to_le_bytes());
                buf.extend_from_slice(&pic_h.to_le_bytes());
                buf.extend_from_slice(&snd_h.to_le_bytes());
                buf.extend_from_slice(&st_h.to_le_bytes());
            }
            if let Err(e) = std::fs::write(&out_path, buf) {
                eprintln!("write error: {e}");
                return ExitCode::from(1);
            }
        }
        "core" => {
            let Some(out_path) = opts.out else {
                eprintln!("core requires --out FILE");
                return ExitCode::from(2);
            };
            let mut buf = Vec::with_capacity(opts.frames * 8);
            for f in 0..opts.frames {
                console.run_frame(input_at(&opts.holds, f));
                let h = fnv1a(console.ram());
                buf.extend_from_slice(&h.to_le_bytes());
            }
            if let Err(e) = std::fs::write(&out_path, buf) {
                eprintln!("write error: {e}");
                return ExitCode::from(1);
            }
        }
        "reload" => {
            let half = opts.frames / 2;
            for f in 0..half {
                console.run_frame(input_at(&opts.holds, f));
            }
            let saved = console.save_state();
            for f in half..opts.frames {
                console.run_frame(input_at(&opts.holds, f));
            }
            let h1 =
                (fnv1a(console.ram()), fnv1a(console.picture_rgba()), fnv1a_i16(console.audio()));

            if let Err(e) = console.load_state(&saved) {
                eprintln!("load_state failed: {e}");
                return ExitCode::from(1);
            }
            for f in half..opts.frames {
                console.run_frame(input_at(&opts.holds, f));
            }
            let h2 =
                (fnv1a(console.ram()), fnv1a(console.picture_rgba()), fnv1a_i16(console.audio()));
            if h1 != h2 {
                eprintln!("reload mismatch: before={h1:?} after={h2:?}");
                return ExitCode::from(1);
            }
            println!("reload ok ({} frames, split at {half})", opts.frames);
        }
        "shot" => {
            let prefix = opts.out.unwrap_or_else(|| "shot".into());
            let max_f = opts.at.iter().copied().max().unwrap_or(opts.frames);
            for f in 0..=max_f {
                console.run_frame(input_at(&opts.holds, f));
                if opts.at.contains(&f) {
                    let p = Path::new(&format!("{prefix}-{f}.ppm")).to_path_buf();
                    if let Err(e) =
                        write_ppm(&p, console.width(), console.height(), console.picture_rgba())
                    {
                        eprintln!("write error: {e}");
                        return ExitCode::from(1);
                    }
                }
            }
        }
        "wav" => {
            let Some(out_path) = opts.out else {
                eprintln!("wav requires --out FILE");
                return ExitCode::from(2);
            };
            let mut pcm = Vec::new();
            for f in 0..opts.frames {
                console.run_frame(input_at(&opts.holds, f));
                pcm.extend_from_slice(console.audio());
            }
            if let Err(e) = write_wav(Path::new(&out_path), console.sound_rate() as u32, &pcm) {
                eprintln!("write error: {e}");
                return ExitCode::from(1);
            }
        }
        other => {
            eprintln!("unknown command: {other}\n{USAGE}");
            return ExitCode::from(2);
        }
    }

    ExitCode::SUCCESS
}
