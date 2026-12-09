//! gb_debug.nim: the Game Boy's Palettes, Tiles and BG Maps windows.
// PORT: GbDebug.gb (the app's core) is not a field: the procs that read it
// take `gb: &mut Gb` after the object (DESKTOP_SPLIT.md rule 4).
#![forbid(unsafe_code)]

use dingbat_core::gb::*;

use crate::presenter as pr;
use crate::sys::imgui::*;
use crate::util::*;

#[derive(Clone, Default)]
pub struct GbDebug {
    pub palette_window: bool,
    pub tiles_window: bool,
    pub bgmap_window: bool,
    pub tiles_tex: u64, // ImTextureIDs, 0 = none
    pub bgmap_tex: u64,
    pub tiles_buf: Vec<u32>,
    pub bgmap_buf: Vec<u32>,
}

pub fn new_gb_debug() -> GbDebug {
    GbDebug::default()
}

pub fn any_window_open(d: &GbDebug) -> bool {
    d.palette_window || d.tiles_window || d.bgmap_window
}

pub fn render_menu_items(d: &mut GbDebug) {
    let _ = igMenuItem_BoolPtr("Palettes", None, &mut d.palette_window, true);
    let _ = igMenuItem_BoolPtr("Tiles", None, &mut d.tiles_window, true);
    let _ = igMenuItem_BoolPtr("BG Maps", None, &mut d.bgmap_window, true);
}

const SWATCH_FLAGS: i32 = ImGuiColorEditFlags_NoAlpha as i32 |
    ImGuiColorEditFlags_NoPicker as i32 |
    ImGuiColorEditFlags_NoOptions as i32 |
    ImGuiColorEditFlags_NoInputs as i32 |
    ImGuiColorEditFlags_NoLabel as i32 |
    ImGuiColorEditFlags_NoSidePreview as i32 |
    ImGuiColorEditFlags_NoDragDrop as i32;

fn pram_color(pram: &[u8; 64], idx: isize) -> u16 {
    // Little-endian BGR555 pairs, red in the low 5 bits.
    (pram[(idx * 2) as usize] as u16) | ((pram[(idx * 2 + 1) as usize] as u16) << 8)
}

fn swatch(c: u16, id: i32) {
    let col = ImVec4 {
        x: (c & 0x1Fu16) as f32 / 31.0f32,
        y: ((c >> 5) & 0x1Fu16) as f32 / 31.0f32,
        z: ((c >> 10) & 0x1Fu16) as f32 / 31.0f32,
        w: 1.0f32,
    };
    // An empty desc_id hashes to the window's own ID and trips an ImGui assert.
    igPushID_Int(id);
    let _ = igColorButton("##swatch", col, SWATCH_FLAGS, ImVec2 { x: ui_px(18.0), y: ui_px(18.0) });
    igPopID();
}

fn dmg_palette_row(label: &str, reg: [u8; 4], pram: &[u8; 64], id_base: i32) {
    igTextUnformatted(label);
    igSameLine(ui_px(56.0), -1.0);
    for i in 0..=3 {
        swatch(pram_color(pram, reg[i] as isize), id_base + i as i32);
        igSameLine(0.0, ui_px(2.0));
    }
    igText(&format!("= {:02X}", ppu_palette_from_array(reg) as u32));
}

fn cgb_palette_grid(title: &str, pram: &[u8; 64], id_base: i32) {
    igBeginGroup();
    igTextUnformatted(title);
    for p in 0..=7isize {
        igText(&format!("{}", p as i32));
        igSameLine(ui_px(24.0), -1.0);
        for c in 0..=3isize {
            swatch(pram_color(pram, p * 4 + c), id_base + (p * 4 + c) as i32);
            if c < 3 {
                igSameLine(0.0, ui_px(2.0));
            }
        }
    }
    igEndGroup();
}

fn render_palette_window(d: &mut GbDebug, gb: &mut Gb) {
    // igBegin is false while collapsed; igEnd is still required.
    if igBegin("Palettes", Some(&mut d.palette_window), 0) {
        let ppu = &gb.ppu;
        if gb.cgb_enabled {
            cgb_palette_grid("Background", &ppu.pram, 0);
            igSameLine(0.0, ui_px(24.0));
            cgb_palette_grid("Objects", &ppu.obj_pram, 32);
        } else {
            dmg_palette_row("BGP", ppu.bgp, &ppu.pram, 0);
            dmg_palette_row("OBP0", ppu.obp0, &ppu.obj_pram, 4);
            dmg_palette_row("OBP1", ppu.obp1, &ppu.obj_pram, 8);
        }
    }
    igEnd();
}

