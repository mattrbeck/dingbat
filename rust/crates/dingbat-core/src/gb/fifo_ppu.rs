//! Port of `src/dingbat/gb/fifo_ppu.nim`, lines 1..1759 (up to
//! `fifo_obj_size_write`, which starts fifo_ppu_b.rs): the dot-accurate
//! pixel-FIFO renderer.

use super::*;

pub const WIN_LX_OFF: i32 = WIN_LX_OFF_V;

pub const TAIL_DOT0_OFF: i32 = -(1i32 << 20);

// Holds the mode 3 -> 0 flag for the pipeline's advance so it lands on the dot
// it would with none. Off, the flag moves with the pixels and mode 3 shortens:
// fails gambatte sprites, window and speedchange.
knob!(M3_AHEAD_HOLD: bool = true);

// M-cycles the whole mode 2/3/0 grid (flags, STAT sources, scan, pipeline)
// runs ahead of LY, mode 3's length untouched. 1 fails gambatte sprites, window
// and vram_m3, which pin both flag edges to the dot.
knob!(M3_GRID_EARLY: isize = 0);

// M-cycles the mode 3 pipeline runs ahead of machine time, every device. Pinned
// with STAT_M2_LEAD (ppu.rs) by the gambatte scy, bgtiledata, bgtilemap and
// scx_during_m3 families (see LY0_PIPE_ANY).
knob!(M3_PIPE_AHEAD: isize = 1);

// 0: the advance is device-independent. The apparent DMG/CGB split is the DMG's
// mode-2 STAT source (STAT_M2_LEAD) and snapback halt wake
// (LYC_SETTLE_HALT_SKIP).
knob!(CGB_PIPE_MCYCLES: isize = 0);

impl GbFifoPpu {
    #[inline]
    pub fn mixer_note_stop(&mut self) {
        if MIXER_DOT_LAG != 0 {
            self.tail_dot0 = self.cycle_counter - self.lx;
            self.mix_run = self.lx;
        }
    }
}

impl Gb {
    #[allow(clippy::field_reassign_with_default)] // the reset state, field by field over the zero state
    pub fn new_gb_fifo_ppu(&mut self) -> GbFifoPpu {
        let base = new_ppu_base(self.cgb_enabled);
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
        result.cgb = self.cgb_enabled;
        if STAT_IRQ_SPLIT {
            result.irq_mode = base.irq_mode;
            result.irq_ly = base.irq_ly;
        }
        result
    }
}

impl GbFifoPpu {
    pub fn fifo_arm_window(&mut self) {
        if WIN_EN_REVOKE_ANY
            && self.win_defer > 0u8
            && !self.win_revoking
            && !self.window_enabled()
            && self.fetching_window
            && self.fetcher_x == 0
        {
            self.win_revoking = true;
            self.win_defer = CGB_WIN_REVOKE_LAG as u8;
        }
        if DMG_WIN_LAST_PX_CARRY != 0 && !self.cgb && !self.window_enabled() {
            self.win_carry_gap = true;
        }
        if WIN_EN_HOLD > 0 && self.win_hold > 0u8 {
            return;
        }
        self.win_lx = if self.fetching_window {
            if self.window_enabled() { (self.wx as i32) - 8 } else { WIN_LX_OFF }
        } else if !self.window_enabled() && WIN_EN_HOLD == 0 {
            WIN_LX_OFF
        } else if self.window_trigger {
            // The comparator sits one slot left of the shifter's first pixel: with
            // SCX & 7 = 0, WX = 6 (target -1) fires though `lx` never takes -1
            // (mealybug m3_wx_6_change: WX - 7 = -2 gives no window, -1 a
            // whole-line one). A `>=` in the dot loop instead costs +1.7% of
            // retired instructions and also fires at WX = 4 and 5, which that ROM
            // fails. No ROM measures the re-trigger branch.
            let target = (self.wx as i32) - 7;
            let first = -((7 & (self.scx as isize)) as i32);
            if WIN_START_PRE_PIXEL != 0 { if target == first - 1 { first } else { target } } else { target }
        } else {
            WIN_LX_OFF
        };
    }

    pub fn reset_render_scratch(&mut self) {
        self.fifo.fifo_clear();
        self.fifo_sprite.fifo_clear();
        self.fetch_counter = 0;
        self.fetcher_x = 0;
        if WIN_FINE_PAD != 0 {
            self.win_pad = 0i32;
        }
        self.lazy_end = 0;
        self.off_wc = -1;
        self.scx_fine = 0;
        if SCX_FINE_LATCH_LIVE {
            self.scx_latch_until = -1i32;
            self.scx_live_fine = 0i32;
        }
        if SCX_STORE_STALL_DOTS != 0 {
            self.scx_stall = 0i32;
        }
        self.fifo_arm_scx();
        self.lx = 0;
        self.smooth_scroll_sampled = false;
        self.dropped_first_fetch = false;
        self.head_cycle = false;
        self.fetching_window = false;
        self.fetching_sprite = false;
        if DMG_WIN_LAST_PX_CARRY != 0 {
            self.win_carry = false;
            self.win_carry_gap = false;
        }
        self.win_lx = WIN_LX_OFF;
        self.win_hold = 0u8;
        if WIN_EN_REVOKE_ANY {
            self.win_defer = 0u8;
            self.win_revoking = false;
        }
        self.obj_penalty = 0;
        self.obj_tile_fx = -1;
        self.obj_fix_from = OBJ_FIX_OFF;
        self.obj_hi_dot = OBJ_HI_DOT_OFF;
        self.vdma_tail_busy = 0u32;
        self.vdma_lost_dot = -1;
        self.obj_abort_last = OBJ_ABORT_LAST_OFF;
        self.lcdc2_flip[0] = NO_LCDC2_FLIP;
        self.lcdc2_flip[1] = NO_LCDC2_FLIP;
        self.tdsel_dot = NO_TDSEL_CHANGE;
        self.tdsel_addr = TDSEL_ADDR_OFF;
        self.map_dot = NO_MAP_CHANGE;
        self.m3_delay = 0u8;
        self.tile_num = 0;
        self.tile_attrs = 0;
        self.tile_data_low = 0;
        self.tile_data_high = 0;
        self.mix = [GbMixHold::default(); MIX_HOLD as usize];
        self.tail_dot0 = TAIL_DOT0_OFF;
        self.sprites = Vec::new();
        self.scan_next = 0;
        self.scan_line = -1;
    }
}

// An OAM DMA owns the OAM bus for its whole transfer and the mode-2 scan (one
// entry per two dots) loads nothing off it meanwhile; 0 ignores the transfer.
// The transfer moves an entry per 16 dots (8 double speed) against the scan's
// per 2, so no constant start latency (CGB_OAM_DMA_START_T) fits. Pinned by
// gambatte oamdma/late_sp*{x,y}: object N's dot is 2N.
knob!(OAM_SCAN_DMA_LOCK: isize = 1);

// The scan compares each object's Y against LCDC.2 in its own slot (object N on
// dot 2N): gambatte sprites/late_sizechange* put the DMG sample dot in
// {2N - 1, 2N}. On CGB see CGB_OBJ_SCAN_LEAD (obj_scan_on_line).
pub const OAM_SCAN_DOTS: i32 = 80i32;
// -1 is the other cell gambatte sprites/late_sizechange* and oamdma/late_sp*
// cannot separate from 0.
knob!(OBJ_SCAN_DOT_ADJ: i32 = 0);

// An entry whose slot falls in an OAM DMA compares what the scan's Y/X latches
// last loaded (1) or is dropped (0). The latches load an entry's Y and X in its
// slot until the line has ten objects; an object's mode-3 fetch then puts its
// tile byte in the Y latch. A transfer taking the bus after k entries gives k
// objects on their own tiles (11 dots each) plus 10 - k copies at the last X
// (6 each). Derived from DocBoy dmg/ppu
// `oam_scan_blocked_by_dma_nops{100..107,115..122}` and gambatte
// oamdma/late_sp39y_2; 0 also fails strikethrough and mooneye
// madness/mgb_oam_dma_halt_sprites. Tile byte, X latch untouched and the stop at
// ten are unpinned. docs/dev/gb-derivations.md §6, "The mode-2 scan under an
// OAM DMA compares what its latches last held".
knob!(OAM_SCAN_DMA_HOLD: isize = 1);

// Dots the OAM DMA's take/give edge sits earlier against the scan at double
// speed. 1..2 pass gambatte oamdma/late_sp*_ds_{1,2} [cgb] (slots on even dots,
// these edges on odd); DocBoy's DMG tests accept only -1..0 at single speed.
knob!(OAM_SCAN_DMA_EDGE_DS: isize = 1);
// Dots the LCD-on line's fine-scroll discard keeps taking an SCX store past its
// own length, DMG / CGB: each a strict optimum on gambatte
// enable_display/ly0_late_scx7_m3stat_* (docs/dev/gb-derivations.md §4, "The
// LCD-on line takes an SCX store for longer").
knob!(SCX_LATCH_LCDON_EXTRA: isize = 1);
knob!(SCX_LATCH_LCDON_EXTRA_CGB: isize = 2);
// CGB: an object at OAM X = 167 waits for a window start on that pixel (WX = 166)
// as on every other column (1), or is fetched in front of it as on the DMG (0).
// docs/dev/gb-derivations.md, "The last pixel: object against window on a CGB".
knob!(CGB_OBJ_LAST_PX_YIELDS: isize = 1);

// A CGB's fetcher still stops for objects with LCDC.1 clear, which only keeps
// their pixels out of the mixer (sprite_wins); the DMG's stops fetching. Pinned
// by gambatte sprites/late_disable_ds_* and oamdma/late_sp*_ds [cgb].
// docs/dev/gb-derivations.md §3, "A CGB fetches objects with LCDC.1 clear".
knob!(CGB_OBJ_FETCH_OFF: isize = 1);

