//! gb.nim's type section: every GB type, and the machine `Gb` (Nim `GB`).

use super::*;

use core::ops::{Deref, DerefMut};

// ---- Cartridge / MBC ----

nim_enum! {
    pub enum CgbFlag { None, Support, Exclusive }
}

// The buses an OAM DMA can own and a CPU access can collide with (Pan Docs
// "OAM DMA bus conflicts"). External: cartridge ROM and SRAM; Video: VRAM;
// Wram: WRAM and echo, CGB only, since on DMG WRAM hangs off the external bus and
// only HRAM is safe; None: OAM, $FEA0-$FEFF, IO, HRAM, IE.
nim_enum! {
    pub enum GbDmaBus { None, External, Video, Wram }
}

// The boot hand-off's register / DIV seed table (skip_boot): mooneye
// acceptance `boot_regs-*` / `boot_div-*` and Pan Docs "Power-Up Sequence".
// Many-to-one from GbRevision, as mooneye ships one `boot_regs-` ROM per group
// of revisions (one `boot_regs-cgbABCDE`).
nim_enum! {
    pub enum GbBootModel { Dmg0, DmgAbc, Mgb, Sgb, Sgb2, Cgb0, CgbAbcde, Agb }
}
// The silicon revision. Emulation code never branches on it: gb_quirks_for
// resolves it once into GbQuirks; docs/dev/gb-hardware-revisions.md.
nim_enum! {
    pub enum GbRevision {
        Dmg0, DmgAbc, Mgb, Sgb, Sgb2,
        Cgb0, CgbAb, CgbC, CgbD, CgbE,
        Agb,
    }
}
// What $FEA0-$FEFF answers (Pan Docs "FEA0-FEFF range", whose `FFAx` is a typo
// for `FEAx`); $FF on all of them while OAM is blocked.
// Zero: DMG / MGB / SGB / SGB2 read $00 (and corrupt OAM during the OAM block),
// writes dropped.
// RamMasked: CGB 0 / A / B / C, RAM with address bits 3 and 4 masked, 96
// addresses on 24 cells. Pan Docs gives no mask; `cgb-acid-hell` writes $55 to
// $FEA0 and $44 to $FEB8, reads $FEA0 back, and its reference is the not-$55
// branch.
// RamPlain: CGB D, no mask (`cgb-acid-hell`'s SORRY screen is right there).
// NibbleEcho: CGB E / AGB / AGS / GBP, not RAM: the low address byte's high
// nibble twice ($FEAx -> $AA), writes dropped.
nim_enum! {
    pub enum GbUnusableRegion { Zero, RamMasked, RamPlain, NibbleEcho }
}

