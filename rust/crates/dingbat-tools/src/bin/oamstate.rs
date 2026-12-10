//! Port of tools/gbppu/oamstate.nim: dump OAM, the OAM DMA unit's state, the
//! object registers and a few tile bitmaps after running a ROM.
//!
//!     oamstate <rom> [frames] [model] [tiles..]
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::gb::*;
use dingbat_tools::nimstd::*;

fn main() {
    let args = command_line_params();
    if args.len() < 1 {
        println!("usage: oamstate <rom> [frames] [model]");
        std::process::exit(1);
    }
    let frames = if args.len() > 1 { parse_int(&args[1]) } else { 120 };
    let model = if args.len() > 2 { args[2].clone() } else { "mgb".to_string() };
    let mut emu = or_die(new_gb("", &args[0], true, false, false, false));
    let (rev, _) = gb_revision_from_name(&model);
    gb_set_revision(&mut emu, rev);
    post_init(&mut emu);
    for _ in 0..frames {
        step_frame(&mut emu);
    }

    let mem = &emu.memory;
    println!("model={} frames={}", model, frames);
    println!("  cpu.halted      = {}", emu.cpu.halted);
    println!("  dma_position    = 0x{:02X}   (>0xA0 means finished)", mem.dma_position);
    println!("  dma_busy        = {}", mem.dma_busy);
    println!("  requested_oam_dma = {}", mem.requested_oam_dma);
    println!("  current_dma_source = 0x{:04X}", mem.current_dma_source as isize);
    let mut line = "  OAM[00..0F]     =".to_string();
    for i in 0..16 {
        line.push_str(&format!(" {:02X}", emu.ppu.sprite_table[i]));
    }
    println!("{}", line);
    println!(
        "  LCDC = 0x{:02X}   BGP = {:?}   OBP0 = {:?}   OBP1 = {:?}",
        emu.ppu.lcd_control, emu.ppu.bgp, emu.ppu.obp0, emu.ppu.obp1
    );
    let tiles: Vec<String> = if args.len() > 3 {
        args[3..].to_vec()
    } else {
        vec!["0x30".to_string(), "0x38".to_string(), "0x3A".to_string()]
    };
    for t in &tiles {
        let n = parse_hex_int(&t.replace("0x", ""));
        let mut rows: Vec<String> = Vec::new();
        for r in 0..8 {
            let lo = emu.ppu.vram[0][(n * 16 + r * 2) as usize];
            let hi = emu.ppu.vram[0][(n * 16 + r * 2 + 1) as usize];
            let mut s = String::new();
            for b in (0..=7).rev() {
                let v = ((lo >> b) & 1) | (((hi >> b) & 1) << 1);
                s.push(if v == 0 { '.' } else { (b'0' + v) as char });
            }
            rows.push(s);
        }
        println!("  tile 0x{:02X}        = {}", n, rows.join("  "));
    }
}
