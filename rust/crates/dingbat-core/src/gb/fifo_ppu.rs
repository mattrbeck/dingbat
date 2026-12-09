//! Port of `src/dingbat/gb/fifo_ppu.nim`, lines 1..1759 (up to
//! `fifo_obj_size_write`, which starts fifo_ppu_b.rs): the dot-accurate
//! pixel-FIFO renderer.

use super::*;

// PORT: dropped when defined(gb_px_trace), defined(gb_m3_trace),
// defined(gb_win_trace) and defined(gb_dma_trace) (trace output only).

pub const WIN_LX_OFF: i32 = WIN_LX_OFF_V;

pub const TAIL_DOT0_OFF: i32 = -(1i32 << 20);

knob!(M3_AHEAD_HOLD: bool = true);

knob!(M3_GRID_EARLY: isize = 0);

knob!(M3_PIPE_AHEAD: isize = 1);

knob!(CGB_PIPE_MCYCLES: isize = 0);

#[inline]
pub fn mixer_note_stop(ppu: &mut GbFifoPpu) {
    if MIXER_DOT_LAG != 0 {
        ppu.tail_dot0 = ppu.cycle_counter - ppu.lx;
        ppu.mix_run = ppu.lx;
    }
}

pub fn new_gb_fifo_ppu(gb: &mut Gb) -> GbFifoPpu {
    let base = new_ppu_base(gb.cgb_enabled);
    // Nim's object constructor: every field not named is zero.
    let mut result = GbFifoPpu::default();
    result.lcd_control = base.lcd_control;
    result.lcd_status = base.lcd_status;
    result.scy = base.scy;
    result.scx = base.scx;
    result.ly = base.ly;
    result.lyc = base.lyc;
    result.bgp = base.bgp;
    result.obp0 = base.obp0;
    result.obp1 = base.obp1;
    result.wy = base.wy;
    result.wx = base.wx;
    result.vram = base.vram;
    result.vram_bank = base.vram_bank;
    result.sprite_table = base.sprite_table;
    result.pram = base.pram;
    result.palette_index = base.palette_index;
    result.auto_increment = base.auto_increment;
    result.obj_pram = base.obj_pram;
    result.obj_palette_index = base.obj_palette_index;
    result.obj_auto_increment = base.obj_auto_increment;
    result.hdma5 = base.hdma5;
    result.off_wc = -1;
    result.hdma_src = base.hdma_src;
    result.hdma_dst = base.hdma_dst;
    result.hdma_active = base.hdma_active;
    result.window_trigger = base.window_trigger;
    result.win_check_dot = -1;
    result.win_check_dot2 = -1;
    result.wy_cmp = base.wy;
    result.current_window_line = -1;
    result.win_lx = WIN_LX_OFF;
    result.win_idx_residue = -1;
    result.stat_chg_dot = STAT_NO_HOLD;
    result.obj_fix_from = OBJ_FIX_OFF;
    result.obj_abort_last = OBJ_ABORT_LAST_OFF;
    result.lcdc2_flip = [NO_LCDC2_FLIP, NO_LCDC2_FLIP];
    result.tdsel_dot = NO_TDSEL_CHANGE;
    result.tdsel_addr = TDSEL_ADDR_OFF;
    result.map_dot = NO_MAP_CHANGE;
    result.obj_hi_dot = OBJ_HI_DOT_OFF;
    result.vdma_lost_dot = -1;
    result.old_stat_flag = base.old_stat_flag;
    result.first_line = base.first_line;
    result.cycle_counter = base.cycle_counter;
    result.framebuffer = base.framebuffer;
    result.frame = base.frame;
    result.ran_bios = base.ran_bios;
    result.sprites = Vec::new();
    result.scan_line = -1;
    result.cgb = gb.cgb_enabled;
    if STAT_IRQ_SPLIT {
        result.irq_mode = base.irq_mode;
        result.irq_ly = base.irq_ly;
    }
    result
}

pub fn fifo_arm_window(ppu: &mut GbFifoPpu) {
    if WIN_EN_REVOKE_ANY {
        if ppu.win_defer > 0u8
            && !ppu.win_revoking
            && !window_enabled(ppu)
            && ppu.fetching_window
            && ppu.fetcher_x == 0
        {
            ppu.win_revoking = true;
            ppu.win_defer = CGB_WIN_REVOKE_LAG as u8;
        }
    }
    if DMG_WIN_LAST_PX_CARRY != 0 {
        if !ppu.cgb && !window_enabled(ppu) {
            ppu.win_carry_gap = true;
        }
    }
    if WIN_EN_HOLD > 0 {
        if ppu.win_hold > 0u8 {
            return;
        }
    }
    ppu.win_lx = if ppu.fetching_window {
        if window_enabled(ppu) { (ppu.wx as i32) - 8 } else { WIN_LX_OFF }
    } else if !window_enabled(ppu) && WIN_EN_HOLD == 0 {
        WIN_LX_OFF
    } else if ppu.window_trigger {
        let target = (ppu.wx as i32) - 7;
        let first = -((7 & (ppu.scx as isize)) as i32);
        if WIN_START_PRE_PIXEL != 0 {
            if target == first - 1 { first } else { target }
        } else {
            target
        }
    } else {
        WIN_LX_OFF
    };
}

pub fn reset_render_scratch(ppu: &mut GbFifoPpu) {
    fifo_clear(&mut ppu.fifo);
    fifo_clear(&mut ppu.fifo_sprite);
    ppu.fetch_counter = 0;
    ppu.fetcher_x = 0;
    if WIN_FINE_PAD != 0 {
        ppu.win_pad = 0i32;
    }
    ppu.lazy_end = 0;
    ppu.off_wc = -1;
    ppu.scx_fine = 0;
    if SCX_FINE_LATCH_LIVE {
        ppu.scx_latch_until = -1i32;
        ppu.scx_live_fine = 0i32;
    }
    if SCX_STORE_STALL_DOTS != 0 {
        ppu.scx_stall = 0i32;
    }
    fifo_arm_scx(ppu);
    ppu.lx = 0;
    ppu.smooth_scroll_sampled = false;
    ppu.dropped_first_fetch = false;
    ppu.head_cycle = false;
    ppu.fetching_window = false;
    ppu.fetching_sprite = false;
    if DMG_WIN_LAST_PX_CARRY != 0 {
        ppu.win_carry = false;
        ppu.win_carry_gap = false;
    }
    ppu.win_lx = WIN_LX_OFF;
    ppu.win_hold = 0u8;
    if WIN_EN_REVOKE_ANY {
        ppu.win_defer = 0u8;
        ppu.win_revoking = false;
    }
    ppu.obj_penalty = 0;
    ppu.obj_tile_fx = -1;
    ppu.obj_fix_from = OBJ_FIX_OFF;
    ppu.obj_hi_dot = OBJ_HI_DOT_OFF;
    ppu.vdma_tail_busy = 0u32;
    ppu.vdma_lost_dot = -1;
    ppu.obj_abort_last = OBJ_ABORT_LAST_OFF;
    ppu.lcdc2_flip[0] = NO_LCDC2_FLIP;
    ppu.lcdc2_flip[1] = NO_LCDC2_FLIP;
    ppu.tdsel_dot = NO_TDSEL_CHANGE;
    ppu.tdsel_addr = TDSEL_ADDR_OFF;
    ppu.map_dot = NO_MAP_CHANGE;
    ppu.m3_delay = 0u8;
    ppu.tile_num = 0;
    ppu.tile_attrs = 0;
    ppu.tile_data_low = 0;
    ppu.tile_data_high = 0;
    ppu.mix = [GbMixHold::default(); MIX_HOLD as usize];
    ppu.tail_dot0 = TAIL_DOT0_OFF;
    ppu.sprites = Vec::new();
    ppu.scan_next = 0;
    ppu.scan_line = -1;
}

