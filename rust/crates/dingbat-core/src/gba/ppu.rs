//! Port of `src/dingbat/gba/ppu.nim`.

use super::*;

pub const SPRITE_PIXEL_DEFAULT: SpritePixel =
    SpritePixel { priority: 4, palette: 0, blends: false, window: false };

const SPRITE_TAKEN: isize = 0x40;

pub const SIZES: [[[isize; 2]; 4]; 3] = [
    [[8, 8], [16, 16], [32, 32], [64, 64]],
    [[16, 8], [32, 8], [32, 16], [64, 32]],
    [[8, 16], [8, 32], [16, 32], [32, 64]],
];

pub fn new_ppu(gba: &mut Gba) -> PPU {
    let mut result = PPU::default();
    result.framebuffer = vec![0u16; 0x9600];
    result.frame = 0;
    result.bg_enable_hist = 0xFFF;
    result.line_start_bg_bits = 0xF;
    result.bg_enable_cycle = [-1i32, -1, -1, -1];
    result.obj_list_dirty = true;
    result.dispcnt = DISPCNT::default();
    result.dispstat = DISPSTAT::default();
    result.vcount = 0;
    for i in 0..=3 {
        result.bgcnt[i] = BGCNT::default();
        result.bghofs[i] = BGOFS::default();
        result.bgvofs[i] = BGOFS::default();
    }
    for i in 0..=1 {
        result.bgaff[i][0] = BGAFF(0x100u16);
        result.bgaff[i][1] = BGAFF::default();
        result.bgaff[i][2] = BGAFF::default();
        result.bgaff[i][3] = BGAFF(0x100u16);
        result.bgref[i][0] = BGREF::default();
        result.bgref[i][1] = BGREF::default();
        result.bgref_int[i][0] = 0;
        result.bgref_int[i][1] = 0;
    }
    result.win0h = WINH::default();
    result.win1h = WINH::default();
    result.win0v = WINV::default();
    result.win1v = WINV::default();
    result.winin = WININ::default();
    result.winout = WINOUT::default();
    result.mosaic = MOSAIC::default();
    result.bldcnt = BLDCNT::default();
    result.bldalpha = BLDALPHA::default();
    result.bldy = BLDY::default();
    for i in 0..=239 {
        result.sprite_pixels[i] = SPRITE_PIXEL_DEFAULT;
    }
    result.render_dirty = true;
    result.debug_layer_mask = 0x1F;
    result.cont_bg_key = 0xFFFFFFFFu32;
    result.cont_regs_stale = true;
    result.cont_pram_key = 0xFFFFFFFFu32;
    result.cont_obj_key = -1;
    // PORT: start_line takes the machine: install, call, take back.
    gba.ppu = result;
    start_line(gba);
    core::mem::take(&mut gba.ppu)
}

pub fn skip_boot_phase(gba: &mut Gba) {
    const ENTRY_LINE: u16 = 126;
    const PIPELINE_REFILL: isize = 14;
    const ENTRY_LINE_POS: isize = 841 - PIPELINE_REFILL;
    gba.scheduler.clear(etPPUStartHBlank);
    gba.ppu.vcount = ENTRY_LINE;
    gba.ppu.line_start_cycle = gba.scheduler.cycles as i64 - ENTRY_LINE_POS as i64;
    gba.scheduler.schedule(960 - ENTRY_LINE_POS, etPPUStartHBlank);
}

pub const FB_EXIT_HOLD_LINES: u8 = 3u8;

pub fn contend_mask_update(gba: &mut Gba) {
    let on = CONTENTION
        && ((!gba.ppu.dispcnt.forced_blank() && gba.ppu.fb_hold == 0)
            || bit(gba.ppu.dispcnt.0, 12))
        && (gba.ppu.vcount < 160 || gba.ppu.vcount == 227);
    // PORT: always non-nil (Nim: `if ppu.gba.bus != nil`)
    for page in 5..=7 {
        gba.bus.contended[page] = on;
    }
}

pub fn bitmap(gba: &mut Gba) -> bool {
    gba.ppu.dispcnt.bg_mode() >= 3
}

pub const BG_ENABLE_LATCH_CYCLE: isize = 34;

#[inline]
pub fn latch_oam(gba: &mut Gba) {
    let ppu = &mut gba.ppu;
    if ppu.oam_view_stale {
        if ppu.oam_view[..0x400] != ppu.oam[..0x400] {
            ppu.render_dirty = true;
        }
        ppu.oam_view[..0x400].copy_from_slice(&ppu.oam[..0x400]);
        ppu.oam_view_stale = false;
        ppu.obj_list_dirty = true;
    }
}

#[inline]
pub fn latch_line_start(gba: &mut Gba) {
    let vc = gba.ppu.vcount;
    gba.ppu.line_start_cycle = gba.scheduler.cycles as i64;
    gba.ppu.line_start_bg_bits = (gba.ppu.dispcnt.0 >> 8) & 0xF;
    gba.ppu.bg_enable_cycle = [-1i32, -1, -1, -1];
    gba.ppu.bg_enable_hist =
        ((gba.ppu.bg_enable_hist << 4) | ((gba.ppu.dispcnt.0 >> 8) & 0xF)) & 0xFFF;
    if gba.ppu.fb_hold > 0 {
        gba.ppu.fb_hold -= 1;
        if gba.ppu.fb_hold == 0 {
            gba.ppu.cont_regs_stale = true;
            contend_mask_update(gba);
        }
    }
    if vc == gba.ppu.win0v.y1() {
        gba.ppu.win0_inside = true;
    }
    if vc == gba.ppu.win0v.y2() {
        gba.ppu.win0_inside = false;
    }
    if vc == gba.ppu.win1v.y1() {
        gba.ppu.win1_inside = true;
    }
    if vc == gba.ppu.win1v.y2() {
        gba.ppu.win1_inside = false;
    }
    if vc == 0 {
        let latches = gba.ppu.bg_enable_hist as u32
            | ((gba.ppu.win0_inside as u32) << 12)
            | ((gba.ppu.win1_inside as u32) << 13);
        if latches != gba.ppu.frame_start_latches {
            gba.ppu.frame_start_latches = latches;
            gba.ppu.render_dirty = true;
        }
    }
}

// PORT: dropped when defined(bgtrace)

pub fn start_line(gba: &mut Gba) {
    gba.scheduler.schedule(960, etPPUStartHBlank);
}

knob!(HBLANK_FLAG_DELAY: isize = 47);

knob!(PPU_IRQ_SYNC_DELAY: isize = 4);
knob!(VCOUNT_MATCH_DELAY: isize = 1);
knob!(HBLANK_IRQ_SYNC_DELAY: isize = PPU_IRQ_SYNC_DELAY);
knob!(LINE_IRQ_SYNC_DELAY: isize = PPU_IRQ_SYNC_DELAY + VCOUNT_MATCH_DELAY);
knob!(VBLANK_IRQ_SYNC_DELAY: isize = PPU_IRQ_SYNC_DELAY);

knob!(HBLANK_DMA_REQUEST_DELAY: isize = 2);
knob!(VBLANK_DMA_REQUEST_DELAY: isize = 2);

pub fn start_hblank(gba: &mut Gba) {
    if DMA_ACCESS_WINDOW {
        if (gba.ppu.vcount < 160 && armed(gba, 2)) || (gba.ppu.vcount == 159 && armed(gba, 1)) {
            if WL_QUIET_EVENTS {
                if (gba.bus.sync_bits & 2) == 0 {
                    gba.wl_unsafe = true;
                }
            }
            gba.bus.sync_bits = gba.bus.sync_bits | 2;
            if REFILL_WINDOW_SPLIT {
                gba.bus.window_closing = false;
            }
            gba.bus.fetch_page = 0xFFFFFFFFu32;
            gba.bus.fetch_key = 0xFFFFFFFFu32;
        }
    }
    gba.scheduler.schedule(272, etPPUEndHBlank);
    gba.scheduler.schedule(HBLANK_FLAG_DELAY, etPPUSetHBlankFlag);
    if IRQ_LAST_WAITS {
        if gba.ppu.dispstat.hblank_irq_enable() {
            window_ahead(gba, HBLANK_FLAG_DELAY);
        }
        let next = (gba.ppu.vcount as isize + 1) % 228;
        if (gba.ppu.dispstat.vblank_irq_enable() && next == 160)
            || (gba.ppu.dispstat.vcounter_irq_enable()
                && next == gba.ppu.dispstat.vcount_setting() as isize)
        {
            window_ahead(gba, 272);
        }
    }
    if gba.ppu.vcount < 160 {
        scanline(gba);
        for bg_num in 0..=1 {
            gba.ppu.bgref_int[bg_num][0] += gba.ppu.bgaff[bg_num][1].num() as i32;
            gba.ppu.bgref_int[bg_num][1] += gba.ppu.bgaff[bg_num][3].num() as i32;
        }
    }
    latch_oam(gba);
}

pub fn set_hblank_flag(gba: &mut Gba) {
    gba.ppu.dispstat.set_hblank(true);
    if gba.ppu.vcount < 160 {
        gba.scheduler.schedule(HBLANK_DMA_REQUEST_DELAY, etHDMARequest);
    }
    if gba.ppu.dispstat.hblank_irq_enable() {
        gba.interrupts.reg_if.set_hblank(true);
        schedule_interrupt_check(gba, HBLANK_IRQ_SYNC_DELAY);
    }
}

