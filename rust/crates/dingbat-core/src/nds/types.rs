//! Every type of the DS core (src/dingbat/nds/), file by file in the order the
//! modules import each other, each file's types in Nim declaration order;
//! plus the consts their array sizes need (the modules do not redefine them).
//!
//! Data-model deviations, all listed in PORT_NOTES.md "## DS":
//! - `{.cursor.}` fields (links to sibling components) do not exist; procs
//!   take the target as a parameter or reach it through the machine.
//! - raw pointers into memory are offsets (`HostPtr`, `PagePtr`, `RenderPage`).
//! - arrays of 4 KiB or more are `Vec`s of the same length.
//! - `set[E]` is a `u32` bit mask (bit = ordinal).

use super::*;
use crate::common::ram::Ram;

/// Nim's zero value for a field type (`default` stops at 32-element arrays).
pub trait NdsZero {
    fn nds_zero() -> Self;
}
macro_rules! zero_via_default {
    ($($t:ty),* $(,)?) => { $(impl NdsZero for $t { #[inline] fn nds_zero() -> Self { <$t>::default() } })* };
}
zero_via_default!(u8, u16, u32, u64, i8, i16, i32, i64, isize, usize, f32, f64, bool, String);
impl<T: NdsZero, const N: usize> NdsZero for [T; N] {
    fn nds_zero() -> Self {
        core::array::from_fn(|_| T::nds_zero())
    }
}
impl<const N: usize> NdsZero for Ram<N> {
    fn nds_zero() -> Self {
        Ram::default()
    }
}
impl<T> NdsZero for Vec<T> {
    fn nds_zero() -> Self {
        Vec::new()
    }
}
impl<T> NdsZero for VecDeque<T> {
    fn nds_zero() -> Self {
        VecDeque::new()
    }
}
impl<T> NdsZero for Option<T> {
    fn nds_zero() -> Self {
        None
    }
}
impl<K, V> NdsZero for HashMap<K, V> {
    fn nds_zero() -> Self {
        HashMap::new()
    }
}
impl<T: NdsZero> NdsZero for RefCell<T> {
    fn nds_zero() -> Self {
        RefCell::new(T::nds_zero())
    }
}
impl<T: NdsZero> NdsZero for Mutex<T> {
    fn nds_zero() -> Self {
        Mutex::new(T::nds_zero())
    }
}
impl<T: NdsZero> NdsZero for Arc<T> {
    fn nds_zero() -> Self {
        Arc::new(T::nds_zero())
    }
}

macro_rules! nds_init {
    ($t:ty) => {
        <$t as NdsZero>::nds_zero()
    };
    ($t:ty, $e:expr) => {
        $e
    };
}

/// A Nim object: the struct (all fields pub, Nim order), `Default` = Nim's
/// zero value (`= expr` where Nim's isn't all-zero or the field is a sized
/// `Vec`), and `FIELDS`: the field names in order, for savestate.rs's
/// tests (Nim's `fieldPairs`).
macro_rules! nds_struct {
    ($(#[$m:meta])* pub struct $name:ident { $($(#[$fm:meta])* pub $f:ident : $t:ty $(= $init:expr)?),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone)]
        pub struct $name { $($(#[$fm])* pub $f: $t),* }
        impl Default for $name {
            fn default() -> Self { $name { $($f: nds_init!($t $(, $init)?)),* } }
        }
        impl NdsZero for $name {
            fn nds_zero() -> Self { Self::default() }
        }
        impl $name {
            pub const FIELDS: &'static [&'static str] = &[$(stringify!($f)),*];
        }
    };
}

// ---- sched.nim ----

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum NdsEvent {
        evHBlank, evLineEnd,
        evTimer9_0, evTimer9_1, evTimer9_2, evTimer9_3,
        evTimer7_0, evTimer7_1, evTimer7_2, evTimer7_3,
        evCartDone, evGxFifo, evSpuSample, evWifi, evSpi, evRtc,
    }
}
pub use NdsEvent::*;

nds_struct! {
    pub struct Pending {
        pub at: i64,
        pub kind: NdsEvent,
    }
}

nds_struct! {
    pub struct NdsScheduler {
        pub events: Vec<Pending>,
        pub now: i64,
        pub next: i64,
    }
}

// ---- timing.nim ----

nds_struct! {
    pub struct SlotTiming {
        pub rom_n: i64,
        pub rom_s: i64,
        pub ram: i64,
    }
}

pub const ICACHE_BYTES: usize = 8 * 1024;
pub const DCACHE_BYTES: usize = 4 * 1024;
/// Sets of the instruction cache, the larger of the two.
pub const TAG_SETS: usize = ICACHE_BYTES / (32 * 4);
/// 32-byte lines of main RAM.
pub const MAIN_LINES: usize = MAIN_RAM_SIZE / 32;

nds_struct! {
    pub struct TagCache {
        // sized for the larger cache; a cache uses its first `set_mask + 1` sets
        pub tags: [u32; TAG_SETS * 4],
        pub rr: [u8; TAG_SETS],
        pub set_mask: u32,
        pub last: u32,
        pub victim: usize,
    }
}

nds_struct! {
    pub struct DcLine {
        pub line1: u32,
        pub tag1: u32,
        pub dirty: bool,
        pub shadowed: bool,
        pub ram: [u8; 32],
    }
}

nds_struct! {
    pub struct IcLine {
        pub line1: u32,
        pub kept: bool,
        pub code: [u8; 32],
    }
}

nds_struct! {
    pub struct MemTiming {
        pub icache: TagCache,
        pub dcache: TagCache,
        pub dline: Vec<DcLine> = vec![DcLine::default(); 128],
        pub iline: Vec<IcLine> = vec![IcLine::default(); 256],
        pub slot_of: Box<[u16; MAIN_LINES]> = vec![0u16; MAIN_LINES].into_boxed_slice().try_into().unwrap(),
        pub shadows: isize,
        pub page_apart: [u16; 1024],
        pub ic_on: bool,
        pub dc_on: bool,
        pub pu_on: bool,
        pub icode: [bool; 256],
        pub idata: [bool; 256],
        pub ibuf: [bool; 256],
        pub mcode: Vec<bool> = zeroed(4096),
        pub mdata: Vec<bool> = zeroed(4096),
        pub mbuf: Vec<bool> = zeroed(4096),
        pub dperm: [u8; 256],
        pub cperm: [u8; 256],
        pub mdperm: Vec<u8> = zeroed(4096),
        pub mcperm: Vec<u8> = zeroed(4096),
    }
}

// ---- arm/cpu.nim ----

nim_enum! {
    pub enum CpuMode { Usr = 0x10, Fiq = 0x11, Irq = 0x12, Svc = 0x13, Abt = 0x17, Und = 0x1B, Sys = 0x1F }
}
pub type IdleSig = [u32; 8];

nds_struct! {
    /// Nim's `ArmCpu[B]` is generic over its bus and holds it (`bus`);
    /// here one type, the bus is the `B: ArmBus` parameter of the procs.
    pub struct ArmCpu {
        pub r: [u32; 16],
        pub cpsr: u32,
        pub spsr: u32,
        pub bank_sp_lr: [[u32; 2]; 6],
        pub fiq_r8_12: [u32; 5],
        pub usr_r8_12: [u32; 5],
        pub spsr_bank: [u32; 6],
        pub next_pc: u32,
        pub cur_pc: u32,
        pub halted: bool,
        pub cycles: i64,
        pub base_cycles: i64,
        pub vector_base: u32,
        pub no_load_interwork: bool,
        pub instr_count: u64,
        pub icycles: i64,
        pub trace: isize,
        pub exc_count: isize,
        pub abort: u8,
        pub bank_xfer: bool,
        pub exc_pc: u32,
        pub attn: bool,
        pub wl_on: bool,
        pub wl_until: i64,
        pub wl_bump: u64,
        pub wl_head: u32,
        pub wl_other: i32,
        pub wl_epoch: u64,
        pub wl_ev: u64,
        pub wl_have: bool,
        pub wl_tries: i32,
        pub wl_idle: bool,
        pub wl_cycles: i64,
        pub wl_instrs: u64,
        pub wl_fails: i32,
        pub wl_skipped: i64,
        pub wl_cold: i32,
        pub wl_regs: [u32; 15],
        pub wl_cpsr: u32,
        pub wl_spsr: u32,
        pub wl_sig: IdleSig,
    }
}

/// Nim `ArmExec[B]`: a dispatch table entry (lut.rs). The bus is the
/// entry's type parameter, so one pointer type serves both tables.
pub type ArmExec = fn(&mut Nds, u32);

// ---- the bus types (nds.nim) and the mixins (bus9.nim, bus7.nim) ----

/// Nim's bus objects hold `nds {.cursor.}`; here they are type tags
/// and every mixin takes the machine.
#[derive(Clone, Copy, Default, Debug)]
pub struct Arm9Bus;
#[derive(Clone, Copy, Default, Debug)]
pub struct Arm7Bus;
#[derive(Clone, Copy, Default, Debug)]
pub struct Dma9Bus;

/// arm/cpu.nim's `mixin`s on B (bus9.nim / bus7.nim implement them), plus
/// `cpu` (Nim reaches the CPU through itself) and the two tables.
pub trait ArmBus: Sized + 'static {
    /// Nim `armv5(B)`: `when armv5(B):` -> `if B::ARMV5 {`.
    const ARMV5: bool;
    /// The CPU this bus serves: `cpu.x` -> `B::cpu(n).x`.
    fn cpu(n: &mut Nds) -> &mut ArmCpu;
    fn read8(n: &mut Nds, a: u32) -> u32;
    fn read16(n: &mut Nds, a: u32) -> u32;
    fn read32(n: &mut Nds, a: u32) -> u32;
    fn write8(n: &mut Nds, a: u32, v: u8);
    fn write16(n: &mut Nds, a: u32, v: u16);
    fn write32(n: &mut Nds, a: u32, v: u32);
    fn fetch32(n: &mut Nds, a: u32) -> u32;
    fn fetch16(n: &mut Nds, a: u32) -> u32;
    fn idle_epoch(n: &mut Nds) -> u64;
    fn ev_epoch(n: &mut Nds) -> u64;
    fn dev_read(n: &mut Nds) -> bool;
    fn clear_dev(n: &mut Nds);
    fn idle_sig(n: &mut Nds) -> IdleSig;
    fn irq_line(n: &mut Nds) -> bool;
    fn irq_wake(n: &mut Nds) -> bool;
    fn data_overlap(n: &mut Nds);
    fn access_cycles(n: &mut Nds) -> i64;
    fn cp15_read(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32) -> u32;
    fn cp15_write(n: &mut Nds, op1: u32, cn: u32, cm: u32, op2: u32, v: u32);
    fn data_cached(n: &mut Nds, a: u32) -> bool;
    fn swi_hook(n: &mut Nds, comment: u32) -> bool;
    fn slice_cut(n: &mut Nds) -> i64;
    /// Nim `arm_table(B)` / `thumb_table(B)` (`dispatch_tables(B)`).
    fn arm_table() -> &'static [ArmExec; 4096];
    fn thumb_table() -> &'static [ArmExec; 1024];
}

/// io/dma.nim's `mixin`s on B (Dma9Bus in bus9.nim, Arm7Bus in bus7.nim),
/// plus the channel set and IRQ controller Nim reaches through `d`.
pub trait DmaBus: Sized + 'static {
    /// `d.x` -> `B::dma(n).x` (n.dma9 / n.dma7).
    fn dma(n: &mut Nds) -> &mut Dma;
    fn irq(n: &mut Nds) -> &mut IrqCtl;
    fn read16(n: &mut Nds, a: u32) -> u32;
    fn read32(n: &mut Nds, a: u32) -> u32;
    fn write16(n: &mut Nds, a: u32, v: u16);
    fn write32(n: &mut Nds, a: u32, v: u32);
    fn dma_stall(n: &mut Nds, cycles: i64);
}

// ---- arm/cp15.nim ----

nds_struct! {
    pub struct Cp15 {
        pub control: u32,
        pub dtcm_reg: u32,
        pub itcm_reg: u32,
        pub dtcm_base: u32,
        pub dtcm_size: u32,
        pub itcm_size: u32,
        pub dtcm_enabled: bool,
        pub itcm_enabled: bool,
        pub dtcm_load_mode: bool,
        pub itcm_load_mode: bool,
        pub prot_regions: [u32; 8],
        pub dcache_cfg: u32,
        pub icache_cfg: u32,
        pub wbuf_cfg: u32,
        pub data_perm: u32,
        pub code_perm: u32,
        pub dcache_lock: u32,
        pub icache_lock: u32,
        pub trace_pid: u32,
        pub halt_request: bool,
    }
}

// ---- mem/vram.nim ----

pub const VRAM_TOTAL: usize = 656 * 1024;
pub const BLOCK_SHIFT: usize = 10;
pub const ZERO_BASE: usize = VRAM_TOTAL;
pub const VRAM_BLOCKS: usize = (VRAM_TOTAL >> BLOCK_SHIFT) + 1;
pub const TOUCH_WORDS: usize = VRAM_BLOCKS.div_ceil(64);
pub const TOUCH_ALL: usize = TOUCH_WORDS * 64 - 1;

pub type Touch = [u64; TOUCH_WORDS];

nim_enum! {
    pub enum VramBank { A, B, C, D, E, F, G, H, I }
}
nim_enum! {
    pub enum VramRegion {
        Lcdc, ABg, AObj, BBg, BObj, Arm7, Texture, TexPal,
        ABgExtPal, AObjExtPal, BBgExtPal, BObjExtPal,
    }
}
/// Nim `ptr UncheckedArray[uint8]` to a page: its first byte's index
/// in `Vram.mem`, `ZERO_BASE` for the `zero` page, `PAGE_NIL` for nil.
pub type PagePtr = i32;
pub const PAGE_NIL: PagePtr = -1;

nds_struct! {
    pub struct Vram {
        pub mem: Vec<u8>,
        pub cnt: [u8; 9],
        pub pages: [Vec<u16>; 12],
        pub fast: [Vec<PagePtr>; 12],
        pub wfast: [Vec<PagePtr>; 12],
        pub zero: Vec<u8>,
        pub vramstat: u8,
        pub tex_gen: u64,
        pub vgen: [u32; VRAM_BLOCKS],
        pub remap_gen: u64,
        pub pbase: [Vec<i32>; 12],
    }
}

nds_struct! {
    /// Nim's `pages`, `pbase`, `touch` pointers and `vram` cursor are
    /// gone: `pages`/`pbase` are `v.fast[region]`/`v.pbase[region]`, and
    /// rd8/rd16/rd32/fetch8 take `(w, v: &Vram, touch: &mut Touch, ...)`.
    pub struct RegionView {
        pub mask: usize,
        pub region: VramRegion,
    }
}

// ---- io/irq.nim ----

nim_enum! {
    pub enum IrqSource {
        VBlank = 0, HBlank = 1, VCount = 2,
        Timer0 = 3, Timer1 = 4, Timer2 = 5, Timer3 = 6,
        Serial = 7,
        Dma0 = 8, Dma1 = 9, Dma2 = 10, Dma3 = 11,
        Keypad = 12, GbaSlot = 13,
        IpcSync = 16, IpcSendEmpty = 17, IpcRecvNotEmpty = 18,
        CartDone = 19, CartIreq = 20,
        GxFifo = 21,
        Lid = 22,
        Spi = 23,
        Wifi = 24,
    }
}

nds_struct! {
    pub struct IrqCtl {
        pub ime: u32,
        pub ie: u32,
        pub iff: u32,
    }
}

// ---- io/timers.nim ----

nds_struct! {
    pub struct Timers {
        pub first_event: NdsEvent,
        pub reload: [u16; 4],
        pub control: [u16; 4],
        pub counter: [u16; 4],
        pub start_at: [i64; 4],
    }
}

// ---- io/ipc.nim ----

nds_struct! {
    pub struct IpcEnd {
        pub sync_out: u8,
        pub sync_irq_enable: bool,
        pub fifo_enable: bool,
        pub send_empty_irq: bool,
        pub recv_irq: bool,
        pub error: bool,
        pub last_recv: u32,
    }
}

nds_struct! {
    pub struct Ipc {
        pub arm9: IpcEnd,
        pub arm7: IpcEnd,
        pub q: [VecDeque<u32>; 2],
    }
}

// ---- io/input.nim ----

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them); other crates name them too.
    #[allow(non_camel_case_types)]
    pub enum NdsButton { nbA, nbB, nbSelect, nbStart, nbRight, nbLeft, nbUp, nbDown, nbR, nbL, nbX, nbY }
}
pub use NdsButton::*;

nds_struct! {
    pub struct Input {
        /// Nim `set[NdsButton]`.
        pub held: u32,
        pub keycnt9: u16,
        pub keycnt7: u16,
        pub touching: bool,
        pub touch_x: isize,
        pub touch_y: isize,
        pub lid_closed: bool,
        pub penirq_enabled: bool = true,
    }
}

// ---- io/mic.nim ----

nds_struct! {
    pub struct Mic {
        pub buf: Vec<i16>,
        pub rd: isize,
        pub acc: i64,
        pub rate: isize,
        pub last: i64,
    }
}

// ---- io/divsqrt.nim ----

nds_struct! {
    pub struct DivSqrt {
        pub divcnt: u32,
        pub numer: i64,
        pub denom: i64,
        pub quot: i64,
        pub rem: i64,
        pub div_done: i64,
        pub sqrtcnt: u32,
        pub sqrt_param: u64,
        pub sqrt_result: u32,
        pub sqrt_done: i64,
    }
}

// ---- io/dma.nim ----

nim_enum! {
    pub enum DmaTiming {
        Immediate, VBlank, HBlank, DisplayStart, MainMemDisplay,
        Cart, GbaSlot, GxFifo, Wifi, None,
    }
}
nds_struct! {
    pub struct DmaChannel {
        pub sad: u32,
        pub dad: u32,
        pub cnt: u32,
        pub cur_src: u32,
        pub cur_dst: u32,
        pub cur_count: u32,
        pub enabled: bool,
    }
}

nds_struct! {
    pub struct Dma {
        pub is9: bool,
        pub ch: [DmaChannel; 4],
        pub fill: [u32; 4],
        pub dma_access: bool,
    }
}

// ---- io/cartcrypt.nim ----

nds_struct! {
    pub struct Key1 {
        pub buf: Vec<u32> = zeroed(0x412),
        pub code: [u32; 3],
    }
}

nds_struct! {
    #[derive(PartialEq, Eq)]
    pub struct Key2 {
        pub x: u64,
        pub y: u64,
    }
}

nim_enum! {
    pub enum SecureAreaForm { None, Encrypted, Decrypted, Destroyed, Unknown }
}
// ---- io/backup.nim ----

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum BackupKind { bkAuto, bkNone, bkEeprom512, bkEeprom, bkEeprom128k, bkFram, bkFlash }
}
pub use BackupKind::*;

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum BackupPhase { bpIdle, bpDetect, bpAddr, bpData, bpStatus, bpWrsr, bpId, bpDone }
}
pub use BackupPhase::*;

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum IrPhase { irCommand, irPass, irVersion, irRecv, irIgnore }
}
pub use IrPhase::*;

