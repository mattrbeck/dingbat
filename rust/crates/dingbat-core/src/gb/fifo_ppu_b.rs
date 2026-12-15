//! Second half of fifo_ppu.nim (from `fifo_obj_size_write`): the shifter, the
//! mode 2/3/0/1 line machine, the plain spans, the lazy sync and fifo_tick.

use super::*;

use core::cmp::{max, min};

impl Gb {
    #[inline(never)]
    pub fn fifo_obj_size_write(&mut self) {
        if self.ppu.cycle_counter > self.ppu.obj_hi_dot {
            return;
        }
        let h = self.ppu.sprite_height();
        if h as u8 == self.ppu.obj_fix_h {
            return;
        }
        self.ppu.obj_fix_h = h as u8;
        let s = self.ppu.obj_fix_s;
        let lo = self.ppu.obj_fix_lo;
        let hi = self.ppu.vram[self.ppu.obj_fix_bank as usize][sprite_tile_bytes(s, self.ppu.ly, h).1 as usize];
        let palette = if self.cgb_native { sprite_cgb_palette(s) } else { sprite_dmg_palette(s) };
        let clear = GbPixel { color: 0, palette: 0, oam_idx: 0xFF, obj_to_bg: 0 };
        for col in 0..8isize {
            let shift = if sprite_x_flip(s) { col } else { 7 - col };
            let color = (((hi >> shift) & 0x1) << 1) | ((lo >> shift) & 0x1);
            let px = GbPixel { color, palette, oam_idx: s.oam_idx, obj_to_bg: sprite_priority(s) };
            let x = col as i32 + s.x as i32 - 8;
            let k = x - self.ppu.lx;
            if k >= 0 {
                // Still in the FIFO.
                if k < self.ppu.fifo_sprite.size as i32 {
                    let cur = self.ppu.fifo_sprite.fifo_get(k as usize);
                    if cur.oam_idx == s.oam_idx && cur.color != 0 {
                        self.ppu.fifo_sprite.fifo_set(k as usize, if color != 0 { px } else { clear });
                    } else if cur.color == 0 && color != 0 {
                        self.ppu.fifo_sprite.fifo_set(k as usize, px);
                    }
                }
            } else if x >= 0 {
                // Already emitted: it is in the mixer's held pairs.
                if MIXER_DOT_LAG != 0 && x >= self.ppu.lx - MIX_HOLD as i32 {
                    let hidx = (x & (MIX_HOLD as i32 - 1)) as usize;
                    let mut held = self.ppu.mix[hidx];
                    let owns = held.sp.oam_idx == s.oam_idx && held.sp.color != 0;
                    if owns || (held.sp.color == 0 && color != 0) {
                        held.sp = if color != 0 { px } else { clear };
                        self.ppu.mix[hidx] = held;
                        let v = self.fifo_mix(held.bg, held.sp, x);
                        let fi = GB_WIDTH * self.ppu.ly as usize + x as usize;
                        self.ppu.framebuffer[fi] = v;
                    }
                }
            }
        }
    }

    /// Nim template: one pixel out of the shifter. Always inline: with two call
    /// sites it stopped inlining into the dot loop, +3.63% on cgb-acid-hell.
    #[inline(always)]
    pub fn fifo_emit_pixel(&mut self) {
        let bg_px = self.ppu.fifo.fifo_shift();
        let has_sprite = self.ppu.fifo_sprite.size > 0;
        let sp_px = if has_sprite { self.ppu.fifo_sprite.fifo_shift() } else { GbPixel::default() };
        if self.ppu.lx >= 0 {
            if MIXER_DOT_LAG != 0 {
                let i = (self.ppu.lx & (MIX_HOLD as i32 - 1)) as usize;
                self.ppu.mix[i] = GbMixHold { bg: bg_px, sp: sp_px };
            }
            let lx = self.ppu.lx;
            let v = self.fifo_mix(bg_px, sp_px, lx);
            let fi = GB_WIDTH * self.ppu.ly as usize + lx as usize;
            self.ppu.framebuffer[fi] = v;
        }
        self.ppu.lx += 1;
    }
}

impl GbFifoPpu {
    /// Did the shifter walk past this object while LCDC.1 was low? Then it is
    /// gone for the line. Asked at the trigger: `lx + 8 > x` means the
    /// comparator was blocked on its dot; a window yield blocks one dot, which
    /// OBJ_ABORT_LEAD = 2 does not reach (a per-dot prune costs +0.69%). OAM
    /// X < 8 triggers on the line's first shifter dot; testing it retires
    /// left-edge objects never passed (fails gambatte scx_during_m3 and sprites).
    #[inline(never)]
    pub fn fifo_obj_walked_past(&mut self) -> bool {
        let x = self.sprites[0].x as i32;
        if x < 8i32 || self.lx - (x - 8i32) < OBJ_ABORT_LEAD as i32 {
            return false;
        }
        self.sprites.remove(0);
        true
    }

    #[inline]
    pub fn win_start_carries(&self) -> bool {
        if DMG_WIN_LAST_PX_CARRY == 0 { false } else { !self.cgb && self.lx == GB_WIDTH as i32 - 1 }
    }
}

impl Gb {
    #[inline(never)]
    pub fn win_defer_arm(&mut self) {
        self.ppu.win_defer = if self.ppu.cgb { CGB_WIN_EN_DEFER as u8 } else { DMG_WIN_EN_REVOKE as u8 };
        if self.ppu.win_defer == 0u8 {
            return;
        }
        self.ppu.win_revoking = false;
        self.ppu.wd_dot = self.ppu.cycle_counter;
        self.ppu.wd_win_hold = self.ppu.win_hold;
        self.ppu.wd_head = self.ppu.fifo.head;
        self.ppu.wd_tail = self.ppu.fifo.tail;
        self.ppu.wd_size = self.ppu.fifo.size;
        self.ppu.wd_fetcher_x = self.ppu.fetcher_x;
        self.ppu.wd_fetch_counter = self.ppu.fetch_counter;
        self.ppu.wd_obj_tile_fx = self.ppu.obj_tile_fx;
        self.ppu.wd_lx = self.ppu.lx;
        self.ppu.wd_head_cycle = self.ppu.head_cycle;
        if MIXER_DOT_LAG != 0 {
            self.ppu.wd_tail_dot0 = self.ppu.tail_dot0;
            self.ppu.wd_mix_run = self.ppu.mix_run;
        }
        if WIN_REVOKE_DS_PUSH != 0 {
            self.wd_ds_push = self.ppu.cgb && self.memory.current_speed != 0u8;
            if self.wd_ds_push {
                self.wd_fifo = self.ppu.fifo;
                self.wd_ds_ly = self.ppu.ly;
            }
        }
    }

    /// CGB_WIN_FALL_MATCH: the WX match on the LCDC.5 fall's own dot reloads the
    /// FIFO's remaining pixels from the latches (a half-done read passes the
    /// VRAM bus's last byte; the high latch holds the tile index until the high
    /// plane is read) and restarts the fetcher on its column: map read next dot,
    /// low plane 3 dots on, high 5. Nothing stalls, so its tile is pushed where
    /// the FIFO runs out, with what was read by then; a read on that dot leaves
    /// its byte for the next map read (CGB_WIN_CUT_PLANES).
    /// docs/dev/gb-derivations.md §2, "A WX match on the LCDC.5 fall's own dot
    /// (CGB)".
    #[inline(never)]
    pub fn win_fall_match(&mut self) -> bool {
        let fc = self.ppu.fetch_counter;
        if self.ppu.head_cycle || !(0..=7).contains(&fc) || self.memory.current_speed != 0u8 {
            return false;
        }
        self.ppu.current_window_line += 1;
        self.ppu.win_lx = WIN_LX_OFF;
        // The pixels left until the FIFO runs out; the match pixel is always emitted.
        let mut r = self.ppu.fifo.size;
        if fc == 0 && r == 8 {
            r = 1;
        }
        let lo_e = if fc == 3 { self.ppu.tile_num } else { self.ppu.tile_data_low };
        let hi_e = if (2..=4).contains(&fc) {
            self.ppu.tile_num
        } else if fc == 5 {
            self.ppu.tile_data_low
        } else {
            self.ppu.tile_data_high
        };
        let flip = (self.ppu.tile_attrs & 0b0010_0000) != 0;
        for i in 0..r {
            let shift = if flip { i } else { 7 - i };
            let slot = (self.ppu.fifo.head.wrapping_add_signed(i)) & 15;
            let attrs = self.ppu.tile_attrs;
            self.ppu.fifo.data[slot] = GbPixel {
                color: ((((hi_e >> shift) & 1) << 1) | ((lo_e >> shift) & 1)),
                palette: attrs & 0x7,
                oam_idx: 0,
                obj_to_bg: (attrs & 0x80) >> 7,
            };
        }
        self.ppu.fifo.size = r;
        self.ppu.fifo.tail = self.ppu.fifo.head.wrapping_add_signed(r) & 15;
        // The restart's tile: the BG map at the fetcher's column, then the planes
        // its reads reach before the push `r` dots on.
        let m: isize = if (self.ppu.lcd_control & 0x08u8) == 0 { 0x1800 } else { 0x1C00 };
        let o: isize = (((self.ppu.fetcher_x + self.ppu.scx_tile) & 0x1F)
            + ((((self.ppu.ly as isize) + (self.ppu.scy as isize)) >> 3) * 32))
            & 0x3FF;
        let idx = self.ppu.vram[0][(m + o) as usize];
        let attrs = self.ppu.vram[1][(m + o) as usize];
        let sel = self.ppu.bg_window_tile_data() != 0;
        let num: isize = if sel { idx as isize } else { idx as i8 as isize };
        let mut row: isize = ((self.ppu.ly as isize) + (self.ppu.scy as isize)) & 7;
        if (attrs & 0b0100_0000) != 0 {
            row = 7 - row;
        }
        let bank = ((attrs & 0b0000_1000) >> 3) as usize;
        let a: isize = (if sel { 0x0000 } else { 0x1000 }) + 16 * num + row * 2;
        self.ppu.fetch_scy = self.ppu.scy;
        self.ppu.tile_num = idx;
        self.ppu.tile_attrs = attrs;
        if r >= 3 {
            self.ppu.tile_data_low = self.ppu.vram[bank][a as usize];
        }
        self.ppu.tile_data_high = if r >= 5 { self.ppu.vram[bank][(a + 1) as usize] } else { idx };
        self.ppu.win_idx_residue = match r {
            1 => idx as i16,
            3 => self.ppu.tile_data_low as i16,
            5 => self.ppu.tile_data_high as i16,
            _ => -1i16,
        };
        self.ppu.fetch_counter = 7;
        self.ppu.fetcher_x = ((self.ppu.lx + r as i32 + (self.ppu.scx & 7) as i32) / 8) as isize;
        true
    }
}

