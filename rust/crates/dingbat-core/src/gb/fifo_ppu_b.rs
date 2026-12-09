//! Second half of fifo_ppu.nim (from `fifo_obj_size_write`): the shifter, the
//! mode 2/3/0/1 line machine, the plain spans, the lazy sync and fifo_tick.

use super::*;

use core::cmp::{max, min};

#[inline(never)]
pub fn fifo_obj_size_write(gb: &mut Gb) {
    if gb.ppu.cycle_counter > gb.ppu.obj_hi_dot {
        return;
    }
    let h = sprite_height(&gb.ppu);
    if h as u8 == gb.ppu.obj_fix_h {
        return;
    }
    gb.ppu.obj_fix_h = h as u8;
    let s = gb.ppu.obj_fix_s;
    let lo = gb.ppu.obj_fix_lo;
    let hi = gb.ppu.vram[gb.ppu.obj_fix_bank as usize][sprite_tile_bytes(s, gb.ppu.ly, h).1 as usize];
    let palette = if gb.cgb_native { sprite_cgb_palette(s) } else { sprite_dmg_palette(s) };
    let clear = GbPixel { color: 0, palette: 0, oam_idx: 0xFF, obj_to_bg: 0 };
    for col in 0..8isize {
        let shift = if sprite_x_flip(s) { col } else { 7 - col };
        let color = ((((hi >> shift) & 0x1) << 1) | ((lo >> shift) & 0x1)) as u8;
        let px = GbPixel { color, palette, oam_idx: s.oam_idx, obj_to_bg: sprite_priority(s) };
        let x = col as i32 + s.x as i32 - 8;
        let k = x - gb.ppu.lx;
        if k >= 0 {
            // Still in the FIFO.
            if k < gb.ppu.fifo_sprite.size as i32 {
                let cur = fifo_get(&gb.ppu.fifo_sprite, k as isize);
                if cur.oam_idx == s.oam_idx && cur.color != 0 {
                    fifo_set(&mut gb.ppu.fifo_sprite, k as isize, if color != 0 { px } else { clear });
                } else if cur.color == 0 && color != 0 {
                    fifo_set(&mut gb.ppu.fifo_sprite, k as isize, px);
                }
            }
        } else if x >= 0 {
            // Already emitted: it is in the mixer's held pairs.
            if MIXER_DOT_LAG != 0 {
                if x >= gb.ppu.lx - MIX_HOLD as i32 {
                    let hidx = (x & (MIX_HOLD as i32 - 1)) as usize;
                    let mut held = gb.ppu.mix[hidx];
                    let owns = held.sp.oam_idx == s.oam_idx && held.sp.color != 0;
                    if owns || (held.sp.color == 0 && color != 0) {
                        held.sp = if color != 0 { px } else { clear };
                        gb.ppu.mix[hidx] = held;
                        let v = fifo_mix(gb, held.bg, held.sp, x);
                        let fi = (GB_WIDTH * gb.ppu.ly as isize + x as isize) as usize;
                        gb.ppu.framebuffer[fi] = v;
                    }
                }
            }
        }
    }
}

/// Nim template: one pixel out of the shifter.
#[inline(always)]
pub fn fifo_emit_pixel(gb: &mut Gb) {
    let bg_px = fifo_shift(&mut gb.ppu.fifo);
    let has_sprite = gb.ppu.fifo_sprite.size > 0;
    let sp_px = if has_sprite { fifo_shift(&mut gb.ppu.fifo_sprite) } else { GbPixel::default() };
    if gb.ppu.lx >= 0 {
        // PORT: dropped when defined(gb_px_trace)
        if MIXER_DOT_LAG != 0 {
            let i = (gb.ppu.lx & (MIX_HOLD as i32 - 1)) as usize;
            gb.ppu.mix[i] = GbMixHold { bg: bg_px, sp: sp_px };
        }
        let lx = gb.ppu.lx;
        let v = fifo_mix(gb, bg_px, sp_px, lx);
        let fi = (GB_WIDTH * gb.ppu.ly as isize + lx as isize) as usize;
        gb.ppu.framebuffer[fi] = v;
    }
    gb.ppu.lx += 1;
}

#[inline(never)]
pub fn fifo_obj_walked_past(ppu: &mut GbFifoPpu) -> bool {
    let x = ppu.sprites[0].x as i32;
    if x < 8i32 || ppu.lx - (x - 8i32) < OBJ_ABORT_LEAD as i32 {
        return false;
    }
    ppu.sprites.remove(0);
    true
}

#[inline]
pub fn win_start_carries(ppu: &GbFifoPpu) -> bool {
    if DMG_WIN_LAST_PX_CARRY == 0 {
        false
    } else {
        !ppu.cgb && ppu.lx == GB_WIDTH as i32 - 1
    }
}

#[inline(never)]
pub fn win_defer_arm(gb: &mut Gb) {
    gb.ppu.win_defer = if gb.ppu.cgb { CGB_WIN_EN_DEFER as u8 } else { DMG_WIN_EN_REVOKE as u8 };
    if gb.ppu.win_defer == 0u8 {
        return;
    }
    gb.ppu.win_revoking = false;
    gb.ppu.wd_dot = gb.ppu.cycle_counter;
    gb.ppu.wd_win_hold = gb.ppu.win_hold;
    gb.ppu.wd_head = gb.ppu.fifo.head;
    gb.ppu.wd_tail = gb.ppu.fifo.tail;
    gb.ppu.wd_size = gb.ppu.fifo.size;
    gb.ppu.wd_fetcher_x = gb.ppu.fetcher_x;
    gb.ppu.wd_fetch_counter = gb.ppu.fetch_counter;
    gb.ppu.wd_obj_tile_fx = gb.ppu.obj_tile_fx;
    gb.ppu.wd_lx = gb.ppu.lx;
    gb.ppu.wd_head_cycle = gb.ppu.head_cycle;
    if MIXER_DOT_LAG != 0 {
        gb.ppu.wd_tail_dot0 = gb.ppu.tail_dot0;
        gb.ppu.wd_mix_run = gb.ppu.mix_run;
    }
    if WIN_REVOKE_DS_PUSH != 0 {
        gb.wd_ds_push = gb.ppu.cgb && gb.memory.current_speed != 0u8;
        if gb.wd_ds_push {
            gb.wd_fifo = gb.ppu.fifo;
            gb.wd_ds_ly = gb.ppu.ly;
        }
    }
}

#[inline(never)]
pub fn win_fall_match(gb: &mut Gb) -> bool {
    let fc = gb.ppu.fetch_counter;
    if gb.ppu.head_cycle || fc < 0 || fc > 7 || gb.memory.current_speed != 0u8 {
        return false;
    }
    gb.ppu.current_window_line += 1;
    gb.ppu.win_lx = WIN_LX_OFF;
    // The pixels left until the FIFO runs out; the match pixel is always emitted.
    let mut r = gb.ppu.fifo.size;
    if fc == 0 && r == 8 {
        r = 1;
    }
    let lo_e = if fc == 3 { gb.ppu.tile_num } else { gb.ppu.tile_data_low };
    let hi_e = if (2..=4).contains(&fc) {
        gb.ppu.tile_num
    } else if fc == 5 {
        gb.ppu.tile_data_low
    } else {
        gb.ppu.tile_data_high
    };
    let flip = (gb.ppu.tile_attrs & 0b0010_0000) != 0;
    for i in 0..r {
        let shift = if flip { i } else { 7 - i };
        let slot = ((gb.ppu.fifo.head + i) & 15) as usize;
        let attrs = gb.ppu.tile_attrs;
        gb.ppu.fifo.data[slot] = GbPixel {
            color: ((((hi_e >> shift) & 1) << 1) | ((lo_e >> shift) & 1)) as u8,
            palette: attrs & 0x7,
            oam_idx: 0,
            obj_to_bg: (attrs & 0x80) >> 7,
        };
    }
    gb.ppu.fifo.size = r;
    gb.ppu.fifo.tail = (gb.ppu.fifo.head + r) & 15;
    // The restart's tile: the BG map at the fetcher's column, then the planes
    // its reads reach before the push `r` dots on.
    let m: isize = if (gb.ppu.lcd_control & 0x08u8) == 0 { 0x1800 } else { 0x1C00 };
    let o: isize = (((gb.ppu.fetcher_x + gb.ppu.scx_tile) & 0x1F)
        + ((((gb.ppu.ly as isize) + (gb.ppu.scy as isize)) >> 3) * 32))
        & 0x3FF;
    let idx = gb.ppu.vram[0][(m + o) as usize];
    let attrs = gb.ppu.vram[1][(m + o) as usize];
    let sel = bg_window_tile_data(&gb.ppu) != 0;
    let num: isize = if sel { idx as isize } else { idx as i8 as isize };
    let mut row: isize = ((gb.ppu.ly as isize) + (gb.ppu.scy as isize)) & 7;
    if (attrs & 0b0100_0000) != 0 {
        row = 7 - row;
    }
    let bank = ((attrs & 0b0000_1000) >> 3) as usize;
    let a: isize = (if sel { 0x0000 } else { 0x1000 }) + 16 * num + row * 2;
    gb.ppu.fetch_scy = gb.ppu.scy;
    gb.ppu.tile_num = idx;
    gb.ppu.tile_attrs = attrs;
    if r >= 3 {
        gb.ppu.tile_data_low = gb.ppu.vram[bank][a as usize];
    }
    gb.ppu.tile_data_high = if r >= 5 { gb.ppu.vram[bank][(a + 1) as usize] } else { idx };
    gb.ppu.win_idx_residue = match r {
        1 => idx as i16,
        3 => gb.ppu.tile_data_low as i16,
        5 => gb.ppu.tile_data_high as i16,
        _ => -1i16,
    };
    gb.ppu.fetch_counter = 7;
    gb.ppu.fetcher_x = ((gb.ppu.lx + r as i32 + (gb.ppu.scx & 7) as i32) / 8) as isize;
    // PORT: dropped when defined(gb_win_trace)
    true
}

