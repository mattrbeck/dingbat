//! tests/online_peer.nim: a headless online-link player for end-to-end runs
//! against the desktop app (tests/desktop_online_e2e.sh), a browser or a
//! phone: it loads a ROM, joins CODE on the signaling server, plays random
//! buttons to frame N, then logs both cores' checksum once the friend's
//! inputs up to it are in (the app's DINGBAT_LINK_STOP_AT logs its own).
//!
//!   online_peer ROM CODE [--signal=URL] [--frames=N] [--timeout=S] [--warmup=F]
//!               [--drift=F]
//! (--warmup: frames the solo game runs before the snapshot; --drift: at
//! frame F this side's copy of the friend's game goes back to its state 150
//! frames earlier, a divergence the sync checks must catch and re-sync.)
//! "ONLINE SYNC" lines give the sync checks so far.
//!
//! PORT: the hooks are an `OnlineHost`; the buttons come from a small
//! xorshift seeded 4242, not std/random (the friend's checksum is compared,
//! not a fixed value); a core that won't build exits as Nim's unhandled
//! exception does.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::serialize::fnv1a;
use dingbat_core::gb::{self, Gb};
use dingbat_core::gba::{self, Gba};
use dingbat_desktop::online_link::*;
use std::io::Write;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

fn now_ms() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64
}

fn ew16(g: &Gba, offset: usize) -> u16 {
    (g.bus.wram_board[offset] as u16) | ((g.bus.wram_board[offset + 1] as u16) << 8)
}

fn flush() {
    let _ = std::io::stdout().flush();
}

/// Nim's `quit(msg, code)`.
fn quit(m: &str, code: i32) -> ! {
    eprintln!("{}", m);
    std::process::exit(code);
}

/// Nim's unhandled exception.
fn die(e: impl std::fmt::Display) -> ! {
    eprintln!("Error: unhandled exception: {}", e);
    std::process::exit(1);
}

/// Nim's parseInt (raises ValueError on junk).
fn parse_int(s: &str) -> isize {
    match s.parse::<isize>() {
        Ok(v) => v,
        Err(_) => die(format!("invalid integer: {} [ValueError]", s)),
    }
}

/// Nim's `$` on a seq[int].
fn nim_seq(v: &[isize]) -> String {
    format!("@[{}]", v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", "))
}

/// PORT: std/random stand-in (see the top).
struct Rand(u64);

impl Rand {
    fn rand(&mut self, max: isize) -> isize {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x % (max as u64 + 1)) as isize
    }
}

struct Peer {
    rom: String,
    solo_gba: Option<Box<Gba>>,
    solo_gb: Option<Box<Gb>>,
    ol: OnlineLink,
    paused: bool,
    double: bool,
}

impl OnlineHost for Peer {
    fn ol(&mut self) -> &mut OnlineLink {
        &mut self.ol
    }
    fn now_ms(&mut self) -> i64 {
        now_ms()
    }
    fn has_log(&self) -> bool {
        true
    }
    fn log(&mut self, m: &str) {
        println!("peer: {}", m);
        flush();
    }
    fn capture(&mut self) -> (String, Vec<u8>) {
        if let Some(g) = self.solo_gb.as_mut() {
            (self.rom.clone(), gb::state_bytes(g, false))
        } else {
            (self.rom.clone(), gba::state_bytes(self.solo_gba.as_mut().expect("solo_gba is nil"), false))
        }
    }
    fn make_gba(&mut self, r: &str) -> Result<Option<Box<Gba>>, String> {
        let mut result = gba::new_gba("", r, false, true, false).map_err(|e| e.to_string())?;
        gba::post_init(&mut result).map_err(|e| e.to_string())?;
        Ok(Some(result))
    }
    fn make_gb(&mut self, r: &str) -> Result<Option<Box<Gb>>, String> {
        let mut result = gb::new_gb("", r, true, false, false, false).map_err(|e| e.to_string())?;
        gb::post_init(&mut result);
        Ok(Some(result))
    }
    fn started(&mut self) {
        println!("peer: started as {}", if self.ol.rb_local == 0 { "host" } else { "guest" });
        flush();
    }
    fn ended(&mut self) {
        let _ = take_solo(&mut self.ol);
    }
    fn has_resynced(&self) -> bool {
        true
    }
    fn resynced(&mut self) {
        println!("peer: re-synced");
        flush();
    }
    fn remote_pause(&mut self, on: bool) {
        self.paused = on;
    }
    fn remote_speed(&mut self, on: bool) {
        self.double = on;
    }
    fn paused(&mut self) -> bool {
        self.paused
    }
    fn double(&mut self) -> bool {
        self.double
    }
    fn away(&mut self) -> bool {
        false
    }
}

