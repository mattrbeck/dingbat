//! Port of `src/dingbat/gb/ppu.nim` up to `ppu_handle_stat_interrupt`
//! (the rest is in ppu_b.rs).

use super::*;

#[cfg(feature = "test_harness")]
use std::cell::{Cell, RefCell};

/// A knob whose `-d:` name differs from the const's (Nim `{.intdefine: "NAME".}`).
macro_rules! knob_named {
    ($name:ident : $t:ty = $d:expr, $env:literal) => {
        pub const $name: $t = $crate::nim::knob_i(option_env!(concat!("DINGBAT_", $env)), ($d) as i64) as $t;
    };
}

knob!(LCD_ON_HEAD_START: i32 = 5);
knob!(LYC_JUST_CHANGED_HOLD_DS: isize = 2);

knob!(CGB_BOOT_PHASE: isize = 165);

knob!(CGB_COMPAT_BOOT_PHASE: isize = 2177);

knob!(DMG_BOOT_PHASE: isize = 397);

impl GbPpu {
    #[inline(always)]
    pub fn irq_mode_of(&self) -> u8 {
        if STAT_IRQ_SPLIT {
            if STAT_IRQ_LEAD != 0 { self.irq_mode } else { self.mode_flag() }
        } else {
            self.mode_flag()
        }
    }

    #[inline(always)]
    pub fn irq_m0_of(&self) -> u8 {
        if STAT_IRQ_SPLIT {
            if STAT_IRQ_LEAD != 0 || STAT_M0_LEAD_T != 0 { self.irq_mode } else { self.mode_flag() }
        } else {
            self.mode_flag()
        }
    }
}

impl Gb {
    #[inline(always)]
    pub fn irq_m1_of(&mut self) -> u8 {
        if STAT_IRQ_SPLIT {
            if STAT_IRQ_LEAD != 0 {
                self.ppu.irq_mode
            } else if STAT_M1_LEAD != 0 {
                if self.m1_early { 1u8 } else { self.ppu.mode_flag() }
            } else {
                self.ppu.mode_flag()
            }
        } else {
            self.ppu.mode_flag()
        }
    }
}

impl GbPpu {
    #[inline(always)]
    pub fn irq_ly_of(&self) -> u8 {
        if STAT_IRQ_SPLIT {
            if STAT_IRQ_LEAD != 0 || STAT_LYC_LEAD != 0 || STAT_LYC_LY_LEAD_ANY { self.irq_ly } else { self.ly }
        } else {
            self.ly
        }
    }
}

impl Gb {
    #[inline(always)]
    pub fn lyc_sampled_of(&mut self) -> u8 {
        if CGB_LYC_CMP_LATCH { self.lyc_sampled } else { self.ppu.lyc }
    }
}

impl GbPpu {
    #[inline(always)]
    pub fn gb_line_end(&self) -> i32 {
        if !LCD_ON_TRIM_ANY {
            456i32
        } else {
            match self.lcdon_lines {
                2u8 => 456i32 - LCD_ON_LINE0_TRIM,
                1u8 => 456i32 - LCD_ON_LINE1_TRIM,
                _ => 456i32,
            }
        }
    }
}

/// PORT: Nim's `cast[ptr uint16](addr a[i])[] = v` (a little-endian store).
#[inline]
fn pram_store_u16(a: &mut [u8; 64], i: usize, v: u16) {
    let b = v.to_le_bytes();
    a[i] = b[0];
    a[i + 1] = b[1];
}

pub fn new_ppu_base(cgb: bool) -> GbPpu {
    let mut result =
        GbPpu { lcd_control: 0x00, lcd_status: 0x80, first_line: true, current_window_line: 0, ..GbPpu::default() };
    result.vram[0] = zeroed::<u8>(0x2000);
    result.vram[1] = zeroed::<u8>(0x2000);
    result.sprite_table = zeroed::<u8>(0xA0);
    result.framebuffer = zeroed::<u16>((GB_WIDTH * GB_HEIGHT) as usize);
    result.bgp = [0u8, 0, 0, 0];
    result.obp0 = [0u8, 0, 0, 0];
    result.obp1 = [0u8, 0, 0, 0];
    if !cgb {
        pram_store_u16(&mut result.pram, 0, DMG_COLORS[0]);
        pram_store_u16(&mut result.pram, 2, DMG_COLORS[1]);
        pram_store_u16(&mut result.pram, 4, DMG_COLORS[2]);
        pram_store_u16(&mut result.pram, 6, DMG_COLORS[3]);
        pram_store_u16(&mut result.obj_pram, 0, DMG_COLORS[0]);
        pram_store_u16(&mut result.obj_pram, 2, DMG_COLORS[1]);
        pram_store_u16(&mut result.obj_pram, 4, DMG_COLORS[2]);
        pram_store_u16(&mut result.obj_pram, 6, DMG_COLORS[3]);
        pram_store_u16(&mut result.obj_pram, 8, DMG_COLORS[0]);
        pram_store_u16(&mut result.obj_pram, 10, DMG_COLORS[1]);
        pram_store_u16(&mut result.obj_pram, 12, DMG_COLORS[2]);
        pram_store_u16(&mut result.obj_pram, 14, DMG_COLORS[3]);
    }
    result.hdma5 = 0xFF;
    result.hdma_kill_from = -1;
    result.win_check_dot2 = -1;
    result.hdma_seen_mode = 2;
    result.hdma_src = 0xFFF0u16;
    result.hdma_dst = 0xFFF0u16;
    result.ran_bios = cgb;
    result
}