impl GbFifoPpu {
    #[inline(never)]
    pub fn fifo_pad_unpop(&mut self) {
        let pad = self.win_pad as isize;
        self.win_pad = 0i32;
        // A WX store since the start moved the compare: no longer s - 1 pops in.
        if self.lx != self.win_pad_lx {
            return;
        }
        self.fifo.head = self.fifo.head.wrapping_add_signed(-pad) & 15;
        self.fifo.size += pad;
        let h = self.fifo.head;
        self.fifo.data[h] = GbPixel::default();
    }
}

impl Gb {
    pub fn tick_shifter(&mut self) {
        if self.ppu.fifo.size > 0 {
            if !self.ppu.smooth_scroll_sampled {
                self.ppu.fifo_sample_smooth_scroll();
            }
            // Object trigger, before the pop.
            // An object walked past with LCDC.1 low is gone: gambatte
            // sprites/sprite_late_enable_spx* bracket the flip at W - T = +2,
            // OBJ_ABORT_LEAD spent on the rising edge.
            if self.ppu.obj_fetch_on()
                && !self.ppu.sprites.is_empty()
                && (self.ppu.lx as isize) + 8 >= self.ppu.sprites[0].x as isize
                && !self.ppu.obj_yields_to_window()
                && !self.ppu.fifo_obj_walked_past()
            {
                self.ppu.fetching_sprite = true;
                // Read before the store below sets the flag (OBJ_TAIL_WALK_REFUND).
                let tail_walk: i32 = if OBJ_TAIL_WALK_REFUND != 0 {
                    if self.ppu.obj_last_px { 0i32 } else { max(0i32, self.ppu.lx - self.ppu.m3_retire_lx()) }
                } else {
                    0i32
                };
                if CGB_WIN_TAIL_LAST != 0 && self.ppu.lx == GB_WIDTH as i32 - 1 {
                    self.ppu.obj_last_px = true;
                }
                self.ppu.mixer_note_stop();
                // `lag` is 1..8 for an object hanging off the left edge, charged
                // against the tile before the first (gambatte
                // sprites/10spritesPrLine_1xpos0: X = 0 leaves that tile
                // unconsidered).
                let lag = self.ppu.lx + 8 - self.ppu.sprites[0].x as i32;
                let idx = 8 - self.ppu.fifo.size as i32 - lag;
                let tile = self.ppu.fetcher_x as i32 + (if idx < 0 { -1i32 } else { 0i32 });
                // This dot is the first of the penalty, so the countdown is one short.
                let mut pen = OBJ_FETCH_DOTS - 1;
                let mut slide = 0i32;
                if self.ppu.obj_tile_fx != tile {
                    self.ppu.obj_tile_fx = tile;
                    // Pan Docs' X = 0 exception: a flat 11 regardless of SCX
                    // (GBMicrotest ppu_spritex_vs_scx).
                    let sub = if self.ppu.sprites[0].x == 0 { 0i32 } else { idx & 7 };
                    pen += max(0i32, (7 - sub) - (OBJ_WAIT_SUB - 1));
                    if OBJ_HEAD_SLIDE != 0 && idx < 0 {
                        slide = max(0i32, sub - (8 - OBJ_WAIT_SUB));
                    }
                }
                if OBJ_TAIL_WALK_REFUND != 0 {
                    pen -= tail_walk;
                }
                self.ppu.obj_penalty = pen;
                if OBJ_ABORT_LATE {
                    self.ppu.obj_abort_last = if idx < 0 { OBJ_ABORT_LAST_OFF } else { self.ppu.cycle_counter + pen };
                }
                if STAT_M0_TAIL_ANY && STAT_M0_FIELD_TAIL_ABSORB {
                    self.ppu.obj_dots_line += pen;
                }
                self.ppu.obj_hi_dot = (if idx < 0 {
                    self.ppu.cycle_counter + OBJ_PLANE1_HEAD + slide
                } else {
                    self.ppu.cycle_counter + pen + OBJ_PLANE1_LAG
                }) - (if self.cgb_enabled { CGB_OBJ_SIZE_LATENCY as i32 } else { 0i32 });
                return;
            }
            // The window start: an equality on the pixel about to be emitted.
            // gambatte window/arg/late_wy_FFto2_ly2_* pin the dot
            // (`83 + WX + (SCX & 7)`); a `>=` could not be un-satisfied by a late WY
            // write. Pre-emit, so WX = 7 fires on the first pixel. Precomputed into
            // win_lx: a second per-dot branch here costs +1.7%. The restart enters
            // at counter 0, six dots to the push (Pan Docs' window cost).
            if self.ppu.lx == self.ppu.win_lx && self.ppu.win_start_reaches_pixels() {
                if !self.ppu.fetching_window {
                    if WIN_EN_HOLD > 0 {
                        if !self.ppu.window_enabled() {
                            if CGB_WIN_FALL_MATCH {
                                if !(self.ppu.cgb
                                    && self.we_off_dot == self.ppu.cycle_counter + CGB_WE_DISABLE_LATE as i32
                                    && self.win_fall_match())
                                {
                                    self.ppu.window_refuse_start();
                                }
                            } else {
                                self.ppu.window_refuse_start();
                            }
                        } else if CGB_WE_ENABLE_LATE != 0
                            && CGB_WE_ENABLE_FETCH_LATE != 0
                            && self.ppu.cgb
                            && self.memory.current_speed == 0u8
                            && self.we_on_dot == self.ppu.cycle_counter + CGB_WE_ENABLE_FETCH_LATE as i32
                        {
                            // A rise written on this dot reaches the comparator a dot late.
                            self.ppu.win_lx = WIN_LX_OFF;
                        } else {
                            if WIN_EN_REVOKE_ANY {
                                // Revocable start: record before WIN_EN_HOLD_BACK moves `lx`.
                                self.win_defer_arm();
                            }
                            if WIN_EN_HOLD_BACK != 0 && self.ppu.win_hold > 0u8 {
                                self.ppu.lx -= 1;
                            }
                            if self.ppu.win_start_carries() {
                                // Not revocable: the pixel is emitted and the start
                                // is owed to the next line (gambatte
                                // window/on_screen/wxA6_late_we_reenable_*).
                                if WIN_EN_REVOKE_ANY {
                                    self.ppu.win_defer = 0u8;
                                }
                                self.fifo_emit_pixel();
                                // Not win_start_reset: its clamp would rewind onto
                                // the pixel just emitted.
                                self.ppu.fifo_reset_bg(true);
                                return;
                            }
                            // fifo_reset_bg clears the hold on its way through.
                            self.ppu.win_start_reset();
                            return;
                        }
                    } else {
                        if self.ppu.win_start_carries() {
                            self.fifo_emit_pixel();
                            self.ppu.fifo_reset_bg(true);
                            return;
                        }
                        if WIN_EN_REVOKE_ANY {
                            self.win_defer_arm();
                        }
                        self.ppu.win_start_reset();
                        return;
                    }
                } else {
                    // The re-trigger edge `WX - 8` (WIN_FINE_PAD).
                    if WIN_FINE_PAD != 0 && self.ppu.win_pad != 0i32 {
                        self.ppu.fifo_pad_unpop();
                    }
                    if self.ppu.fetch_counter == WIN_REACT_PHASE
                        && self.ppu.win_react_last_park()
                        && self.ppu.window_enabled()
                    {
                        self.ppu.window_reactivate();
                    } else if CGB_WIN_RETRIG_LATCH != 0 && self.ppu.cgb && self.ppu.window_enabled() {
                        self.fifo_win_retrig_cgb();
                    }
                }
            }
            self.fifo_emit_pixel();
        } else {
            if WIN_EN_REVOKE_ANY {
                // A revocable window start's dots are counted here (CGB_WIN_EN_DEFER).
                // All five land in this empty-FIFO arm; a byte test at the top of
                // fifo_pipeline_dot costs +0.6%.
                if self.ppu.win_defer > 0u8 {
                    self.ppu.win_defer -= 1;
                    if self.ppu.win_defer == 0u8 && self.ppu.win_revoking {
                        self.win_defer_undo();
                    }
                }
            }
        }
    }
}

impl GbFifoPpu {
    #[inline]
    pub fn fetch_work_pending(&self, for_irq: bool) -> bool {
        let obj_x_max: usize = GB_WIDTH + 7;
        let wx_max: usize = GB_WIDTH + 6;
        let last_px = for_irq && M0_REQ_LAST_PX != 0;
        if self.fetching_sprite {
            // The object in the fetcher is still at the head of the list.
            if !(last_px
                && !self.sprites.is_empty()
                && self.sprites[0].x as usize == obj_x_max
                && self.lx == GB_WIDTH as i32 - 1)
            {
                return true;
            }
        } else if self.obj_fetch_on()
            && !self.sprites.is_empty()
            && self.sprites[0].x as usize <= obj_x_max - last_px as usize
        {
            return true;
        }
        // WIN_TAIL_FETCH: a started window whose restart has not pushed still owes
        // the fetcher. On the last pixel the devices part (CGB_WIN_TAIL_LAST): the
        // CGB waits for the fetch, the DMG ends with the pixel.
        if WIN_TAIL_FETCH != 0 && self.fetching_window && self.fetcher_x == 0 {
            if last_px {
                if self.lx < GB_WIDTH as i32 - 1 {
                    return true;
                }
            } else {
                if WIN_TAIL_FLAG_LEAD != 0 && self.win_tail_end != 0 && !self.obj_last_px {
                    return self.cycle_counter < self.win_tail_end;
                }
                if self.lx < GB_WIDTH as i32 - 1 || (CGB_WIN_TAIL_LAST != 0 && self.cgb && !self.obj_last_px) {
                    return true;
                }
            }
        }
        // Only a match still ahead of the shifter (WIN_TAIL_PASSED_MATCH).
        if !self.fetching_window
            && self.window_trigger
            && self.window_enabled()
            && self.wx as usize <= wx_max - last_px as usize
            && (WIN_TAIL_PASSED_MATCH == 0 || self.win_lx >= self.lx)
        {
            return true;
        }
        // A DMG line carried from the previous one (DMG_WIN_LAST_PX_CARRY) owes
        // nothing for its own WX = 166 match: AGE stat-mode-window-dmgC reads the
        // line as 172 + SCX, the same as WX = 167, and gambatte window/m2int_wxA6_*
        // [dmg] agree (holding mode 3 for it fails m2int_wxA6_scx3_m3stat_2 [dmg]).
        false
    }