#[derive(Clone, Copy, Default)]
pub struct GbQuirks {
    // CGB 0, A/B: the NRx4 extra length clock fires whenever the counter was
    // disabled, whether or not the write enables it. SameSuite
    // `*_extra_length_clocking-cgb0B`, whose source documents the CGB-C fix.
    pub length_clock_any_nrx4: bool,
    // CGB D and later: a mid-mode-3 palette write reaches the mixer without
    // CGB_MIXER_LATENCY's dot; LCDC keeps it (gb_lcdc_mixer_latency). mealybug
    // `m3_bgp_change` is pixel-exact on `_cgb_c` with the dot and `_cgb_d`
    // without. Not the AGB: mealybug has no `_agb` capture and AGE's `agb` rows
    // score the current behaviour.
    pub mixer_write_immediate: bool,
    // AGB: a WX write reaches the comparator CGB_WX_LATENCY dots late. AGB SP
    // photograph of gbprobe page 32 WX (docs/dev/flashcart-runbook.md).
    pub wx_write_late: bool,
    // CGB D and later latch SCY once per BG fetch, at the map read; C and
    // earlier sample it on each of the three reads. Two-sided from mealybug
    // `m3_scy_change` `_cgb_c` against `_cgb_d`. The AGB follows D: its SP
    // photograph of gbprobe page 31 SCY is pixel-identical to the latched render.
    pub scy_fetch_latch: bool,
    // CGB 0 / A / B / C: a PCM12 read on the cycle a square's duty step lands
    // reads 0 for that channel if its output was 0 before the step. SameSuite
    // `channel_1_freq_change_timing-cgb0BC` cells 4 and 15 read $0f where `-A` /
    // `-cgbDE` read $ff. Not modelled: channel 4's arm (SameSuite apu/README.md)
    // and the double-speed envelope-tick arm (`channel_{1,2}_nrx2_glitch`,
    // `channel_1_volume`).
    pub pcm_read_edge_zero: bool,
    // CGB 0 / A / B / C: where a double-speed square trigger lands
    // (SQ_START_HALF_RATE_LEAD_T, gb_trigger_pickup).
    pub cgb_c_or_older: bool,
    // CGB D / E: a square's frequency timer reloads on the 2 MHz half of the
    // tick after a duty step, so an NR13/NR14 write half a tick after the step
    // still sets the period counted from it (sq_reload_step); inert at single
    // speed. Cell 10 of SameSuite `channel_1_freq_change_timing-cgbDE` and DocBoy
    // `double_speed_apu_ch1_change_period_nr1*`. Undoing the step for an NR14
    // write instead moves the duty position, which DocBoy's tests see.
    pub square_reload_halftick: bool,
    // CGB D / E / AGB: on the M-cycle LY advances, STAT's LY = LYC bit holds the
    // previous LY's comparison instead of reading clear. wilbertpol
    // `acceptance/gpu/ly_lyc*-C` (scored on CGB E); CGB C is unmeasured.
    pub lyc_compare_hold: bool,
    // CGB E: the CPU's OAM read lock reopens 5 dots after the mode 3 -> 0 flag,
    // not 4 (OAM_READ_M0_OPEN_DOTS). AGE `oam/oam-read-dmgC-cgbBC` against
    // `oam/oam-read-cgbE`; `vram/vram-read-cgbBCE` says mode 3's length is
    // revision-flat. CGB D is unmeasured and keeps the C behaviour.
    pub oam_read_open_late: bool,
    // CGB E: the first KEY1 switch after an APU power-on puts a running square's
    // next step on the re-phased 2 MHz grid's previous edge
    // (APU_SPSW_REPHASE_LEAD3_T, 1 T), not the 1 MHz grid's
    // (APU_SPSW_REPHASE_LEAD_T, 3 T). DocBoy
    // `double_speed/apu/ch2/speed_switch_to_double_apu_ch2_volume_sweep_*` (a CGB
    // E; 2 T and 3 T fail). CGB C keeps 3 T: gambatte's `speedchange*` duty
    // ladder (cgb04c; docs/dev/gb-failure-triage.md H2). CGB D and AGB unmeasured.
    pub spsw_apu_rephase_2mhz: bool,
    // CGB E: at double speed the DIV-APU step's envelope clock reaches the
    // channels ENV_CLOCK_DS_LATE_T after the step, so a PCM12 read on the step's
    // M-cycle sees the old volume; a length clock lands at once. DocBoy
    // `double_speed/apu/ch2/double_speed_apu_ch2_volume_sweep*` (a CGB E);
    // black-box probe runs agree for CGB E and show CGB C stepping at once. At
    // single speed the read comes after it (SameSuite `channel_1_volume_div`).
    // CGB D and AGB unmeasured.
    pub env_clock_ds_late: bool,
    // CGB E: the aborted-halt speed switch leaf's oscillator hold is one
    // M-cycle where CGB B and C lose two (SPEED_SWITCH_IRQ_LEAF_HOLD_T, timer.rs);
    // c-sp's `spsw-interrupts.inc` encodes the same difference as `OFS_B`. CGB D
    // and AGB unmeasured.
    pub spsw_irq_leaf_hold_short: bool,
    // CGB E: the KEY1 switch's DIV reset reaches the middle TIMA taps (bits 5,
    // 7) as early as the high ones, not an M-cycle later with the low tap
    // (SPEED_SWITCH_DIV_SLOW_BIT 9 -> 5). AGE `speed-switch/spsw-tima-cgbBC`
    // against `spsw-tima-cgbE` (`DEF OFS EQU 1`). CGB D and AGB unmeasured.
    pub spsw_div_mid_taps_slow: bool,
    // CGB D / E / AGB: STAT bits 0 and 1 change together at the end of mode 1
    // ($81 -> $82); earlier machines read mode 0 for an M-cycle there. AGE
    // `stat-mode/stat-mode-dmgC-cgbBC` against `stat-mode-cgbE` (the `M1E`
    // byte), with per-unit hardware records in their headers.
    pub m1_end_no_mode0: bool,
    // CGB D / E / AGB: an $FF44 read sees the LY 153 -> 0 snapback one CPU
    // M-cycle later, single speed only (every CGB takes the late edge at double
    // speed); LY153_READ_SNAP_CGB is the dot. AGE `ly/ly-dmgC-cgbBC` and
    // `ly/ly-cgbE` differ in one single-speed expected byte (`L99`).
    pub ly_read_edge_late: bool,
    pub unusable_region: GbUnusableRegion,
}

/// Nim `Mbc` and its subtypes: the base fields, then the subtype's own in `kind`.
#[derive(Clone, Default)]
pub struct Mbc {
    pub rom_identity: u32,
    pub rom_file_size: usize,
    pub rom: Vec<u8>,
    pub ram: Vec<u8>,
    pub sav_path: String,
    pub has_battery: bool,
    pub ram_dirty: bool,
    pub save_error: String,
    pub save_error_new: bool,
    pub flat_rom: bool,
    pub rom_lo_base: usize,
    pub rom_hi_base: usize,
    pub kind: MbcKind,
}

#[derive(Clone, Default)]
pub enum MbcKind {
    #[default]
    Rom,
    Mbc1(Mbc1),
    Mbc2(Mbc2),
    Mbc3(Mbc3),
    Mbc5(Mbc5),
    /// Defined in mbc.rs (Nim mbc/mbc.nim: `Mbc5Rumble = ref object of Mbc5`).
    Mbc5Rumble(Mbc5Rumble),
    Mbc7(Mbc7),
    Huc1(Huc1),
    Huc3(Huc3),
    Mmm01(Mmm01),
    Mbc6(Mbc6),
    PocketCamera(PocketCamera),
    Tama5(Tama5),
}