pub fn end_hblank(gba: &mut Gba) {
    gba.scheduler.schedule(0, etPPUStartLine);
    gba.ppu.dispstat.set_hblank(false);
    gba.ppu.vcount = ((gba.ppu.vcount as isize + 1) % 228) as u16;
    latch_line_start(gba);
    if gba.ppu.vcount == 160 || gba.ppu.vcount == 227 || gba.ppu.vcount == 0 {
        contend_mask_update(gba);
    }
    let vcount = gba.ppu.vcount;
    trigger_video_capture(gba, vcount);
    let vcounter = gba.ppu.vcount == gba.ppu.dispstat.vcount_setting();
    gba.ppu.dispstat.set_vcounter(vcounter);
    let mut raised_if = false;
    let mut irq_delay = LINE_IRQ_SYNC_DELAY;
    if gba.ppu.dispstat.vcounter_irq_enable() && gba.ppu.dispstat.vcounter() {
        gba.interrupts.reg_if.set_vcounter(true);
        raised_if = true;
    }
    if gba.ppu.vcount == 227 {
        gba.ppu.dispstat.set_vblank(false);
    } else if gba.ppu.vcount == 160 {
        gba.ppu.dispstat.set_vblank(true);
        // PORT: dropped when defined(dmacount)
        if VBLANK_DMA_REQUEST_DELAY > 0 {
            gba.scheduler.schedule(VBLANK_DMA_REQUEST_DELAY, etVDMARequest);
        } else {
            trigger_vdma(gba);
        }
        if gba.ppu.dispstat.vblank_irq_enable() {
            gba.interrupts.reg_if.set_vblank(true);
            raised_if = true;
            irq_delay = VBLANK_IRQ_SYNC_DELAY;
        }
        for bg_num in 0..=1 {
            for ref_num in 0..=1 {
                gba.ppu.bgref_int[bg_num][ref_num] = gba.ppu.bgref[bg_num][ref_num].num();
            }
        }
        draw(gba);
    }

    if raised_if {
        schedule_interrupt_check(gba, irq_delay);
    }
}

pub fn draw(gba: &mut Gba) {
    gba.ppu.frame += 1;
    // PORT: dropped when defined(bgtrace)
    gba.ppu.frame_static = gba.ppu.skip_render;
}

#[inline]
pub fn se_address(gba: &mut Gba, tx: isize, ty: isize, screen_size: isize) -> isize {
    let _ = gba;
    let mut n = tx + ty * 32;
    if tx >= 32 {
        n += 0x03E0;
    }
    if ty >= 32 && screen_size == 0b11 {
        n += 0x0400;
    }
    n
}

pub fn bgr16_blue(v: u16) -> u16 {
    bits_range(v, 0xA, 0xE)
}
pub fn bgr16_green(v: u16) -> u16 {
    bits_range(v, 0x5, 0x9)
}
pub fn bgr16_red(v: u16) -> u16 {
    bits_range(v, 0x0, 0x4)
}

pub fn new_bgr16(blue: isize, green: isize, red: isize) -> u16 {
    let b: u16 = if blue <= 0x1F { blue as u16 } else { 0x1Fu16 };
    let g: u16 = if green <= 0x1F { green as u16 } else { 0x1Fu16 };
    let r: u16 = if red <= 0x1F { red as u16 } else { 0x1Fu16 };
    (b << 10) | (g << 5) | r
}

pub fn bgr16_add(a: u16, b: u16) -> u16 {
    new_bgr16(
        bgr16_blue(a) as isize + bgr16_blue(b) as isize,
        bgr16_green(a) as isize + bgr16_green(b) as isize,
        bgr16_red(a) as isize + bgr16_red(b) as isize,
    )
}

pub fn bgr16_sub(a: u16, b: u16) -> u16 {
    new_bgr16(
        bgr16_blue(a) as isize - bgr16_blue(b) as isize,
        bgr16_green(a) as isize - bgr16_green(b) as isize,
        bgr16_red(a) as isize - bgr16_red(b) as isize,
    )
}

pub fn bgr16_mul(a: u16, coeff: isize) -> u16 {
    new_bgr16(
        (bgr16_blue(a) as isize * coeff) >> 4,
        (bgr16_green(a) as isize * coeff) >> 4,
        (bgr16_red(a) as isize * coeff) >> 4,
    )
}

// PORT: `sprites_ptr` (a `ptr UncheckedArray[Sprite]` over `oam_view`) is
// not ported; its users read entries with `sprite_at(&gba.ppu.oam_view, i)`.

/// PORT: `dst` was a `ptr UncheckedArray[uint8]` (a `layer_palettes` row).
/// One tile row of a 4bpp background into `dst` (at most 8 columns, starting
/// `x_in_tile` pixels into the tile).
#[inline]
pub fn unpack_bg4_span_scalar(dst: &mut [u8], row: u32, x_in_tile: usize, flip_x_mask: usize, bank: u8) {
    for (k, d) in dst.iter_mut().enumerate() {
        let x = ((x_in_tile + k) ^ flip_x_mask) & 7;
        let p = ((row >> (x * 4)) & 0xF) as u8;
        *d = p | (if p != 0 { bank } else { 0u8 });
    }
}

#[inline]
pub fn unpack_bg4_span(dst: &mut [u8], row: u32, x_in_tile: usize, flip_x_mask: usize, bank: u8) {
    // A whole tile row at once: spread the eight nibbles to bytes.
    if let (true, Ok(whole)) =
        (cfg!(target_endian = "little") && x_in_tile == 0, <&mut [u8; 8]>::try_from(&mut *dst))
    {
        let mut v = row as u64;
        v = ((v << 16) | v) & 0x0000FFFF0000FFFFu64;
        v = ((v << 8) | v) & 0x00FF00FF00FF00FFu64;
        v = ((v << 4) | v) & 0x0F0F0F0F0F0F0F0Fu64;
        if flip_x_mask != 0 {
            v = ((v & 0x00FF00FF00FF00FFu64) << 8) | ((v >> 8) & 0x00FF00FF00FF00FFu64);
            v = ((v & 0x0000FFFF0000FFFFu64) << 16) | ((v >> 16) & 0x0000FFFF0000FFFFu64);
            v = (v << 32) | (v >> 32);
        }
        let nz = (v + 0x0F0F0F0F0F0F0F0Fu64) & 0xF0F0F0F0F0F0F0F0u64;
        v = v | (nz * ((bank as u64) >> 4));
        *whole = v.to_ne_bytes();
    } else {
        unpack_bg4_span_scalar(dst, row, x_in_tile, flip_x_mask, bank);
    }
}

pub fn render_reg_bg_impl<const swar: bool>(gba: &mut Gba, bg: isize) {
    if !bit(gba.ppu.line_bg_enables, bg) {
        return;
    }
    let bgcnt = gba.ppu.bgcnt[bg as usize];
    let bghofs = gba.ppu.bghofs[bg as usize];
    let bgvofs = gba.ppu.bgvofs[bg as usize];
    // PORT: dropped when defined(bgtrace)
    let (bg_width, bg_height): (isize, isize) = match bgcnt.screen_size() {
        0b00 => (0x0FF, 0x0FF),
        0b01 => (0x1FF, 0x0FF),
        0b10 => (0x0FF, 0x1FF),
        0b11 => (0x1FF, 0x1FF),
        // PORT: Nim raises an uncaught exception; unreachable (2-bit field)
        _ => panic!("Impossible bgcnt screen size: {}", bgcnt.screen_size()),
    };
    let screen_base = 0x800u32 * bgcnt.screen_base_block() as u32;
    let character_base = 0x4000u32 * bgcnt.character_base_block() as u32;
    let mut vc = gba.ppu.vcount as u32;
    if bgcnt.mosaic() {
        vc -= vc % (gba.ppu.mosaic.bg_mosiac_v_size() as u32 + 1);
    }
    let effective_row = (vc + bgvofs.offset() as u32) & bg_height as u32;
    let tile_y = effective_row >> 3;
    let is_8bpp = bgcnt.color_mode_8bpp();
    let ty_base = tile_y as isize * 32;
    let ty_extra: isize =
        if tile_y as isize >= 32 && bgcnt.screen_size() == 0b11 { 0x0400 } else { 0 };
    let row_in_tile = effective_row & 7;
    let ppu = &mut gba.ppu;
    let line = &mut ppu.layer_palettes[bg as usize];
    let vram = &ppu.vram;
    let hofs = bghofs.offset() as usize;
    let mut col = 0usize;
    while col < 240 {
        let effective_col = (col + hofs) & bg_width as usize;
        let tile_x = effective_col >> 3;
        let x_in_tile = effective_col & 7;
        let span = core::cmp::min(8 - x_in_tile, 240 - col);
        let se_idx = ty_base as usize + tile_x + (if tile_x >= 32 { 0x03E0 } else { 0 }) + ty_extra as usize;
        let se_at = screen_base as usize + se_idx * 2;
        let screen_entry = u16::from_le_bytes(*vram[se_at..].first_chunk::<2>().unwrap());
        let tile_id = bits_range(screen_entry, 0, 9) as usize;
        let flip_x_mask = 7 * ((screen_entry >> 10) & 1) as usize;
        let y = (row_in_tile as usize) ^ (7 * ((screen_entry >> 11) & 1) as usize);
        let dst = &mut line[col..col + span];
        if is_8bpp {
            let tile_base = character_base as usize + tile_id * 0x40 + y * 8;
            if tile_base >= 0x10000 {
                dst.fill(0);
            } else {
                let tile: &[u8; 8] = vram[tile_base..].first_chunk().unwrap();
                for (k, d) in dst.iter_mut().enumerate() {
                    *d = tile[((x_in_tile + k) ^ flip_x_mask) & 7];
                }
            }
        } else {
            let tile_base = character_base as usize + tile_id * 0x20 + y * 4;
            let bank = (bits_range(screen_entry, 12, 15) << 4) as u8;
            if tile_base >= 0x10000 {
                dst.fill(0);
            } else {
                let row = u32::from_le_bytes(*vram[tile_base..].first_chunk::<4>().unwrap());
                if swar {
                    unpack_bg4_span(dst, row, x_in_tile, flip_x_mask, bank);
                } else {
                    unpack_bg4_span_scalar(dst, row, x_in_tile, flip_x_mask, bank);
                }
            }
        }
        col += span;
    }
    if bgcnt.mosaic() {
        let h = gba.ppu.mosaic.bg_mosiac_h_size() as isize + 1;
        if h > 1 {
            for col in 0..=239isize {
                gba.ppu.layer_palettes[bg as usize][col as usize] =
                    gba.ppu.layer_palettes[bg as usize][(col - col % h) as usize];
            }
        }
    }
}