// The line the LCD is switched on with has no mode 2 (STAT reads mode 0 until
// mode 3) and no OAM scan: no objects. Pinned by DocBoy
// `turn_on_ly0_sprites_round*` and gambatte enable_display_ly0_sprites_*;
// docs/dev/gb-derivations.md §3, "The line the LCD is switched on with has no
// objects".
knob!(LCD_ON_LINE_NO_SCAN: isize = 1);

impl GbFifoPpu {
    /// Nim template `obj_fetch_on`.
    #[inline(always)]
    pub fn obj_fetch_on(&self) -> bool {
        if CGB_OBJ_FETCH_OFF != 0 { self.sprite_enabled() || self.cgb } else { self.sprite_enabled() }
    }

    #[inline]
    pub fn obj_scan_height(&self, dot: i32) -> isize {
        let mut b = self.lcd_control & 0x04u8;
        if self.lcdc2_flip[0] > dot && self.lcdc2_flip[0] < OAM_SCAN_DOTS {
            b ^= 0x04u8;
            if self.lcdc2_flip[1] > dot && self.lcdc2_flip[1] < OAM_SCAN_DOTS {
                b ^= 0x04u8;
            }
        }
        if b != 0 { 16 } else { 8 }
    }
}

impl Gb {
    #[inline]
    pub fn obj_scan_on_line(&mut self, s: GbSprite, d: i32) -> bool {
        let mut result = sprite_on_line(s, self.ppu.ly, self.ppu.obj_scan_height(d));
        if CGB_OBJ_SCAN_LEAD != 0 && self.cgb_enabled {
            const L: i32 = CGB_OBJ_SCAN_LEAD as i32;
            if self.memory.current_speed == 0 {
                // The bit arrives L dots late and the comparator glitches between:
                // either height may keep the object.
                result = result || sprite_on_line(s, self.ppu.ly, self.ppu.obj_scan_height(d - L));
            } else {
                // A double-speed M-cycle spans the whole lag: no glitch, and the
                // bit arrives L dots early.
                result = sprite_on_line(s, self.ppu.ly, self.ppu.obj_scan_height(d + L));
            }
        }
        result
    }
}

impl GbFifoPpu {
    #[inline]
    pub fn fifo_scan_lcdc2_live(&self) -> bool {
        self.lcdc2_flip[0] >= 0i32 && self.lcdc2_flip[0] < OAM_SCAN_DOTS
    }
}