nds_struct! {
    pub struct Backup {
        pub kind: BackupKind,
        pub data: Vec<u8>,
        pub dirty: bool,
        pub status: u8,
        pub phase: BackupPhase,
        pub cmd: u8,
        pub address: u32,
        pub addr_left: isize,
        pub dummy: isize,
        pub id_idx: isize,
        pub detect: Vec<u8>,
        pub detect_pc: u32,
        pub ir: bool,
        pub ir_phase: IrPhase,
        pub detected: bool,
        pub loaded: bool,
        pub written: bool,
        pub flash_cmds: bool,
        pub force: BackupKind,
        pub dropped: usize,
    }
}

// ---- io/cart.nim ----

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum CardMode { cmRaw, cmKey1, cmMain }
}
pub use CardMode::*;

nds_struct! {
    pub struct Cart {
        pub rom: Vec<u8>,
        pub chip_id: u32,
        pub mode: CardMode,
        pub in_reset: bool,
        pub key1_table: Vec<u8>,
        pub key1: Key1,
        pub secure: Vec<u8>,
        pub card_k2: Key2,
        pub con_k2: Key2,
        pub card_k2_on: bool,
        pub seed_lo: [[u32; 2]; 2],
        pub seed_hi: [[u32; 2]; 2],
        pub last_cmd: [u8; 8],
        pub key1_repeat: bool,
        pub sec_pos: isize,
        pub auxspicnt: u16,
        pub romctrl: u32,
        pub command: [u8; 8],
        pub buf: Vec<u8>,
        pub pos: usize,
        pub last_word: u32,
        pub owner_arm7: bool,
        pub backup: Backup,
        pub spi_out: u8,
        pub spilog: bool,
        pub cartlog: bool,
        pub spi_busy_until: i64,
    }
}