#[inline]
pub fn render_reg_bg(gba: &mut Gba, bg: isize) {
    render_reg_bg_impl::<true>(gba, bg);
}

#[cfg(feature = "test_harness")]
pub fn render_reg_bg_scalar(gba: &mut Gba, bg: isize) {
    render_reg_bg_impl::<false>(gba, bg);
}

pub fn render_aff_bg(gba: &mut Gba, bg: isize) {
    if !bit(gba.ppu.line_bg_enables, bg) {
        return;
    }
    let bgcnt = gba.ppu.bgcnt[bg as usize];
    let bg_idx = (bg - 2) as usize;
    let dx = gba.ppu.bgaff[bg_idx][0].num();
    let dy = gba.ppu.bgaff[bg_idx][2].num();
    let mut int_x = gba.ppu.bgref_int[bg_idx][0];
    let mut int_y = gba.ppu.bgref_int[bg_idx][1];
    if bgcnt.mosaic() {
        let v = gba.ppu.mosaic.bg_mosiac_v_size() + 1;
        if gba.ppu.vcount % v == 0 {
            gba.ppu.mosaic_bgref_int[bg_idx] = [int_x, int_y];
        } else {
            int_x = gba.ppu.mosaic_bgref_int[bg_idx][0];
            int_y = gba.ppu.mosaic_bgref_int[bg_idx][1];
        }
    }
    let size_tiles: isize = 16 << bgcnt.screen_size();
    let size_pixels: isize = size_tiles << 3;
    let screen_base = 0x800u32 * bgcnt.screen_base_block() as u32;
    let character_base = 0x4000u32 * bgcnt.character_base_block() as u32;
    for col in 0..=239usize {
        let mut px = int_x >> 8;
        let mut py = int_y >> 8;
        int_x += dx as i32;
        int_y += dy as i32;
        if bgcnt.affine_wrap() {
            let sp = size_pixels as i32;
            px = ((px % sp) + sp) % sp;
            py = ((py % sp) + sp) % sp;
        }
        if !(px >= 0
            && (px as isize) < size_pixels
            && py >= 0
            && (py as isize) < size_pixels)
        {
            continue;
        }
        let tile_id = gba.ppu.vram
            [(screen_base + (py >> 3) as u32 * size_tiles as u32 + (px >> 3) as u32) as usize];
        let pal_idx = gba.ppu.vram[(character_base
            + 0x40u32 * tile_id as u32
            + (8 * (py & 7)) as u32
            + (px & 7) as u32) as usize];
        gba.ppu.layer_palettes[bg as usize][col] = pal_idx;
    }
    if bgcnt.mosaic() {
        let h = gba.ppu.mosaic.bg_mosiac_h_size() as isize + 1;
        if h > 1 {
            for col in 0..=239isize {
                gba.ppu.layer_palettes[bg as usize][col as usize] =
                    gba.ppu.layer_palettes[bg as usize][(col - col % h) as usize];
            }
        }
    }
}

pub fn render_bitmap(gba: &mut Gba) {
    let mode = gba.ppu.dispcnt.bg_mode() as isize;
    gba.ppu.bitmap_direct = mode != 4;
    for col in 0..=239 {
        gba.ppu.bg2_direct_opaque[col] = false;
    }
    if !bit(gba.ppu.line_bg_enables, 2) {
        return;
    }
    let dx = gba.ppu.bgaff[0][0].num();
    let dy = gba.ppu.bgaff[0][2].num();
    let mut int_x = gba.ppu.bgref_int[0][0];
    let mut int_y = gba.ppu.bgref_int[0][1];
    if gba.ppu.bgcnt[2].mosaic() {
        let v = gba.ppu.mosaic.bg_mosiac_v_size() + 1;
        if gba.ppu.vcount % v == 0 {
            gba.ppu.mosaic_bgref_int[0] = [int_x, int_y];
        } else {
            int_x = gba.ppu.mosaic_bgref_int[0][0];
            int_y = gba.ppu.mosaic_bgref_int[0][1];
        }
    }
    let (width, height) = if mode == 5 { (160i32, 128i32) } else { (240i32, 160i32) };
    let base: u32 =
        if mode != 3 && gba.ppu.dispcnt.display_frame_select() { 0xA000u32 } else { 0 };
    match mode {
        3 | 5 => {
            // PORT: `vram_u16` (a uint16 view of vram from `base`) -> read_u16_ptr.
            for col in 0..=239usize {
                let px = int_x >> 8;
                let py = int_y >> 8;
                int_x += dx as i32;
                int_y += dy as i32;
                if px >= 0 && px < width && py >= 0 && py < height {
                    gba.ppu.bg2_direct[col] = read_u16_ptr(
                        &gba.ppu.vram[..],
                        base + (py as u32 * width as u32 + px as u32) * 2,
                    );
                    gba.ppu.bg2_direct_opaque[col] = true;
                }
            }
        }
        4 => {
            for col in 0..=239usize {
                let px = int_x >> 8;
                let py = int_y >> 8;
                int_x += dx as i32;
                int_y += dy as i32;
                if px >= 0 && px < width && py >= 0 && py < height {
                    gba.ppu.layer_palettes[2][col] =
                        gba.ppu.vram[(base + py as u32 * 240 + px as u32) as usize];
                }
            }
        }
        _ => {}
    }
    if gba.ppu.bgcnt[2].mosaic() {
        let h = gba.ppu.mosaic.bg_mosiac_h_size() as isize + 1;
        if h > 1 {
            for col in 0..=239isize {
                let src = (col - col % h) as usize;
                let col = col as usize;
                if mode == 4 {
                    gba.ppu.layer_palettes[2][col] = gba.ppu.layer_palettes[2][src];
                } else {
                    gba.ppu.bg2_direct[col] = gba.ppu.bg2_direct[src];
                    gba.ppu.bg2_direct_opaque[col] = gba.ppu.bg2_direct_opaque[src];
                }
            }
        }
    }
}

pub const OBJ_LIST_REBUILD_LIMIT: isize = 16;

/// Nim `ObjGeometry = tuple[x, y, ow, oh, w, h: int]`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct ObjGeometry {
    pub x: isize,
    pub y: isize,
    pub ow: isize,
    pub oh: isize,
    pub w: isize,
    pub h: isize,
}

#[inline]
pub fn obj_geometry(s: Sprite) -> ObjGeometry {
    let shape3 = obj_shape(s) == 3;
    let mut x = bits_range(s.attr1, 0, 8) as i16 as isize;
    let y = bits_range(s.attr0, 0, 7) as isize;
    if x > 239 {
        x -= 512;
    }
    let ow = if shape3 { 0 } else { SIZES[obj_shape(s) as usize][obj_size(s) as usize][0] };
    let oh = if shape3 { 0 } else { SIZES[obj_shape(s) as usize][obj_size(s) as usize][1] };
    let mut w = ow;
    let mut h = oh;
    if bit(s.attr0, 8) && bit(s.attr0, 9) {
        w = w << 1;
        h = h << 1;
    }
    ObjGeometry { x, y, ow, oh, w, h }
}

#[inline]
pub fn obj_row(g: ObjGeometry, line: isize) -> isize {
    (line - g.y) & 0xFF
}

pub fn rebuild_obj_lines(gba: &mut Gba) {
    for l in gba.ppu.obj_line_mask.iter_mut() {
        *l = [0u64; 2];
    }
    for s_idx in 0..128isize {
        let sprite = sprite_at(&gba.ppu.oam_view[..], s_idx as usize);
        if affine_mode(sprite) == 0b10 {
            continue;
        }
        let g = obj_geometry(sprite);
        if g.x + g.w < 0 {
            continue;
        }
        let word = (s_idx >> 6) as usize;
        let mbit = 1u64 << ((s_idx & 63) as u32);
        for r in 0..g.h {
            let line = (g.y + r) & 0xFF;
            if line < 160 {
                gba.ppu.obj_line_mask[line as usize][word] =
                    gba.ppu.obj_line_mask[line as usize][word] | mbit;
            }
        }
    }
    gba.ppu.obj_list_dirty = false;
    gba.ppu.obj_list_rebuilds += 1;
}

