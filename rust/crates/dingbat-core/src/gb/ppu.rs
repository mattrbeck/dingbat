//! Port of `src/dingbat/gb/ppu.nim` up to `ppu_handle_stat_interrupt`
//! (the rest is in ppu_b.rs).

use super::*;

#[cfg(feature = "test_harness")]
use std::cell::{Cell, RefCell};

/// A knob whose `-d:` name differs from the const's (Nim `{.intdefine: "NAME".}`).
macro_rules! knob_named {
    ($name:ident : $t:ty = $d:expr, $env:literal) => {
        pub const $name: $t =
            $crate::nim::knob_i(option_env!(concat!("DINGBAT_", $env)), ($d) as i64) as $t;
    };
}

knob!(LCD_ON_HEAD_START: i32 = 5);
knob!(LYC_JUST_CHANGED_HOLD_DS: isize = 2);

knob!(CGB_BOOT_PHASE: isize = 165);

knob!(CGB_COMPAT_BOOT_PHASE: isize = 2177);

knob!(DMG_BOOT_PHASE: isize = 397);

#[inline(always)]
pub fn irq_mode_of(ppu: &GbPpu) -> u8 {
    if STAT_IRQ_SPLIT {
        if STAT_IRQ_LEAD != 0 { ppu.irq_mode } else { mode_flag(ppu) }
    } else {
        mode_flag(ppu)
    }
}

#[inline(always)]
pub fn irq_m0_of(ppu: &GbPpu) -> u8 {
    if STAT_IRQ_SPLIT {
        if STAT_IRQ_LEAD != 0 || STAT_M0_LEAD_T != 0 { ppu.irq_mode } else { mode_flag(ppu) }
    } else {
        mode_flag(ppu)
    }
}

#[inline(always)]
pub fn irq_m1_of(gb: &mut Gb) -> u8 {
    if STAT_IRQ_SPLIT {
        if STAT_IRQ_LEAD != 0 {
            gb.ppu.irq_mode
        } else if STAT_M1_LEAD != 0 {
            if gb.m1_early { 1u8 } else { mode_flag(&gb.ppu) }
        } else {
            mode_flag(&gb.ppu)
        }
    } else {
        mode_flag(&gb.ppu)
    }
}

#[inline(always)]
pub fn irq_ly_of(ppu: &GbPpu) -> u8 {
    if STAT_IRQ_SPLIT {
        if STAT_IRQ_LEAD != 0 || STAT_LYC_LEAD != 0 || STAT_LYC_LY_LEAD_ANY {
            ppu.irq_ly
        } else {
            ppu.ly
        }
    } else {
        ppu.ly
    }
}

#[inline(always)]
pub fn lyc_sampled_of(gb: &mut Gb) -> u8 {
    if CGB_LYC_CMP_LATCH { gb.lyc_sampled } else { gb.ppu.lyc }
}