impl Gb {
    /// Nim `skip_boot(ppu: GbPpu; gb: GB)`. PORT: suffixed `_ppu`; the cpu,
    /// memory and timer overloads take the same machine.
    pub fn skip_boot_ppu(&mut self) {
        self.ppu.window_trigger = false;
        self.ppu.win_check_dot = -1;
        self.ppu.win_check_dot2 = -1;
        self.ppu.win_check_wr = 0;
        self.ppu.wy_cmp = self.ppu.wy;
        if CGB_LYC_CMP_LATCH {
            self.lyc_land_left = -1;
            self.lyc_sampled = self.ppu.lyc;
        }
        self.ppu.current_window_line = -1;
        write_boot_logo(&self.cartridge.rom, &mut self.ppu.vram[0]);
        for i in 0..POST_BOOT_RA_TILE.len() {
            self.ppu.vram[0][0x190 + i] = POST_BOOT_RA_TILE[i];
        }
        if !self.cgb_enabled
            || (self.cgb_flag == cgbNone && {
                let s = nintendo_title_sum(&self.cartridge.rom);
                s == 0x43u8 || s == 0x58u8
            })
        {
            self.ppu.vram[0][0x1910] = 0x19;
            for i in 0..12usize {
                self.ppu.vram[0][0x1904 + i] = (0x01 + i) as u8;
                self.ppu.vram[0][0x1924 + i] = (0x0D + i) as u8;
            }
        }
        if self.cgb_enabled {
            let phase = if self.cgb_flag == cgbNone && self.boot_model == bmCgbABCDE {
                CGB_COMPAT_BOOT_PHASE
            } else {
                CGB_BOOT_PHASE
            };
            self.ppu.ly = (144 + phase / 456) as u8;
            self.ppu.cycle_counter = (phase % 456) as i32;
            self.ppu.lcd_status = (self.ppu.lcd_status & !3u8) | 1u8;
            if self.ppu.ly != self.ppu.lyc {
                self.ppu.lcd_status = self.ppu.lcd_status & !0x04u8;
            }
            if STAT_IRQ_SPLIT {
                self.ppu.irq_mode = 1;
                self.ppu.irq_ly = self.ppu.ly;
            }
            self.ppu.first_line = false;
            if LCD_ON_TRIM_ANY {
                self.ppu.lcdon_lines = 0;
            }
            self.ppu.hdma_src = 0xD430u16;
            self.ppu.hdma_dst = 0x99D0u16;
            if !self.cgb_native {
                for i in 0..4usize {
                    pram_store_u16(&mut self.ppu.pram, i * 2, CGB_COMPAT_BG_COLORS[i]);
                    pram_store_u16(&mut self.ppu.obj_pram, i * 2, CGB_COMPAT_OBJ_COLORS[i]);
                    pram_store_u16(&mut self.ppu.obj_pram, 8 + i * 2, CGB_COMPAT_OBJ_COLORS[i]);
                }
            } else {
                for i in 0..self.ppu.pram.len() {
                    self.ppu.pram[i] = if (i & 1) == 0 { 0xFFu8 } else { 0x7Fu8 };
                }
                for i in 0..self.ppu.obj_pram.len() {
                    self.ppu.obj_pram[i] = 0xFF;
                }
            }
        } else if self.boot_model == bmDmgABC || self.boot_model == bmMgb {
            self.ppu.ly = 0;
            self.ppu.cycle_counter = DMG_BOOT_PHASE as i32;
            self.ppu.lcd_status = (self.ppu.lcd_status & !3u8) | 1u8;
            if STAT_IRQ_SPLIT {
                self.ppu.irq_mode = 1;
                self.ppu.irq_ly = self.ppu.ly;
            }
            self.ppu.first_line = false;
            if LCD_ON_TRIM_ANY {
                self.ppu.lcdon_lines = 0;
            }
        } else if self.boot_model == bmDmg0 {
            const phase: isize = 624;
            self.ppu.ly = (144 + phase / 456) as u8;
            self.ppu.cycle_counter = (phase % 456) as i32;
            self.ppu.lcd_status = (self.ppu.lcd_status & !3u8) | 1u8;
            if STAT_IRQ_SPLIT {
                self.ppu.irq_mode = 1;
                self.ppu.irq_ly = self.ppu.ly;
            }
            self.ppu.first_line = false;
            if LCD_ON_TRIM_ANY {
                self.ppu.lcdon_lines = 0;
            }
        }
    }
}

pub const LY_JUST_CHANGED: u8 = 0x80u8;

impl GbPpu {
    // ---- LCDC helpers ----
    #[inline]
    pub fn lcd_enabled(&self) -> bool {
        (self.lcd_control & 0x80) != 0
    }
}

pub const DOTS_PER_FRAME: isize = 70224;
knob!(LCD_ON_FRAME_DOTS: isize = 37392);

// Diagnostic frame-pacing counters (tools only; off by default).
// gb_total_dots is the 4194304 Hz dot clock, never scaled by double speed.
#[cfg(feature = "gb_dot_counter")]
thread_local! {
    pub static gb_total_dots: Cell<u64> = const { Cell::new(0) };
    pub static gb_frame_normal: Cell<u64> = const { Cell::new(0) }; // pushed at LY=144, PPU drew it
    pub static gb_frame_lcd_off: Cell<u64> = const { Cell::new(0) }; // pushed by lcd_off_frame while LCD disabled
    pub static gb_frame_lcd_on: Cell<u64> = const { Cell::new(0) }; // pushed by the LCDC-enable catch-up
}
// PORT: dropped when defined(gb_m3_trace) / defined(gb_px_trace) (GB_TRACE_LY, gb_traced).
// PORT: dropped when defined(gb_m3_len) (gb_m3_len_lines).

impl Gb {
    pub fn ppu_blank_frame(&mut self) {
        self.fifo_sync();
        let blank = if self.cgb_enabled { 0x7FFFu16 } else { DMG_COLORS[0] };
        for i in 0..self.ppu.framebuffer.len() {
            self.ppu.framebuffer[i] = blank;
        }
        self.ppu.panel_blank = true;
        self.ppu.frame = true;
        self.ppu.dots_since_frame = 0;
    }

    #[inline]
    pub fn lcd_off_frame(&mut self) {
        if self.ppu.dots_since_frame >= DOTS_PER_FRAME as i32 {
            #[cfg(feature = "gb_dot_counter")]
            gb_frame_lcd_off.set(gb_frame_lcd_off.get() + 1);
            if self.sgb.is_some() {
                self.ppu.frame = true;
                self.ppu.dots_since_frame = 0;
            } else {
                self.ppu_blank_frame();
            }
        }
    }
}

impl GbPpu {
    #[inline]
    pub fn window_tile_map(&self) -> u8 {
        self.lcd_control & 0x40
    }

    #[inline]
    pub fn window_enabled(&self) -> bool {
        (self.lcd_control & 0x20) != 0
    }
}

// Forward declarations of fifo_ppu.nim procs: nothing to declare in Rust.

#[cfg(feature = "test_harness")]
#[derive(Clone, Copy, Default)]
pub struct GbRacePx {
    pub idx: i32,
    pub clean_old: u16,
    pub clean_new: u16,
}

#[cfg(feature = "test_harness")]
thread_local! {
    pub static gb_race_px: RefCell<Vec<GbRacePx>> = const { RefCell::new(Vec::new()) };
    pub static gb_race_open: Cell<bool> = const { Cell::new(false) };
    pub static gb_race_on: Cell<bool> = const { Cell::new(false) };
}

impl Gb {
    /// Nim template; `skip` defaults to 0 there.
    #[inline(always)]
    pub fn mixer_write_repaint(&mut self, back: i32, latency: i32, skip: i32) {
        if MIXER_DOT_LAG != 0 {
            let n = back - latency;
            if n > 0 {
                self.fifo_recompose_last(n, skip);
            }
        }
    }
}

impl GbPpu {
    #[inline]
    pub fn bg_window_tile_data(&self) -> u8 {
        self.lcd_control & 0x10
    }

    #[inline]
    pub fn bg_tile_map(&self) -> u8 {
        self.lcd_control & 0x08
    }

    #[inline]
    pub fn sprite_height(&self) -> isize {
        if (self.lcd_control & 0x04) != 0 { 16 } else { 8 }
    }

