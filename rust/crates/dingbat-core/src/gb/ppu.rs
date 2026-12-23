//! The GB PPU, first half: up to `ppu_handle_stat_interrupt` (the rest is in
//! ppu_regs.rs).

use super::*;

#[cfg(feature = "test_harness")]
use std::cell::{Cell, RefCell};

/// A knob whose environment name differs from the const's.
macro_rules! knob_named {
    ($name:ident : $t:ty = $d:expr, $env:literal) => {
        pub const $name: $t = $crate::util::knob_i(option_env!(concat!("DINGBAT_", $env)), ($d) as i64) as $t;
    };
}

// Dots the re-enabled PPU is already into line 0 when the LCDC write retires
// (docs/dev/gb-derivations.md, "The LCD-on first line starts 5 dots before the
// LCDC write retires").
knob!(LCD_ON_HEAD_START: i32 = 5);
// Double speed: a STAT read whose M-cycle stepped LY still reports the old
// line's comparison while the dot counter is below this (0 = cleared always).
// 2 is one double-speed M-cycle, pinned from below by gambatte
// `lycint_lycflag/*_ds_3` and from above by `lcd_offset/offset1_lyc8fint_m1stat_ds_1`.
knob!(LYC_JUST_CHANGED_HOLD_DS: isize = 2);

// Dots past the start of VBlank at which the CGB boot ROM hands off
// (docs/dev/gb-derivations.md, "The CGB boot hand-off lands on the M-cycle grid
// at phase 165"; gambatte display_startstate/stat_*).
knob!(CGB_BOOT_PHASE: isize = 165);

// The same for the CGB boot ROM over a DMG cart, on every header path the skip
// models (cgb_boot_header_t, timer.rs). Measured by running the boot ROM; pinned
// by DocBoy cgb_dmg_mode/boot/boot_ppu_phase_round{1,2}.
knob!(CGB_COMPAT_BOOT_PHASE: isize = 2177);

// Dot of line 153 at which the DMG/MGB boot ROM hands off. Pan Docs, "Console
// state after boot ROM hand-off": STAT = $85, LY = 0, i.e. past line 153's LY
// snapback. GBMicrotest poweron_* pin it to 397..400 and mooneye
// hblank_ly_scx_timing-GS to 1 mod 4 (GBMicrotest hblank_int_scx* would take 399).
knob!(DMG_BOOT_PHASE: isize = 397);