// ---- io/spi.nim ----

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum FlashState { fsIdle, fsAddr, fsRead, fsWrite, fsErase, fsStatus, fsId, fsOther }
}
pub use FlashState::*;

nds_struct! {
    pub struct Spi {
        pub cnt: u16,
        pub data_out: u8,
        pub firmware: Vec<u8>,
        pub firmware_dirty: bool,
        pub pending: u8,
        pub busy_until: i64,
        pub hold_at_start: bool,
        pub in_flight: bool,
        pub fstate: FlashState,
        pub faddr: u32,
        pub faddr_bytes: isize,
        pub fid_idx: isize,
        pub fcmd: u8,
        pub fwrote: bool,
        pub write_enable: bool,
        pub wip_until: i64,
        pub deep_power_down: bool,
        pub tsc_value: u16,
        pub tsc_byte: isize,
        pub tsc_8bit: bool,
        pub mic: Mic,
        pub pm_ctrl: u8,
        pub pm_lite: bool,
        pub battery_low: bool,
        pub ext_power: bool,
        pub mic_amp: u8,
        pub mic_gain: u8,
        pub bl_level: u8,
        pub bl_force_max: bool,
        pub power_off: bool,
        pub pm_index: isize,
        pub selected: isize,
    }
}

// ---- io/spu.nim ----

pub const FIFO_WORDS: usize = 8;