    #[inline]
    pub fn obj_height_at(&self, dot: i32) -> isize {
        let mut b = self.lcd_control & 0x04u8;
        if self.lcdc2_flip[0] > dot {
            b = b ^ 0x04u8;
            if self.lcdc2_flip[1] > dot {
                b = b ^ 0x04u8;
            }
        }
        if b != 0 { 16 } else { 8 }
    }

    #[inline]
    pub fn sprite_enabled(&self) -> bool {
        (self.lcd_control & 0x02) != 0
    }

    #[inline]
    pub fn bg_display(&self) -> bool {
        (self.lcd_control & 0x01) != 0
    }
}

// ---- CPU access windows for VRAM and OAM ----
knob!(VRAM_READ_LIVE_LOCK: isize = 2);

knob!(LCD_ON_LINE0_LOCK_LEAD: i32 = 2);

knob!(VRAM_READ_M0_OPEN_DOTS: isize = 2);
knob!(VRAM_READ_M0_OPEN_DOTS_DS: isize = 3);

impl GbPpu {
    #[inline(always)]
    pub fn lcdon_latched_mode(&self, ds: bool) -> u8 {
        let mut m = self.read_mode & 3u8;
        if LCD_ON_LINE0_LOCK_LEAD != 0 {
            if self.first_line
                && m != 3u8
                && self.stat_prev_mode == 3u8
                && (self.lcd_status & 3u8) == 0u8
                && self.cycle_counter - self.stat_chg_dot < (if ds { 2i32 } else { 4i32 }) + 1 + LCD_ON_LINE0_LOCK_LEAD
            {
                m = 3u8;
            }
        }
        m
    }
}

knob!(VRAM_READ_CGB_M3_EDGE_SS: isize = 4);
knob!(VRAM_WRITE_CGB_M3_EDGE_SS: isize = 80);

impl GbPpu {
    /// Nim defaults: `cgb = false; ds = false`.
    #[inline]
    pub fn cpu_vram_open(&self, is_write: bool, cgb: bool, ds: bool) -> bool {
        if !self.lcd_enabled() {
            return true;
        }
        if is_write {
            if VRAM_WRITE_LINE0_CGB_GRACE != 0 {
                if cgb
                    && self.first_line
                    && (self.lcd_status & 3u8) == 3u8
                    && self.stat_prev_mode == 2u8
                    && self.cycle_counter - self.stat_chg_dot < (if ds { 2i32 } else { 4i32 }) + 1
                {
                    return true;
                }
            }
            if VRAM_WRITE_LINE0_OPEN_LEAD != 0 && LCD_ON_LINE0_LOCK_LEAD != 0 {
                if cgb
                    && self.first_line
                    && (self.lcd_status & 3u8) == 0u8
                    && self.stat_prev_mode == 3u8
                    && self.cycle_counter - self.stat_chg_dot < LCD_ON_LINE0_LOCK_LEAD
                {
                    return false;
                }
            }
            if VRAM_WRITE_CGB_M3_EDGE_SS != 0 {
                if cgb
                    && !ds
                    && !self.first_line
                    && (self.lcd_status & 3u8) == 2u8
                    && self.cycle_counter >= VRAM_WRITE_CGB_M3_EDGE_SS as i32
                {
                    return false;
                }
            }
            return (self.lcd_status & 3u8) != 3;
        }
        if self.lcdon_latched_mode(ds) == 3 {
            if VRAM_READ_M0_OPEN_DOTS != 0 || VRAM_READ_M0_OPEN_DOTS_DS != 0 {
                let mut want = if ds { VRAM_READ_M0_OPEN_DOTS_DS as i32 } else { VRAM_READ_M0_OPEN_DOTS as i32 };
                if LCD_ON_LINE0_LOCK_LEAD != 0 {
                    if self.first_line {
                        want += LCD_ON_LINE0_LOCK_LEAD;
                    }
                }
                if want != 0
                    && (self.lcd_status & 3u8) == 0u8
                    && self.stat_prev_mode == 3u8
                    && self.cycle_counter - self.stat_chg_dot >= want
                {
                    return true;
                }
            }
            if LCD_ON_LINE0_LOCK_LEAD != 0 && VRAM_READ_LIVE_LOCK != 0 {
                if cgb
                    && self.first_line
                    && (self.lcd_status & 3u8) == 3u8
                    && self.stat_prev_mode == 2u8
                    && self.cycle_counter - self.stat_chg_dot
                        < (if ds { 2i32 } else { 4i32 }) + 1 + LCD_ON_LINE0_LOCK_LEAD
                {
                    return true;
                }
            }
            return false;
        }
        if self.first_line {
            return true;
        }
        if VRAM_READ_CGB_M3_EDGE_SS != 0 {
            if cgb
                && !ds
                && (self.lcd_status & 3u8) == 3u8
                && self.stat_prev_mode == 2u8
                && self.cycle_counter - self.stat_chg_dot >= VRAM_READ_CGB_M3_EDGE_SS as i32
            {
                return false;
            }
        }
        if VRAM_READ_LIVE_LOCK == 0 {
            true
        } else {
            if VRAM_READ_LIVE_LOCK == 2 {
                if cgb {
                    return true;
                }
            }
            (self.lcd_status & 3u8) != 3
        }
    }
}

knob!(CRAM_LOCK_R: isize = 3);
knob!(CRAM_LOCK_W: isize = 0);

knob!(CRAM_LOCK_DOTS: bool = true);
knob!(CRAM_LOCK_ON_LAT: isize = 1);
knob!(CRAM_LOCK_ON_LAT_DS: isize = 2);
knob!(CRAM_LOCK_OFF_LAT: isize = 2);
knob!(CRAM_LOCK_OFF_LAT_DS: isize = 3);
knob!(CRAM_LOCK_LINE0_EXTRA: isize = 2);
knob!(CRAM_LOCK_LINE0_EXTRA_DS: isize = -1);

impl Gb {
    #[inline(never)]
    pub fn cpu_cram_open_dots(&mut self, is_write: bool) -> bool {
        let ds = self.memory.current_speed != 0;
        let at =
            if is_write { self.ppu.cycle_counter } else { self.ppu.cycle_counter - (if ds { 2i32 } else { 4i32 }) };
        let m = self.ppu.lcd_status & 3u8;
        let since = at - self.ppu.stat_chg_dot;
        if m == 3u8 {
            let mut on = if ds { CRAM_LOCK_ON_LAT_DS as i32 } else { CRAM_LOCK_ON_LAT as i32 };
            if self.ppu.first_line {
                on += if ds && CRAM_LOCK_LINE0_EXTRA_DS >= 0 {
                    CRAM_LOCK_LINE0_EXTRA_DS as i32
                } else {
                    CRAM_LOCK_LINE0_EXTRA as i32
                };
            }
            return since < on;
        }
        if m == 0u8 && self.ppu.stat_prev_mode == 3u8 {
            return since
                >= (if ds && CRAM_LOCK_OFF_LAT_DS >= 0 {
                    CRAM_LOCK_OFF_LAT_DS as i32
                } else {
                    CRAM_LOCK_OFF_LAT as i32
                });
        }
        true
    }