#[inline]
pub fn oam_touched(gba: &mut Gba) {
    gba.ppu.oam_view_stale = true;
    gba.ppu.cont_obj_key = -1;
}

pub fn render_sprites_impl(gba: &mut Gba, force_scan: bool) {
    if !bit(gba.ppu.dispcnt.0, 12) {
        return;
    }
    let base = 0x10000u32;
    // PORT: `sprites` (sprites_ptr over oam_view) -> sprite_at(&gba.ppu.oam_view, i)
    let bitmap_mode = gba.ppu.dispcnt.bg_mode() >= 3;
    let mut obj_cycles: isize = if gba.ppu.dispcnt.hblank_interval_free() { 954 } else { 1210 };
    let vc = gba.ppu.vcount as isize;

    macro_rules! obj_entry {
        ($s_idx:expr) => {
            'one_sprite: {
                let sprite = sprite_at(&gba.ppu.oam_view[..], ($s_idx) as usize);
                if affine_mode(sprite) == 0b10 {
                    break 'one_sprite;
                }
                let g = obj_geometry(sprite);
                let orig_width = g.ow;
                let orig_height = g.oh;
                let width = g.w;
                let height = g.h;
                let x_coord = g.x;
                let row = obj_row(g, vc);
                if row >= height {
                    break 'one_sprite;
                }
                if x_coord + width < 0 {
                    break 'one_sprite;
                }
                let center_x = x_coord + (width >> 1);
                let affine = bit(sprite.attr0, 8);
                let pa: isize;
                let pb: isize;
                let pc: isize;
                let pd: isize;
                if affine {
                    let oam_affine_entry = bits_range(sprite.attr1, 9, 13) as isize;
                    pa = sprite_at(&gba.ppu.oam_view[..], (oam_affine_entry * 4) as usize).aff_param
                        as isize;
                    pb = sprite_at(&gba.ppu.oam_view[..], (oam_affine_entry * 4 + 1) as usize)
                        .aff_param as isize;
                    pc = sprite_at(&gba.ppu.oam_view[..], (oam_affine_entry * 4 + 2) as usize)
                        .aff_param as isize;
                    pd = sprite_at(&gba.ppu.oam_view[..], (oam_affine_entry * 4 + 3) as usize)
                        .aff_param as isize;
                } else {
                    pa = 0x100;
                    pb = 0;
                    pc = 0;
                    pd = 0x100;
                }
                obj_cycles -= if affine { 10 + 2 * width } else { width };
                if orig_width == 0 {
                    break 'one_sprite;
                }
                if bitmap_mode && (bits_range(sprite.attr2, 0, 9) as isize) < 512 {
                    break 'one_sprite;
                }
                let obj_mosaic = bit(sprite.attr0, 12);
                let mosaic_h: isize = if obj_mosaic {
                    gba.ppu.mosaic.obj_mosiac_h_size() as isize + 1
                } else {
                    1
                };
                let vc_m = if obj_mosaic {
                    vc - vc % (gba.ppu.mosaic.obj_mosiac_v_size() as isize + 1)
                } else {
                    vc
                };
                let iy = row - (vc - vc_m) - (height >> 1);
                let flip_x = bit(sprite.attr1, 12) && !affine;
                let flip_y = bit(sprite.attr1, 13) && !affine;
                let min_x = core::cmp::max(0, x_coord);
                let max_x = core::cmp::min(240, x_coord + width);
                for ix in (-(width / 2))..(width / 2) {
                    let col = center_x + ix;
                    if col < min_x || col >= max_x {
                        continue;
                    }
                    let ix_m = if mosaic_h > 1 { (col - col % mosaic_h) - center_x } else { ix };
                    let mut tex_x = (pa * ix_m + pb * iy) >> 8;
                    let mut tex_y = (pc * ix_m + pd * iy) >> 8;
                    tex_x += orig_width / 2;
                    tex_y += orig_height / 2;
                    if tex_x < 0 || tex_x >= orig_width || tex_y < 0 || tex_y >= orig_height {
                        continue;
                    }
                    if flip_x {
                        tex_x = orig_width - tex_x - 1;
                    }
                    if flip_y {
                        tex_y = orig_height - tex_y - 1;
                    }
                    let tile_x = tex_x & 7;
                    let tile_y = tex_y & 7;
                    let mut tile_id = bits_range(sprite.attr2, 0, 9) as isize;
                    let mut offset = tex_y >> 3;
                    if gba.ppu.dispcnt.obj_mapping_1d() {
                        offset *= orig_width >> 3;
                    } else {
                        if bit(sprite.attr0, 13) {
                            offset *= 0x10;
                        } else {
                            offset *= 0x20;
                        }
                    }
                    offset += tex_x >> 3;
                    let mut pal_idx: u32;
                    if bit(sprite.attr0, 13) {
                        if !gba.ppu.dispcnt.obj_mapping_1d() {
                            tile_id = tile_id & !1;
                        }
                        pal_idx = gba.ppu.vram[(base
                            + ((tile_id as u32 * 0x20
                                + offset as u32 * 0x40
                                + tile_y as u32 * 8
                                + tile_x as u32)
                                & 0x7FFF)) as usize] as u32;
                    } else {
                        tile_id += offset;
                        let palettes = gba.ppu.vram[(base
                            + ((tile_id as u32 * 0x20 + tile_y as u32 * 4 + ((tile_x as u32) >> 1))
                                & 0x7FFF)) as usize];
                        pal_idx = ((palettes >> ((tile_x & 1) as u32 * 4)) & 0xF) as u32;
                        if pal_idx > 0 {
                            pal_idx += (bits_range(sprite.attr2, 12, 15) as u32) << 4;
                        }
                    }
                    let obj_mode = bits_range(sprite.attr0, 10, 11) as isize;
                    let spr_priority = bits_range(sprite.attr2, 10, 11) as isize;
                    let c = col as usize;
                    if obj_mode == 0b10 {
                        if pal_idx > 0 {
                            gba.ppu.sprite_pixels[c].window = true;
                            gba.ppu.line_obj_window = true;
                        }
                    } else if spr_priority < gba.ppu.sprite_pixels[c].priority as isize
                        || gba.ppu.sprite_pixels[c].palette == 0
                    {
                        gba.ppu.sprite_pixels[c].priority = spr_priority as u16;
                        if pal_idx > 0 {
                            gba.ppu.sprite_pixels[c].palette = pal_idx as u16;
                            gba.ppu.sprite_pixels[c].blends = obj_mode == 0b01;
                            if obj_mode == 0b01 {
                                gba.ppu.line_sprite_blend = true;
                            }
                        }
                    }
                }
            }
        };
    }

    let mut use_list = (!force_scan) && vc >= 0 && vc < 160;
    if use_list && gba.ppu.obj_list_dirty {
        if gba.ppu.obj_list_rebuilds < OBJ_LIST_REBUILD_LIMIT {
            rebuild_obj_lines(gba);
        } else {
            use_list = false;
        }
    }

    if use_list {
        let mut m = gba.ppu.obj_line_mask[vc as usize][0];
        while m != 0 {
            if obj_cycles <= 0 {
                return;
            }
            let s_idx = m.trailing_zeros() as isize;
            m = m & (m - 1);
            obj_entry!(s_idx);
        }
        m = gba.ppu.obj_line_mask[vc as usize][1];
        while m != 0 {
            if obj_cycles <= 0 {
                return;
            }
            let s_idx = 64 + m.trailing_zeros() as isize;
            m = m & (m - 1);
            obj_entry!(s_idx);
        }
    } else {
        for s_idx in 0..128isize {
            if obj_cycles <= 0 {
                return;
            }
            obj_entry!(s_idx);
        }
    }
}

// PORT: dropped when defined(objListVerify) (its render_sprites variant).
#[inline]
pub fn render_sprites(gba: &mut Gba, force_scan: bool) {
    render_sprites_impl(gba, force_scan);
}

pub fn fill_window_cols(gba: &mut Gba, winh: WINH, bits: u16, effect: bool) {
    let x1 = winh.x1() as isize;
    let x2 = winh.x2() as isize;
    if x1 <= x2 {
        for col in x1..core::cmp::min(x2, 240) {
            gba.ppu.line_enables[col as usize] = bits;
            gba.ppu.line_effects[col as usize] = effect;
        }
    } else {
        for col in 0..core::cmp::min(x2, 240) {
            gba.ppu.line_enables[col as usize] = bits;
            gba.ppu.line_effects[col as usize] = effect;
        }
        for col in core::cmp::min(x1, 240)..240 {
            gba.ppu.line_enables[col as usize] = bits;
            gba.ppu.line_effects[col as usize] = effect;
        }
    }
}

nim_enum! {
    pub enum WinCover { wcEmpty, wcPartial, wcFull }
}
pub use WinCover::*;

#[inline]
pub fn window_cover(winh: WINH) -> WinCover {
    let x1 = winh.x1() as isize;
    let x2 = winh.x2() as isize;
    let a = core::cmp::min(x2, 240);
    if x1 <= x2 {
        if x1 == 0 && a == 240 {
            wcFull
        } else if x1 >= a {
            wcEmpty
        } else {
            wcPartial
        }
    } else {
        let b = core::cmp::min(x1, 240);
        if a >= b {
            wcFull
        } else if a == 0 && b == 240 {
            wcEmpty
        } else {
            wcPartial
        }
    }
}