nds_struct! {
    pub struct SpuChannel {
        pub cnt: u32,
        pub sad: u32,
        pub tmr: u16,
        pub pnt: u16,
        pub len: u32,
        pub active: bool,
        pub ctr: u32,
        pub pos: i32,
        pub output: i32,
        pub adpcm_pcm: i32,
        pub adpcm_index: i32,
        pub loop_pcm: i32,
        pub loop_index: i32,
        pub lfsr: u16,
        pub fifo: [u32; FIFO_WORDS],
        pub sw: i32,
        pub fetched: i32,
        pub cur_word: i32,
    }
}

nds_struct! {
    pub struct SpuCapture {
        pub cnt: u8,
        pub dad: u32,
        pub len: u16,
        pub ctr: u32,
        pub addr_cur: u32,
        pub words_left: u32,
        pub acc: u32,
        pub acc_bytes: isize,
    }
}

nds_struct! {
    pub struct Spu {
        pub ch: [SpuChannel; 16],
        pub soundcnt: u16,
        pub bias: u16,
        pub cap: [SpuCapture; 2],
        pub next_tick: i64,
        pub samples: Vec<f32>,
        pub last_l: u16,
        pub last_r: u16,
    }
}

// ---- io/rtc.nim ----

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum RtcState { rsIdle, rsCommand, rsWrite, rsRead }
}
pub use RtcState::*;

nim_enum! {
    pub enum IntMode { None, Freq, MinuteEdge, MinuteSteady1, Alarm, MinuteSteady2, Hz32k }
}

nds_struct! {
    pub struct Rtc {
        pub reg: u16,
        pub state: RtcState,
        pub command: isize,
        pub buf: [u8; 7],
        pub count: isize,
        pub index: isize,
        pub bit: isize,
        pub shift: u8,
        pub out_bit: u8,
        pub stat1: u8,
        pub stat2: u8,
        pub alarm1: [u8; 3],
        pub alarm2: [u8; 3],
        pub adjust: u8,
        pub free: u8,
        pub offset: i64,
        pub weekday_offset: isize,
        pub adj_since: i64,
        pub fixed: bool,
        pub fixed_start: i64,
        pub slept: i64,
        pub last_ticks: i64,
        pub int1_latch: bool,
        pub int2_latch: bool,
        pub minute_started: bool,
        pub si_high: bool,
        pub next_due: i64,
        pub rcnt: u16,
    }
}

// ---- io/slot2.nim ----

nim_enum! {
    pub enum Slot2Kind { Empty, GbaCart, RumblePak, ExpansionPak }
}
nds_struct! {
    pub struct GbaCart {
        pub rom: Vec<u8>,
        pub save_type: StorageType,
        pub save: Vec<u8>,
        pub dirty: bool,
        pub has_rtc: bool,
        /// Nim `set[FlashStateFlag]`.
        pub flash_state: u32,
        pub flash_bank: u8,
        pub ee_in: [u8; 81],
        pub ee_bits: isize,
        pub ee_sized: bool,
        pub ee_out: u64,
        pub ee_out_left: isize,
        pub gpio_data: u8,
        pub gpio_dir: u8,
        pub gpio_ctl: u8,
    }
}

nds_struct! {
    pub struct RumblePak {
        pub rumble_latch: bool,
        pub rumble_edges: isize,
        pub rumble_last: isize,
    }
}

nds_struct! {
    pub struct ExpansionPak {
        pub exp_ram: Vec<u8>,
        pub exp_unlocked: bool,
    }
}

/// Nim's case object: `case s.dev of SlotGbaCart: s.dev.cart` ->
/// `match &mut s.dev { SlotGbaCart(cart) => ... }`, or the accessors.
#[derive(Clone, Default)]
pub enum Slot2Device {
    #[default]
    SlotEmpty,
    SlotGbaCart(GbaCart),
    SlotRumblePak(RumblePak),
    SlotExpansionPak(ExpansionPak),
}
pub use Slot2Device::*;

impl NdsZero for Slot2Device {
    fn nds_zero() -> Self {
        SlotEmpty
    }
}

impl Slot2Device {}

nds_struct! {
    pub struct Slot2 {
        pub dev: Slot2Device,
    }
}

// ---- io/wifi.nim ----

pub const WIFI_REGS: usize = 0x800;

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum FrameKind { fkLoc, fkBeacon, fkCmd, fkCmdAck, fkReply }
}
pub use FrameKind::*;

nds_struct! {
    /// A frame is not changed once on the air: Nim shares the ref between
    /// the sender and every receiver; here an `Arc`.
    pub struct AirFrame {
        pub sender: isize,
        pub serial: isize,
        pub kind: FrameKind,
        pub channel: isize,
        pub rate: u16,
        pub aid: isize,
        pub start: i64,
        pub data_at: i64,
        pub stop: i64,
        pub bytes: Vec<u8>,
    }
}

/// What Nim does to another station at once (`post` -> its
/// `queue_rx`, `deliver` -> its `got_ack`), queued for the AirLink, which
/// hands it over before that machine runs again (NDS_SPLIT.md, "Air").
#[derive(Clone)]
pub enum AirMail {
    Frame(Arc<AirFrame>),
    Ack { station: isize, serial: isize },
}

nds_struct! {
    /// Nim's `stations: seq[Wifi]` holds the other machines' Wifi
    /// objects; here their station numbers, and `mail` (see AirMail).
    pub struct Air {
        pub stations: Vec<isize>,
        pub frames: isize,
        pub late: isize,
        pub mail: Vec<AirMail>,
    }
}

nds_struct! {
    pub struct RxSlot {
        pub f: Arc<AirFrame>,
        pub start_at: i64,
        pub end_at: i64,
        pub started: bool,
    }
}

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum TxStage { tsIdle, tsPreamble, tsData, tsAckWait, tsReplies }
}
pub use TxStage::*;

nds_struct! {
    /// `air` is shared between machines (an `Arc<Mutex>`, so a machine can
    /// move between threads).
    pub struct Wifi {
        pub regs: Vec<u16> = zeroed(WIFI_REGS),
        pub ram: Vec<u16> = zeroed(0x1000),
        pub bb: [u8; 0x100],
        pub rf: [u32; 0x40],
        pub masks: Vec<u16> = zeroed(WIFI_REGS),
        pub irq_active: bool,
        pub random: u16,
        pub random_at: i64,
        pub us_base: u64,
        pub us_base_at: i64,
        pub us_running: bool,
        pub next_ms: i64,
        pub irq15_at: i64,
        pub cmd_count_at: i64,
        pub short_preamble: bool,
        pub tx_src: isize,
        pub tx_stage: TxStage,
        pub tx_at: i64,
        pub tx_hdr: isize,
        pub tx_frame: Option<Arc<AirFrame>>,
        pub tx_serial: isize,
        pub tx_acked: bool,
        pub beacon_due: bool,
        pub mp_mask: u16,
        pub mp_replied: u16,
        pub reply_at: i64,
        pub reply_bssid: [u8; 6],
        pub rx: Vec<RxSlot>,
        pub air: Option<Arc<Mutex<Air>>>,
        pub station: isize,
        pub air_offset: i64,
        pub channel: isize,
        pub tx_frames: isize,
        pub rx_frames: isize,
        pub firmware: Vec<u8>,
    }
}

// ---- gpu/engine2d.nim ----

pub const MMEM_FIFO_WORDS: usize = 16;

nim_enum! {
    // The variant names are the state layout's (savestate.rs prints them).
    #[allow(non_camel_case_types)]
    pub enum EngineId { engA, engB }
}
pub use EngineId::*;