    #[inline]
    pub fn cpu_cram_open(&mut self, is_write: bool) -> bool {
        if !self.ppu.lcd_enabled() {
            return true;
        }
        if CRAM_LOCK_DOTS {
            return self.cpu_cram_open_dots(is_write);
        }
        if is_write {
            if CRAM_LOCK_W == 0 {
                if self.ppu.first_line {
                    return true;
                }
                return (self.ppu.lcd_status & 3u8) != 3;
            } else if CRAM_LOCK_W == 1 {
                return (self.ppu.read_mode & 3u8) != 3;
            } else {
                return !((self.ppu.read_mode & 3u8) == 3 && (self.ppu.lcd_status & 3u8) == 3);
            }
        }
        if CRAM_LOCK_R == 0 {
            if (self.ppu.read_mode & 3u8) == 3 {
                return false;
            }
            if self.ppu.first_line {
                return true;
            }
            (self.ppu.lcd_status & 3u8) != 3
        } else if CRAM_LOCK_R == 1 {
            (self.ppu.read_mode & 3u8) != 3
        } else if CRAM_LOCK_R == 3 {
            if self.ppu.first_line {
                return true;
            }
            (self.ppu.read_mode & 3u8) != 3
        } else {
            (self.ppu.lcd_status & 3u8) != 3
        }
    }
}

knob!(OAM_READ_M0_OPEN_DOTS: isize = 2);
knob!(OAM_READ_M0_OPEN_DOTS_DS: isize = 3);

knob!(OAM_READ_M2_LAG_DOTS_DS: isize = 2);

knob!(OAM_READ_M3_CLOSE_DOTS: i32 = 5);

knob!(OAM_WRITE_OPEN_LAG_DOTS: isize = 2);
knob!(OAM_WRITE_OPEN_LAG_DOTS_DS: isize = 3);
knob!(OAM_WRITE_CLOSE_LAG_DOTS: isize = 5);
knob!(OAM_WRITE_CLOSE_LAG_DOTS_DS: isize = 3);
knob!(OAM_WRITE_M3_GAP_DOTS_DMG: isize = 4);
knob!(OAM_WRITE_M2_LAG_DOTS_DMG: isize = 4);

knob!(OAM_WRITE_M2_TAIL: isize = 1);

impl GbPpu {
    /// Nim defaults: `mcycle_dots = 0; open_late = false; ds = false; cgb = true`.
    #[inline]
    pub fn cpu_oam_open(&self, is_write: bool, mcycle_dots: i32, open_late: bool, ds: bool, cgb: bool) -> bool {
        if !self.lcd_enabled() {
            return true;
        }
        let live = self.lcd_status & 3u8;
        if is_write {
            // PORT: dropped when defined(gb_oamw_trace)
            let open_lag = if ds { OAM_WRITE_OPEN_LAG_DOTS_DS as i32 } else { OAM_WRITE_OPEN_LAG_DOTS as i32 };
            let close_lag = if ds { OAM_WRITE_CLOSE_LAG_DOTS_DS as i32 } else { OAM_WRITE_CLOSE_LAG_DOTS as i32 };
            if live == 3 {
                if OAM_WRITE_M3_GAP_DOTS_DMG != 0 {
                    if !cgb
                        && self.stat_prev_mode == 2u8
                        && self.cycle_counter - self.stat_chg_dot < OAM_WRITE_M3_GAP_DOTS_DMG as i32
                    {
                        return true;
                    }
                }
                if close_lag != 0
                    && cgb
                    && self.first_line
                    && self.stat_prev_mode == 2u8
                    && self.cycle_counter - self.stat_chg_dot < close_lag
                {
                    return true;
                }
                return false;
            }
            if open_lag != 0 || LCD_ON_LINE0_LOCK_LEAD != 0 {
                if live == 0u8 && self.stat_prev_mode == 3u8 {
                    let mut want = open_lag;
                    if LCD_ON_LINE0_LOCK_LEAD != 0 {
                        if self.first_line {
                            want += LCD_ON_LINE0_LOCK_LEAD;
                        }
                    }
                    if self.cycle_counter - self.stat_chg_dot < want {
                        return false;
                    }
                }
            }
            if self.first_line {
                return true;
            }
            if OAM_WRITE_M2_TAIL != 0 {
                if live == 2 {
                    if OAM_WRITE_M2_LAG_DOTS_DMG != 0 {
                        if !cgb && self.cycle_counter < OAM_WRITE_M2_LAG_DOTS_DMG as i32 {
                            return true;
                        }
                    }
                    return self.cycle_counter + mcycle_dots > 80;
                }
                return true;
            } else {
                return live != 2;
            }
        }
        let lag = self.lcdon_latched_mode(ds);
        // PORT: dropped when defined(gb_oamr_trace)
        if lag == 3 {
            if OAM_READ_M3_CLOSE_DOTS != 0 {
                if self.first_line
                    && live == 3u8
                    && self.stat_prev_mode == 2u8
                    && self.cycle_counter - self.stat_chg_dot < OAM_READ_M3_CLOSE_DOTS
                {
                    return true;
                }
            }
            if OAM_READ_M0_OPEN_DOTS != 0 || OAM_READ_M0_OPEN_DOTS_DS != 0 {
                let mut want = (if ds { OAM_READ_M0_OPEN_DOTS_DS as i32 } else { OAM_READ_M0_OPEN_DOTS as i32 })
                    + (open_late as i32);
                if LCD_ON_LINE0_LOCK_LEAD != 0 {
                    if self.first_line {
                        want += LCD_ON_LINE0_LOCK_LEAD;
                    }
                }
                if live == 0u8 && self.stat_prev_mode == 3u8 && self.cycle_counter - self.stat_chg_dot >= want {
                    return true;
                }
            }
            return false;
        }
        if self.first_line {
            return true;
        }
        if OAM_READ_M2_LAG_DOTS_DS != 0 {
            if ds && !open_late && live == 2u8 && lag != 2u8 && self.cycle_counter < OAM_READ_M2_LAG_DOTS_DS as i32 {
                return true;
            }
        }
        lag != 2 && live != 2 && live != 3
    }
}

// ---- The DMG OAM corruption bug (Pan Docs, "OAM Corruption Bug") ----------
nim_enum! {
    pub enum OamBugKind {
        obIdu,
        obRead,
        obWrite,
    }
}
pub use OamBugKind::*;

/// Nim template `oam_byte(ppu, row, word, lane)`: an lvalue into `sprite_table`.
macro_rules! oam_byte {
    ($ppu:expr, $row:expr, $word:expr, $lane:expr) => {
        $ppu.sprite_table[((($row) << 3) + (($word) << 1) + ($lane)) as usize]
    };
}

#[inline]
pub fn oam_maj(a: u8, b: u8, c: u8) -> u8 {
    ((a ^ c) & (b ^ c)) ^ c
}