    /// The BG fetcher running out of work, not the last pixel leaving the
    /// shifter, ends mode 3. In the last m3_lead pixels a pending object (X <= 167
    /// with LCDC.1 on: gambatte sprites/10spritesPrLine_10xposA6/A7 and
    /// sprite_late_disable_*) or an unstarted window (WX <= 166: gambatte
    /// window/m2int_wxA6_*; no `ly >= wy` term, the latch is the WY condition,
    /// window/arg/late_wy_1toFF_*) holds it open. "The FIFO does not yet hold the
    /// rest of the line" is deliberately not a term: it re-times mode 3's end on
    /// ordinary lines.
    #[inline]
    pub fn fetcher_retired(&self) -> bool {
        if !M3_PIPE_LEAD_ANY {
            self.lx >= GB_WIDTH as i32
        } else {
            if self.lx < self.m3_retire_lx() {
                return false;
            }
            if self.lx >= GB_WIDTH as i32 {
                return true;
            }
            !self.fetch_work_pending(false)
        }
    }
}

impl Gb {
    #[inline]
    pub fn fifo_pipeline_dot(&mut self) {
        if SCX_STORE_STALL_DOTS != 0 && self.ppu.scx_stall > 0 {
            self.ppu.scx_stall -= 1;
            return;
        }
        // One call site for tick_shifter (tick_sprite_fetcher's result).
        if self.ppu.fetching_sprite {
            if self.tick_sprite_fetcher() {
                return;
            }
        } else {
            self.tick_bg_fetcher();
        }
        self.tick_shifter();
    }

    #[inline(never)]
    pub fn win_revoke_keep(&mut self) {
        let m: isize = if (self.ppu.lcd_control & 0x40u8) == 0 { 0x1800 } else { 0x1C00 };
        let o: isize = (self.ppu.fetcher_x & 0x1F) + (((self.ppu.current_window_line >> 3) * 32) & 0x3FF);
        self.ppu.tile_num = self.ppu.vram[0][(m + o) as usize];
        self.ppu.tile_attrs = self.ppu.vram[1][(m + o) as usize];
        let sel = self.ppu.bg_window_tile_data() != 0;
        let num: isize = if sel { self.ppu.tile_num as isize } else { self.ppu.tile_num as i8 as isize };
        let base: isize = (if sel { 0x0000 } else { 0x1000 }) + 16 * num;
        let bank = ((self.ppu.tile_attrs & 0b0000_1000) >> 3) as usize;
        let mut row: isize = self.ppu.current_window_line & 7;
        if (self.ppu.tile_attrs & 0b0100_0000) != 0 {
            row = 7 - row;
        }
        if CGB_WIN_CUT_PLANES {
            // The restart's steps up to `fetch_counter`: low plane on step 3, high on 5.
            let fc = self.ppu.fetch_counter;
            if fc >= 3 {
                self.ppu.tile_data_low = self.ppu.vram[bank][(base + row * 2) as usize];
            }
            self.ppu.tile_data_high =
                if fc >= 5 { self.ppu.vram[bank][(base + row * 2 + 1) as usize] } else { self.ppu.tile_num };
            if (fc & 1) == 1 {
                // Reaching it on the idle step after a read: the ending map read
                // takes that read's byte.
                self.ppu.win_idx_residue = (if fc >= 5 {
                    self.ppu.tile_data_high
                } else if fc >= 3 {
                    self.ppu.tile_data_low
                } else {
                    self.ppu.tile_num
                }) as i16;
            }
        } else {
            self.ppu.tile_data_low = self.ppu.vram[bank][(base + row * 2) as usize];
            self.ppu.tile_data_high = self.ppu.vram[bank][(base + row * 2 + 1) as usize];
        }
        let _ = self.try_push_bg_pixels();
        self.ppu.fetch_counter = 0;
        self.tick_shifter();
    }

    #[inline(never)]
    pub fn win_defer_undo(&mut self) {
        self.ppu.win_defer = 0u8; // before the replay: it must not re-enter
        self.ppu.win_revoking = false;
        if CGB_WIN_REVOKE_KEEP != 0 && self.ppu.cgb && self.memory.current_speed == 0u8 {
            self.win_revoke_keep();
            return;
        }
        self.ppu.fifo.head = self.ppu.wd_head;
        self.ppu.fifo.tail = self.ppu.wd_tail;
        self.ppu.fifo.size = self.ppu.wd_size;
        self.ppu.fetcher_x = self.ppu.wd_fetcher_x;
        self.ppu.fetch_counter = self.ppu.wd_fetch_counter;
        self.ppu.obj_tile_fx = self.ppu.wd_obj_tile_fx;
        self.ppu.lx = self.ppu.wd_lx;
        self.ppu.head_cycle = self.ppu.wd_head_cycle;
        self.ppu.win_hold = self.ppu.wd_win_hold;
        self.ppu.fetching_window = false;
        self.ppu.current_window_line -= 1;
        if MIXER_DOT_LAG != 0 {
            self.ppu.tail_dot0 = self.ppu.wd_tail_dot0;
            self.ppu.mix_run = self.ppu.wd_mix_run;
        }
        // Re-derived: WIN_LX_OFF with the bit low.
        self.ppu.fifo_arm_window();
        self.tick_shifter();
        let mut extra: isize = 0;
        if self.ppu.cgb {
            if CGB_WIN_REVOKE_DS_TRIM != 0 && self.memory.current_speed != 0 {
                extra = CGB_WIN_REVOKE_DS_TRIM;
            }
        } else {
            if DMG_WIN_EN_REVOKE != 0 {
                extra = (self.ppu.cycle_counter - self.ppu.wd_dot) as isize;
            }
        }
        for _ in 0..extra {
            self.fifo_pipeline_dot();
        }
    }

    #[inline(never)]
    pub fn win_revoke_ds_push(&mut self) {
        if !self.wd_ds_push
            || self.wd_ds_ly != self.ppu.ly
            || !self.ppu.fetching_window
            || self.ppu.win_defer != 0u8
            || self.ppu.cycle_counter - self.ppu.wd_dot != CGB_WIN_EN_DEFER as i32 + 1
        {
            return;
        }
        self.wd_ds_push = false;
        self.ppu.fifo = self.wd_fifo;
        self.ppu.win_defer = 0u8;
        self.ppu.win_revoking = false;
        self.ppu.fetcher_x = self.ppu.wd_fetcher_x;
        self.ppu.fetch_counter = self.ppu.wd_fetch_counter;
        self.ppu.obj_tile_fx = self.ppu.wd_obj_tile_fx;
        self.ppu.lx = self.ppu.wd_lx;
        self.ppu.head_cycle = self.ppu.wd_head_cycle;
        self.ppu.win_hold = self.ppu.wd_win_hold;
        self.ppu.fetching_window = false;
        self.ppu.current_window_line -= 1;
        if MIXER_DOT_LAG != 0 {
            self.ppu.tail_dot0 = self.ppu.wd_tail_dot0;
            self.ppu.mix_run = self.ppu.wd_mix_run;
        }
        self.ppu.fifo_arm_window();
        self.tick_shifter();
    }

    /// LCDC.1 low during an object's stall abandons the fetch and drops the
    /// object (it would re-trigger when the bit returns; gambatte
    /// sprite_late_enable_spx*); the rest of the penalty, wait half included, is
    /// refunded to shifter and flag alike: charge = min(W - OBJ_ABORT_LEAD - T,
    /// P), OBJ_ABORT_LEAD = 2 fitted from both sides by gambatte
    /// sprites/sprite_late_disable_* and sprite_late_late_disable_*. mealybug
    /// m3_lcdc_obj_en_change_variant gives the same lead, so OBJ_ABORT_FLAG_HOLD
    /// is 0. A table of trigger dots holds only for the pipeline phase it was
    /// taken on. The CGB does not cancel (CGB_OBJ_ABORT = 0): the variant's
    /// _cgb_c reference keeps the full penalty, though a CGB LCDC.1 latency of 4+
    /// dots would look the same.
    pub fn fifo_obj_abort(&mut self) {
        self.ppu.fetching_sprite = false;
        self.ppu.obj_penalty = 0;
        if !self.ppu.sprites.is_empty() {
            self.ppu.sprites.remove(0);
        }
        // The lead, spent as catch-up dots.
        for _ in 0..OBJ_ABORT_LEAD {
            self.fifo_pipeline_dot();
        }
        // The dot only the flag sees.
        if OBJ_ABORT_FLAG_HOLD != 0 {
            self.ppu.m3_hold += OBJ_ABORT_FLAG_HOLD as u8;
        }
    }

    /// LCDC.1 low on a dot after the stall that still reaches the fetcher at
    /// W - OBJ_ABORT_LEAD (gambatte sprite_late_late_disable_*, W = T + P):
    /// refund the dots still owed. obj_abort_last is a sentinel on the idx < 0
    /// arm, where mealybug m3_lcdc_obj_en_change_variant band 0 wants no refund.
    /// Only while mode 3 draws: the refund's shifter dots would otherwise write
    /// past the line, and past the framebuffer after line 143
    /// (gb_obj_abort_late_test).
    pub fn fifo_obj_abort_late(&mut self) {
        let refund = self.ppu.obj_abort_last + 1 + OBJ_ABORT_LEAD as i32 - self.ppu.cycle_counter;
        self.ppu.obj_abort_last = OBJ_ABORT_LAST_OFF;
        if self.ppu.mode_flag() != 3u8 {
            return;
        }
        let mut i = 0i32;
        while i < refund && self.ppu.lx < GB_WIDTH as i32 {
            self.fifo_pipeline_dot();
            i += 1;
        }
    }

