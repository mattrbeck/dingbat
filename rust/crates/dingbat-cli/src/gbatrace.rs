//! GBA trace: one `F` line per frame (framebuffer and state hashes, state
//! length, PC) and one `I` line per instruction during `--insn=<frame>`.

use dingbat_core::common::input::Input;
use dingbat_core::common::serialize::fnv1a;
use dingbat_core::gba::*;

thread_local! {
    static TRACING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn trace_hook(gba: &mut Gba) {
    if TRACING.get() {
        let mut line = String::from("I");
        for i in 0..16 {
            line.push_str(&format!(" {:08X}", gba.cpu.r[i]));
        }
        println!("{line} cpsr={:08X} t={}", gba.cpu.cpsr.0, gba.scheduler.cycles as i64 + gba.bus.cycles as i64);
    }
}

fn parse_input(s: &str) -> Option<Input> {
    Input::ALL.iter().copied().find(|i| format!("{i:?}").eq_ignore_ascii_case(s))
}

pub fn run(args: &[String]) -> i32 {
    let mut rom = String::new();
    let mut frames: isize = 60;
    let mut insn_frame: isize = -1;
    let mut dump: Option<(isize, String)> = None;
    let mut load: Option<(isize, String)> = None;
    let mut ppm: Option<String> = None;
    let mut presses: Vec<(isize, Input)> = Vec::new();
    let mut every: isize = 0;
    let mut positional = 0;
    for a in args {
        if let Some(v) = a.strip_prefix("--insn=") {
            insn_frame = v.parse().unwrap();
        } else if let Some(v) = a.strip_prefix("--dump=") {
            let (f, p) = v.split_once(':').unwrap();
            dump = Some((f.parse().unwrap(), p.to_string()));
        } else if let Some(v) = a.strip_prefix("--load=") {
            let (f, p) = v.split_once(':').unwrap();
            load = Some((f.parse().unwrap(), p.to_string()));
        } else if let Some(v) = a.strip_prefix("--ppm=") {
            ppm = Some(v.to_string());
        } else if let Some(v) = a.strip_prefix("--every=") {
            every = v.parse().unwrap();
        } else if let Some(v) = a.strip_prefix("--press=") {
            for item in v.split(',') {
                let (f, b) = item.split_once(':').unwrap();
                presses.push((f.parse().unwrap(), parse_input(b).expect("button")));
            }
        } else {
            if positional == 0 {
                rom = a.clone();
            } else {
                frames = a.parse().unwrap();
            }
            positional += 1;
        }
    }
    let mut chains = crate::chain::Chains::new(every, Some("DINGBAT_GBA_AUDIO_DUMP"));
    let mut gba = match new_gba("", &rom, false, true, false) {
        Ok(gba) => gba,
        Err(e) => {
            eprintln!("cannot load {rom}: {e}");
            return 1;
        }
    };
    if let Err(e) = gba.post_init() {
        eprintln!("cannot start {rom}: {e}");
        return 1;
    }
    gba.enable_deterministic_rtc(1_700_000_000);
    gba.trace_hook = Some(trace_hook);
    // A fresh chip and nothing written back, whatever sits beside the ROM.
    gba.storage.memory.fill(0xFF);
    gba.storage.save_path = String::new();
    let last_only = std::env::var("TRACE_LAST").as_deref() == Ok("1");
    for f in 0..frames {
        for &(pf, btn) in &presses {
            if pf == f {
                gba.handle_input(btn, true);
            }
            if pf + 6 == f {
                gba.handle_input(btn, false);
            }
        }
        if let Some((df, path)) = &dump {
            if *df == f {
                std::fs::write(path, gba.state_payload()).unwrap();
            }
        }
        if let Some((lf, path)) = &load {
            if *lf == f {
                let payload = std::fs::read(path).unwrap();
                if let Err(e) = gba.apply_state_payload(&payload) {
                    eprintln!("load failed: {e}");
                    return 1;
                }
            }
        }
        TRACING.set(f == insn_frame);
        gba.step_frame();
        TRACING.set(false);
        if let Some(c) = chains.as_mut() {
            c.frame(f, &crate::chain::le16(&gba.ppu.framebuffer[..]), &[], || gba.state_payload());
            continue;
        }
        if last_only && f != frames - 1 {
            continue;
        }
        let st = gba.state_payload();
        let mut fb = Vec::with_capacity(gba.ppu.framebuffer.len() * 2);
        for &p in gba.ppu.framebuffer.iter() {
            fb.extend_from_slice(&p.to_le_bytes());
        }
        println!("F {} fb={:08X} st={:08X} len={} pc={:08X}", f, fnv1a(&fb), fnv1a(&st), st.len(), gba.cpu.r[15]);
    }
    if let Some(path) = ppm {
        let mut out = "P6\n240 160\n255\n".to_string().into_bytes();
        for &p in gba.ppu.framebuffer.iter() {
            let c = |v: u16| ((v & 31) as u32 * 255 / 31) as u8;
            out.extend_from_slice(&[c(p), c(p >> 5), c(p >> 10)]);
        }
        std::fs::write(path, out).unwrap();
    }
    0
}