impl GbPpu {
    #[inline]
    pub fn oam_copy_row(&mut self, dst: isize, src: isize) {
        if dst != src {
            for i in 0..=7isize {
                self.sprite_table[((dst << 3) + i) as usize] = self.sprite_table[((src << 3) + i) as usize];
            }
        }
    }

    pub fn oam_bug_write_corrupt(&mut self, row: isize) {
        for i in 0..=1isize {
            oam_byte!(self, row, 0isize, i) = oam_maj(
                oam_byte!(self, row, 0isize, i),
                oam_byte!(self, row - 1, 0isize, i),
                oam_byte!(self, row - 1, 2isize, i),
            );
        }
        for i in 2..=7isize {
            self.sprite_table[((row << 3) + i) as usize] = self.sprite_table[(((row - 1) << 3) + i) as usize];
        }
    }

    pub fn oam_bug_read_corrupt(&mut self, row: isize) {
        let pre = row - 1;
        if (row & 1) != 0 {
            for i in 0..=1isize {
                let v = oam_byte!(self, pre, 0isize, i)
                    | (oam_byte!(self, row, 0isize, i) & oam_byte!(self, pre, 2isize, i));
                oam_byte!(self, pre, 0isize, i) = v;
            }
            self.oam_copy_row(row, pre);
        } else {
            for i in 0..=1isize {
                let a = oam_byte!(self, row - 2, 0isize, i);
                let b = oam_byte!(self, pre, 0isize, i);
                let c = oam_byte!(self, row, 0isize, i);
                let d = oam_byte!(self, pre, 2isize, i);
                oam_byte!(self, pre, 0isize, i) = (b & (a | c | d)) | (a & c & d);
            }
            self.oam_copy_row(row, pre);
            self.oam_copy_row(pre & !1, pre);
            self.oam_copy_row(pre & !3, pre);
            self.oam_copy_row(pre & row, pre);
        }
    }

    pub fn oam_bug_scan_start(&mut self, address: u16, kind: OamBugKind, val: u8) {
        let x = ((address & 0xFF) as isize) >> 3;
        if x >= 20 {
            return;
        }
        let k = ((address >> 1) as isize) & 3;
        let mut xr = [0u8; 8];
        for i in 0..=7isize {
            xr[i as usize] = self.sprite_table[((x << 3) + i) as usize];
        }
        if kind == obWrite {
            xr[((k << 1) + ((address & 1) as isize)) as usize] = val;
        }
        for i in 0..=1isize {
            oam_byte!(self, 0isize, 0isize, i) =
                oam_maj(oam_byte!(self, 0isize, 0isize, i), xr[i as usize], xr[((k << 1) + i) as usize]);
        }
        for i in 2..=7usize {
            self.sprite_table[i] = xr[i];
        }
    }

    pub fn oam_bug_scan_end(&mut self, address: u16, kind: OamBugKind) {
        let x = ((address & 0xFF) as isize) >> 3;
        if x >= 20 {
            return;
        }
        let k = ((address >> 1) as isize) & 3;
        let mut v = [0u8; 2];
        let mut w2 = [0u8; 2];
        for i in 0..=1isize {
            let a = oam_byte!(self, x, k, i);
            let b = oam_byte!(self, 19isize, k, i);
            let c = oam_byte!(self, 19isize, 2isize, i);
            v[i as usize] = if kind == obRead && k == 3 { b | (a & c) } else { oam_maj(a, b, c) };
            w2[i as usize] =
                if kind == obWrite && k == 3 { oam_maj(oam_byte!(self, x, 2isize, i), c, v[i as usize]) } else { c };
        }
        self.oam_copy_row(x, 19);
        for i in 0..=1isize {
            oam_byte!(self, x, 2isize, i) = w2[i as usize];
            oam_byte!(self, x, k, i) = v[i as usize];
            if kind == obRead {
                oam_byte!(self, 19isize, k, i) = v[i as usize];
            }
        }
    }
}

impl Gb {
    /// Nim default: `val = 0`.
    #[inline(never)]
    pub fn oam_bug_access(&mut self, kind: OamBugKind, address: u16, val: u8) {
        if self.boot_model == bmCgb0 || self.boot_model == bmCgbABCDE || self.boot_model == bmAgb {
            return;
        }
        if !self.ppu.lcd_enabled() {
            return;
        }
        let mode = self.ppu.lcd_status & 3u8;
        // PORT: dropped when defined(gb_oam_trace)
        if mode == 2u8 {
            if self.ppu.first_line {
                return;
            }
            let row = ((self.ppu.cycle_counter as isize) + 3) >> 2;
            if row <= 0 || row > 20 {
                return;
            }
            self.fifo_oam_bus_taken();
            if row == 20 {
                if kind != obIdu {
                    self.ppu.oam_bug_scan_end(address, kind);
                }
            } else if kind == obRead {
                self.ppu.oam_bug_read_corrupt(row);
            } else {
                self.ppu.oam_bug_write_corrupt(row);
            }
        } else if kind != obIdu
            && self.ppu.cycle_counter + 4i32 > self.ppu.gb_line_end()
            && ((mode == 0u8 && self.ppu.ly < 143u8) || (mode == 1u8 && self.ppu.ly == 0u8))
        {
            self.ppu.oam_bug_scan_start(address, kind, val);
        }
    }

    #[inline(always)]
    pub fn oam_bug_if(&mut self, address: u16, kind: OamBugKind) {
        if (address & 0xFF00u16) == 0xFE00u16 {
            self.oam_bug_access(kind, address, 0);
        }
    }
}

impl GbPpu {
    // ---- STAT helpers ----
    #[inline]
    pub fn coincidence_interrupt_enabled(&self) -> bool {
        (self.lcd_status & 0x40) != 0
    }
    #[inline]
    pub fn oam_interrupt_enabled(&self) -> bool {
        (self.lcd_status & 0x20) != 0
    }
    #[inline]
    pub fn vblank_stat_enabled(&self) -> bool {
        (self.lcd_status & 0x10) != 0
    }
    #[inline]
    pub fn hblank_interrupt_enabled(&self) -> bool {
        (self.lcd_status & 0x08) != 0
    }
}

impl Gb {
    /// Defined only when STAT_ENABLE_EARLY in Nim.
    #[inline(never)]
    pub fn stat_enables_leading(&mut self) -> u8 {
        let lat = (if self.cgb_enabled { CGB_STAT_ENABLE_LATENCY } else { STAT_ENABLE_LATENCY }) as i32
            >> self.memory.current_speed;
        let mut elapsed = self.ppu.cycle_counter - (self.ppu.stat_wr_dot as i32);
        if elapsed < 0 {
            elapsed += self.ppu.gb_line_end();
        }
        if elapsed >= lat + (((self.stat_hold >> 2) & 1u8) as i32) {
            (self.ppu.lcd_status & 0b1000_0111u8) | (self.memory.deferred_val & 0b0111_1000u8)
        } else {
            self.ppu.lcd_status
        }
    }