knob!(OAM_SCAN_DMA_LOCK: isize = 1);

pub const OAM_SCAN_DOTS: i32 = 80i32;
knob!(OBJ_SCAN_DOT_ADJ: i32 = 0);

knob!(OAM_SCAN_DMA_HOLD: isize = 1);

knob!(OAM_SCAN_DMA_EDGE_DS: isize = 1);
knob!(SCX_LATCH_LCDON_EXTRA: isize = 1);
knob!(SCX_LATCH_LCDON_EXTRA_CGB: isize = 2);
knob!(CGB_OBJ_LAST_PX_YIELDS: isize = 1);

knob!(CGB_OBJ_FETCH_OFF: isize = 1);

knob!(LCD_ON_LINE_NO_SCAN: isize = 1);

/// Nim template `obj_fetch_on`.
#[inline(always)]
pub fn obj_fetch_on(ppu: &GbFifoPpu) -> bool {
    if CGB_OBJ_FETCH_OFF != 0 { sprite_enabled(ppu) || ppu.cgb } else { sprite_enabled(ppu) }
}

#[inline]
pub fn obj_scan_height(ppu: &GbFifoPpu, dot: i32) -> isize {
    let mut b = ppu.lcd_control & 0x04u8;
    if ppu.lcdc2_flip[0] > dot && ppu.lcdc2_flip[0] < OAM_SCAN_DOTS {
        b = b ^ 0x04u8;
        if ppu.lcdc2_flip[1] > dot && ppu.lcdc2_flip[1] < OAM_SCAN_DOTS {
            b = b ^ 0x04u8;
        }
    }
    if b != 0 { 16 } else { 8 }
}

#[inline]
pub fn obj_scan_on_line(gb: &mut Gb, s: GbSprite, d: i32) -> bool {
    let mut result = sprite_on_line(s, gb.ppu.ly, obj_scan_height(&gb.ppu, d));
    if CGB_OBJ_SCAN_LEAD != 0 {
        if gb.cgb_enabled {
            const L: i32 = CGB_OBJ_SCAN_LEAD as i32;
            if gb.memory.current_speed == 0 {
                result = result || sprite_on_line(s, gb.ppu.ly, obj_scan_height(&gb.ppu, d - L));
            } else {
                result = sprite_on_line(s, gb.ppu.ly, obj_scan_height(&gb.ppu, d + L));
            }
        }
    }
    result
}

#[inline]
pub fn fifo_scan_lcdc2_live(ppu: &GbFifoPpu) -> bool {
    ppu.lcdc2_flip[0] >= 0i32 && ppu.lcdc2_flip[0] < OAM_SCAN_DOTS
}

#[inline(never)]
pub fn fifo_scan_sprites_lcdc2(gb: &mut Gb) -> Vec<GbSprite> {
    let mut result: Vec<GbSprite> = Vec::new();
    let mut sprite_addr: isize = 0;
    while sprite_addr <= 0x9C {
        let s = GbSprite {
            y: gb.ppu.sprite_table[sprite_addr as usize],
            x: gb.ppu.sprite_table[(sprite_addr + 1) as usize],
            tile_num: gb.ppu.sprite_table[(sprite_addr + 2) as usize],
            attributes: gb.ppu.sprite_table[(sprite_addr + 3) as usize],
            oam_idx: sprite_addr as u8,
        };
        let d = ((sprite_addr >> 1) as i32) + OBJ_SCAN_DOT_ADJ;
        if obj_scan_on_line(gb, s, d) {
            let mut idx: usize = 0;
            while idx < result.len() && s.x >= result[idx].x {
                idx += 1;
            }
            result.insert(idx, s);
            if result.len() >= 10 {
                break;
            }
        }
        sprite_addr += 4;
    }
    gb.ppu.lcdc2_flip[0] = NO_LCDC2_FLIP;
    gb.ppu.lcdc2_flip[1] = NO_LCDC2_FLIP;
    result
}

pub fn fifo_get_sprites(gb: &mut Gb) -> Vec<GbSprite> {
    if fifo_scan_lcdc2_live(&gb.ppu) {
        return fifo_scan_sprites_lcdc2(gb);
    }
    gb.ppu.lcdc2_flip[0] = NO_LCDC2_FLIP;
    gb.ppu.lcdc2_flip[1] = NO_LCDC2_FLIP;
    let mut result: Vec<GbSprite> = Vec::new();
    let mut sprite_addr: isize = 0;
    while sprite_addr <= 0x9C {
        let s = GbSprite {
            y: gb.ppu.sprite_table[sprite_addr as usize],
            x: gb.ppu.sprite_table[(sprite_addr + 1) as usize],
            tile_num: gb.ppu.sprite_table[(sprite_addr + 2) as usize],
            attributes: gb.ppu.sprite_table[(sprite_addr + 3) as usize],
            oam_idx: sprite_addr as u8,
        };
        if sprite_on_line(s, gb.ppu.ly, sprite_height(&gb.ppu)) {
            let mut idx: usize = 0;
            while idx < result.len() && s.x >= result[idx].x {
                idx += 1;
            }
            result.insert(idx, s);
            if result.len() >= 10 {
                break;
            }
        }
        sprite_addr += 4;
    }
    result
}

knob!(OAMDMA_FREEZE_BUS: isize = 1);
knob!(OAMDMA_FREEZE_DEST_LEAD: isize = 1 - OAMDMA_HALT_GRACE);

#[inline]
pub fn oam_dma_frozen(gb: &mut Gb) -> bool {
    if OAMDMA_FREEZE_BUS == 0 {
        false
    } else {
        gb.memory.dma_busy
            && gb.cpu.halted
            && !matches!(gb.boot_model, bmCgb0 | bmCgbABCDE | bmAgb)
    }
}

#[inline(never)]
pub fn oam_dma_frozen_bus(gb: &mut Gb) -> (u8, u8) {
    let mut dst = gb.memory.dma_position + OAMDMA_FREEZE_DEST_LEAD;
    if dst > 0x9F {
        dst = 0x9F;
    }
    dst = dst & !1;
    let drv: u8;
    if gb.memory.dma_openbus {
        drv = 0xFFu8;
    } else {
        let mut src = (gb.memory.current_dma_source as isize) + dst;
        if src >= 0xE000 {
            src = src & !0x2000;
        }
        drv = read_byte(gb, src);
    }
    let w = ((gb.ppu.sprite_table[(dst + 1) as usize] as u16) << 8)
        | (gb.ppu.sprite_table[dst as usize] as u16);
    let v = (w | ((drv as u16) * 0x0101u16)) & 0xFFFCu16;
    ((v & 0xFFu16) as u8, (v >> 8) as u8)
}

#[inline]
pub fn scan_latch_burst(ppu: &mut GbFifoPpu) {
    let mut a: isize = 0x9C;
    if ppu.sprites.len() >= 10 {
        a = 0;
        for s in ppu.sprites.iter() {
            a = core::cmp::max(a, s.oam_idx as isize);
        }
    }
    ppu.scan_y_latch = ppu.sprite_table[a as usize];
    ppu.scan_x_latch = ppu.sprite_table[(a + 1) as usize];
}

nim_enum! {
    pub enum ScanBus { sbScan, sbDma, sbCpu }
}
pub use ScanBus::*;