macro_rules! mbc_accessors {
    ($($get:ident, $get_ref:ident, $var:ident, $ty:ident;)*) => {
        impl Mbc {
            $(
                #[inline]
                pub fn $get(&mut self) -> &mut $ty {
                    match &mut self.kind {
                        MbcKind::$var(x) => x,
                        _ => panic!(concat!("cartridge is not ", stringify!($ty))),
                    }
                }
                #[inline]
                pub fn $get_ref(&self) -> &$ty {
                    match &self.kind {
                        MbcKind::$var(x) => x,
                        _ => panic!(concat!("cartridge is not ", stringify!($ty))),
                    }
                }
            )*
        }
    };
}

mbc_accessors! {
    mbc1, mbc1_ref, Mbc1, Mbc1;
    mbc2, mbc2_ref, Mbc2, Mbc2;
    mbc3, mbc3_ref, Mbc3, Mbc3;
    mbc5, mbc5_ref, Mbc5, Mbc5;
    mbc5_rumble, mbc5_rumble_ref, Mbc5Rumble, Mbc5Rumble;
    mbc7, mbc7_ref, Mbc7, Mbc7;
    huc1, huc1_ref, Huc1, Huc1;
    huc3, huc3_ref, Huc3, Huc3;
    mmm01, mmm01_ref, Mmm01, Mmm01;
    mbc6, mbc6_ref, Mbc6, Mbc6;
    camera, camera_ref, PocketCamera, PocketCamera;
    tama5, tama5_ref, Tama5, Tama5;
}

#[derive(Clone, Default)]
pub struct Mbc1 {
    pub ram_enabled: bool,
    pub mode: u8,
    pub reg1: u8,
    pub reg2: u8,
    pub multicart: bool,
}

#[derive(Clone, Default)]
pub struct Mbc2 {
    pub ram_enabled: bool,
    pub rom_bank: u8,
}

#[derive(Clone, Default)]
pub struct Mbc3 {
    pub ram_enabled: bool,
    pub rom_bank_num: u8,
    pub ram_bank_num: u8,
    pub has_rtc: bool,
    pub rtc_live: [u8; 5],
    pub rtc_latched: [u8; 5],
    pub rtc_latch_prev: u8,
    pub rtc_halt_remaining: isize,
}

#[derive(Clone, Default)]
pub struct Mbc5 {
    pub ram_enabled: bool,
    pub rom_bank_num: u16,
    pub ram_bank_num: u8,
}

// Cart type 0x22 (Kirby Tilt 'n' Tumble, Command Master).
#[derive(Clone, Default)]
pub struct Mbc7 {
    pub ram_enabled: bool,
    pub ram_enable2: bool,
    pub rom_bank_num: u8,
    pub accel_x: f64,
    pub accel_y: f64,
    pub x_sample: u16,
    pub y_sample: u16,
    // A 0x55 arms the latch and the 0xAA samples only then (Pan Docs:
    // re-latching without erasing first yields no change).
    pub latch_armed: bool,
    pub pin_do: bool,
    pub pin_di: bool,
    pub pin_clk: bool,
    pub pin_cs: bool,
    pub instr_shift: u16,
    pub data_reg: u16,
    pub bits_to_shift: isize,
    pub write_enabled: bool,
}

#[derive(Clone, Default)]
pub struct Huc1 {
    pub bank_low: u8,
    pub bank_high: u8,
    pub ir_mode: bool,
    pub cart_ir: bool,
}

#[derive(Clone)]
pub struct Huc3 {
    pub rom_bank_num: u8,
    pub ram_bank_num: u8,
    pub mode: u8,
    pub regs: [u8; 256],
    pub access_addr: u8,
    pub mailbox: u8,
    pub response: u8,
    pub last_second: i64,
    pub cart_ir: bool,
}

impl Default for Huc3 {
    fn default() -> Self {
        Huc3 {
            rom_bank_num: 0,
            ram_bank_num: 0,
            mode: 0,
            regs: [0; 256],
            access_addr: 0,
            mailbox: 0,
            response: 0,
            last_second: 0,
            cart_ir: false,
        }
    }
}

// Cart types 0x0B-0x0D (Taito Variety Pack, Momotarou Collection 2 and the
// other multi-game compilations).
#[derive(Clone, Default)]
pub struct Mmm01 {
    pub ram_enabled: bool,
    pub mapped: bool,
    pub rom_bank_low: u8,
    pub rom_bank_mid: u8,
    pub rom_bank_high: u8,
    pub ram_bank_low: u8,
    pub ram_bank_high: u8,
    pub rom_bank_mask: u8,
    pub ram_bank_mask: u8,
    pub mbc1_mode: bool,
    pub mode_locked: bool,
    pub multiplex: bool,
    pub rom_rotate: usize,
}

// Cart type 0x20 (Net de Get - Minigame @ 100): the game downloads minigames
// into the flash over the Mobile Adapter.
#[derive(Clone, Default)]
pub struct Mbc6 {
    pub ram_enabled: bool,
    pub ram_bank_a: u8,
    pub ram_bank_b: u8,
    pub rom_bank_a: u8,
    pub rom_bank_b: u8,
    pub flash_select_a: bool,
    pub flash_select_b: bool,
    pub flash_enabled: bool,
    pub flash_write_enabled: bool,
    pub flash: Vec<u8>,
    pub flash_hidden: Vec<u8>,
    pub flash_sector0_protected: bool,
    pub flash_read_mode: u8,
    pub flash_status: u8,
    pub flash_cmd_step: isize,
    pub flash_setup: u8,
    pub flash_program_addr: isize,
    pub flash_program_hidden: bool,
}