/// Nim's `tuple[win0, win1, objwin: bool]` (line_window_flags' result).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct LineWindowFlags {
    pub win0: bool,
    pub win1: bool,
    pub objwin: bool,
}

#[inline]
pub fn line_window_flags(gba: &mut Gba) -> LineWindowFlags {
    let mut result = LineWindowFlags::default();
    result.win0 = gba.ppu.dispcnt.window_0_display() && gba.ppu.win0_inside;
    result.win1 = gba.ppu.dispcnt.window_1_display() && gba.ppu.win1_inside;
    result.objwin = gba.ppu.dispcnt.obj_window_display() && gba.ppu.line_obj_window;
    result
}

#[inline]
pub fn uniform_window_state(
    gba: &mut Gba,
    win0_on: bool,
    win1_on: bool,
    objwin_on: bool,
    ubits: &mut u16,
    ueff: &mut bool,
) -> bool {
    let dbg_mask = gba.ppu.debug_layer_mask;
    *ubits = gba.ppu.winout.outside_enable_bits() & dbg_mask;
    *ueff = gba.ppu.winout.outside_color_special_effect();
    let mut uni = (!objwin_on)
        || ((gba.ppu.winout.obj_window_enable_bits() & dbg_mask) == *ubits
            && gba.ppu.winout.obj_window_color_special_effect() == *ueff);
    if win1_on {
        let bits = gba.ppu.winin.window_1_enable_bits() & dbg_mask;
        let eff = gba.ppu.winin.window_1_color_special_effect();
        match window_cover(gba.ppu.win1h) {
            wcFull => {
                uni = true;
                *ubits = bits;
                *ueff = eff;
            }
            wcPartial => uni = uni && bits == *ubits && eff == *ueff,
            wcEmpty => {}
        }
    }
    if win0_on {
        let bits = gba.ppu.winin.window_0_enable_bits() & dbg_mask;
        let eff = gba.ppu.winin.window_0_color_special_effect();
        match window_cover(gba.ppu.win0h) {
            wcFull => {
                uni = true;
                *ubits = bits;
                *ueff = eff;
            }
            wcPartial => uni = uni && bits == *ubits && eff == *ueff,
            wcEmpty => {}
        }
    }
    uni
}

pub fn compute_line_enables(gba: &mut Gba) {
    let dbg_mask = gba.ppu.debug_layer_mask;
    let obj_active = gba.ppu.dispcnt.obj_window_display();
    let flags = line_window_flags(gba);
    let out_bits = gba.ppu.winout.outside_enable_bits() & dbg_mask;
    let out_eff = gba.ppu.winout.outside_color_special_effect();
    let obj_bits = gba.ppu.winout.obj_window_enable_bits() & dbg_mask;
    let obj_eff = gba.ppu.winout.obj_window_color_special_effect();
    for col in 0..=239usize {
        if obj_active && gba.ppu.sprite_pixels[col].window {
            gba.ppu.line_enables[col] = obj_bits;
            gba.ppu.line_effects[col] = obj_eff;
        } else {
            gba.ppu.line_enables[col] = out_bits;
            gba.ppu.line_effects[col] = out_eff;
        }
    }
    if flags.win1 {
        let winh = gba.ppu.win1h;
        let bits = gba.ppu.winin.window_1_enable_bits() & dbg_mask;
        let effect = gba.ppu.winin.window_1_color_special_effect();
        fill_window_cols(gba, winh, bits, effect);
    }
    if flags.win0 {
        let winh = gba.ppu.win0h;
        let bits = gba.ppu.winin.window_0_enable_bits() & dbg_mask;
        let effect = gba.ppu.winin.window_0_color_special_effect();
        fill_window_cols(gba, winh, bits, effect);
    }
}

pub fn compute_layer_walk(gba: &mut Gba) {
    let mut n: isize = 0;
    for p in 0..=3isize {
        for bg in 0..=3isize {
            if gba.ppu.bgcnt[bg as usize].priority() as isize == p
                && bit(gba.ppu.line_bg_enables, bg)
                && bit(gba.ppu.debug_layer_mask, bg)
            {
                gba.ppu.walk_bgs[n as usize] = bg as i8;
                gba.ppu.walk_prios[n as usize] = p as i8;
                n += 1;
            }
        }
    }
    gba.ppu.walk_n = n;
}

#[inline]
pub fn bgr16_spread(c: u16) -> u64 {
    (c & 0x1F) as u64 | (((c & 0x3E0) as u64) << 11) | (((c & 0x7C00) as u64) << 22)
}

pub const BGR_LANE_MASK: u64 = 0xFFu64 | (0xFFu64 << 16) | (0xFFu64 << 32);

#[inline]
pub fn bgr16_pack_sat(v: u64) -> u16 {
    let mut r = v & 0xFFFFu64;
    let mut g = (v >> 16) & 0xFFFFu64;
    let mut b = (v >> 32) & 0xFFFFu64;
    if r > 0x1F {
        r = 0x1F;
    }
    if g > 0x1F {
        g = 0x1F;
    }
    if b > 0x1F {
        b = 0x1F;
    }
    (r | (g << 5) | (b << 10)) as u16
}

#[inline]
pub fn bgr16_pack(v: u64) -> u16 {
    ((v & 0x1Fu64) | (((v >> 16) & 0x1Fu64) << 5) | (((v >> 32) & 0x1Fu64) << 10)) as u16
}

pub fn blend_colors(gba: &mut Gba, top_u16: u16, bot_u16: u16, blend_mode: isize) -> u16 {
    match blend_mode {
        0 => top_u16,
        1 => {
            let eva = core::cmp::min(16, gba.ppu.bldalpha.eva_coefficient() as isize) as u64;
            let evb = core::cmp::min(16, gba.ppu.bldalpha.evb_coefficient() as isize) as u64;
            bgr16_pack_sat(
                ((bgr16_spread(top_u16) * eva + bgr16_spread(bot_u16) * evb) >> 4)
                    & BGR_LANE_MASK,
            )
        }
        2 => {
            let evy = core::cmp::min(16, gba.ppu.bldy.evy_coefficient() as isize) as u64;
            let s = bgr16_spread(top_u16);
            let d = (((bgr16_spread(0x7FFFu16) - s) * evy) >> 4) & BGR_LANE_MASK;
            bgr16_pack_sat(s + d)
        }
        3 => {
            let evy = core::cmp::min(16, gba.ppu.bldy.evy_coefficient() as isize) as u64;
            bgr16_pack(((bgr16_spread(top_u16) * (16u64 - evy)) >> 4) & BGR_LANE_MASK)
        }
        _ => top_u16,
    }
}

/// PORT: `row` held `ptr UncheckedArray[uint8]` into `layer_palettes[bg]`;
/// here it holds the BG index of that row.
#[derive(Clone, Copy, Default)]
pub struct SpanWalk {
    pub n: isize,
    pub prio: [i32; 4],
    pub layer: [i32; 4],
    pub direct: [bool; 4],
    pub sel1: [bool; 4],
    pub sel2: [bool; 4],
    pub row: [usize; 4],
}

// PORT: the per-span pointers (pram_u16, fb, sprites, bg2d, bg2o, w.row)
// are disjoint field borrows of the PPU; `pram_u16[i]` is a read_u16_ptr.
// The opaque/shade/blend loop templates are macro_rules! over the same
// locals, instantiated per walk length as in Nim.

pub fn composite_span_opaque(
    gba: &mut Gba,
    w: SpanWalk,
    row_base: u32,
    lo: isize,
    hi: isize,
    obj_enable: bool,
) {
    let ppu = &mut gba.ppu;
    let pram = &ppu.pram;
    // An index into the 512 palette entries; the mask is what lets the
    // compiler drop the bounds check, and no caller passes more than 0x1FF.
    let pram_u16 = |i: usize| -> u16 {
        let o = (i & 0x1FF) * 2;
        u16::from_le_bytes([pram[o], pram[o + 1]])
    };
    // Every per-column input cut to the span once, so the loop below indexes
    // slices of one known length.
    if lo >= hi {
        return;
    }
    let (lo, hi) = (lo as usize, hi as usize);
    let out = &mut ppu.framebuffer[row_base as usize + lo..row_base as usize + hi];
    let n = out.len();
    let sprites = &ppu.sprite_pixels[lo..hi][..n];
    let bg2d = &ppu.bg2_direct[lo..hi][..n];
    let bg2o = &ppu.bg2_direct_opaque[lo..hi][..n];
    let rows: [&[u8]; 4] = core::array::from_fn(|i| &ppu.layer_palettes[w.row[i] & 3][lo..hi][..n]);
    let backdrop = pram_u16(0);
    macro_rules! opaque_loop {
        ($NN:expr, $DIRECT:expr) => {
            for (c, px) in out.iter_mut().enumerate() {
                let sp = sprites[c];
                let spal = sp.palette as usize;
                let mut sprio = 4i32;
                if obj_enable && spal != 0 {
                    sprio = sp.priority as i32;
                }
                let mut color = backdrop;
                'found: {
                    for i in 0..$NN {
                        if sprio <= w.prio[i] {
                            color = pram_u16(0x100 + spal);
                            break 'found;
                        }
                        if $DIRECT {
                            if w.direct[i] {
                                if bg2o[c] {
                                    color = bg2d[c];
                                    break 'found;
                                }
                                continue;
                            }
                        }
                        let palette = rows[i][c] as usize;
                        if palette != 0 {
                            color = pram_u16(palette);
                            break 'found;
                        }
                    }
                    if sprio < 4 {
                        color = pram_u16(0x100 + spal);
                    }
                }
                *px = color;
            }
        };
    }
    if ppu.bitmap_direct {
        match w.n {
            0 => opaque_loop!(0usize, true),
            1 => opaque_loop!(1usize, true),
            2 => opaque_loop!(2usize, true),
            3 => opaque_loop!(3usize, true),
            _ => opaque_loop!(4usize, true),
        }
    } else {
        match w.n {
            0 => opaque_loop!(0usize, false),
            1 => opaque_loop!(1usize, false),
            2 => opaque_loop!(2usize, false),
            3 => opaque_loop!(3usize, false),
            _ => opaque_loop!(4usize, false),
        }
    }
}

