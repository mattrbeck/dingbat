//! Prints what tools/rsparity/ndstrace.nim prints, from the Rust DS core.

use dingbat_core::common::serialize::fnv1a;
use dingbat_core::gba::rtc_calendar::to_calendar_seconds;
use dingbat_core::nds::nds::{new_nds, run_frame, set_button, set_fixed_clock, set_touch};
use dingbat_core::nds::savestate::{load_state_payload, state_payload};
use dingbat_core::nds::types::{NdsBoot, NdsButton};

fn hash16(fb: &[u16]) -> u32 {
    let mut bytes = Vec::with_capacity(fb.len() * 2);
    for v in fb {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    fnv1a(&bytes)
}

fn parse_button(s: &str) -> Option<NdsButton> {
    let want = format!("nb{s}");
    NdsButton::ALL.iter().copied().find(|b| format!("{b:?}").eq_ignore_ascii_case(&want))
}

pub fn run(args: &[String]) -> i32 {
    let mut rom = String::new();
    let mut frames: isize = 60;
    let mut dump: Option<(isize, String)> = None;
    let mut load: Option<(isize, String)> = None;
    let mut presses: Vec<(isize, NdsButton)> = Vec::new();
    let mut touches: Vec<(isize, isize, isize)> = Vec::new();
    let mut positional = 0;
    for a in args {
        if let Some(v) = a.strip_prefix("--dump=") {
            let (f, p) = v.split_once(':').unwrap();
            dump = Some((f.parse().unwrap(), p.to_string()));
        } else if let Some(v) = a.strip_prefix("--load=") {
            let (f, p) = v.split_once(':').unwrap();
            load = Some((f.parse().unwrap(), p.to_string()));
        } else if let Some(v) = a.strip_prefix("--press=") {
            for item in v.split(',') {
                let (f, b) = item.split_once(':').unwrap();
                presses.push((f.parse().unwrap(), parse_button(b).expect("button")));
            }
        } else if let Some(v) = a.strip_prefix("--touch=") {
            for item in v.split(',') {
                let p: Vec<isize> = item.split(':').map(|x| x.parse().unwrap()).collect();
                touches.push((p[0], p[1], p[2]));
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
    let bytes = match std::fs::read(&rom) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot load {rom}: {e}");
            return 1;
        }
    };
    let mut n = new_nds(bytes, vec![], vec![], vec![], true, NdsBoot::nbDirect);
    set_fixed_clock(&mut n, to_calendar_seconds(2004, 1, 1, 0, 0, 0));
    let mut audio = std::env::var("TRACE_AUDIO").ok().map(|p| std::fs::File::create(p).unwrap());
    let last_only = std::env::var("TRACE_LAST").as_deref() == Ok("1");
    for f in 0..frames {
        for &(pf, btn) in &presses {
            if pf == f {
                set_button(&mut n, btn, true);
            }
            if pf + 6 == f {
                set_button(&mut n, btn, false);
            }
        }
        for &(tf, x, y) in &touches {
            if tf == f {
                set_touch(&mut n, x, y, true);
            }
            if tf + 6 == f {
                set_touch(&mut n, x, y, false);
            }
        }
        if let Some((df, path)) = &dump {
            if *df == f {
                std::fs::write(path, state_payload(&mut n, false)).unwrap();
            }
        }
        if let Some((lf, path)) = &load {
            if *lf == f && !load_state_payload(&mut n, &std::fs::read(path).unwrap()) {
                eprintln!("state refused at frame {f}");
                return 1;
            }
        }
        run_frame(&mut n);
        if let Some(file) = audio.as_mut() {
            use std::io::Write;
            let pcm = dingbat_core::nds::spu::take_samples(&mut n.spu);
            let mut bytes = Vec::with_capacity(pcm.len() * 4);
            for v in pcm {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            file.write_all(&bytes).unwrap();
        }
        if last_only && f != frames - 1 {
            continue;
        }
        let st = state_payload(&mut n, false);
        println!(
            "F {f} top={:08X} bot={:08X} st={:08X} len={} pc9={:08X} pc7={:08X}",
            hash16(&n.gpu.top),
            hash16(&n.gpu.bottom),
            fnv1a(&st),
            st.len(),
            n.arm9.r[15],
            n.arm7.r[15]
        );
    }
    0
}
