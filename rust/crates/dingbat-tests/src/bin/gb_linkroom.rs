//! GB Cable-Club link-room driver (MANUAL debugging tool; port of
//! tests/gb_linkroom.nim). Drives two GB/GBC saves through the link
//! handshake under the lockstep GB link and reports whether both cores get
//! into the trade room.
//!   cargo build --profile testrel -p dingbat-tests --bin gb_linkroom --features gbLinkTrace
//!   gb_linkroom <rom1> <rom2> <frames> <shotdir> [--trace=N]
//! (Nim builds it with -d:gbLinkTrace; without the feature --trace prints
//! nothing.) Each ROM loads its sibling <rom>.sav.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use std::cell::Cell;
use std::io::Write;
use std::path::Path;

fn bgr_rgb(c: u16) -> [u8; 3] {
    let r = (c & 0x1F) as isize;
    let g = ((c >> 5) & 0x1F) as isize;
    let b = ((c >> 10) & 0x1F) as isize;
    [((r << 3) | (r >> 2)) as u8, ((g << 3) | (g >> 2)) as u8, ((b << 3) | (b >> 2)) as u8]
}

fn write_ppm(path: &Path, buf: &[u16]) {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).expect("open"));
    f.write_all(format!("P6\n{} {}\n255\n", GB_WIDTH, GB_HEIGHT).as_bytes()).unwrap();
    for &px in buf {
        let c = bgr_rgb(px);
        f.write_all(&c).unwrap();
    }
}

fn make_gb(rom: &str) -> Box<Gb> {
    let mut result = new_gb("", rom, true, false, false, false).expect("new_gb");
    post_init(&mut result);
    result
}

thread_local! {
    static traceRemaining: Cell<isize> = const { Cell::new(0) };
}

fn main() {
    let mut pos: Vec<String> = Vec::new();
    let mut traceN: isize = 0;
    for a in std::env::args().skip(1) {
        if let Some(v) = a.strip_prefix("--trace=") {
            traceN = v.parse().unwrap();
        } else if a.starts_with("--") {
        } else {
            pos.push(a);
        }
    }
    if pos.len() < 4 {
        println!("usage: gb_linkroom <rom1> <rom2> <frames> <shotdir> [--trace=N]");
        std::process::exit(1);
    }
    let rom1 = pos[0].clone();
    let rom2 = pos[1].clone();
    let frames: isize = pos[2].parse().unwrap();
    let shotdir = pos[3].clone();
    std::fs::create_dir_all(&shotdir).expect("createDir");
    traceRemaining.set(traceN);

    let mut link = new_gb_link(vec![make_gb(&rom1), make_gb(&rom2)]);

    #[cfg(feature = "gbLinkTrace")]
    {
        let hook: GbTransferHook = Box::new(|master, master_out, slave_out, slave_sc, slave_got_irq| {
            if traceRemaining.get() > 0 {
                traceRemaining.set(traceRemaining.get() - 1);
                println!(
                    "xfer m={} m_out={:02X} s_out={:02X} s_sc={:02X} s_irq={}",
                    master, master_out, slave_out, slave_sc, slave_got_irq
                );
            }
        });
        onGbTransfer.with(|h| *h.borrow_mut() = Some(hook));
    }

    // hSerialConnectionStatus ($FFCB): 0xFF not established, 0x01 external
    // clock, 0x02 internal clock. hSerialReceive ($FFCE): last byte received.
    let hram = |link: &GbLink, c: usize, addr16: usize| -> u8 { link.cores[c].memory.hram[addr16 - 0xFF80] };
    let mut lastStatus = [0u8, 0];
    let mut lastTransfers: isize = 0;
    let mut stalledFrames: isize = 0;
    let skew = std::env::var("GB_INPUT_SKEW").map(|v| v.len() > 0).unwrap_or(false);
    for f in 0..frames {
        // Mash A on both cores. With GB_INPUT_SKEW, core 1's mash is
        // phase-shifted so the two cores don't press identically.
        for c in 0..=1usize {
            let ph = if c == 1 && skew { f + 11 } else { f };
            handle_input(&mut link.cores[c], Input::A, (ph % 24) < 8);
        }
        step_frame_link(&mut link);
        for c in 0..=1usize {
            let st = hram(&link, c, 0xFFCB);
            if st != lastStatus[c] {
                println!(
                    "frame {} core {} connStatus {:02X} -> {:02X} (recv={:02X})",
                    f,
                    c,
                    lastStatus[c],
                    st,
                    hram(&link, c, 0xFFCE)
                );
                lastStatus[c] = st;
            }
        }
        if link.transfers != lastTransfers {
            lastTransfers = link.transfers;
            stalledFrames = 0;
        } else {
            stalledFrames += 1;
        }
        if f % 120 == 0 {
            for c in 0..=1usize {
                write_ppm(
                    &Path::new(&shotdir).join(format!("c{}_f{:0>5}.ppm", c, f)),
                    &link.cores[c].ppu.framebuffer,
                );
            }
            println!("frame {}: transfers={} (stalled {}f)", f, link.transfers, stalledFrames);
        }
    }
    for c in 0..=1usize {
        write_ppm(&Path::new(&shotdir).join(format!("c{}_final.ppm", c)), &link.cores[c].ppu.framebuffer);
    }
    println!("DONE: {} total transfers over the cable", link.transfers);
    #[cfg(feature = "gbLinkTrace")]
    {
        println!(
            "both-internal (peer also clocking) transfers: {} of {}",
            bothInternalCount.get(),
            link.transfers
        );
    }
}