    /// Nim template: the dot the mode 2 -> 3 boundary lands on.
    #[inline(always)]
    pub fn m3_start_dot(&mut self) -> i32 {
        if M3_GRID_EARLY != 0 { 80i32 - (M3_GRID_EARLY * (4isize >> self.memory.current_speed)) as i32 } else { 80i32 }
    }

    /// Nim template: the next dot of this line an idle mode has something to do on.
    /// Once per M-cycle of every memory access: as an out-of-line call it costs
    /// +1.0%.
    #[inline(always)]
    pub fn fifo_skip_target(&mut self, m: u8) -> i32 {
        if !STAT_M0_LEAD_DOMAIN {
            let mut tgt = if m == 2 {
                self.m3_start_dot()
            } else if self.ppu.ly == 143 && m == 0 && self.m2_144_early_active() {
                self.m2_144_early_dot()
            } else if self.m2_early_stop() {
                self.m2_early_dot()
            } else if STAT_LYC_LY_LEAD_ANY
                && self.lyc_lead_dots() != 0
                && self.ppu.cycle_counter <= self.ppu.gb_line_end() - self.lyc_lead_dots()
            {
                self.ppu.gb_line_end() - self.lyc_lead_dots()
            } else {
                self.ppu.gb_line_end()
            };
            if WIN_CHECK_DEFER_ANY {
                // A pending comparator sample is a stop of its own (WIN_CHECK_DEFER).
                if self.ppu.win_check_dot >= 0
                    && self.ppu.win_check_dot < tgt
                    && self.ppu.cycle_counter <= self.ppu.win_check_dot
                {
                    tgt = self.ppu.win_check_dot;
                }
            }
            tgt
        } else {
            // A STAT_IRQ_LEAD build stops twice per boundary, `lead` dots apart.
            let boundary = if m == 2 { self.m3_start_dot() } else { self.ppu.gb_line_end() };
            let mut tgt = boundary;
            let irq_dot = boundary - self.stat_irq_lead();
            if irq_dot >= self.ppu.cycle_counter {
                tgt = irq_dot;
            }
            if STAT_M2_EARLY && self.m2_early_stop() {
                let m2_dot = self.m2_early_dot();
                if m2_dot >= self.ppu.cycle_counter && m2_dot < tgt {
                    tgt = m2_dot;
                }
            }
            if self.ppu.ly == 143
                && m == 0
                && self.m2_144_early_active()
                && self.m2_144_early_dot() >= self.ppu.cycle_counter
                && self.m2_144_early_dot() < tgt
            {
                tgt = self.m2_144_early_dot();
            }
            tgt
        }
    }

    #[inline(never)]
    pub fn fifo_m2_early_edge(&mut self) {
        if self.ppu.m2_early() {
            self.ppu_handle_stat_interrupt();
        }
    }

    /// The LY 153 -> 0 snapback is an edge the STAT line sees inside line 153
    /// (daid ppu_scanline_bgp resyncs on it every frame). Inlined into the bus
    /// path it costs +0.37%.
    #[inline(never)]
    pub fn fifo_line153_edge(&mut self) {
        if self.ppu.ly == 153 {
            // Near side: LY changes; the comparator is blind for LYC_SETTLE_DOTS.
            self.ppu.ly = 0;
            if STAT_IRQ_SPLIT {
                self.ppu.irq_ly = 0;
            }
            self.ppu_handle_stat_interrupt();
        } else if self.ppu.ly == 0
            && (self.ppu.cycle_counter == LYC_RELATCH_DOT || self.ppu.cycle_counter == self.lyc_src_relatch_dot())
        {
            // Far side: the comparator re-latches.
            if CGB_LYC153_SRC_HOLD
                && self.cgb_enabled
                && self.memory.deferred_reg == 0xFF41u16
                && self.ppu.cycle_counter == self.lyc_src_relatch_dot()
            {
                self.stat_hold = STAT_LYC153_HELD;
                self.ppu_handle_stat_interrupt();
                self.stat_hold = 0;
            }
            self.ppu_handle_stat_interrupt();
        }
    }
}

// Can the mode-0 source's lead exceed the retire -> flag hand-off (m3_hold)?
// Where it fits inside the hold the dot-loop hook compiles out, worth 1.3% of
// retired instructions.
pub const M0_LOOKAHEAD_REACHABLE: bool = STAT_DOMAIN_LEAD != 0 || !M3_AHEAD_HOLD || STAT_M0_LEAD_T > 4 * M3_PIPE_AHEAD;

impl Gb {
    /// Nim template: STAT_LYC_LY_LEAD_DOTS / _DS for the speed the CPU is in.
    #[inline(always)]
    pub fn lyc_lead_dots(&mut self) -> i32 {
        if self.memory.current_speed == 0 { STAT_LYC_LY_LEAD_DOTS as i32 } else { STAT_LYC_LY_LEAD_DS as i32 }
    }

    pub fn fifo_cgb_line_end(&mut self) {
        // 1. A STAT write in flight whose enable bits land on this dot.
        self.stat_hold = STAT_HOLD_M0 | STAT_HOLD_M2_144;
        if self.memory.deferred_reg == 0xFF41u16 {
            self.ppu_handle_stat_interrupt();
        }
        // 2. The comparator lets go of this line's match.
        self.ppu.irq_ly = if CGB_LYC_CMP_LATCH && CGB_LYC_BRIDGE != 0 {
            if self.lyc_bridge { self.ppu.ly + 1 } else { self.lyc_sampled_of() + 1 }
        } else {
            self.ppu.lyc + 1
        };
        if self.ppu.ly as usize + 1 == GB_HEIGHT {
            if VBLANK_IRQ_LEAD != 0 {
                self.interrupts.vblank_interrupt = true;
                self.vbl_early = true;
            }
            if STAT_M1_LEAD != 0
                && !(self.memory.deferred_reg == 0xFF41u16 && (self.memory.deferred_val & 0x10u8) == 0u8)
            {
                self.ppu_handle_stat_interrupt();
                self.m1_early = true;
            }
        }
        self.ppu_handle_stat_interrupt();
        // 3. The mode-0 source falls.
        self.stat_hold = STAT_HOLD_M2_144;
        self.ppu_handle_stat_interrupt();
        // 4. The comparator answers for the next line.
        self.ppu.irq_ly = self.ppu.ly + 1;
        self.ppu_handle_stat_interrupt();
        // 5. Line 143's OAM pulse ends.
        self.stat_hold = 0;
        if self.ppu.ly as usize + 1 == GB_HEIGHT {
            self.ppu_handle_stat_interrupt();
        }
    }

    #[inline(never)]
    pub fn fifo_lyc_ly_lead(&mut self) {
        if CGB_LINE_END_ACTIVE && self.cgb_enabled && (self.ppu.lcd_status & 3u8) == 0u8 {
            self.fifo_cgb_line_end();
            return;
        }
        self.ppu.irq_ly = self.ppu.ly + 1;
        if self.ppu.irq_ly as usize == GB_HEIGHT {
            // Entering vblank (STAT_M1_LEAD, VBLANK_IRQ_LEAD).
            if VBLANK_IRQ_LEAD != 0 {
                self.interrupts.vblank_interrupt = true;
                self.vbl_early = true;
            }
            if STAT_M1_LEAD != 0
                && !(self.memory.deferred_reg == 0xFF41u16 && (self.memory.deferred_val & 0x10u8) == 0u8)
            {
                // The match on line 143 lets go before the mode-1 source rises.
                self.ppu_handle_stat_interrupt();
                self.m1_early = true;
            }
        }
        self.ppu_handle_stat_interrupt();
    }

    pub fn fifo_irq_line_advance(&mut self) {
        if self.ppu.irq_mode == 1 {
            // Line 153 has already snapped irq_ly to 0.
            if self.ppu.irq_ly != 0 {
                self.ppu.irq_ly += 1;
            }
            if self.ppu.irq_ly == 0 {
                self.ppu.irq_mode = 2;
            }
        } else {
            self.ppu.irq_ly += 1;
            self.ppu.irq_mode = if self.ppu.irq_ly as usize == GB_HEIGHT { 1u8 } else { 2u8 };
        }
        self.ppu_handle_stat_interrupt();
    }
}

impl GbFifoPpu {
    /// Measured from m3_retire_lx, not GB_WIDTH: the loop exits on the retire
    /// dot, so counting from GB_WIDTH never fires for a lead inside
    /// M3_PIPE_DELAY + M3_END_EARLY. Out of line: a second copy of
    /// fetch_work_pending in the mode 3 branch is the inline cliff.
    #[inline(never)]
    pub fn fifo_irq_m0_ready(&self, lead: i32) -> bool {
        if self.lx < self.m3_retire_lx() - lead {
            return false;
        }
        if self.lx >= GB_WIDTH as i32 - lead {
            return true;
        }
        !self.fetch_work_pending(true)
    }
}

impl Gb {
    #[inline(never)]
    pub fn fifo_tail_m0_request(&mut self) {
        if self.m0_tail_dot < 0 {
            if self.ppu.fetch_work_pending(true) {
                return;
            }
            self.m0_tail_dot = self.ppu.cycle_counter;
        }
        let lead = self.stat_irq_lead();
        if self.ppu.cycle_counter - self.m0_tail_dot >= self.ppu.m3_hold as i32 - self.ppu.m0_source_lead(lead) {
            self.ppu_set_irq_mode(0u8);
        }
    }

    // ---- The VRAM DMA's write port in mode 3 (VDMA_M3_PORT, gb.nim) ----

    #[inline(never)]
    pub fn vdma_dot_busy(&mut self, dot: i32) -> bool {
        // An object's two plane reads, OBJ_PLANE_GAP apart (steps, so the low one
        // starts a dot before its read).
        let hi = self.ppu.obj_hi_dot + (if self.cgb_enabled { CGB_OBJ_SIZE_LATENCY as i32 } else { 0i32 });
        if dot >= hi - OBJ_PLANE_GAP - 1 && dot <= hi {
            return true;
        }
        // No fetch: the head delay, and the head's discarded fetch (DocBoy's
        // conflict tests and a reference run land the bytes on all four of its
        // dots, every row; docs/dev/oracles.md).
        if self.ppu.m3_delay != 0 || !self.ppu.dropped_first_fetch {
            return false;
        }
        if SCX_STORE_STALL_DOTS != 0 && self.ppu.scx_stall > 0 {
            return false;
        }
        // The background fetcher does not step under an object's head-arm fetch,
        // nor on its tail dot.
        if self.ppu.fetching_sprite && (self.ppu.obj_penalty <= 0 || self.ppu.obj_tile_fx != self.ppu.fetcher_x as i32)
        {
            return false;
        }
        // Tile map, low plane, high plane: a two-dot step ending on its read.
        self.ppu.fetch_counter >= 0
            && matches!(
                FETCHER_ORDER[((self.ppu.fetch_counter | 1) + 5) as usize],
                FetchStage::GetTile | FetchStage::GetTileDataLow | FetchStage::GetTileDataHigh
            )
    }