nim_enum! {
    /// Nim's `line3d: ptr array[256, uint32]` (gpu3d.line, gpu.nim's
    /// `none3d`, an HD sub-dot line, or nil) is this selector; a proc that
    /// reads the line takes the buffer as `line3d: &[u32; 256]`.
    pub enum Line3d { None, Gpu3d, None3d, Sub }
}
nds_struct! {
    /// Cursors `vram`, `palette`, `oam` -> parameters (`palette:
    /// &[u16]`, `oam: &mut [u16]`: this engine's 512 entries of
    /// Gpu.palette / Gpu.oam); `line3d` is a selector (Line3d).
    pub struct Engine2D {
        pub id: EngineId,
        pub dispcnt: u32,
        pub bgcnt: [u16; 4],
        pub bghofs: [u16; 4],
        pub bgvofs: [u16; 4],
        pub bgpa: [i16; 2],
        pub bgpb: [i16; 2],
        pub bgpc: [i16; 2],
        pub bgpd: [i16; 2],
        pub bgx: [i32; 2],
        pub bgy: [i32; 2],
        pub bgx_latch: [i32; 2],
        pub bgy_latch: [i32; 2],
        pub winh: [u16; 2],
        pub winv: [u16; 2],
        pub winin: u16,
        pub winout: u16,
        pub mosaic: u16,
        pub bldcnt: u16,
        pub bldalpha: u16,
        pub bldy: u16,
        pub dispcapcnt: u32,
        pub master_bright: u16,
        pub line: [u16; 256],
        pub gfx: [u16; 256],
        pub enabled: bool,
        pub line3d: Line3d,
        pub win_inside: [bool; 2],
        pub mos_bgx: [i32; 2],
        pub mos_bgy: [i32; 2],
        pub mmem_fifo: [u16; MMEM_FIFO_WORDS * 2],
        pub mmem_rd: usize,
        pub mmem_n: usize,
        pub mmem_last: u16,
        pub mmem_line: [u16; 256],
        pub bgpix: [[u16; 256]; 4],
        pub objpix: [u16; 256],
        pub objprio: [u8; 256],
        pub objattr: [u8; 256],
        pub winmask: [u8; 256],
        pub lsb: [u8; 256],
        pub lsb_on: bool,
        pub line_semi: bool,
        pub line_objwin: bool,
        pub obj_prios: u8,
        pub lc_on: bool,
        pub mem_gen: u64,
        pub lgen: [u64; 192],
        pub touch: Touch,
        pub lc_valid: [bool; 192],
        pub lc_key: Vec<LineKey> = vec![LineKey::default(); 192],
        pub lc_touch: Vec<Touch> = vec![[0u64; TOUCH_WORDS]; 192],
        pub lc_vsum: [u64; 192],
        pub lc_line: Vec<[u16; 256]> = vec![[0u16; 256]; 192],
        pub lc_3d: Vec<[u32; 256]>,
        pub lc_reused: isize,
        pub hd_on: bool,
        pub gp_valid: [bool; 192],
        pub gp_key: Vec<LineKey> = vec![LineKey::default(); 192],
        pub gp_vsum: [u64; 192],
        pub gp_reused: isize,
        pub gp_on: bool,
    }
}

nds_struct! {
    #[derive(PartialEq, Eq)]
    pub struct LineKey {
        pub gen_: u64, // `gen` is reserved in edition 2024
        pub dispcnt: u32,
        pub bgcnt: [u16; 4],
        pub bghofs: [u16; 4],
        pub bgvofs: [u16; 4],
        pub bgpa: [i16; 2],
        pub bgpb: [i16; 2],
        pub bgpc: [i16; 2],
        pub bgpd: [i16; 2],
        pub bgx: [i32; 2],
        pub bgy: [i32; 2],
        pub mos_bgx: [i32; 2],
        pub mos_bgy: [i32; 2],
        pub winh: [u16; 2],
        pub winin: u16,
        pub winout: u16,
        pub mosaic: u16,
        pub bldcnt: u16,
        pub bldalpha: u16,
        pub bldy: u16,
        pub master_bright: u16,
        pub win_inside: [bool; 2],
        pub uses3d: bool,
    }
}

nds_struct! {
    pub struct HdPaint {
        pub top: [u16; 256],
        pub sec: [u16; 256],
        pub topl: [u8; 256],
        pub secl: [u8; 256],
        pub windows: bool,
        pub bld: u32,
        pub mode: u32,
        pub eva: u32,
        pub evb: u32,
        pub evy: u32,
        pub bmode: u32,
        pub bfactor: u32,
    }
}

// ---- gpu/gpu.nim ----

nds_struct! {
    pub struct DispStat {
        pub vcount_setting: u16,
        pub vblank_irq: bool,
        pub hblank_irq: bool,
        pub vcount_irq: bool,
    }
}

nds_struct! {
    pub struct Gpu {
        pub vram: Vram,
        pub palette: [u16; 1024],
        pub oam: [u16; 1024],
        pub engine_a: Engine2D,
        pub engine_b: Engine2D,
        pub capturing: bool,
        pub mmem_need: isize,
        pub powcnt1: u16,
        pub vcount: usize,
        pub in_hblank: bool,
        pub in_vblank: bool,
        pub stat9: DispStat,
        pub stat7: DispStat,
        pub top: Vec<u16> = zeroed(256 * 192),
        pub bottom: Vec<u16> = zeroed(256 * 192),
        pub frame_count: isize,
        pub hd: usize,
        pub hd_top: Vec<u16>,
        pub hd_bottom: Vec<u16>,
        pub hd_sub: [u32; 256],
        pub hd_out: [u16; 256],
        pub hd_out2: [u16; 256],
        pub hd_clear_gfx: [u16; 256],
        pub hd_clear_line: [u16; 256],
        pub hd_paint: HdPaint,
        pub hd_rep_ok: [Vec<bool>; 2],
        pub hd_rep: [Vec<[u16; 256]>; 2],
        pub hd_lp: [u32; 256],
        pub hd_lg: [u16; 256],
        pub hd_ld: [u16; 256],
        pub hd_a_gfx: Vec<u16>,
        pub hd_a_line: Vec<u16>,
        pub hd_vline: [u16; 256],
        pub hd_bline: [u16; 256],
        pub cap_hd: [Vec<u16>; 4],
        pub gpu_on: bool,
        pub gpu_plane: Vec<u32>,
        pub gpu_plane2: Vec<u32>,
        pub gpu_lines: Vec<u32>,
        pub gpu_frames: isize,
        pub gpu_row_at: [u32; 192],
        pub gpu_row2_at: [u32; 192],
        pub want_dots: bool,
        pub gpu_handback: bool,
        pub gpu_cpu: bool,
        pub gpu_frame_cpu: bool,
        pub gpu_paint: HdPaint,
        pub cap_1x: [Vec<u32>; 4],
    }
}

nds_struct! {
    pub struct HdSide {
        pub top: Vec<u16>,
        pub bottom: Vec<u16>,
        pub cap_hd: [Vec<u16>; 4],
        pub cap_1x: [Vec<u32>; 4],
        pub rep_ok: [Vec<bool>; 2],
        pub rep: [Vec<[u16; 256]>; 2],
        pub g3: Hd3dSide,
    }
}

// ---- gpu3d/geometry.nim ----

pub type Mat = [i32; 16];

nds_struct! {
    #[derive(PartialEq, Eq)]
    pub struct Vertex {
        pub x: i32,
        pub y: i32,
        pub z: i32,
        pub w: i32,
        pub r: i32,
        pub g: i32,
        pub b: i32,
        pub s: i32,
        pub t: i32,
        pub sx: i32,
        pub sy: i32,
        pub z24: i32,
    }
}