// The STAT line is a level OR of the enabled sources into one edge detector
// (Pan Docs, "STAT interrupt"), so each source may read a different clock from
// the CPU's STAT bits; each `*_of` picks its source's clock.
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
    result.framebuffer = zeroed::<u16>(GB_WIDTH * GB_HEIGHT);
    result.bgp = [0u8, 0, 0, 0];
    // No boot ROM writes OBP0/OBP1: $00 on CGB silicon, $FF on the DMG's (skip_boot
    // hands off the same bytes).
    let obp_power_on = if cgb { 0u8 } else { 3u8 };
    result.obp0 = [obp_power_on; 4];
    result.obp1 = [obp_power_on; 4];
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
    /// `skip_boot` for the PPU; the cpu, memory and timer ones take the same machine.
    pub fn skip_boot_ppu(&mut self) {
        // The boot ROM ends in VBlank with the window latch clear; an LCDC = $91
        // write with LY still 0 would latch it against WY = 0 into the first
        // drawn frame (gambatte window/*).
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
        // The DMG boot ROM's map: $9910 = tile $19, $992F..$9924 = $18..$0D,
        // $990F..$9904 = $0C..$01 (BullyGB initmap reads it back). The CGB boot
        // ROM writes it over a DMG cart only for title checksums $43 and $58
        // (Pan Docs, "Power Up Sequence"; DocBoy
        // cgb_dmg_mode/boot/boot_vram_nintendo_logo_checksum_{43,58}).
        if !self.cgb_enabled
            || (self.cgb_flag == CgbFlag::None && {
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
            let phase = if self.cgb_flag == CgbFlag::None && self.boot_model == GbBootModel::CgbAbcde {
                CGB_COMPAT_BOOT_PHASE
            } else {
                CGB_BOOT_PHASE
            };
            self.ppu.ly = (144 + phase / 456) as u8;
            self.ppu.cycle_counter = (phase % 456) as i32;
            self.ppu.lcd_status = (self.ppu.lcd_status & !3u8) | 1u8;
            // LYC = 0 against a vblank line: STAT = $81 (DocBoy cgb/boot/boot_regs_video).
            if self.ppu.ly != self.ppu.lyc {
                self.ppu.lcd_status &= !0x04u8;
            }
            if STAT_IRQ_SPLIT {
                self.ppu.irq_mode = 1;
                self.ppu.irq_ly = self.ppu.ly;
            }
            self.ppu.first_line = false;
            if LCD_ON_TRIM_ANY {
                self.ppu.lcdon_lines = 0;
            }
            // Where the boot ROM's last GDMA ($D420-$D42F to $99C0-$99CF, every
            // cart) leaves the counters, found by running the boot ROM. Only a
            // transfer that rewrites a subset of HDMA1-4 sees them (DocBoy
            // `cgb/hdma/hdma_transfer_write_hdma*`).
            self.ppu.hdma_src = 0xD430u16;
            self.ppu.hdma_dst = 0x99D0u16;
            // DMG cart: the boot ROM fills palette 0 through BCPD/OCPD before KEY0
            // locks the ports, and the cart can never write a colour again. CGB
            // cart: every BG colour $7FFF (Pan Docs, "Power Up Sequence"; DocBoy
            // cgb/boot/boot_bg_palettes; BullyGB relies on BG palette 0). OBJ
            // colours are random on hardware but for byte 0 (Pan Docs, "Palettes"), and
            // some homebrew never sets them. A fixed ramp keeps states reproducible,
            // objects visible on that white and their colours apart.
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
                for i in 0..32usize {
                    pram_store_u16(&mut self.ppu.obj_pram, i * 2, DMG_COLORS[i & 3]);
                }
                self.ppu.obj_pram[0] = 0x00;
            }
        } else if self.boot_model == GbBootModel::DmgAbc || self.boot_model == GbBootModel::Mgb {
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
        } else if self.boot_model == GbBootModel::Dmg0 {
            // Dots past the start of VBlank: the centre of mooneye
            // boot_hwio-dmg0's passing window (540..708).
            const PHASE: isize = 624;
            self.ppu.ly = (144 + PHASE / 456) as u8;
            self.ppu.cycle_counter = (PHASE % 456) as i32;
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
// Frontend pacing, not hardware: an LCD enable restarts at line 0, 65664 dots
// from the next vblank, and the panel stays white until then (Pan Docs,
// LCDC.7). 37392 is where waiting and pushing miss the 70224-dot period equally
// (docs/dev/gb-derivations.md, "LCD-on frame push"; swept by the
// gb_lcd_on_pacing_test bin). No test ROM scores it.
knob!(LCD_ON_FRAME_DOTS: isize = 37392);

// Diagnostic frame-pacing counters (tools only; off by default).
// GB_TOTAL_DOTS is the 4194304 Hz dot clock, never scaled by double speed.
#[cfg(feature = "gb_dot_counter")]
thread_local! {
    pub static GB_TOTAL_DOTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub static GB_FRAME_NORMAL: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; // pushed at LY=144, PPU drew it
    pub static GB_FRAME_LCD_OFF: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; // pushed by lcd_off_frame while LCD disabled
    pub static GB_FRAME_LCD_ON: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; // pushed by the LCDC-enable catch-up
}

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
            GB_FRAME_LCD_OFF.set(GB_FRAME_LCD_OFF.get() + 1);
            // SGB: the SNES side freezes the picture when the GB LCD turns off
            // (Pan Docs, SGB MASK_EN); keep presenting the last frame.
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

/// Test harness only: a DMG palette transition pixel (MIXER_PALETTE_OR) with its
/// two clean colours. The pixel is a race on hardware
/// (docs/dev/gb-failure-triage.md C7), so the gambatte scorer accepts either.
#[cfg(feature = "test_harness")]
#[derive(Clone, Copy, Default)]
pub struct GbRacePx {
    pub idx: i32,
    pub clean_old: u16,
    pub clean_new: u16,
}

#[cfg(feature = "test_harness")]
thread_local! {
    pub static GB_RACE_PX: RefCell<Vec<GbRacePx>> = const { RefCell::new(Vec::new()) };
    pub static GB_RACE_OPEN: Cell<bool> = const { Cell::new(false) };
    pub static GB_RACE_ON: Cell<bool> = const { Cell::new(false) };
}

impl Gb {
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
            b ^= 0x04u8;
            if self.lcdc2_flip[1] > dot {
                b ^= 0x04u8;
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
// VRAM is the PPU's for mode 3, OAM for modes 2 and 3; a blocked read answers
// $FF, a blocked write is dropped. Locks close on the live mode, one M-cycle
// before STAT reads the new mode, and open with the `read_mode` latch
// (docs/dev/gb-derivations.md, "CPU VRAM/OAM locks close on the live mode and
// open with the STAT bits"). A write asks with the mode at the start of its
// M-cycle; a read asks both the latched and the live mode.

// Whether a VRAM read also asks the live mode: 1 everywhere, 0 never, 2 on a
// DMG only. Without the live clause a DMG fails mooneye lcdon_timing-GS; with it
// a CGB fails gambatte vram_m3/preread_2_dmg08_out3_cgb04c_out0.
knob!(VRAM_READ_LIVE_LOCK: isize = 2);

// Dots by which every mode edge on the LCD-enable line sits later, as the CPU's
// VRAM and OAM locks see it, than the counter puts it. AGE vram/vram-read-* and
// oam/oam-read-* sample the same instant on lines 0 and 1. Spent in the locks
// only: moving the geometry (LCD_ON_LINE0_TRIM) fails the STAT-read, interrupt
// and pixel tests (docs/dev/gb-failure-triage.md B1).
knob!(LCD_ON_LINE0_LOCK_LEAD: i32 = 2);

// The VRAM read lock's open edge, in dots after the 3 -> 0 flag edge. 0 = the
// pure `read_mode` snapshot, a whole M-cycle late when the edge lands on a
// boundary. AGE vram/vram-read-* (single), gambatte vram_m3/postread_scx5_ds_* (double).
knob!(VRAM_READ_M0_OPEN_DOTS: isize = 2);
knob!(VRAM_READ_M0_OPEN_DOTS_DS: isize = 3);

impl GbPpu {
    #[inline(always)]
    pub fn lcdon_latched_mode(&self, ds: bool) -> u8 {
        let mut m = self.read_mode & 3u8;
        if LCD_ON_LINE0_LOCK_LEAD != 0
            && self.first_line
            && m != 3u8
            && self.stat_prev_mode == 3u8
            && (self.lcd_status & 3u8) == 0u8
            && self.cycle_counter - self.stat_chg_dot < (if ds { 2i32 } else { 4i32 }) + 1 + LCD_ON_LINE0_LOCK_LEAD
        {
            m = 3u8;
        }
        m
    }
}

// CGB single speed: a VRAM read whose M-cycle began on mode 3's first dot is
// locked, though the M-cycle-start latch still says mode 2; tested at the read's
// sample (live 3, previous 2, the edge this many dots back). Only a CPU the
// speed switch left off the 4-dot grid meets it (docs/dev/gb-derivations.md,
// "On a CGB the VRAM lock is shut for an M-cycle that starts on mode 3's first
// dot"; gambatte `vram_m3/preread_lcdoffset*`).
knob!(VRAM_READ_CGB_M3_EDGE_SS: isize = 4);
// The write side: a CGB single-speed write committed from this line dot with the
// flag still 2 is locked. 80 is mode 3's first dot, asked before the flag moves
// (same doc section; gambatte `vram_m3/prewrite_lcdoffset*`).
knob!(VRAM_WRITE_CGB_M3_EDGE_SS: isize = 80);

impl GbPpu {
    /// Defaults: `cgb = false; ds = false`.
    #[inline]
    pub fn cpu_vram_open(&self, is_write: bool, cgb: bool, ds: bool) -> bool {
        if !self.lcd_enabled() {
            return true;
        }
        if is_write {
            if VRAM_WRITE_LINE0_CGB_GRACE != 0
                && cgb
                && self.first_line
                && (self.lcd_status & 3u8) == 3u8
                && self.stat_prev_mode == 2u8
                && self.cycle_counter - self.stat_chg_dot < (if ds { 2i32 } else { 4i32 }) + 1
            {
                return true;
            }
            if VRAM_WRITE_LINE0_OPEN_LEAD != 0
                && LCD_ON_LINE0_LOCK_LEAD != 0
                && cgb
                && self.first_line
                && (self.lcd_status & 3u8) == 0u8
                && self.stat_prev_mode == 3u8
                && self.cycle_counter - self.stat_chg_dot < LCD_ON_LINE0_LOCK_LEAD
            {
                return false;
            }
            if VRAM_WRITE_CGB_M3_EDGE_SS != 0
                && cgb
                && !ds
                && !self.first_line
                && (self.lcd_status & 3u8) == 2u8
                && self.cycle_counter >= VRAM_WRITE_CGB_M3_EDGE_SS as i32
            {
                return false;
            }
            return (self.lcd_status & 3u8) != 3;
        }
        // The close edge on the LCD-on line takes the same lead: the CGB's close
        // is the latched mode, and on that line mode 3 has not really started for
        // LCD_ON_LINE0_LOCK_LEAD more dots (AGE vram-read-cgbBCE, both speeds).
        // The DMG's close is the live mode; nothing samples inside its 2 dots.
        if self.lcdon_latched_mode(ds) == 3 {
            if VRAM_READ_M0_OPEN_DOTS != 0 || VRAM_READ_M0_OPEN_DOTS_DS != 0 {
                let mut want = if ds { VRAM_READ_M0_OPEN_DOTS_DS as i32 } else { VRAM_READ_M0_OPEN_DOTS as i32 };
                if LCD_ON_LINE0_LOCK_LEAD != 0 && self.first_line {
                    want += LCD_ON_LINE0_LOCK_LEAD;
                }
                if want != 0
                    && (self.lcd_status & 3u8) == 0u8
                    && self.stat_prev_mode == 3u8
                    && self.cycle_counter - self.stat_chg_dot >= want
                {
                    return true;
                }
            }
            if LCD_ON_LINE0_LOCK_LEAD != 0
                && VRAM_READ_LIVE_LOCK != 0
                && cgb
                && self.first_line
                && (self.lcd_status & 3u8) == 3u8
                && self.stat_prev_mode == 2u8
                && self.cycle_counter - self.stat_chg_dot < (if ds { 2i32 } else { 4i32 }) + 1 + LCD_ON_LINE0_LOCK_LEAD
            {
                return true;
            }
            return false;
        }
        if self.first_line {
            return true;
        }
        if VRAM_READ_CGB_M3_EDGE_SS != 0
            && cgb
            && !ds
            && (self.lcd_status & 3u8) == 3u8
            && self.stat_prev_mode == 2u8
            && self.cycle_counter - self.stat_chg_dot >= VRAM_READ_CGB_M3_EDGE_SS as i32
        {
            return false;
        }
        if VRAM_READ_LIVE_LOCK == 0 {
            true
        } else {
            if VRAM_READ_LIVE_LOCK == 2 && cgb {
                return true;
            }
            (self.lcd_status & 3u8) != 3
        }
    }
}

knob!(CRAM_LOCK_R: isize = 3);
knob!(CRAM_LOCK_W: isize = 0);

// The CGB palette RAM lock as a dot window around the mode-3 edges; a write is
// asked at its commit, a read at the start of its M-cycle. Values and evidence:
// docs/dev/gb-derivations.md, "The CGB palette RAM lock around the mode-3 edges"
// (gambatte cgbpal_m3/*, enable_display/ly0_late_cgbp*).
knob!(CRAM_LOCK_DOTS: bool = true);
// Dots after the mode-3 flag edge; strict optima on gambatte
// cgbpal_m3/cgbpal_*m3start*. Single speed is one dot later than the VRAM lock.
knob!(CRAM_LOCK_ON_LAT: isize = 1);
knob!(CRAM_LOCK_ON_LAT_DS: isize = 2);
// Dots after the mode-0 flag edge (-1 = the single-speed value); strict optima
// on gambatte cgbpal_m3/cgbpal_m3end_*, equal to the VRAM read lock's open edge.
knob!(CRAM_LOCK_OFF_LAT: isize = 2);
knob!(CRAM_LOCK_OFF_LAT_DS: isize = 3);
// The LCD-on line locks this much later (-1 = the single-speed value): 2 is
// LCD_ON_LINE0_LOCK_LEAD. gambatte enable_display/ly0_late_cgbp* only bracket
// it: 1..4 pass at single speed, 2..3 at double.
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

    /// CGB palette RAM is the PPU's during mode 3 (Pan Docs, Palettes): reads
    /// answer $FF, writes are dropped with the index auto-increment still
    /// firing. Its edges are one M-cycle later than the VRAM lock's (gambatte
    /// cgbpal_m3). The LCD-on line does not lock (enable_display
    /// ly0_late_cgbpw_1 writes there).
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

// The OAM read lock's open edge, as VRAM_READ_M0_OPEN_DOTS (AGE oam/oam-read-*
// and vram/vram-read-* are one ROM with one address changed). CGB E opens one
// dot later (oam-read-cgbE; quirks.oam_read_open_late, added at the use site);
// CGB D is unmeasured and gets the C behaviour.
knob!(OAM_READ_M0_OPEN_DOTS: isize = 2);
knob!(OAM_READ_M0_OPEN_DOTS_DS: isize = 3);

// CGB 0..C at double speed only: dots into a line before the mode 2 read lock
// engages (a read sampled at dot 1 is served, at dot 3 locked). CGB E, and every
// revision at single speed, locks at once. AGE oam/oam-read-dmgC-cgbBC against
// oam-read-cgbE; bracketed to 2..3.
knob!(OAM_READ_M2_LAG_DOTS_DS: isize = 2);

// The read lock's close edge after the 2 -> 3 flag edge; only the LCD-enable
// line reaches it (elsewhere mode 2 holds OAM shut already). AGE oam/oam-read-*
// put it at 5 at both speeds. 0 = the `read_mode` snapshot rule.
knob!(OAM_READ_M3_CLOSE_DOTS: i32 = 5);

// The OAM write lock's edges, in dots after the PPU's mode edges, asked at the
// write's sample point (OAM_WRITE_SAMPLE_END: after the M-cycle's dots, one past
// the CPU's write strobe). Evidence: docs/dev/gb-failure-triage.md B1, "The OAM
// write lock".
// Every console opens OAM_WRITE_OPEN_LAG_DOTS after the 3 -> 0 flag (the read
// side's values), plus LCD_ON_LINE0_LOCK_LEAD on the LCD-on line: pinned by AGE
// oam/oam-write-cgbBCE; gambatte oam_access/postwrite_2_scx3 puts the DMG on the
// same edge. AGE oam-write-dmgC's later LCD-on open edge contradicts
// postwrite_2_scx3 and is not modelled.
// CGB: the mode 2 lock engages at once. On the LCD-on line, whose mode 3 has no
// locking mode 2 before it, the lock closes OAM_WRITE_CLOSE_LAG_DOTS after the
// 2 -> 3 flag; AGE brackets it to 2..5 single speed, 2..3 double.
// DMG: the mode 2 lock engages OAM_WRITE_M2_LAG_DOTS_DMG into the line (dot 1
// lands, dot 5 locked) and lets go for OAM_WRITE_M3_GAP_DOTS_DMG at every 2 -> 3
// edge (dot 81 lands, 85 locked): gambatte oam_access/{pre,mid}write_2
// dmg08_out1 vs cgb04c_out0. Both bracketed to 2..5; 4 is the M-cycle.
// gambatte oam_access/*_lcdoffset1_* are no witnesses: the LCD-on phase there is
// an M-cycle off on the read side too.
knob!(OAM_WRITE_OPEN_LAG_DOTS: isize = 2);
knob!(OAM_WRITE_OPEN_LAG_DOTS_DS: isize = 3);
knob!(OAM_WRITE_CLOSE_LAG_DOTS: isize = 5);
knob!(OAM_WRITE_CLOSE_LAG_DOTS_DS: isize = 3);
knob!(OAM_WRITE_M3_GAP_DOTS_DMG: isize = 4);
knob!(OAM_WRITE_M2_LAG_DOTS_DMG: isize = 4);

// Whether the M-cycle mode 2 ends in still takes a write. Pan Docs gives OAM to
// the PPU for all of mode 2; mooneye lcdon_write_timing-GS says the last M-cycle
// still takes one.
knob!(OAM_WRITE_M2_TAIL: isize = 1);

impl GbPpu {
    /// Defaults: `mcycle_dots = 0; open_late = false; ds = false; cgb = true`.
    #[inline]
    pub fn cpu_oam_open(&self, is_write: bool, mcycle_dots: i32, open_late: bool, ds: bool, cgb: bool) -> bool {
        if !self.lcd_enabled() {
            return true;
        }
        let live = self.lcd_status & 3u8;
        if is_write {
            let open_lag = if ds { OAM_WRITE_OPEN_LAG_DOTS_DS as i32 } else { OAM_WRITE_OPEN_LAG_DOTS as i32 };
            let close_lag = if ds { OAM_WRITE_CLOSE_LAG_DOTS_DS as i32 } else { OAM_WRITE_CLOSE_LAG_DOTS as i32 };
            if live == 3 {
                // The DMG's gap at every 2 -> 3 edge (gambatte oam_access/midwrite_2
                // dmg08_out1 vs cgb04c_out0).
                if OAM_WRITE_M3_GAP_DOTS_DMG != 0
                    && !cgb
                    && self.stat_prev_mode == 2u8
                    && self.cycle_counter - self.stat_chg_dot < OAM_WRITE_M3_GAP_DOTS_DMG as i32
                {
                    return true;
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
            if (open_lag != 0 || LCD_ON_LINE0_LOCK_LEAD != 0) && live == 0u8 && self.stat_prev_mode == 3u8 {
                let mut want = open_lag;
                if LCD_ON_LINE0_LOCK_LEAD != 0 && self.first_line {
                    want += LCD_ON_LINE0_LOCK_LEAD;
                }
                if self.cycle_counter - self.stat_chg_dot < want {
                    return false;
                }
            }
            // The first line's OAM scan does not lock OAM (STAT reports it as mode 0).
            if self.first_line {
                return true;
            }
            if OAM_WRITE_M2_TAIL != 0 {
                if live == 2 {
                    if OAM_WRITE_M2_LAG_DOTS_DMG != 0 && !cgb && self.cycle_counter < OAM_WRITE_M2_LAG_DOTS_DMG as i32 {
                        return true;
                    }
                    // Mode 2 always ends at dot 80 and the scan releases the bus
                    // before the write strobe: does this M-cycle span dot 80?
                    return self.cycle_counter + mcycle_dots > 80;
                }
                return true;
            } else {
                return live != 2;
            }
        }
        let lag = self.lcdon_latched_mode(ds);
        if lag == 3 {
            if OAM_READ_M3_CLOSE_DOTS != 0
                && self.first_line
                && live == 3u8
                && self.stat_prev_mode == 2u8
                && self.cycle_counter - self.stat_chg_dot < OAM_READ_M3_CLOSE_DOTS
            {
                return true;
            }
            if OAM_READ_M0_OPEN_DOTS != 0 || OAM_READ_M0_OPEN_DOTS_DS != 0 {
                let mut want = (if ds { OAM_READ_M0_OPEN_DOTS_DS as i32 } else { OAM_READ_M0_OPEN_DOTS as i32 })
                    + (open_late as i32);
                if LCD_ON_LINE0_LOCK_LEAD != 0 && self.first_line {
                    want += LCD_ON_LINE0_LOCK_LEAD;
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
        if OAM_READ_M2_LAG_DOTS_DS != 0
            && ds
            && !open_late
            && live == 2u8
            && lag != 2u8
            && self.cycle_counter < OAM_READ_M2_LAG_DOTS_DS as i32
        {
            return true;
        }
        lag != 2 && live != 2 && live != 3
    }
}

// ---- The DMG OAM corruption bug (Pan Docs, "OAM Corruption Bug") ----------
// While the scan owns OAM, any $FE00-$FEFF address on the CPU's bus scrambles
// OAM: a CPU read or write, or the 16-bit IDU's operand, which reaches the bus
// with no strobe. IDU events are hooked at the instructions (inc/dec rr, and the
// SP step of push, call, rst and the interrupt dispatch, their one M-cycle with
// no bus access of its own); data reads and writes on the memory path, before
// the M-cycle's dots. An IDU step in the same M-cycle as a CPU access adds
// nothing (Pan Docs: "behaves just like a single write"; DocBoy dmg/oam_bug
// measures `ld a,[hli]` = `ld a,[hl]`). PC in OAM is not modelled.
// OAM is 20 rows of 8 bytes (four words, two byte lanes); the scan reads one
// row per M-cycle, and an access in mode 2 lands on row ceil(cc / 4), 1..19,
// as the row address steps from R-1 to R. Pinned by blargg 7-timing_effect's
// CRC ($7D792E7C) and DocBoy's rounds; the rules not from Pan Docs are DocBoy's
// measured dmg/oam_bug tables (docs/dev/gb-failure-triage.md I5).
// - IDU or write, rows 1..19: Pan Docs "Write Corruption" on row R.
// - Read, odd R: "Read Corruption" `b | (a & c)` lands in the first word of
//   rows R-1 and R; R takes R-1's other three words.
// - Read, even R: "Read During Increase/Decrease" lands in row R-1's first word,
//   and R-1 is copied onto R and onto every row the address passes on the way
//   (R-2; R-4 when R % 4 == 0; 0 when R % 8 == 0). Pan Docs' "not the first four
//   rows" exception does not hold for reads at row 2 or 4.
// - Row 0, the M-cycle ending on the scan's first dot (CPU only): the address
//   comes from the CPU's row X, word k; row 0 takes X's last three words and
//   maj(row 0 w0, X w0, X wk), after a write's byte has landed in X.
// - Row 20, the M-cycle after the last row (cc 77..80; CPU only): row 19 is
//   still on the bit lines; X takes row 19's words with word k = maj(X wk,
//   19 wk, 19 w2) (a read of word 3: 19 w3 | (X w3 & 19 w2)), and a write of
//   word 3 also gives X's word 2 maj(X w2, 19 w2, that word 3) (DocBoy
//   `ld_{hl,hli}_a_round23_fe46/47`); then a write's byte lands. A read leaves
//   word k in row 19 too.
// - IDU steps at rows 0 and 20 do nothing (DocBoy `oam_bug_inc_round3/23`).
ord_enum! {
    pub enum OamBugKind {
        Idu,
        Read,
        Write,
    }
}

/// `oam_byte!(ppu, row, word, lane)`: an lvalue into `sprite_table`.
macro_rules! oam_byte {
    ($ppu:expr, $row:expr, $word:expr, $lane:expr) => {
        $ppu.sprite_table[(($row) << 3) + (($word) << 1) + ($lane)]
    };
}

/// Pan Docs' write-corruption expression: the bitwise majority of a, b, c.
#[inline]
pub fn oam_maj(a: u8, b: u8, c: u8) -> u8 {
    ((a ^ c) & (b ^ c)) ^ c
}

impl GbPpu {
    #[inline]
    pub fn oam_copy_row(&mut self, dst: usize, src: usize) {
        if dst != src {
            for i in 0..8usize {
                self.sprite_table[(dst << 3) + i] = self.sprite_table[(src << 3) + i];
            }
        }
    }

    pub fn oam_bug_write_corrupt(&mut self, row: usize) {
        for i in 0..2usize {
            oam_byte!(self, row, 0usize, i) = oam_maj(
                oam_byte!(self, row, 0usize, i),
                oam_byte!(self, row - 1, 0usize, i),
                oam_byte!(self, row - 1, 2usize, i),
            );
        }
        for i in 2..8usize {
            self.sprite_table[(row << 3) + i] = self.sprite_table[((row - 1) << 3) + i];
        }
    }

    pub fn oam_bug_read_corrupt(&mut self, row: usize) {
        let pre = row - 1;
        if (row & 1) != 0 {
            for i in 0..2usize {
                let v = oam_byte!(self, pre, 0usize, i)
                    | (oam_byte!(self, row, 0usize, i) & oam_byte!(self, pre, 2usize, i));
                oam_byte!(self, pre, 0usize, i) = v;
            }
            self.oam_copy_row(row, pre);
        } else {
            for i in 0..2usize {
                let a = oam_byte!(self, row - 2, 0usize, i);
                let b = oam_byte!(self, pre, 0usize, i);
                let c = oam_byte!(self, row, 0usize, i);
                let d = oam_byte!(self, pre, 2usize, i);
                oam_byte!(self, pre, 0usize, i) = (b & (a | c | d)) | (a & c & d);
            }
            self.oam_copy_row(row, pre);
            self.oam_copy_row(pre & !1, pre);
            self.oam_copy_row(pre & !3, pre);
            self.oam_copy_row(pre & row, pre);
        }
    }

    pub fn oam_bug_scan_start(&mut self, address: u16, kind: OamBugKind, val: u8) {
        let x = ((address & 0xFF) >> 3) as usize;
        if x >= 20 {
            return;
        }
        let k = ((address >> 1) & 3) as usize;
        let mut xr = [0u8; 8];
        for i in 0..8usize {
            xr[i] = self.sprite_table[(x << 3) + i];
        }
        if kind == OamBugKind::Write {
            xr[(k << 1) + (address & 1) as usize] = val;
        }
        for i in 0..2usize {
            oam_byte!(self, 0usize, 0usize, i) = oam_maj(oam_byte!(self, 0usize, 0usize, i), xr[i], xr[(k << 1) + i]);
        }
        self.sprite_table[2..8].copy_from_slice(&xr[2..8]);
    }

    pub fn oam_bug_scan_end(&mut self, address: u16, kind: OamBugKind) {
        let x = ((address & 0xFF) >> 3) as usize;
        if x >= 20 {
            return;
        }
        let k = ((address >> 1) & 3) as usize;
        let mut v = [0u8; 2];
        let mut w2 = [0u8; 2];
        for i in 0..2usize {
            let a = oam_byte!(self, x, k, i);
            let b = oam_byte!(self, 19usize, k, i);
            let c = oam_byte!(self, 19usize, 2usize, i);
            v[i] = if kind == OamBugKind::Read && k == 3 { b | (a & c) } else { oam_maj(a, b, c) };
            w2[i] =
                if kind == OamBugKind::Write && k == 3 { oam_maj(oam_byte!(self, x, 2usize, i), c, v[i]) } else { c };
        }
        self.oam_copy_row(x, 19);
        for i in 0..2usize {
            oam_byte!(self, x, 2usize, i) = w2[i];
            oam_byte!(self, x, k, i) = v[i];
            if kind == OamBugKind::Read {
                oam_byte!(self, 19usize, k, i) = v[i];
            }
        }
    }
}

impl Gb {
    /// Default: `val = 0`.
    #[inline(never)]
    pub fn oam_bug_access(&mut self, kind: OamBugKind, address: u16, val: u8) {
        // DMG family only: CGB and AGB are not affected, even running monochrome
        // software (Pan Docs), so the test is on the console, not cgb_enabled.
        if self.boot_model == GbBootModel::Cgb0
            || self.boot_model == GbBootModel::CgbAbcde
            || self.boot_model == GbBootModel::Agb
        {
            return;
        }
        if !self.ppu.lcd_enabled() {
            return;
        }
        let mode = self.ppu.lcd_status & 3u8;
        if mode == 2u8 {
            // The LCD-on line's mode 2 does not lock OAM (cpu_oam_open); no blargg
            // row pins whether it corrupts, so follow the lock.
            if self.ppu.first_line {
                return;
            }
            let row = ((self.ppu.cycle_counter as isize) + 3) >> 2;
            if row <= 0 || row > 20 {
                return;
            }
            self.fifo_oam_bus_taken();
            if row == 20 {
                // blargg 4-scanline_timing test 5: an IDU step here corrupts nothing.
                if kind != OamBugKind::Idu {
                    self.ppu.oam_bug_scan_end(address, kind);
                }
            } else if kind == OamBugKind::Read {
                self.ppu.oam_bug_read_corrupt(row as usize);
            } else {
                self.ppu.oam_bug_write_corrupt(row as usize);
            }
        } else if kind != OamBugKind::Idu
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
    pub fn hblank_interrupt_enabled(&self) -> bool {
        (self.lcd_status & 0x08) != 0
    }
}

// A STAT write's enable bits reach the interrupt line at the top of the write's
// M-cycle on DMG and two dots into it on CGB (STAT_ENABLE_LATENCY), while the
// rest of the store waits for the boundary. Read as a preview of the parked byte
// rather than an early store, so the readback, the DMG write glitch and FF55's
// slot are untouched.
impl Gb {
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
    #[inline]
    pub fn set_coincidence_flag(&mut self, on: bool) {
        if on {
            self.lcd_status |= 0x04;
        } else {
            self.lcd_status &= !0x04u8;
        }
    }
    #[inline]
    pub fn mode_flag(&self) -> u8 {
        self.lcd_status & 0x03
    }
}

// The mode-0 source's lead over the flag at double speed, in dots (single speed:
// STAT_M0_LEAD_T). 0: it rises with the flag; the single-speed lead halved (1)
// fails the odd-SCX cases of DocBoy
// `double_speed/interrupts/double_speed_interrupt_stat_*`. Fitted with
// IRQ_SAMPLE_T_DS and CGB_M0_HALT_BLIND_DS_DOTS; each is two-sided with the
// other two at their defaults.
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

// ---- Where STAT's mode bits are sampled ----
// The read's M-cycle ticks its dots and then reads, so with `m0` the first
// mode-0 dot the read returns mode 0 iff `cc - m0 >= T`. T is bracketed on both
// sides at both speeds by ROMs that take no interrupt:
//   1x  GBMicrotest ppu_sprite0_scx0_a (T >= 2), gambatte
//       sprites/1spritesPrLine_m3stat_2 (T <= 2)
//   2x  gambatte sprites/1spritesPrLine_m3stat_ds_1 (T >= 3),
//       sprites/10spritesPrLine_m3stat_ds_2 (T <= 3)
// T goes up a dot in double speed, so it is no CPU T-cycle count: it is the
// half-dot a double-speed M-cycle boundary sits at against the dot grid
// (STAT_READ_SAMPLE, STAT_READ_SAMPLE_DS_ADD).

// On the first line after LCDC.7 goes high a STAT read returns the mode from two
// dots further back (AGE stat-mode/*, stat-mode-ds). A read-path rule: moving
// mode 3 itself fails the line-0 access windows (mooneye lcdon_*_timing-GS) and
// the line-0 mode-0 source (GBMicrotest int_hblank_*);
// docs/dev/gb-failure-triage.md B1.
knob!(LCD_ON_STAT_READ_LAG: i32 = 2);

impl Gb {
    /// The 3 -> 0 field tail (STAT_M0_FIELD_TAIL) as this read sees it, charged
    /// at the read because an object fetch on the line and the read's own IO
    /// M-cycle both consume it. Scaled by the CPU clock when it pays back a
    /// mode-3 end that moved with it (gambatte sprites/*_m3stat_ds_1).
    #[inline(never)]
    pub fn stat_m0_tail(&mut self) -> i32 {
        if (self.ppu.lcd_status & 3u8) != 0u8 || self.ppu.stat_prev_mode != 3u8 {
            return 0i32;
        }
        let mut tail = if self.cgb_enabled { STAT_M0_FIELD_TAIL_CGB as i32 } else { STAT_M0_FIELD_TAIL as i32 };
        if STAT_M0_TAIL_SPEED_SCALED {
            tail >>= self.memory.current_speed;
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

// Extra dots a single-speed STAT read keeps showing mode 0 after line 144
// begins. Two-sided at every dot phase a KEY1 round trip can leave: DocBoy
// `double_speed/ppu/single_speed_ppu_*_vblank_round*`, gambatte
// `lcd_offset/offset*_lyc8fint_m1stat_*` [cgb].
knob!(STAT_READ_M1_LAG: isize = 1);
// Dots by which a double-speed read sees mode 2 or 3 sooner after its rise: the
// extra dot of STAT_READ_SAMPLE_DS_ADD belongs to the mode-0 edge it was
// measured on, not the rising edges. Two-sided on DocBoy
// `double_speed/ppu/double_speed_ppu_d*_{oam,px}_round*`.
knob!(STAT_READ_M23_LEAD_DS: isize = 1);
// A STAT read reports mode 0 for the OAM scan while an OAM DMA holds OAM
// (`dma_busy`); the scan and its interrupt are untouched (Pan Docs, "OAM DMA
// Transfer": most revisions' scan reads every object as off-screen). DocBoy
// `dmg/dma/dma_during_*_check_stat_*` read $80 until the M-cycle the transfer
// ends ("This change shouldn't affect interrupts"). A black-box emulator run
// agrees on DMG B and on CGB E running DMG carts; Pan Docs is silent.
knob!(STAT_M2_DMA_READS_0: isize = 1);

impl Gb {
    #[inline]
    pub fn stat_read_mode(&mut self) -> u8 {
        let mut t = STAT_READ_SAMPLE as i32 + (STAT_READ_SAMPLE_DS_ADD as i32) * (self.memory.current_speed as i32);
        if LCD_ON_STAT_READ_LAG != 0 && self.ppu.first_line {
            t += LCD_ON_STAT_READ_LAG;
        }
        if STAT_M0_TAIL_ANY {
            t += self.stat_m0_tail();
        }
        if STAT_READ_M23_LEAD_DS != 0 && self.memory.current_speed != 0u8 && (self.ppu.lcd_status & 2u8) != 0u8 {
            t -= STAT_READ_M23_LEAD_DS as i32;
        }
        if STAT_READ_M1_LAG != 0
            && (self.ppu.lcd_status & 3u8) == 1u8
            && self.ppu.ly == 144u8
            && self.memory.current_speed == 0u8
        {
            t += STAT_READ_M1_LAG as i32;
        }
        if self.ppu.cycle_counter - self.ppu.stat_chg_dot < t {
            self.ppu.stat_prev_mode
        } else {
            self.ppu.lcd_status & 3u8
        }
    }
}

// The dot of line 143 the line-144 OAM source rises on: one CPU M-cycle before
// the line ends at either speed, as on every other line (m2_early_dot). Double
// speed is two-sided on gambatte `enable_display/frame{0,1}_m2irq_count_ds_*` [cgb].
pub const M2_144_EARLY_DOT_SS: i32 = 452i32;
knob_named!(M2_144_EARLY_DOT_DS_D: isize = 454, "M2_144_EARLY_DOT_DS");
pub const M2_144_EARLY_DOT_DS: i32 = M2_144_EARLY_DOT_DS_D as i32;

impl Gb {
    /// The mode-2 early dot on line 144 at the current speed.
    #[inline(always)]
    pub fn m2_144_early_dot(&self) -> i32 {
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

// ---- The OAM (mode 2) STAT source is a pulse, not a level ----
// High for the first few dots of a line, not all of mode 2: the same source
// asserts entering vblank on line 144, where there is no mode 2 (m2_line144),
// and GBMicrotest stat_write_glitch_l* un-mask it one M-cycle into mode 2 and
// hardware stays silent.
// Last dot of a line the source is still high (-1 = level over mode 2, -2 = one
// CPU M-cycle). 3 is pinned by gambatte m2enable/miscmstatirq and GBMicrotest
// oam_int_*; 4 is indistinguishable. Dots, not an M-cycle: the PPU's clock does
// not change with the CPU's (Pan Docs, "Dots").
knob!(STAT_M2_PULSE: isize = 3);

// ---- ...and it rises one CPU M-cycle before the line it belongs to ----
// GBMicrotest's OAM-interrupt sleds (int_oam_*, oam_int_*) each read one
// M-cycle over without it while its LYC, vblank and hblank sleds are exact;
// oam_int_if_edge_* bracket the edge two-sided. The same lead for the LYC source
// (STAT_LYC_LEAD) fails int_lyc_*. One quantity with M3_PIPE_AHEAD,
// LY0_PIPE_MCYCLES, STAT_M0_FIELD_TAIL, M2_LEAD_HALT_BLIND and
// LYC_SETTLE_HALT_SKIP; none scores alone. M-cycles, not dots: a fixed dot 452
// is two M-cycles early in double speed (gambatte `_ds_` tests). A halted CPU is
// blind to the lead (M2_LEAD_HALT_BLIND): mooneye intr_2_* wait with EI; HALT
// and their wilbertpol `_nops` twins do not.
knob!(STAT_M2_LEAD: isize = 1);
// Line 0's pulse does not take STAT_M2_LEAD's whole M-cycle (line 153 scans no
// OAM): mooneye acceptance/ppu/intr_1_2_timing-GS.
knob!(STAT_M2_EARLY_LY0: bool = false);
// Line 0's pulse rises with the comparator's lead (STAT_LYC_LY_LEAD_DOTS / _DS)
// at the end of line 153: at single speed it is up from dot 454. 0 (on the
// boundary) fails gambatte `lyc153int_m2irq/*_late_retrigger_2` and
// `m2enable/*_ly0_2`.
knob!(STAT_M2_LY0_LEAD: isize = 1);
// CGB-only addition to STAT_M2_LEAD, a control only: the source's M-cycle is
// device-independent (GBMicrotest oam_int_if_edge_*). Paired with
// CGB_PIPE_MCYCLES on mealybug.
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

// ---- ...and its end is an edge the STAT line has to see ----
// With no other source up the STAT line falls where the pulse ends, a dot the
// idle skip does not visit; before mode 3 only a CPU write can move the line, so
// the fall is taken where such a write first looks (stat_m2_pulse_settle).
// 0 = it stays latched high until mode 3. docs/dev/gb-derivations.md, "The STAT
// line falls where a line's OAM pulse ends" (gambatte
// `lycEnable/late_ff41_enable_after_m2int*`).
knob!(M2_PULSE_END_EDGE: isize = 1);

impl GbPpu {
    /// Is this line's tail handing over to a line that scans OAM? Mode 0 on
    /// 0..142, and mode 1 with LY already 0 (line 153). 143 -> 144 is
    /// m2_line144's, on its own measurement.
    #[inline]
    pub fn m2_early(&self) -> bool {
        let m = self.lcd_status & 3u8;
        (m == 0u8 && self.ly < 143u8) || (STAT_M2_EARLY_LY0 && m == 1u8 && self.ly == 0u8)
    }
}

impl Gb {
    /// Is the lead nonzero for this console? At a lead of 0 the rising dot is
    /// gb_line_end, and `m2_source` would answer off `m2_early` on the last dot
    /// of every DMG line (moves GBMicrotest lyc1_write_timing_d).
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
        if STAT_M2_LY0_LEAD != 0 && self.m2_ly0_up {
            return true;
        }
        if STAT_M2_EARLY && self.m2_lead_active() && self.ppu.cycle_counter >= self.m2_early_dot() {
            return self.ppu.m2_early();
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

// Whether the line-144 assertion of the OAM source is a pulse of STAT_M2_PULSE
// rather than a level for the line: wilbertpol acceptance/gpu/stat_write_if
// samples part-way through line 144 and wants the line low again.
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

    /// Is the OAM STAT source asserted by the start of vblank? It goes high once
    /// more per frame entering line 144: with the vblank interrupt on a halted
    /// DMG (mooneye vblank_stat_intr-GS), one M-cycle earlier on CGB (-C) and on
    /// a running DMG (GBMicrotest line_144_oam_int_{a..d} read IF off a sled;
    /// M2_144_EARLY_DMG_HALT). Asked in the flag domain: the pulse is pinned to
    /// the vblank interrupt, which does not lead.
    #[inline]
    pub fn m2_line144(&mut self) -> bool {
        // Not gated on the mode flag: 143 -> 144 advances LY before it sets mode
        // 1, and the comparator's drop is evaluated in between. A pulse up since
        // line 143's last M-cycle must still be high there, or the drop is a dip
        // and the mode-1 rise a false edge (gambatte m1/m1irq_m2enable_lyc_1: LYC
        // = 143 held the line; hardware sees no STAT edge at vblank).
        if self.ppu.ly == 144 {
            self.m2_144_within_pulse()
        } else if self.ppu.ly == 143 {
            self.ppu.mode_flag() == 0
                && self.ppu.cycle_counter >= self.m2_144_early_dot()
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
// Both in dots into line 153. LY153_SNAP_DOT is LY's own edge; LYC_SETTLE_DOTS
// applies the read path's LY_JUST_CHANGED rule to it: the comparator is blind for
// one M-cycle after any LY change (mooneye lcdon_timing-GS wants bit 2 clear at
// the 0 -> 1 advance for LYC=1 and LYC=0), and the snapback is an LY change like
// any other. Pinned by GBMicrotest line_153_lyc{153,0}_stat_timing_*, gambatte
// ly0/lycint152_lyc0* and daid ppu_scanline_bgp (pixel-exact only with SNAP +
// SETTLE = 9). Fixed dots, not `4 >> current_speed`: the comparator is on the
// PPU's clock (Pan Docs, "Dots"). daid is halted where the others run a sled;
// LYC_SETTLE_HALT_SKIP reconciles them. Not device-split: gambatte's
// `_dmg08_cgb04c_` ly0 names carry one value.
knob_named!(LY153_SNAP_DOT_D: isize = 5, "LY153_SNAP_DOT");
// Whether every CGB at double speed reads the comparison against 153 through the
// blind window, as CGB D+ do at both speeds (quirks.lyc_compare_hold). gambatte
// `ly0/lycint152_lyc153flag_ds_3` [cgb] (CGB C) reads STAT $C5 on the
// snapback's M-cycle with LYC = 153 (0 reads $C1).
knob!(LYC153_HOLD_DS: isize = 1);
knob_named!(LYC_SETTLE_DOTS_D: isize = 4, "LYC_SETTLE_DOTS");
pub const LY153_SNAP_DOT: i32 = LY153_SNAP_DOT_D as i32;
pub const LYC_SETTLE_DOTS: i32 = LYC_SETTLE_DOTS_D as i32;
pub const LYC_RELATCH_DOT: i32 = LY153_SNAP_DOT + LYC_SETTLE_DOTS;
// The dot from which a $FF44 read sees the snapback. `cycle_counter` is the next
// dot to process, so LY153_SNAP_DOT + 1 is the identity: DMG 5, CGB 6.
// GBMicrotest line_153_ly_* read LY off a sled through 152 -> 153 -> 0; 2..5 is
// one flat M-cycle, and 1 collapses the LY = 153 window (wilbertpol ly00_* poll
// with `cp 153`). CGB 0/A/B/C take the DMG value at single speed only; D/E/AGB,
// and every CGB at double speed, keep the identity (quirks.ly_read_edge_late;
// AGE ly/ly-dmgC-cgbBC's double-speed half wants the late edge).
knob_named!(LY153_READ_SNAP_D: isize = LY153_SNAP_DOT_D, "LY153_READ_SNAP");
knob_named!(LY153_READ_SNAP_CGB_D: isize = LY153_SNAP_DOT_D + 1, "LY153_READ_SNAP_CGB");
pub const LY153_READ_SNAP: i32 = LY153_READ_SNAP_D as i32;
pub const LY153_READ_SNAP_CGB: i32 = LY153_READ_SNAP_CGB_D as i32;
pub const LY153_READ_SPLIT: bool = LY153_READ_SNAP != LY153_SNAP_DOT + 1 || LY153_READ_SNAP_CGB != LY153_SNAP_DOT + 1;

// ---- LY is read while it ripples: $FF44 on the advance dot = old AND new ----
// AGE lcd-align-ly.inc: "glitch: LY & (LY + 1)". Invisible on even LY; 1 -> 2
// and 153 -> 0 read $00, 143 -> 144 reads $80. The window is the dot
// `cycle_counter == gb_line_end`, plus the dot before on CGB 0/A/B/C at single
// speed only (lcd-align-ly-cgbBC and -cgbE differ in exactly that row).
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
    /// Is the comparator inside the snapback's blind window? Stateless on
    /// purpose: a save state in the window would need a field nothing else can
    /// rebuild.
    #[inline(never)]
    pub fn lyc_settling(&self) -> bool {
        self.mode_flag() == 1u8
            && self.ly == 0u8
            && self.cycle_counter >= LY153_SNAP_DOT
            && self.cycle_counter < LYC_RELATCH_DOT
    }
}

// The blind window is a read rule; the STAT source leaves it early. The source
// returns this many CPU M-cycles before the readable bit (GBMicrotest
// line_153_lyc0_int_inc_sled). M-cycles, not four dots: a flat four overshoots
// gambatte's `_ds_` ly0/lycEnable tests by exactly that.
knob!(LYC_SRC_RELATCH_LEAD: isize = 1);
// Dots added to that relatch: the source answers for LY = 0 on dot 6 of line
// 153 at single speed (9 - 4 + 1) and dot 8 at double (9 - 2 + 1). Two-sided on
// both devices and speeds (gambatte `ly0/lycint152_lyc0irq_*`, `lycEnable/lyc0_*`).
// Fitted with IF_WRITE_LAND_DOTS, whose `_ifw_` tests cross this dot
// (docs/dev/gb-derivations.md, "An IF write replaces the register on its
// M-cycle's second dot").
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

// ---- The mode 0 source's rise is invisible to a halted CPU for 2 T-cycles ----
// GBMicrotest's halted and running arms of one ROM step at different SCX
// (int_hblank_nops_scx* at 1 and 5, int_hblank_halt_scx* at 3 and 7): the
// halted wake is 2 dots behind the running dispatch. Half an M-cycle, a latch
// position, scaled by the CPU's clock. It cancels correctly only with
// STAT_M0_LEAD_T = 2: mooneye hblank_ly_scx_timing-GS is halted and lives where
// the two cancel, while GBMicrotest hblank_int_scx* read STAT and fail any move
// of the readable 3 -> 0 edge (M3_END_EARLY). docs/dev/gb-failure-triage.md A5.
// Measured from the source's `irq_chg_dot`: from the field's `stat_chg_dot` it
// lands two dots late and fails hblank_ly_scx_timing-GS.
// DMG only: wilbertpol's -C / -GS pair asks the same questions of both devices,
// and the CGB's halted latch is not blind at single speed. Applied to the CGB it
// fails gambatte irq_precedence/hdma_vs_m0_scx2_halt, which needs a
// halted/running split in the HDMA-vs-mode-0 arbitration this does not reach.
knob!(M0_HALT_BLIND_DOTS: isize = 2);
// The CGB's values, in dots (not scaled). At double speed a halted CGB sees the
// source the M-cycle it rises in: 1 fails DocBoy
// `double_speed_interrupt_stat_halted_*` and gambatte `halt/m0i*_m0stat_scx2_ds_1` [cgb].
knob!(CGB_M0_HALT_BLIND_DOTS: isize = 0);
knob!(CGB_M0_HALT_BLIND_DS_DOTS: isize = 0);

impl Gb {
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
        // Ages 1..N, not 0..N-1: the halted M-cycle's dots run before this latch,
        // so cycle_counter is one past them (GBMicrotest int_hblank_halt_scx*).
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

// Dots after an LYC write's commit at which a broken match lets the STAT line
// fall (stat_drop_arm): the DMG comparator sees the new LYC one dot into the
// write's M-cycle. The CGB uses it only with CGB_LYC_CMP_LATCH off. Two-sided on
// gambatte `m0enable/lycdisable_ff45_*` [dmg], which break a match ahead of the
// mode-0 source's rise (docs/dev/gb-derivations.md, "A STAT write's cleared
// enables let the line fall at the commit").
knob!(LYC_DROP_LATENCY_DMG: isize = 1);
// 1: an LYC write whose M-cycle holds the line boundary does not drop the line.
// It lands on or after the dot the comparator's LY steps on
// (STAT_LYC_LY_LEAD_DOTS), so a match moved from the ending line to the starting
// one is one level. 0 fails gambatte `lycEnable/ff45_enable_weirdpoint_3` [dmg]
// (silent on hardware). See LYC_PARK_OPEN_DMG for the same write over a line the
// old LYC did not match.
knob!(LYC_DROP_BOUNDARY_SKIP: isize = 1);

impl GbPpu {
    #[inline(always)]
    pub fn stat_write_drop_enables(&self, val: u8) -> u8 {
        (self.lcd_status & 0b1000_0111u8) | (val & 0b0111_1000u8)
    }
}

impl Gb {
    /// A STAT or LYC write commits: a source it disables (an enable cleared, or
    /// the match broken) lets the line fall `lat_dots` later, ahead of the
    /// boundary where the parked byte lands. Without this the edge detector holds
    /// the old level when another source rises inside the same M-cycle, and the
    /// handover is not an edge (gambatte m2enable/m2_late_m0disable_1;
    /// docs/dev/gb-derivations.md, "A STAT write's cleared enables let the line
    /// fall at the commit"). The level is refreshed by every source change until
    /// the latency expires, so a rise inside it is seen with the old enables.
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
        // Inclusive: `> 0` fails six CGB tests (m2enable/*_ds_1) and fixes none.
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