    #[inline(never)]
    pub fn vdma_port_busy(&mut self) -> bool {
        if !self.ppu.lcd_enabled() || self.ppu.mode_flag() != 3u8 {
            return false;
        }
        self.fifo_sync();
        let dot = self.ppu.cycle_counter;
        if self.ppu.lx >= GB_WIDTH as i32 {
            // Past the retire dot the tail burst has run and left which dots held the bus.
            let i = dot - self.ppu.vdma_tail_dot0;
            return (0..32).contains(&i) && ((self.ppu.vdma_tail_busy >> i) & 1u32) != 0;
        }
        self.vdma_dot_busy(dot)
    }

    /// The fetcher's step on the dot after the line's last pixel still runs:
    /// DocBoy's SCX rows end three ways by SCX & 7, that step reading at SCX 2,
    /// 4, 6, and one more not.
    #[inline(never)]
    pub fn fifo_burst_tail_vdma(&mut self) {
        let dot0 = self.ppu.cycle_counter;
        let mut busy = 0u32;
        let mut i = 0i32;
        while self.ppu.lx < GB_WIDTH as i32 && i < 64 {
            if i < 32 && self.vdma_dot_busy(dot0 + i) {
                busy |= 1u32 << i;
            }
            self.fifo_pipeline_dot();
            i += 1;
        }
        if i < 32 && self.vdma_dot_busy(dot0 + i) {
            busy |= 1u32 << i;
        }
        self.ppu.vdma_tail_dot0 = dot0;
        self.ppu.vdma_tail_busy = busy;
    }

    /// Inline: only fifo_tick_slow changes size (-0.04%); re-run the
    /// per-function size diff before changing it.
    #[inline]
    pub fn fifo_burst_tail(&mut self) {
        if VDMA_M3_PORT != 0 {
            // The retire dot only: the flag's hold re-enters here with nothing left.
            if self.ppu.vdma_copying && self.ppu.lx < GB_WIDTH as i32 {
                self.fifo_burst_tail_vdma();
                return;
            }
        }
        let mut guard = 0isize;
        while self.ppu.lx < GB_WIDTH as i32 && guard < 64 {
            self.fifo_pipeline_dot();
            guard += 1;
        }
    }
}

// Mode 3's steady state, stripped (fifo_ppu.nim).
knob!(PLAIN_SPAN: isize = 1);
pub const PLAIN_SPAN_ON: bool = PLAIN_SPAN != 0
    && M3_THROWAWAY_DOTS == 4
    && SCX_STORE_STALL_DOTS == 0
    && !(STAT_IRQ_SPLIT && M0_LOOKAHEAD_REACHABLE)
    && BG_EN_AT_MIX != 0;

impl Gb {
    #[inline]
    pub fn fifo_plain_ok(&mut self, n: isize) -> bool {
        let lx_end = self.ppu.lx + n as i32;
        let cc = self.ppu.cycle_counter;
        let ppu = &self.ppu;
        let mut result = ppu.m3_delay == 0
        && ppu.dropped_first_fetch
        && !ppu.head_cycle
        && ppu.smooth_scroll_sampled
        && !ppu.fetching_sprite
        // A window past its restart's first push, still enabled.
        && (!ppu.fetching_window
            || (ppu.fetcher_x != 0
                && ppu.window_enabled()
                && !ppu.win_revoking
                && (CGB_WX0_TILE1_ZERO == 0 || ppu.fetcher_x != 1 || !ppu.win_wx0_tile1())
                && (CGB_WE_ENABLE_FETCH_LATE == 0 || cc >= self.we_on_dot)))
        && ppu.fetch_counter >= 0
        && lx_end < ppu.m3_retire_lx()
        && (ppu.win_lx < ppu.lx || ppu.win_lx > lx_end)
        && (!ppu.obj_fetch_on() || ppu.sprites.is_empty() || lx_end + 8 < ppu.sprites[0].x as i32);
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

    pub fn fifo_plain_span_of<const WIN: bool, const SPR: bool, const SGB: bool>(&mut self, n: isize, blocks: bool) {
        let row: usize = GB_WIDTH * self.ppu.ly as usize;
        // fifo_mix with an empty OBJ FIFO: the BG entry through LCDC.0 and its palette.
        // SGB pixels through fifo_mix measured +83% on Pokemon Blue; an SGB test
        // in the shared copies, +0.2-0.4% on every other game.
        let native = self.cgb_native;
        let bg_on = self.ppu.bg_display() || native;
        let cell_row: usize = if SGB { (self.ppu.ly as usize >> 3) * SGB_ATTR_W } else { 0 };
        macro_rules! emit {
            () => {{
                // As fifo_emit_pixel: the OBJ FIFO pops with the BG one.
                let bg_px = self.ppu.fifo.fifo_shift();
                let (has_sp, sp_px) = if SPR {
                    let has_sp = self.ppu.fifo_sprite.size > 0;
                    let sp_px = if has_sp { self.ppu.fifo_sprite.fifo_shift() } else { GbPixel::default() };
                    (has_sp, sp_px)
                } else {
                    (false, GbPixel::default())
                };
                if self.ppu.lx >= 0 {
                    if MIXER_DOT_LAG != 0 {
                        let i = (self.ppu.lx & (MIX_HOLD as i32 - 1)) as usize;
                        self.ppu.mix[i] = GbMixHold { bg: bg_px, sp: sp_px };
                    }
                    if has_sp {
                        let lx = self.ppu.lx;
                        let v = self.fifo_mix(bg_px, sp_px, lx);
                        self.ppu.framebuffer[row + lx as usize] = v;
                    } else {
                        let c = if bg_on { bg_px.color } else { 0u8 };
                        let final_: usize = if native { c as usize } else { self.ppu.bgp[c as usize] as usize };
                        if SGB {
                            let cell = cell_row + (self.ppu.lx >> 3) as usize;
                            let sgb = self.sgb.as_ref().unwrap();
                            let v = sgb.pal[sgb.attr[cell] as usize * 4 + final_];
                            let fi = row + self.ppu.lx as usize;
                            self.ppu.framebuffer[fi] = v;
                        } else {
                            let o = (bg_px.palette as usize * 4 + final_) * 2;
                            let v = (self.ppu.pram[o] as u16) | ((self.ppu.pram[o + 1] as u16) << 8);
                            let fi = row + self.ppu.lx as usize;
                            self.ppu.framebuffer[fi] = v;
                        }
                    }
                }
                self.ppu.lx += 1;
            }};
        }
        macro_rules! get_tile {
            () => {{
                let (m, o): (isize, isize) = if WIN {
                    let m: isize = if (self.ppu.lcd_control & 0x40u8) == 0 { 0x1800 } else { 0x1C00 };
                    let o: isize = (self.ppu.fetcher_x & 0x1F) + (((self.ppu.current_window_line >> 3) * 32) & 0x3FF);
                    (m, o)
                } else {
                    let m: isize = if (self.ppu.lcd_control & 0x08u8) == 0 { 0x1800 } else { 0x1C00 };
                    self.ppu.fetch_scy = self.ppu.scy;
                    let o: isize = (((self.ppu.fetcher_x + self.ppu.scx_tile) & 0x1F)
                        + ((((self.ppu.ly as isize) + (self.ppu.scy as isize)) >> 3) * 32))
                        & 0x3FF;
                    (m, o)
                };
                self.ppu.tile_num = self.ppu.vram[0][(m + o) as usize];
                self.ppu.tile_attrs = self.ppu.vram[1][(m + o) as usize];
            }};
        }
        macro_rules! get_data {
            ($low_plane:expr) => {{
                let low_plane: bool = $low_plane;
                let sel = self.ppu.bg_window_tile_data() != 0;
                let tile_num: isize = if sel { self.ppu.tile_num as isize } else { self.ppu.tile_num as i8 as isize };
                let tile_ptr: isize = (if sel { 0x0000 } else { 0x1000 }) + 16 * tile_num;
                let bank_num: isize = ((self.ppu.tile_attrs & 0b0000_1000) >> 3) as isize;
                let mut tile_row: isize = if WIN {
                    self.ppu.current_window_line & 7
                } else if self.quirks.scy_fetch_latch {
                    ((self.ppu.ly as isize) + (self.ppu.fetch_scy as isize)) & 7
                } else {
                    ((self.ppu.ly as isize) + (self.ppu.scy as isize)) & 7
                };
                if (self.ppu.tile_attrs & 0b0100_0000) != 0 {
                    tile_row = 7 - tile_row;
                }
                let off: isize = tile_ptr + tile_row * 2 + (if low_plane { 0 } else { 1 });
                if CGB_TDSEL_GLITCH {
                    if sel {
                        self.ppu.tdsel_addr = (off | (bank_num << TDSEL_ADDR_BANK)) as i32;
                    }
                }
                self.ppu.vram[bank_num as usize][off as usize]
            }};
        }
        let mut left = n;
        while left > 0 {
            // The steady cycle, eight dots from a push.
            if blocks && left >= 8 && self.ppu.fetch_counter == 0 && self.ppu.fifo.size == 7 {
                for _ in 0..7 {
                    emit!();
                }
                get_tile!();
                self.ppu.tile_data_low = get_data!(true);
                self.ppu.tile_data_high = get_data!(false);
                let _ = self.try_push_bg_pixels();
                emit!();
                self.ppu.cycle_counter += 8;
                left -= 8;
                continue;
            }
            match FETCHER_ORDER[(self.ppu.fetch_counter + 5) as usize] {
                FetchStage::GetTile => {
                    get_tile!();
                    self.ppu.fetch_counter += 1;
                }
                FetchStage::GetTileDataLow => {
                    self.ppu.tile_data_low = get_data!(true);
                    self.ppu.fetch_counter += 1;
                }
                FetchStage::GetTileDataHigh => {
                    self.ppu.tile_data_high = get_data!(false);
                    self.ppu.fetch_counter += 1;
                    if self.try_push_bg_pixels() {
                        self.ppu.fetch_counter = 0;
                    }
                }
                FetchStage::PushPixel => {
                    if self.try_push_bg_pixels() {
                        self.ppu.fetch_counter = 0;
                    }
                }
                FetchStage::Sleep => {
                    self.ppu.fetch_counter += 1;
                }
            }
            if self.ppu.fifo.size > 0 {
                emit!();
            }
            self.ppu.cycle_counter += 1;
            left -= 1;
        }
    }

    #[inline(never)]
    pub fn fifo_plain_span_sgb(&mut self, n: isize, blocks: bool) {
        if self.ppu.fifo_sprite.size > 0 {
            if self.ppu.fetching_window {
                self.fifo_plain_span_of::<true, true, true>(n, blocks);
            } else {
                self.fifo_plain_span_of::<false, true, true>(n, blocks);
            }
        } else if self.ppu.fetching_window {
            self.fifo_plain_span_of::<true, false, true>(n, blocks);
        } else {
            self.fifo_plain_span_of::<false, false, true>(n, blocks);
        }
    }

    #[inline]
    pub fn fifo_plain_span(&mut self, n: isize, blocks: bool) {
        if self.ppu.sgb_attr {
            self.fifo_plain_span_sgb(n, blocks);
        } else if self.ppu.fifo_sprite.size > 0 {
            if self.ppu.fetching_window {
                self.fifo_plain_span_of::<true, true, false>(n, blocks);
            } else {
                self.fifo_plain_span_of::<false, true, false>(n, blocks);
            }
        } else if self.ppu.fetching_window {
            self.fifo_plain_span_of::<true, false, false>(n, blocks);
        } else {
            self.fifo_plain_span_of::<false, false, false>(n, blocks);
        }
    }
}

knob!(PLAIN_LAZY: isize = 1);
pub const PLAIN_LAZY_ON: bool = PLAIN_SPAN_ON && PLAIN_LAZY != 0;
pub const PLAIN_LAZY_MIN: i32 = 8i32; // fewer dots than this past the tick: run them

impl GbFifoPpu {
    #[inline]
    pub fn fifo_plain_horizon(&self) -> i32 {
        let mut result = self.m3_retire_lx() - self.lx - 1;
        if self.win_lx >= self.lx {
            result = min(result, self.win_lx - self.lx - 1);
        }
        if self.obj_fetch_on() && !self.sprites.is_empty() {
            result = min(result, self.sprites[0].x as i32 - 9 - self.lx);
        }
        if WIN_CHECK_DEFER_ANY && self.win_check_dot >= self.cycle_counter {
            result = min(result, self.win_check_dot - self.cycle_counter);
        }
        result
    }
}

impl Gb {
    #[inline(never)]
    pub fn fifo_lazy_sync(&mut self) {
        // LYC_LAZY_HOLD (below) is no deferred span.
        if self.ppu.lazy_end < 0 {
            return;
        }
        let now = self.ppu.cycle_counter;
        self.ppu.cycle_counter = self.ppu.lazy_dot;
        self.ppu.lazy_end = 0;
        let n = (now - self.ppu.lazy_dot) as isize;
        self.fifo_plain_span(n, true);
    }

