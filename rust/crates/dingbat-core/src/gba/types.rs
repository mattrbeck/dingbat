//! gba.nim's type section (and reg.nim's register layouts): every GBA type,
//! and the machine `Gba` (Nim `GBA`). Types declared in other files of the
//! core (serial.nim, arm.nim, storage_chip.nim, rtc_calendar.nim) are here
//! too when more than one file uses them.

use super::*;
use crate::common::ram::Ram;

use std::collections::{HashMap, HashSet};

// ---- reg.nim ----

/// The CPSR mode field. A newtype, not an enum: software can write any
/// 5-bit pattern there and mode_bank has to bank the invalid ones too.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct CpuMode(pub u8);
impl CpuMode {
    pub const USR: CpuMode = CpuMode(0x10);
    pub const FIQ: CpuMode = CpuMode(0x11);
    pub const IRQ: CpuMode = CpuMode(0x12);
    pub const SVC: CpuMode = CpuMode(0x13);
    pub const ABT: CpuMode = CpuMode(0x17);
    pub const UND: CpuMode = CpuMode(0x1B);
    pub const SYS: CpuMode = CpuMode(0x1F);
}

// Status bits that physically exist on the ARM7TDMI (N/Z/C/V, I/F/T, mode):
// bits 8-27 never latch, and SPSR forces bit 4 high (AGB SP, gbaedge CPSRBITS,
// docs/dev/hwprobe-results-agb.md).
pub const PSR_PHYS_MASK: u32 = 0xF00000FFu32;