#[inline(never)]
pub fn fifo_pad_unpop(ppu: &mut GbFifoPpu) {
    let pad = ppu.win_pad as isize;
    ppu.win_pad = 0i32;
    // A WX store since the start moved the compare: no longer s - 1 pops in.
    if ppu.lx != ppu.win_pad_lx {
        return;
    }
    ppu.fifo.head = (ppu.fifo.head - pad) & 15;
    ppu.fifo.size += pad;
    let h = ppu.fifo.head as usize;
    ppu.fifo.data[h] = GbPixel::default();
}

pub fn tick_shifter(gb: &mut Gb) {
    if gb.ppu.fifo.size > 0 {
        if !gb.ppu.smooth_scroll_sampled {
            fifo_sample_smooth_scroll(&mut gb.ppu);
        }
        // Object trigger, before the pop.
        if obj_fetch_on(&gb.ppu)
            && gb.ppu.sprites.len() > 0
            && (gb.ppu.lx as isize) + 8 >= gb.ppu.sprites[0].x as isize
            && !obj_yields_to_window(&gb.ppu)
            && !fifo_obj_walked_past(&mut gb.ppu)
        {
            gb.ppu.fetching_sprite = true;
            // Read before the store below sets the flag (OBJ_TAIL_WALK_REFUND).
            let tail_walk: i32 = if OBJ_TAIL_WALK_REFUND != 0 {
                if gb.ppu.obj_last_px { 0i32 } else { max(0i32, gb.ppu.lx - m3_retire_lx(&gb.ppu)) }
            } else {
                0i32
            };
            if CGB_WIN_TAIL_LAST != 0 {
                if gb.ppu.lx == GB_WIDTH as i32 - 1 {
                    gb.ppu.obj_last_px = true;
                }
            }
            mixer_note_stop(&mut gb.ppu);
            let lag = gb.ppu.lx + 8 - gb.ppu.sprites[0].x as i32;
            let idx = 8 - gb.ppu.fifo.size as i32 - lag;
            let tile = gb.ppu.fetcher_x as i32 + (if idx < 0 { -1i32 } else { 0i32 });
            // This dot is the first of the penalty, so the countdown is one short.
            let mut pen = OBJ_FETCH_DOTS as i32 - 1;
            let mut slide = 0i32;
            if gb.ppu.obj_tile_fx != tile {
                gb.ppu.obj_tile_fx = tile;
                // Pan Docs' X = 0 exception: a flat 11 regardless of SCX.
                let sub = if gb.ppu.sprites[0].x == 0 { 0i32 } else { idx & 7 };
                pen += max(0i32, (7 - sub) - (OBJ_WAIT_SUB as i32 - 1));
                if OBJ_HEAD_SLIDE != 0 {
                    if idx < 0 {
                        slide = max(0i32, sub - (8 - OBJ_WAIT_SUB as i32));
                    }
                }
            }
            if OBJ_TAIL_WALK_REFUND != 0 {
                pen -= tail_walk;
            }
            gb.ppu.obj_penalty = pen;
            if OBJ_ABORT_LATE {
                gb.ppu.obj_abort_last =
                    if idx < 0 { OBJ_ABORT_LAST_OFF } else { gb.ppu.cycle_counter + pen };
            }
            if STAT_M0_TAIL_ANY && STAT_M0_FIELD_TAIL_ABSORB {
                gb.ppu.obj_dots_line += pen;
            }
            gb.ppu.obj_hi_dot = (if idx < 0 {
                gb.ppu.cycle_counter + OBJ_PLANE1_HEAD as i32 + slide
            } else {
                gb.ppu.cycle_counter + pen + OBJ_PLANE1_LAG as i32
            }) - (if gb.cgb_enabled { CGB_OBJ_SIZE_LATENCY as i32 } else { 0i32 });
            // PORT: dropped when defined(gb_m3_trace)
            return;
        }
        // The window start: an equality on the pixel about to be emitted.
        if gb.ppu.lx == gb.ppu.win_lx && win_start_reaches_pixels(&gb.ppu) {
            // PORT: dropped when defined(gb_m3_trace)
            if !gb.ppu.fetching_window {
                if WIN_EN_HOLD > 0 {
                    if !window_enabled(&gb.ppu) {
                        if CGB_WIN_FALL_MATCH {
                            if !(gb.ppu.cgb
                                && gb.we_off_dot == gb.ppu.cycle_counter + CGB_WE_DISABLE_LATE as i32
                                && win_fall_match(gb))
                            {
                                window_refuse_start(&mut gb.ppu);
                            }
                        } else {
                            window_refuse_start(&mut gb.ppu);
                        }
                    } else if CGB_WE_ENABLE_LATE != 0
                        && CGB_WE_ENABLE_FETCH_LATE != 0
                        && gb.ppu.cgb
                        && gb.memory.current_speed == 0u8
                        && gb.we_on_dot == gb.ppu.cycle_counter + CGB_WE_ENABLE_FETCH_LATE as i32
                    {
                        // A rise written on this dot reaches the comparator a dot late.
                        gb.ppu.win_lx = WIN_LX_OFF;
                    } else {
                        if WIN_EN_REVOKE_ANY {
                            // Revocable start: record before WIN_EN_HOLD_BACK moves `lx`.
                            win_defer_arm(gb);
                        }
                        if WIN_EN_HOLD_BACK != 0 {
                            if gb.ppu.win_hold > 0u8 {
                                gb.ppu.lx -= 1;
                            }
                        }
                        if win_start_carries(&gb.ppu) {
                            if WIN_EN_REVOKE_ANY {
                                gb.ppu.win_defer = 0u8;
                            }
                            fifo_emit_pixel(gb);
                            // Not win_start_reset: its clamp would rewind onto
                            // the pixel just emitted.
                            fifo_reset_bg(&mut gb.ppu, true);
                            return;
                        }
                        // fifo_reset_bg clears the hold on its way through.
                        win_start_reset(&mut gb.ppu);
                        return;
                    }
                } else {
                    if win_start_carries(&gb.ppu) {
                        fifo_emit_pixel(gb);
                        fifo_reset_bg(&mut gb.ppu, true);
                        return;
                    }
                    if WIN_EN_REVOKE_ANY {
                        win_defer_arm(gb);
                    }
                    win_start_reset(&mut gb.ppu);
                    return;
                }
            } else {
                // The re-trigger edge `WX - 8` (WIN_FINE_PAD).
                if WIN_FINE_PAD != 0 {
                    if gb.ppu.win_pad != 0i32 {
                        fifo_pad_unpop(&mut gb.ppu);
                    }
                }
                if gb.ppu.fetch_counter == WIN_REACT_PHASE as isize
                    && win_react_last_park(&gb.ppu)
                    && window_enabled(&gb.ppu)
                {
                    window_reactivate(&mut gb.ppu);
                } else if CGB_WIN_RETRIG_LATCH != 0 && gb.ppu.cgb && window_enabled(&gb.ppu) {
                    fifo_win_retrig_cgb(gb);
                }
            }
        }
        fifo_emit_pixel(gb);
    } else {
        if WIN_EN_REVOKE_ANY {
            // A revocable window start's dots are counted here (CGB_WIN_EN_DEFER).
            if gb.ppu.win_defer > 0u8 {
                gb.ppu.win_defer -= 1;
                if gb.ppu.win_defer == 0u8 && gb.ppu.win_revoking {
                    win_defer_undo(gb);
                }
            }
        }
    }
}

#[inline]
pub fn fetch_work_pending(ppu: &GbFifoPpu, for_irq: bool) -> bool {
    let obj_x_max: isize = GB_WIDTH + 7;
    let wx_max: isize = GB_WIDTH + 6;
    let last_px = for_irq && M0_REQ_LAST_PX != 0;
    if ppu.fetching_sprite {
        // The object in the fetcher is still at the head of the list.
        if !(last_px
            && ppu.sprites.len() > 0
            && ppu.sprites[0].x as isize == obj_x_max
            && ppu.lx == GB_WIDTH as i32 - 1)
        {
            return true;
        }
    } else if obj_fetch_on(ppu)
        && ppu.sprites.len() > 0
        && ppu.sprites[0].x as isize <= obj_x_max - last_px as isize
    {
        return true;
    }
    if WIN_TAIL_FETCH != 0 {
        if ppu.fetching_window && ppu.fetcher_x == 0 {
            if last_px {
                if ppu.lx < GB_WIDTH as i32 - 1 {
                    return true;
                }
            } else {
                if WIN_TAIL_FLAG_LEAD != 0 {
                    if ppu.win_tail_end != 0 && !ppu.obj_last_px {
                        return ppu.cycle_counter < ppu.win_tail_end;
                    }
                }
                if ppu.lx < GB_WIDTH as i32 - 1
                    || (CGB_WIN_TAIL_LAST != 0 && ppu.cgb && !ppu.obj_last_px)
                {
                    return true;
                }
            }
        }
    }
    // Only a match still ahead of the shifter (WIN_TAIL_PASSED_MATCH).
    if !ppu.fetching_window
        && ppu.window_trigger
        && window_enabled(ppu)
        && ppu.wx as isize <= wx_max - last_px as isize
        && (WIN_TAIL_PASSED_MATCH == 0 || ppu.win_lx >= ppu.lx)
    {
        return true;
    }
    false
}

#[inline]
pub fn fetcher_retired(ppu: &GbFifoPpu) -> bool {
    if !M3_PIPE_LEAD_ANY {
        ppu.lx as isize >= GB_WIDTH
    } else {
        if ppu.lx < m3_retire_lx(ppu) {
            return false;
        }
        if ppu.lx as isize >= GB_WIDTH {
            return true;
        }
        !fetch_work_pending(ppu, false)
    }
}