impl Gb {
    #[inline(never)]
    pub fn fifo_scan_sprites_lcdc2(&mut self) {
        let mut result = core::mem::take(&mut self.ppu.sprites);
        result.clear();
        let mut sprite_addr: usize = 0;
        while sprite_addr <= 0x9C {
            let s = GbSprite {
                y: self.ppu.sprite_table[sprite_addr],
                x: self.ppu.sprite_table[sprite_addr + 1],
                tile_num: self.ppu.sprite_table[sprite_addr + 2],
                attributes: self.ppu.sprite_table[sprite_addr + 3],
                oam_idx: sprite_addr as u8,
            };
            let d = ((sprite_addr >> 1) as i32) + OBJ_SCAN_DOT_ADJ;
            if self.obj_scan_on_line(s, d) {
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
        self.ppu.lcdc2_flip[0] = NO_LCDC2_FLIP;
        self.ppu.lcdc2_flip[1] = NO_LCDC2_FLIP;
        self.ppu.sprites = result;
    }

    /// The line's OAM scan, all at once, into `ppu.sprites` (its buffer reused).
    /// The CPU cannot write OAM in mode 2, so when each entry is read is
    /// unobservable. Routing this through oam_scan_advance costs +2.07% of
    /// retired instructions on dmg-acid2.
    pub fn fifo_get_sprites(&mut self) {
        if self.ppu.fifo_scan_lcdc2_live() {
            return self.fifo_scan_sprites_lcdc2();
        }
        self.ppu.lcdc2_flip[0] = NO_LCDC2_FLIP;
        self.ppu.lcdc2_flip[1] = NO_LCDC2_FLIP;
        let mut result = core::mem::take(&mut self.ppu.sprites);
        result.clear();
        let mut sprite_addr: usize = 0;
        while sprite_addr <= 0x9C {
            let s = GbSprite {
                y: self.ppu.sprite_table[sprite_addr],
                x: self.ppu.sprite_table[sprite_addr + 1],
                tile_num: self.ppu.sprite_table[sprite_addr + 2],
                attributes: self.ppu.sprite_table[sprite_addr + 3],
                oam_idx: sprite_addr as u8,
            };
            if sprite_on_line(s, self.ppu.ly, self.ppu.sprite_height()) {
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
        self.ppu.sprites = result;
    }
}

// An OAM DMA frozen by HALT (OAMDMA_HALT_PAUSE) stops mid-write with its
// address on OAM and WR asserted, so the bus is driven with one word: every
// entry the scan steps over latches it, and the mode-3 object fetch reads it.
// The word is the destination word wired-OR with the held byte, low two bits
// undriven: mooneye madness/mgb_oam_dma_halt_sprites' own rule
// (Y = (existing | incoming) & $FC, X = next_existing | incoming), its
// reference image pins the $FC mask. DMG family only: that ROM's header says the
// CGB answer is a checkerboard with no object.
knob!(OAMDMA_FREEZE_BUS: isize = 1);
// With no grace cycle the lead is 1 (mooneye-test-suite issue #1 puts the
// in-flight write at $FE02 where the HALT's fetch left the position at 1).
// -1 fails mgb_oam_dma_halt_sprites; 0 and 1 name the same word there.
knob!(OAMDMA_FREEZE_DEST_LEAD: isize = 1 - OAMDMA_HALT_GRACE);

impl Gb {
    #[inline]
    pub fn oam_dma_frozen(&mut self) -> bool {
        if OAMDMA_FREEZE_BUS == 0 {
            false
        } else {
            self.memory.dma_busy
                && self.cpu.halted
                && !matches!(self.boot_model, GbBootModel::Cgb0 | GbBootModel::CgbAbcde | GbBootModel::Agb)
        }
    }

    #[inline(never)]
    pub fn oam_dma_frozen_bus(&mut self) -> (u8, u8) {
        let mut dst = self.memory.dma_position + OAMDMA_FREEZE_DEST_LEAD;
        if dst > 0x9F {
            dst = 0x9F;
        }
        dst &= !1;
        let drv = if self.memory.dma_openbus {
            0xFFu8
        } else {
            // The source byte for the destination the write stands on, with the
            // unit's echo fold (mooneye oam_dma/sources-GS).
            let mut src = (self.memory.current_dma_source as isize) + dst;
            if src >= 0xE000 {
                src &= !0x2000;
            }
            self.read_byte(src as u16)
        };
        let w =
            ((self.ppu.sprite_table[(dst + 1) as usize] as u16) << 8) | (self.ppu.sprite_table[dst as usize] as u16);
        let v = (w | ((drv as u16) * 0x0101u16)) & 0xFFFCu16;
        ((v & 0xFFu16) as u8, (v >> 8) as u8)
    }
}

impl GbFifoPpu {
    #[inline]
    pub fn scan_latch_burst(&mut self) {
        let mut a: usize = 0x9C;
        if self.sprites.len() >= 10 {
            a = 0;
            for s in self.sprites.iter() {
                a = core::cmp::max(a, s.oam_idx as usize);
            }
        }
        self.scan_y_latch = self.sprite_table[a];
        self.scan_x_latch = self.sprite_table[a + 1];
    }
}

nim_enum! {
    pub enum ScanBus { Scan, Dma, Cpu }
}

impl Gb {
    /// Nim's default `blocked = ScanBus::Scan` is passed explicitly by every caller.
    pub fn oam_scan_advance(&mut self, upto: i32, blocked: ScanBus) {
        if self.ppu.scan_line != self.ppu.ly as i32 {
            self.ppu.sprites.clear();
            self.ppu.scan_next = 0;
            self.ppu.scan_line = self.ppu.ly as i32;
        }
        while self.ppu.scan_next < 40 && 2 * self.ppu.scan_next + OBJ_SCAN_DOT_ADJ < upto {
            let sprite_addr = (self.ppu.scan_next as usize) * 4;
            let dot = 2 * self.ppu.scan_next + OBJ_SCAN_DOT_ADJ;
            self.ppu.scan_next += 1;
            if blocked == ScanBus::Cpu {
                continue;
            }
            if blocked == ScanBus::Dma {
                if OAM_SCAN_DMA_HOLD == 0 {
                    continue;
                } else {
                    if self.oam_dma_frozen() {
                        let (y, x) = self.oam_dma_frozen_bus();
                        self.ppu.scan_y_latch = y;
                        self.ppu.scan_x_latch = x;
                    }
                }
            } else {
                self.ppu.scan_y_latch = self.ppu.sprite_table[sprite_addr];
                self.ppu.scan_x_latch = self.ppu.sprite_table[sprite_addr + 1];
            }
            let s = GbSprite {
                y: self.ppu.scan_y_latch,
                x: self.ppu.scan_x_latch,
                tile_num: self.ppu.sprite_table[sprite_addr + 2],
                attributes: self.ppu.sprite_table[sprite_addr + 3],
                oam_idx: sprite_addr as u8,
            };
            if self.obj_scan_on_line(s, dot) {
                let mut idx: usize = 0;
                while idx < self.ppu.sprites.len() && s.x >= self.ppu.sprites[idx].x {
                    idx += 1;
                }
                self.ppu.sprites.insert(idx, s);
                if self.ppu.sprites.len() >= 10 {
                    self.ppu.scan_next = 40;
                }
            }
        }
        if upto >= OAM_SCAN_DOTS {
            self.ppu.lcdc2_flip[0] = NO_LCDC2_FLIP;
            self.ppu.lcdc2_flip[1] = NO_LCDC2_FLIP;
        }
    }

    pub fn fifo_oam_lock_change(&mut self, taking: bool) {
        if self.ppu.mode_flag() == 2 {
            if OAM_SCAN_DMA_EDGE_DS != 0 {
                let upto = if self.memory.current_speed != 0u8 {
                    self.ppu.cycle_counter - (OAM_SCAN_DMA_EDGE_DS as i32)
                } else {
                    self.ppu.cycle_counter
                };
                self.oam_scan_advance(upto, if taking { ScanBus::Scan } else { ScanBus::Dma });
            } else {
                let upto = self.ppu.cycle_counter;
                self.oam_scan_advance(upto, if taking { ScanBus::Scan } else { ScanBus::Dma });
            }
        }
    }

    /// A CPU or IDU address on OAM for one mode-2 M-cycle: the scan reads
    /// nothing that M-cycle, and later entries see OAM as the corruption leaves
    /// it. Pinned by DocBoy dmg/ppu `oam_scan_blocked_by_{cpu,idu}_write_round2`.
    pub fn fifo_oam_bus_taken(&mut self) {
        if OAM_SCAN_DMA_LOCK != 0 && self.ppu.mode_flag() == 2 && !self.memory.dma_busy {
            let upto = self.ppu.cycle_counter;
            self.oam_scan_advance(upto, ScanBus::Scan);
            let upto = self.ppu.cycle_counter + 4i32;
            self.oam_scan_advance(upto, ScanBus::Cpu);
        }
    }
}

// Tiles the BG map column drops when a mid-line SCX write lowers SCX & 7 below
// the fine scroll the line latched. The fetcher is addressed by screen position
// plus the live SCX, `column = ((SCX + 8k - F) >> 3) & 31`, so the lowered low
// bits borrow one tile for the rest of the line while the emitted residue stays
// the old one. Pinned by gambatte scx_during_m3 (tools/gbscx reads it as a
// displacement ruler: always exactly 8). The window fetch has no SCX term.
// docs/dev/gb-derivations.md §4, "The map column's borrow is measured against
// the pixels the discard threw away".
knob!(SCX_FINE_BORROW: isize = 1);

// Pixels the DMG fetcher's position leads the CGB's by in the borrow compare:
// the DMG borrows on a drop of 2 but not 1, the CGB on either (gambatte
// scx{1,2}_scx{0,1}_during_m3_1).
knob!(SCX_FINE_BORROW_DMG_LEAD: isize = 1);

impl GbFifoPpu {
    /// SCX_FINE_LATCH_LIVE: a store to SCX joins the fine-scroll discard while
    /// it has pixels left, moving the line's fine scroll and length with it.
    /// The window is the discard's own length, not a fixed dot count (gambatte
    /// scx_during_m3's dot-89 store fails at F = 0 and is taken at F = 3 and 7;
    /// a capped `min(N, F)` fails). Widening it on line 0 of every frame, not
    /// just the LCD-on line, fails scx_during_m3.
    ///
    /// SCX_FINE_LATCH_WRAP: the discard is a three-bit slot counter compared
    /// against the live SCX & 7 every dot, so a store putting the target below
    /// the slot reached wraps for eight more dots. Pinned by gambatte
    /// scx_m3_extend (_ds pair: twelve stores, nine wraps). Open:
    /// scx_m3_extend_1 [dmg] wants its edge 3-6 dots later still.
    ///
    /// SCX_LIVE_BORROW_LATCHED: the borrow's reference (`scx_fine`) is apart
    /// from the running discard target (`scx_live_fine`). One shared field loses
    /// a wrap's eight pixels and the borrow never fires again on that line
    /// (gambatte scx_0360c0, scx_0761c0).
    pub fn fifo_arm_scx(&mut self) {
        if SCX_FINE_LATCH_LIVE && self.scx_latch_until >= 0i32 && self.cycle_counter <= self.scx_latch_until {
            let want: isize = ((self.scx & 7) as isize) - (if self.cgb { 0 } else { SCX_FINE_BORROW_DMG_LEAD });
            let mut extra = 0i32;
            if SCX_FINE_LATCH_WRAP != 0 {
                // `& 7`: each pass is eight slots; without it every later store
                // wraps and mode 3 runs on (scx_m3_extend _ds). `want` carries
                // the DMG's one-pixel lead, which scx_m3_extend's DMG arm needs.
                let consumed = (self.cycle_counter - (self.scx_latch_slot as i32)) & 7i32;
                if (want as i32) < consumed {
                    extra = SCX_FINE_LATCH_WRAP;
                    self.scx_latch_until += SCX_FINE_LATCH_WRAP;
                }
            }
            if SCX_LIVE_BORROW_LATCHED {
                if SCX_WRAP_BORROW != 0 {
                    self.scx_fine += (want - (self.scx_live_fine as isize)) + (extra as isize);
                }
                self.lx -= ((want - (self.scx_live_fine as isize)) as i32) + extra;
                self.scx_live_fine = want as i32;
            } else {
                self.lx -= ((want - self.scx_fine) as i32) + extra;
                self.scx_fine = want;
            }
        }
        if SCX_WRAP_BORROW != 0 {
            // floor((SCX - reference) / 8) clamped at no tile: a DMG's reference
            // is one less (-1 unscrolled) and the plain floor would add a tile at
            // SCX & 7 = 7, which no test asks for.
            self.scx_tile = ((self.scx as isize) >> 3)
                - SCX_FINE_BORROW * core::cmp::max(0, (self.scx_fine - ((self.scx as isize) & 7) + 7) >> 3);
        } else {
            self.scx_tile =
                ((self.scx as isize) >> 3) - SCX_FINE_BORROW * ((((self.scx as isize) & 7) < self.scx_fine) as isize);
        }
    }

    /// SCX_STORE_STALL_DOTS (off): a store lowering SCX & 7 stalls fetcher and
    /// shifter one BG fetch. The same displacement as SCX_FINE_BORROW charged as
    /// dots, so never both on. gambatte scx_m3_extend's _ds pair prices one
    /// store at 8 dots on both devices.
    pub fn fifo_scx_store_stall(&mut self, old_scx: u8) {
        if SCX_STORE_STALL_DOTS != 0
            && self.mode_flag() == 3u8
            && self.smooth_scroll_sampled
            && ((self.scx as isize) & 7) < ((old_scx as isize) & 7)
        {
            self.scx_stall += SCX_STORE_STALL_DOTS;
        }
    }

    #[inline]
    pub fn win_wx0_tile1(&self) -> bool {
        self.cgb && self.fetching_window && self.wx == 0u8 && self.scx_fine != 0
    }

    #[inline]
    pub fn win_line_start_lx(&mut self, wx: i32) {
        let s = (self.scx & 7) as i32;
        self.lx = -core::cmp::max(0i32, 7i32 - wx) - s;
        if WIN_WX0_SCX_DOT != 0 {
            // WX = 0, SCX & 7 = 1..6: one more window pixel discarded (DocBoy
            // window_wx0_scx1..6, DMG and CGB).
            self.lx -= (wx == 0i32 && (1i32..=6i32).contains(&s)) as i32;
        }
        if WIN_FINE_PAD != 0 {
            self.win_pad = if wx > 0i32 && wx < (WIN_LINE_START_WX as i32) { s } else { 0i32 };
            self.win_pad_lx = self.lx + s - 1;
        }
    }

    pub fn fifo_sample_smooth_scroll(&mut self) {
        self.smooth_scroll_sampled = true;
        self.scx_fine = ((self.scx & 7) as isize) - (if self.cgb { 0 } else { SCX_FINE_BORROW_DMG_LEAD });
        if SCX_FINE_LATCH_LIVE && SCX_LIVE_BORROW_LATCHED {
            self.scx_live_fine = self.scx_fine as i32;
        }
        self.fifo_arm_scx();
        if SCX_FINE_LATCH_LIVE {
            self.scx_latch_until = self.cycle_counter + ((self.scx & 7) as i32);
            if (SCX_LATCH_LCDON_EXTRA != 0 || SCX_LATCH_LCDON_EXTRA_CGB != 0) && self.first_line {
                self.scx_latch_until +=
                    if self.cgb { SCX_LATCH_LCDON_EXTRA_CGB as i32 } else { SCX_LATCH_LCDON_EXTRA as i32 };
            }
            if SCX_FINE_LATCH_WRAP != 0 {
                self.scx_latch_slot = (self.cycle_counter & 7i32) as u8;
            }
        }
        if self.fetching_window {
            // A line starting as a window line discards `7 - WX` and SCX & 7
            // (mealybug m3_window_timing_wx_0, whose header names both terms;
            // gambatte window/m2int_wx03_scx5_m3stat_1). At WX = 0 it is `7 - WX`
            // too: six puts the first tile one pixel right, seen only in
            // m3_lcdc_win_en_change_multiple_wx.
            let wx = self.wx as i32;
            self.win_line_start_lx(wx);
            if WIN_WX0_PHASE == 0 {
                if self.wx == 0 {
                    self.lx += 1;
                    if (self.scx & 7) > 0 {
                        self.lx -= 1;
                    }
                }
            } else {
                // WX = 0's startup fetch is a dot shorter ("window activating one
                // T-cycle later when WX = 0 and SCX > 0", m3_window_timing_wx_0's
                // header), spent here off the fetch's sleep step so the map read
                // and SCX latch do not move; at the head, two dots earlier, SCX is
                // still the previous line's. A branch instead costs +0.03%.
                if WIN_WX0_SCX_DOT != 0 {
                    self.fetch_counter += (self.wx == 0u8 && (self.scx & 7) != 7u8) as isize;
                } else {
                    self.fetch_counter += (self.wx == 0u8 && (self.scx & 7) == 0u8) as isize;
                }
            }
        } else {
            self.lx = (-(7 & (self.scx as isize))) as i32;
        }
    }

    pub fn fifo_reset_bg(&mut self, fetching_window: bool) {
        if WIN_ABORT_PUSH_POS && fetching_window {
            self.win_bg_push = self.lx + (self.fifo.size as i32);
        }
        self.fifo.fifo_clear();
        self.mixer_note_stop();
        self.fetcher_x = 0;
        if WIN_RESTART_COUNTER == 0 && CGB_WIN_RESTART_COUNTER == 0 {
            self.fetch_counter = 0;
        } else {
            self.fetch_counter = if !fetching_window {
                0
            } else if self.cgb {
                (CGB_WIN_RESTART_COUNTER as i32) as isize
            } else {
                (WIN_RESTART_COUNTER as i32) as isize
            };
        }
        // A restart is never the head cycle: a window start's own six-dot fetch
        // takes the early push (mealybug m3_window_timing).
        self.head_cycle = false;
        self.fetching_window = fetching_window;
        if WIN_FINE_PAD != 0 {
            self.win_pad = 0i32;
        }
        self.obj_tile_fx = -1;
        if fetching_window {
            self.current_window_line += 1;
        }
        if WIN_EN_HOLD > 0 {
            self.win_hold = 0u8;
        }
        self.fifo_arm_window();
    }

    /// A window start served by the shifter's equality, including the clamped
    /// pre-pixel match (WX = 6, SCX & 7 = 0): the tile belongs at WX - 7, so the
    /// shifter steps back onto it off-screen and the fetch enters at the map
    /// read, keeping mode 3's length. The clamp is read back off `lx`; storing
    /// it on every register write costs +0.07%.
    #[inline]
    pub fn win_start_reset(&mut self) {
        if WIN_TAIL_FLAG_LEAD != 0 {
            self.win_tail_end = if self.lx >= (GB_WIDTH as i32) - self.m3_lead {
                self.cycle_counter + 7 - self.m3_lead + ((GB_WIDTH as i32) - 1 - self.lx)
            } else {
                0
            };
        }
        if WIN_PRE_PX_PHASE != 0 && self.win_hold == 0u8 && ((self.wx as i32) - 7 == self.lx - 1 || self.win_pre_old) {
            self.win_pre_old = false;
            self.lx -= 1;
            self.fifo_reset_bg(true);
            self.fetch_counter = 1;
            return;
        }
        self.fifo_reset_bg(true);
    }

    pub fn fifo_reset_sprite(&mut self) {
        self.fifo_sprite.fifo_clear();
        self.fetching_sprite = false;
        self.obj_penalty = 0;
        self.obj_fix_from = OBJ_FIX_OFF;
        self.obj_hi_dot = OBJ_HI_DOT_OFF;
        if VDMA_M3_PORT != 0 {
            self.vdma_tail_busy = 0u32;
        }
        self.win_pre_old = false;
        if WIN_ABORT_PUSH_POS {
            self.win_bg_push = i32::MIN;
        }
        if CGB_WIN_CUT_PLANES {
            self.win_idx_residue = -1;
        }
        if WIN_EN_REVOKE_ANY {
            self.win_defer = 0u8;
            self.win_revoking = false;
        }
        self.tdsel_dot = NO_TDSEL_CHANGE;
        if CGB_MAP_ANY {
            self.map_dot = NO_MAP_CHANGE;
        }
        if CGB_TDSEL_IDX_DOTS > 0 && self.tdsel_addr > 0 {
            self.tdsel_addr &= (1i32 << TDSEL_IDX_SHIFT) - 1;
        }
    }
}

impl Gb {
    pub fn try_push_bg_pixels(&mut self) -> bool {
        if self.ppu.fifo.size == 0 {
            // Nim declares `bg_en` only under `when BG_EN_AT_MIX == 0`.
            // LCDC.0 is read per pixel at the mixer (BG_EN_AT_MIX; mealybug
            // m3_lcdc_bg_en_change). In the control arm, CGB mode draws the layer
            // either way (Pan Docs, LCDC.0); gambatte m2int_m3stat/nobg/*_cgb04c
            // are DMG carts on a CGB and read the compatibility meaning.
            let bg_en = if BG_EN_AT_MIX == 0 { self.ppu.bg_display() || self.cgb_native } else { false };
            self.ppu.fetcher_x += 1;
            self.ppu.fifo.head = 0;
            self.ppu.fifo.tail = 8;
            self.ppu.fifo.size = 8;
            let attrs = self.ppu.tile_attrs;
            let flip = (attrs & 0b0010_0000) != 0;
            let palette = attrs & 0x7;
            let obj_to_bg = (attrs & 0x80) >> 7;
            let lo = self.ppu.tile_data_low;
            let hi = self.ppu.tile_data_high;
            for col in 0..8isize {
                let shift = if flip { col } else { 7 - col };
                let color = (((hi >> shift) & 0x1) << 1) | ((lo >> shift) & 0x1);
                self.ppu.fifo.data[col as usize] = GbPixel {
                    color: if BG_EN_AT_MIX == 0 { if bg_en { color } else { 0u8 } } else { color },
                    palette,
                    oam_idx: 0,
                    obj_to_bg,
                };
            }
            return true;
        }
        false
    }
}

impl GbFifoPpu {
    /// A line with WX < WIN_LINE_START_WX starts as a window line from its first
    /// tile. Pinned by mealybug m3_window_timing (also GBMicrotest win<WX>_a/_b):
    /// WX is read at the end of the throw-away fetch (dot 86; 82 on LY 0), after
    /// that ROM's dot-85 write and before m3_wx_6_change's dot-93 one
    /// (WIN_LINE_START_LATCH). The window's `7 - WX` discard costs no dots: the
    /// head is the same six-dot fetch at every WX in 0..6, as `WX - 1` idle dots
    /// (WIN_HEAD_ABSORB); a flat lx of -6 fails m3_wx_4/5_change and
    /// m3_window_timing_wx_0.
    pub fn fifo_head_window(&mut self) {
        if DMG_WIN_LAST_PX_CARRY != 0 {
            // An owed start, asked first as it is no WX match: gambatte
            // wxA6_late_we_reenable_* bracket its dot to this one.
            if self.win_carry && self.window_enabled() {
                self.win_carry = false;
                self.fetching_window = true;
                self.current_window_line += 1;
                if WIN_CARRY_REACT_LINES != 0 && self.win_carry_gap {
                    self.current_window_line += WIN_CARRY_REACT_LINES;
                }
                self.win_carry_gap = false;
                self.fetcher_x = WIN_CARRY_TILE;
                self.fifo_arm_window();
                return;
            }
            if WIN_CARRY_HEAD_DROP != 0 {
                self.win_carry = false;
            }
        }
        if WIN_LINE_START_LATCH != 0
            && !self.fetching_window
            && self.window_enabled()
            && self.window_trigger
            && self.wx < (WIN_LINE_START_WX as u8)
        {
            self.fetching_window = true;
            self.current_window_line += 1;
            self.fifo_arm_window();
        }
        if WIN_HEAD_ABSORB != 0 && self.fetching_window {
            self.fetch_counter = -(core::cmp::max(0i32, (self.wx as i32) - 1) as isize);
        }
    }

    pub fn fifo_head_window_late(&mut self) {
        if self.fetching_window
            || !self.dropped_first_fetch
            || !self.window_enabled()
            || self.wx >= (WIN_LINE_START_WX as u8)
        {
            return;
        }
        if self.lx > -((7 & (self.scx as isize)) as i32) {
            return;
        }
        self.fifo_reset_bg(true);
        let wx = self.wx as i32;
        self.win_line_start_lx(wx);
        if WIN_HEAD_ABSORB != 0 {
            self.fetch_counter = -(core::cmp::max(0i32, (self.wx as i32) - 1) as isize);
        }
    }

    #[inline(never)]
    pub fn fifo_wx_store_head(&mut self, old_wx: u8) {
        if self.fetching_window || !self.window_trigger || !self.window_enabled() {
            return;
        }
        if !(self.dropped_first_fetch && self.head_cycle) {
            return;
        }
        let s = (self.scx & 7) as i32;
        let pos = (self.fetch_counter as i32) - s;
        let w = self.wx as i32;
        let pre = 6i32 - s;
        if (old_wx as i32) == pre && pos > pre {
            self.win_lx = -s;
            self.win_pre_old = true;
            return;
        }
        if w < (WIN_LINE_START_WX as i32) {
            if w >= pos {
                self.fifo_reset_bg(true);
                self.head_cycle = true;
                self.fetch_counter = ((pos + s) as isize) - (core::cmp::max(0i32, w - 1) as isize);
                if self.smooth_scroll_sampled {
                    self.win_line_start_lx(w);
                }
            }
        } else if w == pre && pos > pre {
            self.win_lx = WIN_LX_OFF;
        }
    }

    /// Out of line: inlined into the dot loop, the DMG column lead costs +0.1%
    /// retired instructions on every game.
    #[inline(never)]
    pub fn fetcher_window_abort(&mut self) -> isize {
        self.fetching_window = false;
        let lead = if self.cgb { 0i32 } else { WIN_ABORT_COL_LEAD as i32 };
        let pushed = self.fetcher_x > 0;
        self.fetcher_x = ((self.lx + (self.fifo.size as i32) + lead) / 8) as isize;
        let mut result = self.fetcher_x;
        if WIN_ABORT_PUSH_POS && !pushed && !self.cgb && self.win_bg_push != i32::MIN {
            result = core::cmp::max(result, ((self.win_bg_push + lead) / 8) as isize);
        }
        self.fifo_arm_window();
        if WIN_EN_HOLD > 0 && self.win_lx == self.lx {
            self.win_lx = WIN_LX_OFF;
        }
        result
    }
}

impl Gb {
    /// M3_THROWAWAY_DOTS = 4: the discarded head fetch is `B0` and the first
    /// real cycle runs to its own push slot, 12 dots together (mealybug
    /// m3_scy_change; docs/dev/gb-mealybug-sources.md, `m3_scy_change`). It also
    /// makes m3_scx_low_3_bits' header literal: SCX is latched "at the start of
    /// the B of the first B01s cycle".
    pub fn tick_bg_fetcher(&mut self) {
        match FETCHER_ORDER[(self.ppu.fetch_counter + 5) as usize] {
            FetchStage::GetTile => {
                if M3_THROWAWAY_DOTS == 4 && self.ppu.head_cycle && !self.ppu.smooth_scroll_sampled {
                    self.ppu.fifo_sample_smooth_scroll();
                }
                let mut bg_col = self.ppu.fetcher_x;
                // Nim declares `residue` only under `when CGB_WIN_CUT_PLANES`.
                let mut residue: i16 = if CGB_WIN_CUT_PLANES {
                    if CGB_WIN_FALL_MATCH { self.ppu.win_idx_residue } else { -1i16 }
                } else {
                    -1i16
                };
                // A CGB window start is revocable (CGB_WIN_EN_DEFER): LCDC.5 low
                // during the six-dot startup fetch abandons it and the line pays
                // only the dots run (gambatte window/late_disable*).
                // WIN_EN_ABORT: LCDC.5 cleared under a window fetch takes effect
                // at this, the next map read (mealybug PPU notes: "at the end of
                // the current window tile"); the BG column is the screen position
                // this fetch lands at, one pixel right on the DMG
                // (WIN_ABORT_COL_LEAD), and the fine scroll is not re-paid. A CGB
                // fetcher sees both LCDC.5 edges late (CGB_WE_DISABLE_LATE,
                // CGB_WE_ENABLE_FETCH_LATE): a rise just before this read does not
                // save the window.
                if WIN_EN_ABORT != 0
                    && self.ppu.fetching_window
                    && (!self.ppu.window_enabled()
                        || (CGB_WE_ENABLE_FETCH_LATE != 0 && self.ppu.cgb && self.ppu.cycle_counter < self.we_on_dot))
                    && (CGB_WE_DISABLE_LATE == 0 || !self.ppu.cgb || self.ppu.cycle_counter >= self.we_off_dot)
                {
                    if CGB_WIN_CUT_PLANES {
                        residue = self.ppu.win_idx_residue;
                        self.ppu.win_idx_residue = -1;
                        if residue < 0
                            && self.ppu.cgb
                            && self.ppu.fetcher_x == 1
                            && self.memory.current_speed == 0u8
                            && self.ppu.cycle_counter == self.we_off_dot + 1
                        {
                            residue = self.ppu.tile_data_high as i16;
                        }
                    }
                    bg_col = self.ppu.fetcher_window_abort();
                }
                // CGB_MAP_LATENCY: the DMG is pixel-exact on both mealybug
                // m3_lcdc_*_map_change.
                let mut map_bits = self.ppu.lcd_control & 0x48u8;
                if CGB_MAP_ANY && self.ppu.cycle_counter < self.ppu.map_dot {
                    map_bits = self.ppu.map_old;
                }
                let (map, offset): (isize, isize) = if self.ppu.fetching_window {
                    let m: isize = if (map_bits & 0x40u8) == 0 { 0x1800 } else { 0x1C00 };
                    // Masked like the BG fetch: The Fish Files ran fetcher_x off VRAM.
                    let o = (self.ppu.fetcher_x & 0x1F) + (((self.ppu.current_window_line >> 3) * 32) & 0x3FF);
                    (m, o)
                } else {
                    let m: isize = if (map_bits & 0x08u8) == 0 { 0x1800 } else { 0x1C00 };
                    // Unconditional: gating the store costs +0.56% on cgb-acid-hell.
                    self.ppu.fetch_scy = self.ppu.scy;
                    // Nim precedence: `and` binds looser than `+`.
                    let o = (((bg_col + self.ppu.scx_tile) & 0x1F)
                        + ((((self.ppu.ly as isize) + (self.ppu.scy as isize)) >> 3) * 32))
                        & 0x3FF;
                    (m, o)
                };
                self.ppu.tile_num = self.ppu.vram[0][(map + offset) as usize];
                // Unconditional (a branch measured +0.8%): in compatibility mode
                // bank 1 is never written and stays 0 (KEY0 bit 3 keeps VBK,
                // cgb_ext_io: its picture is not known).
                self.ppu.tile_attrs = self.ppu.vram[1][(map + offset) as usize];
                if CGB_WIN_CUT_PLANES && residue >= 0 {
                    self.ppu.tile_num = residue as u8;
                    if CGB_WIN_FALL_MATCH {
                        self.ppu.win_idx_residue = -1;
                    }
                }
                if CGB_WX0_TILE1_ZERO != 0 && self.ppu.fetcher_x == 1 && self.ppu.win_wx0_tile1() {
                    self.ppu.tile_num = 0;
                }
                self.ppu.fetch_counter += 1;
            }

            FetchStage::GetTileDataLow | FetchStage::GetTileDataHigh => {
                // CGB_TDSEL_LATENCY: the DMG is pixel-exact on both mealybug
                // m3_lcdc_tile_sel_*.
                let mut sel = self.ppu.bg_window_tile_data() != 0;
                let mut glitch: isize = 0;
                if CGB_TDSEL_ANY && self.ppu.cycle_counter <= self.ppu.tdsel_dot {
                    if self.ppu.cycle_counter < self.ppu.tdsel_dot {
                        sel = !sel;
                    } else {
                        if CGB_TDSEL_GLITCH {
                            glitch = if sel { 1 } else { -1 };
                        }
                    }
                }
                let tile_num: isize = if sel { self.ppu.tile_num as isize } else { (self.ppu.tile_num as i8) as isize };
                let tile_data_tbl: isize = if sel { 0x0000 } else { 0x1000 };
                let tile_ptr = tile_data_tbl + 16 * tile_num;
                let bank_num = ((self.ppu.tile_attrs & 0b0000_1000) >> 3) as isize;
                let mut tile_row: isize =
                    if self.ppu.fetching_window && (!WIN_OFF_BG_ROW || self.ppu.cgb || self.ppu.window_enabled()) {
                        self.ppu.current_window_line & 7
                    } else if self.quirks.scy_fetch_latch {
                        ((self.ppu.ly as isize) + (self.ppu.fetch_scy as isize)) & 7
                    } else {
                        ((self.ppu.ly as isize) + (self.ppu.scy as isize)) & 7
                    };
                if (self.ppu.tile_attrs & 0b0100_0000) != 0 {
                    tile_row = 7 - tile_row;
                }
                let low_plane = FETCHER_ORDER[(self.ppu.fetch_counter + 5) as usize] == FetchStage::GetTileDataLow;
                let off = tile_ptr + tile_row * 2 + (if low_plane { 0 } else { 1 });
                let mut data = self.ppu.vram[bank_num as usize][off as usize];
                if CGB_TDSEL_GLITCH {
                    if glitch != 0 {
                        if glitch < 0 {
                            data = self.ppu.tile_num;
                            self.ppu.tdsel_addr =
                                ((16 * (self.ppu.tile_num as isize) + tile_row * 2 + (if low_plane { 0 } else { 1 }))
                                    | (bank_num << TDSEL_ADDR_BANK)
                                    | (if CGB_TDSEL_IDX_DOTS > 0 {
                                        ((self.ppu.cycle_counter as isize) + CGB_TDSEL_IDX_DOTS + 1) << TDSEL_IDX_SHIFT
                                    } else {
                                        0
                                    })) as i32;
                        } else if CGB_TDSEL_IDX_DOTS > 0
                            && (self.ppu.tdsel_addr >> TDSEL_IDX_SHIFT) > self.ppu.cycle_counter
                        {
                            // SET with the index path armed answers this tile's
                            // index; only cgb-acid-hell reaches here.
                            data = self.ppu.tile_num;
                        } else if self.ppu.tdsel_addr != TDSEL_ADDR_OFF {
                            data = self.ppu.vram[((self.ppu.tdsel_addr >> TDSEL_ADDR_BANK) & 1) as usize]
                                [(self.ppu.tdsel_addr & ((1i32 << TDSEL_ADDR_BANK) - 1)) as usize];
                        }
                    } else if sel {
                        // An unglitched unsigned read leaves its address too:
                        // mealybug m3_lcdc_tile_sel_change and its window twin
                        // separate this from the objects-only form.
                        self.ppu.tdsel_addr = (off | (bank_num << TDSEL_ADDR_BANK)) as i32;
                    }
                }
                if low_plane {
                    self.ppu.tile_data_low = data;
                    self.ppu.fetch_counter += 1;
                    if M3_THROWAWAY_DOTS == 4 && !self.ppu.dropped_first_fetch {
                        self.ppu.dropped_first_fetch = true;
                        self.ppu.head_cycle = true;
                        self.ppu.fetch_counter = 0;
                        self.ppu.fifo_head_window();
                    }
                } else {
                    self.ppu.tile_data_high = data;
                    self.ppu.fetch_counter += 1;
                    if M3_THROWAWAY_DOTS == 4 {
                        if !self.ppu.head_cycle && self.try_push_bg_pixels() {
                            self.ppu.fetch_counter = 0;
                        }
                    } else {
                        if !self.ppu.dropped_first_fetch {
                            self.ppu.dropped_first_fetch = true;
                            self.ppu.fetch_counter = 0;
                            self.ppu.fifo_head_window();
                            // Control arm: mealybug m3_scx_low_3_bits brackets the
                            // SCX latch to one M-cycle.
                            if !self.ppu.smooth_scroll_sampled {
                                self.ppu.fifo_sample_smooth_scroll();
                            }
                        } else if self.try_push_bg_pixels() {
                            self.ppu.fetch_counter = 0;
                        }
                    }
                }
            }

            FetchStage::PushPixel => {
                if self.try_push_bg_pixels() {
                    if M3_THROWAWAY_DOTS == 4 {
                        self.ppu.head_cycle = false;
                    }
                    self.ppu.fetch_counter = 0;
                }
            }

            FetchStage::Sleep => {
                self.ppu.fetch_counter += 1;
            }
        }
    }
}

// The OBJ penalty (Pan Docs, "OBJ penalty algorithm"): the BG FIFO holds
// exactly The Pixel and everything right of it, so the wait is
// `fifo.size - 1 - 2`, and "considered" is `fetcher_x` differing from the tile
// the last wait was charged to: `6 + max(0, 5 - ((X + SCX) mod 8))` for X >= 1,
// a flat 11 at X = 0. Pinned by gambatte sprites and GBMicrotest
// ppu_spritex_vs_scx (tools/gbppu/objtab.py); docs/dev/gb-derivations.md §3,
// "An object costs 6 dots plus a per-tile wait".
knob!(OBJ_FETCH_DOTS: i32 = 6);
knob!(OBJ_WAIT_SUB: i32 = 3);

// An object at OAM X = 167 triggers on lx = 159, past the retire point, and the
// dots the shifter walks into the tail burst were paid at the head (m3_delay):
// refunded once a line. Pinned by wilbertpol
// intr_2_mode0_timing_sprites_scx1_nops and tools/gbppu/objtab2.py. The
// window's walk into the tail is not refunded. The CGB's WX = 166 + X = 167
// shared slot stays one dot short (gambatte window/m2int_wxA6_spxA7_m3stat
// [cgb]); giving it back is net zero on the tests.
knob!(OBJ_TAIL_WALK_REFUND: isize = 1);

// LCDC.2 is read once per bitplane, OBJ_PLANE_GAP dots apart (mealybug
// m3_lcdc_obj_size_change and _scx): low plane on the merge dot M, high on
// M + 2 on the tail arm; both before dot 101 on the head arm (idx < 0), whose
// six dots are the first of the penalty (X = 8 is the first object on the tail
// arm). The tile index's low-bit mask is recomputed per plane; no ROM separates
// that from a mask at the OAM read.
knob!(OBJ_PLANE_GAP: i32 = 2);
// mealybug m3_lcdc_obj_size_change, strict optimum.
knob!(OBJ_PLANE1_LAG: i32 = 2);
// The head arm's read, dots after the trigger; the mealybug ROMs only bound it
// from above. 4: the object owns VRAM from the dot after the trigger, so its
// plane steps end on T + 2 and T + 4, where DocBoy's VRAM DMA conflict tests
// `..._sprite_y16_x0*` find them (VDMA_M3_PORT). 5 passes those too (even dots
// only); 6 fails them.
knob!(OBJ_PLANE1_HEAD: i32 = 4);
// docs/dev/gb-derivations.md §3, "A head object's plane reads walk with X past
// the wait's clamp".
knob!(OBJ_HEAD_SLIDE: isize = 1);

// The object fetch re-reads tile and attributes from OAM; under an OAM DMA it
// gets the byte the unit has on its bus (Pan Docs, "OAM DMA Transfer", says
// only that the PPU cannot read OAM properly). strikethrough.gb pins the byte:
// one M-cycle ahead of the fetch's own dots, on a console whose pipeline is not
// advanced; obj_oam_dma_read adds every advance, and strikethrough pins the sum
// on CGB. Moving the DMA's start instead fails mooneye oam_dma; no dot inside
// the fetch (or out to eleven) fits.
knob!(OBJ_DMA_BUS_LEAD: isize = 1);

impl Gb {
    #[inline(never)]
    pub fn obj_oam_dma_read(&mut self) {
        if self.oam_dma_frozen() {
            let (tile, flags) = self.oam_dma_frozen_bus();
            self.ppu.sprites[0].tile_num = tile;
            self.ppu.sprites[0].attributes = flags;
            return;
        }
        let b = if self.memory.dma_openbus {
            0xFFu8
        } else {
            let lead = OBJ_DMA_BUS_LEAD
                + M3_PIPE_AHEAD
                + (if CGB_PIPE_MCYCLES != 0 || CGB_HALT_PPU_LEAD != 0 {
                    if self.ppu.cgb { CGB_PIPE_MCYCLES + CGB_HALT_PPU_LEAD } else { 0 }
                } else {
                    0
                });
            let mut src =
                (self.memory.current_dma_source as isize) + core::cmp::min(self.memory.dma_position + lead - 1, 0x9F);
            // The unit's own echo fold (mooneye oam_dma/sources-GS).
            if src >= 0xE000 {
                src &= !0x2000;
            }
            self.read_byte(src as u16)
        };
        self.ppu.sprites[0].tile_num = b;
        self.ppu.sprites[0].attributes = b;
    }

    pub fn sprite_merge_planes(&mut self, s: GbSprite, lo: u8, hi: u8, lx: i32) {
        let palette = if self.cgb_native { sprite_cgb_palette(s) } else { sprite_dmg_palette(s) };
        for col in 0..8isize {
            let shift = if sprite_x_flip(s) { col } else { 7 - col };
            let lsb = (lo >> shift) & 0x1;
            let msb = (hi >> shift) & 0x1;
            let color = (msb << 1) | lsb;
            let px = GbPixel { color, palette, oam_idx: s.oam_idx, obj_to_bg: sprite_priority(s) };
            let fifo_col = col + (s.x as isize) - 8 - (lx as isize);
            if fifo_col >= 0 {
                if fifo_col >= self.ppu.fifo_sprite.size {
                    self.ppu.fifo_sprite.fifo_push(px);
                } else if (px.color != 0 && self.ppu.fifo_sprite.fifo_get(fifo_col as usize).color == 0)
                    || (self.cgb_native
                        && px.oam_idx <= self.ppu.fifo_sprite.fifo_get(fifo_col as usize).oam_idx
                        && px.color != 0)
                {
                    self.ppu.fifo_sprite.fifo_set(fifo_col as usize, px);
                }
            }
        }
    }

    pub fn sprite_fetch_merge(&mut self) {
        if self.memory.dma_busy {
            self.obj_oam_dma_read();
        }
        let s = self.ppu.sprites[0];
        if OAM_SCAN_DMA_HOLD != 0 {
            self.ppu.scan_y_latch = s.tile_num;
        }
        self.ppu.sprites.remove(0);
        // Computing both planes' heights unconditionally costs +0.09% on
        // dmg-acid2.
        let hi_dot = self.ppu.obj_hi_dot;
        let mut h_hi = self.ppu.sprite_height();
        let b_lo: u16;
        let b_hi: u16;
        if self.ppu.lcdc2_flip[0] <= hi_dot - OBJ_PLANE_GAP {
            let t = sprite_tile_bytes(s, self.ppu.ly, h_hi);
            b_lo = t.0;
            b_hi = t.1;
        } else {
            h_hi = self.ppu.obj_height_at(hi_dot);
            b_lo = sprite_tile_bytes(s, self.ppu.ly, self.ppu.obj_height_at(hi_dot - OBJ_PLANE_GAP)).0;
            b_hi = sprite_tile_bytes(s, self.ppu.ly, h_hi).1;
        }
        let bank: usize = if self.cgb_native { sprite_bank_num(s) as usize } else { 0 };
        if CGB_TDSEL_GLITCH && self.ppu.cgb {
            self.ppu.tdsel_addr = ((b_hi as usize) | (bank << TDSEL_ADDR_BANK)) as i32;
        }
        while self.ppu.fifo_sprite.size < 8 {
            self.ppu.fifo_sprite.fifo_push(GbPixel { color: 0, palette: 0, oam_idx: 0xFF, obj_to_bg: 0 });
        }
        if hi_dot > self.ppu.cycle_counter {
            self.ppu.obj_fix_from = self.ppu.cycle_counter + 1;
            self.ppu.obj_fix_bank = bank as i32;
            self.ppu.obj_fix_lo = self.ppu.vram[bank][b_lo as usize];
            self.ppu.obj_fix_h = h_hi as u8;
            self.ppu.obj_fix_s = s;
        } else {
            self.ppu.obj_fix_from = OBJ_FIX_OFF;
        }
        let lo = self.ppu.vram[bank][b_lo as usize];
        let hi = self.ppu.vram[bank][b_hi as usize];
        let lx = self.ppu.lx;
        self.sprite_merge_planes(s, lo, hi, lx);
        self.ppu.fetching_sprite = !self.ppu.sprites.is_empty() && self.ppu.sprites[0].x == s.x;
        if self.ppu.fetching_sprite {
            // A second object at the same X shares the tile and pays only another
            // six-dot fetch (mooneye intr_2_mode0_timing_sprites).
            self.ppu.obj_penalty = OBJ_FETCH_DOTS;
            if OBJ_ABORT_LATE {
                self.ppu.obj_abort_last = self.ppu.cycle_counter + OBJ_FETCH_DOTS - 1;
            }
            self.ppu.obj_hi_dot = self.ppu.cycle_counter + OBJ_FETCH_DOTS + OBJ_PLANE1_LAG
                - (if self.cgb_enabled { CGB_OBJ_SIZE_LATENCY as i32 } else { 0i32 });
        }
    }
}

impl GbFifoPpu {
    /// Nim template `m0_source_lead` (defined under `when STAT_IRQ_SPLIT`).
    /// Zero on the first line after an LCD enable (tools/gbppu/gam_dispatch.py:
    /// exact there, 2 dots late on every later line; M0_HALT_BLIND_DOTS in
    /// ppu.rs). STAT_IRQ_LEAD's sources are unmeasured there and not gated.
    #[inline(always)]
    pub fn m0_source_lead(&self, lead: i32) -> i32 {
        if STAT_M0_LEAD_T != 0 && !STAT_M0_LEAD_FIRST_LINE { if self.first_line { 0i32 } else { lead } } else { lead }
    }
}

impl Gb {
    /// A return value, not a call to tick_shifter: a second call site stops the
    /// shifter inlining into fifo_pipeline_dot (+0.9% on Pokemon Blue).
    ///
    /// The BG fetcher runs for the wait and stops for the object's six dots (one
    /// address bus). OBJ_BG_RUN = 4: the object fetch goes at a tile boundary the
    /// object chooses, not the fetcher's phase (mealybug m3_lcdc_tile_sel_change:
    /// a BG tile's reads are never split by an object fetch, and X = 0 and X = 8
    /// trigger in identical fetcher states yet take different boundaries).
    /// idx >= 0: the next tile's fetch completes inside the penalty and parks.
    /// idx < 0 (OAM X < 8): the object owns the bus from the dot after the
    /// trigger for the whole penalty plus one tail dot. Arms 0..3 are controls;
    /// 2 puts both fetches on the bus at once. Up to six tick_bg_fetcher calls
    /// per object cost +0.76% on Pokemon Blue.
    pub fn tick_sprite_fetcher(&mut self) -> bool {
        // Nim declares `bg_hold` only under `when OBJ_BG_RUN == 4`.
        let bg_hold = if OBJ_BG_RUN == 4 { self.ppu.obj_tile_fx != (self.ppu.fetcher_x as i32) } else { false };
        if OBJ_BG_RUN == 4 {
            if self.ppu.obj_penalty <= 0 {
                self.ppu.fetching_sprite = false;
                return false;
            }
            // 7 is the park; skipping the call there is worth 0.3%.
            if !bg_hold && self.ppu.fetch_counter != 7 {
                self.tick_bg_fetcher();
            }
        } else if OBJ_BG_RUN == 1 {
            if self.ppu.obj_penalty > OBJ_FETCH_DOTS {
                self.tick_bg_fetcher();
            }
        } else if OBJ_BG_RUN == 2 {
            self.tick_bg_fetcher();
        } else if OBJ_BG_RUN == 3 && self.ppu.obj_penalty > OBJ_FETCH_DOTS && self.ppu.fetch_counter != 0 {
            self.tick_bg_fetcher();
        }
        self.ppu.obj_penalty -= 1;
        if self.ppu.obj_penalty <= 0 {
            // The tile row lands on the fetch's last dot, the dot gambatte
            // late_sizechange brackets.
            self.sprite_fetch_merge();
            if OBJ_BG_RUN == 4 && bg_hold && !self.ppu.fetching_sprite {
                self.ppu.fetching_sprite = true;
                self.ppu.obj_penalty = 0;
            }
        }
        true
    }

    pub fn sprite_wins(&mut self, bg_color: u8, bg_obj_to_bg: u8, sp_px: GbPixel) -> bool {
        if self.ppu.sprite_enabled() && sp_px.color > 0 {
            if self.cgb_native {
                !self.ppu.bg_display() || bg_color == 0 || (bg_obj_to_bg == 0 && sp_px.obj_to_bg == 0)
            } else {
                sp_px.obj_to_bg == 0 || bg_color == 0
            }
        } else {
            false
        }
    }
}

knob!(WIN_REACT_PHASE: isize = 7);

impl GbFifoPpu {
    #[inline]
    pub fn win_react_last_park(&self) -> bool {
        if WIN_REACT_PHASE == 7 { self.fifo.size == 1 } else { true }
    }
}

// M3_PIPE_MCYCLES: M-cycles the pipeline lags the CPU's register view, as idle
// head dots paid back by retiring early. 0: the M-cycle gambatte
// bgtiledata/bgtilemap measure is the CPU write's commit point (mem_write).
// M3_PIPE_DELAY: pinned by mealybug m3_bgp_change and GBMicrotest
// ppu_spritex_vs_scx (docs/dev/gb-derivations.md §1, "The BG fetch restarts on
// the dot it pushes"). The tail burst is approximate in the last m3_lead pixels
// (a few gambatte bgtilemap/sprites tests). Measure its ~+0.2% with
// DINGBAT_BENCH_COUNTERS on an idle machine.
knob!(M3_PIPE_MCYCLES: isize = 0);
knob!(M3_PIPE_DELAY: isize = 2);

// An instrument: 2 fits GBMicrotest hblank_int_scx* but fails mooneye
// hblank_ly_scx_timing-GS, wilbertpol intr_2_mode0_scx*_timing_nops and ~150
// gambatte tests (docs/dev/gb-derivations.md §1, "`M3_END_EARLY` is an
// instrument, not a fix").
knob!(M3_END_EARLY: isize = 0);

// M-cycles line 0's pipeline runs ahead of lines 1..143, flags and STAT sources
// left alone. mealybug's line_0_fix ("line 0 timing is different by 4 cycles")
// and gambatte's line-0 scy/bgtilemap/bgtiledata steps measure it; the _ds tests
// say an M-cycle, not 4 dots. Not a late line-0 mode 2 interrupt (mooneye
// intr_1_2_timing-GS) nor a short mode 2 (gambatte m0enable). 0: M3_PIPE_AHEAD
// carries the same M-cycle on every line; both put line 0 two M-cycles out.
knob!(LY0_PIPE_MCYCLES: isize = 0);

// M3_PIPE_AHEAD: every gambatte family writing a PPU register from the mode 2
// handler (scy, bgtiledata, bgtilemap, scx_during_m3, the mealybug m3_* frames)
// sees STAT_M2_LEAD and this advance as one unknown. daid ppu_scanline_bgp fails
// the advance on the DMG only at its LY 153 -> 0 snapback anchor; re-anchored on
// an ordinary line (LYC = 2 or 4 patch) it gives the CGB's answer, so the four
// dots belong to the snapback halt wake (LYC_SETTLE_HALT_SKIP). Assumed; no ROM
// pins the re-anchored reading. Not the DMG BGP selector (MIXER_PALETTE_OR);
// LYC_SETTLE_DOTS = 0 also moves the wake for a running CPU and fails gambatte
// ly0/lycEnable. docs/dev/gb-derivations.md §1, "The pipeline runs one M-cycle
// ahead of the STAT/mode machinery".
pub const LY0_PIPE_ANY: bool = LY0_PIPE_MCYCLES != 0 || M3_PIPE_AHEAD != 0 || CGB_PIPE_MCYCLES != 0;

pub const M3_PIPE_LEAD_ANY: bool = M3_PIPE_MCYCLES != 0 || M3_PIPE_DELAY != 0 || M3_END_EARLY != 0 || LY0_PIPE_ANY;

impl GbFifoPpu {
    /// Nim template `m3_retire_lx`.
    #[inline(always)]
    pub fn m3_retire_lx(&self) -> i32 {
        if M3_PIPE_MCYCLES == 0 {
            GB_WIDTH as i32 - (M3_PIPE_DELAY + M3_END_EARLY) as i32
        } else {
            (GB_WIDTH as i32) - self.m3_lead
        }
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

impl GbFifoPpu {
    /// WX re-reached while the window is the fetch source: nothing restarts; one
    /// colour-0, lowest-priority pixel goes in front of the BG FIFO, pushing the
    /// rest of the line right by one (mealybug m3_wx_4_change; _sprites shows an
    /// OBJ-behind-BG object through it). The edge survives on one fetcher
    /// position of eight (WIN_REACT_PHASE, pinned by m3_wx_4_change, _sprites and
    /// m3_wx_5_change), anchored to the end of the push park: an object stretches
    /// the park and the real map read does not move with it
    /// (m3_wx_4_change_sprites).
    pub fn window_reactivate(&mut self) {
        let h = self.fifo.head.wrapping_sub(1) & 15;
        self.fifo.data[h] = self.fifo.data[self.fifo.head];
        self.fifo.data[self.fifo.head] = GbPixel { color: 0, palette: 0, oam_idx: 0, obj_to_bg: 0 };
        self.fifo.head = h;
        self.fifo.size += 1;
    }
}

impl Gb {
    #[inline(never)]
    pub fn fifo_win_retrig_cgb(&mut self) {
        // The WX = 0 head's re-trigger on column 1: tile 0 for both planes
        // (DocBoy window_wx0_scx2).
        if CGB_WX0_TILE1_ZERO != 0 && self.ppu.fetcher_x == 1 && self.ppu.win_wx0_tile1() {
            return;
        }
        match self.ppu.fetch_counter {
            0 => {
                self.ppu.fetch_counter = 8;
            }
            2 if self.ppu.fetching_window && self.ppu.fetcher_x > 0 => {
                let m: isize = if (self.ppu.lcd_control & 0x40u8) == 0 { 0x1800 } else { 0x1C00 };
                let o = ((self.ppu.fetcher_x - 1) & 0x1F) + (((self.ppu.current_window_line >> 3) * 32) & 0x3FF);
                let num = self.ppu.vram[0][(m + o) as usize];
                let attrs = self.ppu.vram[1][(m + o) as usize];
                let sel = self.ppu.bg_window_tile_data() != 0;
                let n: isize = if sel { num as isize } else { (num as i8) as isize };
                let mut row = self.ppu.current_window_line & 7;
                if (attrs & 0b0100_0000) != 0 {
                    row = 7 - row;
                }
                self.ppu.tile_data_low = self.ppu.vram[((attrs & 0b0000_1000) >> 3) as usize]
                    [((if sel { 0x0000 } else { 0x1000 }) + 16 * n + row * 2) as usize];
                self.ppu.fetch_counter = 18;
            }
            _ => {}
        }
    }
}

impl GbFifoPpu {
    pub fn window_refuse_start(&mut self) {
        let hold = if self.cgb { CGB_WIN_EN_HOLD as u8 } else { WIN_EN_HOLD as u8 };
        if hold == 0u8 {
            self.win_lx = WIN_LX_OFF;
        } else if self.win_hold == 0u8 {
            // `size == 8` is the refused match colliding with the fetcher's push;
            // the line's initial fill satisfies it too, hence the frame's window
            // latch: without it Pokemon Blue (WX = 7, window off) draws a white
            // column at x = 0.
            if WIN_EN_HOLD_ZERO != 0 && self.fifo.size == 8 && self.window_trigger {
                if WIN_EN_HOLD_ZERO == 2 {
                    let h = self.fifo.head.wrapping_sub(1) & 15;
                    self.fifo.data[h] = GbPixel { color: 0, palette: 0, oam_idx: 0, obj_to_bg: 0 };
                    self.fifo.head = h;
                    self.fifo.size += 1;
                } else {
                    self.fifo.data[self.fifo.head] = GbPixel { color: 0, palette: 0, oam_idx: 0, obj_to_bg: 0 };
                }
            }
            self.win_hold = hold;
            self.win_lx = self.lx + 1;
        } else {
            self.win_hold -= 1;
            self.win_lx = if self.win_hold == 0u8 { WIN_LX_OFF } else { self.lx + 1 };
        }
    }

    /// Object and window start are ordered by coordinate: an object on the
    /// window's first column waits, one to the left goes first (mealybug
    /// m3_lcdc_win_map_change and m3_lcdc_tile_sel_win_change band 8; window
    /// first fails both). The object re-pays the wait (gambatte
    /// window/late_disable_spx10_wx0f_2). Not on the re-trigger, and not on
    /// x = 159 on the DMG, where gambatte window/m2int_wxA6_spxA7_* [dmg] wants
    /// the object charged in front of the restart. The WX = 166 DMG/CGB split
    /// (m2int_wxA6_m3stat) is not this rule's.
    #[inline]
    pub fn obj_yields_to_window(&self) -> bool {
        self.lx == self.win_lx
            && !self.fetching_window
            && self.lx + 8 == (self.sprites[0].x as i32)
            && (self.lx < (GB_WIDTH as i32) - 1 || (CGB_OBJ_LAST_PX_YIELDS != 0 && self.cgb))
    }

    /// DMG_WIN_START_LAST_PX (control, off): decline a DMG window start on
    /// x = 159. Refuted by gambatte window/on_screen/wxA6_3; the DMG's rule is
    /// DMG_WIN_LAST_PX_CARRY.
    #[inline]
    pub fn win_start_reaches_pixels(&self) -> bool {
        if DMG_WIN_START_LAST_PX == 0 {
            true
        } else {
            self.cgb || self.fetching_window || self.wx as usize != GB_WIDTH + 6
        }
    }
}

impl Gb {
    /// The masked BG colour is threaded as a value: copying the entry costs
    /// +1.2-1.7%, a branchless mask more.
    #[inline]
    pub fn fifo_mix(&mut self, bg_px: GbPixel, sp_px: GbPixel, x: i32) -> u16 {
        let bg_color = if BG_EN_AT_MIX != 0 {
            if self.ppu.bg_display() {
                bg_px.color
            } else if self.cgb_native {
                bg_px.color
            } else {
                0u8
            }
        } else {
            bg_px.color
        };
        let use_sprite = self.sprite_wins(bg_color, bg_px.obj_to_bg, sp_px);
        // Nim keeps `arr_pram = addr ppu.obj_pram[0]` / `addr ppu.pram[0]`;
        // the array is picked by `use_sprite` at the read below.
        let (px_color, px_palette) = if use_sprite { (sp_px.color, sp_px.palette) } else { (bg_color, bg_px.palette) };
        let final_color: usize = if self.cgb_native {
            px_color as usize
        } else {
            let p =
                if use_sprite { if sp_px.palette == 0 { self.ppu.obp0 } else { self.ppu.obp1 } } else { self.ppu.bgp };
            p[px_color as usize] as usize
        };
        if self.ppu.sgb_attr {
            let cell = (self.ppu.ly as usize >> 3) * SGB_ATTR_W + (x as usize >> 3);
            let sgb = self.sgb.as_ref().unwrap();
            return sgb.pal[sgb.attr[cell] as usize * 4 + final_color];
        }
        let pal_offset = (px_palette as usize * 4 + final_color) * 2;
        // Nim's `cast[ptr uint16](arr_pram + pal_offset)[]` is a native
        // (little-endian on every target) 16-bit read.
        let arr = if use_sprite { &self.ppu.obj_pram } else { &self.ppu.pram };
        u16::from_le_bytes([arr[pal_offset], arr[pal_offset + 1]])
    }

    // The mixer is a tail behind the FIFO pop: LCDC's priority bits are read one
    // dot after the pixel leaves the FIFO (mealybug m3_lcdc_obj_en_change),
    // BGP/OBP0/OBP1 two dots after (m3_obp0_change). Registers change only on
    // M-cycle boundaries, so the write path re-mixes the pixels already emitted
    // from a ring of held pairs (+0.35-0.51%). M3_PIPE_DELAY = 3 instead helps
    // every mixer test and fails every fetcher test. The tail runs on past the
    // mode 3 -> 0 edge (m3_bgp_change's seventh write lands on mode 0's first
    // dot and still draws at x = 157), so a tail write reaches forward into the
    // burst's pixels (MIXER_TAIL_HBLANK). It is clocked in dots, so an object
    // fetch drains it rather than freezing it (MIXER_TAIL_DOTS; mealybug
    // _sprites). Noting `cycle_counter - lx` per pixel costs +5.02%, so it is
    // noted only where the shifter stops (mixer_note_stop).
    #[inline]
    pub fn mixer_head_back(&mut self) -> i32 {
        (MIXER_PALETTE_BACK as i32) - self.gb_mixer_latency()
    }

    pub fn fifo_recompose_span(&mut self, front: i32, back: i32, top: i32, run: i32) {
        let mut x = core::cmp::max(core::cmp::max(front - back, self.ppu.lx - (MIX_HOLD as i32)), run);
        if x < 0 {
            x = 0;
        }
        let hi = core::cmp::min(top, self.ppu.lx - 1);
        while x <= hi {
            let h = self.ppu.mix[(x & ((MIX_HOLD as i32) - 1)) as usize];
            let idx = GB_WIDTH * self.ppu.ly as usize + x as usize;
            let c = self.fifo_mix(h.bg, h.sp, x);
            self.ppu.framebuffer[idx] = c;
            x += 1;
        }
    }
}

impl GbFifoPpu {
    #[inline]
    pub fn mixer_tail_front(&self, back: i32, head: i32) -> (i32, i32, i32) {
        let m = self.lcd_status & 3u8;
        if m == 3u8 || (MIXER_TAIL_HBLANK != 0 && m == 0u8) {
            let mut front = self.lx;
            let mut run = 0i32;
            if MIXER_TAIL_DOTS != 0 {
                run = self.mix_run;
                // Stopped: the tail drains under the write (mealybug
                // m3_window_timing line 17, x = 9).
                if self.fetching_sprite
                    || self.lx >= (GB_WIDTH as i32)
                    || (self.fifo.size == 0 && self.lx == self.mix_run)
                {
                    front = self.cycle_counter - self.tail_dot0;
                    run = 0i32;
                }
            } else if MIXER_TAIL_HBLANK != 0 && m == 0u8 {
                front = self.cycle_counter - self.tail_dot0;
            }
            if MIXER_HEAD_LINGER != 0 && back < head && front - back == 1i32 && run == 0i32 {
                front -= 1;
            }
            (front, (GB_WIDTH as i32) - 1, run)
        } else {
            ((GB_WIDTH as i32) + (MIX_HOLD as i32), -1i32, 0i32)
        }
    }
}

impl Gb {
    /// Nim's default `skip = 0` is passed explicitly by every caller.
    #[inline(never)]
    pub fn fifo_recompose_last(&mut self, back: i32, skip: i32) {
        let head = self.mixer_head_back();
        let (front, top, run) = self.ppu.mixer_tail_front(back, head);
        self.fifo_recompose_span(front, back - skip, top, run);
    }

    #[inline(never)]
    pub fn fifo_recompose_at(&mut self, back: i32) -> bool {
        let head = self.mixer_head_back();
        let (front, top, run) = self.ppu.mixer_tail_front(back, head);
        if MIXER_PALETTE_OR_HEAD == 0 && front - back == 0i32 && run == 0i32 {
            return false;
        }
        #[cfg(feature = "test_harness")]
        {
            let x = front - back;
            if GB_RACE_ON.get()
                && x >= 0
                && x >= self.ppu.lx - (MIX_HOLD as i32)
                && x >= run
                && x <= top
                && x <= self.ppu.lx - 1
            {
                let i = (GB_WIDTH as i32) * (self.ppu.ly as i32) + x;
                let clean_old = self.ppu.framebuffer[i as usize];
                let clean_new = self.ppu.framebuffer[i as usize];
                GB_RACE_PX.with_borrow_mut(|v| v.push(GbRacePx { idx: i, clean_old, clean_new }));
                GB_RACE_OPEN.set(true);
            }
        }
        self.fifo_recompose_span(front, back, core::cmp::min(top, front - back), run);
        true
    }

    #[cfg(feature = "test_harness")]
    pub fn fifo_race_close(&mut self) {
        if !GB_RACE_OPEN.get() {
            return;
        }
        GB_RACE_OPEN.set(false);
        // Nim's `r = addr GB_RACE_PX[^1]`: the last entry, read then written.
        let r_idx = GB_RACE_PX.with_borrow(|v| v[v.len() - 1].idx);
        let x = r_idx - (GB_WIDTH as i32) * (self.ppu.ly as i32);
        if x < 0 || x >= (GB_WIDTH as i32) {
            return;
        }
        let h = self.ppu.mix[(x & ((MIX_HOLD as i32) - 1)) as usize];
        let c = self.fifo_mix(h.bg, h.sp, x);
        GB_RACE_PX.with_borrow_mut(|v| {
            let n = v.len();
            v[n - 1].clean_new = c;
        });
    }
}