/// A register as a newtype over its raw value, one accessor per field:
/// `field @ shift;` is a one-bit `bool`, `field @ shift, mask;` a field of the
/// register's own width. A second name (`field, set_field @ ...`) adds the
/// setter.
macro_rules! register {
    ($(#[$m:meta])* $name:ident($raw:ty) { $($get:ident $(, $set:ident)? @ $shift:literal $(, $mask:literal)?;)* }) => {
        #[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
        $(#[$m])*
        pub struct $name(pub $raw);
        impl $name {
            $(register!(@field $raw, $get $(, $set)? @ $shift $(, $mask)?);)*
        }
    };
    (@field $raw:ty, $get:ident @ $shift:literal) => {
        #[inline(always)]
        pub fn $get(self) -> bool {
            (self.0 >> $shift) & 1 != 0
        }
    };
    (@field $raw:ty, $get:ident, $set:ident @ $shift:literal) => {
        register!(@field $raw, $get @ $shift);
        #[inline(always)]
        pub fn $set(&mut self, v: bool) {
            self.0 = (self.0 & !(1 << $shift)) | ((v as $raw) << $shift);
        }
    };
    (@field $raw:ty, $get:ident @ $shift:literal, $mask:literal) => {
        #[inline(always)]
        pub fn $get(self) -> $raw {
            (self.0 >> $shift) & $mask
        }
    };
    (@field $raw:ty, $get:ident, $set:ident @ $shift:literal, $mask:literal) => {
        register!(@field $raw, $get @ $shift, $mask);
        #[inline(always)]
        pub fn $set(&mut self, v: $raw) {
            self.0 = (self.0 & !($mask << $shift)) | ((v & $mask) << $shift);
        }
    };
}

register! {
    PSR(u32) {
        mode, set_mode @ 0, 0x1f;
        thumb, set_thumb @ 5;
        fiq_disable @ 6;
        irq_disable, set_irq_disable @ 7;
        reserved @ 8, 0xfffff;
        overflow, set_overflow @ 28;
        carry, set_carry @ 29;
        zero, set_zero @ 30;
        negative, set_negative @ 31;
    }
}

register! {
    WAITCNT(u16) {
        sram_wait_control @ 0, 0x3;
        wait_state_0_first_access @ 2, 0x3;
        wait_state_0_second_access @ 4, 0x1;
        wait_state_1_first_access @ 5, 0x3;
        wait_state_1_second_access @ 7, 0x1;
        wait_state_2_first_access @ 8, 0x3;
        wait_state_2_second_access @ 10, 0x1;
        phi_terminal_output @ 11, 0x3;
        not_used, set_not_used @ 13;
        gamepack_prefetch_buffer @ 14;
        gamepak_type @ 15;
    }
}

register! {
    InterruptReg(u16) {
        vblank, set_vblank @ 0;
        hblank, set_hblank @ 1;
        vcounter, set_vcounter @ 2;
        timer0 @ 3;
        timer1 @ 4;
        timer2 @ 5;
        timer3 @ 6;
        serial, set_serial @ 7;
        dma0 @ 8;
        dma1 @ 9;
        dma2 @ 10;
        dma3 @ 11;
        keypad, set_keypad @ 12;
        game_pak, set_game_pak @ 13;
        not_used, set_not_used @ 14, 0x3;
    }
}

register! {
    SoundcntL(u16) {
        right_volume @ 0, 0x7;
        not_used_2 @ 3;
        left_volume @ 4, 0x7;
        not_used_1 @ 7;
        channel_1_right @ 8, 0x1;
        channel_2_right @ 9, 0x1;
        channel_3_right @ 10, 0x1;
        channel_4_right @ 11, 0x1;
        channel_1_left @ 12, 0x1;
        channel_2_left @ 13, 0x1;
        channel_3_left @ 14, 0x1;
        channel_4_left @ 15, 0x1;
    }
}

register! {
    SoundcntH(u16) {
        sound_volume @ 0, 0x3;
        dma_sound_a_volume @ 2, 0x1;
        dma_sound_b_volume @ 3, 0x1;
        not_used, set_not_used @ 4, 0xf;
        dma_sound_a_right @ 8, 0x1;
        dma_sound_a_left @ 9, 0x1;
        dma_sound_a_timer @ 10, 0x1;
        dma_sound_a_reset @ 11;
        dma_sound_b_right @ 12, 0x1;
        dma_sound_b_left @ 13, 0x1;
        dma_sound_b_timer @ 14, 0x1;
        dma_sound_b_reset @ 15;
    }
}

register! {
    SOUNDBIAS(u16) {
        not_used_2 @ 0;
        bias_level @ 1, 0x1ff;
        not_used_1 @ 10, 0xf;
        amplitude_resolution @ 14, 0x3;
    }
}

register! {
    DMACNT(u16) {
        not_used, set_not_used @ 0, 0x1f;
        dest_control @ 5, 0x3;
        source_control @ 7, 0x3;
        repeat @ 9;
        xfer_type @ 10, 0x1;
        game_pak, set_game_pak @ 11;
        start_timing, set_start_timing @ 12, 0x3;
        irq_enable @ 14;
        enable, set_enable @ 15;
    }
}

register! {
    TMCNT(u16) {
        frequency @ 0, 0x3;
        cascade, set_cascade @ 2;
        not_used_2 @ 3, 0x7;
        irq_enable @ 6;
        enable, set_enable @ 7;
        not_used_1 @ 8, 0xff;
    }
}

register! {
    DISPCNT(u16) {
        bg_mode @ 0, 0x7;
        reserved_for_bios @ 3;
        display_frame_select @ 4;
        hblank_interval_free @ 5;
        obj_mapping_1d @ 6;
        forced_blank @ 7;
        default_enable_bits @ 8, 0x1f;
        window_0_display @ 13;
        window_1_display @ 14;
        obj_window_display @ 15;
    }
}

register! {
    DISPSTAT(u16) {
        vblank, set_vblank @ 0;
        hblank, set_hblank @ 1;
        vcounter, set_vcounter @ 2;
        vblank_irq_enable @ 3;
        hblank_irq_enable @ 4;
        vcounter_irq_enable @ 5;
        not_used, set_not_used @ 6, 0x3;
        vcount_setting @ 8, 0xff;
    }
}

register! {
    BGCNT(u16) {
        priority @ 0, 0x3;
        character_base_block, set_character_base_block @ 2, 0x3;
        not_used, set_not_used @ 4, 0x3;
        mosaic, set_mosaic @ 6;
        color_mode_8bpp, set_color_mode_8bpp @ 7;
        screen_base_block, set_screen_base_block @ 8, 0x1f;
        affine_wrap @ 13;
        screen_size, set_screen_size @ 14, 0x3;
    }
}

register! {
    BGOFS(u16) {
        offset @ 0, 0x1ff;
        not_used, set_not_used @ 9, 0x7f;
    }
}

register! {
    BGAFF(u16) {
        fraction @ 0, 0xff;
        integer @ 8, 0x7f;
        sign @ 15;
    }
}

register! {
    WINH(u16) {
        x2 @ 0, 0xff;
        x1 @ 8, 0xff;
    }
}

register! {
    WINV(u16) {
        y2 @ 0, 0xff;
        y1 @ 8, 0xff;
    }
}

register! {
    WININ(u16) {
        window_0_enable_bits @ 0, 0x1f;
        window_0_color_special_effect @ 5;
        not_used_0 @ 6, 0x3;
        window_1_enable_bits @ 8, 0x1f;
        window_1_color_special_effect @ 13;
        not_used_1 @ 14, 0x3;
    }
}

register! {
    WINOUT(u16) {
        outside_enable_bits @ 0, 0x1f;
        outside_color_special_effect @ 5;
        not_used_outside @ 6, 0x3;
        obj_window_enable_bits @ 8, 0x1f;
        obj_window_color_special_effect @ 13;
        not_used_obj @ 14, 0x3;
    }
}

register! {
    MOSAIC(u16) {
        bg_mosiac_h_size, set_bg_mosiac_h_size @ 0, 0xf;
        bg_mosiac_v_size, set_bg_mosiac_v_size @ 4, 0xf;
        obj_mosiac_h_size @ 8, 0xf;
        obj_mosiac_v_size @ 12, 0xf;
    }
}

register! {
    BLDCNT(u16) {
        bg0_1st_target_pixel @ 0;
        bg1_1st_target_pixel @ 1;
        bg2_1st_target_pixel @ 2;
        bg3_1st_target_pixel @ 3;
        obj_1st_target_pixel @ 4;
        bd_1st_target_pixel @ 5;
        blend_mode @ 6, 0x3;
        bg0_2nd_target_pixel @ 8;
        bg1_2nd_target_pixel @ 9;
        bg2_2nd_target_pixel @ 10;
        bg3_2nd_target_pixel @ 11;
        obj_2nd_target_pixel @ 12;
        bd_2nd_target_pixel @ 13;
        not_used, set_not_used @ 14, 0x3;
    }
}

register! {
    BLDALPHA(u16) {
        eva_coefficient @ 0, 0x1f;
        not_used_5_7 @ 5, 0x7;
        evb_coefficient @ 8, 0x1f;
        not_used_13_15 @ 13, 0x7;
    }
}

register! {
    BLDY(u16) {
        evy_coefficient @ 0, 0x1f;
        not_used, set_not_used @ 5, 0x7ff;
    }
}

register! {
    KEYINPUT(u16) {
        a, set_a @ 0;
        b, set_b @ 1;
        select, set_select @ 2;
        start, set_start @ 3;
        right, set_right @ 4;
        left, set_left @ 5;
        up, set_up @ 6;
        down, set_down @ 7;
        r, set_r @ 8;
        l, set_l @ 9;
        not_used, set_not_used @ 10, 0x3f;
    }
}

register! {
    KEYCNT(u16) {
        a, set_a @ 0;
        b, set_b @ 1;
        select, set_select @ 2;
        start, set_start @ 3;
        right, set_right @ 4;
        left, set_left @ 5;
        up, set_up @ 6;
        down, set_down @ 7;
        r, set_r @ 8;
        l, set_l @ 9;
        not_used, set_not_used @ 10, 0xf;
        irq_enable @ 14;
        irq_condition @ 15;
    }
}

register! {
    BGREF(u32) {
        fraction @ 0, 0xff;
        integer @ 8, 0x7ffff;
        sign @ 27;
        not_used, set_not_used @ 28, 0xf;
    }
}

/// The 16-bit registers (Nim's `GbaReg16` type class).
pub trait GbaReg16: Copy {
    fn to_u16(self) -> u16;
    fn from_u16(v: u16) -> Self;
}
macro_rules! gba_reg16 {
    ($($t:ident),*) => { $(
        impl GbaReg16 for $t {
            #[inline(always)] fn to_u16(self) -> u16 { self.0 }
            #[inline(always)] fn from_u16(v: u16) -> Self { $t(v) }
        }
    )* };
}
gba_reg16!(
    WAITCNT,
    InterruptReg,
    SoundcntL,
    SoundcntH,
    SOUNDBIAS,
    DMACNT,
    TMCNT,
    DISPCNT,
    DISPSTAT,
    BGCNT,
    BGOFS,
    BGAFF,
    WINH,
    WINV,
    WININ,
    WINOUT,
    MOSAIC,
    BLDCNT,
    BLDALPHA,
    BLDY,
    KEYINPUT,
    KEYCNT
);

// ---- storage_chip.nim ----

nim_enum! {
    #[allow(non_camel_case_types)] // the names reach the DS state layout (Slot2 GBA cart)
    pub enum StorageType { stEEPROM, stSRAM, stFLASH, stFLASH512, stFLASH1M, stNone }
}
pub use StorageType::*;

nim_enum! {
    #[allow(non_camel_case_types)] // the names reach the DS state layout (Slot2 GBA cart)
    pub enum FlashStateFlag {
        fsReady, fsCmd1, fsCmd2, fsIdentification, fsPrepareWrite, fsPrepareErase, fsSetBank,
    }
}
pub use FlashStateFlag::*;

// ---- rtc_calendar.nim ----

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct CalendarTime {
    pub year: isize,
    pub month: isize,
    pub day: isize,
    pub hour: isize,
    pub minute: isize,
    pub second: isize,
    pub weekday: isize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct TrailerClock {
    pub seconds: i64,
    pub weekday: isize,
    pub latch: i64,
    pub has_status: bool,
    pub status: u8,
}

// ---- Pipeline ----

#[derive(Clone, Copy, Default)]
pub struct Pipeline {
    pub buffer: [u32; 2],
    pub pos: usize,
    pub size: usize,
}

// ---- Storage (storage.nim, storage/*.nim) ----

/// Nim `StorageObj` / `Storage` and its subtypes: the base fields, then the
/// subtype's own in `kind`. Sets (`candidates`, `Flash.state`,
/// `EEPROM.state`) are bit masks, bit = ordinal.
/// `rtc {.cursor.}: RTC` pointed at `gba.bus.gpio.rtc`, the only RTC
/// there is; here it is a flag, true where Nim's ref is non-nil. Reach the
/// clock through `gba.bus.gpio.rtc`.
#[derive(Clone, Default)]
pub struct Storage {
    pub memory: Vec<u8>,
    pub save_path: String,
    pub dirty: bool,
    pub save_error: String,
    pub save_error_new: bool,
    pub rtc_cart: bool,
    pub has_trailer: bool,
    pub trailer: [u8; 16],
    pub rtc: bool,
    pub eeprom_file_tail: Vec<u8>,
    pub candidates: u32,
    pub no_save_library: bool,
    pub kind: StorageKind,
}

/// The chip behind a `Storage`; `NoBackup` until new_storage picks one.
#[derive(Clone, Default)]
pub enum StorageKind {
    Sram,
    #[default]
    NoBackup,
    Pending(PendingStorage),
    Flash(Flash),
    Eeprom(EEPROM),
}

#[derive(Clone, Default)]
pub struct PendingStorage {
    pub sram_reads: isize,
    // Where the EEPROM window starts: 0DFFFF00h on a ROM over 16 MB, whose lower
    // 0x0D addresses are ROM (GBATEK "GBA Cart Backup EEPROM").
    pub eeprom_floor: u32,
}

#[derive(Clone, Default)]
pub struct Flash {
    pub flash_type: StorageType,
    pub state: u32,
    pub bank: u8,
    pub id: u16,
}

nim_enum! {
    pub enum EepromStateFlag {
        Ready, Read, ReadIgnore, Write, Address, WriteFinalBit,
        LockAddress, Cmd1, Cmd2, Identification, PrepareWrite, PrepareErase, SetBank,
    }
}
nim_enum! {
    pub enum EepromSize { Kbit4, Kbit64 }
}
#[derive(Clone, Copy, Default)]
pub struct EepromBuffer {
    pub size: usize,
    pub value: u64,
}

#[derive(Clone, Default)]
pub struct EEPROM {
    pub eeprom_size: Option<EepromSize>,
    pub state: u32,
    pub buffer: EepromBuffer,
    pub address: u32,
    pub ignored_reads: usize,
    pub read_bits: usize,
    pub wrote_bits: usize,
    pub busy_until: CycleCount,
}

macro_rules! storage_accessors {
    ($($get:ident, $get_ref:ident, $is:ident, $var:ident, $ty:ident;)*) => {
        impl Storage {
            $(
                #[inline]
                pub fn $get(&mut self) -> &mut $ty {
                    match &mut self.kind {
                        StorageKind::$var(x) => x,
                        _ => panic!(concat!("storage is not ", stringify!($ty))),
                    }
                }
                #[inline]
                pub fn $get_ref(&self) -> &$ty {
                    match &self.kind {
                        StorageKind::$var(x) => x,
                        _ => panic!(concat!("storage is not ", stringify!($ty))),
                    }
                }
                /// Nim `st of <subtype>`.
                #[inline]
                pub fn $is(&self) -> bool {
                    matches!(self.kind, StorageKind::$var(_))
                }
            )*
        }
    };
}

storage_accessors! {
    pending, pending_ref, is_pending, Pending, PendingStorage;
    flash, flash_ref, is_flash, Flash, Flash;
    eeprom, eeprom_ref, is_eeprom, Eeprom, EEPROM;
}

impl Storage {
    /// Nim `st of NoBackup`.
    #[inline]
    pub fn is_no_backup(&self) -> bool {
        matches!(self.kind, StorageKind::NoBackup)
    }
}

// ---- Interrupts, keypad, MMIO, timers ----

#[derive(Clone, Default)]
pub struct Interrupts {
    pub reg_ie: InterruptReg,
    pub reg_if: InterruptReg,
    pub ime: bool,
    pub gate_open_at: CycleCount,
    pub pipe_raised: u16,
    pub pipe_new: u16,
    pub pipe_bits: u16,
    pub pipe_sampled: bool,
    pub pipe_at: CycleCount,
    pub pipe_due: CycleCount,
    pub pipe2_raised: u16,
    pub pipe2_new: u16,
    pub pipe2_at: CycleCount,
    pub pipe2_due: CycleCount,
    pub stall_from: CycleCount,
    pub stall_to: CycleCount,
    pub stall_pushed: bool,
    pub win_open_at: CycleCount,
    pub win_close_at: CycleCount,
}

#[derive(Clone, Default)]
pub struct Keypad {
    pub keyinput: KEYINPUT,
    pub keycnt: KEYCNT,
    pub prev_irq_condition: bool,
}

#[derive(Clone, Default)]
pub struct MMIO {
    pub waitcnt: WAITCNT,
    // Boot value 1 at ROM entry (gbaedge IDENT page).
    pub postflg: u8,
    // 0x04000800, mirrored every 64K: EWRAM wait, board WRAM enable (bit 5) and
    // swap (bit 0) are live (update_waitcnt). Reset 0x0D000020 (gbaedge IDENT).
    pub memctrl: u32,
}

#[derive(Clone, Default)]
pub struct Timer {
    pub tmcnt: [TMCNT; 4],
    pub tmd: [u16; 4],
    pub tm: [u16; 4],
    pub cycle_enabled: [CycleCount; 4],
    pub tm_pre: [u16; 4],
    pub tmd_prev: [u16; 4],
    pub tmd_write_cycle: [CycleCount; 4],
}

// ---- Serial (gba.nim, serial.nim) ----

nim_enum! {
    pub enum SioMode { Normal8, Normal32, Multi, Uart, GeneralPurpose, JoyBus }
}
/// Nim `SioDriver = ref object of RootObj` and its subtypes (serial.nim).
/// None has fields; `kind` picks the methods.
/// Link.nim's `LockstepSioDriver` and netcore.nim's `RemoteSioDriver`
/// are the `Lockstep` / `Remote` kinds; their `link` / `core` refs are
/// `Serial.travel` (see the top of link.rs).
#[derive(Clone, Default)]
pub struct SioDriver {
    pub kind: SioDriverKind,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum SioDriverKind {
    /// The base type itself (no cable).
    #[default]
    Base,
    /// `NullSioDriver`: no cable, base methods only.
    Null,
    /// `LoopbackSioDriver`: SO wired to SI.
    Loopback,
    /// link.nim `LockstepSioDriver` (`id`: cable position, 0 = multi parent).
    Lockstep { id: usize },
    /// netcore.nim `RemoteSioDriver`.
    Remote,
}

/// The link object a core's driver refers to,
/// carried by the core while it runs (link.rs `run_core`, netcore.rs
/// `run_core`); empty at rest. Never cloned with the machine.
#[derive(Default)]
pub enum SioTravel {
    #[default]
    None,
    Lockstep(Link),
    Net(Box<NetCore>),
}

impl Clone for SioTravel {
    fn clone(&self) -> Self {
        SioTravel::None
    }
}

#[derive(Clone, Default)]
pub struct Serial {
    pub driver: Option<Box<SioDriver>>,
    pub multi_recv: [u16; 4],
    pub siocnt: u16,
    pub rcnt: u16,
    pub siodata8: u16,
    pub siodata32: u32,
    pub siomulti2: u16,
    pub siomulti3: u16,
    pub joycnt: u16,
    pub joy_recv: u32,
    pub joy_trans: u32,
    pub joystat: u16,
    pub travel: SioTravel,
}

// ---- DMA ----

nim_enum! {
    pub enum DmaStartTiming { Immediate = 0, VBlank = 1, HBlank = 2, Special = 3 }
}

#[derive(Clone, Default)]
pub struct DMA {
    pub dmasad: [u32; 4],
    pub dmadad: [u32; 4],
    pub src: [u32; 4],
    pub dst: [u32; 4],
    pub dmacnt_l: [u16; 4],
    pub dmacnt_h: [DMACNT; 4],
    // Internal word count, loaded from dmacnt_l on enable and at each repeat
    // (GBATEK "DMA Transfer Channels"): a DMACNT_L write after enabling takes
    // effect from the next repeat (mGBA suite Misc "DMA count latching").
    pub count: [u16; 4],
    pub latch: [u32; 4],
    pub fifo_xfer_cycle: [i64; 4],
    pub pending: u8,
    pub pending_at_grant: u8,
    pub imm_due: [CycleCount; 4],
    pub imm_blocked: u8,
    pub busy_until: [CycleCount; 4],
    pub fifo_word_at: [[CycleCount; 4]; 2],
    pub fifo_chain: [u8; 2],
    pub fifo_rom_next: [u32; 2],
    pub chained: bool,
    pub irq_after_burst: bool,
    pub irq_was_set: bool,
    pub current_priority: usize,
    // DMA3 video-capture frame latch: set at line 2, cleared with the enable at
    // line 162; a channel armed mid-frame waits for the next line 2 (gbaedge
    // CAPDMA).
    pub video_active: bool,
}

// ---- RTC, GPIO ----

nim_enum! {
    pub enum RtcState { Waiting, Command, Reading, Writing, Done }
}
#[derive(Clone, Copy, Default)]
pub struct RtcBuffer {
    pub size: usize,
    pub value: u64,
}

#[derive(Clone, Default)]
pub struct RTC {
    pub sck: bool,
    pub sio: bool,
    pub cs: bool,
    pub state: RtcState,
    pub reg: usize,
    pub buffer: RtcBuffer,
    pub status: u8,
    pub irq: bool,
    pub deterministic: bool,
    pub epoch: i64,
    pub bias: i64,
    pub bias_set: bool,
    pub bias_host: bool,
    pub wday_bias: isize,
    pub irq_minute: i64,
    pub pulled_low: bool,
}

#[derive(Clone, Default)]
pub struct GPIO {
    pub data: u8,
    pub direction: u8,
    pub allow_reads: bool,
    pub rtc: RTC,
    // Z-axis gyro (WarioWare: Twisted!, RZW*): a serial ADC on the RTC pins,
    // never with an RTC (GBATEK "GBA Cart Gyro Sensor"): 4 zeros + 12-bit sample,
    // MSB out per falling clock edge. gyro_z: live input (-1..1, CW positive).
    pub gyro_present: bool,
    pub gyro_z: f64,
    pub gyro_sample: u16,
    pub gyro_clock: bool,
    pub gyro_out: u8,
    // Solar sensor (Boktai 1/2, Shin Bokura no Taiyou; GBATEK "GBA Cart Solar
    // Sensor"), on the RTC's port: bit 0 clocks a counter, bit 1 resets it, bit 3
    // reads 1 once it reaches the light level. solar_level: 0xE8 dark, smaller
    // brighter (~0x50 direct sun).
    pub solar_present: bool,
    pub solar_level: u8,
    pub solar_counter: u8,
    pub solar_clock: bool,
}

// ---- Bus ----

/// Which buffer Nim's `Bus.fetch_ptr` points at (the page's backing
/// store when the fetch cache was installed). Read it with `fetch_buf(gba)`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum FetchBuf {
    /// Not installed yet (Nim: nil).
    #[default]
    None,
    WramBoard,
    WramChip,
    Rom,
}

/// Three raw pointers of Nim's Bus are gone:
/// - `sched` (a second name for `gba.scheduler`): write `gba.scheduler`.
/// - `ew_ptr`: the board WRAM, or with `ewram_off` the chip WRAM
///   (update_waitcnt sets both together): use `ew_buf(&gba.bus)` /
///   `ew_buf_mut(&mut gba.bus)`.
/// - `rom_ptr`: `gba.cartridge.rom` (`rom_len` stays).
/// - `fetch_ptr`: `fetch_buf`, the buffer it pointed at.
#[derive(Clone, Default)]
pub struct Bus {
    pub cycles: isize,
    pub synced: isize,
    pub bios: Vec<u8>,
    pub stub_bios: bool,
    pub snd_wbase: u32,
    pub snd_wlen: u32,
    // True only during a real byte store (strb / DMA byte): wider IO writes
    // decompose into byte writes, and some registers treat real byte stores
    // differently (gbaedge IOBYTE/DMAEDGE).
    pub byte_io_write: bool,
    pub wram_board: Ram<0x40000>,
    pub wram_chip: Ram<0x08000>,
    pub ewram_off: bool,
    pub ew_mask: u32,
    pub gpio: GPIO,
    // Tilt sensor (Yoshi's Universal Gravitation, Koro Koro Puzzle): byte
    // registers at 0x0E008000-0x0E008500 (GBATEK "GBA Cart Tilt Sensor").
    pub tilt_present: bool,
    pub tilt_armed: bool,
    pub tilt_x: u16,
    pub tilt_y: u16,
    pub tilt_in_x: f64,
    pub tilt_in_y: f64,
    pub bios_latch: u32,
    pub fetch_page: u32,
    pub fetch_key: u32,
    pub fetch_mask: u32,
    pub fetch_c16: isize,
    pub fetch_c32: isize,
    pub fetch_buf: FetchBuf,
    pub rom_len: u32,
    pub wait16_n: [i8; 16],
    pub wait16_s: [i8; 16],
    pub wait32_n: [i8; 16],
    pub wait32_s: [i8; 16],
    pub prefetch_on: bool,
    pub pf_commit: [u64; 16],
    pub rom_next_addr: u32,
    pub rom_free_since: CycleCount,
    pub pf_paused: bool,
    pub pf_running: bool,
    pub pf_count: i8,
    pub rom_ahead: i8,
    pub volatile_read: bool,
    pub volatile_pc: u32,
    pub dyn_io: u8,
    pub dyn_vol: bool,
    pub dyn_cont: bool,
    pub track_changes: bool,
    pub dyn_changes: u32,
    pub dyn_deadline: i64,
    pub io_read: u8,
    pub contended_access: bool,
    pub rom_next_addr2: u32,
    pub rom_skew: u32,
    pub rom_skew2: u32,
    pub dma_active: bool,
    pub swp_lock: bool,
    pub dma_grant_now: CycleCount,
    pub dma_first_rom: bool,
    pub pf_wait_from: CycleCount,
    pub pf_wait_to: CycleCount,
    pub rom_hot: bool,
    pub sync_bits: u8,
    pub swap_fetching: bool,
    pub lw_end: CycleCount,
    pub lw_waits: isize,
    pub access_end: CycleCount,
    pub access_start: CycleCount,
    pub imm_post: bool,
    pub imm_pre: bool,
    pub access_rom: bool,
    pub access_write: bool,
    pub dma_deferred_from: CycleCount,
    pub dma_deferred: bool,
    pub window_closing: bool,
    pub dma_before_access: bool,
    pub dma_idle_edge: bool,
    pub idle_until: CycleCount,
    pub imm_idle_from: CycleCount,
    pub imm_idle_until: CycleCount,
    pub imm_at: CycleCount,
    pub in_catch_up: bool,
    pub dma_end_at: CycleCount,
    pub dma_held: isize,
    pub dma_stall_total: i64,
    // Open-bus latch left by DMA: the last word moved stays on the data bus
    // until the CPU's next access, so only the first access after the burst can
    // read it unmapped. AGB SP, gbaedge DMAOPENBUS and HDMAPHASE
    // (docs/dev/hwprobe-results-agb.md); mGBA suite Misc "DMA Prefetch Read".
    // Games: Hello Kitty Collection: Miracle Fashion Maker's boot (a sound-FIFO
    // DMA's final zero), Famicom Mini Metroid (a ROM table walk stops only on an
    // H-blank DMA's word).
    pub dma_open_bus: u32,
    pub sd_tw_active: bool,
    pub sd_tw_start: CycleCount,
    pub sd_tw_a0: u32,
    pub sd_tw_n: usize,
    pub sd_tw_pre: Vec<u8>,
    pub sd_tw_head: Vec<i32>,
    pub sd_tw_tail: Vec<i32>,
    pub sd_tw_next: Vec<i32>,
    pub sd_tw_t: Vec<i32>,
    pub sd_tw_v: Vec<u8>,
    pub load_addr: u32,
    pub load_size: isize,
    pub load_pc: u32,
    pub load_start: CycleCount,
    pub load_end: CycleCount,
    pub dma_bus_req: CycleCount,
    pub ldrsh_odd: bool,
    pub dma_bus_fresh: bool,
    pub dma_bus_kept: bool,
    pub dma_bus_left: bool,
    pub load_io: u32,
    pub load_io_ok: bool,
    pub dma_bus_tail: isize,
    pub iwram_latch: u32,
    pub dma_request_at: CycleCount,
    pub dma_has_run: bool,
    // Unused. An AGB SP returns a half-DMA, half-opcode word two NOPs after a
    // burst (payloads/obuswint.s; docs/dev/playtest-bugs.md §13); only open bus
    // as a real 32-bit register, halves driven independently by opcode fetches
    // and DMA words, gives it.
    pub obus_latch: u32,
    pub obus_half_at: [CycleCount; 2],
    pub obus_prev_at: CycleCount,
    pub contended: [bool; 16],
}

impl Bus {
    /// Nim `bus.ew_ptr[...]`: the buffer 02000000-02FFFFFF maps.
    #[inline(always)]
    pub fn ew_buf(&self) -> &[u8] {
        if self.ewram_off { &self.wram_chip[..] } else { &self.wram_board[..] }
    }

    #[inline(always)]
    pub fn ew_buf_mut(&mut self) -> &mut [u8] {
        if self.ewram_off { &mut self.wram_chip[..] } else { &mut self.wram_board[..] }
    }
}

impl Gba {
    /// Nim `bus.fetch_ptr[...]`.
    #[inline(always)]
    pub fn fetch_buf(&self) -> &[u8] {
        match self.bus.fetch_buf {
            FetchBuf::WramBoard => &self.bus.wram_board[..],
            FetchBuf::WramChip => &self.bus.wram_chip[..],
            FetchBuf::Rom => &self.cartridge.rom,
            FetchBuf::None => panic!("fetch_ptr is nil"),
        }
    }

    /// `fetch_buf`, empty where it would panic (the caller's bounds check
    /// then takes its own panic path).
    #[inline(always)]
    pub fn fetch_mem(&self) -> &[u8] {
        match self.bus.fetch_buf {
            FetchBuf::WramBoard => &self.bus.wram_board[..],
            FetchBuf::WramChip => &self.bus.wram_chip[..],
            FetchBuf::Rom => &self.cartridge.rom,
            FetchBuf::None => &[],
        }
    }
}

// ---- Waitloop detector (cpu.nim, waitloop.nim) ----

nim_enum! {
    pub enum WLInstrKind {
        LongBranchLink, UnconditionalBranch, SoftwareInterrupt,
        ConditionalBranch, MultipleLoadStore, PushPopRegisters,
        AddOffsetToStackPointer, LoadAddress, SpRelativeLoadStore,
        LoadStoreHalfword, LoadStoreImmediateOffset, LoadStoreSignExtended,
        LoadStoreRegisterOffset, PcRelativeLoad, HighRegBranchExchange,
        AluOperations, MoveCompareAddSubtract, AddSubtract,
        MoveShiftedRegister, Unimplemented,
    }
}

/// Nim `WLTables = ref object`, owned by `CPU.wlt`.
#[derive(Clone)]
pub struct WLTables {
    pub verdict_key: [u32; WL_VERDICT_SLOTS],
    pub verdict: [WlVerdict; WL_VERDICT_SLOTS],
    pub verdict_load: [u32; WL_VERDICT_SLOTS],
    /// WL_VERDICT_SLOTS entries (8 KiB, so a Vec).
    pub verdict_body: Vec<[u8; 32]>,
    pub rest_key: [u32; DYN_REST_SLOTS],
    pub rest: [i32; DYN_REST_SLOTS],
}

impl Default for WLTables {
    fn default() -> Self {
        WLTables {
            verdict_key: [0; WL_VERDICT_SLOTS],
            verdict: [WlVerdict::Accept; WL_VERDICT_SLOTS],
            verdict_load: [0; WL_VERDICT_SLOTS],
            verdict_body: vec![[0u8; 32]; WL_VERDICT_SLOTS],
            rest_key: [0; DYN_REST_SLOTS],
            rest: [0; DYN_REST_SLOTS],
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct WLParsed {
    pub read_only: bool,
    pub read_bits: u16,
    pub write_bits: u16,
}

// ---- CPU ----

/// The five `*_v` fields are read and written through `halted(&cpu)` /
/// `set_halted(&mut cpu, v)` and friends (below), which keep `cpu_slow`.
#[derive(Clone, Default)]
pub struct CPU {
    pub r: [u32; 16],
    pub cpsr: PSR,
    pub spsr: PSR,
    pub pipeline: Pipeline,
    // True between a PC write and the first fetch at the destination: a write
    // near the new PC then must reach the refill, so the self-modifying-code
    // capture stands down (Golden Sun TLA DMAs a `bx pc` trampoline onto the
    // stack and branches to it before the transfer runs).
    pub refill_pending: bool,
    pub reg_banks: [[u32; 7]; 7],
    pub spsr_banks: [u32; 6],
    pub halted_v: bool,
    pub stopped: bool,
    pub irq_line_v: bool,
    pub irq_line_at: CycleCount,
    pub halt_wake_v: bool,
    pub intr_wait_active_v: bool,
    pub intr_wait_mask: u16,
    pub intr_wait_resume_addr: u32,
    // HLE Halt/Stop: the real BIOS runs its dispatcher return path after the
    // wake IRQ is serviced, so that cost is charged on reaching the instruction
    // after the SWI.
    pub halt_resume_charge_v: i32,
    pub halt_resume_addr: u32,
    pub halt_resume_pop: bool,
    pub cpu_slow: bool,
    pub copy_cont_pc: u32,
    pub copy_cont_regs: [u32; 3],
    pub attempt_waitloop_detection: bool,
    pub cache_waitloop_results: bool,
    pub branch_dest: u32,
    pub identified_waitloops: HashSet<u32>,
    pub identified_non_waitloops: HashSet<u32>,
    pub last_non_waitloop: u32,
    pub last_waitloop: u32,
    pub identified_dyn_loops: HashSet<u32>,
    pub last_dyn_loop: u32,
    pub never_keys: [u32; 4],
    pub wlt: Box<WLTables>,
    pub branch_dest2: u32,
    pub wl_dyn: bool,
    pub entered_waitloop: bool,
    pub waitloop_first_load: HashMap<u32, u32>,
    pub last_waitloop_first_load: u32,
    pub wl_addr: u32,
    pub wl_time: i64,
    pub wl_period: i64,
    pub wl_dispatch_mark: u32,
    pub wl_quiet: bool,
    pub wl_skip_ok: bool,
    pub wl_volatile_at: u32,
    pub wl_volatile_rest: i32,
    pub dyn_key: u32,
    pub dyn_time: i64,
    pub dyn_regs: [u32; 16],
    pub dyn_mark_changes: u32,
    pub dyn_mark_swi: u32,
    pub dyn_mark_irq: u32,
    pub dyn_mark_dma: u32,
    pub dyn_mark_dispatch: u32,
    pub swi_count: u32,
    pub irq_count: u32,
    pub wl_bound: i64,
    pub wl_bound_addr: u32,
    pub wl_sig_next: u32,
    pub wl_sig_free: i64,
    pub wl_sig_bits: u32,
    pub wl_bound_dma: u32,
    pub wl_verdict_dma: u32,
    pub wl_cross_events: bool,
    pub wl_reads_io: u8,
    pub wl_contended: bool,
    pub waitloop_instr_lut: Vec<WLInstrKind>,
    pub ldm_glitch: u16,
    pub ldm_glitch_instr: u32,
    pub ldm_glitch_saved: [u32; 16],
    pub ret_refilled_thumb: bool,
    pub ret_refill_at: u32,
}

// The fields tick tests before every opcode (gba.nim, after the types).
// Setters keep cpu_slow exact.

impl CPU {
    #[inline]
    pub fn set_cpu_slow(&mut self) {
        self.cpu_slow = self.halted_v
            || self.irq_line_v
            || self.halt_wake_v
            || self.intr_wait_active_v
            || self.halt_resume_charge_v != 0;
    }
    #[inline]
    pub fn halted(&self) -> bool {
        self.halted_v
    }
    #[inline]
    pub fn irq_line(&self) -> bool {
        self.irq_line_v
    }
    #[inline]
    pub fn halt_wake(&self) -> bool {
        self.halt_wake_v
    }
    #[inline]
    pub fn intr_wait_active(&self) -> bool {
        self.intr_wait_active_v
    }
    #[inline]
    pub fn halt_resume_charge(&self) -> i32 {
        self.halt_resume_charge_v
    }
    #[inline]
    pub fn set_halted(&mut self, v: bool) {
        self.halted_v = v;
        self.set_cpu_slow();
    }
    #[inline]
    pub fn set_irq_line(&mut self, v: bool) {
        self.irq_line_v = v;
        self.set_cpu_slow();
    }
    #[inline]
    pub fn set_halt_wake(&mut self, v: bool) {
        self.halt_wake_v = v;
        self.set_cpu_slow();
    }
    #[inline]
    pub fn set_intr_wait_active(&mut self, v: bool) {
        self.intr_wait_active_v = v;
        self.set_cpu_slow();
    }
    #[inline]
    pub fn set_halt_resume_charge(&mut self, v: i32) {
        self.halt_resume_charge_v = v;
        self.set_cpu_slow();
    }
}

// ---- ARM / Thumb (arm/arm.nim, arm/lut.nim, thumb/thumb.nim) ----

nim_enum! {
    pub enum ArmAluOp {
        AND, EOR, SUB, RSB,
        ADD, ADC, SBC, RSC,
        TST, TEQ, CMP, CMN,
        ORR, MOV, BIC, MVN,
    }
}
pub use ArmAluOp::*;

nim_enum! {
    pub enum MulFlavor { Short, LongSigned, LongUnsigned }
}

/// An entry of `ARM_LUT` (arm/lut.rs): Nim `proc(cpu: CPU; instr: uint32)`.
pub type ArmHandler = fn(&mut Gba, u32);
/// An entry of `THUMB_LUT` (thumb/thumb_lut.rs).
pub type ThumbHandler = fn(&mut Gba, u32);

// ---- PPU ----

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct SpritePixel {
    pub priority: u16,
    pub palette: u16,
    pub blends: bool,
    pub window: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Sprite {
    pub attr0: u16,
    pub attr1: u16,
    pub attr2: u16,
    pub aff_param: i16,
}

/// Nim reads OAM as `ptr UncheckedArray[Sprite]` over the byte buffer
/// (ppu.sprites_ptr, contention.nim); this is entry `i` of such a view.
#[inline(always)]
pub fn sprite_at(oam: &[u8], i: usize) -> Sprite {
    let o = i * 8;
    Sprite {
        attr0: u16::from_le_bytes([oam[o], oam[o + 1]]),
        attr1: u16::from_le_bytes([oam[o + 2], oam[o + 3]]),
        attr2: u16::from_le_bytes([oam[o + 4], oam[o + 5]]),
        aff_param: i16::from_le_bytes([oam[o + 6], oam[o + 7]]),
    }
}

#[derive(Clone)]
pub struct PPU {
    pub framebuffer: Vec<u16>,
    pub frame: isize,
    pub layer_palettes: [[u8; 240]; 4],
    pub sprite_pixels: [SpritePixel; 240],
    pub bitmap_direct: bool,
    pub bg2_direct: [u16; 240],
    pub bg2_direct_opaque: [bool; 240],
    pub pram: Ram<0x400>,
    pub vram: Ram<0x18000>,
    pub oam: Ram<0x400>,
    pub dispcnt: DISPCNT,
    pub dispstat: DISPSTAT,
    pub vcount: u16,
    pub bgcnt: [BGCNT; 4],
    pub bghofs: [BGOFS; 4],
    pub bgvofs: [BGOFS; 4],
    pub bgaff: [[BGAFF; 4]; 2],
    pub bgref: [[BGREF; 2]; 2],
    pub bgref_int: [[i32; 2]; 2],
    pub mosaic_bgref_int: [[i32; 2]; 2],
    pub win0h: WINH,
    pub win1h: WINH,
    pub win0v: WINV,
    pub win1v: WINV,
    pub winin: WININ,
    pub winout: WINOUT,
    pub mosaic: MOSAIC,
    pub bldcnt: BLDCNT,
    pub bldalpha: BLDALPHA,
    pub bldy: BLDY,
    // DISPCNT's BG0-3 enables on the last three line starts, newest in the low
    // nibble. A BG draws only if its bit is set now AND two lines ago: an enable
    // shows from the third line, a disable is immediate (mGBA suite "Layer
    // toggle" 1 and 2).
    pub bg_enable_hist: u16,
    pub fb_hold: u8,
    pub line_start_cycle: i64,
    pub win0_inside: bool,
    pub win1_inside: bool,
    pub oam_view: Ram<0x400>,
    pub oam_view_stale: bool,
    pub frame_start_latches: u32,
    pub line_bg_enables: u16,
    pub line_start_bg_bits: u16,
    pub bg_enable_cycle: [i32; 4],
    pub walk_bgs: [i8; 4],
    pub walk_prios: [i8; 4],
    pub walk_n: usize,
    pub line_enables: [u16; 240],
    pub line_effects: [bool; 240],
    pub line_sprite_blend: bool,
    pub line_obj_window: bool,
    pub obj_line_mask: [[u64; 2]; 160],
    pub obj_list_dirty: bool,
    pub obj_list_rebuilds: isize,
    pub render_dirty: bool,
    pub skip_render: bool,
    pub frame_static: bool,
    pub debug_layer_mask: u16,
    pub disable_uniform_window: bool,
    pub cont_regs_stale: bool,
    pub cont_bg_key: u32,
    pub cont_bg: [u32; CONT_WORDS],
    pub cont_pram_key: u32,
    pub cont_pram: [u32; CONT_WORDS],
    pub cont_obj_key: i64,
    pub cont_objv: [u32; CONT_WORDS],
    pub cont_oam: [u32; CONT_WORDS],
}

impl Default for PPU {
    fn default() -> Self {
        PPU {
            framebuffer: Vec::new(),
            frame: 0,
            layer_palettes: [[0; 240]; 4],
            sprite_pixels: [SpritePixel::default(); 240],
            bitmap_direct: false,
            bg2_direct: [0; 240],
            bg2_direct_opaque: [false; 240],
            pram: Ram::default(),
            vram: Ram::default(),
            oam: Ram::default(),
            dispcnt: DISPCNT::default(),
            dispstat: DISPSTAT::default(),
            vcount: 0,
            bgcnt: [BGCNT::default(); 4],
            bghofs: [BGOFS::default(); 4],
            bgvofs: [BGOFS::default(); 4],
            bgaff: [[BGAFF::default(); 4]; 2],
            bgref: [[BGREF::default(); 2]; 2],
            bgref_int: [[0; 2]; 2],
            mosaic_bgref_int: [[0; 2]; 2],
            win0h: WINH::default(),
            win1h: WINH::default(),
            win0v: WINV::default(),
            win1v: WINV::default(),
            winin: WININ::default(),
            winout: WINOUT::default(),
            mosaic: MOSAIC::default(),
            bldcnt: BLDCNT::default(),
            bldalpha: BLDALPHA::default(),
            bldy: BLDY::default(),
            bg_enable_hist: 0,
            fb_hold: 0,
            line_start_cycle: 0,
            win0_inside: false,
            win1_inside: false,
            oam_view: Ram::default(),
            oam_view_stale: false,
            frame_start_latches: 0,
            line_bg_enables: 0,
            line_start_bg_bits: 0,
            bg_enable_cycle: [0; 4],
            walk_bgs: [0; 4],
            walk_prios: [0; 4],
            walk_n: 0,
            line_enables: [0; 240],
            line_effects: [false; 240],
            line_sprite_blend: false,
            line_obj_window: false,
            obj_line_mask: [[0; 2]; 160],
            obj_list_dirty: false,
            obj_list_rebuilds: 0,
            render_dirty: false,
            skip_render: false,
            frame_static: false,
            debug_layer_mask: 0,
            disable_uniform_window: false,
            cont_regs_stale: false,
            cont_bg_key: 0,
            cont_bg: [0; CONT_WORDS],
            cont_pram_key: 0,
            cont_pram: [0; CONT_WORDS],
            cont_obj_key: 0,
            cont_objv: [0; CONT_WORDS],
            cont_oam: [0; CONT_WORDS],
        }
    }
}

// ---- APU ----

pub type SoundChannel = PsgChannel;
pub type VolumeEnvelopeChannel = PsgEnvChannel;
pub type Channel1 = PsgSweepSquare;
pub type Channel2 = PsgSquare;
pub type Channel3 = PsgWave;
pub type Channel4 = PsgNoise;

/// Nim `DMAChannels = ref object`, owned by `APU.dma_channels`.
#[derive(Clone, Default)]
pub struct DMAChannels {
    pub fifos: [[i8; 32]; 2],
    pub positions: [usize; 2],
    pub sizes: [usize; 2],
    pub latches: [i16; 2],
    // FIFO reconstruction: point-sampling the held latch at 32768 Hz folds
    // zero-order-hold images into the audible band, so a causal four-point
    // cubic over hist (0 oldest .. 3 newest) rebuilds the signal; inv_period 0
    // (none measured yet) holds the latch.
    pub hist: [[i16; 4]; 2],
    pub last_update_cycle: [i64; 2],
    pub inv_period: [f32; 2],
    pub fifo_interp: bool,
    pub tags: [[u32; 32]; 2],
    pub watch_addr: [u32; 4],
    pub watch_clock: [isize; 4],
    pub watch_cyc: [i64; 4],
}

#[derive(Clone, Default)]
pub struct APU {
    pub soundcnt_l: SoundcntL,
    pub soundcnt_h: SoundcntH,
    pub sound_enabled: bool,
    pub soundbias: SOUNDBIAS,
    pub buffer: Vec<i16>,
    pub buffer_pos: usize,
    pub frame_sequencer_stage: isize,
    pub first_half_of_length_period: bool,
    pub power_on_at: CycleCount,
    pub channel1: Channel1,
    pub channel2: Channel2,
    pub channel3: Channel3,
    pub channel4: Channel4,
    pub dma_channels: DMAChannels,
    pub sync: bool,
    pub channel_mask: [bool; 6],
    pub master_volume_factor: i32,
    pub master_muted: bool,
    pub silent: bool,
    pub lookahead: bool,
    pub turbo: bool,
    pub turbo_parity: bool,
    pub pitch_correct_ff: bool,
    pub stretch: Option<Box<crate::common::timestretch::TimeStretch>>,
    pub stretch_engaged: bool,
    pub owns_audio: bool,
    pub audio_lowpass: bool,
    pub lp_left: f32,
    pub lp_right: f32,
    pub left_resampler: crate::common::resampler::Resampler<f32>,
    pub right_resampler: crate::common::resampler::Resampler<f32>,
    pub resample_freq: isize,
    pub output_freq: isize,
}

// ---- MP2K HLE (mp2k.nim) ----

#[derive(Clone, Copy, Default)]
pub struct Mp2kChanSnap {
    pub status: u8,
    pub ctype: u8,
    pub wave: u32,
    pub freq: u32,
    pub ct: u32,
    pub pr: u8,
    pub pl: u8,
    pub prf: f32,
    pub plf: f32,
    pub prf2: f32,
    pub plf2: f32,
    pub pvalid: bool,
}

#[derive(Clone, Copy)]
pub struct Mp2kSampler {
    pub active: bool,
    pub wave_data: u32,
    pub rom_off: u32,
    pub in_rom: bool,
    pub sample_count: u32,
    pub loop_start: u32,
    pub looping: bool,
    pub freq: u32,
    pub compressed: bool,
    pub use_pcm_rate: bool,
    pub reversed: bool,
    pub start_off: u32,
    pub blk_index: u32,
    pub blk: [i8; 64],
    pub src_index: u32,
    pub phase_frac: f32,
    pub taps: [f32; 128],
    pub tap_base: usize,
    pub tap_i: u32,
    pub ended: bool,
    pub vol_l: f32,
    pub vol_r: f32,
    pub vol_l_to: f32,
    pub vol_r_to: f32,
    pub age: isize,
    pub chk_off: u32,
}

impl Default for Mp2kSampler {
    fn default() -> Self {
        Mp2kSampler {
            active: false,
            wave_data: 0,
            rom_off: 0,
            in_rom: false,
            sample_count: 0,
            loop_start: 0,
            looping: false,
            freq: 0,
            compressed: false,
            use_pcm_rate: false,
            reversed: false,
            start_off: 0,
            blk_index: 0,
            blk: [0; 64],
            src_index: 0,
            phase_frac: 0.0,
            taps: [0.0; 128],
            tap_base: 0,
            tap_i: 0,
            ended: false,
            vol_l: 0.0,
            vol_r: 0.0,
            vol_l_to: 0.0,
            vol_r_to: 0.0,
            age: 0,
            chk_off: 0,
        }
    }
}

/// Which sound FIFOs the driver's DMA feeds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Mp2kMono {
    /// Both, or neither: stereo.
    #[default]
    Stereo = 0,
    /// FIFO A only.
    FifoA = 1,
    /// FIFO B only.
    FifoB = 2,
}

/// Nim `Mp2kHle = ref object`, held as `gba.mp2k: Option<Box<Mp2kHle>>`.
#[derive(Clone)]
pub struct Mp2kHle {
    pub wsip: u32,
    pub armed: bool,
    pub pass_streak: isize,
    pub ring_base: [u32; 2],
    pub ring_len: [u32; 2],
    pub last_pass_cnt: isize,
    pub last_pass_clock: i64,
    pub last_frame_w: isize,
    pub pass_store: u32,
    pub watch_pass: [isize; 4],
    pub watch_slot: [isize; 4],
    pub watch_pass_cyc: [i64; 4],
    pub meas_valid: bool,
    pub meas_play: f32,
    pub meas_pass: isize,
    pub meas_slot: isize,
    pub meas_cyc: i64,
    pub place_big: isize,
    pub dbg_steps: isize,
    pub replace_pass: bool,
    pub seq_late: isize,
    pub engaged: bool,
    pub frame_seen: bool,
    pub hook_stale: i32,
    pub resync_pending: bool,
    /// 12 entries (8.6 KiB, so a Vec).
    pub samplers: Vec<Mp2kSampler>,
    pub compressed_skipped: isize,
    pub dbg_compressed_used: isize,
    pub dbg_hook_fires: isize,
    pub dbg_replaced: isize,
    pub dbg_overlay_triggers: isize,
    pub dbg_overlay_passes: isize,
    pub dbg_unlatches: isize,
    pub dbg_out_energy: f64,
    pub dbg_out_count: isize,
    pub dbg_reverb: u8,
    pub dbg_pcm_rate: isize,
    pub pcm_sample_rate: isize,
    pub play_rate: f32,
    pub reverb_strength: u8,
    pub use_cubic: bool,
    pub resample_mode: isize,
    pub pend_valid: bool,
    pub pend: [Mp2kChanSnap; 12],
    pub pend_reverb: u8,
    pub pend_rate: isize,
    pub pend_period: isize,
    pub pend_spv: isize,
    pub pend_cnt: isize,
    pub pend_maxc: usize,
    pub pend_mono: Mp2kMono,
    pub pend_dma_src: u32,
    pub predict: bool,
    pub pred_ok: isize,
    pub pred_bad: isize,
    // Measured pass-to-DMA latency (measure_latency): each pass's slot start is
    // watched until the sound DMA's cursor crosses it.
    pub apu_clock: isize,
    pub lat_slot: [u32; 4],
    pub lat_at: [i64; 4],
    pub lat_n: isize,
    pub lat_prev_src: u32,
    pub lat_avg: f32,
    pub lat_count: isize,
    pub lat_hw_ref: isize,
    pub cnt_rate: isize,
    pub cnt_spv: isize,
    pub cnt_max: isize,
    pub ring_copy: Vec<u8>,
    pub ring_copy_valid: bool,
    pub ring_prev_slot: isize,
    pub slot_off: isize,
    pub slot_off_vote: isize,
    pub slot_votes: isize,
    pub slot_locked: bool,
    pub fifo: Vec<f32>,
    pub mix_l: Vec<f32>,
    pub mix_r: Vec<f32>,
    pub mix_ramp: Vec<f32>,
    pub fifo_r: isize,
    pub fifo_w: isize,
    pub fifo_acc: f32,
    pub fifo_err_avg: f32,
    pub fifo_trimming: bool,
    pub fifo_settle: isize,
    pub fifo_settle_ref: isize,
    pub fifo_step_ref: isize,
    pub fifo_last_a: f32,
    pub fifo_last_b: f32,
    pub quality: bool,
    pub fine_a: f32,
    pub fine_b: f32,
    pub frame_n: isize,
    pub fifo_target: isize,
    pub fifo_primed: bool,
    pub mono_mode: Mp2kMono,
    pub fifo_foreign: bool,
    pub foreign_streak: isize,
    pub fifo_cpu_bytes: isize,
    pub fifo_cpu_last: isize,
    pub real_abs_a: i64,
    pub real_abs_b: i64,
    pub hle_abs_l: i64,
    pub hle_abs_r: i64,
    pub ab_n: isize,
    pub overlay_hold: i32,
    pub unlatch_watch: bool,
    pub unlatch_agree: i32,
    pub dbg_real_avg: f32,
    pub dbg_hle_avg: f32,
    pub shadow_quiet_age: isize,
    pub reverb_ring: Vec<f32>,
    pub rev_slot: isize,
    pub rev_pos: isize,
    pub rev_period: isize,
    pub rev_spv: isize,
    pub rev_phase: f32,
    pub rev_cell: isize,
    pub rev_seed: f32,
    pub rev_seed_prev: f32,
}

impl Default for Mp2kHle {
    fn default() -> Self {
        Mp2kHle {
            wsip: 0,
            armed: false,
            pass_streak: 0,
            ring_base: [0; 2],
            ring_len: [0; 2],
            last_pass_cnt: 0,
            last_pass_clock: 0,
            last_frame_w: 0,
            pass_store: 0,
            watch_pass: [0; 4],
            watch_slot: [0; 4],
            watch_pass_cyc: [0; 4],
            meas_valid: false,
            meas_play: 0.0,
            meas_pass: 0,
            meas_slot: 0,
            meas_cyc: 0,
            place_big: 0,
            dbg_steps: 0,
            replace_pass: false,
            seq_late: 0,
            engaged: false,
            frame_seen: false,
            hook_stale: 0,
            resync_pending: false,
            samplers: vec![Mp2kSampler::default(); 12],
            compressed_skipped: 0,
            dbg_compressed_used: 0,
            dbg_hook_fires: 0,
            dbg_replaced: 0,
            dbg_overlay_triggers: 0,
            dbg_overlay_passes: 0,
            dbg_unlatches: 0,
            dbg_out_energy: 0.0,
            dbg_out_count: 0,
            dbg_reverb: 0,
            dbg_pcm_rate: 0,
            pcm_sample_rate: 0,
            play_rate: 0.0,
            reverb_strength: 0,
            use_cubic: false,
            resample_mode: 0,
            pend_valid: false,
            pend: [Mp2kChanSnap::default(); 12],
            pend_reverb: 0,
            pend_rate: 0,
            pend_period: 0,
            pend_spv: 0,
            pend_cnt: 0,
            pend_maxc: 0,
            pend_mono: Mp2kMono::Stereo,
            pend_dma_src: 0,
            predict: false,
            pred_ok: 0,
            pred_bad: 0,
            apu_clock: 0,
            lat_slot: [0; 4],
            lat_at: [0; 4],
            lat_n: 0,
            lat_prev_src: 0,
            lat_avg: 0.0,
            lat_count: 0,
            lat_hw_ref: 0,
            cnt_rate: 0,
            cnt_spv: 0,
            cnt_max: 0,
            ring_copy: Vec::new(),
            ring_copy_valid: false,
            ring_prev_slot: 0,
            slot_off: 0,
            slot_off_vote: 0,
            slot_votes: 0,
            slot_locked: false,
            fifo: Vec::new(),
            mix_l: Vec::new(),
            mix_r: Vec::new(),
            mix_ramp: Vec::new(),
            fifo_r: 0,
            fifo_w: 0,
            fifo_acc: 0.0,
            fifo_err_avg: 0.0,
            fifo_trimming: false,
            fifo_settle: 0,
            fifo_settle_ref: 0,
            fifo_step_ref: 0,
            fifo_last_a: 0.0,
            fifo_last_b: 0.0,
            quality: false,
            fine_a: 0.0,
            fine_b: 0.0,
            frame_n: 0,
            fifo_target: 0,
            fifo_primed: false,
            mono_mode: Mp2kMono::Stereo,
            fifo_foreign: false,
            foreign_streak: 0,
            fifo_cpu_bytes: 0,
            fifo_cpu_last: 0,
            real_abs_a: 0,
            real_abs_b: 0,
            hle_abs_l: 0,
            hle_abs_r: 0,
            ab_n: 0,
            overlay_hold: 0,
            unlatch_watch: false,
            unlatch_agree: 0,
            dbg_real_avg: 0.0,
            dbg_hle_avg: 0.0,
            shadow_quiet_age: 0,
            reverb_ring: Vec::new(),
            rev_slot: 0,
            rev_pos: 0,
            rev_period: 0,
            rev_spv: 0,
            rev_phase: 0.0,
            rev_cell: 0,
            rev_seed: 0.0,
            rev_seed_prev: 0.0,
        }
    }
}

// ---- Camelot "Bon" HLE (gs_bon.nim) ----

#[derive(Clone, Copy, Default)]
pub struct GsBonSampler {
    pub active: bool,
    pub synth: bool,
    pub synth_kind: u8,
    pub duty_base: u8,
    pub duty_step: u8,
    pub duty_depth: u8,
    pub duty_phase0: u8,
    pub duty_acc: u8,
    pub duty_thresh: u32,
    pub phase_u: u32,
    pub synth_step: u32,
    pub saw_step: u32,
    pub saw_iir: i32,
    pub src_carry: f32,
    pub wave_data: u32,
    pub rom_off: u32,
    pub in_rom: bool,
    pub sample_count: u32,
    pub loop_start: u32,
    pub looping: bool,
    pub freq: u32,
    pub freq_step: f32,
    pub src_index: u32,
    pub phase_frac: f32,
    pub need_fetch: bool,
    pub tap0: f32,
    pub tap1: f32,
    pub tap2: f32,
    pub tap3: f32,
    pub vol_l0: f32,
    pub vol_l1: f32,
    pub vol_r0: f32,
    pub vol_r1: f32,
    pub age: isize,
}

nim_enum! {
    pub enum GsRevModel { ParsedShift }
}

/// Nim `GsBonHle = ref object`, held as `gba.gs_bon: Option<Box<GsBonHle>>`.
#[derive(Clone, Default)]
pub struct GsBonHle {
    pub engaged: bool,
    pub build: usize,
    pub fp_addr: u32,
    pub hook_addr: u32,
    pub sound_info: u32,
    pub fp_fails: isize,
    pub fp_give_up: bool,
    pub resync_pending: bool,
    pub samplers: [GsBonSampler; 12],
    pub frame_len: isize,
    pub frame_pos: isize,
    pub engaged_frames: isize,
    pub dbg_hook_fires: isize,
    pub dbg_synth_chframes: isize,
    pub dbg_waves: Vec<u32>,
    pub reverb_strength: u8,
    pub rev_period: isize,
    pub rev_model: GsRevModel,
    pub rev_insn_addr: u32,
    pub rev_coef_new: f32,
    pub rev_coef_old: f32,
    pub src_rate: isize,
    pub div_freq: u32,
    pub makeup: f32,
    pub db_delay_ovr: bool,
    pub rev_ring: Vec<f32>,
    pub rev_slot: isize,
    pub rev_pos: isize,
    pub out_delay: Vec<i16>,
    pub out_delay_w: isize,
    pub db_delay: isize,
}

// ---- Cartridge ----

#[derive(Clone, Default)]
pub struct Cartridge {
    pub rom_identity: u32,
    pub rom_identity_whole: u32,
    pub rom: Vec<u8>,
    pub rom_mask: u32,
    pub rom_size: isize,
}

// ---- The machine ----

/// The machine. Every component is owned by value and is never nil; the
/// exceptions are the optional HLEs and the cheat engine.
#[derive(Clone, Default)]
pub struct Gba {
    /// Called before each instruction when the `trace_hook` feature is on
    /// (the lockstep tracer). Was a global in Nim, under -d:gbatrace.
    pub trace_hook: Option<fn(&mut Gba)>,
    pub dispatch_count: u32,
    pub dma_bursts: u32,
    pub dyn_kinds: u64,
    pub verdict_kinds: u64,
    pub last_dispatch_pc: u32,
    pub wl_unsafe: bool,
    pub bios_path: String,
    pub rom_path: String,
    pub run_bios: bool,
    pub use_hle: bool,
    pub hle_after_bios: bool,
    pub scheduler: Scheduler,
    pub frame_start_cycles: CycleCount,
    // Total end_frame has subtracted: rebased + scheduler.cycles is an absolute
    // clock for debug tools comparing runs (dingbat_driver `trace`,
    // biosdrv_probe).
    pub rebased: i64,
    pub payload_len_hint: isize,
    pub cartridge: Cartridge,
    pub storage: Storage,
    pub mmio: MMIO,
    pub timer: Timer,
    pub keypad: Keypad,
    pub bus: Bus,
    pub interrupts: Interrupts,
    pub cpu: CPU,
    pub ppu: PPU,
    pub apu: APU,
    pub mp2k: Option<Box<Mp2kHle>>,
    pub mp2k_hle: bool,
    // Camelot "Bon" driver HLE (Golden Sun), gs_bon.rs.
    pub gs_bon: Option<Box<GsBonHle>>,
    pub dma: DMA,
    pub serial: Serial,
    pub cheats: Option<Box<crate::common::cheats::CheatEngine>>,
    /// Why the latest state load was refused.
    pub state_refusal: crate::common::serialize::StateRefusal,
    #[cfg(feature = "test_harness")]
    pub test_output: Option<Box<crate::common::test_output::TestOutput>>,
    // the front ends' ReplayMute (online_link.nim mute_replays wraps
    // scheduler.dispatch, which holds no closure here): while set, an APU
    // sample leaves the audio queue alone. Set only by a rollback session
    // with `mute_replays` (gba/rollback.rs), for its replays. Not saved.
    pub replay_mute: bool,
    /// The SWI's start (hle_swi), for register writes the sound driver HLE
    /// places at the cycle the real routine makes them. Not saved.
    pub sd_swi_t0: i64,
    /// The dispatch charge Init, Mode, VSync and VSyncOff still owe. Not saved.
    pub sd_owed: isize,
}

impl Gba {
    /// Nim `gba.mp2k` where it is known non-nil (panics on nil, as Nim's
    /// dereference would crash).
    #[inline]
    pub fn mp2k(&mut self) -> &mut Mp2kHle {
        self.mp2k.as_deref_mut().expect("gba.mp2k is nil")
    }
    #[inline]
    pub fn mp2k_ref(&self) -> &Mp2kHle {
        self.mp2k.as_deref().expect("gba.mp2k is nil")
    }
    /// Nim `gba.gs_bon` where it is known non-nil.
    #[inline]
    pub fn gs_bon(&mut self) -> &mut GsBonHle {
        self.gs_bon.as_deref_mut().expect("gba.gs_bon is nil")
    }
    #[inline]
    pub fn gs_bon_ref(&self) -> &GsBonHle {
        self.gs_bon.as_deref().expect("gba.gs_bon is nil")
    }
}

impl SchedHost for Gba {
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
            self.gba_dispatch(kind);
            self.apu.owns_audio = owned;
        } else {
            self.gba_dispatch(kind)
        }
    }
    #[inline]
    fn sched_pump(&mut self) {
        self.gba_pump()
    }
}

// ---- gba.nim between the forward declarations and the includes ----

impl Gba {
    /// Nim `template note_waits(bus, cost)`: IRQ_LAST_WAITS, a CPU access of
    /// `cost` cycles just ended.
    #[inline(always)]
    pub fn note_waits(&mut self, cost: isize) {
        self.bus.lw_end = self.bus_now();
        self.bus.lw_waits = (cost - 1).max(0);
    }
}

// -d:cpu_testbus, the single-instruction test build
// (tests/singlestep_test.nim): every CPU access goes here instead of the
// memory map. `kind`: 0 opcode fetch, 1 load. `peek`: untimed reads
// (read_*_internal). `refill`: clear_pipeline, charging the two refill
// fetches without making them.
#[cfg(feature = "cpu_testbus")]
thread_local! {
    // the driver's machine global (gbaref) is the hooks' first parameter.
    pub static GBA_TESTBUS_READ: core::cell::Cell<Option<fn(&mut Gba, isize, isize, u32) -> u32>> = const { core::cell::Cell::new(None) };
    pub static GBA_TESTBUS_WRITE: core::cell::Cell<Option<fn(&mut Gba, isize, u32, u32)>> = const { core::cell::Cell::new(None) };
    pub static GBA_TESTBUS_PEEK: core::cell::Cell<Option<fn(&mut Gba, isize, u32) -> u32>> = const { core::cell::Cell::new(None) };
    pub static GBA_TESTBUS_IDLE: core::cell::Cell<Option<fn(&mut Gba, isize)>> = const { core::cell::Cell::new(None) };
    pub static GBA_TESTBUS_REFILL: core::cell::Cell<Option<fn(&mut Gba)>> = const { core::cell::Cell::new(None) };
}

impl Sprite {
    #[inline(always)]
    pub fn obj_shape(self) -> u32 {
        bits_range(self.attr0, 14, 15) as u32
    }
    #[inline(always)]
    pub fn affine_mode(self) -> u32 {
        bits_range(self.attr0, 8, 9) as u32
    }
    #[inline(always)]
    pub fn obj_size(self) -> u32 {
        bits_range(self.attr1, 14, 15) as u32
    }
}
