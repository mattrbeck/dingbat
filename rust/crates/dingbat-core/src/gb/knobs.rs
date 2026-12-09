//! gb.nim's compile-time constants (its lines up to the type section).

use super::*;

knob!(LY_BLIND_SCOPE: isize = 2);

knob!(IF_READ_SAMPLE_T: isize = 0);
knob!(IF_READ_M2_144_TIE_DS: isize = 0);

knob!(TIMER_IRQ_RUN_LEAD: isize = 1);
knob!(STAT_IRQ_LEAD: isize = 0);
knob!(STAT_LYC_LEAD: isize = 0);
knob!(STAT_M0_TAIL_SPEED_SCALED: bool = false);

knob!(STAT_M0_LEAD_T: isize = 2);
knob!(STAT_DISPATCH_MIN_AGE_DS: isize = 0);
knob!(STAT_ENABLE_LATENCY: isize = 0);
knob!(CGB_STAT_ENABLE_LATENCY: isize = 2);

knob!(CGB_LYC_WRITE_DEFER: bool = true);
knob!(CGB_LYC_EDGE_DEFER: bool = true);
knob!(CGB_LYC_EDGE_POLL: bool = false);
knob!(CGB_LYC_EDGE_SCHED_T: isize = 8);
knob!(CGB_LYC_WRITE_DEFER_DS: bool = false);

knob!(CGB_LINE_END_STEPS: bool = true);
knob!(CGB_M2_PULSE_SS: isize = 2);
knob!(CGB_M2_144_PULSE_DS: isize = 1);
knob!(CGB_M1_FALL_FIRST: bool = true);
knob!(CGB_M0_FALL_DS_FIRST: bool = true);
knob!(CGB_LYC153_SRC_HOLD: bool = true);
knob!(CGB_LYC153_HOLD_PAST: isize = 0);
// GB.stat_hold bits
pub const STAT_HOLD_M0: u8 = 1u8;
pub const STAT_HOLD_M2_144: u8 = 2u8;
pub const STAT_LAND_AFTER: u8 = 4u8;
pub const STAT_LYC153_HELD: u8 = 8u8;
pub const STAT_M0_GONE: u8 = 16u8;
knob!(CGB_LYC_CMP_LATCH: bool = true);
knob!(CGB_LYC_LAND_T: isize = 2);
knob!(CGB_LYC_LATCH_PHASE: isize = 0);
knob!(CGB_LYC_BRIDGE: isize = 1);

pub const STAT_ENABLE_EARLY: bool = STAT_ENABLE_LATENCY < 4 || CGB_STAT_ENABLE_LATENCY < 4;

knob!(STAT_M0_LEAD_DOMAIN: bool = STAT_IRQ_LEAD != 0 || STAT_LYC_LEAD != 0);

knob!(STAT_M0_LEAD_FIRST_LINE: bool = false);

knob!(STAT_LYC_LY_LEAD_DOTS: isize = 2);
knob!(STAT_LYC_LY_LEAD_DS: isize = 0);
knob!(VBLANK_IRQ_LEAD: isize = 1);
knob!(LYC_STEPPED_VBLANK_SHUT: isize = 1);
knob!(LCDON_M0_LAG_DS: isize = 8);
knob!(VRAM_WRITE_LINE0_CGB_GRACE: isize = 1);
knob!(VRAM_WRITE_LINE0_OPEN_LEAD: isize = 1);
knob!(STAT_WRITE_LCD_OFF: isize = 1);
knob!(LYC_PARK_OPEN_DMG: isize = 1);
knob!(M0_REQ_LAST_PX: isize = 1);
knob!(STAT_GLITCH_M0_LEAD: isize = 1);
knob!(STAT_M1_LEAD: isize = 1);
pub const STAT_LYC_LY_LEAD_ANY: bool = STAT_LYC_LY_LEAD_DOTS != 0 || STAT_LYC_LY_LEAD_DS != 0;
pub const STAT_IRQ_SPLIT: bool =
    STAT_IRQ_LEAD != 0 || STAT_LYC_LEAD != 0 || STAT_M0_LEAD_T != 0 || STAT_LYC_LY_LEAD_ANY;
const _: () = assert!(
    STAT_IRQ_LEAD == 0 || STAT_LYC_LEAD == 0 || STAT_IRQ_LEAD == STAT_LYC_LEAD,
    "STAT_IRQ_LEAD and STAT_LYC_LEAD drive one domain: set one, or set both equal"
);
pub const STAT_DOMAIN_LEAD: isize =
    if STAT_IRQ_LEAD > STAT_LYC_LEAD { STAT_IRQ_LEAD } else { STAT_LYC_LEAD };