#[inline]
pub fn fifo_pipeline_dot(gb: &mut Gb) {
    // PORT: dropped when defined(gb_m3_trace)
    if SCX_STORE_STALL_DOTS != 0 {
        if gb.ppu.scx_stall > 0 {
            gb.ppu.scx_stall -= 1;
            return;
        }
    }
    // One call site for tick_shifter (tick_sprite_fetcher's result).
    if gb.ppu.fetching_sprite {
        if tick_sprite_fetcher(gb) {
            return;
        }
    } else {
        tick_bg_fetcher(gb);
    }
    tick_shifter(gb);
}

#[inline(never)]
pub fn win_revoke_keep(gb: &mut Gb) {
    let m: isize = if (gb.ppu.lcd_control & 0x40u8) == 0 { 0x1800 } else { 0x1C00 };
    let o: isize = (gb.ppu.fetcher_x & 0x1F) + (((gb.ppu.current_window_line >> 3) * 32) & 0x3FF);
    gb.ppu.tile_num = gb.ppu.vram[0][(m + o) as usize];
    gb.ppu.tile_attrs = gb.ppu.vram[1][(m + o) as usize];
    let sel = bg_window_tile_data(&gb.ppu) != 0;
    let num: isize = if sel { gb.ppu.tile_num as isize } else { gb.ppu.tile_num as i8 as isize };
    let base: isize = (if sel { 0x0000 } else { 0x1000 }) + 16 * num;
    let bank = ((gb.ppu.tile_attrs & 0b0000_1000) >> 3) as usize;
    let mut row: isize = gb.ppu.current_window_line & 7;
    if (gb.ppu.tile_attrs & 0b0100_0000) != 0 {
        row = 7 - row;
    }
    if CGB_WIN_CUT_PLANES {
        // The restart's steps up to `fetch_counter`: low plane on step 3, high on 5.
        let fc = gb.ppu.fetch_counter;
        if fc >= 3 {
            gb.ppu.tile_data_low = gb.ppu.vram[bank][(base + row * 2) as usize];
        }
        gb.ppu.tile_data_high =
            if fc >= 5 { gb.ppu.vram[bank][(base + row * 2 + 1) as usize] } else { gb.ppu.tile_num };
        if (fc & 1) == 1 {
            // Reaching it on the idle step after a read: the ending map read
            // takes that read's byte.
            gb.ppu.win_idx_residue = (if fc >= 5 {
                gb.ppu.tile_data_high
            } else if fc >= 3 {
                gb.ppu.tile_data_low
            } else {
                gb.ppu.tile_num
            }) as i16;
        }
    } else {
        gb.ppu.tile_data_low = gb.ppu.vram[bank][(base + row * 2) as usize];
        gb.ppu.tile_data_high = gb.ppu.vram[bank][(base + row * 2 + 1) as usize];
    }
    let _ = try_push_bg_pixels(gb);
    gb.ppu.fetch_counter = 0;
    // PORT: dropped when defined(gb_win_trace)
    tick_shifter(gb);
}

#[inline(never)]
pub fn win_defer_undo(gb: &mut Gb) {
    gb.ppu.win_defer = 0u8; // before the replay: it must not re-enter
    gb.ppu.win_revoking = false;
    if CGB_WIN_REVOKE_KEEP != 0 {
        if gb.ppu.cgb && gb.memory.current_speed == 0u8 {
            win_revoke_keep(gb);
            return;
        }
    }
    gb.ppu.fifo.head = gb.ppu.wd_head;
    gb.ppu.fifo.tail = gb.ppu.wd_tail;
    gb.ppu.fifo.size = gb.ppu.wd_size;
    gb.ppu.fetcher_x = gb.ppu.wd_fetcher_x;
    gb.ppu.fetch_counter = gb.ppu.wd_fetch_counter;
    gb.ppu.obj_tile_fx = gb.ppu.wd_obj_tile_fx;
    gb.ppu.lx = gb.ppu.wd_lx;
    gb.ppu.head_cycle = gb.ppu.wd_head_cycle;
    gb.ppu.win_hold = gb.ppu.wd_win_hold;
    gb.ppu.fetching_window = false;
    gb.ppu.current_window_line -= 1;
    if MIXER_DOT_LAG != 0 {
        gb.ppu.tail_dot0 = gb.ppu.wd_tail_dot0;
        gb.ppu.mix_run = gb.ppu.wd_mix_run;
    }
    // Re-derived: WIN_LX_OFF with the bit low.
    fifo_arm_window(&mut gb.ppu);
    // PORT: dropped when defined(gb_win_trace)
    tick_shifter(gb);
    let mut extra: isize = 0;
    if gb.ppu.cgb {
        if CGB_WIN_REVOKE_DS_TRIM != 0 {
            if gb.memory.current_speed != 0 {
                extra = CGB_WIN_REVOKE_DS_TRIM as isize;
            }
        }
    } else {
        if DMG_WIN_EN_REVOKE != 0 {
            extra = (gb.ppu.cycle_counter - gb.ppu.wd_dot) as isize;
        }
    }
    for _ in 0..extra {
        fifo_pipeline_dot(gb);
    }
}

#[inline(never)]
pub fn win_revoke_ds_push(gb: &mut Gb) {
    if !gb.wd_ds_push
        || gb.wd_ds_ly != gb.ppu.ly
        || !gb.ppu.fetching_window
        || gb.ppu.win_defer != 0u8
        || gb.ppu.cycle_counter - gb.ppu.wd_dot != CGB_WIN_EN_DEFER as i32 + 1
    {
        return;
    }
    gb.wd_ds_push = false;
    gb.ppu.fifo = gb.wd_fifo;
    gb.ppu.win_defer = 0u8;
    gb.ppu.win_revoking = false;
    gb.ppu.fetcher_x = gb.ppu.wd_fetcher_x;
    gb.ppu.fetch_counter = gb.ppu.wd_fetch_counter;
    gb.ppu.obj_tile_fx = gb.ppu.wd_obj_tile_fx;
    gb.ppu.lx = gb.ppu.wd_lx;
    gb.ppu.head_cycle = gb.ppu.wd_head_cycle;
    gb.ppu.win_hold = gb.ppu.wd_win_hold;
    gb.ppu.fetching_window = false;
    gb.ppu.current_window_line -= 1;
    if MIXER_DOT_LAG != 0 {
        gb.ppu.tail_dot0 = gb.ppu.wd_tail_dot0;
        gb.ppu.mix_run = gb.ppu.wd_mix_run;
    }
    fifo_arm_window(&mut gb.ppu);
    tick_shifter(gb);
}

pub fn fifo_obj_abort(gb: &mut Gb) {
    gb.ppu.fetching_sprite = false;
    gb.ppu.obj_penalty = 0;
    if gb.ppu.sprites.len() > 0 {
        gb.ppu.sprites.remove(0);
    }
    // The lead, spent as catch-up dots.
    for _ in 0..OBJ_ABORT_LEAD {
        fifo_pipeline_dot(gb);
    }
    // The dot only the flag sees.
    if OBJ_ABORT_FLAG_HOLD != 0 {
        gb.ppu.m3_hold = gb.ppu.m3_hold + OBJ_ABORT_FLAG_HOLD as u8;
    }
}

pub fn fifo_obj_abort_late(gb: &mut Gb) {
    let refund = gb.ppu.obj_abort_last + 1 + OBJ_ABORT_LEAD as i32 - gb.ppu.cycle_counter;
    gb.ppu.obj_abort_last = OBJ_ABORT_LAST_OFF;
    if mode_flag(&gb.ppu) != 3u8 {
        return;
    }
    let mut i = 0i32;
    while i < refund && gb.ppu.lx < GB_WIDTH as i32 {
        fifo_pipeline_dot(gb);
        i += 1;
    }
}

/// Nim template: the dot the mode 2 -> 3 boundary lands on.
#[inline(always)]
pub fn m3_start_dot(gb: &mut Gb) -> i32 {
    if M3_GRID_EARLY != 0 {
        80i32 - (M3_GRID_EARLY as isize * (4isize >> gb.memory.current_speed)) as i32
    } else {
        80i32
    }
}

/// Nim template: the next dot of this line an idle mode has something to do on.
#[inline(always)]
pub fn fifo_skip_target(gb: &mut Gb, m: u8) -> i32 {
    if !STAT_M0_LEAD_DOMAIN {
        let mut tgt = if m == 2 {
            m3_start_dot(gb)
        } else if gb.ppu.ly == 143 && m == 0 && m2_144_early_active(gb) {
            M2_144_EARLY_DOT(gb)
        } else if m2_early_stop(gb) {
            m2_early_dot(gb)
        } else if STAT_LYC_LY_LEAD_ANY
            && lyc_lead_dots(gb) != 0
            && gb.ppu.cycle_counter <= gb_line_end(&gb.ppu) - lyc_lead_dots(gb)
        {
            gb_line_end(&gb.ppu) - lyc_lead_dots(gb)
        } else {
            gb_line_end(&gb.ppu)
        };
        if WIN_CHECK_DEFER_ANY {
            // A pending comparator sample is a stop of its own (WIN_CHECK_DEFER).
            if gb.ppu.win_check_dot >= 0
                && gb.ppu.win_check_dot < tgt
                && gb.ppu.cycle_counter <= gb.ppu.win_check_dot
            {
                tgt = gb.ppu.win_check_dot;
            }
        }
        tgt
    } else {
        // A STAT_IRQ_LEAD build stops twice per boundary, `lead` dots apart.
        let boundary = if m == 2 { m3_start_dot(gb) } else { gb_line_end(&gb.ppu) };
        let mut tgt = boundary;
        let irq_dot = boundary - stat_irq_lead(gb);
        if irq_dot >= gb.ppu.cycle_counter {
            tgt = irq_dot;
        }
        if STAT_M2_EARLY {
            if m2_early_stop(gb) {
                let m2_dot = m2_early_dot(gb);
                if m2_dot >= gb.ppu.cycle_counter && m2_dot < tgt {
                    tgt = m2_dot;
                }
            }
        }
        if gb.ppu.ly == 143
            && m == 0
            && m2_144_early_active(gb)
            && M2_144_EARLY_DOT(gb) >= gb.ppu.cycle_counter
            && M2_144_EARLY_DOT(gb) < tgt
        {
            tgt = M2_144_EARLY_DOT(gb);
        }
        tgt
    }
}