    #[inline(always)]
    pub fn stat_enables_now(&mut self) -> u8 {
        if STAT_ENABLE_EARLY {
            if self.memory.deferred_reg == 0xFF41u16 { self.stat_enables_leading() } else { self.ppu.lcd_status }
        } else {
            self.ppu.lcd_status
        }
    }
}

impl GbPpu {
    #[inline]
    pub fn coincidence_flag(&self) -> bool {
        (self.lcd_status & 0x04) != 0
    }
    /// Nim `coincidence_flag=`.
    #[inline]
    pub fn set_coincidence_flag(&mut self, on: bool) {
        if on {
            self.lcd_status = self.lcd_status | 0x04;
        } else {
            self.lcd_status = self.lcd_status & !0x04u8;
        }
    }
    #[inline]
    pub fn mode_flag(&self) -> u8 {
        self.lcd_status & 0x03
    }
}

knob_named!(STAT_M0_LEAD_DS_D: isize = 0, "STAT_M0_LEAD_DS");
pub const STAT_M0_LEAD_DS: i32 = STAT_M0_LEAD_DS_D as i32;

impl Gb {
    #[inline]
    pub fn stat_irq_lead(&mut self) -> i32 {
        if STAT_IRQ_SPLIT {
            (STAT_DOMAIN_LEAD as i32) * ((4isize >> self.memory.current_speed) as i32)
                + (if self.memory.current_speed == 1u8 { STAT_M0_LEAD_DS } else { STAT_M0_LEAD_T as i32 })
        } else {
            0i32
        }
    }
}
const _: () = assert!(
    STAT_M0_LEAD_T == 0 || (STAT_IRQ_LEAD == 0 && STAT_LYC_LEAD == 0),
    "STAT_M0_LEAD_T shares the irq domain's one lead: it cannot ride with STAT_IRQ_LEAD or STAT_LYC_LEAD"
);

knob!(LCD_ON_STAT_READ_LAG: i32 = 2);

impl Gb {
    #[inline(never)]
    pub fn stat_m0_tail(&mut self) -> i32 {
        if (self.ppu.lcd_status & 3u8) != 0u8 || self.ppu.stat_prev_mode != 3u8 {
            return 0i32;
        }
        let mut tail = if self.cgb_enabled { STAT_M0_FIELD_TAIL_CGB as i32 } else { STAT_M0_FIELD_TAIL as i32 };
        if STAT_M0_TAIL_SPEED_SCALED {
            tail = tail >> self.memory.current_speed;
        }
        if STAT_M0_TAIL_ANY && STAT_M0_FIELD_TAIL_ABSORB {
            tail = core::cmp::max(0i32, tail - self.ppu.obj_dots_line);
        }
        if STAT_M0_TAIL_MAX_MC != 0 {
            let io_mc = match self.cpu.cur_opcode {
                0xF0u8 => 3i32,
                0xFAu8 => 4i32,
                _ => 2i32,
            };
            if io_mc > STAT_M0_TAIL_MAX_MC as i32 {
                return 0i32;
            }
        }
        tail
    }
}

knob!(STAT_READ_M1_LAG: isize = 1);
knob!(STAT_READ_M23_LEAD_DS: isize = 1);
knob!(STAT_M2_DMA_READS_0: isize = 1);

impl Gb {
    #[inline]
    pub fn stat_read_mode(&mut self) -> u8 {
        let mut t = STAT_READ_SAMPLE as i32 + (STAT_READ_SAMPLE_DS_ADD as i32) * (self.memory.current_speed as i32);
        if LCD_ON_STAT_READ_LAG != 0 {
            if self.ppu.first_line {
                t += LCD_ON_STAT_READ_LAG;
            }
        }
        if STAT_M0_TAIL_ANY {
            t += self.stat_m0_tail();
        }
        if STAT_READ_M23_LEAD_DS != 0 {
            if self.memory.current_speed != 0u8 && (self.ppu.lcd_status & 2u8) != 0u8 {
                t -= STAT_READ_M23_LEAD_DS as i32;
            }
        }
        if STAT_READ_M1_LAG != 0 {
            if (self.ppu.lcd_status & 3u8) == 1u8 && self.ppu.ly == 144u8 && self.memory.current_speed == 0u8 {
                t += STAT_READ_M1_LAG as i32;
            }
        }
        if self.ppu.cycle_counter - self.ppu.stat_chg_dot < t {
            self.ppu.stat_prev_mode
        } else {
            self.ppu.lcd_status & 3u8
        }
    }
}

pub const M2_144_EARLY_DOT_SS: i32 = 452i32;
knob_named!(M2_144_EARLY_DOT_DS_D: isize = 454, "M2_144_EARLY_DOT_DS");
pub const M2_144_EARLY_DOT_DS: i32 = M2_144_EARLY_DOT_DS_D as i32;

impl Gb {
    /// Nim template `M2_144_EARLY_DOT` (no parameters; it reads the caller's
    /// `gb`). PORT: a function of `gb`, keeping the Nim name.
    #[inline(always)]
    pub fn M2_144_EARLY_DOT(&mut self) -> i32 {
        if self.memory.current_speed != 0u8 { M2_144_EARLY_DOT_DS } else { M2_144_EARLY_DOT_SS }
    }
}

knob!(M2_144_EARLY_DMG: bool = true);

knob!(M2_144_EARLY_DMG_HALT: bool = true);

impl Gb {
    #[inline(always)]
    pub fn m2_144_early_active(&mut self) -> bool {
        if M2_144_EARLY_DMG { true } else { self.cgb_enabled }
    }
}

knob!(STAT_M2_PULSE: isize = 3);

knob!(STAT_M2_LEAD: isize = 1);
knob!(STAT_M2_EARLY_LY0: bool = false);
knob!(STAT_M2_LY0_LEAD: isize = 1);
knob!(STAT_M2_LEAD_CGB: isize = 0);
pub const STAT_M2_EARLY: bool = STAT_M2_LEAD != 0 || STAT_M2_LEAD_CGB != 0;

impl Gb {
    #[inline(always)]
    pub fn m2_lead_console_cgb(&mut self) -> bool {
        self.cgb_enabled
    }

    #[inline(always)]
    pub fn m2_lead_mcycles(&mut self) -> i32 {
        if STAT_M2_LEAD_CGB == 0 {
            STAT_M2_LEAD as i32
        } else {
            STAT_M2_LEAD as i32 + (if self.m2_lead_console_cgb() { STAT_M2_LEAD_CGB as i32 } else { 0i32 })
        }
    }

    #[inline(always)]
    pub fn m2_early_dot(&mut self) -> i32 {
        self.ppu.gb_line_end() - self.m2_lead_mcycles() * ((4isize >> self.memory.current_speed) as i32)
    }
}

knob!(M2_PULSE_END_EDGE: isize = 1);

impl GbPpu {
    #[inline]
    pub fn m2_early(&self) -> bool {
        let m = self.lcd_status & 3u8;
        (m == 0u8 && self.ly < 143u8) || (STAT_M2_EARLY_LY0 && m == 1u8 && self.ly == 0u8)
    }
}