knob!(STAT_READ_SAMPLE: isize = 2);
knob!(STAT_READ_SAMPLE_DS_ADD: isize = 1);

knob!(STAT_M0_FIELD_TAIL: isize = 0);
knob!(STAT_M0_FIELD_TAIL_CGB: isize = 0);
knob!(STAT_M0_TAIL_MAX_MC: isize = 2);
knob!(STAT_M0_FIELD_TAIL_ABSORB: bool = true);
knob!(STAT_MODE3_LAG: isize = 0);
knob!(STAT_MODE3_LAG_CGB: isize = 0);

pub const STAT_M0_TAIL_ANY: bool = STAT_M0_FIELD_TAIL != 0 || STAT_M0_FIELD_TAIL_CGB != 0;

pub const STAT_MODE_LAG_ANY: bool =
    STAT_M0_TAIL_ANY || STAT_MODE3_LAG != 0 || STAT_MODE3_LAG_CGB != 0;

pub const STAT_NO_HOLD: i32 = -1024i32;

knob!(GDMA_SETUP_MCYCLES: isize = 0);

knob!(SERIAL_TAP_DMG: isize = 4);
knob!(SERIAL_TAP_CGB: isize = 4);

knob!(BOOT_ROM_DIV_START_T: isize = 4);

knob!(SERIAL_CPU_SAMPLE_T: isize = 0);

knob!(OAM_WRITE_SAMPLE_END: isize = 1);

knob!(CGB_HALT_EXIT_MCYCLES: isize = 0);
knob!(CGB_HALT_LEAD_LYC_ONLY: isize = 0);
knob!(LYC_SETTLE_HALT_SKIP: bool = true);
knob!(CGB_HALT_LEAD_SKIP_LYC0: isize = if LYC_SETTLE_HALT_SKIP { 0 } else { 1 });
knob!(CGB_HALT_PPU_LEAD: isize = 1);
knob!(OAMDMA_HALT_PAUSE: isize = 1);
knob!(OAMDMA_RESTART_HANDOVER: isize = 1);
knob!(OAMDMA_HALT_GRACE: isize = 1);
knob!(OAMDMA_WAKE_EXTRA: isize = 0);
knob!(OAMDMA_FROZEN_RELEASE: isize = 1);
knob!(CGB_OAM_DMA_START_T: isize = 8);
knob!(GB_POWERUP_WRAM_PATTERN: isize = 1);
knob!(HDMA_SPEEDSWITCH_KILL_W: isize = 1);
knob!(HDMA_DISABLE_GRACE_DOTS: isize = 4);
knob!(HDMA_STEAL_LEAD_DOTS: isize = -1);
knob!(HDMA_GRANT_FETCH_DOTS: isize = 4);
knob!(HDMA_GRANT_BOUNDARY_DOTS: isize = 3);
knob!(HDMA_GRANT_FETCH_HOLD: bool = false);
knob!(HDMA_WRITE_DEFER_LO: isize = 0xFF00);
knob!(HDMA_WRITE_DEFER_HI: isize = 0xFFFF);
knob!(HDMA_STEAL_DELAY_M: isize = 1);
knob!(HDMA_BLOCK_OVERHEAD_BUS: isize = 4);
knob!(VDMA_OAM_BUS_CAPTURE: isize = 1);
knob!(HDMA_HALT_M0_BLIND: isize = 1);
knob!(HDMA_HALT_BLIND_LAG: isize = 2);
knob!(HDMA_HALT_BLIND_LAG_DS: isize = 0);
knob!(HDMA_HALT_REQ: isize = 1);
knob!(HDMA_WAKE_BLIND_DOTS: isize = 4);
knob!(HDMA_WAKE_M0_MARGIN: isize = 4);
knob!(HDMA_OVERHEAD_LEADS: isize = if HDMA_GRANT_FETCH_DOTS >= 0 { 0 } else { 1 });
knob!(HDMA_VISIBLE_DOTS: isize = 4 + 4 * CGB_HALT_PPU_LEAD);
knob!(CGB_HALT_PPU_LEAD_DOTS: isize = 4 * CGB_HALT_PPU_LEAD);
pub const CGB_HALT_PPU_LEAD_ANY: bool = CGB_HALT_PPU_LEAD_DOTS != 0;