#[inline(never)]
pub fn fifo_m2_early_edge(gb: &mut Gb) {
    if m2_early(&gb.ppu) {
        ppu_handle_stat_interrupt(gb);
    }
}

#[inline(never)]
pub fn fifo_line153_edge(gb: &mut Gb) {
    if gb.ppu.ly == 153 {
        // Near side: LY changes; the comparator is blind for LYC_SETTLE_DOTS.
        gb.ppu.ly = 0;
        if STAT_IRQ_SPLIT {
            gb.ppu.irq_ly = 0;
        }
        ppu_handle_stat_interrupt(gb);
    } else if gb.ppu.ly == 0
        && (gb.ppu.cycle_counter == LYC_RELATCH_DOT as i32
            || gb.ppu.cycle_counter == lyc_src_relatch_dot(gb))
    {
        // Far side: the comparator re-latches.
        if CGB_LYC153_SRC_HOLD {
            if gb.cgb_enabled
                && gb.memory.deferred_reg == 0xFF41u16
                && gb.ppu.cycle_counter == lyc_src_relatch_dot(gb)
            {
                gb.stat_hold = STAT_LYC153_HELD;
                ppu_handle_stat_interrupt(gb);
                gb.stat_hold = 0;
            }
        }
        ppu_handle_stat_interrupt(gb);
    }
}

pub const M0_LOOKAHEAD_REACHABLE: bool = STAT_DOMAIN_LEAD != 0
    || !M3_AHEAD_HOLD
    || (STAT_M0_LEAD_T as isize) > 4 * (M3_PIPE_AHEAD as isize);

/// Nim template: STAT_LYC_LY_LEAD_DOTS / _DS for the speed the CPU is in.
#[inline(always)]
pub fn lyc_lead_dots(gb: &mut Gb) -> i32 {
    if gb.memory.current_speed == 0 {
        STAT_LYC_LY_LEAD_DOTS as i32
    } else {
        STAT_LYC_LY_LEAD_DS as i32
    }
}

pub fn fifo_cgb_line_end(gb: &mut Gb) {
    // 1. A STAT write in flight whose enable bits land on this dot.
    gb.stat_hold = STAT_HOLD_M0 | STAT_HOLD_M2_144;
    if gb.memory.deferred_reg == 0xFF41u16 {
        ppu_handle_stat_interrupt(gb);
    }
    // 2. The comparator lets go of this line's match.
    gb.ppu.irq_ly = if CGB_LYC_CMP_LATCH && CGB_LYC_BRIDGE != 0 {
        if gb.lyc_bridge { gb.ppu.ly + 1 } else { lyc_sampled_of(gb) + 1 }
    } else {
        gb.ppu.lyc + 1
    };
    if gb.ppu.ly as isize + 1 == GB_HEIGHT {
        if VBLANK_IRQ_LEAD != 0 {
            gb.interrupts.vblank_interrupt = true;
            gb.vbl_early = true;
        }
        if STAT_M1_LEAD != 0 {
            if !(gb.memory.deferred_reg == 0xFF41u16 && (gb.memory.deferred_val & 0x10u8) == 0u8) {
                ppu_handle_stat_interrupt(gb);
                gb.m1_early = true;
            }
        }
    }
    ppu_handle_stat_interrupt(gb);
    // 3. The mode-0 source falls.
    gb.stat_hold = STAT_HOLD_M2_144;
    ppu_handle_stat_interrupt(gb);
    // 4. The comparator answers for the next line.
    gb.ppu.irq_ly = gb.ppu.ly + 1;
    ppu_handle_stat_interrupt(gb);
    // 5. Line 143's OAM pulse ends.
    gb.stat_hold = 0;
    if gb.ppu.ly as isize + 1 == GB_HEIGHT {
        ppu_handle_stat_interrupt(gb);
    }
}

#[inline(never)]
pub fn fifo_lyc_ly_lead(gb: &mut Gb) {
    if CGB_LINE_END_ACTIVE {
        if gb.cgb_enabled && (gb.ppu.lcd_status & 3u8) == 0u8 {
            fifo_cgb_line_end(gb);
            return;
        }
    }
    gb.ppu.irq_ly = gb.ppu.ly + 1;
    if gb.ppu.irq_ly as isize == GB_HEIGHT {
        // Entering vblank (STAT_M1_LEAD, VBLANK_IRQ_LEAD).
        if VBLANK_IRQ_LEAD != 0 {
            gb.interrupts.vblank_interrupt = true;
            gb.vbl_early = true;
        }
        if STAT_M1_LEAD != 0 {
            if !(gb.memory.deferred_reg == 0xFF41u16 && (gb.memory.deferred_val & 0x10u8) == 0u8) {
                // The match on line 143 lets go before the mode-1 source rises.
                ppu_handle_stat_interrupt(gb);
                gb.m1_early = true;
            }
        }
    }
    ppu_handle_stat_interrupt(gb);
}

pub fn fifo_irq_line_advance(gb: &mut Gb) {
    if gb.ppu.irq_mode == 1 {
        // Line 153 has already snapped irq_ly to 0.
        if gb.ppu.irq_ly != 0 {
            gb.ppu.irq_ly += 1;
        }
        if gb.ppu.irq_ly == 0 {
            gb.ppu.irq_mode = 2;
        }
    } else {
        gb.ppu.irq_ly += 1;
        gb.ppu.irq_mode = if gb.ppu.irq_ly as isize == GB_HEIGHT { 1u8 } else { 2u8 };
    }
    ppu_handle_stat_interrupt(gb);
}

#[inline(never)]
pub fn fifo_irq_m0_ready(ppu: &GbFifoPpu, lead: i32) -> bool {
    if ppu.lx < m3_retire_lx(ppu) - lead {
        return false;
    }
    if ppu.lx >= GB_WIDTH as i32 - lead {
        return true;
    }
    !fetch_work_pending(ppu, true)
}

#[inline(never)]
pub fn fifo_tail_m0_request(gb: &mut Gb) {
    if gb.m0_tail_dot < 0 {
        if fetch_work_pending(&gb.ppu, true) {
            return;
        }
        gb.m0_tail_dot = gb.ppu.cycle_counter;
    }
    let lead = stat_irq_lead(gb);
    if gb.ppu.cycle_counter - gb.m0_tail_dot >= gb.ppu.m3_hold as i32 - m0_source_lead(&gb.ppu, lead) {
        ppu_set_irq_mode(gb, 0u8);
    }
}

// ---- The VRAM DMA's write port in mode 3 (VDMA_M3_PORT, gb.nim) ----

#[inline(never)]
pub fn vdma_dot_busy(gb: &mut Gb, dot: i32) -> bool {
    // An object's two plane reads, OBJ_PLANE_GAP apart (steps, so the low one
    // starts a dot before its read).
    let hi = gb.ppu.obj_hi_dot + (if gb.cgb_enabled { CGB_OBJ_SIZE_LATENCY as i32 } else { 0i32 });
    if dot >= hi - OBJ_PLANE_GAP as i32 - 1 && dot <= hi {
        return true;
    }
    // No fetch: the head delay, and the head's discarded fetch.
    if gb.ppu.m3_delay != 0 || !gb.ppu.dropped_first_fetch {
        return false;
    }
    if SCX_STORE_STALL_DOTS != 0 {
        if gb.ppu.scx_stall > 0 {
            return false;
        }
    }
    // The background fetcher does not step under an object's head-arm fetch,
    // nor on its tail dot.
    if gb.ppu.fetching_sprite
        && (gb.ppu.obj_penalty <= 0 || gb.ppu.obj_tile_fx != gb.ppu.fetcher_x as i32)
    {
        return false;
    }
    // Tile map, low plane, high plane: a two-dot step ending on its read.
    gb.ppu.fetch_counter >= 0
        && matches!(
            FETCHER_ORDER[((gb.ppu.fetch_counter | 1) + 5) as usize],
            fsGetTile | fsGetTileDataLow | fsGetTileDataHigh
        )
}

#[inline(never)]
pub fn vdma_port_busy(gb: &mut Gb) -> bool {
    if !lcd_enabled(&gb.ppu) || mode_flag(&gb.ppu) != 3u8 {
        return false;
    }
    fifo_sync(gb);
    let dot = gb.ppu.cycle_counter;
    if gb.ppu.lx >= GB_WIDTH as i32 {
        // Past the retire dot the tail burst has run and left which dots held the bus.
        let i = dot - gb.ppu.vdma_tail_dot0;
        return i >= 0 && i < 32 && ((gb.ppu.vdma_tail_busy >> i) & 1u32) != 0;
    }
    vdma_dot_busy(gb, dot)
}

#[inline(never)]
pub fn fifo_burst_tail_vdma(gb: &mut Gb) {
    let dot0 = gb.ppu.cycle_counter;
    let mut busy = 0u32;
    let mut i = 0i32;
    while (gb.ppu.lx as isize) < GB_WIDTH && i < 64 {
        if i < 32 && vdma_dot_busy(gb, dot0 + i) {
            busy = busy | (1u32 << i);
        }
        fifo_pipeline_dot(gb);
        i += 1;
    }
    if i < 32 && vdma_dot_busy(gb, dot0 + i) {
        busy = busy | (1u32 << i);
    }
    gb.ppu.vdma_tail_dot0 = dot0;
    gb.ppu.vdma_tail_busy = busy;
}

