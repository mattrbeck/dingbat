//! `--every=N`: the reference chains of rust/tools/refs.py (tests/trace_refs.txt).
//! Every frame's picture and every audio byte fold into running FNV-1a
//! hashes; every N frames one line `C <frame> <picture>.<audio>.<state>`,
//! the state hashed whole at that frame. The host clock is pinned, so no
//! trace depends on the day it runs.

use dingbat_core::common::serialize::{fnv1a, fnv1a_more};
use std::io::Read;

const PINNED_NOW: i64 = 1_700_000_000;

pub struct Chains {
    every: isize,
    fb: u32,
    au: u32,
    dump: Option<std::fs::File>,
    buf: Vec<u8>,
}

impl Chains {
    /// From `--every=N` (None without it). `dump_env`: the variable naming
    /// the core's audio dump (read back as it grows), if the core has one.
    pub fn new(every: isize, dump_env: Option<&str>) -> Option<Chains> {
        if every <= 0 {
            return None;
        }
        dingbat_core::common::host::set_unix_now_override(Some(PINNED_NOW));
        let dump = dump_env.and_then(|v| std::env::var(v).ok()).filter(|p| !p.is_empty()).map(|p| {
            // the core creates the file when it starts; this end only reads
            std::fs::OpenOptions::new().create(true).append(true).open(&p).unwrap();
            std::fs::File::open(&p).unwrap()
        });
        Some(Chains { every, fb: 0x811C_9DC5, au: 0x811C_9DC5, dump, buf: Vec::new() })
    }

    /// One emulated frame: its picture as bytes and the audio it made (for a
    /// core without a dump file).
    pub fn frame(&mut self, f: isize, picture: &[u8], audio: &[u8], state: impl FnOnce() -> Vec<u8>) {
        self.fb = fnv1a_more(self.fb, picture);
        self.au = fnv1a_more(self.au, audio);
        if (f + 1) % self.every != 0 {
            return;
        }
        if let Some(d) = self.dump.as_mut() {
            // what the dump has written so far (a buffered dump lags by its
            // buffer, the same bytes on every run)
            self.buf.clear();
            d.read_to_end(&mut self.buf).unwrap();
            self.au = fnv1a_more(self.au, &self.buf);
        }
        println!("C {f} {:08X}.{:08X}.{:08X}", self.fb, self.au, fnv1a(&state()));
    }
}

pub fn le16(v: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 2);
    for p in v {
        out.extend_from_slice(&p.to_le_bytes());
    }
    out
}