fn main() {
    let mut args: Vec<String> = Vec::new();
    let mut signal = SIGNAL_URL.to_string();
    let mut frames: isize = 600;
    let mut timeout: isize = 90;
    let mut warmup: isize = 0;
    let mut drift: isize = 0;
    // PORT: std/parseopt's long options (`--key=val`, `--key:val`, `--key`).
    for a in std::env::args().skip(1) {
        if let Some(opt) = a.strip_prefix("--").or_else(|| a.strip_prefix('-')).filter(|_| a.len() > 1) {
            let (key, val) = match opt.find(|c| c == '=' || c == ':') {
                Some(i) => (&opt[..i], &opt[i + 1..]),
                None => (opt, ""),
            };
            match key {
                "signal" => signal = val.to_string(),
                "frames" => frames = parse_int(val),
                "timeout" => timeout = parse_int(val),
                "warmup" => warmup = parse_int(val),
                "drift" => drift = parse_int(val),
                _ => quit(&format!("unknown option --{}", key), 2),
            }
        } else {
            args.push(a);
        }
    }
    if args.len() != 2 {
        quit("usage: online_peer ROM CODE [--signal URL] [--frames N]", 2);
    }
    let rom = args[0].clone();
    assert!(net_init());
    let mut solo_gba = None;
    let mut solo_gb = None;
    let lower = rom.to_ascii_lowercase();
    if lower.ends_with(".gb") || lower.ends_with(".gbc") {
        let mut g = gb::new_gb("", &rom, true, false, false, false).unwrap_or_else(|e| die(e));
        gb::post_init(&mut g);
        for _ in 0..warmup {
            gb::run_until_frame(&mut g);
        }
        solo_gb = Some(g);
    } else {
        let mut g = gba::new_gba("", &rom, false, true, false).unwrap_or_else(|e| die(e));
        gba::post_init(&mut g).unwrap_or_else(|e| die(e));
        for _ in 0..warmup {
            gba::run_until_frame(&mut g);
        }
        solo_gba = Some(g);
    }
    let tmp = std::env::temp_dir().join(format!("dingbat-online-peer-{}", std::process::id()));
    let tmp = tmp.to_string_lossy().into_owned();
    let ol = new_online_link(&std::path::Path::new(&tmp).join("cache").to_string_lossy(), "", &signal);
    let mut p = Peer { rom: rom.clone(), solo_gba, solo_gb, ol, paused: false, double: false };
    connect(&mut p, &args[1]);
    let mut rng = Rand(4242u64.wrapping_mul(0x9E3779B97F4A7C15) | 1);
    let mut bits = 0u16;
    let t0 = now_ms();
    let mut next_frame = 0i64;
    let mut said = false;
    let mut old_image: Vec<u8> = Vec::new();
    let mut drifted = drift <= 0;
    let mut last_sync = String::new();
    while now_ms() - t0 < timeout as i64 * 1000 {
        service(&mut p);
        if !active(&p.ol) && !started(&p.ol) && p.ol.status_error {
            println!("peer: FAILED: {}", p.ol.status);
            std::process::exit(1);
        }
        if started(&p.ol) {
            let st = sync_stats(&p.ol);
            let line = format!(
                "ONLINE SYNC checks={} mismatches={} resyncs={} ms={}",
                st.checks,
                st.mismatches,
                st.resyncs,
                nim_seq(&st.ms)
            );
            if line != last_sync {
                println!("{}", line);
                last_sync = line;
                flush();
            }
            if !drifted {
                if old_image.len() == 0 && head(&p.ol) >= drift - 150 {
                    old_image = debug_remote_state(&mut p.ol);
                }
                // Only with every input in: a rollback before it would undo it.
                if head(&p.ol) >= drift && confirmed(&p.ol) == head(&p.ol) - 1 {
                    drifted = true;
                    let h = head(&p.ol);
                    let ok = debug_load_remote(&mut p.ol, &old_image);
                    println!("peer: copy of the friend's game set back at frame {}: {}", h, ok);
                }
            }
            if head(&p.ol) < frames {
                let t = now_ms();
                if t >= next_frame {
                    next_frame = (next_frame + 16).max(t - 50);
                    if rng.rand(15) == 0 {
                        bits = rng.rand(0x3ff) as u16;
                    }
                    // At the drift frame, wait for the friend's inputs to catch up.
                    if !p.paused && (drifted || head(&p.ol) < drift) {
                        let _ = tick(&mut p, bits);
                    }
                }
            } else if !said && confirmed(&p.ol) >= frames - 1 {
                said = true;
                println!("ONLINE CHECKSUM {} {:016X}", frames, checksum(&mut p.ol));
                // The web's rollback dump (web/e2e/link-native.e2e.mjs): head,
                // confirmed, then each core's state length and FNV-1a in hex.
                let mut dump = format!("{} {}", head(&p.ol), confirmed(&p.ol));
                for i in 0..2usize {
                    let st = if let Some(r) = p.ol.rb_gba.as_mut() {
                        gba::state_bytes(&mut r.link.cores[i], false)
                    } else {
                        gb::state_bytes(&mut p.ol.rb_gb.as_mut().expect("rb_gb is nil").link.cores[i], false)
                    };
                    dump.push_str(&format!(" {}:{:x}", st.len(), fnv1a(&st)));
                }
                println!("ONLINE DUMP {}", dump);
                if let Some(r) = p.ol.rb_gba.as_ref() {
                    for (i, c) in r.link.cores.iter().enumerate() {
                        println!("peer: core {} linktest mark 0x{:04X}", i, ew16(c, 0x800));
                    }
                }
                println!("peer: transfers {}", transfers(&p.ol));
                flush();
            }
        } else if said {
            println!("peer: session over");
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    quitting(&mut p);
    let _ = std::fs::remove_dir_all(&tmp);
    if !said {
        println!(
            "peer: FAILED: no checksum (started={} head={} confirmed={} status={})",
            started(&p.ol),
            head(&p.ol),
            confirmed(&p.ol),
            p.ol.status
        );
        std::process::exit(1);
    }
}