#[inline]
pub fn fifo_burst_tail(gb: &mut Gb) {
    if VDMA_M3_PORT != 0 {
        // The retire dot only: the flag's hold re-enters here with nothing left.
        if gb.ppu.vdma_copying && gb.ppu.lx < GB_WIDTH as i32 {
            fifo_burst_tail_vdma(gb);
            return;
        }
    }
    let mut guard = 0isize;
    while (gb.ppu.lx as isize) < GB_WIDTH && guard < 64 {
        fifo_pipeline_dot(gb);
        guard += 1;
    }
}

// Mode 3's steady state, stripped (fifo_ppu.nim). PORT: the -d:gb_plaincheck
// and -d:gb_spancheck checks are dropped.
knob!(PLAIN_SPAN: isize = 1);
pub const PLAIN_SPAN_ON: bool = PLAIN_SPAN != 0
    && M3_THROWAWAY_DOTS == 4
    && SCX_STORE_STALL_DOTS == 0
    && !(STAT_IRQ_SPLIT && M0_LOOKAHEAD_REACHABLE)
    && BG_EN_AT_MIX != 0;

#[inline]
pub fn fifo_plain_ok(gb: &mut Gb, n: isize) -> bool {
    let lx_end = gb.ppu.lx + n as i32;
    let cc = gb.ppu.cycle_counter;
    let ppu = &gb.ppu;
    let mut result = ppu.m3_delay == 0
        && ppu.dropped_first_fetch
        && !ppu.head_cycle
        && ppu.smooth_scroll_sampled
        && !ppu.fetching_sprite
        // A window past its restart's first push, still enabled.
        && (!ppu.fetching_window
            || (ppu.fetcher_x != 0
                && window_enabled(ppu)
                && !ppu.win_revoking
                && (CGB_WX0_TILE1_ZERO == 0 || ppu.fetcher_x != 1 || !win_wx0_tile1(ppu))
                && (CGB_WE_ENABLE_FETCH_LATE == 0 || cc >= gb.we_on_dot)))
        && ppu.fetch_counter >= 0
        && lx_end < m3_retire_lx(ppu)
        && (ppu.win_lx < ppu.lx || ppu.win_lx > lx_end)
        && (!obj_fetch_on(ppu) || ppu.sprites.len() == 0 || lx_end + 8 < ppu.sprites[0].x as i32);
    if WIN_CHECK_DEFER_ANY {
        result = result && (ppu.win_check_dot < cc || ppu.win_check_dot >= cc + n as i32);
    }
    if WIN_EN_REVOKE_ANY {
        result = result && ppu.win_defer == 0u8;
    }
    if CGB_MAP_ANY {
        result = result && cc >= ppu.map_dot;
    }
    if CGB_TDSEL_ANY {
        result = result && cc > ppu.tdsel_dot;
    }
    if CGB_WIN_FALL_MATCH {
        // A residue byte waits for the next map read (win_fall_match).
        result = result && ppu.win_idx_residue < 0;
    }
    result
}

/// PORT: Nim's `win, spr, sgb: static bool` are const generics.
pub fn fifo_plain_span_of<const WIN: bool, const SPR: bool, const SGB: bool>(
    gb: &mut Gb,
    n: isize,
    blocks: bool,
) {
    let row: isize = GB_WIDTH * gb.ppu.ly as isize;
    // fifo_mix with an empty OBJ FIFO: the BG entry through LCDC.0 and its palette.
    let native = gb.cgb_native;
    let bg_on = bg_display(&gb.ppu) || native;
    let cell_row: isize = if SGB { (gb.ppu.ly as isize >> 3) * SGB_ATTR_W as isize } else { 0 };
    macro_rules! emit {
        () => {{
            // As fifo_emit_pixel: the OBJ FIFO pops with the BG one.
            let bg_px = fifo_shift(&mut gb.ppu.fifo);
            let (has_sp, sp_px) = if SPR {
                let has_sp = gb.ppu.fifo_sprite.size > 0;
                let sp_px = if has_sp { fifo_shift(&mut gb.ppu.fifo_sprite) } else { GbPixel::default() };
                (has_sp, sp_px)
            } else {
                (false, GbPixel::default())
            };
            if gb.ppu.lx >= 0 {
                if MIXER_DOT_LAG != 0 {
                    let i = (gb.ppu.lx & (MIX_HOLD as i32 - 1)) as usize;
                    gb.ppu.mix[i] = GbMixHold { bg: bg_px, sp: sp_px };
                }
                if has_sp {
                    let lx = gb.ppu.lx;
                    let v = fifo_mix(gb, bg_px, sp_px, lx);
                    gb.ppu.framebuffer[(row + lx as isize) as usize] = v;
                } else {
                    let c = if bg_on { bg_px.color } else { 0u8 };
                    let final_: isize = if native { c as isize } else { gb.ppu.bgp[c as usize] as isize };
                    if SGB {
                        let cell = cell_row + (gb.ppu.lx >> 3) as isize;
                        let sgb = gb.sgb.as_ref().unwrap();
                        let v = sgb.pal[((sgb.attr[cell as usize] as isize) * 4 + final_) as usize];
                        let fi = (row + gb.ppu.lx as isize) as usize;
                        gb.ppu.framebuffer[fi] = v;
                    } else {
                        let o = ((bg_px.palette as isize) * 4 + final_) * 2;
                        let v = (gb.ppu.pram[o as usize] as u16) | ((gb.ppu.pram[(o + 1) as usize] as u16) << 8);
                        let fi = (row + gb.ppu.lx as isize) as usize;
                        gb.ppu.framebuffer[fi] = v;
                    }
                }
            }
            gb.ppu.lx += 1;
        }};
    }
    macro_rules! get_tile {
        () => {{
            let (m, o): (isize, isize) = if WIN {
                let m: isize = if (gb.ppu.lcd_control & 0x40u8) == 0 { 0x1800 } else { 0x1C00 };
                let o: isize =
                    (gb.ppu.fetcher_x & 0x1F) + (((gb.ppu.current_window_line >> 3) * 32) & 0x3FF);
                (m, o)
            } else {
                let m: isize = if (gb.ppu.lcd_control & 0x08u8) == 0 { 0x1800 } else { 0x1C00 };
                gb.ppu.fetch_scy = gb.ppu.scy;
                let o: isize = (((gb.ppu.fetcher_x + gb.ppu.scx_tile) & 0x1F)
                    + ((((gb.ppu.ly as isize) + (gb.ppu.scy as isize)) >> 3) * 32))
                    & 0x3FF;
                (m, o)
            };
            gb.ppu.tile_num = gb.ppu.vram[0][(m + o) as usize];
            gb.ppu.tile_attrs = gb.ppu.vram[1][(m + o) as usize];
        }};
    }
    macro_rules! get_data {
        ($low_plane:expr) => {{
            let low_plane: bool = $low_plane;
            let sel = bg_window_tile_data(&gb.ppu) != 0;
            let tile_num: isize = if sel { gb.ppu.tile_num as isize } else { gb.ppu.tile_num as i8 as isize };
            let tile_ptr: isize = (if sel { 0x0000 } else { 0x1000 }) + 16 * tile_num;
            let bank_num: isize = ((gb.ppu.tile_attrs & 0b0000_1000) >> 3) as isize;
            let mut tile_row: isize = if WIN {
                gb.ppu.current_window_line & 7
            } else if gb.quirks.scy_fetch_latch {
                ((gb.ppu.ly as isize) + (gb.ppu.fetch_scy as isize)) & 7
            } else {
                ((gb.ppu.ly as isize) + (gb.ppu.scy as isize)) & 7
            };
            if (gb.ppu.tile_attrs & 0b0100_0000) != 0 {
                tile_row = 7 - tile_row;
            }
            let off: isize = tile_ptr + tile_row * 2 + (if low_plane { 0 } else { 1 });
            if CGB_TDSEL_GLITCH {
                if sel {
                    gb.ppu.tdsel_addr = (off | (bank_num << TDSEL_ADDR_BANK)) as i32;
                }
            }
            gb.ppu.vram[bank_num as usize][off as usize]
        }};
    }
    let mut left = n;
    while left > 0 {
        // The steady cycle, eight dots from a push.
        if blocks && left >= 8 && gb.ppu.fetch_counter == 0 && gb.ppu.fifo.size == 7 {
            for _ in 0..7 {
                emit!();
            }
            get_tile!();
            gb.ppu.tile_data_low = get_data!(true);
            gb.ppu.tile_data_high = get_data!(false);
            let _ = try_push_bg_pixels(gb);
            emit!();
            gb.ppu.cycle_counter += 8;
            left -= 8;
            continue;
        }
        match FETCHER_ORDER[(gb.ppu.fetch_counter + 5) as usize] {
            fsGetTile => {
                get_tile!();
                gb.ppu.fetch_counter += 1;
            }
            fsGetTileDataLow => {
                gb.ppu.tile_data_low = get_data!(true);
                gb.ppu.fetch_counter += 1;
            }
            fsGetTileDataHigh => {
                gb.ppu.tile_data_high = get_data!(false);
                gb.ppu.fetch_counter += 1;
                if try_push_bg_pixels(gb) {
                    gb.ppu.fetch_counter = 0;
                }
            }
            fsPushPixel => {
                if try_push_bg_pixels(gb) {
                    gb.ppu.fetch_counter = 0;
                }
            }
            fsSleep => {
                gb.ppu.fetch_counter += 1;
            }
        }
        if gb.ppu.fifo.size > 0 {
            emit!();
        }
        gb.ppu.cycle_counter += 1;
        left -= 1;
    }
}

#[inline(never)]
pub fn fifo_plain_span_sgb(gb: &mut Gb, n: isize, blocks: bool) {
    if gb.ppu.fifo_sprite.size > 0 {
        if gb.ppu.fetching_window {
            fifo_plain_span_of::<true, true, true>(gb, n, blocks);
        } else {
            fifo_plain_span_of::<false, true, true>(gb, n, blocks);
        }
    } else if gb.ppu.fetching_window {
        fifo_plain_span_of::<true, false, true>(gb, n, blocks);
    } else {
        fifo_plain_span_of::<false, false, true>(gb, n, blocks);
    }
}