knob!(CGB_WX_LATENCY: isize = 1);
knob!(CGB_WE_ENABLE_LATE: isize = 1);
pub const WIN_LX_OFF_V: i32 = -128i32;
knob!(CGB_WX_LATE_SS: isize = 1);
knob!(SCX_WRAP_BORROW: isize = 1);
knob!(WIN_REVOKE_DS_PUSH: isize = 1);
knob!(WIN_CARRY_HEAD_DROP: isize = 1);
knob!(CGB_WE_DISABLE_LATE: isize = 2);
knob!(WIN_TAIL_PASSED_MATCH: isize = 1);
knob!(CGB_WE_ENABLE_FETCH_LATE: isize = 2);
knob!(HDMA_START_GRANT_FETCH: isize = 2);
knob!(GDMA_GRANT_FETCH: isize = 1);
knob!(HDMA_LCD_OFF_BLOCK: isize = 1);
knob!(VDMA_OVERHEAD_FREES_BUS: isize = 1);
knob!(HDMA_BOUNDARY_ACQUIRE: isize = 1);
knob!(VDMA_BUS_RESIDUE: isize = 1);
knob!(VDMA_M3_PORT: isize = 1);
knob!(HDMA_LCD_OFF_EDGE: isize = 1);
knob!(HDMA_LCDON_LINE0_M0: isize = 1);
knob!(HDMA_LCDON_LINE0_LAG: isize = 1);
knob!(IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD: isize = 2);
knob!(CGB_WY_LATENCY: isize = 4);
knob!(CGB_SCY_LATENCY: isize = 2);
knob!(CGB_SCX_LATENCY: isize = 2);
knob!(CGB_LCDC_LATENCY: isize = 0);
knob!(CGB_OBJ_SIZE_LATENCY: isize = 3);
knob!(CGB_OBJ_SCAN_LEAD: isize = 2);
knob!(CGB_MAP_LATENCY: isize = 2);
knob!(CGB_TDSEL_LATENCY: isize = 1);
knob!(CGB_TDSEL_GLITCH: bool = true);
knob!(CGB_TDSEL_IDX_DOTS: isize = 8);
pub const CGB_TDSEL_ANY: bool = CGB_TDSEL_LATENCY != 0 || CGB_TDSEL_GLITCH;
pub const CGB_MAP_ANY: bool = CGB_MAP_LATENCY != 0;
knob!(CGB_WY_LATCH_LATENCY: isize = 0);
knob!(WIN_CHECK_DEFER_CGB: isize = 5);
knob!(WIN_CHECK_DEFER_CGB_DS: isize = 1);
knob!(WIN_CHECK_DEFER_DMG: isize = 1);
knob!(WIN_LINE0_CHECK_DOT_CGB: isize = 5);
knob!(WIN_LINE0_CHECK_DOT_CGB_DS: isize = 5);
knob!(WIN_CHECK_CUT_DOTS: isize = 2);
knob!(WIN_CHECK_CUT_DOTS_DS: isize = 3);
knob!(WIN_LINE_CHECK_DOT_SS: isize = 1);
const _: () = assert!(WIN_LINE_CHECK_DOT_SS >= 0 && WIN_LINE_CHECK_DOT_SS <= 3);
pub const WIN_CHECK_DEFER_ANY: bool =
    WIN_CHECK_DEFER_CGB != 0 || WIN_CHECK_DEFER_DMG != 0 || WIN_LINE0_CHECK_DOT_CGB != 0;