#[inline(always)]
pub fn gb_line_end(ppu: &GbPpu) -> i32 {
    if !LCD_ON_TRIM_ANY {
        456i32
    } else {
        match ppu.lcdon_lines {
            2u8 => 456i32 - LCD_ON_LINE0_TRIM,
            1u8 => 456i32 - LCD_ON_LINE1_TRIM,
            _ => 456i32,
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
    let mut result = GbPpu {
        lcd_control: 0x00,
        lcd_status: 0x80,
        first_line: true,
        current_window_line: 0,
        ..GbPpu::default()
    };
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

/// Nim `skip_boot(ppu: GbPpu; gb: GB)`. PORT: suffixed `_ppu`; the cpu,
/// memory and timer overloads take the same machine.
pub fn skip_boot_ppu(gb: &mut Gb) {
    gb.ppu.window_trigger = false;
    gb.ppu.win_check_dot = -1;
    gb.ppu.win_check_dot2 = -1;
    gb.ppu.win_check_wr = 0;
    gb.ppu.wy_cmp = gb.ppu.wy;
    if CGB_LYC_CMP_LATCH {
        gb.lyc_land_left = -1;
        gb.lyc_sampled = gb.ppu.lyc;
    }
    gb.ppu.current_window_line = -1;
    write_boot_logo(&gb.cartridge.rom, &mut gb.ppu.vram[0]);
    for i in 0..POST_BOOT_RA_TILE.len() {
        gb.ppu.vram[0][0x190 + i] = POST_BOOT_RA_TILE[i];
    }
    if !gb.cgb_enabled
        || (gb.cgb_flag == cgbNone && {
            let s = nintendo_title_sum(&gb.cartridge.rom);
            s == 0x43u8 || s == 0x58u8
        })
    {
        gb.ppu.vram[0][0x1910] = 0x19;
        for i in 0..12usize {
            gb.ppu.vram[0][0x1904 + i] = (0x01 + i) as u8;
            gb.ppu.vram[0][0x1924 + i] = (0x0D + i) as u8;
        }
    }
    if gb.cgb_enabled {
        let phase = if gb.cgb_flag == cgbNone && gb.boot_model == bmCgbABCDE {
            CGB_COMPAT_BOOT_PHASE
        } else {
            CGB_BOOT_PHASE
        };
        gb.ppu.ly = (144 + phase / 456) as u8;
        gb.ppu.cycle_counter = (phase % 456) as i32;
        gb.ppu.lcd_status = (gb.ppu.lcd_status & !3u8) | 1u8;
        if gb.ppu.ly != gb.ppu.lyc {
            gb.ppu.lcd_status = gb.ppu.lcd_status & !0x04u8;
        }
        if STAT_IRQ_SPLIT {
            gb.ppu.irq_mode = 1;
            gb.ppu.irq_ly = gb.ppu.ly;
        }
        gb.ppu.first_line = false;
        if LCD_ON_TRIM_ANY {
            gb.ppu.lcdon_lines = 0;
        }
        gb.ppu.hdma_src = 0xD430u16;
        gb.ppu.hdma_dst = 0x99D0u16;
        if !gb.cgb_native {
            for i in 0..4usize {
                pram_store_u16(&mut gb.ppu.pram, i * 2, CGB_COMPAT_BG_COLORS[i]);
                pram_store_u16(&mut gb.ppu.obj_pram, i * 2, CGB_COMPAT_OBJ_COLORS[i]);
                pram_store_u16(&mut gb.ppu.obj_pram, 8 + i * 2, CGB_COMPAT_OBJ_COLORS[i]);
            }
        } else {
            for i in 0..gb.ppu.pram.len() {
                gb.ppu.pram[i] = if (i & 1) == 0 { 0xFFu8 } else { 0x7Fu8 };
            }
            for i in 0..gb.ppu.obj_pram.len() {
                gb.ppu.obj_pram[i] = 0xFF;
            }
        }
    } else if gb.boot_model == bmDmgABC || gb.boot_model == bmMgb {
        gb.ppu.ly = 0;
        gb.ppu.cycle_counter = DMG_BOOT_PHASE as i32;
        gb.ppu.lcd_status = (gb.ppu.lcd_status & !3u8) | 1u8;
        if STAT_IRQ_SPLIT {
            gb.ppu.irq_mode = 1;
            gb.ppu.irq_ly = gb.ppu.ly;
        }
        gb.ppu.first_line = false;
        if LCD_ON_TRIM_ANY {
            gb.ppu.lcdon_lines = 0;
        }
    } else if gb.boot_model == bmDmg0 {
        const phase: isize = 624;
        gb.ppu.ly = (144 + phase / 456) as u8;
        gb.ppu.cycle_counter = (phase % 456) as i32;
        gb.ppu.lcd_status = (gb.ppu.lcd_status & !3u8) | 1u8;
        if STAT_IRQ_SPLIT {
            gb.ppu.irq_mode = 1;
            gb.ppu.irq_ly = gb.ppu.ly;
        }
        gb.ppu.first_line = false;
        if LCD_ON_TRIM_ANY {
            gb.ppu.lcdon_lines = 0;
        }
    }
}

pub const LY_JUST_CHANGED: u8 = 0x80u8;

// ---- LCDC helpers ----
#[inline]
pub fn lcd_enabled(ppu: &GbPpu) -> bool {
    (ppu.lcd_control & 0x80) != 0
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

pub fn ppu_blank_frame(gb: &mut Gb) {
    fifo_sync(gb);
    let blank = if gb.cgb_enabled { 0x7FFFu16 } else { DMG_COLORS[0] };
    for i in 0..gb.ppu.framebuffer.len() {
        gb.ppu.framebuffer[i] = blank;
    }
    gb.ppu.panel_blank = true;
    gb.ppu.frame = true;
    gb.ppu.dots_since_frame = 0;
}

#[inline]
pub fn lcd_off_frame(gb: &mut Gb) {
    if gb.ppu.dots_since_frame >= DOTS_PER_FRAME as i32 {
        #[cfg(feature = "gb_dot_counter")]
        gb_frame_lcd_off.set(gb_frame_lcd_off.get() + 1);
        if gb.sgb.is_some() {
            gb.ppu.frame = true;
            gb.ppu.dots_since_frame = 0;
        } else {
            ppu_blank_frame(gb);
        }
    }
}

#[inline]
pub fn window_tile_map(ppu: &GbPpu) -> u8 {
    ppu.lcd_control & 0x40
}

#[inline]
pub fn window_enabled(ppu: &GbPpu) -> bool {
    (ppu.lcd_control & 0x20) != 0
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

/// Nim template; `skip` defaults to 0 there.
#[inline(always)]
pub fn mixer_write_repaint(gb: &mut Gb, back: i32, latency: i32, skip: i32) {
    if MIXER_DOT_LAG != 0 {
        let n = back - latency;
        if n > 0 {
            fifo_recompose_last(gb, n, skip);
        }
    }
}

#[inline]
pub fn bg_window_tile_data(ppu: &GbPpu) -> u8 {
    ppu.lcd_control & 0x10
}

#[inline]
pub fn bg_tile_map(ppu: &GbPpu) -> u8 {
    ppu.lcd_control & 0x08
}

#[inline]
pub fn sprite_height(ppu: &GbPpu) -> isize {
    if (ppu.lcd_control & 0x04) != 0 { 16 } else { 8 }
}

#[inline]
pub fn obj_height_at(ppu: &GbPpu, dot: i32) -> isize {
    let mut b = ppu.lcd_control & 0x04u8;
    if ppu.lcdc2_flip[0] > dot {
        b = b ^ 0x04u8;
        if ppu.lcdc2_flip[1] > dot {
            b = b ^ 0x04u8;
        }
    }
    if b != 0 { 16 } else { 8 }
}

#[inline]
pub fn sprite_enabled(ppu: &GbPpu) -> bool {
    (ppu.lcd_control & 0x02) != 0
}

#[inline]
pub fn bg_display(ppu: &GbPpu) -> bool {
    (ppu.lcd_control & 0x01) != 0
}

// ---- CPU access windows for VRAM and OAM ----
knob!(VRAM_READ_LIVE_LOCK: isize = 2);

knob!(LCD_ON_LINE0_LOCK_LEAD: i32 = 2);

knob!(VRAM_READ_M0_OPEN_DOTS: isize = 2);
knob!(VRAM_READ_M0_OPEN_DOTS_DS: isize = 3);

#[inline(always)]
pub fn lcdon_latched_mode(ppu: &GbPpu, ds: bool) -> u8 {
    let mut m = ppu.read_mode & 3u8;
    if LCD_ON_LINE0_LOCK_LEAD != 0 {
        if ppu.first_line
            && m != 3u8
            && ppu.stat_prev_mode == 3u8
            && (ppu.lcd_status & 3u8) == 0u8
            && ppu.cycle_counter - ppu.stat_chg_dot
                < (if ds { 2i32 } else { 4i32 }) + 1 + LCD_ON_LINE0_LOCK_LEAD
        {
            m = 3u8;
        }
    }
    m
}

knob!(VRAM_READ_CGB_M3_EDGE_SS: isize = 4);
knob!(VRAM_WRITE_CGB_M3_EDGE_SS: isize = 80);

/// Nim defaults: `cgb = false; ds = false`.
#[inline]
pub fn cpu_vram_open(ppu: &GbPpu, is_write: bool, cgb: bool, ds: bool) -> bool {
    if !lcd_enabled(ppu) {
        return true;
    }
    if is_write {
        if VRAM_WRITE_LINE0_CGB_GRACE != 0 {
            if cgb
                && ppu.first_line
                && (ppu.lcd_status & 3u8) == 3u8
                && ppu.stat_prev_mode == 2u8
                && ppu.cycle_counter - ppu.stat_chg_dot < (if ds { 2i32 } else { 4i32 }) + 1
            {
                return true;
            }
        }
        if VRAM_WRITE_LINE0_OPEN_LEAD != 0 && LCD_ON_LINE0_LOCK_LEAD != 0 {
            if cgb
                && ppu.first_line
                && (ppu.lcd_status & 3u8) == 0u8
                && ppu.stat_prev_mode == 3u8
                && ppu.cycle_counter - ppu.stat_chg_dot < LCD_ON_LINE0_LOCK_LEAD
            {
                return false;
            }
        }
        if VRAM_WRITE_CGB_M3_EDGE_SS != 0 {
            if cgb
                && !ds
                && !ppu.first_line
                && (ppu.lcd_status & 3u8) == 2u8
                && ppu.cycle_counter >= VRAM_WRITE_CGB_M3_EDGE_SS as i32
            {
                return false;
            }
        }
        return (ppu.lcd_status & 3u8) != 3;
    }
    if lcdon_latched_mode(ppu, ds) == 3 {
        if VRAM_READ_M0_OPEN_DOTS != 0 || VRAM_READ_M0_OPEN_DOTS_DS != 0 {
            let mut want = if ds {
                VRAM_READ_M0_OPEN_DOTS_DS as i32
            } else {
                VRAM_READ_M0_OPEN_DOTS as i32
            };
            if LCD_ON_LINE0_LOCK_LEAD != 0 {
                if ppu.first_line {
                    want += LCD_ON_LINE0_LOCK_LEAD;
                }
            }
            if want != 0
                && (ppu.lcd_status & 3u8) == 0u8
                && ppu.stat_prev_mode == 3u8
                && ppu.cycle_counter - ppu.stat_chg_dot >= want
            {
                return true;
            }
        }
        if LCD_ON_LINE0_LOCK_LEAD != 0 && VRAM_READ_LIVE_LOCK != 0 {
            if cgb
                && ppu.first_line
                && (ppu.lcd_status & 3u8) == 3u8
                && ppu.stat_prev_mode == 2u8
                && ppu.cycle_counter - ppu.stat_chg_dot
                    < (if ds { 2i32 } else { 4i32 }) + 1 + LCD_ON_LINE0_LOCK_LEAD
            {
                return true;
            }
        }
        return false;
    }
    if ppu.first_line {
        return true;
    }
    if VRAM_READ_CGB_M3_EDGE_SS != 0 {
        if cgb
            && !ds
            && (ppu.lcd_status & 3u8) == 3u8
            && ppu.stat_prev_mode == 2u8
            && ppu.cycle_counter - ppu.stat_chg_dot >= VRAM_READ_CGB_M3_EDGE_SS as i32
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
        (ppu.lcd_status & 3u8) != 3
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

#[inline(never)]
pub fn cpu_cram_open_dots(gb: &mut Gb, is_write: bool) -> bool {
    let ds = gb.memory.current_speed != 0;
    let at = if is_write {
        gb.ppu.cycle_counter
    } else {
        gb.ppu.cycle_counter - (if ds { 2i32 } else { 4i32 })
    };
    let m = gb.ppu.lcd_status & 3u8;
    let since = at - gb.ppu.stat_chg_dot;
    if m == 3u8 {
        let mut on = if ds { CRAM_LOCK_ON_LAT_DS as i32 } else { CRAM_LOCK_ON_LAT as i32 };
        if gb.ppu.first_line {
            on += if ds && CRAM_LOCK_LINE0_EXTRA_DS >= 0 {
                CRAM_LOCK_LINE0_EXTRA_DS as i32
            } else {
                CRAM_LOCK_LINE0_EXTRA as i32
            };
        }
        return since < on;
    }
    if m == 0u8 && gb.ppu.stat_prev_mode == 3u8 {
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
pub fn cpu_cram_open(gb: &mut Gb, is_write: bool) -> bool {
    if !lcd_enabled(&gb.ppu) {
        return true;
    }
    if CRAM_LOCK_DOTS {
        return cpu_cram_open_dots(gb, is_write);
    }
    if is_write {
        if CRAM_LOCK_W == 0 {
            if gb.ppu.first_line {
                return true;
            }
            return (gb.ppu.lcd_status & 3u8) != 3;
        } else if CRAM_LOCK_W == 1 {
            return (gb.ppu.read_mode & 3u8) != 3;
        } else {
            return !((gb.ppu.read_mode & 3u8) == 3 && (gb.ppu.lcd_status & 3u8) == 3);
        }
    }
    if CRAM_LOCK_R == 0 {
        if (gb.ppu.read_mode & 3u8) == 3 {
            return false;
        }
        if gb.ppu.first_line {
            return true;
        }
        (gb.ppu.lcd_status & 3u8) != 3
    } else if CRAM_LOCK_R == 1 {
        (gb.ppu.read_mode & 3u8) != 3
    } else if CRAM_LOCK_R == 3 {
        if gb.ppu.first_line {
            return true;
        }
        (gb.ppu.read_mode & 3u8) != 3
    } else {
        (gb.ppu.lcd_status & 3u8) != 3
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

/// Nim defaults: `mcycle_dots = 0; open_late = false; ds = false; cgb = true`.
#[inline]
pub fn cpu_oam_open(
    ppu: &GbPpu,
    is_write: bool,
    mcycle_dots: i32,
    open_late: bool,
    ds: bool,
    cgb: bool,
) -> bool {
    if !lcd_enabled(ppu) {
        return true;
    }
    let live = ppu.lcd_status & 3u8;
    if is_write {
        // PORT: dropped when defined(gb_oamw_trace)
        let open_lag = if ds {
            OAM_WRITE_OPEN_LAG_DOTS_DS as i32
        } else {
            OAM_WRITE_OPEN_LAG_DOTS as i32
        };
        let close_lag = if ds {
            OAM_WRITE_CLOSE_LAG_DOTS_DS as i32
        } else {
            OAM_WRITE_CLOSE_LAG_DOTS as i32
        };
        if live == 3 {
            if OAM_WRITE_M3_GAP_DOTS_DMG != 0 {
                if !cgb
                    && ppu.stat_prev_mode == 2u8
                    && ppu.cycle_counter - ppu.stat_chg_dot < OAM_WRITE_M3_GAP_DOTS_DMG as i32
                {
                    return true;
                }
            }
            if close_lag != 0
                && cgb
                && ppu.first_line
                && ppu.stat_prev_mode == 2u8
                && ppu.cycle_counter - ppu.stat_chg_dot < close_lag
            {
                return true;
            }
            return false;
        }
        if open_lag != 0 || LCD_ON_LINE0_LOCK_LEAD != 0 {
            if live == 0u8 && ppu.stat_prev_mode == 3u8 {
                let mut want = open_lag;
                if LCD_ON_LINE0_LOCK_LEAD != 0 {
                    if ppu.first_line {
                        want += LCD_ON_LINE0_LOCK_LEAD;
                    }
                }
                if ppu.cycle_counter - ppu.stat_chg_dot < want {
                    return false;
                }
            }
        }
        if ppu.first_line {
            return true;
        }
        if OAM_WRITE_M2_TAIL != 0 {
            if live == 2 {
                if OAM_WRITE_M2_LAG_DOTS_DMG != 0 {
                    if !cgb && ppu.cycle_counter < OAM_WRITE_M2_LAG_DOTS_DMG as i32 {
                        return true;
                    }
                }
                return ppu.cycle_counter + mcycle_dots > 80;
            }
            return true;
        } else {
            return live != 2;
        }
    }
    let lag = lcdon_latched_mode(ppu, ds);
    // PORT: dropped when defined(gb_oamr_trace)
    if lag == 3 {
        if OAM_READ_M3_CLOSE_DOTS != 0 {
            if ppu.first_line
                && live == 3u8
                && ppu.stat_prev_mode == 2u8
                && ppu.cycle_counter - ppu.stat_chg_dot < OAM_READ_M3_CLOSE_DOTS
            {
                return true;
            }
        }
        if OAM_READ_M0_OPEN_DOTS != 0 || OAM_READ_M0_OPEN_DOTS_DS != 0 {
            let mut want = (if ds {
                OAM_READ_M0_OPEN_DOTS_DS as i32
            } else {
                OAM_READ_M0_OPEN_DOTS as i32
            }) + (open_late as i32);
            if LCD_ON_LINE0_LOCK_LEAD != 0 {
                if ppu.first_line {
                    want += LCD_ON_LINE0_LOCK_LEAD;
                }
            }
            if live == 0u8
                && ppu.stat_prev_mode == 3u8
                && ppu.cycle_counter - ppu.stat_chg_dot >= want
            {
                return true;
            }
        }
        return false;
    }
    if ppu.first_line {
        return true;
    }
    if OAM_READ_M2_LAG_DOTS_DS != 0 {
        if ds
            && !open_late
            && live == 2u8
            && lag != 2u8
            && ppu.cycle_counter < OAM_READ_M2_LAG_DOTS_DS as i32
        {
            return true;
        }
    }
    lag != 2 && live != 2 && live != 3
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

#[inline]
pub fn oam_copy_row(ppu: &mut GbPpu, dst: isize, src: isize) {
    if dst != src {
        for i in 0..=7isize {
            ppu.sprite_table[((dst << 3) + i) as usize] = ppu.sprite_table[((src << 3) + i) as usize];
        }
    }
}

pub fn oam_bug_write_corrupt(ppu: &mut GbPpu, row: isize) {
    for i in 0..=1isize {
        oam_byte!(ppu, row, 0isize, i) = oam_maj(
            oam_byte!(ppu, row, 0isize, i),
            oam_byte!(ppu, row - 1, 0isize, i),
            oam_byte!(ppu, row - 1, 2isize, i),
        );
    }
    for i in 2..=7isize {
        ppu.sprite_table[((row << 3) + i) as usize] = ppu.sprite_table[(((row - 1) << 3) + i) as usize];
    }
}

pub fn oam_bug_read_corrupt(ppu: &mut GbPpu, row: isize) {
    let pre = row - 1;
    if (row & 1) != 0 {
        for i in 0..=1isize {
            let v = oam_byte!(ppu, pre, 0isize, i)
                | (oam_byte!(ppu, row, 0isize, i) & oam_byte!(ppu, pre, 2isize, i));
            oam_byte!(ppu, pre, 0isize, i) = v;
        }
        oam_copy_row(ppu, row, pre);
    } else {
        for i in 0..=1isize {
            let a = oam_byte!(ppu, row - 2, 0isize, i);
            let b = oam_byte!(ppu, pre, 0isize, i);
            let c = oam_byte!(ppu, row, 0isize, i);
            let d = oam_byte!(ppu, pre, 2isize, i);
            oam_byte!(ppu, pre, 0isize, i) = (b & (a | c | d)) | (a & c & d);
        }
        oam_copy_row(ppu, row, pre);
        oam_copy_row(ppu, pre & !1, pre);
        oam_copy_row(ppu, pre & !3, pre);
        oam_copy_row(ppu, pre & row, pre);
    }
}

pub fn oam_bug_scan_start(ppu: &mut GbPpu, address: u16, kind: OamBugKind, val: u8) {
    let x = ((address & 0xFF) as isize) >> 3;
    if x >= 20 {
        return;
    }
    let k = ((address >> 1) as isize) & 3;
    let mut xr = [0u8; 8];
    for i in 0..=7isize {
        xr[i as usize] = ppu.sprite_table[((x << 3) + i) as usize];
    }
    if kind == obWrite {
        xr[((k << 1) + ((address & 1) as isize)) as usize] = val;
    }
    for i in 0..=1isize {
        oam_byte!(ppu, 0isize, 0isize, i) =
            oam_maj(oam_byte!(ppu, 0isize, 0isize, i), xr[i as usize], xr[((k << 1) + i) as usize]);
    }
    for i in 2..=7usize {
        ppu.sprite_table[i] = xr[i];
    }
}

pub fn oam_bug_scan_end(ppu: &mut GbPpu, address: u16, kind: OamBugKind) {
    let x = ((address & 0xFF) as isize) >> 3;
    if x >= 20 {
        return;
    }
    let k = ((address >> 1) as isize) & 3;
    let mut v = [0u8; 2];
    let mut w2 = [0u8; 2];
    for i in 0..=1isize {
        let a = oam_byte!(ppu, x, k, i);
        let b = oam_byte!(ppu, 19isize, k, i);
        let c = oam_byte!(ppu, 19isize, 2isize, i);
        v[i as usize] = if kind == obRead && k == 3 { b | (a & c) } else { oam_maj(a, b, c) };
        w2[i as usize] = if kind == obWrite && k == 3 {
            oam_maj(oam_byte!(ppu, x, 2isize, i), c, v[i as usize])
        } else {
            c
        };
    }
    oam_copy_row(ppu, x, 19);
    for i in 0..=1isize {
        oam_byte!(ppu, x, 2isize, i) = w2[i as usize];
        oam_byte!(ppu, x, k, i) = v[i as usize];
        if kind == obRead {
            oam_byte!(ppu, 19isize, k, i) = v[i as usize];
        }
    }
}

/// Nim default: `val = 0`.
#[inline(never)]
pub fn oam_bug_access(gb: &mut Gb, kind: OamBugKind, address: u16, val: u8) {
    if gb.boot_model == bmCgb0 || gb.boot_model == bmCgbABCDE || gb.boot_model == bmAgb {
        return;
    }
    if !lcd_enabled(&gb.ppu) {
        return;
    }
    let mode = gb.ppu.lcd_status & 3u8;
    // PORT: dropped when defined(gb_oam_trace)
    if mode == 2u8 {
        if gb.ppu.first_line {
            return;
        }
        let row = ((gb.ppu.cycle_counter as isize) + 3) >> 2;
        if row <= 0 || row > 20 {
            return;
        }
        fifo_oam_bus_taken(gb);
        if row == 20 {
            if kind != obIdu {
                oam_bug_scan_end(&mut gb.ppu, address, kind);
            }
        } else if kind == obRead {
            oam_bug_read_corrupt(&mut gb.ppu, row);
        } else {
            oam_bug_write_corrupt(&mut gb.ppu, row);
        }
    } else if kind != obIdu
        && gb.ppu.cycle_counter + 4i32 > gb_line_end(&gb.ppu)
        && ((mode == 0u8 && gb.ppu.ly < 143u8) || (mode == 1u8 && gb.ppu.ly == 0u8))
    {
        oam_bug_scan_start(&mut gb.ppu, address, kind, val);
    }
}

#[inline(always)]
pub fn oam_bug_if(gb: &mut Gb, address: u16, kind: OamBugKind) {
    if (address & 0xFF00u16) == 0xFE00u16 {
        oam_bug_access(gb, kind, address, 0);
    }
}

// ---- STAT helpers ----
#[inline]
pub fn coincidence_interrupt_enabled(ppu: &GbPpu) -> bool {
    (ppu.lcd_status & 0x40) != 0
}
#[inline]
pub fn oam_interrupt_enabled(ppu: &GbPpu) -> bool {
    (ppu.lcd_status & 0x20) != 0
}
#[inline]
pub fn vblank_stat_enabled(ppu: &GbPpu) -> bool {
    (ppu.lcd_status & 0x10) != 0
}
#[inline]
pub fn hblank_interrupt_enabled(ppu: &GbPpu) -> bool {
    (ppu.lcd_status & 0x08) != 0
}

/// Defined only when STAT_ENABLE_EARLY in Nim.
#[inline(never)]
pub fn stat_enables_leading(gb: &mut Gb) -> u8 {
    let lat = (if gb.cgb_enabled { CGB_STAT_ENABLE_LATENCY } else { STAT_ENABLE_LATENCY }) as i32
        >> gb.memory.current_speed;
    let mut elapsed = gb.ppu.cycle_counter - (gb.ppu.stat_wr_dot as i32);
    if elapsed < 0 {
        elapsed += gb_line_end(&gb.ppu);
    }
    if elapsed >= lat + (((gb.stat_hold >> 2) & 1u8) as i32) {
        (gb.ppu.lcd_status & 0b1000_0111u8) | (gb.memory.deferred_val & 0b0111_1000u8)
    } else {
        gb.ppu.lcd_status
    }
}

#[inline(always)]
pub fn stat_enables_now(gb: &mut Gb) -> u8 {
    if STAT_ENABLE_EARLY {
        if gb.memory.deferred_reg == 0xFF41u16 {
            stat_enables_leading(gb)
        } else {
            gb.ppu.lcd_status
        }
    } else {
        gb.ppu.lcd_status
    }
}

#[inline]
pub fn coincidence_flag(ppu: &GbPpu) -> bool {
    (ppu.lcd_status & 0x04) != 0
}
/// Nim `coincidence_flag=`.
#[inline]
pub fn set_coincidence_flag(ppu: &mut GbPpu, on: bool) {
    if on {
        ppu.lcd_status = ppu.lcd_status | 0x04;
    } else {
        ppu.lcd_status = ppu.lcd_status & !0x04u8;
    }
}
#[inline]
pub fn mode_flag(ppu: &GbPpu) -> u8 {
    ppu.lcd_status & 0x03
}

knob_named!(STAT_M0_LEAD_DS_D: isize = 0, "STAT_M0_LEAD_DS");
pub const STAT_M0_LEAD_DS: i32 = STAT_M0_LEAD_DS_D as i32;

#[inline]
pub fn stat_irq_lead(gb: &mut Gb) -> i32 {
    if STAT_IRQ_SPLIT {
        (STAT_DOMAIN_LEAD as i32) * ((4isize >> gb.memory.current_speed) as i32)
            + (if gb.memory.current_speed == 1u8 { STAT_M0_LEAD_DS } else { STAT_M0_LEAD_T as i32 })
    } else {
        0i32
    }
}
const _: () = assert!(
    STAT_M0_LEAD_T == 0 || (STAT_IRQ_LEAD == 0 && STAT_LYC_LEAD == 0),
    "STAT_M0_LEAD_T shares the irq domain's one lead: it cannot ride with STAT_IRQ_LEAD or STAT_LYC_LEAD"
);

knob!(LCD_ON_STAT_READ_LAG: i32 = 2);

#[inline(never)]
pub fn stat_m0_tail(gb: &mut Gb) -> i32 {
    if (gb.ppu.lcd_status & 3u8) != 0u8 || gb.ppu.stat_prev_mode != 3u8 {
        return 0i32;
    }
    let mut tail = if gb.cgb_enabled {
        STAT_M0_FIELD_TAIL_CGB as i32
    } else {
        STAT_M0_FIELD_TAIL as i32
    };
    if STAT_M0_TAIL_SPEED_SCALED {
        tail = tail >> gb.memory.current_speed;
    }
    if STAT_M0_TAIL_ANY && STAT_M0_FIELD_TAIL_ABSORB {
        tail = core::cmp::max(0i32, tail - gb.ppu.obj_dots_line);
    }
    if STAT_M0_TAIL_MAX_MC != 0 {
        let io_mc = match gb.cpu.cur_opcode {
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

knob!(STAT_READ_M1_LAG: isize = 1);
knob!(STAT_READ_M23_LEAD_DS: isize = 1);
knob!(STAT_M2_DMA_READS_0: isize = 1);

#[inline]
pub fn stat_read_mode(gb: &mut Gb) -> u8 {
    let mut t = STAT_READ_SAMPLE as i32
        + (STAT_READ_SAMPLE_DS_ADD as i32) * (gb.memory.current_speed as i32);
    if LCD_ON_STAT_READ_LAG != 0 {
        if gb.ppu.first_line {
            t += LCD_ON_STAT_READ_LAG;
        }
    }
    if STAT_M0_TAIL_ANY {
        t += stat_m0_tail(gb);
    }
    if STAT_READ_M23_LEAD_DS != 0 {
        if gb.memory.current_speed != 0u8 && (gb.ppu.lcd_status & 2u8) != 0u8 {
            t -= STAT_READ_M23_LEAD_DS as i32;
        }
    }
    if STAT_READ_M1_LAG != 0 {
        if (gb.ppu.lcd_status & 3u8) == 1u8
            && gb.ppu.ly == 144u8
            && gb.memory.current_speed == 0u8
        {
            t += STAT_READ_M1_LAG as i32;
        }
    }
    if gb.ppu.cycle_counter - gb.ppu.stat_chg_dot < t {
        gb.ppu.stat_prev_mode
    } else {
        gb.ppu.lcd_status & 3u8
    }
}

pub const M2_144_EARLY_DOT_SS: i32 = 452i32;
knob_named!(M2_144_EARLY_DOT_DS_D: isize = 454, "M2_144_EARLY_DOT_DS");
pub const M2_144_EARLY_DOT_DS: i32 = M2_144_EARLY_DOT_DS_D as i32;

/// Nim template `M2_144_EARLY_DOT` (no parameters; it reads the caller's
/// `gb`). PORT: a function of `gb`, keeping the Nim name.
#[inline(always)]
pub fn M2_144_EARLY_DOT(gb: &mut Gb) -> i32 {
    if gb.memory.current_speed != 0u8 { M2_144_EARLY_DOT_DS } else { M2_144_EARLY_DOT_SS }
}

knob!(M2_144_EARLY_DMG: bool = true);

knob!(M2_144_EARLY_DMG_HALT: bool = true);

#[inline(always)]
pub fn m2_144_early_active(gb: &mut Gb) -> bool {
    if M2_144_EARLY_DMG { true } else { gb.cgb_enabled }
}

knob!(STAT_M2_PULSE: isize = 3);

knob!(STAT_M2_LEAD: isize = 1);
knob!(STAT_M2_EARLY_LY0: bool = false);
knob!(STAT_M2_LY0_LEAD: isize = 1);
knob!(STAT_M2_LEAD_CGB: isize = 0);
pub const STAT_M2_EARLY: bool = STAT_M2_LEAD != 0 || STAT_M2_LEAD_CGB != 0;

#[inline(always)]
pub fn m2_lead_console_cgb(gb: &mut Gb) -> bool {
    gb.cgb_enabled
}

#[inline(always)]
pub fn m2_lead_mcycles(gb: &mut Gb) -> i32 {
    if STAT_M2_LEAD_CGB == 0 {
        STAT_M2_LEAD as i32
    } else {
        STAT_M2_LEAD as i32
            + (if m2_lead_console_cgb(gb) { STAT_M2_LEAD_CGB as i32 } else { 0i32 })
    }
}

#[inline(always)]
pub fn m2_early_dot(gb: &mut Gb) -> i32 {
    gb_line_end(&gb.ppu) - m2_lead_mcycles(gb) * ((4isize >> gb.memory.current_speed) as i32)
}

knob!(M2_PULSE_END_EDGE: isize = 1);

#[inline]
pub fn m2_early(ppu: &GbPpu) -> bool {
    let m = ppu.lcd_status & 3u8;
    (m == 0u8 && ppu.ly < 143u8) || (STAT_M2_EARLY_LY0 && m == 1u8 && ppu.ly == 0u8)
}

#[inline(always)]
pub fn m2_lead_active(gb: &mut Gb) -> bool {
    if STAT_M2_LEAD != 0 {
        true
    } else if STAT_M2_LEAD_CGB != 0 {
        m2_lead_console_cgb(gb)
    } else {
        false
    }
}

#[inline(always)]
pub fn m2_early_stop(gb: &mut Gb) -> bool {
    if STAT_M2_EARLY { m2_lead_active(gb) && m2_early(&gb.ppu) } else { false }
}

pub const CGB_LINE_END_ACTIVE: bool = CGB_LINE_END_STEPS && STAT_LYC_LY_LEAD_DOTS != 0;

#[inline(always)]
pub fn cgb_line_end_past(gb: &mut Gb) -> bool {
    gb.cgb_enabled
        && gb.memory.current_speed == 0u8
        && gb.ppu.cycle_counter >= gb_line_end(&gb.ppu) - STAT_LYC_LY_LEAD_DOTS as i32
}

#[inline(always)]
pub fn m0_source(gb: &mut Gb) -> bool {
    if CGB_LINE_END_ACTIVE || CGB_M0_FALL_DS_FIRST {
        irq_m0_of(&gb.ppu) == 0
            && (gb.stat_hold & STAT_M0_GONE) == 0
            && !(CGB_LINE_END_ACTIVE
                && (gb.stat_hold & STAT_HOLD_M0) == 0
                && gb.cgb_enabled
                && gb.memory.current_speed == 0u8
                && (gb.ppu.cycle_counter >= gb_line_end(&gb.ppu) - STAT_LYC_LY_LEAD_DOTS as i32
                    || gb.ppu.ly == 144u8))
    } else {
        irq_m0_of(&gb.ppu) == 0
    }
}

#[inline(always)]
pub fn m2_pulse_last(gb: &mut Gb) -> i32 {
    if gb.cgb_enabled && gb.memory.current_speed == 0u8 {
        CGB_M2_PULSE_SS as i32
    } else {
        STAT_M2_PULSE as i32
    }
}

#[inline]
pub fn m2_source(gb: &mut Gb) -> bool {
    if STAT_M2_LY0_LEAD != 0 {
        if gb.m2_ly0_up {
            return true;
        }
    }
    if STAT_M2_EARLY {
        if m2_lead_active(gb) && gb.ppu.cycle_counter >= m2_early_dot(gb) {
            return m2_early(&gb.ppu);
        }
    }
    if STAT_M2_PULSE == -1 {
        irq_mode_of(&gb.ppu) == 2
    } else if STAT_M2_PULSE == -2 {
        irq_mode_of(&gb.ppu) == 2
            && gb.ppu.cycle_counter < ((4isize >> gb.memory.current_speed) as i32)
    } else {
        irq_mode_of(&gb.ppu) == 2 && gb.ppu.cycle_counter <= m2_pulse_last(gb)
    }
}

knob!(M2_144_PULSE: bool = true);

#[inline]
pub fn m2_144_within_pulse(gb: &mut Gb) -> bool {
    if !M2_144_PULSE {
        true
    } else if STAT_M2_PULSE == -1 {
        true
    } else if STAT_M2_PULSE == -2 {
        gb.ppu.cycle_counter < ((4isize >> gb.memory.current_speed) as i32)
    } else {
        if gb.cgb_enabled {
            if gb.memory.current_speed != 0u8 {
                gb.ppu.cycle_counter <= CGB_M2_144_PULSE_DS as i32
            } else {
                !CGB_LINE_END_ACTIVE && gb.ppu.cycle_counter <= STAT_M2_PULSE as i32
            }
        } else {
            gb.ppu.cycle_counter <= STAT_M2_PULSE as i32
        }
    }
}

#[inline(always)]
pub fn m2_144_fall_dot(gb: &mut Gb) -> i32 {
    if STAT_M2_PULSE == -2 {
        (4isize >> gb.memory.current_speed) as i32
    } else {
        if gb.cgb_enabled && gb.memory.current_speed != 0u8 {
            CGB_M2_144_PULSE_DS as i32 + 1
        } else {
            STAT_M2_PULSE as i32 + 1
        }
    }
}

#[inline]
pub fn m2_line144(gb: &mut Gb) -> bool {
    if gb.ppu.ly == 144 {
        m2_144_within_pulse(gb)
    } else if gb.ppu.ly == 143 {
        mode_flag(&gb.ppu) == 0
            && gb.ppu.cycle_counter >= M2_144_EARLY_DOT(gb)
            && !(CGB_LINE_END_ACTIVE
                && (gb.stat_hold & STAT_HOLD_M2_144) == 0
                && cgb_line_end_past(gb))
            && (if M2_144_EARLY_DMG && M2_144_EARLY_DMG_HALT {
                gb.cgb_enabled || !gb.cpu.halted
            } else {
                m2_144_early_active(gb)
            })
    } else {
        false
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
pub const LY153_READ_SPLIT: bool =
    LY153_READ_SNAP != LY153_SNAP_DOT + 1 || LY153_READ_SNAP_CGB != LY153_SNAP_DOT + 1;

knob_named!(LY_EDGE_AND_D: isize = 1, "LY_EDGE_AND");
pub const LY_EDGE_AND: bool = LY_EDGE_AND_D != 0;

#[inline]
pub fn ly_edge_rippling(gb: &mut Gb) -> bool {
    if !LY_EDGE_AND {
        false
    } else {
        gb.ppu.cycle_counter >= gb_line_end(&gb.ppu) - 1i32
            && (gb.ppu.cycle_counter == gb_line_end(&gb.ppu)
                || !(gb.cgb_enabled
                    && (gb.quirks.ly_read_edge_late || gb.memory.current_speed == 1u8)))
    }
}

#[inline(never)]
pub fn lyc_settling(ppu: &GbPpu) -> bool {
    mode_flag(ppu) == 1u8
        && ppu.ly == 0u8
        && ppu.cycle_counter >= LY153_SNAP_DOT
        && ppu.cycle_counter < LYC_RELATCH_DOT
}

knob!(LYC_SRC_RELATCH_LEAD: isize = 1);
knob!(LYC_SRC_RELATCH_ADJ: isize = 1);

#[inline]
pub fn lyc_src_relatch_dot(gb: &mut Gb) -> i32 {
    if LYC_SRC_RELATCH_LEAD == 0 {
        LYC_RELATCH_DOT
    } else {
        LYC_RELATCH_DOT
            - (LYC_SRC_RELATCH_LEAD as i32) * ((4isize >> gb.memory.current_speed) as i32)
            + LYC_SRC_RELATCH_ADJ as i32
    }
}

#[inline]
pub fn lyc_settle_halt_skip(gb: &mut Gb) -> bool {
    if LYC_SETTLE_HALT_SKIP { gb.cpu.halted } else { false }
}

knob!(M0_HALT_BLIND_DOTS: isize = 2);
knob!(CGB_M0_HALT_BLIND_DOTS: isize = 0);
knob!(CGB_M0_HALT_BLIND_DS_DOTS: isize = 0);

/// Defined only when one of the M0_HALT_BLIND knobs is > 0 in Nim.
#[inline(never)]
pub fn halt_m0_tail_blind(gb: &mut Gb) -> bool {
    {
        let irq = &gb.interrupts;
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
    if !(lcd_enabled(&gb.ppu) && hblank_interrupt_enabled(&gb.ppu)) {
        return false;
    }
    if STAT_M0_LEAD_T != 0 {
        if irq_m0_of(&gb.ppu) != 0u8 {
            return false;
        }
    } else {
        if (gb.ppu.lcd_status & 3u8) != 0u8 {
            return false;
        }
    }
    if coincidence_interrupt_enabled(&gb.ppu) && irq_ly_of(&gb.ppu) == lyc_sampled_of(gb) {
        return false;
    }
    let age = if STAT_M0_LEAD_T != 0 {
        gb.ppu.cycle_counter - (gb.ppu.irq_chg_dot as i32)
    } else {
        gb.ppu.cycle_counter - gb.ppu.stat_chg_dot
    };
    let blind = if gb.cgb_enabled {
        if gb.memory.current_speed != 0 {
            CGB_M0_HALT_BLIND_DS_DOTS as i32
        } else {
            CGB_M0_HALT_BLIND_DOTS as i32
        }
    } else {
        (M0_HALT_BLIND_DOTS >> gb.memory.current_speed) as i32
    };
    age >= 1i32 && age <= blind
}

#[inline(never)]
pub fn lyc153_src_held(gb: &mut Gb) -> bool {
    (gb.stat_hold & STAT_LYC153_HELD) != 0
        && gb.ppu.cycle_counter <= lyc_src_relatch_dot(gb) + CGB_LYC153_HOLD_PAST as i32
}

#[inline(never)]
pub fn stat_level_with(gb: &mut Gb, en: u8, lyc: u8) -> bool {
    let settling = gb.ppu.ly == 0u8 && lyc_settling(&gb.ppu) && !lyc_settle_halt_skip(gb);
    let src_settled = if LYC_SRC_RELATCH_LEAD == 0 {
        !settling
    } else {
        !settling || gb.ppu.cycle_counter >= lyc_src_relatch_dot(gb)
    };
    (irq_ly_of(&gb.ppu) == lyc && (en & 0x40u8) != 0 && src_settled)
        || (CGB_LYC153_SRC_HOLD
            && settling
            && lyc == 153u8
            && (en & 0x40u8) != 0
            && lyc153_src_held(gb))
        || (m2_source(gb) && (en & 0x20u8) != 0)
        || ((en & 0x20u8) != 0 && m2_line144(gb))
        || (m0_source(gb) && (en & 0x08u8) != 0)
        || (irq_m1_of(gb) == 1 && (en & 0x10u8) != 0)
}

/// Defined only when M2_PULSE_END_EDGE != 0 in Nim.
#[inline(never)]
pub fn stat_m2_pulse_settle(gb: &mut Gb) {
    if gb.ppu.old_stat_flag
        && lcd_enabled(&gb.ppu)
        && mode_flag(&gb.ppu) == 2u8
        && gb.ppu.cycle_counter > m2_pulse_last(gb)
        && !{
            let en = gb.ppu.lcd_status;
            let lyc = lyc_sampled_of(gb);
            stat_level_with(gb, en, lyc)
        }
    {
        gb.ppu.old_stat_flag = false;
    }
}

knob!(LYC_DROP_LATENCY_DMG: isize = 1);
knob!(LYC_DROP_BOUNDARY_SKIP: isize = 1);

#[inline(always)]
pub fn stat_write_drop_enables(ppu: &GbPpu, val: u8) -> u8 {
    (ppu.lcd_status & 0b1000_0111u8) | (val & 0b0111_1000u8)
}

pub fn stat_drop_arm(gb: &mut Gb, en: u8, lyc: u8, lat_dots: i32) {
    if !lcd_enabled(&gb.ppu) {
        return;
    }
    let lat = lat_dots >> gb.memory.current_speed;
    let level = stat_level_with(gb, en, lyc);
    if lat == 0 {
        if !level {
            gb.ppu.old_stat_flag = false;
        }
    } else {
        gb.ppu.stat_drop_pending = true;
        gb.ppu.stat_drop_level = level;
        gb.ppu.stat_drop_dot = gb.ppu.cycle_counter + lat;
    }
}

#[inline(never)]
pub fn stat_drop_settle(gb: &mut Gb) {
    let mut elapsed = gb.ppu.cycle_counter - gb.ppu.stat_drop_dot;
    if elapsed < -gb_line_end(&gb.ppu) / 2 {
        elapsed += gb_line_end(&gb.ppu);
    }
    if elapsed >= (((gb.stat_hold >> 2) & 1u8) as i32) {
        gb.ppu.stat_drop_pending = false;
        if !gb.ppu.stat_drop_level {
            gb.ppu.old_stat_flag = false;
        }
    } else if gb.memory.deferred_reg == 0xFF41u16 {
        let en = stat_write_drop_enables(&gb.ppu, gb.memory.deferred_val);
        let lyc = lyc_sampled_of(gb);
        gb.ppu.stat_drop_level = stat_level_with(gb, en, lyc);
    } else if gb.memory.deferred_reg == 0xFF45u16 && !(CGB_LYC_CMP_LATCH && gb.cgb_enabled) {
        let en = gb.ppu.lcd_status;
        let lyc = gb.memory.deferred_val;
        gb.ppu.stat_drop_level = stat_level_with(gb, en, lyc);
    } else {
        let en = gb.ppu.lcd_status;
        let lyc = lyc_sampled_of(gb);
        gb.ppu.stat_drop_level = stat_level_with(gb, en, lyc);
    }
}