/// Nim's default `blocked = sbScan` is passed explicitly by every caller.
pub fn oam_scan_advance(gb: &mut Gb, upto: i32, blocked: ScanBus) {
    if gb.ppu.scan_line != gb.ppu.ly as i32 {
        gb.ppu.sprites.clear();
        gb.ppu.scan_next = 0;
        gb.ppu.scan_line = gb.ppu.ly as i32;
    }
    while gb.ppu.scan_next < 40 && 2 * gb.ppu.scan_next + OBJ_SCAN_DOT_ADJ < upto {
        let sprite_addr = (gb.ppu.scan_next as isize) * 4;
        let dot = 2 * gb.ppu.scan_next + OBJ_SCAN_DOT_ADJ;
        gb.ppu.scan_next += 1;
        if blocked == sbCpu {
            continue;
        }
        if blocked == sbDma {
            if OAM_SCAN_DMA_HOLD == 0 {
                continue;
            } else {
                if oam_dma_frozen(gb) {
                    let (y, x) = oam_dma_frozen_bus(gb);
                    gb.ppu.scan_y_latch = y;
                    gb.ppu.scan_x_latch = x;
                }
            }
        } else {
            gb.ppu.scan_y_latch = gb.ppu.sprite_table[sprite_addr as usize];
            gb.ppu.scan_x_latch = gb.ppu.sprite_table[(sprite_addr + 1) as usize];
        }
        let s = GbSprite {
            y: gb.ppu.scan_y_latch,
            x: gb.ppu.scan_x_latch,
            tile_num: gb.ppu.sprite_table[(sprite_addr + 2) as usize],
            attributes: gb.ppu.sprite_table[(sprite_addr + 3) as usize],
            oam_idx: sprite_addr as u8,
        };
        if obj_scan_on_line(gb, s, dot) {
            let mut idx: usize = 0;
            while idx < gb.ppu.sprites.len() && s.x >= gb.ppu.sprites[idx].x {
                idx += 1;
            }
            gb.ppu.sprites.insert(idx, s);
            if gb.ppu.sprites.len() >= 10 {
                gb.ppu.scan_next = 40;
            }
        }
    }
    if upto >= OAM_SCAN_DOTS {
        gb.ppu.lcdc2_flip[0] = NO_LCDC2_FLIP;
        gb.ppu.lcdc2_flip[1] = NO_LCDC2_FLIP;
    }
}

pub fn fifo_oam_lock_change(gb: &mut Gb, taking: bool) {
    if mode_flag(&gb.ppu) == 2 {
        if OAM_SCAN_DMA_EDGE_DS != 0 {
            let upto = if gb.memory.current_speed != 0u8 {
                gb.ppu.cycle_counter - (OAM_SCAN_DMA_EDGE_DS as i32)
            } else {
                gb.ppu.cycle_counter
            };
            oam_scan_advance(gb, upto, if taking { sbScan } else { sbDma });
        } else {
            let upto = gb.ppu.cycle_counter;
            oam_scan_advance(gb, upto, if taking { sbScan } else { sbDma });
        }
    }
}

pub fn fifo_oam_bus_taken(gb: &mut Gb) {
    if OAM_SCAN_DMA_LOCK != 0 {
        if mode_flag(&gb.ppu) == 2 && !gb.memory.dma_busy {
            let upto = gb.ppu.cycle_counter;
            oam_scan_advance(gb, upto, sbScan);
            let upto = gb.ppu.cycle_counter + 4i32;
            oam_scan_advance(gb, upto, sbCpu);
        }
    }
}

knob!(SCX_FINE_BORROW: isize = 1);

knob!(SCX_FINE_BORROW_DMG_LEAD: isize = 1);

pub fn fifo_arm_scx(ppu: &mut GbFifoPpu) {
    if SCX_FINE_LATCH_LIVE {
        if ppu.scx_latch_until >= 0i32 && ppu.cycle_counter <= ppu.scx_latch_until {
            let want: isize =
                ((ppu.scx & 7) as isize) - (if ppu.cgb { 0 } else { SCX_FINE_BORROW_DMG_LEAD });
            let mut extra = 0i32;
            if SCX_FINE_LATCH_WRAP != 0 {
                let consumed = (ppu.cycle_counter - (ppu.scx_latch_slot as i32)) & 7i32;
                if (want as i32) < consumed {
                    extra = SCX_FINE_LATCH_WRAP;
                    ppu.scx_latch_until += SCX_FINE_LATCH_WRAP;
                }
            }
            if SCX_LIVE_BORROW_LATCHED {
                if SCX_WRAP_BORROW != 0 {
                    ppu.scx_fine += (want - (ppu.scx_live_fine as isize)) + (extra as isize);
                }
                ppu.lx -= ((want - (ppu.scx_live_fine as isize)) as i32) + extra;
                ppu.scx_live_fine = want as i32;
            } else {
                ppu.lx -= ((want - ppu.scx_fine) as i32) + extra;
                ppu.scx_fine = want;
            }
        }
    }
    if SCX_WRAP_BORROW != 0 {
        ppu.scx_tile = ((ppu.scx as isize) >> 3)
            - SCX_FINE_BORROW
                * core::cmp::max(0, (ppu.scx_fine - ((ppu.scx as isize) & 7) + 7) >> 3);
    } else {
        ppu.scx_tile = ((ppu.scx as isize) >> 3)
            - SCX_FINE_BORROW * ((((ppu.scx as isize) & 7) < ppu.scx_fine) as isize);
    }
}

pub fn fifo_scx_store_stall(ppu: &mut GbFifoPpu, old_scx: u8) {
    if SCX_STORE_STALL_DOTS != 0 {
        if mode_flag(ppu) == 3u8
            && ppu.smooth_scroll_sampled
            && ((ppu.scx as isize) & 7) < ((old_scx as isize) & 7)
        {
            ppu.scx_stall += SCX_STORE_STALL_DOTS;
        }
    }
}

#[inline]
pub fn win_wx0_tile1(ppu: &GbFifoPpu) -> bool {
    ppu.cgb && ppu.fetching_window && ppu.wx == 0u8 && ppu.scx_fine != 0
}

#[inline]
pub fn win_line_start_lx(ppu: &mut GbFifoPpu, wx: i32) {
    let s = (ppu.scx & 7) as i32;
    ppu.lx = -core::cmp::max(0i32, 7i32 - wx) - s;
    if WIN_WX0_SCX_DOT != 0 {
        ppu.lx -= (wx == 0i32 && (1i32..=6i32).contains(&s)) as i32;
    }
    if WIN_FINE_PAD != 0 {
        ppu.win_pad = if wx > 0i32 && wx < (WIN_LINE_START_WX as i32) { s } else { 0i32 };
        ppu.win_pad_lx = ppu.lx + s - 1;
    }
}

pub fn fifo_sample_smooth_scroll(ppu: &mut GbFifoPpu) {
    ppu.smooth_scroll_sampled = true;
    ppu.scx_fine = ((ppu.scx & 7) as isize) - (if ppu.cgb { 0 } else { SCX_FINE_BORROW_DMG_LEAD });
    if SCX_FINE_LATCH_LIVE && SCX_LIVE_BORROW_LATCHED {
        ppu.scx_live_fine = ppu.scx_fine as i32;
    }
    fifo_arm_scx(ppu);
    if SCX_FINE_LATCH_LIVE {
        ppu.scx_latch_until = ppu.cycle_counter + ((ppu.scx & 7) as i32);
        if SCX_LATCH_LCDON_EXTRA != 0 || SCX_LATCH_LCDON_EXTRA_CGB != 0 {
            if ppu.first_line {
                ppu.scx_latch_until += if ppu.cgb {
                    SCX_LATCH_LCDON_EXTRA_CGB as i32
                } else {
                    SCX_LATCH_LCDON_EXTRA as i32
                };
            }
        }
        if SCX_FINE_LATCH_WRAP != 0 {
            ppu.scx_latch_slot = (ppu.cycle_counter & 7i32) as u8;
        }
    }
    if ppu.fetching_window {
        let wx = ppu.wx as i32;
        win_line_start_lx(ppu, wx);
        if WIN_WX0_PHASE == 0 {
            if ppu.wx == 0 {
                ppu.lx += 1;
                if (ppu.scx & 7) > 0 {
                    ppu.lx -= 1;
                }
            }
        } else {
            if WIN_WX0_SCX_DOT != 0 {
                ppu.fetch_counter += (ppu.wx == 0u8 && (ppu.scx & 7) != 7u8) as isize;
            } else {
                ppu.fetch_counter += (ppu.wx == 0u8 && (ppu.scx & 7) == 0u8) as isize;
            }
        }
    } else {
        ppu.lx = (-(7 & (ppu.scx as isize))) as i32;
    }
}

