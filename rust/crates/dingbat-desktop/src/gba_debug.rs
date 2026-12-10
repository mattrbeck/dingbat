//! gba_debug.nim: the GBA's Video, IO Registers, Scheduler and
//! Experimental Settings windows.
// PORT: GbaDebug.gba (the app's core) is not a field: the procs that read it
// take `gba: &mut Gba` after the object (DESKTOP_SPLIT.md rule 4).
#![forbid(unsafe_code)]

use dingbat_core::common::scheduler::*;
use dingbat_core::gba::*;

use crate::sys::imgui::*;
use crate::util::*;

#[derive(Clone, Default)]
pub struct GbaDebug {
    pub video_window: bool,
    pub io_window: bool,
    pub sched_window: bool,
    pub exp_window: bool,
}

pub fn new_gba_debug() -> GbaDebug {
    GbaDebug::default()
}

pub fn render_menu_items(d: &mut GbaDebug) {
    let _ = igMenuItem_BoolPtr("Video", None, &mut d.video_window, true);
    let _ = igMenuItem_BoolPtr("IO Registers", None, &mut d.io_window, true);
    let _ = igMenuItem_BoolPtr("Scheduler", None, &mut d.sched_window, true);
    let _ = igMenuItem_BoolPtr("Experimental Settings", None, &mut d.exp_window, true);
}

fn render_palettes(d: &mut GbaDebug, gba: &mut Gba) {
    if igBeginTabItem("Palettes", None, 0) {
        // PORT: Nim views pram as UncheckedArray[uint16]: little-endian pairs.
        let pram = &gba.ppu.pram;
        let flags = ImGuiColorEditFlags_NoAlpha as i32
            | ImGuiColorEditFlags_NoPicker as i32
            | ImGuiColorEditFlags_NoOptions as i32
            | ImGuiColorEditFlags_NoInputs as i32
            | ImGuiColorEditFlags_NoLabel as i32
            | ImGuiColorEditFlags_NoSidePreview as i32
            | ImGuiColorEditFlags_NoDragDrop as i32
            | ImGuiColorEditFlags_NoBorder as i32;
        igPushStyleVar_Vec2(ImGuiStyleVar_ItemSpacing as i32, ImVec2 { x: 0.0, y: 0.0 });
        for palette_set in 0..2usize {
            igBeginGroup();
            for row in 0..16usize {
                for col in 0..16usize {
                    let i = palette_set * 256 + row * 16 + col;
                    let c = u16::from_le_bytes([pram[i * 2], pram[i * 2 + 1]]);
                    let r = (c & 0x1Fu16) as f32 / 31.0f32;
                    let g = ((c >> 5) & 0x1Fu16) as f32 / 31.0f32;
                    let b = ((c >> 10) & 0x1Fu16) as f32 / 31.0f32;
                    let col_vec = ImVec4 { x: r, y: g, z: b, w: 1.0f32 };
                    let _ = igColorButton("", col_vec, flags, ImVec2 { x: ui_px(10.0), y: ui_px(10.0) });
                    if col < 15 {
                        igSameLine(0.0, -1.0);
                    }
                }
            }
            igEndGroup();
            if palette_set == 0 {
                igSameLine(0.0, ui_px(4.0));
            }
        }
        igPopStyleVar(1);
        igEndTabItem();
    }
}

fn render_layers(d: &mut GbaDebug, gba: &mut Gba) {
    if igBeginTabItem("Layers", None, 0) {
        igTextUnformatted("Debug visibility (display only; emulation unaffected)");
        const names: [&str; 5] = ["BG0", "BG1", "BG2", "BG3", "OBJ"];
        for i in 0..=4 {
            let mut shown = ((gba.ppu.debug_layer_mask >> i) & 1) != 0;
            if igCheckbox(names[i], &mut shown) {
                gba.ppu.debug_layer_mask = gba.ppu.debug_layer_mask ^ (1u16 << i);
                // Re-composite now so the toggle shows while paused.
                rerender_frame(gba);
            }
        }
        igEndTabItem();
    }
}

fn tx(s: &str) {
    igTextUnformatted(s);
}