#[derive(Clone)]
pub struct PocketCamera {
    pub ram_enabled: bool,
    pub rom_bank_num: u8,
    pub ram_bank_num: u8,
    pub regs_mapped: bool,
    pub regs: [u8; 0x36],
    pub capture_cycles_left: isize,
    pub sensor: Option<fn(isize, isize) -> u8>,
}

impl Default for PocketCamera {
    fn default() -> Self {
        PocketCamera {
            ram_enabled: false,
            rom_bank_num: 0,
            ram_bank_num: 0,
            regs_mapped: false,
            regs: [0; 0x36],
            capture_cycles_left: 0,
            sensor: None,
        }
    }
}

// Cart type 0xFD (Game de Hakken!! Tamagotchi Osutchi to Mesutchi): a 4-bit
// MCU with 32 bytes of SRAM and a TC8521AM real-time clock.
#[derive(Clone, Default)]
pub struct Tama5 {
    pub reg_index: u8,
    pub regs: [u8; 16],
    pub rtc_pages: [[u8; 13]; 4],
    pub page_reg: u8,
    pub last_second: i64,
}

// ---- CPU ----

#[derive(Clone, Default)]
pub struct GbCpu {
    pub af: u16,
    pub bc: u16,
    pub de: u16,
    pub hl: u16,
    pub pc: u16,
    pub sp: u16,
    pub ime: bool,
    pub halted: bool,
    pub halt_bug: bool,
    pub locked: bool,
    pub stopped: bool,
    pub halt_ppu_debt: i32,
    pub ime_set_cycle: CycleCount,
    pub cached_hl: isize,
    pub wl_edge: bool,
    pub wl_from: u16,
    pub wl_head: i32,
    pub wl_head_from: u16,
    pub wl_snap: [u16; 5],
    pub wl_stamp: CycleCount,
    pub wl_writes: isize,
    pub wl_halt_fail: CycleCount,
    pub wl_halt_m3: bool,
    pub cur_opcode: u8,
}

// ---- Interrupts ----

#[derive(Clone, Default)]
pub struct GbInterrupts {
    pub vblank_interrupt: bool,
    pub lcd_stat_interrupt: bool,
    pub timer_interrupt: bool,
    pub timer_interrupt_early: bool,
    pub clear_line: u16,
    pub clear_until: CycleCount,
    pub serial_interrupt: bool,
    pub joypad_interrupt: bool,
    pub vblank_enabled: bool,
    pub lcd_stat_enabled: bool,
    pub timer_enabled: bool,
    pub serial_enabled: bool,
    pub joypad_enabled: bool,
    pub top_3_ie_bits: u8,
    pub if_prev: u8,
}

// ---- Serial ----

/// Nim `GbSerialDriver = ref object of RootObj`: whatever is plugged into the
/// link port. The base instance is the no-cable default.
#[derive(Clone, Default)]
pub struct GbSerialDriver {
    pub kind: GbSerialDriverKind,
}

// `Base` is the Nim base type (no cable). Methods dispatch in serial.rs.
#[derive(Clone, Default)]
pub enum GbSerialDriverKind {
    #[default]
    Base,
    /// printer.nim `GbPrinterDriver` (printer.rs).
    Printer(GbPrinterDriver),
    /// link.nim `LockstepGbSerialDriver` (link.rs; ownership rule at its top).
    Lockstep(LockstepGbSerialDriver),
}

#[derive(Clone, Default)]
pub struct GbSerial {
    pub sb: u8,
    pub sc: u8,
    pub out_latch: u8,
    pub bits_remaining: isize,
    pub clock_history: u8,
    pub master_clock: bool,
    pub shifting: bool,
    pub driver: Option<Box<GbSerialDriver>>,
    pub edge_cycle: CycleCount,
    pub pre_master: bool,
    pub pre_sb: u8,
    pub pre_sc: u8,
    pub pre_bits: isize,
    pub pre_irq: bool,
}

// ---- Timer ----

#[derive(Clone, Default)]
pub struct GbTimer {
    pub tdiv: u16,
    pub tima: u8,
    pub tma: u8,
    pub enabled: bool,
    pub clock_select: u8,
    pub bit_for_tima: u32,
    pub previous_bit: bool,
    pub countdown: isize,
    pub hold_t: isize,
}

// ---- Joypad ----

#[derive(Clone, Default)]
pub struct GbJoypad {
    pub button_keys: bool,
    pub direction_keys: bool,
    pub down: bool,
    pub up: bool,
    pub left: bool,
    pub right: bool,
    pub start: bool,
    pub jselect: bool,
    pub b: bool,
    pub a: bool,
    pub prev_lines: u8,
}

// ---- SGB ----

