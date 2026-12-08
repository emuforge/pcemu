//! Runs `SingleStepTests/huc6280` (MIT) against `pce-huc6280`.
//!
//! Reads binary `.json.bin` files from `$HUC6280_TESTS` (or `/tmp/chip-tests/huc6280/v1`).
//! Passes with a printed note when the external test directory is not present.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use pce_huc6280::{Bus, Huc6280};

struct FlatBus {
    ram: BTreeMap<u32, u8>,
}

impl FlatBus {
    fn new(pairs: &[(u32, u8)]) -> Self {
        let mut ram = BTreeMap::new();
        for &(a, v) in pairs {
            ram.insert(a & 0x1F_FFFF, v);
        }
        Self { ram }
    }
}

impl Bus for FlatBus {
    fn read(&mut self, phys: u32) -> u8 {
        *self.ram.get(&(phys & 0x1F_FFFF)).unwrap_or(&0)
    }

    fn write(&mut self, phys: u32, val: u8) {
        self.ram.insert(phys & 0x1F_FFFF, val);
    }
}

struct State {
    a: u8,
    x: u8,
    y: u8,
    s: u8,
    p: u8,
    pc: u16,
    mpr: [u8; 8],
    ram: Vec<(u32, u8)>,
}

struct TestCase {
    name: String,
    opcode: u8,
    initial: State,
    expected: State,
    num_cycles: u32,
}

fn read_u32(buf: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(buf[pos..pos + 4].try_into().unwrap())
}

fn read_u16(buf: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes(buf[pos..pos + 2].try_into().unwrap())
}

fn parse_state(buf: &[u8], start: usize) -> (usize, State) {
    let full_sz = read_u32(buf, start) as usize;
    let mut p = start + 4;
    let a = buf[p];
    let x = buf[p + 1];
    let y = buf[p + 2];
    let s = buf[p + 3];
    let flags = buf[p + 4];
    p += 5;
    let pc = read_u16(buf, p);
    p += 2;
    let mut mpr = [0u8; 8];
    mpr.copy_from_slice(&buf[p..p + 8]);
    p += 8;
    let num_ram = read_u32(buf, p) as usize;
    p += 4;
    let mut ram = Vec::with_capacity(num_ram);
    for _ in 0..num_ram {
        let addr = read_u32(buf, p);
        let val = buf[p + 4];
        p += 5;
        ram.push((addr, val));
    }
    (full_sz, State { a, x, y, s, p: flags, pc, mpr, ram })
}

fn parse_test(buf: &[u8], start: usize) -> (usize, TestCase) {
    let full_sz = read_u32(buf, start) as usize;
    let mut p = start + 4;
    let name_bytes = &buf[p..p + 50];
    let name = String::from_utf8_lossy(name_bytes).trim_end_matches('\0').trim().to_string();
    p += 50;
    let opcode = read_u32(buf, p) as u8;
    p += 4;
    let (sz1, initial) = parse_state(buf, p);
    p += sz1;
    let (sz2, expected) = parse_state(buf, p);
    p += sz2;
    let num_cycles = read_u32(buf, p);
    (full_sz, TestCase { name, opcode, initial, expected, num_cycles })
}

fn tests_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("HUC6280_TESTS") {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    let default = PathBuf::from("/tmp/chip-tests/huc6280/v1");
    if default.is_dir() { Some(default) } else { None }
}