pub fn fifo_reset_bg(ppu: &mut GbFifoPpu, fetching_window: bool) {
    if WIN_ABORT_PUSH_POS {
        if fetching_window {
            ppu.win_bg_push = ppu.lx + (ppu.fifo.size as i32);
        }
    }
    fifo_clear(&mut ppu.fifo);
    mixer_note_stop(ppu);
    ppu.fetcher_x = 0;
    if WIN_RESTART_COUNTER == 0 && CGB_WIN_RESTART_COUNTER == 0 {
        ppu.fetch_counter = 0;
    } else {
        ppu.fetch_counter = if !fetching_window {
            0
        } else if ppu.cgb {
            (CGB_WIN_RESTART_COUNTER as i32) as isize
        } else {
            (WIN_RESTART_COUNTER as i32) as isize
        };
    }
    ppu.head_cycle = false;
    ppu.fetching_window = fetching_window;
    if WIN_FINE_PAD != 0 {
        ppu.win_pad = 0i32;
    }
    ppu.obj_tile_fx = -1;
    if fetching_window {
        ppu.current_window_line += 1;
    }
    if WIN_EN_HOLD > 0 {
        ppu.win_hold = 0u8;
    }
    fifo_arm_window(ppu);
}

#[inline]
pub fn win_start_reset(ppu: &mut GbFifoPpu) {
    if WIN_TAIL_FLAG_LEAD != 0 {
        ppu.win_tail_end = if ppu.lx >= (GB_WIDTH as i32) - ppu.m3_lead {
            ppu.cycle_counter + 7 - ppu.m3_lead + ((GB_WIDTH as i32) - 1 - ppu.lx)
        } else {
            0
        };
    }
    if WIN_PRE_PX_PHASE != 0 {
        if ppu.win_hold == 0u8 && ((ppu.wx as i32) - 7 == ppu.lx - 1 || ppu.win_pre_old) {
            ppu.win_pre_old = false;
            ppu.lx -= 1;
            fifo_reset_bg(ppu, true);
            ppu.fetch_counter = 1;
            return;
        }
    }
    fifo_reset_bg(ppu, true);
}

pub fn fifo_reset_sprite(ppu: &mut GbFifoPpu) {
    fifo_clear(&mut ppu.fifo_sprite);
    ppu.fetching_sprite = false;
    ppu.obj_penalty = 0;
    ppu.obj_fix_from = OBJ_FIX_OFF;
    ppu.obj_hi_dot = OBJ_HI_DOT_OFF;
    if VDMA_M3_PORT != 0 {
        ppu.vdma_tail_busy = 0u32;
    }
    ppu.win_pre_old = false;
    if WIN_ABORT_PUSH_POS {
        ppu.win_bg_push = i32::MIN;
    }
    if CGB_WIN_CUT_PLANES {
        ppu.win_idx_residue = -1;
    }
    if WIN_EN_REVOKE_ANY {
        ppu.win_defer = 0u8;
        ppu.win_revoking = false;
    }
    ppu.tdsel_dot = NO_TDSEL_CHANGE;
    if CGB_MAP_ANY {
        ppu.map_dot = NO_MAP_CHANGE;
    }
    if CGB_TDSEL_IDX_DOTS > 0 {
        if ppu.tdsel_addr > 0 {
            ppu.tdsel_addr = ppu.tdsel_addr & ((1i32 << TDSEL_IDX_SHIFT) - 1);
        }
    }
}

pub fn try_push_bg_pixels(gb: &mut Gb) -> bool {
    if gb.ppu.fifo.size == 0 {
        // PORT: Nim declares `bg_en` only under `when BG_EN_AT_MIX == 0`.
        let bg_en = if BG_EN_AT_MIX == 0 { bg_display(&gb.ppu) || gb.cgb_native } else { false };
        gb.ppu.fetcher_x += 1;
        gb.ppu.fifo.head = 0;
        gb.ppu.fifo.tail = 8;
        gb.ppu.fifo.size = 8;
        let attrs = gb.ppu.tile_attrs;
        let flip = (attrs & 0b0010_0000) != 0;
        let palette = attrs & 0x7;
        let obj_to_bg = (attrs & 0x80) >> 7;
        let lo = gb.ppu.tile_data_low;
        let hi = gb.ppu.tile_data_high;
        for col in 0..8isize {
            let shift = if flip { col } else { 7 - col };
            let color = (((hi >> shift) & 0x1) << 1) | ((lo >> shift) & 0x1);
            gb.ppu.fifo.data[col as usize] = GbPixel {
                color: if BG_EN_AT_MIX == 0 {
                    if bg_en { color } else { 0u8 }
                } else {
                    color
                },
                palette: palette,
                oam_idx: 0,
                obj_to_bg: obj_to_bg,
            };
        }
        return true;
    }
    false
}

pub fn fifo_head_window(ppu: &mut GbFifoPpu) {
    if DMG_WIN_LAST_PX_CARRY != 0 {
        if ppu.win_carry && window_enabled(ppu) {
            ppu.win_carry = false;
            ppu.fetching_window = true;
            ppu.current_window_line += 1;
            if WIN_CARRY_REACT_LINES != 0 {
                if ppu.win_carry_gap {
                    ppu.current_window_line += WIN_CARRY_REACT_LINES;
                }
            }
            ppu.win_carry_gap = false;
            ppu.fetcher_x = WIN_CARRY_TILE;
            fifo_arm_window(ppu);
            return;
        }
        if WIN_CARRY_HEAD_DROP != 0 {
            ppu.win_carry = false;
        }
    }
    if WIN_LINE_START_LATCH != 0 {
        if !ppu.fetching_window
            && window_enabled(ppu)
            && ppu.window_trigger
            && ppu.wx < (WIN_LINE_START_WX as u8)
        {
            ppu.fetching_window = true;
            ppu.current_window_line += 1;
            fifo_arm_window(ppu);
        }
    }
    if WIN_HEAD_ABSORB != 0 {
        if ppu.fetching_window {
            ppu.fetch_counter = -(core::cmp::max(0i32, (ppu.wx as i32) - 1) as isize);
        }
    }
}

pub fn fifo_head_window_late(ppu: &mut GbFifoPpu) {
    if ppu.fetching_window
        || !ppu.dropped_first_fetch
        || !window_enabled(ppu)
        || ppu.wx >= (WIN_LINE_START_WX as u8)
    {
        return;
    }
    if ppu.lx > -((7 & (ppu.scx as isize)) as i32) {
        return;
    }
    fifo_reset_bg(ppu, true);
    let wx = ppu.wx as i32;
    win_line_start_lx(ppu, wx);
    if WIN_HEAD_ABSORB != 0 {
        ppu.fetch_counter = -(core::cmp::max(0i32, (ppu.wx as i32) - 1) as isize);
    }
}