nds_struct! {
    #[derive(PartialEq, Eq)]
    pub struct Polygon {
        pub first: i32,
        pub count: i32,
        pub attr: u32,
        pub tex: u32,
        pub pltt: u32,
        pub ymin: i32,
        pub ymax: i32,
        pub translucent: bool,
    }
}

nds_struct! {
    pub struct Geometry {
        pub mode: usize,
        pub proj: Mat,
        pub pos: Mat,
        pub vec: Mat,
        pub tex: Mat,
        pub clip: Mat,
        pub proj_stack: Mat,
        pub tex_stack: Mat,
        pub pos_stack: [Mat; 32],
        pub vec_stack: [Mat; 32],
        pub proj_sp: usize,
        pub pos_sp: usize,
        pub tex_sp: usize,
        pub stack_error: bool,
        pub vx: i32,
        pub vy: i32,
        pub vz: i32,
        pub cr: i32,
        pub cg: i32,
        pub cb: i32,
        pub s_in: i32,
        pub t_in: i32,
        pub s: i32,
        pub t: i32,
        pub attr_next: u32,
        pub attr: u32,
        pub teximage: u32,
        pub pltt_base: u32,
        pub prim: usize,
        pub vbuf: [Vertex; 4],
        pub nbuf: usize,
        pub strip_odd: bool,
        pub strip_shared: bool,
        pub light_vec: [[i32; 3]; 4],
        pub half_vec: [[i32; 3]; 4],
        pub light_col: [[i32; 3]; 4],
        pub diffuse: [i32; 3],
        pub ambient: [i32; 3],
        pub specular: [i32; 3],
        pub emission: [i32; 3],
        pub shine_table_on: bool,
        pub shine: [u8; 128],
        pub vp_x1: i32,
        pub vp_y1: i32,
        pub vp_x2: i32,
        pub vp_y2: i32,
        pub one_dot_depth: u32,
        pub hd_on: bool,
        pub hpos: Vec<[i32; 2]>,
        pub polys: Vec<Polygon>,
        pub verts: Vec<Vertex>,
        pub vram_count: usize,
        pub overflow: bool,
        pub pos_result: [i32; 4],
        pub vec_result: [i16; 3],
        pub box_result: bool,
    }
}

// ---- gpu3d/render.nim ----

pub const W: usize = 256;
pub const H: usize = 192;
pub const NPIX: usize = W * H;

nds_struct! {
    pub struct Px {
        pub depth: u32,
        pub below: u32,
        pub below_depth: u32,
        pub opaque_id: u8,
        pub trans_id: u8,
        pub flags: u8,
        pub aacov: u8,
    }
}

/// Nim's `ptr UncheckedArray[uint8]` texture/palette page pointers
/// (`tex_pages`, `pal_pages`): `zero_page`, a page of `Vram.mem` (its first
/// byte's index), or `mixed[k]`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RenderPage {
    #[default]
    Zero,
    Vram(u32),
    Mixed(u32),
}
impl NdsZero for RenderPage {
    fn nds_zero() -> Self {
        RenderPage::Zero
    }
}

/// Nim `RendererOf[S: static int]`. `color`/`px` are `Vec`s of
/// NPIX*S*S; page pointers are `RenderPage`s.
#[derive(Clone)]
pub struct RendererOf<const S: usize> {
    pub color: Vec<u32>,
    pub px: Vec<Px>,
    pub regs: [u32; 40],
    pub tex_pages: [RenderPage; 32],
    pub pal_pages: [RenderPage; 8],
    pub zero_page: Vec<u8>,
    pub mixed: Vec<Vec<u8>>,
    pub order: Vec<i64>,
    pub line_cost: [i32; H],
    pub tc_gen: u64,
    pub tc_pool: Vec<u32>,
    pub tc_used: usize,
    pub tc_index: HashMap<u64, usize>,
    pub rdlines: u32,
    pub underflow: bool,
}

impl<const S: usize> Default for RendererOf<S> {
    fn default() -> Self {
        RendererOf {
            color: zeroed(NPIX * S * S),
            px: zeroed(NPIX * S * S),
            regs: [0; 40],
            tex_pages: [RenderPage::Zero; 32],
            pal_pages: [RenderPage::Zero; 8],
            zero_page: Vec::new(),
            mixed: Vec::new(),
            order: Vec::new(),
            line_cost: [0; H],
            tc_gen: 0,
            tc_pool: Vec::new(),
            tc_used: 0,
            tc_index: HashMap::new(),
            rdlines: 0,
            underflow: false,
        }
    }
}
impl<const S: usize> NdsZero for RendererOf<S> {
    fn nds_zero() -> Self {
        Self::default()
    }
}

pub type Renderer = RendererOf<1>;

nds_struct! {
    pub struct PolyCtx {
        pub attr: u32,
        pub tex: u32,
        pub pltt: u32,
        /// Nim `ptr UncheckedArray[uint32]` into `tc_pool`: its index, None = nil.
        pub tc: Option<usize>,
        pub sw: usize,
        pub th: usize,
        pub rep_s: bool,
        pub rep_t: bool,
        pub fmask_s: usize,
        pub fmask_t: usize,
        pub id: u8,
        pub alpha: i32,
        pub mode: u32,
        pub textured: bool,
        pub fog: bool,
        pub wbuffer: bool,
        pub highlight: bool,
        pub blend: bool,
        pub aref: i32,
        pub aa: bool,
        pub wire: bool,
        pub curse: bool,
    }
}

nds_struct! {
    pub struct Edge {
        pub x0: i32,
        pub y0: i32,
        pub x1: i32,
        pub y1: i32,
        pub a: i32,
        pub b: i32,
        pub slope: i64,
        pub xmaj: bool,
        pub amaj: bool,
        pub dec: bool,
        pub vert: bool,
    }
}

nds_struct! {
    pub struct Run {
        pub s: i32,
        pub e: i32,
        pub xmaj: bool,
        pub inc: bool,
        pub vert: bool,
    }
}

nds_struct! {
    pub struct VAttr {
        pub c: [i64; 3],
        pub s: i64,
        pub t: i64,
        pub z: i64,
        pub w: i64,
    }
}

nds_struct! {
    pub struct EndAttr {
        pub x: i32,
        pub c: [i64; 3],
        pub s: i64,
        pub t: i64,
        pub z: i64,
        pub w: i64,
    }
}

nds_struct! {
    pub struct Chain {
        pub cur: usize,
        pub nxt: usize,
        pub dir: usize,
        pub built: Option<usize>,
        pub e: Edge,
    }
}

nds_struct! {
    pub struct SpanStep {
        pub d: i64,
        pub q: i64,
        pub rr: i64,
        pub n: i64,
        pub f: i64,
        pub acc: i64,
        pub len: i64,
        pub zk: i64,
        pub eqw: bool,
        pub inr: bool,
    }
}

// ---- gpu3d/gpu3d.nim ----

nds_struct! {
    pub struct FifoEntry {
        pub cmd: u8,
        pub param: u32,
        pub at: i64,
    }
}