fn onoff(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

fn layer_bits_str(bits: u16) -> String {
    const names: [&str; 5] = ["BG0", "BG1", "BG2", "BG3", "OBJ"];
    let mut result = String::new();
    for i in 0..=4 {
        if ((bits >> i) & 1) != 0 {
            if result.len() > 0 {
                result.push(' ');
            }
            result.push_str(names[i]);
        }
    }
    if result.len() == 0 {
        result = "none".to_string();
    }
    result
}

fn irq_bits_str(v: u16) -> String {
    const names: [&str; 14] = [
        "VBlank", "HBlank", "VCount", "Timer0", "Timer1", "Timer2", "Timer3", "Serial", "DMA0", "DMA1", "DMA2", "DMA3",
        "Keypad", "GamePak",
    ];
    let mut result = String::new();
    for i in 0..names.len() {
        if ((v >> i) & 1) != 0 {
            if result.len() > 0 {
                result.push(' ');
            }
            result.push_str(names[i]);
        }
    }
    if result.len() == 0 {
        result = "none".to_string();
    }
    result
}

fn render_io_display(d: &mut GbaDebug, gba: &mut Gba) {
    let ppu = &gba.ppu;
    let dc = ppu.dispcnt;
    tx(&(format!("DISPCNT  {:04X}  mode {}, frame {}, ", dc.to_u16(), dc.bg_mode(), dc.display_frame_select() as u16)
        + &format!("forced blank {}, obj {}D", onoff(dc.forced_blank()), if dc.obj_mapping_1d() { '1' } else { '2' })));
    tx(&format!("  layers: {}", layer_bits_str(dc.default_enable_bits() as u16)));
    let mut wins = String::new();
    if dc.window_0_display() {
        wins.push_str(" win0");
    }
    if dc.window_1_display() {
        wins.push_str(" win1");
    }
    if dc.obj_window_display() {
        wins.push_str(" objwin");
    }
    if wins.len() == 0 {
        wins = " none".to_string();
    }
    tx(&format!("  windows:{}", wins));
    let ds = ppu.dispstat;
    tx(&(format!("DISPSTAT {:04X}  vblank {}, hblank {}, ", ds.to_u16(), onoff(ds.vblank()), onoff(ds.hblank()))
        + &format!("vcounter {}", onoff(ds.vcounter()))));
    let mut irqs = String::new();
    if ds.vblank_irq_enable() {
        irqs.push_str(" vblank");
    }
    if ds.hblank_irq_enable() {
        irqs.push_str(" hblank");
    }
    if ds.vcounter_irq_enable() {
        irqs.push_str(" vcounter");
    }
    if irqs.len() == 0 {
        irqs = " none".to_string();
    }
    tx(&format!("  IRQ enables:{}  lyc={}", irqs, ds.vcount_setting()));
    tx(&format!("VCOUNT   {:>4}", ppu.vcount));
}

fn render_io_backgrounds(d: &mut GbaDebug, gba: &mut Gba) {
    let ppu = &gba.ppu;
    for bg in 0..=3usize {
        let cnt = ppu.bgcnt[bg];
        tx(&(format!(
            "BG{}CNT {:04X}  prio {}, char {}, ",
            bg,
            cnt.to_u16(),
            cnt.priority(),
            cnt.character_base_block()
        ) + &format!("screen {}, {}bpp, ", cnt.screen_base_block(), if cnt.color_mode_8bpp() { 8 } else { 4 })
            + &format!("size {}", cnt.screen_size())
            + (if cnt.mosaic() { ", mosaic" } else { "" })));
        tx(&format!("  HOFS {:>3}  VOFS {:>3}", ppu.bghofs[bg].offset(), ppu.bgvofs[bg].offset()));
    }
}

fn render_io_blending(d: &mut GbaDebug, gba: &mut Gba) {
    let ppu = &gba.ppu;
    let bld = ppu.bldcnt.to_u16();
    const modes: [&str; 4] = ["none", "alpha", "brighten", "darken"];
    tx(&format!("BLDCNT   {:04X}  mode {}", bld, modes[ppu.bldcnt.blend_mode() as usize]));
    const targets: [&str; 6] = ["BG0", "BG1", "BG2", "BG3", "OBJ", "BD"];
    let mut first = String::new();
    let mut second = String::new();
    for i in 0..=5 {
        if ((bld >> i) & 1) != 0 {
            if first.len() > 0 {
                first.push(' ');
            }
            first.push_str(targets[i]);
        }
        if ((bld >> (i + 8)) & 1) != 0 {
            if second.len() > 0 {
                second.push(' ');
            }
            second.push_str(targets[i]);
        }
    }
    if first.len() == 0 {
        first = "none".to_string();
    }
    if second.len() == 0 {
        second = "none".to_string();
    }
    tx(&format!("  1st: {}", first));
    tx(&format!("  2nd: {}", second));
    tx(&(format!("BLDALPHA {:04X}  eva {}, ", ppu.bldalpha.to_u16(), ppu.bldalpha.eva_coefficient())
        + &format!("evb {}", ppu.bldalpha.evb_coefficient())));
    tx(&format!("BLDY     {:04X}  evy {}", ppu.bldy.to_u16(), ppu.bldy.evy_coefficient()));
}

fn render_io_windows(d: &mut GbaDebug, gba: &mut Gba) {
    let ppu = &gba.ppu;
    tx(&format!(
        "WIN0  x {:>3}..{:>3}  y {:>3}..{:>3}",
        ppu.win0h.x1(),
        ppu.win0h.x2(),
        ppu.win0v.y1(),
        ppu.win0v.y2()
    ));
    tx(&format!(
        "WIN1  x {:>3}..{:>3}  y {:>3}..{:>3}",
        ppu.win1h.x1(),
        ppu.win1h.x2(),
        ppu.win1v.y1(),
        ppu.win1v.y2()
    ));
    let wi = ppu.winin;
    tx(&format!("WININ  {:04X}", wi.to_u16()));
    tx(&(format!("  win0: {}", layer_bits_str(wi.window_0_enable_bits() as u16))
        + (if wi.window_0_color_special_effect() { " +effect" } else { "" })));
    tx(&(format!("  win1: {}", layer_bits_str(wi.window_1_enable_bits() as u16))
        + (if wi.window_1_color_special_effect() { " +effect" } else { "" })));
    let wo = ppu.winout;
    tx(&format!("WINOUT {:04X}", wo.to_u16()));
    tx(&(format!("  outside: {}", layer_bits_str(wo.outside_enable_bits() as u16))
        + (if wo.outside_color_special_effect() { " +effect" } else { "" })));
    tx(&(format!("  objwin:  {}", layer_bits_str(wo.obj_window_enable_bits() as u16))
        + (if wo.obj_window_color_special_effect() { " +effect" } else { "" })));
}

fn render_io_timers(d: &mut GbaDebug, gba: &mut Gba) {
    const freqs: [&str; 4] = ["F/1", "F/64", "F/256", "F/1024"];
    for n in 0..=3usize {
        // Read through the IO handler so the counter reflects elapsed cycles.
        let base = 0x100u32 + n as u32 * 4;
        let count = (timer_read(gba, base) as u16) | ((timer_read(gba, base + 1) as u16) << 8);
        let tim = &gba.timer;
        let cnt = tim.tmcnt[n];
        let mut flags = (if cnt.cascade() { "cascade" } else { freqs[cnt.frequency() as usize] }).to_string();
        if cnt.irq_enable() {
            flags.push_str(" irq");
        }
        flags.push_str(if cnt.enable() { " ENABLED" } else { " off" });
        tx(&format!("TM{}  count {:04X}  reload {:04X}  ctrl {:04X}  {}", n, count, tim.tmd[n], cnt.to_u16(), flags));
    }
}

fn render_io_dma(d: &mut GbaDebug, gba: &mut Gba) {
    let dma = &gba.dma;
    const timings: [&str; 4] = ["immediate", "vblank", "hblank", "special"];
    for n in 0..=3usize {
        let cnt = dma.dmacnt_h[n];
        tx(&(format!("DMA{}  src {:08X}  dst {:08X}  ", n, dma.dmasad[n], dma.dmadad[n])
            + &format!("count {:04X}  ctrl {:04X}", dma.dmacnt_l[n], cnt.to_u16())));
        if cnt.enable() {
            let mut flags =
                format!("{}, {}-bit", timings[cnt.start_timing() as usize], if cnt.xfer_type() == 1 { 32 } else { 16 });
            if cnt.repeat() {
                flags.push_str(", repeat");
            }
            if cnt.irq_enable() {
                flags.push_str(", irq");
            }
            tx(&format!("  ENABLED: {}  (cur src {:08X} dst {:08X})", flags, dma.src[n], dma.dst[n]));
        }
    }
}

fn render_io_interrupts(d: &mut GbaDebug, gba: &mut Gba) {
    let intr = &gba.interrupts;
    let ie_v = intr.reg_ie.to_u16();
    let if_v = intr.reg_if.to_u16();
    tx(&format!("IME {}", onoff(intr.ime)));
    tx(&format!("IE  {:04X}  {}", ie_v, irq_bits_str(ie_v)));
    tx(&format!("IF  {:04X}  {}", if_v, irq_bits_str(if_v)));
}

fn render_io_keypad(d: &mut GbaDebug, gba: &mut Gba) {
    let ki = gba.keypad.keyinput;
    let v = ki.to_u16();
    const names: [&str; 10] = ["A", "B", "Select", "Start", "Right", "Left", "Up", "Down", "R", "L"];
    let mut pressed = String::new();
    for i in 0..names.len() {
        if ((v >> i) & 1) == 0 {
            // active low
            if pressed.len() > 0 {
                pressed.push(' ');
            }
            pressed.push_str(names[i]);
        }
    }
    if pressed.len() == 0 {
        pressed = "none".to_string();
    }
    tx(&format!("KEYINPUT {:04X}  pressed: {}", v, pressed));
}

fn render_io_window(d: &mut GbaDebug, gba: &mut Gba) {
    let _ = igBegin("IO Registers", Some(&mut d.io_window), 0);
    let header_flags = ImGuiTreeNodeFlags_DefaultOpen as i32;
    if igCollapsingHeader_TreeNodeFlags("Display", header_flags) {
        render_io_display(d, gba);
    }
    if igCollapsingHeader_TreeNodeFlags("Backgrounds", header_flags) {
        render_io_backgrounds(d, gba);
    }
    if igCollapsingHeader_TreeNodeFlags("Blending", 0) {
        render_io_blending(d, gba);
    }
    if igCollapsingHeader_TreeNodeFlags("Windows", 0) {
        render_io_windows(d, gba);
    }
    if igCollapsingHeader_TreeNodeFlags("Timers", 0) {
        render_io_timers(d, gba);
    }
    if igCollapsingHeader_TreeNodeFlags("DMA", 0) {
        render_io_dma(d, gba);
    }
    if igCollapsingHeader_TreeNodeFlags("Interrupts", 0) {
        render_io_interrupts(d, gba);
    }
    if igCollapsingHeader_TreeNodeFlags("Keypad", 0) {
        render_io_keypad(d, gba);
    }
    igEnd();
}

pub fn render_windows(d: &mut GbaDebug, gba: &mut Gba) {
    if d.video_window {
        let _ = igBegin("Video", Some(&mut d.video_window), 0);
        if igBeginTabBar("VideoTabBar", 0) {
            render_palettes(d, gba);
            render_layers(d, gba);
            igEndTabBar();
        }
        igEnd();
    }

    if d.io_window {
        render_io_window(d, gba);
    }

    if d.sched_window {
        let _ = igBegin("Scheduler", Some(&mut d.sched_window), 0);
        let cycles = gba.scheduler.cycles;
        igText(&format!("Total cycles: {}", cycles));
        if igBeginTable("SchedulerTable", 2, 0, ImVec2 { x: 0.0, y: 0.0 }, 0.0) {
            igTableSetupColumn("Cycles", 0, 0.0, 0);
            igTableSetupColumn("Type", 0, 0.0, 0);
            igTableHeadersRow();
            for ev in gba.scheduler.events() {
                igTableNextRow(0, 0.0);
                let _ = igTableSetColumnIndex(0);
                let delta = if ev.cycles >= cycles { ev.cycles - cycles } else { 0 as CycleCount };
                igText(&format!("{}", delta));
                let _ = igTableSetColumnIndex(1);
                igTextUnformatted(&format!("{:?}", ev.kind));
            }
            igEndTable();
        }
        igEnd();
    }

    if d.exp_window {
        let _ = igBegin("Experimental Settings", Some(&mut d.exp_window), 0);
        let _ = igCheckbox("Attempt waitloop detection", &mut gba.cpu.attempt_waitloop_detection);
        let _ = igCheckbox("Cache waitloop results", &mut gba.cpu.cache_waitloop_results);
        let elapsed = gba.scheduler.cycles - gba.frame_start_cycles;
        let progress = elapsed as f32 / 280896.0f32;
        igProgressBar(progress, ImVec2 { x: 0.0, y: 0.0 }, None);
        igEnd();
    }
}