#[inline(never)]
pub fn fifo_wx_store_head(ppu: &mut GbFifoPpu, old_wx: u8) {
    if ppu.fetching_window || !ppu.window_trigger || !window_enabled(ppu) {
        return;
    }
    if !(ppu.dropped_first_fetch && ppu.head_cycle) {
        return;
    }
    let s = (ppu.scx & 7) as i32;
    let pos = (ppu.fetch_counter as i32) - s;
    let w = ppu.wx as i32;
    let pre = 6i32 - s;
    if (old_wx as i32) == pre && pos > pre {
        ppu.win_lx = -s;
        ppu.win_pre_old = true;
        return;
    }
    if w < (WIN_LINE_START_WX as i32) {
        if w >= pos {
            fifo_reset_bg(ppu, true);
            ppu.head_cycle = true;
            ppu.fetch_counter = ((pos + s) as isize) - (core::cmp::max(0i32, w - 1) as isize);
            if ppu.smooth_scroll_sampled {
                win_line_start_lx(ppu, w);
            }
        }
    } else if w == pre && pos > pre {
        ppu.win_lx = WIN_LX_OFF;
    }
}

#[inline(never)]
pub fn fetcher_window_abort(ppu: &mut GbFifoPpu) -> isize {
    ppu.fetching_window = false;
    let lead = if ppu.cgb { 0i32 } else { WIN_ABORT_COL_LEAD as i32 };
    let pushed = ppu.fetcher_x > 0;
    ppu.fetcher_x = ((ppu.lx + (ppu.fifo.size as i32) + lead) / 8) as isize;
    let mut result = ppu.fetcher_x;
    if WIN_ABORT_PUSH_POS {
        if !pushed && !ppu.cgb && ppu.win_bg_push != i32::MIN {
            result = core::cmp::max(result, ((ppu.win_bg_push + lead) / 8) as isize);
        }
    }
    fifo_arm_window(ppu);
    if WIN_EN_HOLD > 0 {
        if ppu.win_lx == ppu.lx {
            ppu.win_lx = WIN_LX_OFF;
        }
    }
    result
}

pub fn tick_bg_fetcher(gb: &mut Gb) {
    match FETCHER_ORDER[(gb.ppu.fetch_counter + 5) as usize] {
        fsGetTile => {
            if M3_THROWAWAY_DOTS == 4 {
                if gb.ppu.head_cycle && !gb.ppu.smooth_scroll_sampled {
                    fifo_sample_smooth_scroll(&mut gb.ppu);
                }
            }
            let mut bg_col = gb.ppu.fetcher_x;
            // PORT: Nim declares `residue` only under `when CGB_WIN_CUT_PLANES`.
            let mut residue: i16 = if CGB_WIN_CUT_PLANES {
                if CGB_WIN_FALL_MATCH { gb.ppu.win_idx_residue } else { -1i16 }
            } else {
                -1i16
            };
            if WIN_EN_ABORT != 0 {
                if gb.ppu.fetching_window
                    && (!window_enabled(&gb.ppu)
                        || (CGB_WE_ENABLE_FETCH_LATE != 0
                            && gb.ppu.cgb
                            && gb.ppu.cycle_counter < gb.we_on_dot))
                    && (CGB_WE_DISABLE_LATE == 0
                        || !gb.ppu.cgb
                        || gb.ppu.cycle_counter >= gb.we_off_dot)
                {
                    if CGB_WIN_CUT_PLANES {
                        residue = gb.ppu.win_idx_residue;
                        gb.ppu.win_idx_residue = -1;
                        if residue < 0
                            && gb.ppu.cgb
                            && gb.ppu.fetcher_x == 1
                            && gb.memory.current_speed == 0u8
                            && gb.ppu.cycle_counter == gb.we_off_dot + 1
                        {
                            residue = gb.ppu.tile_data_high as i16;
                        }
                    }
                    bg_col = fetcher_window_abort(&mut gb.ppu);
                }
            }
            let mut map_bits = gb.ppu.lcd_control & 0x48u8;
            if CGB_MAP_ANY {
                if gb.ppu.cycle_counter < gb.ppu.map_dot {
                    map_bits = gb.ppu.map_old;
                }
            }
            let (map, offset): (isize, isize) = if gb.ppu.fetching_window {
                let m: isize = if (map_bits & 0x40u8) == 0 { 0x1800 } else { 0x1C00 };
                let o = (gb.ppu.fetcher_x & 0x1F)
                    + (((gb.ppu.current_window_line >> 3) * 32) & 0x3FF);
                (m, o)
            } else {
                let m: isize = if (map_bits & 0x08u8) == 0 { 0x1800 } else { 0x1C00 };
                gb.ppu.fetch_scy = gb.ppu.scy;
                // Nim precedence: `and` binds looser than `+`.
                let o = (((bg_col + gb.ppu.scx_tile) & 0x1F)
                    + ((((gb.ppu.ly as isize) + (gb.ppu.scy as isize)) >> 3) * 32))
                    & 0x3FF;
                (m, o)
            };
            gb.ppu.tile_num = gb.ppu.vram[0][(map + offset) as usize];
            gb.ppu.tile_attrs = gb.ppu.vram[1][(map + offset) as usize];
            if CGB_WIN_CUT_PLANES {
                if residue >= 0 {
                    gb.ppu.tile_num = residue as u8;
                    if CGB_WIN_FALL_MATCH {
                        gb.ppu.win_idx_residue = -1;
                    }
                }
            }
            if CGB_WX0_TILE1_ZERO != 0 {
                if gb.ppu.fetcher_x == 1 && win_wx0_tile1(&gb.ppu) {
                    gb.ppu.tile_num = 0;
                }
            }
            gb.ppu.fetch_counter += 1;
        }

        fsGetTileDataLow | fsGetTileDataHigh => {
            let mut sel = bg_window_tile_data(&gb.ppu) != 0;
            let mut glitch: isize = 0;
            if CGB_TDSEL_ANY {
                if gb.ppu.cycle_counter <= gb.ppu.tdsel_dot {
                    if gb.ppu.cycle_counter < gb.ppu.tdsel_dot {
                        sel = !sel;
                    } else {
                        if CGB_TDSEL_GLITCH {
                            glitch = if sel { 1 } else { -1 };
                        }
                    }
                }
            }
            let tile_num: isize =
                if sel { gb.ppu.tile_num as isize } else { (gb.ppu.tile_num as i8) as isize };
            let tile_data_tbl: isize = if sel { 0x0000 } else { 0x1000 };
            let tile_ptr = tile_data_tbl + 16 * tile_num;
            let bank_num = ((gb.ppu.tile_attrs & 0b0000_1000) >> 3) as isize;
            let mut tile_row: isize = if gb.ppu.fetching_window
                && (!WIN_OFF_BG_ROW || gb.ppu.cgb || window_enabled(&gb.ppu))
            {
                gb.ppu.current_window_line & 7
            } else if gb.quirks.scy_fetch_latch {
                ((gb.ppu.ly as isize) + (gb.ppu.fetch_scy as isize)) & 7
            } else {
                ((gb.ppu.ly as isize) + (gb.ppu.scy as isize)) & 7
            };
            if (gb.ppu.tile_attrs & 0b0100_0000) != 0 {
                tile_row = 7 - tile_row;
            }
            let low_plane =
                FETCHER_ORDER[(gb.ppu.fetch_counter + 5) as usize] == fsGetTileDataLow;
            let off = tile_ptr + tile_row * 2 + (if low_plane { 0 } else { 1 });
            let mut data = gb.ppu.vram[bank_num as usize][off as usize];
            if CGB_TDSEL_GLITCH {
                if glitch != 0 {
                    if glitch < 0 {
                        data = gb.ppu.tile_num;
                        gb.ppu.tdsel_addr = ((16 * (gb.ppu.tile_num as isize)
                            + tile_row * 2
                            + (if low_plane { 0 } else { 1 }))
                            | (bank_num << TDSEL_ADDR_BANK)
                            | (if CGB_TDSEL_IDX_DOTS > 0 {
                                ((gb.ppu.cycle_counter as isize) + CGB_TDSEL_IDX_DOTS + 1)
                                    << TDSEL_IDX_SHIFT
                            } else {
                                0
                            })) as i32;
                    } else if CGB_TDSEL_IDX_DOTS > 0
                        && (gb.ppu.tdsel_addr >> TDSEL_IDX_SHIFT) > gb.ppu.cycle_counter
                    {
                        data = gb.ppu.tile_num;
                    } else if gb.ppu.tdsel_addr != TDSEL_ADDR_OFF {
                        data = gb.ppu.vram[((gb.ppu.tdsel_addr >> TDSEL_ADDR_BANK) & 1) as usize]
                            [(gb.ppu.tdsel_addr & ((1i32 << TDSEL_ADDR_BANK) - 1)) as usize];
                    }
                } else if sel {
                    gb.ppu.tdsel_addr = (off | (bank_num << TDSEL_ADDR_BANK)) as i32;
                }
            }
            if low_plane {
                gb.ppu.tile_data_low = data;
                gb.ppu.fetch_counter += 1;
                if M3_THROWAWAY_DOTS == 4 {
                    if !gb.ppu.dropped_first_fetch {
                        gb.ppu.dropped_first_fetch = true;
                        gb.ppu.head_cycle = true;
                        gb.ppu.fetch_counter = 0;
                        fifo_head_window(&mut gb.ppu);
                    }
                }
            } else {
                gb.ppu.tile_data_high = data;
                gb.ppu.fetch_counter += 1;
                if M3_THROWAWAY_DOTS == 4 {
                    if !gb.ppu.head_cycle && try_push_bg_pixels(gb) {
                        gb.ppu.fetch_counter = 0;
                    }
                } else {
                    if !gb.ppu.dropped_first_fetch {
                        gb.ppu.dropped_first_fetch = true;
                        gb.ppu.fetch_counter = 0;
                        fifo_head_window(&mut gb.ppu);
                        if !gb.ppu.smooth_scroll_sampled {
                            fifo_sample_smooth_scroll(&mut gb.ppu);
                        }
                    } else if try_push_bg_pixels(gb) {
                        gb.ppu.fetch_counter = 0;
                    }
                }
            }
        }

        fsPushPixel => {
            if try_push_bg_pixels(gb) {
                if M3_THROWAWAY_DOTS == 4 {
                    gb.ppu.head_cycle = false;
                }
                gb.ppu.fetch_counter = 0;
            }
        }

        fsSleep => {
            gb.ppu.fetch_counter += 1;
        }
    }
}

