//! Port of tests/singlestep_test.nim: SingleStepTests per-instruction vectors
//! against dingbat's CPU cores.
//!
//!   cargo build --profile testrel --target-dir target/testbus -p dingbat-tests \
//!     --bin singlestep_test --features cpu_testbus
//!   singlestep_test sm83 <dir of v1/*.json> [--only=<stem>] [--show=N] [--match=<s>]
//!   singlestep_test arm7tdmi <dir of v1/*.json.bin> [--only=<stem>] [--show=N] [--match=<s>]
//!
//! One line per vector file on stdout:
//!   SST <suite> <file> <cases> <pass> <state> <bus> <access>
//! then one line per bucket of the file's known divergences:
//!   KNOWN <suite> <file> <cases> <why>
//! --show=N prints the first N unexplained failures of each file to stderr
//! (--match keeps those whose difference signature contains <s>) and a
//! histogram of their signatures.
//!
//! PORT: Nim's CountTable is kept as `CountTable` below (same hash, probing
//! and growth), so the KNOWN lines and the histogram come out in Nim's order.

#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(not(feature = "cpu_testbus"))]
compile_error!("singlestep_test needs --features cpu_testbus (the CPU's test-bus hooks)");

#[path = "../support/singlestep_arm7.rs"]
mod singlestep_arm7;
#[path = "../support/singlestep_sm83.rs"]
mod singlestep_sm83;

struct Tally {
    cases: isize,
    pass: isize,
    state: isize,
    bus: isize,
    access: isize,
    shown: isize,
    known: CountTable,
    sigs: CountTable,
}

fn new_tally() -> Tally {
    Tally {
        cases: 0,
        pass: 0,
        state: 0,
        bus: 0,
        access: 0,
        shown: 0,
        known: init_count_table(),
        sigs: init_count_table(),
    }
}

fn report(suite: &str, stem: &str, t: &mut Tally, show: isize) {
    println!("SST {} {} {} {} {} {} {}", suite, stem, t.cases, t.pass, t.state, t.bus, t.access);
    for (k, n) in t.known.pairs() {
        println!("KNOWN {} {} {} {}", suite, stem, n, k);
    }
    if show > 0 && t.sigs.len() > 0 {
        t.sigs.sort();
        let mut k = 0;
        for (sig, n) in t.sigs.pairs() {
            eprintln!("    {:>6} {}", n, sig);
            k += 1;
            if k >= 12 {
                break;
            }
        }
    }
}

/// Nim `walkFiles(dir / ("*" & ext))`, sorted by the caller.
fn walk_files(dir: &str, ext: &str) -> Vec<String> {
    let mut result = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !name.ends_with(ext) {
                continue;
            }
            if !e.path().is_file() {
                continue;
            }
            result.push(std::path::Path::new(dir).join(&name).to_string_lossy().into_owned());
        }
    }
    result
}