impl Gb {
    #[inline(always)]
    pub fn m2_lead_active(&mut self) -> bool {
        if STAT_M2_LEAD != 0 {
            true
        } else if STAT_M2_LEAD_CGB != 0 {
            self.m2_lead_console_cgb()
        } else {
            false
        }
    }

    #[inline(always)]
    pub fn m2_early_stop(&mut self) -> bool {
        if STAT_M2_EARLY { self.m2_lead_active() && self.ppu.m2_early() } else { false }
    }
}

pub const CGB_LINE_END_ACTIVE: bool = CGB_LINE_END_STEPS && STAT_LYC_LY_LEAD_DOTS != 0;

impl Gb {
    #[inline(always)]
    pub fn cgb_line_end_past(&mut self) -> bool {
        self.cgb_enabled
            && self.memory.current_speed == 0u8
            && self.ppu.cycle_counter >= self.ppu.gb_line_end() - STAT_LYC_LY_LEAD_DOTS as i32
    }

    #[inline(always)]
    pub fn m0_source(&mut self) -> bool {
        if CGB_LINE_END_ACTIVE || CGB_M0_FALL_DS_FIRST {
            self.ppu.irq_m0_of() == 0
                && (self.stat_hold & STAT_M0_GONE) == 0
                && !(CGB_LINE_END_ACTIVE
                    && (self.stat_hold & STAT_HOLD_M0) == 0
                    && self.cgb_enabled
                    && self.memory.current_speed == 0u8
                    && (self.ppu.cycle_counter >= self.ppu.gb_line_end() - STAT_LYC_LY_LEAD_DOTS as i32
                        || self.ppu.ly == 144u8))
        } else {
            self.ppu.irq_m0_of() == 0
        }
    }

    #[inline(always)]
    pub fn m2_pulse_last(&mut self) -> i32 {
        if self.cgb_enabled && self.memory.current_speed == 0u8 { CGB_M2_PULSE_SS as i32 } else { STAT_M2_PULSE as i32 }
    }

    #[inline]
    pub fn m2_source(&mut self) -> bool {
        if STAT_M2_LY0_LEAD != 0 {
            if self.m2_ly0_up {
                return true;
            }
        }
        if STAT_M2_EARLY {
            if self.m2_lead_active() && self.ppu.cycle_counter >= self.m2_early_dot() {
                return self.ppu.m2_early();
            }
        }
        if STAT_M2_PULSE == -1 {
            self.ppu.irq_mode_of() == 2
        } else if STAT_M2_PULSE == -2 {
            self.ppu.irq_mode_of() == 2 && self.ppu.cycle_counter < ((4isize >> self.memory.current_speed) as i32)
        } else {
            self.ppu.irq_mode_of() == 2 && self.ppu.cycle_counter <= self.m2_pulse_last()
        }
    }
}

knob!(M2_144_PULSE: bool = true);

impl Gb {
    #[inline]
    pub fn m2_144_within_pulse(&mut self) -> bool {
        if !M2_144_PULSE {
            true
        } else if STAT_M2_PULSE == -1 {
            true
        } else if STAT_M2_PULSE == -2 {
            self.ppu.cycle_counter < ((4isize >> self.memory.current_speed) as i32)
        } else {
            if self.cgb_enabled {
                if self.memory.current_speed != 0u8 {
                    self.ppu.cycle_counter <= CGB_M2_144_PULSE_DS as i32
                } else {
                    !CGB_LINE_END_ACTIVE && self.ppu.cycle_counter <= STAT_M2_PULSE as i32
                }
            } else {
                self.ppu.cycle_counter <= STAT_M2_PULSE as i32
            }
        }
    }

    #[inline(always)]
    pub fn m2_144_fall_dot(&mut self) -> i32 {
        if STAT_M2_PULSE == -2 {
            (4isize >> self.memory.current_speed) as i32
        } else {
            if self.cgb_enabled && self.memory.current_speed != 0u8 {
                CGB_M2_144_PULSE_DS as i32 + 1
            } else {
                STAT_M2_PULSE as i32 + 1
            }
        }
    }

    #[inline]
    pub fn m2_line144(&mut self) -> bool {
        if self.ppu.ly == 144 {
            self.m2_144_within_pulse()
        } else if self.ppu.ly == 143 {
            self.ppu.mode_flag() == 0
                && self.ppu.cycle_counter >= self.M2_144_EARLY_DOT()
                && !(CGB_LINE_END_ACTIVE && (self.stat_hold & STAT_HOLD_M2_144) == 0 && self.cgb_line_end_past())
                && (if M2_144_EARLY_DMG && M2_144_EARLY_DMG_HALT {
                    self.cgb_enabled || !self.cpu.halted
                } else {
                    self.m2_144_early_active()
                })
        } else {
            false
        }
    }
}

// ---- The LY 153 -> 0 snapback, and the comparator's blind window -----------
knob_named!(LY153_SNAP_DOT_D: isize = 5, "LY153_SNAP_DOT");
knob!(LYC153_HOLD_DS: isize = 1);
knob_named!(LYC_SETTLE_DOTS_D: isize = 4, "LYC_SETTLE_DOTS");
pub const LY153_SNAP_DOT: i32 = LY153_SNAP_DOT_D as i32;
pub const LYC_SETTLE_DOTS: i32 = LYC_SETTLE_DOTS_D as i32;
pub const LYC_RELATCH_DOT: i32 = LY153_SNAP_DOT + LYC_SETTLE_DOTS;
knob_named!(LY153_READ_SNAP_D: isize = LY153_SNAP_DOT_D, "LY153_READ_SNAP");
knob_named!(LY153_READ_SNAP_CGB_D: isize = LY153_SNAP_DOT_D + 1, "LY153_READ_SNAP_CGB");
pub const LY153_READ_SNAP: i32 = LY153_READ_SNAP_D as i32;
pub const LY153_READ_SNAP_CGB: i32 = LY153_READ_SNAP_CGB_D as i32;
pub const LY153_READ_SPLIT: bool = LY153_READ_SNAP != LY153_SNAP_DOT + 1 || LY153_READ_SNAP_CGB != LY153_SNAP_DOT + 1;

knob_named!(LY_EDGE_AND_D: isize = 1, "LY_EDGE_AND");
pub const LY_EDGE_AND: bool = LY_EDGE_AND_D != 0;

impl Gb {
    #[inline]
    pub fn ly_edge_rippling(&mut self) -> bool {
        if !LY_EDGE_AND {
            false
        } else {
            self.ppu.cycle_counter >= self.ppu.gb_line_end() - 1i32
                && (self.ppu.cycle_counter == self.ppu.gb_line_end()
                    || !(self.cgb_enabled && (self.quirks.ly_read_edge_late || self.memory.current_speed == 1u8)))
        }
    }
}

impl GbPpu {
    #[inline(never)]
    pub fn lyc_settling(&self) -> bool {
        self.mode_flag() == 1u8
            && self.ly == 0u8
            && self.cycle_counter >= LY153_SNAP_DOT
            && self.cycle_counter < LYC_RELATCH_DOT
    }
}