knob!(OBJ_FETCH_DOTS: i32 = 6);
knob!(OBJ_WAIT_SUB: i32 = 3);

knob!(OBJ_TAIL_WALK_REFUND: isize = 1);

knob!(OBJ_PLANE_GAP: i32 = 2);
knob!(OBJ_PLANE1_LAG: i32 = 2);
knob!(OBJ_PLANE1_HEAD: i32 = 4);
knob!(OBJ_HEAD_SLIDE: isize = 1);

knob!(OBJ_DMA_BUS_LEAD: isize = 1);

#[inline(never)]
pub fn obj_oam_dma_read(gb: &mut Gb) {
    if oam_dma_frozen(gb) {
        let (tile, flags) = oam_dma_frozen_bus(gb);
        gb.ppu.sprites[0].tile_num = tile;
        gb.ppu.sprites[0].attributes = flags;
        return;
    }
    let b: u8;
    if gb.memory.dma_openbus {
        b = 0xFFu8;
    } else {
        let lead = OBJ_DMA_BUS_LEAD
            + M3_PIPE_AHEAD
            + (if CGB_PIPE_MCYCLES != 0 || CGB_HALT_PPU_LEAD != 0 {
                if gb.ppu.cgb { CGB_PIPE_MCYCLES + CGB_HALT_PPU_LEAD } else { 0 }
            } else {
                0
            });
        let mut src = (gb.memory.current_dma_source as isize)
            + core::cmp::min(gb.memory.dma_position + lead - 1, 0x9F);
        if src >= 0xE000 {
            src = src & !0x2000;
        }
        b = read_byte(gb, src);
    }
    gb.ppu.sprites[0].tile_num = b;
    gb.ppu.sprites[0].attributes = b;
}

pub fn sprite_merge_planes(gb: &mut Gb, s: GbSprite, lo: u8, hi: u8, lx: i32) {
    let palette = if gb.cgb_native { sprite_cgb_palette(s) } else { sprite_dmg_palette(s) };
    for col in 0..8isize {
        let shift = if sprite_x_flip(s) { col } else { 7 - col };
        let lsb = (lo >> shift) & 0x1;
        let msb = (hi >> shift) & 0x1;
        let color = (msb << 1) | lsb;
        let px = GbPixel {
            color: color,
            palette: palette,
            oam_idx: s.oam_idx,
            obj_to_bg: sprite_priority(s),
        };
        let fifo_col = col + (s.x as isize) - 8 - (lx as isize);
        if fifo_col >= 0 {
            if fifo_col >= gb.ppu.fifo_sprite.size {
                fifo_push(&mut gb.ppu.fifo_sprite, px);
            } else if (px.color != 0 && fifo_get(&gb.ppu.fifo_sprite, fifo_col).color == 0)
                || (gb.cgb_native
                    && px.oam_idx <= fifo_get(&gb.ppu.fifo_sprite, fifo_col).oam_idx
                    && px.color != 0)
            {
                fifo_set(&mut gb.ppu.fifo_sprite, fifo_col, px);
            }
        }
    }
}

pub fn sprite_fetch_merge(gb: &mut Gb) {
    if gb.memory.dma_busy {
        obj_oam_dma_read(gb);
    }
    let s = gb.ppu.sprites[0];
    if OAM_SCAN_DMA_HOLD != 0 {
        gb.ppu.scan_y_latch = s.tile_num;
    }
    gb.ppu.sprites.remove(0);
    let hi_dot = gb.ppu.obj_hi_dot;
    let mut h_hi = sprite_height(&gb.ppu);
    let b_lo: u16;
    let b_hi: u16;
    if gb.ppu.lcdc2_flip[0] <= hi_dot - OBJ_PLANE_GAP {
        let t = sprite_tile_bytes(s, gb.ppu.ly, h_hi);
        b_lo = t.0;
        b_hi = t.1;
    } else {
        h_hi = obj_height_at(&gb.ppu, hi_dot);
        b_lo = sprite_tile_bytes(s, gb.ppu.ly, obj_height_at(&gb.ppu, hi_dot - OBJ_PLANE_GAP)).0;
        b_hi = sprite_tile_bytes(s, gb.ppu.ly, h_hi).1;
    }
    let bank: isize = if gb.cgb_native { sprite_bank_num(s) as isize } else { 0 };
    if CGB_TDSEL_GLITCH {
        if gb.ppu.cgb {
            gb.ppu.tdsel_addr = ((b_hi as isize) | (bank << TDSEL_ADDR_BANK)) as i32;
        }
    }
    while gb.ppu.fifo_sprite.size < 8 {
        fifo_push(
            &mut gb.ppu.fifo_sprite,
            GbPixel { color: 0, palette: 0, oam_idx: 0xFF, obj_to_bg: 0 },
        );
    }
    if hi_dot > gb.ppu.cycle_counter {
        gb.ppu.obj_fix_from = gb.ppu.cycle_counter + 1;
        gb.ppu.obj_fix_bank = bank as i32;
        gb.ppu.obj_fix_lo = gb.ppu.vram[bank as usize][b_lo as usize];
        gb.ppu.obj_fix_h = h_hi as u8;
        gb.ppu.obj_fix_s = s;
    } else {
        gb.ppu.obj_fix_from = OBJ_FIX_OFF;
    }
    let lo = gb.ppu.vram[bank as usize][b_lo as usize];
    let hi = gb.ppu.vram[bank as usize][b_hi as usize];
    let lx = gb.ppu.lx;
    sprite_merge_planes(gb, s, lo, hi, lx);
    gb.ppu.fetching_sprite = gb.ppu.sprites.len() > 0 && gb.ppu.sprites[0].x == s.x;
    if gb.ppu.fetching_sprite {
        gb.ppu.obj_penalty = OBJ_FETCH_DOTS;
        if OBJ_ABORT_LATE {
            gb.ppu.obj_abort_last = gb.ppu.cycle_counter + OBJ_FETCH_DOTS - 1;
        }
        gb.ppu.obj_hi_dot = gb.ppu.cycle_counter + OBJ_FETCH_DOTS + OBJ_PLANE1_LAG
            - (if gb.cgb_enabled { CGB_OBJ_SIZE_LATENCY as i32 } else { 0i32 });
    }
}