#[derive(Clone)]
pub struct SgbState {
    pub prev_lines: u8,
    pub receiving: bool,
    pub pending: bool,
    pub bit_count: usize,
    pub packet: [u8; 16],
    pub group: [u8; 7 * 16],
    pub pkt_index: usize,
    pub pkt_total: usize,
    pub pal: [u16; 4 * 4],
    pub attr: [u8; 20 * 18],
    /// 512 * 4 entries
    pub syspal: Vec<u16>,
    pub atf: [u8; 45 * 90],
    /// 256 * 32 bytes
    pub chr: Vec<u8>,
    pub map: [u16; 32 * 28],
    pub border_pal: [u16; 3 * 16],
    pub border: Vec<u16>,
    pub border_valid: bool,
    pub border_dirty: bool,
    pub border_gen: u32,
    pub mask: u8,
    pub frozen: Vec<u16>,
    // ICON_EN bit 2 suppresses all further packets (Pan Docs, SGB command
    // system); multi-game paks set it before chain-loading. Nothing documented
    // clears it.
    pub packets_locked: bool,
    pub players: u8,
    pub cur_player: u8,
}

impl Default for SgbState {
    fn default() -> Self {
        SgbState {
            prev_lines: 0,
            receiving: false,
            pending: false,
            bit_count: 0,
            packet: [0; 16],
            group: [0; 7 * 16],
            pkt_index: 0,
            pkt_total: 0,
            pal: [0; 4 * 4],
            attr: [0; 20 * 18],
            syspal: zeroed(512 * 4),
            atf: [0; 45 * 90],
            chr: zeroed(256 * 32),
            map: [0; 32 * 28],
            border_pal: [0; 3 * 16],
            border: Vec::new(),
            border_valid: false,
            border_dirty: false,
            border_gen: 0,
            mask: 0,
            frozen: Vec::new(),
            packets_locked: false,
            players: 0,
            cur_player: 0,
        }
    }
}

// ---- PPU ----

#[derive(Clone, Copy, Default)]
pub struct GbPixel {
    pub color: u8,
    pub palette: u8,
    pub oam_idx: u8,
    pub obj_to_bg: u8,
}

#[derive(Clone, Copy, Default)]
pub struct GbMixHold {
    pub bg: GbPixel,
    pub sp: GbPixel,
}

#[derive(Clone, Copy, Default)]
pub struct GbPixelFifo {
    pub data: [GbPixel; 16],
    pub head: usize,
    pub tail: usize,
    pub size: isize,
}

#[derive(Clone, Copy, Default)]
pub struct GbSprite {
    pub y: u8,
    pub x: u8,
    pub tile_num: u8,
    pub attributes: u8,
    pub oam_idx: u8,
}

#[derive(Clone)]
pub struct GbPpu {
    pub lcd_control: u8,
    pub lcd_status: u8,
    pub scy: u8,
    pub scx: u8,
    pub ly: u8,
    pub lyc: u8,
    pub bgp: [u8; 4],
    pub obp0: [u8; 4],
    pub obp1: [u8; 4],
    pub wy: u8,
    pub wx: u8,
    pub vram_bank: u8,
    pub pram: [u8; 64],
    pub palette_index: u8,
    pub auto_increment: bool,
    pub obj_pram: [u8; 64],
    pub obj_palette_index: u8,
    pub obj_auto_increment: bool,
    pub vram: [Vec<u8>; 2],
    pub sprite_table: Vec<u8>,
    pub hdma5: u8,
    pub hdma_src: u16,
    pub hdma_dst: u16,
    pub hdma_active: bool,
    pub hdma_copying: bool,
    pub hdma_block_due: bool,
    pub hdma_seen_mode: u8,
    pub hdma_halt_dot: i32,
    pub hdma_due_delay: i8,
    pub hdma_due_deadline: i32,
    pub hdma_due_dot: i32,
    pub hdma_kill_from: i32,
    pub hdma_bytes_held: bool,
    pub hdma_hold_from: i32,
    pub hdma_hold_until: i32,
    pub hdma_held_dst: u16,
    pub hdma_held: [u8; 16],
    // The frame drawn right after LCDC.7 rises is not shown: the panel stays
    // blank until the first vblank (Pan Docs, LCDC). Not on SGB, where the TV
    // keeps the frozen picture.
    pub lcd_on_first_frame: bool,
    // The framebuffer is a blank panel, on a DMG "whiter than color #0" (Pan
    // Docs, LCDC.7), which the greys cannot show; the test harness compares it
    // as such.
    pub panel_blank: bool,
    pub window_trigger: bool,
    pub current_window_line: isize,
    pub old_stat_flag: bool,
    pub win_check_dot: i32,
    pub win_check_dot2: i32,
    pub win_check_wr: u8,
    pub wy_cmp: u8,
    pub stat_drop_pending: bool,
    pub stat_drop_level: bool,
    pub stat_drop_dot: i32,
    pub stat_write_pending: bool,
    pub lcdc2_flip: [i32; 2],
    pub first_line: bool,
    pub lcdon_lines: u8,
    pub cycle_counter: i32,
    pub read_mode: u8,
    pub stat_chg_dot: i32,
    pub stat_wr_dot: i16,
    pub stat_prev_mode: u8,
    pub irq_mode: u8,
    pub irq_ly: u8,
    pub irq_chg_dot: i16,
    pub stat_if_dot: i32,
    pub stat_if_ly: u8,
    pub stat_if_m0: bool,
    pub stat_if_m0_rise: bool,
    pub dots_since_frame: i32,
    // Nim's `sgb_pal` / `sgb_attr` are raw pointers into `gb.sgb.pal` /
    // `gb.sgb.attr`. Here they are flags, true where Nim's pointer is non-nil;
    // read the tables through `gb.sgb`.
    pub sgb_pal: bool,
    pub sgb_attr: bool,
    pub framebuffer: Vec<u16>,
    pub frame: bool,
    pub ran_bios: bool,
}