#[inline]
pub fn fifo_plain_span(gb: &mut Gb, n: isize, blocks: bool) {
    if gb.ppu.sgb_attr {
        fifo_plain_span_sgb(gb, n, blocks);
    } else if gb.ppu.fifo_sprite.size > 0 {
        if gb.ppu.fetching_window {
            fifo_plain_span_of::<true, true, false>(gb, n, blocks);
        } else {
            fifo_plain_span_of::<false, true, false>(gb, n, blocks);
        }
    } else if gb.ppu.fetching_window {
        fifo_plain_span_of::<true, false, false>(gb, n, blocks);
    } else {
        fifo_plain_span_of::<false, false, false>(gb, n, blocks);
    }
}

knob!(PLAIN_LAZY: isize = 1);
pub const PLAIN_LAZY_ON: bool = PLAIN_SPAN_ON && PLAIN_LAZY != 0;
pub const PLAIN_LAZY_MIN: i32 = 8i32; // fewer dots than this past the tick: run them

#[inline]
pub fn fifo_plain_horizon(ppu: &GbFifoPpu) -> i32 {
    let mut result = m3_retire_lx(ppu) - ppu.lx - 1;
    if ppu.win_lx >= ppu.lx {
        result = min(result, ppu.win_lx - ppu.lx - 1);
    }
    if obj_fetch_on(ppu) && ppu.sprites.len() > 0 {
        result = min(result, ppu.sprites[0].x as i32 - 9 - ppu.lx);
    }
    if WIN_CHECK_DEFER_ANY {
        if ppu.win_check_dot >= ppu.cycle_counter {
            result = min(result, ppu.win_check_dot - ppu.cycle_counter);
        }
    }
    result
}

// PORT: dropped when defined(gb_lazypoison) (LazyHeld, lazy_held).

#[inline(never)]
pub fn fifo_lazy_sync(gb: &mut Gb) {
    // LYC_LAZY_HOLD (below) is no deferred span.
    if gb.ppu.lazy_end < 0 {
        return;
    }
    let now = gb.ppu.cycle_counter;
    // PORT: dropped when defined(gb_lazypoison)
    gb.ppu.cycle_counter = gb.ppu.lazy_dot;
    gb.ppu.lazy_end = 0;
    // PORT: dropped when defined(gb_spancheck)
    let n = (now - gb.ppu.lazy_dot) as isize;
    fifo_plain_span(gb, n, true);
}

pub fn fifo_lazy_enter(gb: &mut Gb, remaining: isize, h: i32) {
    gb.ppu.lazy_dot = gb.ppu.cycle_counter;
    gb.ppu.lazy_end = gb.ppu.cycle_counter + h;
    gb.ppu.cycle_counter += remaining as i32;
    // PORT: dropped when defined(gb_lazypoison)
}

knob!(LYC_STOP_FOLD: bool = true);
pub const LYC_STOP_FOLDED: bool = LYC_STOP_FOLD && WIN_CHECK_DEFER_ANY && PLAIN_LAZY_ON;
pub const LYC_LAZY_HOLD: i32 = -1i32; // no span ends there: every dot is past it

#[inline(never)]
pub fn lyc_stop_release(gb: &mut Gb) {
    if LYC_STOP_FOLDED {
        if gb.lyc_stop_lent {
            gb.lyc_stop_lent = false;
            gb.ppu.win_check_dot = gb.lyc_stop_saved;
            if gb.ppu.lazy_end == LYC_LAZY_HOLD {
                gb.ppu.lazy_end = 0;
            }
        }
    }
}

#[inline(never)]
pub fn lyc_stop_arm(gb: &mut Gb) {
    if gb.lyc_land_left < 0 {
        return;
    }
    if !lcd_enabled(&gb.ppu) {
        lyc_sample_land(gb);
        gb.lyc_bridge = false;
        return;
    }
    if LYC_STOP_FOLDED {
        if gb.ppu.lazy_end != 0 && gb.ppu.lazy_end != LYC_LAZY_HOLD {
            fifo_lazy_sync(gb);
        }
        if !gb.lyc_stop_lent {
            gb.lyc_stop_lent = true;
            gb.lyc_stop_saved = gb.ppu.win_check_dot;
        }
        gb.ppu.win_check_dot = gb.ppu.cycle_counter;
        gb.ppu.lazy_end = LYC_LAZY_HOLD;
    }
}

#[inline(never)]
pub fn fifo_tick_lyc_land(gb: &mut Gb, cycles: isize) {
    lyc_stop_release(gb);
    let mut left = cycles;
    while left > 0 && gb.lyc_land_left >= 0 {
        let n = gb.lyc_land_left;
        gb.lyc_land_left = -1;
        if n == 0 {
            lyc_sample_land(gb);
        }
        fifo_tick_slow(gb, 1);
        left -= 1;
        if n == 0 {
            lyc_sample_settle(gb);
        } else {
            gb.lyc_land_left = n - 1;
        }
    }
    if left > 0 {
        fifo_tick_slow(gb, left);
    }
    lyc_stop_arm(gb);
}