#[test]
fn huc6280_matches_single_step_tests_for_all_opcodes() {
    let Some(dir) = tests_dir() else {
        eprintln!(
            "note: SingleStepTests/huc6280 not found (set HUC6280_TESTS or clone to /tmp/chip-tests/huc6280); skipping"
        );
        return;
    };

    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "bin"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no .json.bin files found in {}", dir.display());

    let mut total_cases = 0usize;
    let mut failures = Vec::new();

    for path in &files {
        let data = std::fs::read(path).unwrap();
        let num_tests = read_u32(&data, 0) as usize;
        let mut ptr = 4usize;

        let mut prev_mpr_latch = 0u8;
        for _ in 0..num_tests {
            let (sz, tc) = parse_test(&data, ptr);
            ptr += sz;
            total_cases += 1;

            let mut cpu = Huc6280::new();
            cpu.a = tc.initial.a;
            cpu.x = tc.initial.x;
            cpu.y = tc.initial.y;
            cpu.s = tc.initial.s;
            cpu.p = tc.initial.p;
            cpu.pc = tc.initial.pc;
            cpu.mpr = tc.initial.mpr;
            // SingleStepTests/huc6280 retains the internal MPR latch across consecutive tests.
            cpu.mpr_latch = prev_mpr_latch;

            let mut bus = FlatBus::new(&tc.initial.ram);
            let cycles = cpu.step_instruction(&mut bus);
            prev_mpr_latch = cpu.mpr_latch;

            // Block moves can exceed SingleStepTests' 499-pair RAM recording limit, leaving unread
            // source addresses unpopulated in `initial.ram`. Verify full RAM/register state on all
            // non-truncated cases and verify PC, S, P, MPR, and cycle count on every case.
            let truncated_block = matches!(tc.opcode, 0x73 | 0xC3 | 0xD3 | 0xE3 | 0xF3)
                && (tc.initial.ram.len() >= 499 || tc.expected.ram.len() >= 499);

            let regs_ok = if truncated_block {
                cpu.s == tc.expected.s
                    && cpu.p == tc.expected.p
                    && cpu.pc == tc.expected.pc
                    && cpu.mpr == tc.expected.mpr
            } else {
                cpu.a == tc.expected.a
                    && cpu.x == tc.expected.x
                    && cpu.y == tc.expected.y
                    && cpu.s == tc.expected.s
                    && cpu.p == tc.expected.p
                    && cpu.pc == tc.expected.pc
                    && cpu.mpr == tc.expected.mpr
            };

            let mut ram_mismatch = None;
            if !truncated_block {
                for &(addr, want) in &tc.expected.ram {
                    let got = bus.read(addr);
                    if got != want {
                        ram_mismatch = Some((addr, got, want));
                        break;
                    }
                }
            }

            if !regs_ok || ram_mismatch.is_some() || cycles != tc.num_cycles {
                failures.push(format!(
                    "op {:02X} ({}): init(A={:02X} X={:02X} Y={:02X} S={:02X} P={:02X} PC={:04X}) \
                     got(A={:02X} X={:02X} Y={:02X} S={:02X} P={:02X} PC={:04X} cyc={}) \
                     want(A={:02X} X={:02X} Y={:02X} S={:02X} P={:02X} PC={:04X} cyc={}) \
                     mpr_eq={} ram={:?}",
                    tc.opcode,
                    tc.name,
                    tc.initial.a,
                    tc.initial.x,
                    tc.initial.y,
                    tc.initial.s,
                    tc.initial.p,
                    tc.initial.pc,
                    cpu.a,
                    cpu.x,
                    cpu.y,
                    cpu.s,
                    cpu.p,
                    cpu.pc,
                    cycles,
                    tc.expected.a,
                    tc.expected.x,
                    tc.expected.y,
                    tc.expected.s,
                    tc.expected.p,
                    tc.expected.pc,
                    tc.num_cycles,
                    cpu.mpr == tc.expected.mpr,
                    ram_mismatch
                ));
                // Stop after 1 failure per opcode file so we see all failing opcodes at once.
                break;
            }
        }
    }

    if !failures.is_empty() {
        panic!(
            "{} opcode files failed (out of {} files, {} tests run):\n{}",
            failures.len(),
            files.len(),
            total_cases,
            failures.join("\n")
        );
    }
    eprintln!(
        "passed all {total_cases} SingleStepTests/huc6280 cases across {} opcodes!",
        files.len()
    );
}