    pub fn fifo_lazy_enter(&mut self, remaining: isize, h: i32) {
        self.ppu.lazy_dot = self.ppu.cycle_counter;
        self.ppu.lazy_end = self.ppu.cycle_counter + h;
        self.ppu.cycle_counter += remaining as i32;
    }
}

// A CGB LYC write in flight must route every tick through fifo_tick_lyc_land
// until it lands. A compare of its own in fifo_tick costs +0.30..0.53% of
// retired instructions on GBC games, so it is folded into the window check's
// pending dot and `lazy_end`, both lent out and put back around the dots and
// every PPU register write. false is the A/B control.
knob!(LYC_STOP_FOLD: bool = true);
pub const LYC_STOP_FOLDED: bool = LYC_STOP_FOLD && WIN_CHECK_DEFER_ANY && PLAIN_LAZY_ON;
pub const LYC_LAZY_HOLD: i32 = -1i32; // no span ends there: every dot is past it

impl Gb {
    #[inline(never)]
    pub fn lyc_stop_release(&mut self) {
        if LYC_STOP_FOLDED && self.lyc_stop_lent {
            self.lyc_stop_lent = false;
            self.ppu.win_check_dot = self.lyc_stop_saved;
            if self.ppu.lazy_end == LYC_LAZY_HOLD {
                self.ppu.lazy_end = 0;
            }
        }
    }

    #[inline(never)]
    pub fn lyc_stop_arm(&mut self) {
        if self.lyc_land_left < 0 {
            return;
        }
        if !self.ppu.lcd_enabled() {
            self.lyc_sample_land();
            self.lyc_bridge = false;
            return;
        }
        if LYC_STOP_FOLDED {
            if self.ppu.lazy_end != 0 && self.ppu.lazy_end != LYC_LAZY_HOLD {
                self.fifo_lazy_sync();
            }
            if !self.lyc_stop_lent {
                self.lyc_stop_lent = true;
                self.lyc_stop_saved = self.ppu.win_check_dot;
            }
            self.ppu.win_check_dot = self.ppu.cycle_counter;
            self.ppu.lazy_end = LYC_LAZY_HOLD;
        }
    }

    #[inline(never)]
    pub fn fifo_tick_lyc_land(&mut self, cycles: isize) {
        self.lyc_stop_release();
        let mut left = cycles;
        while left > 0 && self.lyc_land_left >= 0 {
            let n = self.lyc_land_left;
            self.lyc_land_left = -1;
            if n == 0 {
                self.lyc_sample_land();
            }
            self.fifo_tick_slow(1);
            left -= 1;
            if n == 0 {
                self.lyc_sample_settle();
            } else {
                self.lyc_land_left = n - 1;
            }
        }
        if left > 0 {
            self.fifo_tick_slow(left);
        }
        self.lyc_stop_arm();
    }