pub fn fifo_tick_slow(gb: &mut Gb, cycles: isize) {
    if CGB_LYC_CMP_LATCH {
        if !LYC_STOP_FOLDED {
            if gb.lyc_land_left >= 0 {
                fifo_tick_lyc_land(gb, cycles);
                return;
            }
        }
    }
    gb.wl_mark = gb.scheduler.cycles;
    if PLAIN_LAZY_ON {
        if gb.ppu.lazy_end != 0 {
            if CGB_LYC_CMP_LATCH {
                if LYC_STOP_FOLDED {
                    // Not a deferred span: an LYC write in flight.
                    if gb.ppu.lazy_end == LYC_LAZY_HOLD {
                        fifo_tick_lyc_land(gb, cycles);
                        return;
                    }
                }
            }
            fifo_lazy_sync(gb);
        }
    }
    if lcd_enabled(&gb.ppu) {
        let mut remaining = cycles;
        // PORT: Nim declares `lead` only under this `when`; every reader is
        // compiled under a condition that implies it.
        let lead: i32 = if STAT_IRQ_SPLIT && (STAT_M0_LEAD_DOMAIN || M0_LOOKAHEAD_REACHABLE) {
            stat_irq_lead(gb)
        } else {
            0i32
        };
        while remaining > 0 {
            // Modes 0, 1 and 2 have no per-dot work: jump to the next dot that does.
            let m = mode_flag(&gb.ppu);
            if m != 3 {
                let target = fifo_skip_target(gb, m);
                if gb.ppu.cycle_counter < target
                    && (m != 1 || gb.ppu.cycle_counter > LYC_RELATCH_DOT as i32)
                {
                    let skip = min(remaining, (target - gb.ppu.cycle_counter) as isize);
                    gb.ppu.cycle_counter += skip as i32;
                    remaining -= skip;
                    continue;
                }
            } else if !fetcher_retired(&gb.ppu) {
                // Mode 3 is the only mode with per-dot work.
                if M3_PIPE_LEAD_ANY {
                    // The head delay, spent in one step.
                    if gb.ppu.m3_delay != 0 {
                        let skip = min(remaining, gb.ppu.m3_delay as isize);
                        gb.ppu.m3_delay -= skip as u8;
                        gb.ppu.cycle_counter += skip as i32;
                        remaining -= skip;
                    }
                }
                // PORT: Nim declares these only under the `when`; only read under it.
                let (px_lead, m0_hook_lx): (i32, i32) = if STAT_IRQ_SPLIT && M0_LOOKAHEAD_REACHABLE {
                    let px_lead = m0_source_lead(&gb.ppu, lead) - gb.ppu.m3_hold as i32;
                    let m0_hook_lx = if px_lead > 0 { m3_retire_lx(&gb.ppu) - px_lead } else { i32::MAX };
                    (px_lead, m0_hook_lx)
                } else {
                    (0i32, i32::MAX)
                };
                if PLAIN_SPAN_ON {
                    if remaining > 0 && fifo_plain_ok(gb, remaining) {
                        // PORT: dropped when defined(gb_plaincheck)
                        if PLAIN_LAZY_ON {
                            let h = fifo_plain_horizon(&gb.ppu);
                            if h >= remaining as i32 + PLAIN_LAZY_MIN {
                                fifo_lazy_enter(gb, remaining, h);
                            } else {
                                fifo_plain_span(gb, remaining, true);
                            }
                        } else {
                            fifo_plain_span(gb, remaining, true);
                        }
                        remaining = 0;
                        continue;
                    }
                }
                while remaining > 0 {
                    // fetcher_retired, opened up (fifo_tail_m0_request).
                    if M3_PIPE_LEAD_ANY && M0_REQ_LAST_PX != 0 && STAT_IRQ_SPLIT {
                        if gb.ppu.lx >= m3_retire_lx(&gb.ppu) {
                            if gb.ppu.lx as isize >= GB_WIDTH || !fetch_work_pending(&gb.ppu, false) {
                                break;
                            }
                            if gb.ppu.irq_mode == 3u8 {
                                fifo_tail_m0_request(gb);
                            }
                        }
                    } else {
                        if fetcher_retired(&gb.ppu) {
                            break;
                        }
                    }
                    if STAT_IRQ_SPLIT && M0_LOOKAHEAD_REACHABLE {
                        if gb.ppu.lx >= m0_hook_lx
                            && gb.ppu.irq_mode == 3
                            && fifo_irq_m0_ready(&gb.ppu, px_lead)
                        {
                            ppu_set_irq_mode(gb, 0u8);
                        }
                    }
                    if WIN_CHECK_DEFER_ANY {
                        if gb.ppu.cycle_counter == gb.ppu.win_check_dot {
                            win_check_due(gb);
                        }
                    }
                    fifo_pipeline_dot(gb);
                    gb.ppu.cycle_counter += 1;
                    remaining -= 1;
                }
                continue;
            }
            remaining -= 1;
            // PORT: dropped when defined(gb_phase_trace)
            if WIN_CHECK_DEFER_ANY {
                if gb.ppu.cycle_counter == gb.ppu.win_check_dot {
                    win_check_due(gb);
                }
            }
            match m {
                2 => {
                    // OAM search
                    let m3_dot = m3_start_dot(gb);
                    if STAT_IRQ_SPLIT {
                        // Mode 2 ends for the interrupt line a lead before the mode bits.
                        if STAT_M0_LEAD_DOMAIN {
                            if gb.ppu.cycle_counter == m3_dot - lead {
                                ppu_set_irq_mode(gb, 3u8);
                            }
                        }
                    }
                    if gb.ppu.cycle_counter == m3_dot {
                        set_mode_flag(gb, 3u8);
                        if WIN_LINE_START_LATCH != 0 {
                            fifo_reset_bg(&mut gb.ppu, false);
                        } else {
                            let fw = window_enabled(&gb.ppu)
                                && gb.ppu.wx < WIN_LINE_START_WX as u8
                                && gb.ppu.window_trigger;
                            fifo_reset_bg(&mut gb.ppu, fw);
                        }
                        fifo_reset_sprite(&mut gb.ppu);
                        if CGB_WE_ENABLE_FETCH_LATE != 0 {
                            gb.we_on_dot = i32::MIN;
                        }
                        gb.we_off_dot = i32::MIN;
                        gb.wd_ds_push = false;
                        if M0_REQ_LAST_PX != 0 {
                            gb.m0_tail_dot = -1i32;
                        }
                        if CGB_WIN_TAIL_LAST != 0 {
                            gb.ppu.obj_last_px = false;
                        }
                        if WIN_TAIL_FLAG_LEAD != 0 {
                            gb.ppu.win_tail_end = 0;
                        }
                        if OBJ_ABORT != 0 && OBJ_ABORT_LATE {
                            gb.ppu.obj_abort_last = OBJ_ABORT_LAST_OFF;
                        }
                        gb.ppu.lx = 0;
                        if MIXER_DOT_LAG != 0 {
                            gb.ppu.tail_dot0 = TAIL_DOT0_OFF;
                            gb.ppu.mix_run = 0;
                        }
                        if M3_PIPE_LEAD_ANY {
                            // Per line: the M-cycle half is 4 dots at normal speed, 2 in double.
                            gb.ppu.m3_lead = (M3_PIPE_MCYCLES as isize
                                * (4isize >> gb.memory.current_speed)
                                + M3_PIPE_DELAY as isize
                                + M3_END_EARLY as isize) as i32;
                            // M3_END_EARLY's share is not paid back at the head.
                            gb.ppu.m3_delay = (gb.ppu.m3_lead as isize - M3_END_EARLY as isize) as u8;
                            gb.ppu.m3_hold = 0;
                        }
                        gb.ppu.smooth_scroll_sampled = false;
                        if STAT_M0_TAIL_ANY && STAT_M0_FIELD_TAIL_ABSORB {
                            gb.ppu.obj_dots_line = 0i32;
                        }
                        if SCX_FINE_LATCH_LIVE {
                            gb.ppu.scx_latch_until = -1i32;
                        }
                        gb.ppu.dropped_first_fetch = false;
                        // Finish the line's OAM scan.
                        if OAM_SCAN_DMA_LOCK != 0 {
                            if gb.ppu.scan_line == gb.ppu.ly as i32 || gb.memory.dma_busy {
                                let blocked = if gb.memory.dma_busy { sbDma } else { sbScan };
                                oam_scan_advance(gb, OAM_SCAN_DOTS, blocked);
                                // The line's scan is complete; its progress must not outlive it.
                                gb.ppu.scan_line = -1;
                            } else {
                                let sprites = fifo_get_sprites(gb);
                                gb.ppu.sprites = sprites;
                                if OAM_SCAN_DMA_HOLD != 0 {
                                    // What the burst read last (not on the LCD-on line).
                                    if !gb.ppu.first_line {
                                        scan_latch_burst(&mut gb.ppu);
                                    }
                                }
                            }
                        } else {
                            let sprites = fifo_get_sprites(gb);
                            gb.ppu.sprites = sprites;
                        }
                        if LCD_ON_LINE_NO_SCAN != 0 {
                            // The line the LCD comes on with has no OAM scan.
                            if gb.ppu.first_line {
                                gb.ppu.sprites.clear();
                            }
                        }
                        if LY0_PIPE_ANY {
                            // The pipeline advance, both halves paid here.
                            let base: isize = M3_PIPE_AHEAD as isize
                                + (if CGB_PIPE_MCYCLES != 0 {
                                    if gb.ppu.cgb { CGB_PIPE_MCYCLES as isize } else { 0 }
                                } else {
                                    0
                                });
                            // LY0_PIPE_MCYCLES is a DIFFERENCE: line 0 takes the max.
                            let mc: isize = if gb.ppu.ly == 0 && !gb.ppu.first_line {
                                max(base, LY0_PIPE_MCYCLES as isize)
                            } else {
                                base
                            };
                            if mc != 0 {
                                let adv: isize = mc * (4isize >> gb.memory.current_speed);
                                let head = gb.ppu.m3_delay as isize;
                                gb.ppu.m3_delay = max(0, head - adv) as u8;
                                gb.ppu.m3_hold = if M3_AHEAD_HOLD { adv as u8 } else { 0u8 };
                                for _ in 0..(adv - min(head, adv)) {
                                    fifo_pipeline_dot(gb);
                                }
                            }
                        }
                        // PORT: dropped when defined(gb_m3_len)
                    }
                }
                3 => {
                    // Drawing. Mode 3 ends the dot after the fetcher retires.
                    if fetcher_retired(&gb.ppu) {
                        if MIXER_TAIL_HBLANK != 0 {
                            // `lx < GB_WIDTH` guards line 0's revisit of the retire dot.
                            if gb.ppu.lx < GB_WIDTH as i32 {
                                mixer_note_stop(&mut gb.ppu);
                            }
                        }
                        if M3_PIPE_LEAD_ANY {
                            // The tail, burst on this dot.
                            fifo_burst_tail(gb);
                        }
                        if DMG_WIN_LAST_PX_CARRY != 0 {
                            // A WX = 166 match survives into the next line on a DMG.
                            if !gb.ppu.cgb && gb.ppu.wx as isize == GB_WIDTH + 6 && gb.ppu.window_trigger {
                                gb.ppu.win_carry = true;
                            }
                        }
                        // The flag waits out the pipeline's advance.
                        if LY0_PIPE_ANY {
                            if gb.ppu.m3_hold != 0 {
                                if STAT_IRQ_SPLIT {
                                    if gb.ppu.irq_mode == 3 {
                                        let l = stat_irq_lead(gb);
                                        if (gb.ppu.m3_hold as i32) <= m0_source_lead(&gb.ppu, l) {
                                            ppu_set_irq_mode(gb, 0u8);
                                        }
                                    }
                                }
                                gb.ppu.m3_hold -= 1;
                                gb.ppu.cycle_counter += 1;
                                continue;
                            }
                        }
                        // PORT: dropped when defined(gb_win_trace) / defined(gb_m3_len)
                        set_mode_flag(gb, 0u8);
                    } else {
                        if M3_PIPE_LEAD_ANY {
                            if gb.ppu.m3_delay != 0 {
                                gb.ppu.m3_delay -= 1;
                            } else {
                                fifo_pipeline_dot(gb);
                            }
                        } else {
                            fifo_pipeline_dot(gb);
                        }
                    }
                }
                0 => {
                    // H-Blank. The line-144 mode 2 STAT source one M-cycle early.
                    if gb.ppu.cycle_counter == M2_144_EARLY_DOT(gb)
                        && gb.ppu.ly == 143
                        && m2_144_early_active(gb)
                    {
                        ppu_handle_stat_interrupt(gb);
                    }
                    if STAT_LYC_LY_LEAD_ANY {
                        // The LYC comparator's LY steps ahead of the readable one.
                        let ld = lyc_lead_dots(gb);
                        if ld != 0 && gb.ppu.cycle_counter == gb_line_end(&gb.ppu) - ld {
                            fifo_lyc_ly_lead(gb);
                        }
                    }
                    // The next line's OAM source comes up in this line's last M-cycle.
                    if STAT_M2_EARLY {
                        if m2_lead_active(gb) && gb.ppu.cycle_counter == m2_early_dot(gb) {
                            fifo_m2_early_edge(gb);
                        }
                    }
                    if STAT_IRQ_SPLIT {
                        if STAT_M0_LEAD_DOMAIN {
                            if gb.ppu.cycle_counter == gb_line_end(&gb.ppu) - lead {
                                fifo_irq_line_advance(gb);
                            }
                        }
                    }
                    if gb.ppu.cycle_counter == gb_line_end(&gb.ppu) {
                        if WIN_CHECK_DEFER_ANY {
                            let cc = gb.ppu.cycle_counter;
                            win_check_rebase(&mut gb.ppu, cc);
                        }
                        if CGB_M0_FALL_DS_FIRST {
                            // Double speed: mode-0 falls, then a STAT write's enables
                            // land, then the comparator lets go.
                            if gb.memory.deferred_reg == 0xFF41u16
                                && gb.cgb_enabled
                                && gb.memory.current_speed != 0u8
                                && gb.ppu.ly != 143u8
                            {
                                gb.stat_hold = STAT_M0_GONE | STAT_LAND_AFTER;
                                ppu_handle_stat_interrupt(gb);
                                gb.stat_hold = STAT_M0_GONE;
                                ppu_handle_stat_interrupt(gb);
                                gb.stat_hold = 0;
                            }
                        }
                        gb.ppu.stat_chg_dot -= gb.ppu.cycle_counter;
                        if LCD_ON_TRIM_ANY {
                            if gb.ppu.lcdon_lines > 0 {
                                gb.ppu.lcdon_lines -= 1;
                            }
                        }
                        gb.ppu.cycle_counter = 0;
                        gb.ppu.ly += 1;
                        // Catch-up for the unsplit build.
                        if STAT_IRQ_SPLIT {
                            gb.ppu.irq_ly = gb.ppu.ly;
                        }
                        gb.ppu.read_mode = gb.ppu.read_mode | LY_JUST_CHANGED;
                        if gb.ppu.ly as isize == GB_HEIGHT {
                            if LY_BLIND_SCOPE >= 2 {
                                ly_advance_vblank_entry(gb);
                            } else {
                                set_mode_flag(gb, 1u8);
                            }
                            if STAT_M1_LEAD != 0 {
                                gb.m1_early = false;
                            }
                            if VBLANK_IRQ_LEAD != 0 {
                                if !gb.vbl_early {
                                    gb.interrupts.vblank_interrupt = true;
                                }
                                gb.vbl_early = false;
                            } else {
                                gb.interrupts.vblank_interrupt = true;
                            }
                            // PORT: dropped when defined(gb_phase_trace)
                            gb.ppu.frame = true;
                            #[cfg(feature = "gb_dot_counter")]
                            gb_frame_normal.set(gb_frame_normal.get() + 1);
                            gb.ppu.dots_since_frame = 0;
                            gb.ppu.current_window_line = -1;
                            gb.ppu.panel_blank = false;
                            if gb.ppu.lcd_on_first_frame {
                                // Drawn but not displayed (GbPpu.lcd_on_first_frame).
                                gb.ppu.lcd_on_first_frame = false;
                                ppu_blank_frame(gb);
                            }
                        } else {
                            if LY_BLIND_SCOPE >= 0 {
                                ly_advance_line(gb);
                            } else {
                                set_mode_flag(gb, 2u8);
                            }
                        }
                        // A carried match is this boundary's alone (lyc_sample_land).
                        if CGB_LYC_CMP_LATCH {
                            gb.lyc_bridge = false;
                        }
                    }
                }
                1 => {
                    // V-Blank. The line-144 OAM pulse's falling edge (M2_144_PULSE).
                    if M2_144_PULSE {
                        if gb.ppu.ly == 144u8 && gb.ppu.cycle_counter == m2_144_fall_dot(gb) {
                            ppu_handle_stat_interrupt(gb);
                        }
                    }
                    if STAT_LYC_LY_LEAD_ANY {
                        let ld = lyc_lead_dots(gb);
                        if ld != 0
                            && gb.ppu.ly != 0u8
                            && gb.ppu.ly != 153u8
                            && gb.ppu.cycle_counter == 456 - ld
                        {
                            fifo_lyc_ly_lead(gb);
                        }
                    }
                    // Line 0's pulse does not lead unless STAT_M2_EARLY_LY0 is on.
                    if STAT_M2_LY0_LEAD != 0 {
                        // A STAT write in flight that clears the enable is the
                        // enable this rise sees.
                        if gb.ppu.ly == 0u8
                            && lyc_lead_dots(gb) != 0
                            && gb.ppu.cycle_counter == 456 - lyc_lead_dots(gb)
                        {
                            gb.m2_ly0_up = true;
                            if !(gb.memory.deferred_reg == 0xFF41u16
                                && (gb.memory.deferred_val & 0x20u8) == 0u8)
                            {
                                ppu_handle_stat_interrupt(gb);
                            }
                        }
                    } else if STAT_M2_EARLY {
                        if m2_lead_active(gb) && gb.ppu.cycle_counter == m2_early_dot(gb) {
                            fifo_m2_early_edge(gb);
                        }
                    }
                    if STAT_IRQ_SPLIT {
                        if STAT_M0_LEAD_DOMAIN {
                            if gb.ppu.cycle_counter == 456 - lead {
                                fifo_irq_line_advance(gb);
                            }
                        }
                    }
                    if gb.ppu.cycle_counter == 456 {
                        gb.ppu.cycle_counter = 0;
                        if WIN_CHECK_DEFER_ANY {
                            win_check_rebase(&mut gb.ppu, 456i32);
                        }
                        gb.ppu.stat_chg_dot -= 456;
                        // Line 153's advance to 0 already ran in fifo_line153_edge.
                        if gb.ppu.ly == 0 {
                            if STAT_IRQ_SPLIT {
                                gb.ppu.irq_ly = gb.ppu.ly;
                            }
                            // With the pulse already up the mode-1 -> 2 hand-over is not a dip.
                            if STAT_M2_LY0_LEAD != 0 {
                                if lyc_lead_dots(gb) == 0 {
                                    ppu_handle_stat_interrupt(gb);
                                }
                            } else {
                                ppu_handle_stat_interrupt(gb);
                            }
                            if CGB_M1_FALL_FIRST {
                                // The mode-1 source falls ahead of a STAT write's
                                // enables landing on this dot.
                                if gb.cgb_enabled && gb.memory.current_speed == 0u8 {
                                    gb.stat_hold = STAT_LAND_AFTER;
                                }
                            }
                            set_mode_flag(gb, 2u8);
                            if CGB_M1_FALL_FIRST {
                                gb.stat_hold = 0;
                            }
                            if STAT_M2_LY0_LEAD != 0 {
                                gb.m2_ly0_up = false;
                            }
                        } else {
                            gb.ppu.ly += 1;
                            gb.ppu.read_mode = gb.ppu.read_mode | LY_JUST_CHANGED;
                            if STAT_IRQ_SPLIT {
                                gb.ppu.irq_ly = gb.ppu.ly;
                            }
                            if LY_BLIND_SCOPE >= 1 {
                                ly_advance_vblank(gb);
                            } else {
                                ppu_handle_stat_interrupt(gb);
                            }
                        }
                        if CGB_LYC_CMP_LATCH {
                            gb.lyc_bridge = false;
                        }
                    }
                    if STAT_IRQ_SPLIT {
                        // The LYC=0 source sees the snapback a lead ahead of the readable LY.
                        if STAT_M0_LEAD_DOMAIN {
                            if gb.ppu.ly == 153
                                && gb.ppu.irq_ly == 153
                                && gb.ppu.cycle_counter >= LY153_SNAP_DOT as i32 - lead
                            {
                                gb.ppu.irq_ly = 0;
                                ppu_handle_stat_interrupt(gb);
                            }
                        }
                    }
                    // Snapback and re-latch: fifo_line153_edge.
                    if gb.ppu.cycle_counter >= LY153_SNAP_DOT as i32
                        && gb.ppu.cycle_counter <= LYC_RELATCH_DOT as i32
                    {
                        fifo_line153_edge(gb);
                    }
                }
                _ => {}
            }
            gb.ppu.cycle_counter += 1;
        }
    } else {
        gb.ppu.cycle_counter = 0;
        if WIN_CHECK_DEFER_ANY {
            win_check_clear(&mut gb.ppu);
        }
        set_mode_flag(gb, 0u8);
        gb.ppu.ly = 0;
        if STAT_IRQ_SPLIT {
            gb.ppu.irq_ly = 0;
        }
        gb.ppu.stat_chg_dot = STAT_NO_HOLD;
        lcd_off_frame(gb);
        // Settled: only running, with the HBlank DMA edge detector at 0.
        let mem = &gb.memory;
        let off_wc: isize = if mem.write_deferred
            || (if CGB_WRITE_LATENCY_ANY { mem.pipe_reg != 0 } else { false })
            || gb.cpu.halted
            || gb.ppu.hdma_bytes_held
            || gb.ppu.hdma_seen_mode != 0u8
        {
            -1
        } else {
            mem.write_count
        };
        gb.ppu.off_wc = off_wc;
    }
}

