//! Port of `src/dingbat/common/linksync.nim`: the fingerprint two link peers
//! compare to know their copies of both games are still the same
//! (gba/rollback.rs, gb/rollback.rs), and the id of the emulation core a
//! build runs (sent in the rollback HELLO).
//!
//! The fingerprint is over the portable state image (state_bytes), not the
//! in-process snapshot (which pads the scheduler's counters to the host's
//! width). A hash reads the image 8 bytes at a time as little-endian words,
//! which every target here is (wasm, arm64, x86-64).

#[inline]
fn rotl(x: u64, r: isize) -> u64 {
    (x << r) | (x >> (64 - r))
}

#[inline]
fn fmix(h: u64) -> u64 {
    let mut k = h;
    k = k ^ (k >> 33);
    k = k * 0xFF51AFD7ED558CCDu64;
    k = k ^ (k >> 33);
    k = k * 0xC4CEB9FE1A85EC53u64;
    k ^ (k >> 33)
}

/// A 64-bit fingerprint of `data`, chained through `seed` (one call per core;
/// Nim's default seed is 0). Not cryptographic: it only has to tell two
/// simulations apart.
pub fn sync_hash(data: &[u8], seed: u64) -> u64 {
    const k1: u64 = 0x87C37B91114253D5u64;
    const k2: u64 = 0x4CF5AD432745937Fu64;
    let mut h = seed ^ ((data.len() as u64) * 0x9E3779B97F4A7C15u64);
    let n = data.len() as isize;
    let mut i: isize = 0;
    while i + 8 <= n {
        let mut w = u64::from_ne_bytes(data[i as usize..i as usize + 8].try_into().unwrap());
        w = rotl(w * k1, 31) * k2;
        h = rotl(h ^ w, 27) * 5 + 0x52DCE729u64;
        i += 8;
    }
    let mut tail = 0u64;
    let mut shift: isize = 0;
    while i < n {
        tail = tail | ((data[i as usize] as u64) << shift);
        shift += 8;
        i += 1;
    }
    h = h ^ (rotl(tail * k1, 31) * k2);
    fmix(h)
}

// PORT: the compile-time procs below use wrapping_mul and index loops:
// const evaluation always checks overflow and cannot slice.
const fn fnv64(s: &[u8], a: usize, b: usize) -> u64 {
    let mut result = 0xCBF29CE484222325u64;
    let mut i = a;
    while i < b {
        result = (result ^ (s[i] as u64)).wrapping_mul(0x100000001B3u64);
        i += 1;
    }
    result
}

/// Nim `strip()`: the bounds of `s` without leading/trailing whitespace.
const fn strip(s: &[u8]) -> (usize, usize) {
    const fn ws(c: u8) -> bool {
        matches!(c, b' ' | b'\t' | 0x0B | b'\r' | b'\n' | 0x0C)
    }
    let mut a = 0;
    let mut b = s.len();
    while a < b && ws(s[a]) {
        a += 1;
    }
    while b > a && ws(s[b - 1]) {
        b -= 1;
    }
    (a, b)
}

/// `lines = s.splitLines(); ok = lines.len == 3 and every line 40 hex digits`.
const fn three_tree_ids(s: &[u8], a: usize, b: usize) -> bool {
    let mut lines = 0;
    let mut ok = true;
    let mut start = a;
    loop {
        let mut e = start;
        while e < b && s[e] != b'\n' && s[e] != b'\r' {
            e += 1;
        }
        lines += 1;
        if e - start != 40 {
            ok = false;
        }
        let mut j = start;
        while j < e {
            if !s[j].is_ascii_hexdigit() {
                ok = false;
            }
            j += 1;
        }
        if e >= b {
            break;
        }
        start = if s[e] == b'\r' && e + 1 < b && s[e + 1] == b'\n' { e + 2 } else { e + 1 };
    }
    ok && lines == 3
}

const dingbatCoreId: &str = match option_env!("DINGBAT_CORE_ID") {
    Some(s) => s,
    None => "",
};

/// The git trees of the emulation core (gba/, gb/, common/) this build was
/// made from, as one 64-bit id: equal on two builds of the same core whatever
/// else changed between them. 0 when git can't say (no checkout). The
/// environment variable DINGBAT_CORE_ID=<text> at build time overrides it
/// (Nim -d:dingbatCoreId).
pub const CORE_ID: u64 = {
    let mut id = 0u64;
    if dingbatCoreId.len() > 0 {
        id = fnv64(dingbatCoreId.as_bytes(), 0, dingbatCoreId.len());
    } else {
        let trees = include_str!(concat!(env!("OUT_DIR"), "/core_trees.txt")).as_bytes();
        let (a, b) = strip(trees);
        let ok = three_tree_ids(trees, a, b);
        if ok {
            id = fnv64(trees, a, b);
        }
    }
    id
};

/// The commit this build was made from, unix seconds: sent in the HELLO so a
/// friend can tell which of two cores is older. 0 when git can't say.
pub const BUILD_TIME: u32 = {
    let t = include_str!(concat!(env!("OUT_DIR"), "/build_time.txt")).as_bytes();
    let (a, b) = strip(t);
    let mut digits = true;
    let mut i = a;
    while i < b {
        if !t[i].is_ascii_digit() {
            digits = false;
        }
        i += 1;
    }
    let mut v = 0u32;
    if b > a && digits {
        let mut n = 0u64;
        let mut i = a;
        while i < b {
            n = n.wrapping_mul(10).wrapping_add((t[i] - b'0') as u64);
            i += 1;
        }
        v = n as u32;
    }
    v
};

/// Nim's `tuple[mode: uint8; hash: uint32]`.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct BiosIdentity {
    pub mode: u8,
    pub hash: u32,
}

/// The GBA BIOS a link session's cores run, as the HELLO says it: mode (0
/// HLE, 1 the real BIOS, 2 HLE after it) and the image's FNV-1a (0: none,
/// and then HLE, as the cores fall back to it).
/// `Err` where Nim's readFile raises (a file that exists but cannot be read).
pub fn bios_identity(path: &str, mode: isize) -> std::io::Result<BiosIdentity> {
    if path.len() == 0 || !std::path::Path::new(path).is_file() {
        return Ok(BiosIdentity { mode: 0u8, hash: 0u32 });
    }
    let mut h = 0x811C9DC5u32;
    for c in std::fs::read(path)? {
        h = (h ^ (c as u32)) * 0x01000193u32;
    }
    Ok(BiosIdentity { mode: mode.clamp(0, 2) as u8, hash: h })
}

/// Both sides' session cores on HLE without an image unless both run the
/// same mode on the same image: the same answer on both sides.
pub fn bios_force_hle(mine: BiosIdentity, theirs: BiosIdentity) -> bool {
    mine != theirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_nim() {
        // Values printed by the Nim build.
        let v: Vec<u8> = (0u8..20).collect();
        assert_eq!(sync_hash(b"", 0), 0);
        assert_eq!(sync_hash(b"abc", 7), 9680826023821856620);
        assert_eq!(sync_hash(&v, 0), 2725345916800997699);
        assert_eq!(crate::common::linkproto::crc32(&v), 1004404644);
        assert_eq!(bios_identity("/nonexistent", 5).unwrap(), BiosIdentity { mode: 0, hash: 0 });
        eprintln!("CORE_ID {} BUILD_TIME {}", CORE_ID, BUILD_TIME);
    }
}