/// Nim template `m0_source_lead` (defined under `when STAT_IRQ_SPLIT`).
#[inline(always)]
pub fn m0_source_lead(ppu: &GbFifoPpu, lead: i32) -> i32 {
    if STAT_M0_LEAD_T != 0 && !STAT_M0_LEAD_FIRST_LINE {
        if ppu.first_line { 0i32 } else { lead }
    } else {
        lead
    }
}

pub fn tick_sprite_fetcher(gb: &mut Gb) -> bool {
    // PORT: Nim declares `bg_hold` only under `when OBJ_BG_RUN == 4`.
    let bg_hold = if OBJ_BG_RUN == 4 {
        gb.ppu.obj_tile_fx != (gb.ppu.fetcher_x as i32)
    } else {
        false
    };
    if OBJ_BG_RUN == 4 {
        if gb.ppu.obj_penalty <= 0 {
            gb.ppu.fetching_sprite = false;
            return false;
        }
        if !bg_hold && gb.ppu.fetch_counter != 7 {
            tick_bg_fetcher(gb);
        }
    } else if OBJ_BG_RUN == 1 {
        if gb.ppu.obj_penalty > OBJ_FETCH_DOTS {
            tick_bg_fetcher(gb);
        }
    } else if OBJ_BG_RUN == 2 {
        tick_bg_fetcher(gb);
    } else if OBJ_BG_RUN == 3 {
        if gb.ppu.obj_penalty > OBJ_FETCH_DOTS && gb.ppu.fetch_counter != 0 {
            tick_bg_fetcher(gb);
        }
    }
    gb.ppu.obj_penalty -= 1;
    if gb.ppu.obj_penalty <= 0 {
        sprite_fetch_merge(gb);
        if OBJ_BG_RUN == 4 {
            if bg_hold && !gb.ppu.fetching_sprite {
                gb.ppu.fetching_sprite = true;
                gb.ppu.obj_penalty = 0;
            }
        }
    }
    true
}

pub fn sprite_wins(gb: &mut Gb, bg_color: u8, bg_obj_to_bg: u8, sp_px: GbPixel) -> bool {
    if sprite_enabled(&gb.ppu) && sp_px.color > 0 {
        if gb.cgb_native {
            !bg_display(&gb.ppu) || bg_color == 0 || (bg_obj_to_bg == 0 && sp_px.obj_to_bg == 0)
        } else {
            sp_px.obj_to_bg == 0 || bg_color == 0
        }
    } else {
        false
    }
}

knob!(WIN_REACT_PHASE: isize = 7);

#[inline]
pub fn win_react_last_park(ppu: &GbFifoPpu) -> bool {
    if WIN_REACT_PHASE == 7 { ppu.fifo.size == 1 } else { true }
}

knob!(M3_PIPE_MCYCLES: isize = 0);
knob!(M3_PIPE_DELAY: isize = 2);

knob!(M3_END_EARLY: isize = 0);

knob!(LY0_PIPE_MCYCLES: isize = 0);

pub const LY0_PIPE_ANY: bool = LY0_PIPE_MCYCLES != 0 || M3_PIPE_AHEAD != 0 || CGB_PIPE_MCYCLES != 0;

pub const M3_PIPE_LEAD_ANY: bool =
    M3_PIPE_MCYCLES != 0 || M3_PIPE_DELAY != 0 || M3_END_EARLY != 0 || LY0_PIPE_ANY;

/// Nim template `m3_retire_lx`.
#[inline(always)]
pub fn m3_retire_lx(ppu: &GbFifoPpu) -> i32 {
    if M3_PIPE_MCYCLES == 0 {
        (GB_WIDTH - M3_PIPE_DELAY - M3_END_EARLY) as i32
    } else {
        (GB_WIDTH as i32) - ppu.m3_lead
    }
}

const _: () = assert!(
    M3_PIPE_MCYCLES * 4
        + M3_PIPE_DELAY
        + M3_END_EARLY
        + (if MIXER_PALETTE_BACK > MIXER_PRIORITY_BACK { MIXER_PALETTE_BACK } else { MIXER_PRIORITY_BACK })
        <= MIX_HOLD,
    "MIX_HOLD is too shallow for this lead + mixer tail"
);

pub fn window_reactivate(ppu: &mut GbFifoPpu) {
    let h = (ppu.fifo.head - 1) & 15;
    ppu.fifo.data[h as usize] = ppu.fifo.data[ppu.fifo.head as usize];
    ppu.fifo.data[ppu.fifo.head as usize] = GbPixel { color: 0, palette: 0, oam_idx: 0, obj_to_bg: 0 };
    ppu.fifo.head = h;
    ppu.fifo.size += 1;
}

#[inline(never)]
pub fn fifo_win_retrig_cgb(gb: &mut Gb) {
    if CGB_WX0_TILE1_ZERO != 0 {
        if gb.ppu.fetcher_x == 1 && win_wx0_tile1(&gb.ppu) {
            return;
        }
    }
    match gb.ppu.fetch_counter {
        0 => {
            gb.ppu.fetch_counter = 8;
        }
        2 => {
            if gb.ppu.fetching_window && gb.ppu.fetcher_x > 0 {
                let m: isize = if (gb.ppu.lcd_control & 0x40u8) == 0 { 0x1800 } else { 0x1C00 };
                let o = ((gb.ppu.fetcher_x - 1) & 0x1F)
                    + (((gb.ppu.current_window_line >> 3) * 32) & 0x3FF);
                let num = gb.ppu.vram[0][(m + o) as usize];
                let attrs = gb.ppu.vram[1][(m + o) as usize];
                let sel = bg_window_tile_data(&gb.ppu) != 0;
                let n: isize = if sel { num as isize } else { (num as i8) as isize };
                let mut row = gb.ppu.current_window_line & 7;
                if (attrs & 0b0100_0000) != 0 {
                    row = 7 - row;
                }
                gb.ppu.tile_data_low = gb.ppu.vram[((attrs & 0b0000_1000) >> 3) as usize]
                    [((if sel { 0x0000 } else { 0x1000 }) + 16 * n + row * 2) as usize];
                gb.ppu.fetch_counter = 18;
            }
        }
        _ => {}
    }
}

pub fn window_refuse_start(ppu: &mut GbFifoPpu) {
    let hold = if ppu.cgb { CGB_WIN_EN_HOLD as u8 } else { WIN_EN_HOLD as u8 };
    if hold == 0u8 {
        ppu.win_lx = WIN_LX_OFF;
    } else if ppu.win_hold == 0u8 {
        if WIN_EN_HOLD_ZERO != 0 {
            if ppu.fifo.size == 8 && ppu.window_trigger {
                if WIN_EN_HOLD_ZERO == 2 {
                    let h = (ppu.fifo.head - 1) & 15;
                    ppu.fifo.data[h as usize] =
                        GbPixel { color: 0, palette: 0, oam_idx: 0, obj_to_bg: 0 };
                    ppu.fifo.head = h;
                    ppu.fifo.size += 1;
                } else {
                    ppu.fifo.data[ppu.fifo.head as usize] =
                        GbPixel { color: 0, palette: 0, oam_idx: 0, obj_to_bg: 0 };
                }
            }
        }
        ppu.win_hold = hold;
        ppu.win_lx = ppu.lx + 1;
    } else {
        ppu.win_hold -= 1;
        ppu.win_lx = if ppu.win_hold == 0u8 { WIN_LX_OFF } else { ppu.lx + 1 };
    }
}