impl Default for GbPpu {
    fn default() -> Self {
        GbPpu {
            lcd_control: 0,
            lcd_status: 0,
            scy: 0,
            scx: 0,
            ly: 0,
            lyc: 0,
            bgp: [0; 4],
            obp0: [0; 4],
            obp1: [0; 4],
            wy: 0,
            wx: 0,
            vram_bank: 0,
            pram: [0; 64],
            palette_index: 0,
            auto_increment: false,
            obj_pram: [0; 64],
            obj_palette_index: 0,
            obj_auto_increment: false,
            vram: [Vec::new(), Vec::new()],
            sprite_table: Vec::new(),
            hdma5: 0,
            hdma_src: 0,
            hdma_dst: 0,
            hdma_active: false,
            hdma_copying: false,
            hdma_block_due: false,
            hdma_seen_mode: 0,
            hdma_halt_dot: 0,
            hdma_due_delay: 0,
            hdma_due_deadline: 0,
            hdma_due_dot: 0,
            hdma_kill_from: 0,
            hdma_bytes_held: false,
            hdma_hold_from: 0,
            hdma_hold_until: 0,
            hdma_held_dst: 0,
            hdma_held: [0; 16],
            lcd_on_first_frame: false,
            panel_blank: false,
            window_trigger: false,
            current_window_line: 0,
            old_stat_flag: false,
            win_check_dot: 0,
            win_check_dot2: 0,
            win_check_wr: 0,
            wy_cmp: 0,
            stat_drop_pending: false,
            stat_drop_level: false,
            stat_drop_dot: 0,
            stat_write_pending: false,
            lcdc2_flip: [0; 2],
            first_line: false,
            lcdon_lines: 0,
            cycle_counter: 0,
            read_mode: 0,
            stat_chg_dot: 0,
            stat_wr_dot: 0,
            stat_prev_mode: 0,
            irq_mode: 0,
            irq_ly: 0,
            irq_chg_dot: 0,
            stat_if_dot: 0,
            stat_if_ly: 0,
            stat_if_m0: false,
            stat_if_m0_rise: false,
            dots_since_frame: 0,
            sgb_pal: false,
            sgb_attr: false,
            framebuffer: Vec::new(),
            frame: false,
            ran_bios: false,
        }
    }
}

nim_enum! {
    pub enum FetchStage { Sleep, GetTile, GetTileDataLow, GetTileDataHigh, PushPixel }
}

#[derive(Clone, Default)]
pub struct GbFifoPpu {
    pub base: GbPpu,
    pub fifo: GbPixelFifo,
    pub fifo_sprite: GbPixelFifo,
    pub fetch_counter: isize,
    pub fetcher_x: isize,
    pub scx_fine: isize,
    pub scx_tile: isize,
    pub lx: i32,
    pub win_lx: i32,
    pub smooth_scroll_sampled: bool,
    pub dropped_first_fetch: bool,
    pub head_cycle: bool,
    pub fetching_window: bool,
    pub fetching_sprite: bool,
    pub cgb: bool,
    pub obj_last_px: bool,
    pub win_tail_end: i32,
    pub win_carry: bool,
    pub win_carry_gap: bool,
    pub win_hold: u8,
    pub scx_latch_until: i32,
    pub scx_live_fine: i32,
    pub scx_latch_slot: u8,
    pub scx_stall: i32,
    pub obj_penalty: i32,
    pub obj_tile_fx: i32,
    pub obj_dots_line: i32,
    pub obj_hi_dot: i32,
    pub obj_abort_last: i32,
    pub obj_fix_from: i32,
    pub obj_fix_bank: i32,
    pub obj_fix_lo: u8,
    pub obj_fix_h: u8,
    pub obj_fix_s: GbSprite,
    pub m3_delay: u8,
    pub m3_hold: u8,
    pub m3_lead: i32,
    pub tdsel_dot: i32,
    pub tdsel_addr: i32,
    pub map_dot: i32,
    pub map_old: u8,
    pub tile_num: u8,
    pub tile_attrs: u8,
    pub fetch_scy: u8,
    pub tile_data_low: u8,
    pub tile_data_high: u8,
    pub mix: [GbMixHold; MIX_HOLD as usize],
    pub lazy_dot: i32,
    pub lazy_end: i32,
    pub off_wc: isize,
    pub tail_dot0: i32,
    pub mix_run: i32,
    pub sprites: Vec<GbSprite>,
    pub scan_next: i32,
    pub scan_line: i32,
    pub scan_y_latch: u8,
    pub scan_x_latch: u8,
    pub win_defer: u8,
    pub win_revoking: bool,
    pub wd_dot: i32,
    pub wd_win_hold: u8,
    pub wd_head: usize,
    pub wd_tail: usize,
    pub wd_size: isize,
    pub wd_fetcher_x: isize,
    pub wd_fetch_counter: isize,
    pub wd_obj_tile_fx: i32,
    pub wd_lx: i32,
    pub wd_head_cycle: bool,
    pub wd_tail_dot0: i32,
    pub wd_mix_run: i32,
    pub vdma_lost: bool,
    pub vdma_copying: bool,
    pub vdma_held_lost: u16,
    pub vdma_lost_dot: i32,
    pub vdma_tail_dot0: i32,
    pub vdma_tail_busy: u32,
    pub win_pre_old: bool,
    pub win_pad: i32,
    pub win_pad_lx: i32,
    pub win_bg_push: i32,
    pub win_idx_residue: i16,
}