pub fn composite_span_shade(
    gba: &mut Gba,
    w: SpanWalk,
    row_base: u32,
    lo: isize,
    hi: isize,
    obj_enable: bool,
) {
    let ppu = &mut gba.ppu;
    if lo >= hi {
        return;
    }
    let pram = &ppu.pram;
    // See composite_span_opaque: a masked palette index and inputs cut to the span.
    let pram_u16 = |i: usize| -> u16 {
        let o = (i & 0x1FF) * 2;
        u16::from_le_bytes([pram[o], pram[o + 1]])
    };
    let (lo, hi) = (lo as usize, hi as usize);
    let out = &mut ppu.framebuffer[row_base as usize + lo..row_base as usize + hi];
    let n = out.len();
    let sprites = &ppu.sprite_pixels[lo..hi][..n];
    let bg2d = &ppu.bg2_direct[lo..hi][..n];
    let bg2o = &ppu.bg2_direct_opaque[lo..hi][..n];
    let rows: [&[u8]; 4] = core::array::from_fn(|i| &ppu.layer_palettes[w.row[i] & 3][lo..hi][..n]);
    let bld = ppu.bldcnt.0;
    let backdrop = pram_u16(0);
    let sel_obj = bit(bld, 4);
    let sel_bd = bit(bld, 5);
    let evy = core::cmp::min(16, ppu.bldy.evy_coefficient() as isize) as u64;
    let brighten = ppu.bldcnt.blend_mode() == 2;
    let white = bgr16_spread(0x7FFFu16);
    let shade = |c: u16| -> u16 {
        let s = bgr16_spread(c);
        if brighten {
            bgr16_pack(s + ((((white - s) * evy) >> 4) & BGR_LANE_MASK))
        } else {
            bgr16_pack(((s * (16u64 - evy)) >> 4) & BGR_LANE_MASK)
        }
    };
    macro_rules! shade_loop {
        ($NN:expr, $DIRECT:expr) => {
            for (c, px) in out.iter_mut().enumerate() {
                let sp = sprites[c];
                let spal = sp.palette as usize;
                let mut sprio = 4i32;
                if obj_enable && spal != 0 {
                    sprio = sp.priority as i32;
                }
                let mut color = backdrop;
                let mut sel = sel_bd;
                'found: {
                    for i in 0..$NN {
                        if sprio <= w.prio[i] {
                            color = pram_u16(0x100 + spal);
                            sel = sel_obj;
                            break 'found;
                        }
                        if $DIRECT {
                            if w.direct[i] {
                                if bg2o[c] {
                                    color = bg2d[c];
                                    sel = w.sel1[i];
                                    break 'found;
                                }
                                continue;
                            }
                        }
                        let palette = rows[i][c] as usize;
                        if palette != 0 {
                            color = pram_u16(palette);
                            sel = w.sel1[i];
                            break 'found;
                        }
                    }
                    if sprio < 4 {
                        color = pram_u16(0x100 + spal);
                        sel = sel_obj;
                    }
                }
                if sel {
                    color = shade(color);
                }
                *px = color;
            }
        };
    }
    if ppu.bitmap_direct {
        match w.n {
            0 => shade_loop!(0usize, true),
            1 => shade_loop!(1usize, true),
            2 => shade_loop!(2usize, true),
            3 => shade_loop!(3usize, true),
            _ => shade_loop!(4usize, true),
        }
    } else {
        match w.n {
            0 => shade_loop!(0usize, false),
            1 => shade_loop!(1usize, false),
            2 => shade_loop!(2usize, false),
            3 => shade_loop!(3usize, false),
            _ => shade_loop!(4usize, false),
        }
    }
}

pub fn composite_span(
    gba: &mut Gba,
    row_base: u32,
    lo: isize,
    hi: isize,
    enable_bits: u16,
    effects: bool,
) {
    let obj_enable = bit(enable_bits, 4);
    let mut w = SpanWalk::default();
    let mut appear = 0x20u16;
    if obj_enable {
        appear = appear | 0x10u16;
    }
    for i in 0..gba.ppu.walk_n {
        let bg = gba.ppu.walk_bgs[i as usize] as isize;
        if bit(enable_bits, bg) {
            let k = w.n as usize;
            w.prio[k] = gba.ppu.walk_prios[i as usize] as i32;
            w.layer[k] = bg as i32;
            w.direct[k] = gba.ppu.bitmap_direct && bg == 2;
            w.sel1[k] = effects && bit(gba.ppu.bldcnt.0, bg);
            w.sel2[k] = bit(gba.ppu.bldcnt.0, bg + 8);
            w.row[k] = bg as usize;
            appear = appear | (1u16 << bg);
            w.n = k as isize + 1;
        }
    }

    let semi_obj = obj_enable && gba.ppu.line_sprite_blend;
    let can_blend = if effects {
        semi_obj
            || (gba.ppu.bldcnt.blend_mode() != 0 && (gba.ppu.bldcnt.0 & 0x3Fu16 & appear) != 0)
    } else {
        semi_obj && (gba.ppu.bldcnt.0 & 0x3F00u16) != 0
    };
    if !can_blend {
        composite_span_opaque(gba, w, row_base, lo, hi, obj_enable);
        return;
    }
    if gba.ppu.bldcnt.blend_mode() != 1 && !semi_obj {
        composite_span_shade(gba, w, row_base, lo, hi, obj_enable);
        return;
    }

    let ppu = &mut gba.ppu;
    if lo >= hi {
        return;
    }
    let pram = &ppu.pram;
    // See composite_span_opaque: a masked palette index and inputs cut to the span.
    let pram_u16 = |i: usize| -> u16 {
        let o = (i & 0x1FF) * 2;
        u16::from_le_bytes([pram[o], pram[o + 1]])
    };
    let (lo, hi) = (lo as usize, hi as usize);
    let out = &mut ppu.framebuffer[row_base as usize + lo..row_base as usize + hi];
    let n = out.len();
    let sprites = &ppu.sprite_pixels[lo..hi][..n];
    let bg2d = &ppu.bg2_direct[lo..hi][..n];
    let bg2o = &ppu.bg2_direct_opaque[lo..hi][..n];
    let rows: [&[u8]; 4] = core::array::from_fn(|i| &ppu.layer_palettes[w.row[i] & 3][lo..hi][..n]);
    let bld = ppu.bldcnt.0;
    let blend_mode = ppu.bldcnt.blend_mode() as isize;
    let backdrop = pram_u16(0);
    let eva = core::cmp::min(16, ppu.bldalpha.eva_coefficient() as isize) as u64;
    let evb = core::cmp::min(16, ppu.bldalpha.evb_coefficient() as isize) as u64;
    let evy = core::cmp::min(16, ppu.bldy.evy_coefficient() as isize) as u64;
    let white = bgr16_spread(0x7FFFu16);

    let alpha = |top_u16: u16, bot_u16: u16| -> u16 {
        bgr16_pack_sat(
            ((bgr16_spread(top_u16) * eva + bgr16_spread(bot_u16) * evb) >> 4) & BGR_LANE_MASK,
        )
    };

    let brighten_darken = |top_u16: u16| -> u16 {
        let s = bgr16_spread(top_u16);
        if blend_mode == 2 {
            bgr16_pack(s + ((((white - s) * evy) >> 4) & BGR_LANE_MASK))
        } else if blend_mode == 3 {
            bgr16_pack(((s * (16u64 - evy)) >> 4) & BGR_LANE_MASK)
        } else {
            top_u16
        }
    };

    let sel1_obj = effects && bit(bld, 4);
    let sel1_bd = effects && bit(bld, 5);
    let sel2_obj = bit(bld, 4 + 8);
    let sel2_bd = bit(bld, 5 + 8);

    macro_rules! blend_loop {
        ($NN:expr, $DIRECT:expr) => {
            for (c, px) in out.iter_mut().enumerate() {
                let sp = sprites[c];
                let spal = sp.palette as usize;
                let mut sprio = 4i32;
                if obj_enable && spal != 0 {
                    sprio = sp.priority as i32;
                }
                let mut idx: isize = ($NN as isize) | SPRITE_TAKEN;
                let mut top_color = backdrop;
                let mut top_blends = false;
                let mut top_selected = sel1_bd;
                'found: {
                    for i in 0..$NN {
                        if sprio <= w.prio[i] {
                            top_color = pram_u16(0x100 + spal);
                            top_blends = sp.blends;
                            top_selected = sel1_obj;
                            idx = (i as isize) | SPRITE_TAKEN;
                            break 'found;
                        }
                        if $DIRECT {
                            if w.direct[i] {
                                if bg2o[c] {
                                    top_color = bg2d[c];
                                    top_selected = w.sel1[i];
                                    idx = i as isize + 1;
                                    break 'found;
                                }
                                continue;
                            }
                        }
                        let palette = rows[i][c] as usize;
                        if palette != 0 {
                            top_color = pram_u16(palette);
                            top_selected = w.sel1[i];
                            idx = i as isize + 1;
                            break 'found;
                        }
                    }
                    if sprio < 4 {
                        top_color = pram_u16(0x100 + spal);
                        top_blends = sp.blends;
                        top_selected = sel1_obj;
                    }
                }
                let mut color = top_color;
                if top_blends || (top_selected && blend_mode == 1) {
                    let mut bsprio = 4i32;
                    if (idx & SPRITE_TAKEN) == 0 && obj_enable && spal != 0 {
                        bsprio = sp.priority as i32;
                    }
                    let mut bidx = idx & !SPRITE_TAKEN;
                    let mut bot_selected = sel2_bd;
                    let mut bot_color = backdrop;
                    'bfound: {
                        while bidx < $NN as isize {
                            let b = bidx as usize;
                            if bsprio <= w.prio[b] {
                                bot_color = pram_u16(0x100 + spal);
                                bot_selected = sel2_obj;
                                break 'bfound;
                            }
                            if $DIRECT {
                                if w.direct[b] {
                                    if bg2o[c] {
                                        bot_color = bg2d[c];
                                        bot_selected = w.sel2[b];
                                        break 'bfound;
                                    }
                                    bidx += 1;
                                    continue;
                                }
                            }
                            let palette = rows[b][c] as usize;
                            if palette != 0 {
                                bot_color = pram_u16(palette);
                                bot_selected = w.sel2[b];
                                break 'bfound;
                            }
                            bidx += 1;
                        }
                        if bsprio < 4 {
                            bot_color = pram_u16(0x100 + spal);
                            bot_selected = sel2_obj;
                        }
                    }
                    if bot_selected {
                        color = alpha(top_color, bot_color);
                    } else if top_blends && top_selected && blend_mode != 1 {
                        color = brighten_darken(top_color);
                    }
                } else if top_selected && blend_mode != 0 {
                    color = brighten_darken(top_color);
                }
                *px = color;
            }
        };
    }

    if ppu.bitmap_direct {
        match w.n {
            0 => blend_loop!(0usize, true),
            1 => blend_loop!(1usize, true),
            2 => blend_loop!(2usize, true),
            3 => blend_loop!(3usize, true),
            _ => blend_loop!(4usize, true),
        }
    } else {
        match w.n {
            0 => blend_loop!(0usize, false),
            1 => blend_loop!(1usize, false),
            2 => blend_loop!(2usize, false),
            3 => blend_loop!(3usize, false),
            _ => blend_loop!(4usize, false),
        }
    }
}