/// Nim template: the fast paths' own question about a CGB LYC write in flight.
#[inline(always)]
pub fn lyc_none_in_flight(gb: &mut Gb) -> bool {
    if CGB_LYC_CMP_LATCH {
        if LYC_STOP_FOLDED { true } else { gb.lyc_land_left < 0 }
    } else {
        true
    }
}

#[inline]
pub fn fifo_tick(gb: &mut Gb, cycles: isize) {
    // The mode a CPU read in this M-cycle observes (GbPpu.read_mode).
    let m = gb.ppu.lcd_status & 3u8;
    gb.ppu.read_mode = m;
    // The panel's refresh clock runs whether or not the PPU drives it.
    gb.ppu.dots_since_frame += cycles as i32;
    #[cfg(feature = "gb_dot_counter")]
    gb_total_dots.set(gb_total_dots.get() + cycles as u64);
    // Lazy idle span: the first iteration of fifo_tick_slow's skip, hoisted.
    if m != 3 && (gb.ppu.lcd_control & 0x80u8) != 0 {
        let target = fifo_skip_target(gb, m);
        let next = gb.ppu.cycle_counter + cycles as i32;
        // `<=`: landing exactly on the target leaves the transition for the
        // next entry, as the loop does.
        if next <= target
            && (m != 1 || gb.ppu.cycle_counter > LYC_RELATCH_DOT as i32)
            && lyc_none_in_flight(gb)
        {
            gb.ppu.cycle_counter = next;
            return;
        }
    } else if (gb.ppu.lcd_control & 0x80u8) == 0 {
        // Switched off and settled: nothing to redo until a write or the blank frame.
        if gb.ppu.off_wc == gb.memory.write_count
            && !gb.ppu.hdma_bytes_held
            && (gb.ppu.dots_since_frame as isize) < DOTS_PER_FRAME as isize
        {
            return;
        }
    } else if PLAIN_LAZY_ON {
        // A deferred mode 3 costs one compare a tick, as an idle span does.
        let next = gb.ppu.cycle_counter + cycles as i32;
        if next <= gb.ppu.lazy_end && lyc_none_in_flight(gb) {
            gb.ppu.cycle_counter = next;
            return;
        }
    }
    fifo_tick_slow(gb, cycles);
}
