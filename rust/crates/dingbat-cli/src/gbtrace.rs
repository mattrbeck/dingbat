//! GB trace: one line per frame (framebuffer hash, state hash), and one line
//! per instruction during `--insn=<frame>`. Two runs' outputs diff line by
//! line.

use dingbat_core::common::input::Input;
use dingbat_core::common::serialize::fnv1a;
use dingbat_core::gb::*;
use std::cell::Cell;

thread_local! {
    static TRACING: Cell<bool> = const { Cell::new(false) };
}

fn trace_hook(gb: &mut Gb, pc: u16, opcode: u8) {
    if TRACING.get() {
        println!(
            "I {:04X} {:02X} af={:04X} bc={:04X} de={:04X} hl={:04X} sp={:04X} cyc={} ly={}",
            pc, opcode, gb.cpu.af, gb.cpu.bc, gb.cpu.de, gb.cpu.hl, gb.cpu.sp, gb.scheduler.cycles as u64, gb.ppu.ly
        );
    }
}

fn parse_input(s: &str) -> Option<Input> {
    Input::ALL.iter().copied().find(|i| format!("{i:?}").eq_ignore_ascii_case(s))
}

pub fn run(args: &[String]) -> i32 {
    let mut rom = String::new();
    let mut frames: isize = 60;
    let (mut force_dmg, mut force_cgb) = (false, false);
    let mut insn_frame: isize = -1;
    let mut dump: Option<(isize, String)> = None;
    let mut load: Option<(isize, String)> = None;
    let mut ppm: Option<String> = None;
    let mut presses: Vec<(isize, Input)> = Vec::new();
    let mut every: isize = 0;
    let mut positional = 0;
    for a in args {
        if a == "--dmg" {
            force_dmg = true;
        } else if a == "--cgb" {
            force_cgb = true;
        } else if let Some(v) = a.strip_prefix("--insn=") {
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
    let mut chains = crate::chain::Chains::new(every, Some("DINGBAT_GB_AUDIO_DUMP"));
    let mut gb = match new_gb("", &rom, true, false, force_cgb, force_dmg) {
        Ok(gb) => gb,
        Err(e) => {
            eprintln!("cannot load {rom}: {e}");
            return 1;
        }
    };
    if let Err(e) = gb.freeze_rtc(1_700_000_000) {
        eprintln!("cannot load {rom}: {e}");
        return 1;
    }
    gb.post_init();
    gb.cartridge.sav_path = String::new();
    gb.trace_hook = Some(trace_hook);
    let last_only = std::env::var("TRACE_LAST").as_deref() == Ok("1");
    for f in 0..frames {
        for &(pf, btn) in &presses {
            if pf == f {
                gb.handle_input(btn, true);
            }
            if pf + 6 == f {
                gb.handle_input(btn, false);
            }
        }
        if let Some((df, path)) = &dump {
            if *df == f {
                std::fs::write(path, gb.state_payload()).unwrap();
            }
        }
        // Transplant: continue from a payload a run dumped (--dump) entering
        // this frame, so one frame can be checked on its own.
        if let Some((lf, path)) = &load {
            if *lf == f {
                let payload = std::fs::read(path).unwrap();
                if let Err(e) = gb.apply_state_payload(&payload) {
                    eprintln!("load failed: {e}");
                    return 1;
                }
            }
        }
        TRACING.set(f == insn_frame);
        gb.step_frame();
        TRACING.set(false);
        if let Some(c) = chains.as_mut() {
            c.frame(f, &crate::chain::le16(&gb.ppu.framebuffer[..]), &[], || gb.state_payload());
            continue;
        }
        if last_only && f != frames - 1 {
            continue;
        }
        let st = gb.state_payload();
        let mut fb = Vec::with_capacity(gb.ppu.framebuffer.len() * 2);
        for &p in gb.ppu.framebuffer.iter() {
            fb.extend_from_slice(&p.to_le_bytes());
        }
        println!(
            "F {} fb={:08X} st={:08X} len={} pc={:04X} cyc={}",
            f,
            fnv1a(&fb),
            fnv1a(&st),
            st.len(),
            gb.cpu.pc,
            gb.scheduler.cycles as u64
        );
    }
    if let Some(path) = ppm {
        let mut out = format!("P6\n160 144\n255\n").into_bytes();
        for &p in gb.ppu.framebuffer.iter() {
            let c = |v: u16| ((v & 31) as u32 * 255 / 31) as u8;
            out.extend_from_slice(&[c(p), c(p >> 5), c(p >> 10)]);
        }
        std::fs::write(path, out).unwrap();
    }
    0
}