#[inline]
pub fn obj_yields_to_window(ppu: &GbFifoPpu) -> bool {
    ppu.lx == ppu.win_lx
        && !ppu.fetching_window
        && ppu.lx + 8 == (ppu.sprites[0].x as i32)
        && (ppu.lx < (GB_WIDTH as i32) - 1 || (CGB_OBJ_LAST_PX_YIELDS != 0 && ppu.cgb))
}

#[inline]
pub fn win_start_reaches_pixels(ppu: &GbFifoPpu) -> bool {
    if DMG_WIN_START_LAST_PX == 0 {
        true
    } else {
        ppu.cgb || ppu.fetching_window || (ppu.wx as isize) != GB_WIDTH + 6
    }
}

#[inline]
pub fn fifo_mix(gb: &mut Gb, bg_px: GbPixel, sp_px: GbPixel, x: i32) -> u16 {
    let bg_color = if BG_EN_AT_MIX != 0 {
        if bg_display(&gb.ppu) {
            bg_px.color
        } else if gb.cgb_native {
            bg_px.color
        } else {
            0u8
        }
    } else {
        bg_px.color
    };
    let use_sprite = sprite_wins(gb, bg_color, bg_px.obj_to_bg, sp_px);
    // PORT: Nim keeps `arr_pram = addr ppu.obj_pram[0]` / `addr ppu.pram[0]`;
    // the array is picked by `use_sprite` at the read below.
    let (px_color, px_palette) =
        if use_sprite { (sp_px.color, sp_px.palette) } else { (bg_color, bg_px.palette) };
    let final_color: isize = if gb.cgb_native {
        px_color as isize
    } else {
        let p = if use_sprite {
            if sp_px.palette == 0 { gb.ppu.obp0 } else { gb.ppu.obp1 }
        } else {
            gb.ppu.bgp
        };
        p[px_color as usize] as isize
    };
    if gb.ppu.sgb_attr {
        let cell = ((gb.ppu.ly as isize) >> 3) * (SGB_ATTR_W as isize) + ((x as isize) >> 3);
        let sgb = gb.sgb.as_ref().unwrap();
        return sgb.pal[((sgb.attr[cell as usize] as isize) * 4 + final_color) as usize];
    }
    let pal_offset = (((px_palette as isize) * 4 + final_color) * 2) as usize;
    // PORT: Nim's `cast[ptr uint16](arr_pram + pal_offset)[]` is a native
    // (little-endian on every target) 16-bit read.
    let arr = if use_sprite { &gb.ppu.obj_pram } else { &gb.ppu.pram };
    u16::from_le_bytes([arr[pal_offset], arr[pal_offset + 1]])
}

#[inline]
pub fn mixer_head_back(gb: &mut Gb) -> i32 {
    (MIXER_PALETTE_BACK as i32) - gb_mixer_latency(gb)
}

pub fn fifo_recompose_span(gb: &mut Gb, front: i32, back: i32, top: i32, run: i32) {
    let mut x = core::cmp::max(core::cmp::max(front - back, gb.ppu.lx - (MIX_HOLD as i32)), run);
    if x < 0 {
        x = 0;
    }
    let hi = core::cmp::min(top, gb.ppu.lx - 1);
    while x <= hi {
        let h = gb.ppu.mix[(x & ((MIX_HOLD as i32) - 1)) as usize];
        let idx = (GB_WIDTH * (gb.ppu.ly as isize) + (x as isize)) as usize;
        let c = fifo_mix(gb, h.bg, h.sp, x);
        gb.ppu.framebuffer[idx] = c;
        x += 1;
    }
}

#[inline]
pub fn mixer_tail_front(ppu: &GbFifoPpu, back: i32, head: i32) -> (i32, i32, i32) {
    let m = ppu.lcd_status & 3u8;
    if m == 3u8 || (MIXER_TAIL_HBLANK != 0 && m == 0u8) {
        let mut front = ppu.lx;
        let mut run = 0i32;
        if MIXER_TAIL_DOTS != 0 {
            run = ppu.mix_run;
            if ppu.fetching_sprite
                || ppu.lx >= (GB_WIDTH as i32)
                || (ppu.fifo.size == 0 && ppu.lx == ppu.mix_run)
            {
                front = ppu.cycle_counter - ppu.tail_dot0;
                run = 0i32;
            }
        } else if MIXER_TAIL_HBLANK != 0 {
            if m == 0u8 {
                front = ppu.cycle_counter - ppu.tail_dot0;
            }
        }
        if MIXER_HEAD_LINGER != 0 {
            if back < head && front - back == 1i32 && run == 0i32 {
                front -= 1;
            }
        }
        (front, (GB_WIDTH as i32) - 1, run)
    } else {
        ((GB_WIDTH as i32) + (MIX_HOLD as i32), -1i32, 0i32)
    }
}

/// Nim's default `skip = 0` is passed explicitly by every caller.
#[inline(never)]
pub fn fifo_recompose_last(gb: &mut Gb, back: i32, skip: i32) {
    let head = mixer_head_back(gb);
    let (front, top, run) = mixer_tail_front(&gb.ppu, back, head);
    fifo_recompose_span(gb, front, back - skip, top, run);
}

#[inline(never)]
pub fn fifo_recompose_at(gb: &mut Gb, back: i32) -> bool {
    let head = mixer_head_back(gb);
    let (front, top, run) = mixer_tail_front(&gb.ppu, back, head);
    if MIXER_PALETTE_OR_HEAD == 0 {
        if front - back == 0i32 && run == 0i32 {
            return false;
        }
    }
    #[cfg(feature = "test_harness")]
    {
        let x = front - back;
        if gb_race_on.get()
            && x >= 0
            && x >= gb.ppu.lx - (MIX_HOLD as i32)
            && x >= run
            && x <= top
            && x <= gb.ppu.lx - 1
        {
            let i = (GB_WIDTH as i32) * (gb.ppu.ly as i32) + x;
            let clean_old = gb.ppu.framebuffer[i as usize];
            let clean_new = gb.ppu.framebuffer[i as usize];
            gb_race_px.with_borrow_mut(|v| v.push(GbRacePx { idx: i, clean_old, clean_new }));
            gb_race_open.set(true);
        }
    }
    fifo_recompose_span(gb, front, back, core::cmp::min(top, front - back), run);
    true
}

#[cfg(feature = "test_harness")]
pub fn fifo_race_close(gb: &mut Gb) {
    if !gb_race_open.get() {
        return;
    }
    gb_race_open.set(false);
    // PORT: Nim's `r = addr gb_race_px[^1]`: the last entry, read then written.
    let r_idx = gb_race_px.with_borrow(|v| v[v.len() - 1].idx);
    let x = r_idx - (GB_WIDTH as i32) * (gb.ppu.ly as i32);
    if x < 0 || x >= (GB_WIDTH as i32) {
        return;
    }
    let h = gb.ppu.mix[(x & ((MIX_HOLD as i32) - 1)) as usize];
    let c = fifo_mix(gb, h.bg, h.sp, x);
    gb_race_px.with_borrow_mut(|v| {
        let n = v.len();
        v[n - 1].clean_new = c;
    });
}