pub fn composite(gba: &mut Gba, row_base: u32) {
    compute_layer_walk(gba);
    let dbg_mask = gba.ppu.debug_layer_mask;
    let LineWindowFlags { win0: win0_on, win1: win1_on, objwin: objwin_on } =
        line_window_flags(gba);
    if !(win0_on || win1_on || objwin_on) {
        let any_window = gba.ppu.dispcnt.window_0_display()
            || gba.ppu.dispcnt.window_1_display()
            || gba.ppu.dispcnt.obj_window_display();
        if any_window {
            let bits = gba.ppu.winout.outside_enable_bits() & dbg_mask;
            let eff = gba.ppu.winout.outside_color_special_effect();
            composite_span(gba, row_base, 0, 240, bits, eff);
        } else {
            let bits = gba.ppu.dispcnt.default_enable_bits() & dbg_mask;
            composite_span(gba, row_base, 0, 240, bits, true);
        }
        return;
    }
    let mut ubits: u16 = 0;
    let mut ueff: bool = false;
    if !gba.ppu.disable_uniform_window
        && uniform_window_state(gba, win0_on, win1_on, objwin_on, &mut ubits, &mut ueff)
    {
        composite_span(gba, row_base, 0, 240, ubits, ueff);
        return;
    }
    compute_line_enables(gba);
    let mut col: isize = 0;
    while col < 240 {
        let bits = gba.ppu.line_enables[col as usize];
        let eff = gba.ppu.line_effects[col as usize];
        let mut e = col + 1;
        while e < 240
            && gba.ppu.line_enables[e as usize] == bits
            && gba.ppu.line_effects[e as usize] == eff
        {
            e += 1;
        }
        composite_span(gba, row_base, col, e, bits, eff);
        col = e;
    }
}

pub const BG_PIXEL0_CYCLE: isize = 44;

pub fn midline_bg_enable(gba: &mut Gba, bg: isize) {
    if !bit(gba.ppu.line_bg_enables, bg) || bit(gba.ppu.line_start_bg_bits, bg) {
        return;
    }
    let b = bg as usize;
    let t = gba.ppu.bg_enable_cycle[b];
    if t < 0 {
        return;
    }
    let line = gba.ppu.layer_palettes[b];
    let hofs = gba.ppu.bghofs[b];
    gba.ppu.bghofs[b] = BGOFS((hofs.0 - 2) & 0x1FF);
    render_reg_bg(gba, bg);
    let early = gba.ppu.layer_palettes[b];
    gba.ppu.bghofs[b] = hofs;
    gba.ppu.layer_palettes[b] = line;
    for x in 0..=7usize {
        gba.ppu.layer_palettes[b][x] = early[x];
    }
    let hidden: i32 =
        if t < BG_PIXEL0_CYCLE as i32 { 0 } else { (t - BG_PIXEL0_CYCLE as i32) / 4 + 1 };
    for x in 0..core::cmp::min(hidden as isize, 240) {
        gba.ppu.layer_palettes[b][x as usize] = 0;
    }
}

pub fn scanline(gba: &mut Gba) {
    if gba.ppu.vcount == 0 {
        gba.ppu.skip_render = !gba.ppu.render_dirty;
        gba.ppu.render_dirty = false;
        gba.ppu.obj_list_rebuilds = 0;
        gba.ppu.obj_list_dirty = true;
    }
    if gba.ppu.skip_render {
        if gba.ppu.render_dirty {
            gba.ppu.skip_render = false;
        } else {
            return;
        }
    }
    let row = gba.ppu.vcount as u32;
    let row_base = 240u32 * row;
    if gba.cpu.stopped {
        for c in 0..=239u32 {
            gba.ppu.framebuffer[(row_base + c) as usize] = 0;
        }
        return;
    }
    if gba.ppu.dispcnt.forced_blank() {
        for c in 0..=239u32 {
            gba.ppu.framebuffer[(row_base + c) as usize] = 0x7FFFu16;
        }
        return;
    }
    gba.ppu.line_bg_enables =
        (gba.ppu.dispcnt.0 >> 8) & (gba.ppu.bg_enable_hist >> 8) & 0xF;
    for bg in 0..=3isize {
        if bit(gba.ppu.line_bg_enables, bg) {
            for c in 0..=239usize {
                gba.ppu.layer_palettes[bg as usize][c] = 0;
            }
        }
    }
    for c in 0..=239usize {
        gba.ppu.sprite_pixels[c] = SPRITE_PIXEL_DEFAULT;
    }
    gba.ppu.bitmap_direct = false;
    gba.ppu.line_sprite_blend = false;
    gba.ppu.line_obj_window = false;
    match gba.ppu.dispcnt.bg_mode() {
        0 => {
            render_reg_bg(gba, 0);
            render_reg_bg(gba, 1);
            render_reg_bg(gba, 2);
            render_reg_bg(gba, 3);
            if gba.ppu.bg_enable_cycle != [-1i32, -1, -1, -1] {
                for b in 0..=3isize {
                    midline_bg_enable(gba, b);
                }
            }
            render_sprites(gba, false);
            composite(gba, row_base);
        }
        1 => {
            render_reg_bg(gba, 0);
            render_reg_bg(gba, 1);
            if gba.ppu.bg_enable_cycle != [-1i32, -1, -1, -1] {
                for b in 0..=1isize {
                    midline_bg_enable(gba, b);
                }
            }
            render_aff_bg(gba, 2);
            render_sprites(gba, false);
            composite(gba, row_base);
        }
        2 => {
            render_aff_bg(gba, 2);
            render_aff_bg(gba, 3);
            render_sprites(gba, false);
            composite(gba, row_base);
        }
        3 | 4 | 5 => {
            render_bitmap(gba);
            render_sprites(gba, false);
            composite(gba, row_base);
        }
        _ => {
            composite(gba, row_base);
        }
    }
}

pub fn rerender_frame(gba: &mut Gba) {
    let saved_vcount = gba.ppu.vcount;
    let saved_bgref_int = gba.ppu.bgref_int;
    for bg in 0..=1 {
        for r in 0..=1 {
            gba.ppu.bgref_int[bg][r] = gba.ppu.bgref[bg][r].num();
        }
    }
    gba.ppu.render_dirty = true;
    for row in 0u16..=159u16 {
        gba.ppu.vcount = row;
        scanline(gba);
        for bg in 0..=1 {
            gba.ppu.bgref_int[bg][0] += gba.ppu.bgaff[bg][1].num() as i32;
            gba.ppu.bgref_int[bg][1] += gba.ppu.bgaff[bg][3].num() as i32;
        }
    }
    gba.ppu.vcount = saved_vcount;
    gba.ppu.bgref_int = saved_bgref_int;
    gba.ppu.render_dirty = true;
    gba.ppu.skip_render = false;
    gba.ppu.frame_static = false;
}