    pub fn fifo_tick_slow(&mut self, cycles: isize) {
        if CGB_LYC_CMP_LATCH && !LYC_STOP_FOLDED && self.lyc_land_left >= 0 {
            self.fifo_tick_lyc_land(cycles);
            return;
        }
        self.wl_mark = self.scheduler.cycles;
        if PLAIN_LAZY_ON && self.ppu.lazy_end != 0 {
            if CGB_LYC_CMP_LATCH && LYC_STOP_FOLDED {
                // Not a deferred span: an LYC write in flight.
                if self.ppu.lazy_end == LYC_LAZY_HOLD {
                    self.fifo_tick_lyc_land(cycles);
                    return;
                }
            }
            self.fifo_lazy_sync();
        }
        if self.ppu.lcd_enabled() {
            let mut remaining = cycles;
            // Nim declares `lead` only under this `when`; every reader is
            // compiled under a condition that implies it.
            let lead: i32 = if STAT_IRQ_SPLIT && (STAT_M0_LEAD_DOMAIN || M0_LOOKAHEAD_REACHABLE) {
                self.stat_irq_lead()
            } else {
                0i32
            };
            while remaining > 0 {
                // Modes 0, 1 and 2 have no per-dot work: jump to the next dot that does.
                let m = self.ppu.mode_flag();
                if m != 3 {
                    let target = self.fifo_skip_target(m);
                    if self.ppu.cycle_counter < target && (m != 1 || self.ppu.cycle_counter > LYC_RELATCH_DOT) {
                        let skip = min(remaining, (target - self.ppu.cycle_counter) as isize);
                        self.ppu.cycle_counter += skip as i32;
                        remaining -= skip;
                        continue;
                    }
                } else if !self.ppu.fetcher_retired() {
                    // Mode 3 is the only mode with per-dot work. The fetcher never
                    // runs into H-Blank (mealybug m3_scx_low_3_bits catches it
                    // re-reading SCX there).
                    if M3_PIPE_LEAD_ANY {
                        // The head delay, spent in one step. The byte test is the
                        // ~0.19% floor: a double-speed lead of 2 always leaves a dot
                        // for the next tick.
                        if self.ppu.m3_delay != 0 {
                            let skip = min(remaining, self.ppu.m3_delay as isize);
                            self.ppu.m3_delay -= skip as u8;
                            self.ppu.cycle_counter += skip as i32;
                            remaining -= skip;
                        }
                    }
                    // Nim declares these only under the `when`; only read under it.
                    let (px_lead, m0_hook_lx): (i32, i32) = if STAT_IRQ_SPLIT && M0_LOOKAHEAD_REACHABLE {
                        let px_lead = self.ppu.m0_source_lead(lead) - self.ppu.m3_hold as i32;
                        let m0_hook_lx = if px_lead > 0 { self.ppu.m3_retire_lx() - px_lead } else { i32::MAX };
                        (px_lead, m0_hook_lx)
                    } else {
                        (0i32, i32::MAX)
                    };
                    if PLAIN_SPAN_ON && remaining > 0 && self.fifo_plain_ok(remaining) {
                        if PLAIN_LAZY_ON {
                            let h = self.ppu.fifo_plain_horizon();
                            if h >= remaining as i32 + PLAIN_LAZY_MIN {
                                self.fifo_lazy_enter(remaining, h);
                            } else {
                                self.fifo_plain_span(remaining, true);
                            }
                        } else {
                            self.fifo_plain_span(remaining, true);
                        }
                        remaining = 0;
                        continue;
                    }
                    while remaining > 0 {
                        // fetcher_retired, opened up (fifo_tail_m0_request).
                        if M3_PIPE_LEAD_ANY && M0_REQ_LAST_PX != 0 && STAT_IRQ_SPLIT {
                            if self.ppu.lx >= self.ppu.m3_retire_lx() {
                                if self.ppu.lx >= GB_WIDTH as i32 || !self.ppu.fetch_work_pending(false) {
                                    break;
                                }
                                if self.ppu.irq_mode == 3u8 {
                                    self.fifo_tail_m0_request();
                                }
                            }
                        } else {
                            if self.ppu.fetcher_retired() {
                                break;
                            }
                        }
                        if STAT_IRQ_SPLIT
                            && M0_LOOKAHEAD_REACHABLE
                            && self.ppu.lx >= m0_hook_lx
                            && self.ppu.irq_mode == 3
                            && self.ppu.fifo_irq_m0_ready(px_lead)
                        {
                            self.ppu_set_irq_mode(0u8);
                        }
                        if WIN_CHECK_DEFER_ANY && self.ppu.cycle_counter == self.ppu.win_check_dot {
                            self.win_check_due();
                        }
                        self.fifo_pipeline_dot();
                        self.ppu.cycle_counter += 1;
                        remaining -= 1;
                    }
                    continue;
                }
                remaining -= 1;
                if WIN_CHECK_DEFER_ANY && self.ppu.cycle_counter == self.ppu.win_check_dot {
                    self.win_check_due();
                }
                match m {
                    2 => {
                        // OAM search
                        let m3_dot = self.m3_start_dot();
                        if STAT_IRQ_SPLIT {
                            // Mode 2 ends for the interrupt line a lead before the mode bits.
                            if STAT_M0_LEAD_DOMAIN && self.ppu.cycle_counter == m3_dot - lead {
                                self.ppu_set_irq_mode(3u8);
                            }
                        }
                        if self.ppu.cycle_counter == m3_dot {
                            self.set_mode_flag(3u8);
                            // WX < 7 puts the window's first pixel left of the
                            // screen, where the equality cannot reach it: the line
                            // starts as a window line with the window's own fine
                            // scroll and no restart (gambatte m2int_wx00_m3stat).
                            if WIN_LINE_START_LATCH != 0 {
                                self.ppu.fifo_reset_bg(false);
                            } else {
                                let fw = self.ppu.window_enabled()
                                    && self.ppu.wx < WIN_LINE_START_WX as u8
                                    && self.ppu.window_trigger;
                                self.ppu.fifo_reset_bg(fw);
                            }
                            self.ppu.fifo_reset_sprite();
                            if CGB_WE_ENABLE_FETCH_LATE != 0 {
                                self.we_on_dot = i32::MIN;
                            }
                            self.we_off_dot = i32::MIN;
                            self.wd_ds_push = false;
                            if M0_REQ_LAST_PX != 0 {
                                self.m0_tail_dot = -1i32;
                            }
                            if CGB_WIN_TAIL_LAST != 0 {
                                self.ppu.obj_last_px = false;
                            }
                            if WIN_TAIL_FLAG_LEAD != 0 {
                                self.ppu.win_tail_end = 0;
                            }
                            if OBJ_ABORT != 0 && OBJ_ABORT_LATE {
                                self.ppu.obj_abort_last = OBJ_ABORT_LAST_OFF;
                            }
                            self.ppu.lx = 0;
                            if MIXER_DOT_LAG != 0 {
                                self.ppu.tail_dot0 = TAIL_DOT0_OFF;
                                self.ppu.mix_run = 0;
                            }
                            if M3_PIPE_LEAD_ANY {
                                // Per line: the M-cycle half is 4 dots at normal speed, 2 in double.
                                self.ppu.m3_lead = (M3_PIPE_MCYCLES * (4isize >> self.memory.current_speed)
                                    + M3_PIPE_DELAY
                                    + M3_END_EARLY) as i32;
                                // M3_END_EARLY's share is not paid back at the head.
                                self.ppu.m3_delay = (self.ppu.m3_lead as isize - M3_END_EARLY) as u8;
                                self.ppu.m3_hold = 0;
                            }
                            self.ppu.smooth_scroll_sampled = false;
                            if STAT_M0_TAIL_ANY && STAT_M0_FIELD_TAIL_ABSORB {
                                self.ppu.obj_dots_line = 0i32;
                            }
                            if SCX_FINE_LATCH_LIVE {
                                self.ppu.scx_latch_until = -1i32;
                            }
                            self.ppu.dropped_first_fetch = false;
                            // Finish the line's OAM scan.
                            if OAM_SCAN_DMA_LOCK != 0 {
                                if self.ppu.scan_line == self.ppu.ly as i32 || self.memory.dma_busy {
                                    let blocked = if self.memory.dma_busy { ScanBus::Dma } else { ScanBus::Scan };
                                    self.oam_scan_advance(OAM_SCAN_DOTS, blocked);
                                    // The line's scan is complete; its progress must not
                                    // outlive it: the same LY a frame later would match
                                    // `scan_line`, skip its own scan and keep this line's
                                    // objects.
                                    self.ppu.scan_line = -1;
                                } else {
                                    self.fifo_get_sprites();
                                    if OAM_SCAN_DMA_HOLD != 0 {
                                        // What the burst read last (not on the LCD-on line).
                                        if !self.ppu.first_line {
                                            self.ppu.scan_latch_burst();
                                        }
                                    }
                                }
                            } else {
                                self.fifo_get_sprites();
                            }
                            if LCD_ON_LINE_NO_SCAN != 0 {
                                // The line the LCD comes on with has no OAM scan.
                                if self.ppu.first_line {
                                    self.ppu.sprites.clear();
                                }
                            }
                            if LY0_PIPE_ANY {
                                // The pipeline advance, both halves paid here.
                                let base: isize = M3_PIPE_AHEAD
                                    + (if CGB_PIPE_MCYCLES != 0 {
                                        if self.ppu.cgb { CGB_PIPE_MCYCLES } else { 0 }
                                    } else {
                                        0
                                    });
                                // LY0_PIPE_MCYCLES is a DIFFERENCE: line 0 takes the max.
                                // The sum fails CGB mealybug tests on line 0; mealybug's
                                // own line_0_fix compensates a difference.
                                let mc: isize = if self.ppu.ly == 0 && !self.ppu.first_line {
                                    max(base, LY0_PIPE_MCYCLES)
                                } else {
                                    base
                                };
                                if mc != 0 {
                                    let adv: isize = mc * (4isize >> self.memory.current_speed);
                                    let head = self.ppu.m3_delay as isize;
                                    self.ppu.m3_delay = max(0, head - adv) as u8;
                                    self.ppu.m3_hold = if M3_AHEAD_HOLD { adv as u8 } else { 0u8 };
                                    for _ in 0..(adv - min(head, adv)) {
                                        self.fifo_pipeline_dot();
                                    }
                                }
                            }
                        }
                    }
                    3 => {
                        // Drawing. Mode 3 ends the dot after the fetcher retires.
                        if self.ppu.fetcher_retired() {
                            if MIXER_TAIL_HBLANK != 0 {
                                // `lx < GB_WIDTH` guards line 0's revisit of the retire dot.
                                if self.ppu.lx < GB_WIDTH as i32 {
                                    self.ppu.mixer_note_stop();
                                }
                            }
                            if M3_PIPE_LEAD_ANY {
                                // The tail, burst on this dot: every VRAM read is done,
                                // so nothing the CPU does in H-Blank reaches these
                                // pixels (mealybug m3_scx_low_3_bits rewrites SCX on
                                // exactly that dot).
                                self.fifo_burst_tail();
                            }
                            if DMG_WIN_LAST_PX_CARRY != 0 {
                                // A WX = 166 match survives into the next line on a DMG:
                                // "the window has started" clears at the line's end, the
                                // dot that match fires on (gambatte
                                // window/on_screen/wxA6_wy*). LCDC.5 is not tested:
                                // wxA6_weoff_at_xposA6 clears it at x = 96 and still
                                // carries.
                                if !self.ppu.cgb && self.ppu.wx as usize == GB_WIDTH + 6 && self.ppu.window_trigger {
                                    self.ppu.win_carry = true;
                                }
                            }
                            // The flag waits out the pipeline's advance.
                            if LY0_PIPE_ANY && self.ppu.m3_hold != 0 {
                                // The dot with m3_hold == lead is `lead` dots before the
                                // flag, moving nothing else (not the double-speed mode 3
                                // end gambatte sprites/*_m3stat_ds_1 read).
                                if STAT_IRQ_SPLIT && self.ppu.irq_mode == 3 {
                                    let l = self.stat_irq_lead();
                                    if (self.ppu.m3_hold as i32) <= self.ppu.m0_source_lead(l) {
                                        self.ppu_set_irq_mode(0u8);
                                    }
                                }
                                self.ppu.m3_hold -= 1;
                                self.ppu.cycle_counter += 1;
                                continue;
                            }
                            self.set_mode_flag(0u8);
                        } else {
                            if M3_PIPE_LEAD_ANY {
                                if self.ppu.m3_delay != 0 {
                                    self.ppu.m3_delay -= 1;
                                } else {
                                    self.fifo_pipeline_dot();
                                }
                            } else {
                                self.fifo_pipeline_dot();
                            }
                        }
                    }
                    0 => {
                        // H-Blank. The line-144 mode 2 STAT source one M-cycle early.
                        // Gating the line-end events behind one `>= line_end - 4`
                        // compare costs +2.2% on cgb-acid-hell, nothing for the DMG.
                        if self.ppu.cycle_counter == self.m2_144_early_dot()
                            && self.ppu.ly == 143
                            && self.m2_144_early_active()
                        {
                            self.ppu_handle_stat_interrupt();
                        }
                        if STAT_LYC_LY_LEAD_ANY {
                            // The LYC comparator's LY steps ahead of the readable one.
                            let ld = self.lyc_lead_dots();
                            if ld != 0 && self.ppu.cycle_counter == self.ppu.gb_line_end() - ld {
                                self.fifo_lyc_ly_lead();
                            }
                        }
                        // The next line's OAM source comes up in this line's last M-cycle.
                        if STAT_M2_EARLY && self.m2_lead_active() && self.ppu.cycle_counter == self.m2_early_dot() {
                            self.fifo_m2_early_edge();
                        }
                        if STAT_IRQ_SPLIT
                            && STAT_M0_LEAD_DOMAIN
                            && self.ppu.cycle_counter == self.ppu.gb_line_end() - lead
                        {
                            self.fifo_irq_line_advance();
                        }
                        if self.ppu.cycle_counter == self.ppu.gb_line_end() {
                            if WIN_CHECK_DEFER_ANY {
                                let cc = self.ppu.cycle_counter;
                                self.ppu.win_check_rebase(cc);
                            }
                            if CGB_M0_FALL_DS_FIRST {
                                // Double speed: mode-0 falls, then a STAT write's enables
                                // land, then the comparator lets go.
                                if self.memory.deferred_reg == 0xFF41u16
                                    && self.cgb_enabled
                                    && self.memory.current_speed != 0u8
                                    && self.ppu.ly != 143u8
                                {
                                    self.stat_hold = STAT_M0_GONE | STAT_LAND_AFTER;
                                    self.ppu_handle_stat_interrupt();
                                    self.stat_hold = STAT_M0_GONE;
                                    self.ppu_handle_stat_interrupt();
                                    self.stat_hold = 0;
                                }
                            }
                            self.ppu.stat_chg_dot -= self.ppu.cycle_counter;
                            if LCD_ON_TRIM_ANY && self.ppu.lcdon_lines > 0 {
                                self.ppu.lcdon_lines -= 1;
                            }
                            self.ppu.cycle_counter = 0;
                            self.ppu.ly += 1;
                            // Catch-up for the unsplit build.
                            if STAT_IRQ_SPLIT {
                                self.ppu.irq_ly = self.ppu.ly;
                            }
                            self.ppu.read_mode |= LY_JUST_CHANGED;
                            if self.ppu.ly as usize == GB_HEIGHT {
                                if LY_BLIND_SCOPE >= 2 {
                                    self.ly_advance_vblank_entry();
                                } else {
                                    self.set_mode_flag(1u8);
                                }
                                if STAT_M1_LEAD != 0 {
                                    self.m1_early = false;
                                }
                                if VBLANK_IRQ_LEAD != 0 {
                                    if !self.vbl_early {
                                        self.interrupts.vblank_interrupt = true;
                                    }
                                    self.vbl_early = false;
                                } else {
                                    self.interrupts.vblank_interrupt = true;
                                }
                                self.ppu.frame = true;
                                #[cfg(feature = "gb_dot_counter")]
                                GB_FRAME_NORMAL.set(GB_FRAME_NORMAL.get() + 1);
                                self.ppu.dots_since_frame = 0;
                                self.ppu.current_window_line = -1;
                                self.ppu.panel_blank = false;
                                if self.ppu.lcd_on_first_frame {
                                    // Drawn but not displayed (GbPpu.lcd_on_first_frame).
                                    self.ppu.lcd_on_first_frame = false;
                                    self.ppu_blank_frame();
                                }
                            } else {
                                if LY_BLIND_SCOPE >= 0 {
                                    self.ly_advance_line();
                                } else {
                                    self.set_mode_flag(2u8);
                                }
                            }
                            // A carried match is this boundary's alone (lyc_sample_land).
                            if CGB_LYC_CMP_LATCH {
                                self.lyc_bridge = false;
                            }
                        }
                    }
                    1 => {
                        // V-Blank. The line-144 OAM pulse's falling edge (M2_144_PULSE).
                        if M2_144_PULSE && self.ppu.ly == 144u8 && self.ppu.cycle_counter == self.m2_144_fall_dot() {
                            self.ppu_handle_stat_interrupt();
                        }
                        if STAT_LYC_LY_LEAD_ANY {
                            let ld = self.lyc_lead_dots();
                            if ld != 0
                                && self.ppu.ly != 0u8
                                && self.ppu.ly != 153u8
                                && self.ppu.cycle_counter == 456 - ld
                            {
                                self.fifo_lyc_ly_lead();
                            }
                        }
                        // Line 0's pulse does not lead unless STAT_M2_EARLY_LY0 is on.
                        if STAT_M2_LY0_LEAD != 0 {
                            // A STAT write in flight that clears the enable is the
                            // enable this rise sees.
                            if self.ppu.ly == 0u8
                                && self.lyc_lead_dots() != 0
                                && self.ppu.cycle_counter == 456 - self.lyc_lead_dots()
                            {
                                self.m2_ly0_up = true;
                                if !(self.memory.deferred_reg == 0xFF41u16
                                    && (self.memory.deferred_val & 0x20u8) == 0u8)
                                {
                                    self.ppu_handle_stat_interrupt();
                                }
                            }
                        } else if STAT_M2_EARLY
                            && self.m2_lead_active()
                            && self.ppu.cycle_counter == self.m2_early_dot()
                        {
                            self.fifo_m2_early_edge();
                        }
                        if STAT_IRQ_SPLIT && STAT_M0_LEAD_DOMAIN && self.ppu.cycle_counter == 456 - lead {
                            self.fifo_irq_line_advance();
                        }
                        if self.ppu.cycle_counter == 456 {
                            self.ppu.cycle_counter = 0;
                            if WIN_CHECK_DEFER_ANY {
                                self.ppu.win_check_rebase(456i32);
                            }
                            self.ppu.stat_chg_dot -= 456;
                            // Line 153's advance to 0 already ran in fifo_line153_edge.
                            if self.ppu.ly == 0 {
                                if STAT_IRQ_SPLIT {
                                    self.ppu.irq_ly = self.ppu.ly;
                                }
                                // With the pulse already up the mode-1 -> 2 hand-over is not a dip.
                                if STAT_M2_LY0_LEAD != 0 {
                                    if self.lyc_lead_dots() == 0 {
                                        self.ppu_handle_stat_interrupt();
                                    }
                                } else {
                                    self.ppu_handle_stat_interrupt();
                                }
                                if CGB_M1_FALL_FIRST {
                                    // The mode-1 source falls ahead of a STAT write's
                                    // enables landing on this dot.
                                    if self.cgb_enabled && self.memory.current_speed == 0u8 {
                                        self.stat_hold = STAT_LAND_AFTER;
                                    }
                                }
                                self.set_mode_flag(2u8);
                                if CGB_M1_FALL_FIRST {
                                    self.stat_hold = 0;
                                }
                                if STAT_M2_LY0_LEAD != 0 {
                                    self.m2_ly0_up = false;
                                }
                            } else {
                                self.ppu.ly += 1;
                                self.ppu.read_mode |= LY_JUST_CHANGED;
                                if STAT_IRQ_SPLIT {
                                    self.ppu.irq_ly = self.ppu.ly;
                                }
                                if LY_BLIND_SCOPE >= 1 {
                                    self.ly_advance_vblank();
                                } else {
                                    self.ppu_handle_stat_interrupt();
                                }
                            }
                            if CGB_LYC_CMP_LATCH {
                                self.lyc_bridge = false;
                            }
                        }
                        if STAT_IRQ_SPLIT {
                            // The LYC=0 source sees the snapback a lead ahead of the readable LY
                            // (gambatte lyc0int_* / lyc153int_*); not re-derived against the
                            // settling window.
                            if STAT_M0_LEAD_DOMAIN
                                && self.ppu.ly == 153
                                && self.ppu.irq_ly == 153
                                && self.ppu.cycle_counter >= LY153_SNAP_DOT - lead
                            {
                                self.ppu.irq_ly = 0;
                                self.ppu_handle_stat_interrupt();
                            }
                        }
                        // Snapback and re-latch: fifo_line153_edge.
                        if self.ppu.cycle_counter >= LY153_SNAP_DOT && self.ppu.cycle_counter <= LYC_RELATCH_DOT {
                            self.fifo_line153_edge();
                        }
                    }
                    _ => {}
                }
                self.ppu.cycle_counter += 1;
            }
        } else {
            self.ppu.cycle_counter = 0;
            if WIN_CHECK_DEFER_ANY {
                self.ppu.win_check_clear();
            }
            self.set_mode_flag(0u8);
            self.ppu.ly = 0;
            if STAT_IRQ_SPLIT {
                self.ppu.irq_ly = 0;
            }
            self.ppu.stat_chg_dot = STAT_NO_HOLD;
            self.lcd_off_frame();
            // Settled: only running, with the HBlank DMA edge detector at 0.
            let mem = &self.memory;
            let off_wc: isize = if mem.write_deferred
                || (if CGB_WRITE_LATENCY_ANY { mem.pipe_reg != 0 } else { false })
                || self.cpu.halted
                || self.ppu.hdma_bytes_held
                || self.ppu.hdma_seen_mode != 0u8
            {
                -1
            } else {
                mem.write_count
            };
            self.ppu.off_wc = off_wc;
        }
    }