knob!(LYC_SRC_RELATCH_LEAD: isize = 1);
knob!(LYC_SRC_RELATCH_ADJ: isize = 1);

impl Gb {
    #[inline]
    pub fn lyc_src_relatch_dot(&mut self) -> i32 {
        if LYC_SRC_RELATCH_LEAD == 0 {
            LYC_RELATCH_DOT
        } else {
            LYC_RELATCH_DOT - (LYC_SRC_RELATCH_LEAD as i32) * ((4isize >> self.memory.current_speed) as i32)
                + LYC_SRC_RELATCH_ADJ as i32
        }
    }

    #[inline]
    pub fn lyc_settle_halt_skip(&mut self) -> bool {
        if LYC_SETTLE_HALT_SKIP { self.cpu.halted } else { false }
    }
}

knob!(M0_HALT_BLIND_DOTS: isize = 2);
knob!(CGB_M0_HALT_BLIND_DOTS: isize = 0);
knob!(CGB_M0_HALT_BLIND_DS_DOTS: isize = 0);

impl Gb {
    /// Defined only when one of the M0_HALT_BLIND knobs is > 0 in Nim.
    #[inline(never)]
    pub fn halt_m0_tail_blind(&mut self) -> bool {
        {
            let irq = &self.interrupts;
            if !(irq.lcd_stat_interrupt && irq.lcd_stat_enabled) {
                return false;
            }
            if (irq.vblank_interrupt && irq.vblank_enabled)
                || (irq.timer_interrupt && irq.timer_enabled)
                || (irq.serial_interrupt && irq.serial_enabled)
                || (irq.joypad_interrupt && irq.joypad_enabled)
            {
                return false;
            }
        }
        if !(self.ppu.lcd_enabled() && self.ppu.hblank_interrupt_enabled()) {
            return false;
        }
        if STAT_M0_LEAD_T != 0 {
            if self.ppu.irq_m0_of() != 0u8 {
                return false;
            }
        } else {
            if (self.ppu.lcd_status & 3u8) != 0u8 {
                return false;
            }
        }
        if self.ppu.coincidence_interrupt_enabled() && self.ppu.irq_ly_of() == self.lyc_sampled_of() {
            return false;
        }
        let age = if STAT_M0_LEAD_T != 0 {
            self.ppu.cycle_counter - (self.ppu.irq_chg_dot as i32)
        } else {
            self.ppu.cycle_counter - self.ppu.stat_chg_dot
        };
        let blind = if self.cgb_enabled {
            if self.memory.current_speed != 0 {
                CGB_M0_HALT_BLIND_DS_DOTS as i32
            } else {
                CGB_M0_HALT_BLIND_DOTS as i32
            }
        } else {
            (M0_HALT_BLIND_DOTS >> self.memory.current_speed) as i32
        };
        age >= 1i32 && age <= blind
    }

    #[inline(never)]
    pub fn lyc153_src_held(&mut self) -> bool {
        (self.stat_hold & STAT_LYC153_HELD) != 0
            && self.ppu.cycle_counter <= self.lyc_src_relatch_dot() + CGB_LYC153_HOLD_PAST as i32
    }

    #[inline(never)]
    pub fn stat_level_with(&mut self, en: u8, lyc: u8) -> bool {
        let settling = self.ppu.ly == 0u8 && self.ppu.lyc_settling() && !self.lyc_settle_halt_skip();
        let src_settled = if LYC_SRC_RELATCH_LEAD == 0 {
            !settling
        } else {
            !settling || self.ppu.cycle_counter >= self.lyc_src_relatch_dot()
        };
        (self.ppu.irq_ly_of() == lyc && (en & 0x40u8) != 0 && src_settled)
            || (CGB_LYC153_SRC_HOLD && settling && lyc == 153u8 && (en & 0x40u8) != 0 && self.lyc153_src_held())
            || (self.m2_source() && (en & 0x20u8) != 0)
            || ((en & 0x20u8) != 0 && self.m2_line144())
            || (self.m0_source() && (en & 0x08u8) != 0)
            || (self.irq_m1_of() == 1 && (en & 0x10u8) != 0)
    }

    /// Defined only when M2_PULSE_END_EDGE != 0 in Nim.
    #[inline(never)]
    pub fn stat_m2_pulse_settle(&mut self) {
        if self.ppu.old_stat_flag
            && self.ppu.lcd_enabled()
            && self.ppu.mode_flag() == 2u8
            && self.ppu.cycle_counter > self.m2_pulse_last()
            && !{
                let en = self.ppu.lcd_status;
                let lyc = self.lyc_sampled_of();
                self.stat_level_with(en, lyc)
            }
        {
            self.ppu.old_stat_flag = false;
        }
    }
}

knob!(LYC_DROP_LATENCY_DMG: isize = 1);
knob!(LYC_DROP_BOUNDARY_SKIP: isize = 1);

impl GbPpu {
    #[inline(always)]
    pub fn stat_write_drop_enables(&self, val: u8) -> u8 {
        (self.lcd_status & 0b1000_0111u8) | (val & 0b0111_1000u8)
    }
}

impl Gb {
    pub fn stat_drop_arm(&mut self, en: u8, lyc: u8, lat_dots: i32) {
        if !self.ppu.lcd_enabled() {
            return;
        }
        let lat = lat_dots >> self.memory.current_speed;
        let level = self.stat_level_with(en, lyc);
        if lat == 0 {
            if !level {
                self.ppu.old_stat_flag = false;
            }
        } else {
            self.ppu.stat_drop_pending = true;
            self.ppu.stat_drop_level = level;
            self.ppu.stat_drop_dot = self.ppu.cycle_counter + lat;
        }
    }

    #[inline(never)]
    pub fn stat_drop_settle(&mut self) {
        let mut elapsed = self.ppu.cycle_counter - self.ppu.stat_drop_dot;
        if elapsed < -self.ppu.gb_line_end() / 2 {
            elapsed += self.ppu.gb_line_end();
        }
        if elapsed >= (((self.stat_hold >> 2) & 1u8) as i32) {
            self.ppu.stat_drop_pending = false;
            if !self.ppu.stat_drop_level {
                self.ppu.old_stat_flag = false;
            }
        } else if self.memory.deferred_reg == 0xFF41u16 {
            let en = self.ppu.stat_write_drop_enables(self.memory.deferred_val);
            let lyc = self.lyc_sampled_of();
            self.ppu.stat_drop_level = self.stat_level_with(en, lyc);
        } else if self.memory.deferred_reg == 0xFF45u16 && !(CGB_LYC_CMP_LATCH && self.cgb_enabled) {
            let en = self.ppu.lcd_status;
            let lyc = self.memory.deferred_val;
            self.ppu.stat_drop_level = self.stat_level_with(en, lyc);
        } else {
            let en = self.ppu.lcd_status;
            let lyc = self.lyc_sampled_of();
            self.ppu.stat_drop_level = self.stat_level_with(en, lyc);
        }
    }
}