/// Nim `[]`(ppu, io_addr).
pub fn ppu_read(gba: &mut Gba, io_addr: u32) -> u8 {
    match io_addr {
        0x000..=0x001 => read(gba.ppu.dispcnt, (io_addr & 1) as isize),
        0x002..=0x003 => 0u8,
        0x004 => {
            let mut line = gba.ppu.vcount as isize;
            if (gba.scheduler.cycles as i64) - gba.ppu.line_start_cycle
                < VCOUNT_MATCH_DELAY as i64
            {
                line = (line + 227) % 228;
                gba.bus.volatile_read = true;
                gba.bus.volatile_pc = gba.cpu.r[15];
                gba.bus.dyn_vol = true;
            }
            let live = line == gba.ppu.dispstat.vcount_setting() as isize;
            (read(gba.ppu.dispstat, 0) & !0x04u8) | (if live { 0x04u8 } else { 0u8 })
        }
        0x005 => read(gba.ppu.dispstat, 1),
        0x006..=0x007 => read(gba.ppu.vcount, (io_addr & 1) as isize),
        0x008 | 0x00A | 0x00C | 0x00E => {
            read(gba.ppu.bgcnt[((io_addr - 0x008) >> 1) as usize], 0)
        }
        0x009 | 0x00B => read(gba.ppu.bgcnt[((io_addr - 0x008) >> 1) as usize], 1) & 0xDFu8,
        0x00D | 0x00F => read(gba.ppu.bgcnt[((io_addr - 0x008) >> 1) as usize], 1),
        0x048..=0x049 => read(gba.ppu.winin, (io_addr & 1) as isize) & 0x3Fu8,
        0x04A..=0x04B => read(gba.ppu.winout, (io_addr & 1) as isize) & 0x3Fu8,
        0x050 => read(gba.ppu.bldcnt, 0),
        0x051 => read(gba.ppu.bldcnt, 1) & 0x3Fu8,
        0x052..=0x053 => read(gba.ppu.bldalpha, (io_addr & 1) as isize) & 0x1Fu8,
        _ => read_open_bus_value(gba, io_addr),
    }
}

pub fn write_dispcnt(gba: &mut Gba, io_addr: u32, value: u8) {
    let before = (gba.ppu.dispcnt.0 >> 8) & 0xF;
    let was_blank = gba.ppu.dispcnt.forced_blank();
    write(&mut gba.ppu.dispcnt, value, (io_addr & 1) as isize);
    if was_blank && !gba.ppu.dispcnt.forced_blank() {
        gba.ppu.fb_hold = FB_EXIT_HOLD_LINES;
    }
    contend_mask_update(gba);
    gba.ppu.cont_regs_stale = true;
    let rose = ((gba.ppu.dispcnt.0 >> 8) & 0xF) & !before;
    if rose != 0 {
        let t = (gba.scheduler.cycles as i64 + gba.bus.cycles as i64 - gba.ppu.line_start_cycle)
            as i32;
        for b in 0..=3isize {
            if bit(rose, b) {
                gba.ppu.bg_enable_cycle[b as usize] = t;
            }
        }
    }
    if (gba.scheduler.cycles as i64) - gba.ppu.line_start_cycle < BG_ENABLE_LATCH_CYCLE as i64 {
        gba.ppu.bg_enable_hist =
            (gba.ppu.bg_enable_hist & 0xFF0u16) | ((gba.ppu.dispcnt.0 >> 8) & 0xF);
    }
}

pub fn write_dispstat(gba: &mut Gba, io_addr: u32, value: u8) {
    if io_addr == 0x004 {
        let preserved = (gba.ppu.dispstat.0 as u8) & 0x07u8;
        write(&mut gba.ppu.dispstat, (value & 0x38u8) | preserved, 0);
    } else {
        let was = gba.ppu.dispstat.vcount_setting() as isize == gba.ppu.vcount as isize;
        write(&mut gba.ppu.dispstat, value, 1);
        if !was
            && gba.ppu.dispstat.vcount_setting() as isize == gba.ppu.vcount as isize
            && gba.ppu.dispstat.vcounter_irq_enable()
        {
            gba.interrupts.reg_if.set_vcounter(true);
            schedule_interrupt_check(gba, PPU_IRQ_SYNC_DELAY);
        }
    }
}

/// Nim `template dirty_if_changed(ppu, field, body)`.
macro_rules! dirty_if_changed {
    ($gba:expr, $field:expr, $body:block) => {{
        let before = $field;
        $body;
        if $field != before {
            $gba.ppu.render_dirty = true;
        }
    }};
}

/// Nim `[]=`(ppu, io_addr, value).
pub fn ppu_write(gba: &mut Gba, io_addr: u32, value: u8) {
    match io_addr {
        0x000..=0x001 => {
            dirty_if_changed!(
                gba,
                (gba.ppu.dispcnt, gba.ppu.bg_enable_cycle, gba.ppu.bg_enable_hist),
                {
                    write_dispcnt(gba, io_addr, value);
                }
            );
        }
        0x002..=0x003 => {}
        0x004..=0x005 => {
            dirty_if_changed!(gba, gba.ppu.dispstat, {
                write_dispstat(gba, io_addr, value);
            });
        }
        0x006..=0x007 => {}
        0x008..=0x00F => {
            let i = ((io_addr - 0x008) >> 1) as usize;
            dirty_if_changed!(gba, gba.ppu.bgcnt[i], {
                write(&mut gba.ppu.bgcnt[i], value, (io_addr & 1) as isize);
            });
            gba.ppu.cont_regs_stale = true;
        }
        0x010..=0x01F => {
            let bg_num = ((io_addr - 0x010) >> 2) as usize;
            gba.ppu.cont_regs_stale = true;
            if bit(io_addr, 1) {
                dirty_if_changed!(gba, gba.ppu.bgvofs[bg_num], {
                    write(&mut gba.ppu.bgvofs[bg_num], value, (io_addr & 1) as isize);
                });
            } else {
                dirty_if_changed!(gba, gba.ppu.bghofs[bg_num], {
                    write(&mut gba.ppu.bghofs[bg_num], value, (io_addr & 1) as isize);
                });
            }
        }
        0x020..=0x03F => {
            let bg_num = ((io_addr & 0x10) >> 4) as usize;
            let offs = (io_addr & 0xF) as isize;
            if offs >= 8 {
                let o = offs - 8;
                let r = (o >> 2) as usize;
                dirty_if_changed!(gba, (gba.ppu.bgref[bg_num][r], gba.ppu.bgref_int[bg_num][r]), {
                    write(&mut gba.ppu.bgref[bg_num][r], value, o & 3);
                    gba.ppu.bgref_int[bg_num][r] = gba.ppu.bgref[bg_num][r].num();
                });
            } else {
                let a = (offs >> 1) as usize;
                dirty_if_changed!(gba, gba.ppu.bgaff[bg_num][a], {
                    write(&mut gba.ppu.bgaff[bg_num][a], value, offs & 1);
                });
            }
        }
        0x040..=0x041 => {
            dirty_if_changed!(gba, gba.ppu.win0h, {
                write(&mut gba.ppu.win0h, value, (io_addr & 1) as isize);
            });
        }
        0x042..=0x043 => {
            dirty_if_changed!(gba, gba.ppu.win1h, {
                write(&mut gba.ppu.win1h, value, (io_addr & 1) as isize);
            });
        }
        0x044..=0x045 => {
            dirty_if_changed!(gba, gba.ppu.win0v, {
                write(&mut gba.ppu.win0v, value, (io_addr & 1) as isize);
            });
        }
        0x046..=0x047 => {
            dirty_if_changed!(gba, gba.ppu.win1v, {
                write(&mut gba.ppu.win1v, value, (io_addr & 1) as isize);
            });
        }
        0x048..=0x049 => {
            dirty_if_changed!(gba, gba.ppu.winin, {
                write(&mut gba.ppu.winin, value, (io_addr & 1) as isize);
            });
        }
        0x04A..=0x04B => {
            dirty_if_changed!(gba, gba.ppu.winout, {
                write(&mut gba.ppu.winout, value, (io_addr & 1) as isize);
            });
        }
        0x04C..=0x04D => {
            dirty_if_changed!(gba, gba.ppu.mosaic, {
                write(&mut gba.ppu.mosaic, value, (io_addr & 1) as isize);
            });
        }
        0x050..=0x051 => {
            dirty_if_changed!(gba, gba.ppu.bldcnt, {
                write(&mut gba.ppu.bldcnt, value, (io_addr & 1) as isize);
            });
            gba.ppu.cont_regs_stale = true;
        }
        0x052..=0x053 => {
            dirty_if_changed!(gba, gba.ppu.bldalpha, {
                write(&mut gba.ppu.bldalpha, value, (io_addr & 1) as isize);
            });
        }
        0x054..=0x055 => {
            dirty_if_changed!(gba, gba.ppu.bldy, {
                write(&mut gba.ppu.bldy, value, (io_addr & 1) as isize);
            });
        }
        _ => {}
    }
}