fn upload_texture(tex: &mut u64, buf: &[u32], w: isize, h: isize) {
    pr::ui_texture(tex, buf, w, h, false, false);
}

fn debug_image(tex: u64, w: f32, h: f32) {
    pr::ui_nearest_begin();
    igImage(ImTextureRef { _TexData: std::ptr::null_mut(), _TexID: tex as ImTextureID },
            ImVec2 { x: w, y: h }, ImVec2 { x: 0.0, y: 0.0 }, ImVec2 { x: 1.0, y: 1.0 });
    pr::ui_nearest_end();
}

fn bgr555_to_rgba8(c: u16) -> u32 {
    let r = ((c as u32) & 0x1F) * 255 / 31;
    let g = (((c as u32) >> 5) & 0x1F) * 255 / 31;
    let b = (((c as u32) >> 10) & 0x1F) * 255 / 31;
    0xFF000000u32 | (b << 16) | (g << 8) | r
}

const DMG_GREYS: [u32; 4] = [0xFFFFFFFFu32, 0xFFAAAAAAu32, 0xFF555555u32, 0xFF000000u32];

fn shade_rgba(gb: &Gb, color: u8) -> u32 {
    // CGB tiles have no single palette, so show the raw index as a grey ramp.
    if gb.cgb_enabled {
        DMG_GREYS[color as usize]
    } else {
        DMG_GREYS[gb.ppu.bgp[color as usize] as usize]
    }
}

const TILE_COLS: isize = 16;
const TILE_ROWS: isize = 24; // 384 tiles per bank

/// The tile and map views' magnification: 2x at 100%, kept a whole number
/// at other UI scales so every pixel stays the same size.
fn zoom() -> f32 {
    1f32.max((2.0 * ui_scale()).round())
}

fn build_tiles(d: &mut GbDebug, gb: &mut Gb) -> (isize, isize) {
    let banks = if gb.cgb_enabled { 2 } else { 1 };
    let w = TILE_COLS * 8 * banks;
    let h = TILE_ROWS * 8;
    if d.tiles_buf.len() as isize != w * h {
        d.tiles_buf.resize((w * h) as usize, 0);
    }
    for bank in 0..banks {
        for t in 0..TILE_COLS * TILE_ROWS {
            let px = (t % TILE_COLS) * 8 + bank * TILE_COLS * 8;
            let py = (t / TILE_COLS) * 8;
            for row in 0..8isize {
                let b1 = gb.ppu.vram[bank as usize][(t * 16 + row * 2) as usize];
                let b2 = gb.ppu.vram[bank as usize][(t * 16 + row * 2 + 1) as usize];
                for col in 0..8isize {
                    let shift = 7 - col;
                    let color = (((b2 >> shift) & 1) << 1) | ((b1 >> shift) & 1);
                    d.tiles_buf[((py + row) * w + px + col) as usize] = shade_rgba(gb, color);
                }
            }
        }
    }
    (w, h)
}

fn render_tiles_window(d: &mut GbDebug, gb: &mut Gb) {
    if igBegin("Tiles", Some(&mut d.tiles_window), 0) {
        let (w, h) = build_tiles(d, gb);
        upload_texture(&mut d.tiles_tex, &d.tiles_buf, w, h);
        if gb.cgb_enabled {
            igTextUnformatted("Bank 0");
            igSameLine((TILE_COLS * 8) as f32 * zoom() + ui_px(8.0), -1.0);
            igTextUnformatted("Bank 1");
        }
        debug_image(d.tiles_tex, w as f32 * zoom(), h as f32 * zoom());
    }
    igEnd();
}

const MAP_PX: isize = 256;

fn build_bg_map(d: &mut GbDebug, gb: &mut Gb, map_base: isize) {
    let ppu = &gb.ppu;
    let cgb = gb.cgb_enabled;
    if d.bgmap_buf.len() as isize != MAP_PX * MAP_PX {
        d.bgmap_buf.resize((MAP_PX * MAP_PX) as usize, 0);
    }
    let signed_mode = bg_window_tile_data(ppu) == 0;
    for ty in 0..32isize {
        for tx in 0..32isize {
            let tn_addr = (map_base + ty * 32 + tx) as usize;
            let raw = ppu.vram[0][tn_addr];
            let tile_ptr = if signed_mode { 0x1000 + (raw as i8) as isize * 16 } else { raw as isize * 16 };
            let attrs = if cgb { ppu.vram[1][tn_addr] } else { 0u8 };
            let bank = ((attrs >> 3) & 1) as usize;
            for row in 0..8isize {
                let y_row = if (attrs & 0x40) != 0 { 7 - row } else { row };
                let b1 = ppu.vram[bank][(tile_ptr + y_row * 2) as usize];
                let b2 = ppu.vram[bank][(tile_ptr + y_row * 2 + 1) as usize];
                for col in 0..8isize {
                    let shift = if (attrs & 0x20) != 0 { col } else { 7 - col };
                    let color = (((b2 >> shift) & 1) << 1) | ((b1 >> shift) & 1);
                    d.bgmap_buf[((ty * 8 + row) * MAP_PX + tx * 8 + col) as usize] =
                        if cgb {
                            bgr555_to_rgba8(pram_color(&ppu.pram, (attrs & 0b111) as isize * 4 + color as isize))
                        } else {
                            DMG_GREYS[ppu.bgp[color as usize] as usize]
                        };
                }
            }
        }
    }
}