nds_struct! {
    /// hd2/hd3/hd4 are None until HD is on.
    pub struct Gpu3d {
        pub geo: Geometry,
        pub ren: Renderer,
        pub disp3dcnt: u32,
        pub irq_mode: u32,
        pub fifo: VecDeque<FifoEntry>,
        pub pk_cmds: u32,
        pub pk_cmd: u8,
        pub pk_left: usize,
        pub ex_params: [u32; 32],
        pub cur_cmd: u8,
        pub cur_end: i64,
        pub stall_until: i64,
        pub next_vblank: i64,
        pub swap_pending: bool,
        pub swap_req: u32,
        pub geo_param: u32,
        pub ren_param: u32,
        pub polys: Vec<Polygon>,
        pub verts: Vec<Vertex>,
        pub rendered: bool,
        pub reuse_on: bool,
        pub reuse_ok: bool,
        pub reused: isize,
        pub last_gen: u64,
        pub last_disp3dcnt: u32,
        pub last_param: u32,
        pub last_regs: [u32; 40],
        pub last_polys: Vec<Polygon>,
        pub last_verts: Vec<Vertex>,
        pub last_is_cur: bool,
        pub last_hpos: Vec<[i32; 2]>,
        pub rdlines: u32,
        pub underflow_next: bool,
        pub line: [u32; 256],
        pub render_t0: i64,
        pub done_lines: usize,
        pub scratch_ok: bool,
        pub frame: Vec<u32> = zeroed(256 * 192),
        pub hd_scale: usize,
        pub hpos: Vec<[i32; 2]>,
        pub hd_verts: Vec<Vertex>,
        pub hd2: Option<Box<RendererOf<2>>>,
        pub hd3: Option<Box<RendererOf<3>>>,
        pub hd4: Option<Box<RendererOf<4>>>,
        pub hd_frame: Vec<u32>,
        pub gpu_on: bool,
        pub gpu_scene: Vec<u32>,
        pub gpu_last: Vec<u32>,
        pub gpu_gen: u32,
        pub gpu_tex: Vec<u8>,
        pub gpu_pal: Vec<u8>,
        pub gpu_tex_ver: u32,
        pub gpu_tex_gen: u64,
        pub gpu_late: Vec<Vec<u32>>,
        pub gpu_late_line: Vec<usize>,
        pub gpu_late_frame: isize,
        pub gpu_frame: isize,
        pub gpu_skip: bool,
        pub px_need: bool,
        pub px_ok: bool,
        pub cost_fits: isize,
        pub gpu_idle: bool,
        pub gpu_owed: bool,
        /// Not in the Nim: the rasteriser's threads (render.rs `Raster`).
        pub raster: crate::nds::render::Raster = Default::default(),
    }
}

nds_struct! {
    pub struct Hd3dSide {
        pub geo_hpos: Vec<[i32; 2]>,
        pub hpos: Vec<[i32; 2]>,
        pub frame: Vec<u32>,
        pub color: Vec<u32>,
    }
}

// ---- nds.nim ----

pub const DTLB_SIZE: usize = 256;
pub const DT_DTCM: u32 = 0;
pub const DT_MAIN: u32 = 1;
pub const DT_UNC: u32 = 2;
pub const DT_BUF: u32 = 4;
pub const DTLB_LOG: usize = 32;

nim_enum! {
    pub enum NdsBoot { Direct, Firmware }
}
nim_enum! {
    /// Which machine buffer a `HostPtr` points into (Nim: a raw pointer).
    pub enum NdsMem { Nil, Itcm, Dtcm, MainRam, Bios9, Bios7, SharedWram, Arm7Wram }
}

/// Nim `ptr UncheckedArray[uint8]` into one of the machine's memory
/// buffers: `p[i]` -> `host_mem(p.mem)[p.off + i]`, `p + k` -> `HostPtr { off: p.off + k, ..p }`,
/// `p == nil` -> `p.mem == NdsMem::Nil`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct HostPtr {
    pub mem: NdsMem,
    pub off: u32,
}
impl NdsZero for HostPtr {
    fn nds_zero() -> Self {
        HostPtr::default()
    }
}

pub const MAIN_RAM_SIZE: usize = 4 * 1024 * 1024;
pub const ITCM_SIZE: usize = 32 * 1024;
pub const DTCM_SIZE: usize = 16 * 1024;

pub const HOST_NIL: HostPtr = HostPtr { mem: NdsMem::Nil, off: 0 };

impl Nds {
    /// The whole buffer a `HostPtr` points into. Out of line: the hot callers
    /// test their own likely buffers first (`code_ld9`, `code_ld7`).
    #[inline(never)]
    pub fn host_mem(&self, m: NdsMem) -> &[u8] {
        match m {
            NdsMem::Nil => &[],
            NdsMem::Itcm => &self.itcm[..],
            NdsMem::Dtcm => &self.dtcm[..],
            NdsMem::MainRam => &self.main_ram[..],
            NdsMem::Bios9 => &self.bios9,
            NdsMem::Bios7 => &self.bios7,
            NdsMem::SharedWram => &self.shared_wram,
            NdsMem::Arm7Wram => &self.arm7_wram,
        }
    }

    /// An ARM9 code fetch's `size` bytes at `fptr9 + o`: main RAM, then ITCM,
    /// inline (fetch_line9 points `fptr9` at those or the BIOS).
    #[inline(always)]
    pub fn code_ld9<const SIZE: usize>(&self, o: usize) -> u32 {
        let p = self.fptr9;
        let i = p.off as usize + o;
        if p.mem == NdsMem::MainRam {
            ld_ram::<SIZE, MAIN_RAM_SIZE>(&self.main_ram, i)
        } else if p.mem == NdsMem::Itcm {
            ld_ram::<SIZE, ITCM_SIZE>(&self.itcm, i)
        } else {
            ld_le::<SIZE>(self.host_mem(p.mem), i)
        }
    }

    /// An ARM7 code fetch's `size` bytes at `fptr7 + o`: main RAM, ARM7 WRAM,
    /// shared WRAM inline, the BIOS out of line (fetch_page7's four).
    #[inline(always)]
    pub fn code_ld7<const SIZE: usize>(&self, o: usize) -> u32 {
        let p = self.fptr7;
        if p.mem == NdsMem::MainRam {
            return ld_ram::<SIZE, MAIN_RAM_SIZE>(&self.main_ram, p.off as usize + o);
        }
        let b: &[u8] = if p.mem == NdsMem::Arm7Wram {
            &self.arm7_wram
        } else if p.mem == NdsMem::SharedWram {
            &self.shared_wram
        } else {
            self.host_mem(p.mem)
        };
        ld_le::<SIZE>(b, p.off as usize + o)
    }

    /// `size` bytes at offset `i` of a data TLB entry's buffer: dtlb_fill9
    /// points DTCM entries into DTCM and every other kind into main RAM.
    #[inline(always)]
    pub fn dtlb_ld<const SIZE: usize>(&self, kind: u32, i: usize) -> u32 {
        if kind == DT_DTCM {
            ld_ram::<SIZE, DTCM_SIZE>(&self.dtcm, i)
        } else {
            ld_ram::<SIZE, MAIN_RAM_SIZE>(&self.main_ram, i)
        }
    }

    #[inline(always)]
    pub fn dtlb_st<const SIZE: usize>(&mut self, kind: u32, i: usize, v: u32) {
        if kind == DT_DTCM {
            st_ram::<SIZE, DTCM_SIZE>(&mut self.dtcm, i, v);
        } else {
            st_ram::<SIZE, MAIN_RAM_SIZE>(&mut self.main_ram, i, v);
        }
    }
}

/// `ld_le` on a buffer whose size is its type. A TLB entry or fetch pointer
/// is in range by construction (debug builds assert it); the clamp tells the
/// compiler so, where a slice would load its length and branch to a panic on
/// every fetch and data access.
#[inline(always)]
pub fn ld_ram<const SIZE: usize, const N: usize>(b: &[u8; N], i: usize) -> u32 {
    debug_assert!(i + SIZE <= N);
    ld_le::<SIZE>(b, i.min(N - SIZE))
}