impl Deref for GbFifoPpu {
    type Target = GbPpu;
    #[inline]
    fn deref(&self) -> &GbPpu {
        &self.base
    }
}

impl DerefMut for GbFifoPpu {
    #[inline]
    fn deref_mut(&mut self) -> &mut GbPpu {
        &mut self.base
    }
}

// ---- APU ----

pub type GbSoundChannel = PsgChannel;
pub type GbVolumeEnvChannel = PsgEnvChannel;
pub type GbChannel1 = PsgSweepSquare;
pub type GbChannel2 = PsgSquare;
pub type GbChannel3 = PsgWave;
pub type GbChannel4 = PsgNoise;

#[derive(Clone, Default)]
pub struct GbApu {
    pub sound_enabled: bool,
    pub buffer: Vec<f32>,
    pub buffer_pos: usize,
    pub frame_sequencer_stage: isize,
    pub tick_phase: CycleCount,
    pub noise_phase: CycleCount,
    pub div_skip: bool,
    pub first_half_of_length_period: bool,
    // The DIV-APU tap runs one M-cycle behind after an odd number of switches
    // into double speed (AGE `speed-switch/spsw-ch2-lc-delay`; APU_SPSW_TAP_LAG_T).
    pub spsw_fs_lag: bool,
    pub spsw_rephase_pending: bool,
    pub env_late_pending: bool,
    pub left_enable: bool,
    pub left_volume: u8,
    pub right_enable: bool,
    pub right_volume: u8,
    pub nr51: u8,
    pub sync: bool,
    pub channel_mask: [bool; 4],
    pub master_volume_factor: f32,
    pub master_muted: bool,
    pub silent: bool,
    pub lookahead: bool,
    pub turbo: bool,
    pub turbo_parity: bool,
    pub pitch_correct_ff: bool,
    pub stretch: Option<Box<crate::common::timestretch::TimeStretch>>,
    pub stretch_engaged: bool,
    pub owns_audio: bool,
    pub channel1: GbChannel1,
    pub channel2: GbChannel2,
    pub channel3: GbChannel3,
    pub channel4: GbChannel4,
    pub dc_cap_left: f32,
    pub dc_cap_right: f32,
    // gambatte's `_outaudio0/1` verdict is every sample of the final frame, at
    // 2 MHz, equal to the first; probe_period = 2 is that stream.
    pub probe_period: u32,
    pub probe_armed: bool,
    pub probe_left: f32,
    pub probe_right: f32,
    pub probe_constant: bool,
    pub probe_samples: isize,
    pub probe_skip: isize,
    pub probe_limit: isize,
    pub left_resampler: crate::common::resampler::Resampler<f32>,
    pub right_resampler: crate::common::resampler::Resampler<f32>,
    pub resample_freq: isize,
    pub output_freq: isize,
}

// ---- Memory ----

#[derive(Clone)]
pub struct GbMemory {
    pub wram: [Vec<u8>; 8],
    pub wram_bank: u8,
    pub svbk: u8,
    // RP stores bits 0/6/7 and reads back with $3E or'd in (bit 1 = no IR
    // signal); AGS gbedge p00 reads $3E at boot.
    pub rp: u8,
    // OPRI bit 0, CGB mode only (Pan Docs "FF6C — OPRI"). Storage only: Pan Docs
    // has a post-boot write change nothing (TO BE VERIFIED there). 0 at hand-off
    // for a CGB cart (AGS gbedge p00 reads $FE).
    pub opri: u8,
    pub hram: [u8; 0x7F],
    pub unusable: [u8; 0x60],
    pub bootrom: Vec<u8>,
    pub cycle_tick_count: isize,
    pub ppu_mdot_shift: isize,
    pub write_count: isize,
    pub write_deferred: bool,
    pub deferred_reg: u16,
    pub deferred_val: u8,
    pub lyc_edge_owed: bool,
    pub pipe_reg: u16,
    pub pipe_val: u8,
    pub ff72: u8,
    pub ff73: u8,
    pub ff74: u8,
    pub ff75: u8,
    pub dma: u8,
    pub current_dma_source: u16,
    pub internal_dma_timer: isize,
    pub dma_position: isize,
    pub requested_oam_dma: bool,
    pub dma_was_halted: bool,
    pub vdma_bus_hold: bool,
    pub next_dma_counter: u8,
    pub dma_busy: bool,
    pub dma_bus: GbDmaBus,
    pub dma_latch: u8,
    pub dma_drive: DmaDrive,
    pub dma_openbus: bool,
    pub requested_speed_switch: bool,
    pub current_speed: u8,
}