fn outline_scroll_viewport(d: &mut GbDebug, gb: &mut Gb, img_pos: ImVec2) {
    // SCX/SCY viewport drawn wrapped: stamp the rect at the four wrap offsets
    // so the parts crossing the map edge reappear.
    let ppu = &gb.ppu;
    let side = MAP_PX as f32 * zoom();
    let img_max = ImVec2 { x: img_pos.x + side, y: img_pos.y + side };
    let dl = igGetWindowDrawList();
    let col = igGetColorU32_Vec4(ImVec4 { x: 1.0, y: 0.2, z: 0.2, w: 1.0 });
    ImDrawList_PushClipRect(dl, img_pos, img_max, true);
    for wx in 0..=1isize {
        for wy in 0..=1isize {
            let x0 = img_pos.x + (ppu.scx as f32 - (wx * MAP_PX) as f32) * zoom();
            let y0 = img_pos.y + (ppu.scy as f32 - (wy * MAP_PX) as f32) * zoom();
            let p0 = ImVec2 { x: x0, y: y0 };
            let p1 = ImVec2 { x: x0 + 160.0 * zoom(), y: y0 + 144.0 * zoom() };
            // imguin <= 1.92.4 orders AddRect params (rounding, flags, thickness)
            ImDrawList_AddRect(dl, p0, p1, col, 0.0, 0, ui_px(2.0));
        }
    }
    ImDrawList_PopClipRect(dl);
}

fn render_bg_map_tab(d: &mut GbDebug, gb: &mut Gb, label: &str, map_base: isize, is_bg_map: bool) {
    if igBeginTabItem(label, None, 0) {
        build_bg_map(d, gb, map_base);
        upload_texture(&mut d.bgmap_tex, &d.bgmap_buf, MAP_PX, MAP_PX);
        let mut img_pos = ImVec2 { x: 0.0, y: 0.0 };
        // imguin <= 1.92.4 uses a pOut out-param; the wrapper returns it
        let p = igGetCursorScreenPos();
        img_pos = ImVec2 { x: p.x, y: p.y };
        debug_image(d.bgmap_tex, MAP_PX as f32 * zoom(), MAP_PX as f32 * zoom());
        if is_bg_map {
            outline_scroll_viewport(d, gb, img_pos);
        }
        igEndTabItem();
    }
}

fn render_bgmap_window(d: &mut GbDebug, gb: &mut Gb) {
    if igBegin("BG Maps", Some(&mut d.bgmap_window), 0) {
        let bg_map_hi = bg_tile_map(&gb.ppu) != 0;
        igText(&format!("LCDC: BG map {}   window map {}   tile data {}",
                        if bg_map_hi { "0x9C00" } else { "0x9800" },
                        if window_tile_map(&gb.ppu) != 0 { "0x9C00" } else { "0x9800" },
                        if bg_window_tile_data(&gb.ppu) != 0 { "0x8000 (unsigned)" } else { "0x8800 (signed)" }));
        igText(&format!("SCX: {:3}  SCY: {:3}", gb.ppu.scx as i32, gb.ppu.scy as i32));
        if igBeginTabBar("BgMapTabBar", 0) {
            render_bg_map_tab(d, gb, "0x9800", 0x1800, !bg_map_hi);
            render_bg_map_tab(d, gb, "0x9C00", 0x1C00, bg_map_hi);
            igEndTabBar();
        }
    }
    igEnd();
}

pub fn render_windows(d: &mut GbDebug, gb: &mut Gb) {
    if d.palette_window {
        render_palette_window(d, gb);
    }
    if d.tiles_window {
        render_tiles_window(d, gb);
    }
    if d.bgmap_window {
        render_bgmap_window(d, gb);
    }
}