#[inline(always)]
pub fn st_ram<const SIZE: usize, const N: usize>(b: &mut [u8; N], i: usize, v: u32) {
    debug_assert!(i + SIZE <= N);
    st_le::<SIZE>(b, i.min(N - SIZE), v);
}

/// `size` (1, 2, 4) bytes at `b[i]`, zero-extended.
#[inline(always)]
pub fn ld_le<const SIZE: usize>(b: &[u8], i: usize) -> u32 {
    if SIZE == 4 {
        ld32(b, i)
    } else if SIZE == 2 {
        ld16(b, i) as u32
    } else {
        b[i] as u32
    }
}

#[inline(always)]
pub fn st_le<const SIZE: usize>(b: &mut [u8], i: usize, v: u32) {
    if SIZE == 4 {
        st32(b, i, v);
    } else if SIZE == 2 {
        st16(b, i, v as u16);
    } else {
        b[i] = v as u8;
    }
}

impl Nds {}

/// Nim `cast[ptr uint16](addr b[i])[]` and its kin (the core runs on
/// little-endian hosts only): `ld16(&b, i)`, `st32(&mut b, i, v)`.
#[inline(always)]
pub fn ld16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes(*b[i..].first_chunk::<2>().unwrap())
}
#[inline(always)]
pub fn ld32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(*b[i..].first_chunk::<4>().unwrap())
}
#[inline(always)]
pub fn ld64(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(*b[i..].first_chunk::<8>().unwrap())
}
#[inline(always)]
pub fn st16(b: &mut [u8], i: usize, v: u16) {
    b[i..i + 2].copy_from_slice(&v.to_le_bytes());
}
#[inline(always)]
pub fn st32(b: &mut [u8], i: usize, v: u32) {
    b[i..i + 4].copy_from_slice(&v.to_le_bytes());
}

nds_struct! {
    pub struct DtlbEntry {
        pub tag: u32,
        pub kind: u32,
        pub base: HostPtr,
    }
}

nds_struct! {
    /// Nim `NDS`. Owned components are fields by value; built by
    /// `nds::new_nds`, which returns `Box<Nds>`.
    pub struct Nds {
        pub sched: NdsScheduler,
        pub arm9: ArmCpu,
        pub arm7: ArmCpu,
        pub cp15: Cp15,
        pub main_ram: Ram<MAIN_RAM_SIZE>,
        pub shared_wram: Vec<u8>,
        pub arm7_wram: Vec<u8>,
        pub itcm: Ram<ITCM_SIZE>,
        pub dtcm: Ram<DTCM_SIZE>,
        pub bios9: Vec<u8>,
        pub bios7: Vec<u8>,
        pub hle_bios9: bool,
        pub hle_bios7: bool,
        pub state_rooms: Vec<(String, isize)>,
        pub wramcnt: u8,
        pub exmemcnt: u16,
        pub exmem7_lo: u16,
        pub slot9_t: SlotTiming,
        pub slot7_t: SlotTiming,
        pub slot2: Slot2,
        pub vcount_write: isize,
        pub postflg9: u8,
        pub postflg7: u8,
        pub powcnt2: u16,
        pub wifiwaitcnt: u16,
        pub biosprot: u32,
        pub gpu: Gpu,
        pub gpu3d: Gpu3d,
        pub irq9: IrqCtl,
        pub irq7: IrqCtl,
        pub timers9: Timers,
        pub timers7: Timers,
        pub dma9: Dma,
        pub dma7: Dma,
        pub ipc: Ipc,
        pub divsqrt: DivSqrt,
        pub input: Input,
        pub spi: Spi,
        pub cart: Cart,
        pub spu: Spu,
        pub rtc: Rtc,
        pub wifi: Wifi,
        pub tm: MemTiming,
        pub pu_ok: [u32; 3],
        pub wait9: i64,
        pub wait7: i64,
        pub ovl9: i64,
        pub ovlx9: i64,
        pub ovl_top9: u32,
        pub last_fetch9: u32,
        pub last_data9: u32,
        pub last_pc9: u32,
        pub last_fetch7: u32,
        pub last_data7: u32,
        pub fline9: u32,
        pub fptr9: HostPtr,
        pub fitcm9: bool,
        pub fpage7: u32,
        pub fptr7: HostPtr,
        pub fseq7: [i64; 2],
        pub fjump7: [i64; 2],
        pub rtlb9: Box<[DtlbEntry; DTLB_SIZE]> = Box::new(core::array::from_fn(|_| DtlbEntry::default())),
        pub wtlb9: Box<[DtlbEntry; DTLB_SIZE]> = Box::new(core::array::from_fn(|_| DtlbEntry::default())),
        pub dtlb_log: [u16; DTLB_LOG],
        pub dtlb_dlog: [u16; DTLB_LOG],
        pub dtlb_logged: usize,
        pub dtlb_dlogged: usize,
        pub mmem_armed: [bool; 4],
        pub frame_done: bool,
        pub sleeping: bool,
        pub line_start: i64,
        pub unmapped_log: isize,
        pub unmapped_count: isize,
        pub idle_epoch: u64,
        pub idle_epoch9: u64,
        pub idle_epoch7: u64,
        pub ev_epoch: u64,
        pub dev9: bool,
        pub dev7: bool,
        pub long_on: bool,
        pub long_slice: bool,
        pub long_h9: bool,
        pub slice_from: i64,
        pub long_next: i64,
        pub cut_at: i64,
        pub iolog: bool,
        pub watch: u32,
        pub io_last: String,
        pub io_repeat: isize,
        /// Why the latest state load was refused.
        pub state_refusal: StateRefusal = Default::default(),
    }
}

// ---- cheats.nim ----

/// Nim `DsCheatMem`: six closures over the machine. A trait the
/// caller implements (the closures would all borrow the machine).
pub trait DsCheatMem {
    fn read8(&mut self, a: u32) -> u32;
    fn read16(&mut self, a: u32) -> u32;
    fn read32(&mut self, a: u32) -> u32;
    fn write8(&mut self, a: u32, v: u32);
    fn write16(&mut self, a: u32, v: u32);
    fn write32(&mut self, a: u32, v: u32);
}

nim_enum! {
    pub enum DsCheatKind { ActionReplay, CodeBreaker }
}

nds_struct! {
    pub struct DsCheat {
        pub name: String,
        pub codes: String,
        pub enabled: bool,
        pub error: String,
        pub kind: DsCheatKind,
        pub lines: Vec<(u32, u32)>,
        pub counter: u32,
    }
}

nds_struct! {
    pub struct DsCheats {
        pub cheats: Vec<DsCheat>,
        pub gamecode: u32,
        pub crc16: u32,
    }
}

// ---- air.nim ----

nds_struct! {
    pub struct AirLink {
        pub machines: Vec<Box<Nds>>,
        pub air: Arc<Mutex<Air>>,
        pub now: i64,
    }
}

// Every enum field's zero value is its first member (Nim's zero).
zero_via_default!(
    NdsEvent,
    CpuMode,
    VramBank,
    VramRegion,
    IrqSource,
    NdsButton,
    DmaTiming,
    SecureAreaForm,
    BackupKind,
    BackupPhase,
    IrPhase,
    CardMode,
    FlashState,
    RtcState,
    IntMode,
    Slot2Kind,
    FrameKind,
    TxStage,
    EngineId,
    Line3d,
    NdsBoot,
    NdsMem,
    DsCheatKind,
    StorageType,
);