impl Default for GbMemory {
    fn default() -> Self {
        GbMemory {
            wram: Default::default(),
            wram_bank: 0,
            svbk: 0,
            rp: 0,
            opri: 0,
            hram: [0; 0x7F],
            unusable: [0; 0x60],
            bootrom: Vec::new(),
            cycle_tick_count: 0,
            ppu_mdot_shift: 0,
            write_count: 0,
            write_deferred: false,
            deferred_reg: 0,
            deferred_val: 0,
            lyc_edge_owed: false,
            pipe_reg: 0,
            pipe_val: 0,
            ff72: 0,
            ff73: 0,
            ff74: 0,
            ff75: 0,
            dma: 0,
            current_dma_source: 0,
            internal_dma_timer: 0,
            dma_position: 0,
            requested_oam_dma: false,
            dma_was_halted: false,
            vdma_bus_hold: false,
            next_dma_counter: 0,
            dma_busy: false,
            dma_bus: GbDmaBus::None,
            dma_latch: 0,
            dma_drive: DmaDrive::Tristate,
            dma_openbus: false,
            requested_speed_switch: false,
            current_speed: 0,
        }
    }
}

// ---- The machine ----

/// The machine. `fifo_ppu` (a second name for `ppu` in Nim) does not exist:
/// write `gb.ppu`.
#[derive(Clone, Default)]
pub struct Gb {
    /// Called with the PC and the opcode there before each fetch when the
    /// `trace_hook` feature is on (gbfuzz, the lockstep tracer). Was a global
    /// in Nim, under -d:gbfuzz_trace.
    pub trace_hook: Option<fn(&mut Gb, u16, u8)>,
    pub wl_mark: CycleCount,
    pub bootrom_path: String,
    pub rom_path: String,
    pub cgb_enabled: bool,
    pub cgb_native: bool,
    pub cgb_ext_io: bool,
    pub sgb_requested: bool,
    pub headless: bool,
    pub run_bios: bool,
    pub cartridge: Mbc,
    pub rom_size: u32,
    pub ram_size: usize,
    pub cgb_flag: CgbFlag,
    pub boot_model: GbBootModel,
    pub revision: GbRevision,
    pub quirks: GbQuirks,
    pub rom_title: String,
    pub scheduler: Scheduler,
    pub cpu: GbCpu,
    pub interrupts: GbInterrupts,
    pub joypad: GbJoypad,
    pub ppu: GbFifoPpu,
    pub timer: GbTimer,
    pub serial: GbSerial,
    pub memory: GbMemory,
    pub apu: GbApu,
    pub sgb: Option<Box<SgbState>>,
    pub cheats: Option<Box<crate::common::cheats::CheatEngine>>,
    /// Why the latest state load was refused.
    pub state_refusal: crate::common::serialize::StateRefusal,
    pub hdma_wake_dot: i32,
    pub m1_early: bool,
    pub vbl_early: bool,
    pub m2_ly0_up: bool,
    pub stat_hold: u8,
    pub halt_start: CycleCount,
    pub m0_late_fire: bool,
    pub dma_halt_grace: u8,
    pub hdma_start_req: bool,
    pub gdma_req: bool,
    pub hdma_halt_open: bool,
    pub hdma_halt_taken: bool,
    pub hdma_latch: u8,
    pub hdma_latch_run: bool,
    pub hdma_absorb: bool,
    pub hdma_switch_stall: bool,
    pub vdma_residue: i16,
    pub hdma_boundary_grant: bool,
    pub we_off_dot: i32,
    pub we_on_dot: i32,
    pub wd_fifo: GbPixelFifo,
    pub wd_ds_push: bool,
    pub wd_ds_ly: u8,
    pub lyc_sampled: u8,
    pub lyc_land_val: u8,
    pub lyc_land_left: i8,
    pub lyc_bridge: bool,
    pub lyc_park_open: bool,
    pub m0_tail_dot: i32,
    pub lyc_stop_lent: bool,
    pub lyc_stop_saved: i32,
    #[cfg(feature = "test_harness")]
    pub test_output: Option<Box<crate::common::test_output::TestOutput>>,
    // the front ends' ReplayMute (online_link.nim mute_replays wraps
    // scheduler.dispatch, which holds no closure here): while set, an APU
    // sample leaves the audio queue alone. Set only by a rollback session
    // with `mute_replays` (gb/rollback.rs), for its replays. Not saved.
    pub replay_mute: bool,
}

impl SchedHost for Gb {
    #[inline]
    fn sched(&mut self) -> &mut Scheduler {
        &mut self.scheduler
    }
    #[inline]
    fn sched_dispatch(&mut self, kind: EventType) {
        // online_link.nim mute_replays' dispatch wrapper.
        if kind == EventType::ApuSample && self.replay_mute {
            let owned = self.apu.owns_audio;
            self.apu.owns_audio = false;
            self.gb_dispatch(kind);
            self.apu.owns_audio = owned;
        } else {
            self.gb_dispatch(kind)
        }
    }
}