    /// Nim template: the fast paths' own question about a CGB LYC write in flight.
    #[inline(always)]
    pub fn lyc_none_in_flight(&mut self) -> bool {
        if CGB_LYC_CMP_LATCH { if LYC_STOP_FOLDED { true } else { self.lyc_land_left < 0 } } else { true }
    }

    #[inline]
    pub fn fifo_tick(&mut self, dots: isize) {
        // The mode a CPU read in this M-cycle observes (GbPpu.read_mode).
        let m = self.ppu.lcd_status & 3u8;
        self.ppu.read_mode = m;
        // The panel's refresh clock runs whether or not the PPU drives it.
        self.ppu.dots_since_frame += dots as i32;
        #[cfg(feature = "gb_dot_counter")]
        GB_TOTAL_DOTS.set(GB_TOTAL_DOTS.get() + dots as u64);
        // Lazy idle span: the first iteration of fifo_tick_slow's skip, hoisted.
        if m != 3 && (self.ppu.lcd_control & 0x80u8) != 0 {
            let target = self.fifo_skip_target(m);
            let next = self.ppu.cycle_counter + dots as i32;
            // `<=`: landing exactly on the target leaves the transition for the
            // next entry, as the loop does.
            if next <= target && (m != 1 || self.ppu.cycle_counter > LYC_RELATCH_DOT) && self.lyc_none_in_flight() {
                self.ppu.cycle_counter = next;
                return;
            }
        } else if (self.ppu.lcd_control & 0x80u8) == 0 {
            // Switched off and settled: nothing to redo until a write or the blank frame.
            if self.ppu.off_wc == self.memory.write_count
                && !self.ppu.hdma_bytes_held
                && (self.ppu.dots_since_frame as isize) < DOTS_PER_FRAME
            {
                return;
            }
        } else if PLAIN_LAZY_ON {
            // A deferred mode 3 costs one compare a tick, as an idle span does.
            let next = self.ppu.cycle_counter + dots as i32;
            if next <= self.ppu.lazy_end && self.lyc_none_in_flight() {
                self.ppu.cycle_counter = next;
                return;
            }
        }
        self.fifo_tick_slow(dots);
    }
}
