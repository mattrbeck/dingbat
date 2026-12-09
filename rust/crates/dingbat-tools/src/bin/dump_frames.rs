//! Port of tools/filtershot/dump_frames.nim: dump raw BGR555 frames from a
//! headless run (and, with a panel, the LCD-response frame) for
//! tools/filtershot/render.mjs.
//!
//!   dump_frames <rom(.gb|.gbc|.gba)> <outprefix> <script> <shots> [panel]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::lcd_response::{LcdResponse, active, apply, parse_panel, set_panel};
use dingbat_core::common::test_output::new_test_output;
use dingbat_core::{gb, gba};
use dingbat_tools::nimstd::*;

fn write_raw(path: &str, buf: &[u16], pixels: usize) {
    let mut f: Vec<u8> = Vec::with_capacity(pixels * 2);
    for &p in &buf[..pixels] {
        f.extend_from_slice(&p.to_le_bytes());
    }
    write_file(path, &f);
}

fn shot_path(prefix: &str, frame: isize, ghost: bool) -> String {
    format!("{}.f{:0>4}{}.rgb555", prefix, frame.to_string(), if ghost { ".ghost" } else { "" })
}

/// One loop body for both cores; the response model advances every frame.
macro_rules! run {
    ($emu:expr, $core:ident, $w:expr, $h:expr, $max_frame:expr, $script:expr, $shots:expr, $resp:expr, $prefix:expr) => {
        for f in 0..=$max_frame {
            for ev in $script.iter() {
                if ev.0 == f {
                    $core::handle_input(&mut $emu, ev.1, ev.2);
                }
            }
            $core::step_frame(&mut $emu);
            let clean: &[u16] = &$emu.ppu.framebuffer;
            let is_active = active(&$resp); // apply does not change the panel
            let ghost = apply(&mut $resp, clean, $w * $h); // == clean when the panel is off
            if $shots.contains(&f) {
                write_raw(&shot_path($prefix, f, false), clean, ($w * $h) as usize);
                if is_active {
                    write_raw(&shot_path($prefix, f, true), ghost, ($w * $h) as usize);
                }
            }
        }
    };
}

fn main() {
    dingbat_tools::nimstd::install_local_zone_offset();
    let args = command_line_params();
    if !(4..=5).contains(&args.len()) {
        println!("usage: dump_frames <rom> <outprefix> <script> <shots> [panel]");
        std::process::exit(2);
    }
    let rom_path = &args[0];
    let prefix = &args[1];
    let script = parse_script(&args[2]);
    let mut shots: Vec<isize> = Vec::new();
    for tok in args[3].split(',') {
        if tok.len() > 0 {
            shots.push(parse_int(tok));
        }
    }
    let panel_arg = if args.len() > 4 { args[4].clone() } else { "off".to_string() };
    let mut max_frame: isize = 0;
    for &s in &shots {
        max_frame = max_frame.max(s);
    }
    let mut resp = LcdResponse::default();

    if rom_path.to_ascii_lowercase().ends_with(".gba") {
        let mut emu = or_die(gba::new_gba("", rom_path, false, true, false));
        emu.test_output = Some(Box::new(new_test_output()));
        or_die(gba::post_init(&mut emu));
        set_panel(&mut resp, parse_panel(&panel_arg, true, false, false), 0.0);
        println!("240 160");
        run!(emu, gba, 240isize, 160isize, max_frame, script, shots, resp, prefix);
    } else {
        let mut emu = or_die(gb::new_gb("", rom_path, true, false, false, false));
        gb::post_init(&mut emu);
        let cgb = emu.cgb_enabled;
        set_panel(&mut resp, parse_panel(&panel_arg, false, cgb, false), 0.0);
        println!("160 144");
        run!(emu, gb, 160isize, 144isize, max_frame, script, shots, resp, prefix);
    }
}