knob!(WIN_EN_ABORT: isize = 1);
knob!(WIN_ABORT_COL_LEAD: isize = 1);
knob!(WIN_ABORT_PUSH_POS: bool = true);
knob!(WIN_OFF_BG_ROW: bool = true);
knob!(WIN_EN_HOLD: isize = 2);
knob!(CGB_WIN_EN_HOLD: isize = 0);
knob!(WIN_EN_HOLD_BACK: isize = 1);
knob!(WIN_EN_HOLD_ZERO: isize = 2);
knob!(CGB_WIN_EN_DEFER: isize = 5);
knob!(CGB_WIN_REVOKE_KEEP: isize = 1);
knob!(CGB_WIN_CUT_PLANES: bool = true);
knob!(CGB_WIN_FALL_MATCH: bool = true);
knob!(CGB_WIN_REVOKE_LAG: isize = 1);
knob!(CGB_WIN_REVOKE_DS_TRIM: isize = 1);
knob!(DMG_WIN_EN_REVOKE: isize = 1);
pub const WIN_EN_REVOKE_ANY: bool = CGB_WIN_EN_DEFER != 0 || DMG_WIN_EN_REVOKE != 0;
knob!(WIN_LINE_START_WX: isize = 6);
knob!(WIN_HEAD_ABSORB: isize = 1);
knob!(WIN_WX0_PHASE: isize = 1);
knob!(WIN_WX0_SCX_DOT: isize = 1);
knob!(CGB_WX0_TILE1_ZERO: isize = 1);
knob!(WIN_FINE_PAD: isize = 1);
knob!(WIN_LINE_START_LATCH: isize = 1);
knob!(WIN_HEAD_LATE_DOT: isize = 85);
knob!(WIN_START_PRE_PIXEL: isize = 1);
knob!(WIN_HEAD_WX_SCAN: isize = 1);
knob!(CGB_WIN_RETRIG_LATCH: isize = 1);
knob!(WIN_PRE_PX_PHASE: isize = 1);
knob!(WIN_RESTART_COUNTER: isize = 0);
knob!(CGB_WIN_RESTART_COUNTER: isize = 0);
knob!(WIN_TAIL_FETCH: isize = 1);
knob!(DMG_WIN_START_LAST_PX: isize = 0);
knob!(DMG_WIN_LAST_PX_CARRY: isize = 1);
knob!(WIN_CARRY_TILE: isize = 1);
knob!(WIN_CARRY_REACT_LINES: isize = 1);
knob!(WIN_TAIL_FLAG_LEAD: isize = 1);
knob!(CGB_WIN_TAIL_LAST: isize = 1);
knob!(OBJ_BG_RUN: isize = 4);
knob!(M3_THROWAWAY_DOTS: isize = 4);
knob!(OBJ_ABORT: isize = 1);
knob!(CGB_OBJ_ABORT: isize = 0);
knob!(OBJ_ABORT_LEAD: isize = 2);
knob!(OBJ_ABORT_FLAG_HOLD: isize = 0);
knob!(OBJ_ABORT_LATE: bool = true);
knob!(MIXER_PRIORITY_BACK: isize = 1);
knob!(BG_EN_AT_MIX: isize = 1);
knob!(MIXER_PALETTE_BACK: isize = 2);
knob!(MIXER_PALETTE_OR: isize = 1);
knob!(MIXER_DOT_LAG: isize = 1);
knob!(MIXER_TAIL_HBLANK: isize = 1);
pub const NO_LCDC2_FLIP: i32 = i32::MIN;
pub const OBJ_FIX_OFF: i32 = i32::MAX;
pub const OBJ_HI_DOT_OFF: i32 = -(1i32 << 20);
pub const OBJ_ABORT_LAST_OFF: i32 = i32::MIN / 2;
pub const NO_TDSEL_CHANGE: i32 = i32::MIN;
pub const NO_MAP_CHANGE: i32 = i32::MIN;
pub const TDSEL_ADDR_OFF: i32 = -1i32;
pub const TDSEL_ADDR_BANK: isize = 13;
pub const TDSEL_IDX_SHIFT: isize = 14;
knob!(MIXER_TAIL_DOTS: isize = 1);
knob!(MIXER_HEAD_LINGER: isize = 1);
knob!(MIXER_PALETTE_OR_HEAD: isize = 0);
knob!(MIX_HOLD: isize = 4);
knob!(CGB_MIXER_LATENCY: isize = 1);
knob!(CGB_LCDC_MIXER_LATENCY: isize = 1);
knob!(CGB_LATENCY_CAP: isize = 1);
pub const CGB_LCDC_LATENCY_ANY: bool = CGB_LCDC_LATENCY != 0;
pub const CGB_WY_LATENCY_ANY: bool = CGB_WY_LATENCY != 0 || CGB_WY_LATCH_LATENCY != 0;
pub const CGB_WRITE_LATENCY_ANY: bool = CGB_WX_LATENCY != 0
    || CGB_SCY_LATENCY != 0
    || CGB_SCX_LATENCY != 0
    || CGB_LCDC_LATENCY_ANY
    || CGB_WY_LATENCY_ANY;

knob!(LCD_ON_LINE0_TRIM: i32 = 0);
knob!(LCD_ON_LINE1_TRIM: i32 = 0);
pub const LCD_ON_TRIM_ANY: bool = LCD_ON_LINE0_TRIM != 0 || LCD_ON_LINE1_TRIM != 0;

knob!(SCX_FINE_LATCH_LIVE: bool = true);
knob!(SCX_LIVE_BORROW_LATCHED: bool = true);
knob!(SCX_FINE_LATCH_WRAP: i32 = 8);
knob!(SCX_STORE_STALL_DOTS: i32 = 0);
