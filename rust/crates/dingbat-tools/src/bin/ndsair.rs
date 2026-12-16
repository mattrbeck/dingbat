//! Headless runner for several DS in one process on one radio (nds/air.rs):
//! each machine its own ROM, inputs and save, all stepped in lockstep so
//! their wifi hardware hears each other.
//!
//!   cargo build --profile testrel -p dingbat-tools --bin ndsair
//!   ndsair --frames 600 --out /tmp/air.png [--bios DIR] [--shots 100,200]
//!       [--rtc 2004-01-01] [--trace-from F]
//!       --rom A.nds [--press A@0-20] [--save A.sav]
//!       --rom B.nds [--press ...] [--save B.sav]
//!
//! Options after a --rom apply to that machine; --press uses ndsrun's syntax
//! (KEY@F[+D] or KEY@F-L, TOUCH:x:y@...). Machine i > 0 gets the firmware's
//! MAC with its last byte xor i (CRC fixed up), so the consoles differ.
//! Writes <out>_m<i>.png per machine (and <out>_m<i>_<F>.png per shot), and
//! prints each console's wifi frame counts.

#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

#[path = "../../../dingbat-tests/src/support/ndsrun.rs"]
mod ndsrun;

use dingbat_core::common::calendar::to_calendar_seconds;
use dingbat_core::nds::air::{firmware_with_mac, new_air_link};
use dingbat_core::nds::*;
use dingbat_tools::cli::{extract_filename, join_path, strip_ext};
use dingbat_util::num::int_arg;
use dingbat_util::opts::{Arg, Opts};
use ndsrun::{Press, parse_presses, quit_msg, screens_rgba, write_png};

#[derive(Clone, Default)]
struct Machine {
    rom: String,
    save: String,
    holds: Vec<Press>,
}

fn readbytes(p: &str) -> Vec<u8> {
    if p.len() == 0 || !std::path::Path::new(p).is_file() {
        return vec![];
    }
    std::fs::read(p).unwrap_or_default()
}

fn main() {
    dingbat_tools::cli::install_local_zone_offset();
    let mut frames: isize = 60;
    let mut outp = "ndsair.png".to_string();
    let mut bios = std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default();
    let mut shots: Vec<isize> = Vec::new();
    let mut rtc_at = String::new();
    let mut ms: Vec<Machine> = Vec::new();
    let mut p = Opts::from_env();
    while let Some(a) = p.next() {
        let (key, val) = match a {
            Arg::Opt(key, val) => (key, val),
            Arg::Word(w) => quit_msg(&format!("unexpected argument {}", w)),
        };
        match key.as_str() {
            "frames" => frames = int_arg(&p.value(val)),
            "out" => outp = p.value(val),
            "bios" => bios = p.value(val),
            "rtc" => rtc_at = p.value(val),
            "shots" => {
                for f in p.value(val).split(',') {
                    shots.push(int_arg(f));
                }
            }
            "rom" => ms.push(Machine { rom: p.value(val), ..Machine::default() }),
            "press" | "save" => {
                if ms.len() == 0 {
                    quit_msg(&format!("--{} before any --rom", key));
                }
                let val = p.value(val);
                if key == "press" {
                    ms.last_mut().unwrap().holds.extend(parse_presses(&val));
                } else {
                    ms.last_mut().unwrap().save = val;
                }
            }
            _ => quit_msg(&format!("unknown option --{}", key)),
        }
    }
    if ms.len() == 0 {
        quit_msg("usage: ndsair --rom A.nds [--press ..] --rom B.nds .. [--frames N] [--out PNG]");
    }
    let b9 = readbytes(&if bios.len() > 0 { join_path(&bios, "bios9.bin") } else { String::new() });
    let b7 = readbytes(&if bios.len() > 0 { join_path(&bios, "bios7.bin") } else { String::new() });
    let mut fw = readbytes(&if bios.len() > 0 { join_path(&bios, "firmware.bin") } else { String::new() });
    if fw.len() == 0 {
        fw = boot::synth_firmware();
    }
    let mut machines: Vec<Box<Nds>> = Vec::new();
    for (i, m) in ms.iter().enumerate() {
        let mut mac = [0u8; 6];
        for k in 0..=5usize {
            mac[k] = fw[0x36 + k];
        }
        mac[5] = mac[5] ^ i as u8;
        let mut n = nds::new_nds(
            readbytes(&m.rom),
            b9.clone(),
            b7.clone(),
            firmware_with_mac(&fw, mac),
            false,
            NdsBoot::Direct,
        );
        if rtc_at.len() > 0 {
            let d: Vec<String> = rtc_at.replace('T', "-").replace(':', "-").split('-').map(|s| s.to_string()).collect();
            let mut f = [0isize; 6];
            for k in 0..6usize.min(d.len()) {
                f[k] = int_arg(&d[k]);
            }
            let secs = to_calendar_seconds(f[0], f[1], f[2], f[3], f[4], f[5]);
            let n = &mut *n;
            n.rtc.set_fixed_clock(&mut n.sched, secs);
        }
        if m.save.len() > 0 && std::path::Path::new(&m.save).is_file() {
            n.cart.backup.set_data(readbytes(&m.save));
        }
        machines.push(n);
    }
    // the link owns the machines: link.machines[i]
    let mut link = new_air_link(machines);
    let base = strip_ext(&outp);
    for f in 0..frames {
        for (i, m) in ms.iter().enumerate() {
            for h in m.holds.iter() {
                if f == h.first || f == h.last {
                    if h.touch {
                        link.machines[i].set_touch(h.x, h.y, f == h.first);
                    } else if h.lid {
                        link.machines[i].set_lid(f == h.first);
                    } else {
                        link.machines[i].set_button(h.button, f == h.first);
                    }
                }
            }
        }
        link.run_frames(1);
        if shots.contains(&(f + 1)) {
            for (i, n) in link.machines.iter_mut().enumerate() {
                write_png(&format!("{}_m{}_{}.png", base, i, f + 1), 256, 384, &screens_rgba(n));
            }
        }
    }
    for (i, n) in link.machines.iter_mut().enumerate() {
        write_png(&format!("{}_m{}.png", base, i), 256, 384, &screens_rgba(n));
        println!(
            "m{} {}: channel {}, frames sent {}, received {}",
            i,
            extract_filename(&ms[i].rom),
            n.wifi.channel,
            n.wifi.tx_frames,
            n.wifi.rx_frames
        );
        if ms[i].save.len() > 0 && n.cart.backup.dirty {
            if let Err(e) = std::fs::write(&ms[i].save, &n.cart.backup.data) {
                quit_msg(&format!("cannot write {}: {}", ms[i].save, e));
            }
        }
    }
    let air = wifi::lock_air(&link.air);
    println!("air: {} frames, {} late", air.frames, air.late);
}