fn file_name(f: &str) -> String {
    std::path::Path::new(f).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn main() {
    let mut args: Vec<String> = Vec::new();
    let mut only = String::new();
    let mut show: isize = 0;
    let mut match_ = String::new();
    // Nim parseopt: `--key=val` / `--key:val`; anything else not starting
    // with `-` is an argument; unknown options are ignored.
    for a in std::env::args().skip(1) {
        if let Some(long) = a.strip_prefix("--") {
            let (key, val) = match long.find(|c| c == '=' || c == ':') {
                Some(i) => (&long[..i], &long[i + 1..]),
                None => (long, ""),
            };
            match key {
                "only" => only = val.to_string(),
                "show" => {
                    show = val.parse().unwrap_or_else(|_| {
                        eprintln!("Error: unhandled exception: invalid integer: {} [ValueError]", val);
                        std::process::exit(1)
                    })
                }
                "match" => match_ = val.to_string(),
                _ => {}
            }
        } else if a.len() > 1 && a.starts_with('-') {
            // short options: none are used
        } else {
            args.push(a);
        }
    }
    if args.len() < 2 {
        eprintln!("usage: singlestep_test sm83|arm7tdmi <vector dir> [--only=<stem>] [--show=N] [--match=<s>]");
        std::process::exit(2);
    }
    let suite = args[0].clone();
    let dir = args[1].clone();
    let scratch = std::env::temp_dir().to_string_lossy().into_owned();
    match suite.as_str() {
        "sm83" => {
            use singlestep_sm83::*;
            let mut gb = new_test_gb(&scratch);
            let mut files = walk_files(&dir, ".json");
            files.sort();
            if files.len() == 0 {
                eprintln!("no vectors in {}", dir);
                std::process::exit(2);
            }
            for f in &files {
                let name = file_name(f);
                // splitFile.name: the file name without its last extension
                let base = match name.rfind('.') {
                    Some(i) if i > 0 => name[..i].to_string(),
                    _ => name.clone(),
                };
                let stem = base.replace(' ', "_");
                if only.len() > 0 && stem != only {
                    continue;
                }
                let mut t = new_tally();
                let cases = parse_file(f);
                for c in cases.elems() {
                    let r = run_case(&mut gb, c);
                    t.cases += 1;
                    if r.state_ok {
                        t.state += 1;
                    }
                    if r.bus_ok {
                        t.bus += 1;
                        t.access += 1;
                    }
                    if r.state_ok && r.bus_ok {
                        t.pass += 1;
                        continue;
                    }
                    let k = known_divergence(&stem, &r);
                    if k.len() > 0 {
                        t.known.inc(&k);
                        continue;
                    }
                    t.sigs.inc(r.why.split(' ').next().unwrap());
                    if t.shown < show && (match_.len() == 0 || r.why.contains(&match_)) {
                        t.shown += 1;
                        eprintln!("  {}: {}", c["name"].get_str(), r.why);
                    }
                }
                report("sm83", &stem, &mut t, show);
            }
        }
        "arm7tdmi" => {
            use singlestep_arm7::*;
            let mut gba = new_test_gba(&scratch);
            let mut files = walk_files(&dir, ".json.bin");
            files.sort();
            if files.len() == 0 {
                eprintln!("no vectors in {}", dir);
                std::process::exit(2);
            }
            for f in &files {
                let stem = file_name(f).replace(".json.bin", "");
                if only.len() > 0 && stem != only {
                    continue;
                }
                let mut cases = load_cases(f).unwrap_or_else(|e| {
                    eprintln!("Error: unhandled exception: {} [ValueError]", e);
                    std::process::exit(1)
                });
                let mut t = new_tally();
                for i in 0..cases.len() {
                    let r = run_case(&mut gba, &mut cases[i]);
                    t.cases += 1;
                    if r.state_ok {
                        t.state += 1;
                    }
                    if r.bus_ok {
                        t.bus += 1;
                    }
                    if r.access_ok {
                        t.access += 1;
                    }
                    if r.state_ok && r.access_ok {
                        t.pass += 1;
                        continue;
                    }
                    let k = known_divergence(&stem, &cases[i], &r);
                    if k.len() > 0 {
                        t.known.inc(&k);
                        continue;
                    }
                    t.sigs.inc(&r.sig);
                    if t.shown < show && (match_.len() == 0 || r.sig.contains(&match_)) {
                        t.shown += 1;
                        let c = &cases[i];
                        eprintln!("  {}#{} op={:08X} cpsr={:08X}: {}", stem, i, c.opcode, c.initial.cpsr, r.why);
                    }
                }
                report("arm7tdmi", &stem, &mut t, show);
            }
        }
        _ => {
            eprintln!("unknown suite: {}", suite);
            std::process::exit(2);
        }
    }
}

// ---- Nim's CountTable[string] (std/tables, Nim 2.4) ----

struct CountTable {
    data: Vec<(String, isize)>,
    counter: isize,
}

fn init_count_table() -> CountTable {
    // initCountTable(defaultInitialSize = 32): slotsNeeded(32) = 64 slots.
    CountTable { data: vec![(String::new(), 0); 64], counter: 0 }
}

impl CountTable {
    fn len(&self) -> isize {
        self.counter
    }
    fn raw_get(&self, key: &str) -> isize {
        let high = self.data.len() - 1;
        let mut h = (hash_str(key) as usize) & high;
        while self.data[h].1 != 0 {
            if self.data[h].0 == key {
                return h as isize;
            }
            h = (h + 1) & high;
        }
        -1 - h as isize
    }
    fn raw_insert(data: &mut Vec<(String, isize)>, key: String, val: isize) {
        let high = data.len() - 1;
        let mut h = (hash_str(&key) as usize) & high;
        while data[h].1 != 0 {
            h = (h + 1) & high;
        }
        data[h] = (key, val);
    }
    fn must_rehash(&self) -> bool {
        let len = self.data.len() as isize;
        len < self.counter + self.counter / 2 || len - self.counter < 4
    }
    fn enlarge(&mut self) {
        let mut n: Vec<(String, isize)> = vec![(String::new(), 0); self.data.len() * 2];
        for i in 0..self.data.len() {
            if self.data[i].1 != 0 {
                let (k, v) = std::mem::take(&mut self.data[i]);
                CountTable::raw_insert(&mut n, k, v);
            }
        }
        self.data = n;
    }
    fn inc(&mut self, key: &str) {
        let index = self.raw_get(key);
        if index >= 0 {
            self.data[index as usize].1 += 1;
        } else {
            if self.must_rehash() {
                self.enlarge();
            }
            CountTable::raw_insert(&mut self.data, key.to_string(), 1);
            self.counter += 1;
        }
    }
    /// sort(Descending): Nim's stable merge sort over the slots by count.
    fn sort(&mut self) {
        self.data.sort_by(|a, b| b.1.cmp(&a.1));
    }
    fn pairs(&self) -> Vec<(String, isize)> {
        self.data.iter().filter(|e| e.1 != 0).cloned().collect()
    }
}

// Nim's hash(string): FarmHash64 (std/hashes, hashFarm).
const k0: u64 = 0xc3a5c85c97cb3127u64;
const k1: u64 = 0xb492b66fbe98f273u64;
const k2: u64 = 0x9ae16a3b2f90404fu64;

fn load8(s: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(s[o..o + 8].try_into().unwrap())
}
fn load4(s: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(s[o..o + 4].try_into().unwrap())
}
fn shift_mix(v: u64) -> u64 {
    v ^ (v >> 47)
}
fn rot_r(v: u64, bits: u32) -> u64 {
    (v >> bits) | (v << (64 - bits))
}
fn len16(u: u64, v: u64, mul: u64) -> u64 {
    let mut a = (u ^ v).wrapping_mul(mul);
    a = a ^ (a >> 47);
    let mut b = (v ^ a).wrapping_mul(mul);
    b = b ^ (b >> 47);
    b.wrapping_mul(mul)
}
fn len0_16(s: &[u8]) -> u64 {
    let n = s.len() as u64;
    if s.len() >= 8 {
        let mul = k2 + 2 * n;
        let a = load8(s, 0) + k2;
        let b = load8(s, s.len() - 8);
        let c = rot_r(b, 37) * mul + a;
        let d = (rot_r(a, 25) + b) * mul;
        len16(c, d, mul)
    } else if s.len() >= 4 {
        let mul = k2 + 2 * n;
        let a = load4(s, 0) as u64;
        len16(n + (a << 3), load4(s, s.len() - 4) as u64, mul)
    } else if s.len() > 0 {
        let a = s[0] as u32;
        let b = s[s.len() >> 1] as u32;
        let c = s[s.len() - 1] as u32;
        let y = a + (b << 8);
        let z = n + ((c << 2) as u64);
        shift_mix((y as u64) * k2 ^ z * k0) * k2
    } else {
        k2
    }
}
fn len17_32(s: &[u8]) -> u64 {
    let n = s.len() as u64;
    let mul = k2 + 2 * n;
    let a = load8(s, 0) * k1;
    let b = load8(s, 8);
    let c = load8(s, s.len() - 8) * mul;
    let d = load8(s, s.len() - 16) * k2;
    len16(rot_r(a + b, 43) + rot_r(c, 30) + d, a + rot_r(b + k2, 18) + c, mul)
}
fn len33_64(s: &[u8]) -> u64 {
    let n = s.len() as u64;
    let mul = k2 + 2 * n;
    let a = load8(s, 0) * k2;
    let b = load8(s, 8);
    let c = load8(s, s.len() - 8) * mul;
    let d = load8(s, s.len() - 16) * k2;
    let y = rot_r(a + b, 43) + rot_r(c, 30) + d;
    let z = len16(y, a + rot_r(b + k2, 18) + c, mul);
    let e = load8(s, 16) * mul;
    let f = load8(s, 24);
    let g = (y + load8(s, s.len() - 32)) * mul;
    let h = (z + load8(s, s.len() - 24)) * mul;
    len16(rot_r(e + f, 43) + rot_r(g, 30) + h, e + rot_r(f + a, 18) + g, mul)
}
fn weak_len32_with_seeds2(w: u64, x: u64, y: u64, z: u64, a: u64, b: u64) -> (u64, u64) {
    let mut a = a + w;
    let mut b = rot_r(b + a + z, 21);
    let c = a;
    a += x;
    a += y;
    b += rot_r(a, 44);
    (a + z, b + c)
}
fn weak_len32_with_seeds(s: &[u8], o: usize, a: u64, b: u64) -> (u64, u64) {
    weak_len32_with_seeds2(load8(s, o), load8(s, o + 8), load8(s, o + 16), load8(s, o + 24), a, b)
}
fn hash_farm(s: &[u8]) -> u64 {
    if s.len() <= 16 {
        return len0_16(s);
    }
    if s.len() <= 32 {
        return len17_32(s);
    }
    if s.len() <= 64 {
        return len33_64(s);
    }
    let seed = 81u64;
    let mut o = 0usize;
    let mut x = seed;
    let mut y = seed.wrapping_mul(k1) + 113;
    let mut z = shift_mix(y * k2 + 113) * k2;
    let mut v: (u64, u64) = (0, 0);
    let mut w: (u64, u64) = (0, 0);
    x = x * k2 + load8(s, 0);
    let eos = ((s.len() - 1) / 64) * 64;
    let last64 = eos + ((s.len() - 1) & 63) - 63;
    loop {
        x = rot_r(x + y + v.0 + load8(s, o + 8), 37) * k1;
        y = rot_r(y + v.1 + load8(s, o + 48), 42) * k1;
        x = x ^ w.1;
        y += v.0 + load8(s, o + 40);
        z = rot_r(z + w.0, 33) * k1;
        v = weak_len32_with_seeds(s, o, v.1 * k1, x + w.0);
        w = weak_len32_with_seeds(s, o + 32, z + w.1, y + load8(s, o + 16));
        std::mem::swap(&mut z, &mut x);
        o += 64;
        if o == eos {
            break;
        }
    }
    let mul = k1 + ((z & 0xff) << 1);
    o = last64;
    w.0 += ((s.len() as u64) - 1) & 63;
    v.0 += w.0;
    w.0 += v.0;
    x = rot_r(x + y + v.0 + load8(s, o + 8), 37) * mul;
    y = rot_r(y + v.1 + load8(s, o + 48), 42) * mul;
    x = x ^ w.1 * 9;
    y += v.0 * 9 + load8(s, o + 40);
    z = rot_r(z + w.0, 33) * mul;
    v = weak_len32_with_seeds(s, o, v.1 * mul, x + w.0);
    w = weak_len32_with_seeds(s, o + 32, z + w.1, y + load8(s, o + 16));
    std::mem::swap(&mut z, &mut x);
    len16(len16(v.0, w.0, mul) + shift_mix(y) * k0 + z, len16(v.1, w.1, mul) + x, mul)
}
fn hash_str(s: &str) -> u64 {
    hash_farm(s.as_bytes())
}
