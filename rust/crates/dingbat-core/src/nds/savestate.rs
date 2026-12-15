//! Port of src/dingbat/nds/savestate.nim.
//!
//! Nim walks every object with `fieldPairs`, one generic rule per field
//! type, for three walkers (Saver, Loader, Layout). Rust has no reflection:
//! one walker fn per object (`walk_<type>`) names its fields in declaration
//! order, skipping its *_SKIP table, and calls the rule for each field's
//! type on `Io` (Saver, Loader and Layout in one struct, by `mode`). The
//! Layout text spells the Nim types; `tests` checks each walker's fields
//! against `T::FIELDS` minus its skip table, and the whole layout against
//! the Nim build's hash. The bytes are Nim's (states move between the cores).
//! A Nim `raise` is an `Err`; `try/except` a `match`.

use crate::gba::storage_chip::storage_bytes;
use crate::nds::*;
use std::sync::OnceLock;

// Fields each object does not save. Everything else is saved.
// (Names of Nim cursors and debug fields types.rs no longer has are kept:
// the tables are Nim's.)
pub const NDS_SKIP: &[&str] = &[
    // owned subsystems: sections of their own (io_machine)
    "sched",
    "arm9",
    "arm7",
    "gpu",
    "gpu3d",
    "irq9",
    "irq7",
    "timers9",
    "timers7",
    "dma9",
    "dma7",
    "ipc",
    "divsqrt",
    "input",
    "spi",
    "cart",
    "spu",
    "rtc",
    "wifi",
    "slot2",
    "tm", // its own section, without the derived tables
    "bios9",
    "bios7", // supplied on load
    "hle_bios9",
    "hle_bios7",   // checked against the loading machine (preamble)
    "state_rooms", // aligned payloads' bookkeeping (io_room)
    "unmapped_log",
    "iolog",
    "watch",
    "io_last",
    "io_repeat", // debug logging
    "idle_epoch",
    "idle_epoch9",
    "idle_epoch7",
    "ev_epoch",
    "dev9",
    "dev7", // idle-loop skipping, re-proved after a load
    "fline9",
    "fptr9",
    "fitcm9",
    "fpage7",
    "fptr7",
    "fseq7",
    "fjump7", // fetch fast paths, off after a load
    "rtlb9",
    "wtlb9",
    "dtlb_log",
    "dtlb_dlog",
    "dtlb_logged",
    "dtlb_dlogged", // ARM9 data TLB, off after a load
    "long_on",
    "long_slice",
    "long_h9",
    "slice_from",
    "long_next",
    "cut_at", // run_until's long slices
    "ovl9",
    "ovlx9",
    "ovl_top9",      // one opcode's data overlap (bus9.nim), stale between opcodes
    "state_refusal", // the latest load's refusal, not the machine's state
];
pub const CPU_SKIP: &[&str] = &[
    "bus",
    "trace",
    "profiling",
    "profile",
    "cprofile",
    "attn",
    // idle-loop skipping: a fresh detector proves the same loops again
    "wl_on",
    "wl_until",
    "wl_bump",
    "wl_head",
    "wl_other",
    "wl_epoch",
    "wl_have",
    "wl_tries",
    "wl_idle",
    "wl_cycles",
    "wl_instrs",
    "wl_fails",
    "wl_skipped",
    "wl_cold",
    "wl_regs",
    "wl_cpsr",
    "wl_spsr",
    "wl_sig",
    "wl_ev",
];
// cachability by address and the cache enables: update_regions(cp15)
pub const TIMING_SKIP: &[&str] = &["ic_on", "dc_on", "icode", "idata", "ibuf", "mcode", "mdata", "mbuf"];
pub const GPU_SKIP: &[&str] = &[
    "vram",
    "engine_a",
    "engine_b",
    "gpu3d",
    "MMEM_REQ",
    "mmem_ctx",
    // HD 3D: the frontend's setting and its pictures (docs/nds/hd3d.md)
    "hd",
    "hd_top",
    "hd_bottom",
    "hd_sub",
    "hd_out",
    "hd_out2",
    "hd_a_gfx",
    "hd_a_line",
    "cap_hd",
    "cap_1x",
    "hd_vline",
    "hd_bline",
    "hd_clear_gfx",
    "hd_clear_line",
    "hd_paint",
    "hd_lp",
    "hd_lg",
    "hd_ld",
    "hd_rep_ok",
    "hd_rep",
    // host-GPU rendering's composite planes (docs/nds/gpu3d.md)
    "gpu_on",
    "gpu_plane",
    "gpu_plane2",
    "gpu_lines",
    "gpu_paint",
    "gpu_frames",
    "gpu_row_at",
    "gpu_row2_at",
    "gpu_handback",
    "gpu_cpu",
    "gpu_frame_cpu",
    "want_dots",
];
pub const VRAM_SKIP: &[&str] = &["pages", "fast", "wfast", "zero", "vramstat", "tex_gen", "vgen", "remap_gen", "pbase"];
pub const ENGINE_SKIP: &[&str] = &[
    "vram",
    "palette",
    "oam",
    "line3d",
    "line",
    "gfx",
    "lsb",
    "lsb_on",
    "bgpix",
    "objpix",
    "objprio",
    "objattr",
    "winmask",
    "line_semi",
    "line_objwin",
    "obj_prios",
    "lc_on",
    "mem_gen",
    "lgen",
    "touch",
    "lc_valid",
    "lc_key",
    "lc_touch",
    "lc_vsum",
    "lc_line",
    "lc_3d",
    "lc_reused",
    "hd_on",
    "gp_valid",
    "gp_key",
    "gp_vsum",
    "gp_reused",
    "gp_on",
];
pub const GPU3D_SKIP: &[&str] = &[
    "geo",
    "ren",
    "vram",
    "irq",
    "sched",
    "reuse_on",
    "reuse_ok",
    "reused",
    "last_gen",
    "last_disp3dcnt",
    "last_param",
    "last_regs",
    "last_polys",
    "last_verts",
    "last_is_cur",
    // HD rendering: the frontend's display setting and its pictures (docs/nds/hd3d.md)
    "hd_scale",
    "hpos",
    "hd_verts",
    "hd2",
    "hd3",
    "hd4",
    "hd_frame",
    "last_hpos",
    // host-GPU rendering's export (docs/nds/gpu3d.md)
    "gpu_on",
    "gpu_scene",
    "gpu_gen",
    "gpu_tex",
    "gpu_pal",
    "gpu_tex_ver",
    "gpu_tex_gen",
    "gpu_late",
    "gpu_late_line",
    "gpu_late_frame",
    "gpu_frame",
    "gpu_last",
    "gpu_skip",
    "px_need",
    "px_ok",
    "cost_fits",
    "gpu_idle",
    "gpu_owed",
    "raster", // The Rust rasteriser's threads; no Nim field
];
pub const GEO_SKIP: &[&str] = &["hd_on", "hpos"]; // HD rendering's vertex positions (docs/nds/hd3d.md)
pub const RENDER_SKIP: &[&str] =
    &["px", "tex_pages", "pal_pages", "zero_page", "mixed", "order", "tc_gen", "tc_pool", "tc_used", "tc_index"];
pub const TIMERS_SKIP: &[&str] = &["sched", "irq"];
pub const DMA_SKIP: &[&str] = &["irq"];
pub const IPC_SKIP: &[&str] = &["arm9", "arm7"];
pub const IPC_END_SKIP: &[&str] = &["irq"];
pub const DIVSQRT_SKIP: &[&str] = &["sched"];
pub const SPI_SKIP: &[&str] = &["firmware", "irq", "input", "sched", "mic"]; // firmware supplied on load
pub const MIC_SKIP: &[&str] = &["sched"];
pub const CART_SKIP: &[&str] =
    &["rom", "irq9", "irq7", "sched", "backup", "spilog", "cartlog", "key1_table", "key1", "secure"];
pub const BACKUP_SKIP: &[&str] = &["dirty"]; // frontend bookkeeping; set after a load
pub const SPU_SKIP: &[&str] = &["samples"]; // host output queue, emptied on load
pub const RTC_SKIP: &[&str] = &["sched", "irq", "fixed"];
pub const WIFI_SKIP: &[&str] =
    &["sched", "irq", "masks", "air", "station", "air_offset", "firmware", "log_last", "log_repeat"];
pub const SLOT2_SKIP: &[&str] = &["rom", "dirty"];
pub const NO_SKIP: &[&str] = &[];
// Fields added to the payload since states were first kept, oldest first,
// with their type as the layout names it. Only a plain field whose boot value
// is right at any moment belongs here: an older state loads with it left at
// the loading machine's value (docs/nds/savestate.md "Compatibility").
pub const ADDED_FIELDS: &[(&str, &str)] = &[
    ("wifiwaitcnt", "uint16"), // ARM7 WIFIWAITCNT (bus7.nim): boot leaves 0030h, as games keep it
];

/// Seqs whose length varies at run time, with the longest a machine makes;
/// every other seq must match the loading machine's length (-1).
pub fn var_seq_max(name: &str) -> isize {
    match name {
        "events" => 64,                               // NdsScheduler: one per kind
        "buf" => 1 << 20,                             // Cart: one ROMCTRL block; Mic: its queue
        "data" => 16 * 1024 * 1024,                   // Backup: the save chip
        "detect" => 64,                               // Backup: bytes held in bkAuto
        "save" => 1 << 20,                            // Slot2: the GBA cart's save chip
        "rx" => 256,                                  // Wifi: frames being received
        "bytes" => 1 << 16,                           // AirFrame: one frame
        "polys" => geometry::MAX_POLYS as isize,      // Polygon RAM (either side)
        "verts" => geometry::MAX_POLYS as isize * 10, // clipped polygons: up to 10 each
        "fifo" => 1 << 20,                            // GX FIFO: unbounded behind a swap
        "q" => 16,                                    // IPC FIFOs
        _ => -1,
    }
}

// ---------------------------------------------------------------------------
// The field rules' element types

/// A fixed-width number: copied as its little-endian bytes (Nim `is_block`).
pub trait Num: Copy + Default {
    /// The Nim type name (the layout's).
    const NIM: &'static str;
    const SIZE: usize;
    fn write_le(self, out: &mut [u8]);
    fn read_le(b: &[u8]) -> Self;
    fn append_slice(xs: &[Self], out: &mut Vec<u8>) {
        let mut b = [0u8; 8];
        for &x in xs {
            x.write_le(&mut b[..Self::SIZE]);
            out.extend_from_slice(&b[..Self::SIZE]);
        }
    }
    fn write_slice(xs: &[Self], out: &mut [u8]) {
        for (x, c) in xs.iter().zip(out.chunks_exact_mut(Self::SIZE)) {
            x.write_le(c);
        }
    }
    fn read_slice(xs: &mut [Self], src: &[u8]) {
        for (x, c) in xs.iter_mut().zip(src.chunks_exact(Self::SIZE)) {
            *x = Self::read_le(c);
        }
    }
}

macro_rules! num_impl {
    ($($t:ty => $nim:expr),* $(,)?) => {$(
        impl Num for $t {
            const NIM: &'static str = $nim;
            const SIZE: usize = core::mem::size_of::<$t>();
            #[inline]
            fn write_le(self, out: &mut [u8]) {
                out.copy_from_slice(&self.to_le_bytes());
            }
            #[inline]
            fn read_le(b: &[u8]) -> Self {
                <$t>::from_le_bytes(b.try_into().unwrap())
            }
        }
    )*};
}
num_impl!(u16 => "uint16", u32 => "uint32", u64 => "uint64", i8 => "int8", i16 => "int16", i32 => "int32",
          i64 => "int64");

impl Num for u8 {
    const NIM: &'static str = "uint8";
    const SIZE: usize = 1;
    #[inline]
    fn write_le(self, out: &mut [u8]) {
        out[0] = self;
    }
    #[inline]
    fn read_le(b: &[u8]) -> Self {
        b[0]
    }
    fn append_slice(xs: &[Self], out: &mut Vec<u8>) {
        out.extend_from_slice(xs);
    }
    fn write_slice(xs: &[Self], out: &mut [u8]) {
        out.copy_from_slice(xs);
    }
    fn read_slice(xs: &mut [Self], src: &[u8]) {
        xs.copy_from_slice(src);
    }
}

/// A field stored as a Nim `int` (8 bytes): `isize`, or `usize` for one that
/// is never negative.
pub trait NimInt: Copy {
    fn to_i64(self) -> i64;
    fn from_i64(v: i64) -> Option<Self>;
}

impl NimInt for isize {
    #[inline]
    fn to_i64(self) -> i64 {
        self as i64
    }
    #[inline]
    fn from_i64(v: i64) -> Option<Self> {
        isize::try_from(v).ok()
    }
}

impl NimInt for usize {
    #[inline]
    fn to_i64(self) -> i64 {
        self as i64
    }
    #[inline]
    /// What `isize` accepts, the same bits (a negative one is refused by the
    /// field's check, as it was).
    fn from_i64(v: i64) -> Option<Self> {
        isize::try_from(v).ok().map(|x| x as usize)
    }
}

/// A Nim enum field (an int32 of its ordinal) or set element type.
pub trait StEnum: Copy + core::fmt::Debug + 'static {
    const NIM: &'static str;
    fn all() -> &'static [Self];
    fn ordinal(self) -> isize;
}

macro_rules! st_enum {
    ($($t:ident),* $(,)?) => {$(
        impl StEnum for $t {
            const NIM: &'static str = stringify!($t);
            fn all() -> &'static [Self] {
                $t::ALL
            }
            fn ordinal(self) -> isize {
                self.ord()
            }
        }
    )*};
}
st_enum!(
    NdsEvent,
    NdsButton,
    FlashState,
    StorageType,
    FlashStateFlag,
    RtcState,
    TxStage,
    FrameKind,
    BackupKind,
    BackupPhase,
    IrPhase,
    EngineId,
    CardMode,
);

fn enum_low<E: StEnum>() -> isize {
    E::all().iter().map(|e| e.ordinal()).min().unwrap()
}

fn enum_high<E: StEnum>() -> isize {
    E::all().iter().map(|e| e.ordinal()).max().unwrap()
}

/// The members with their ordinals: the stored int32 means nothing once a
/// member moves, so the layout hash covers them.
pub fn enum_names<E: StEnum>() -> String {
    let mut result = String::from(" {");
    for i in enum_low::<E>()..=enum_high::<E>() {
        // Nim skips the holes of a HoleyEnum; the same here.
        let Some(e) = E::all().iter().find(|e| e.ordinal() == i) else { continue };
        if result.len() > 2 {
            result.push_str(", ");
        }
        result.push_str(&format!("{:?}={}", e, i));
    }
    result.push('}');
    result
}

/// Nim's `sizeof(set[E])` for an enum starting at 0.
fn set_bytes<E: StEnum>() -> usize {
    let n = (enum_high::<E>() + 1) as usize;
    if n <= 8 {
        1
    } else if n <= 16 {
        2
    } else if n <= 32 {
        4
    } else {
        8
    }
}

// ---------------------------------------------------------------------------
// The three walkers: Saver writes, Loader reads back into a machine, Layout
// describes (its hash guards the format).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IoMode {
    Saver,
    Loader,
    Layout,
}

pub type Res = Result<(), StateError>;
/// One object's walker.
pub type WalkFn<E> = fn(&mut Io, &mut E) -> Res;

/// Nim's `Saver`, `Loader` and `Layout` objects in one (by `mode`).
pub struct Io<'a> {
    pub mode: IoMode,
    // Saver
    pub buf: Vec<u8>,
    pub pos: usize,
    /// test only: write an older layout (state_payload_older); Loader:
    /// ADDED_FIELDS the state's older layout lacks
    pub missing: Vec<String>,
    /// each run-time-length seq padded to its room
    pub aligned: bool,
    /// Nim's `ptr` to NDS.state_rooms; taken out of the machine for
    /// the walk and put back.
    pub rooms: Vec<(String, isize)>,
    /// the 3D frame buffers are redrawn before they are read
    pub dead3d: bool,
    /// record blocks this long or longer (0: none; state_blocks)
    pub min_block: isize,
    pub blocks: Vec<(String, isize, isize)>,
    /// elem_bytes walks Nim's zero element, whose refs are nil:
    /// RxSlot.f (an `Arc` here) is written as absent.
    pub zero_elem: bool,
    // Loader
    pub data: &'a [u8],
    // Layout
    pub text: String,
    pub depth: isize,
}

fn truncated() -> StateError {
    state_error_kind("truncated DS state data", StateRejectKind::Truncated)
}

impl<'a> Io<'a> {
    fn new(mode: IoMode, data: &'a [u8], buf: Vec<u8>) -> Io<'a> {
        Io {
            mode,
            buf,
            pos: 0,
            missing: Vec::new(),
            aligned: false,
            rooms: Vec::new(),
            dead3d: false,
            min_block: 0,
            blocks: Vec::new(),
            zero_elem: false,
            data,
            text: String::new(),
            depth: 0,
        }
    }

    /// Nim `Saver(buf: newString(len))`: `len` zero bytes, written from 0.
    pub fn saver(len: usize) -> Io<'static> {
        Io::new(IoMode::Saver, &[], vec![0u8; len])
    }

    /// The payload's Saver: an empty buffer with room for `cap` bytes.
    /// Not zeroed: every byte below `pos` is written, and clearing 8 MB first
    /// was a quarter of a payload's instructions.
    pub fn saver_cap(cap: usize) -> Io<'static> {
        Io::new(IoMode::Saver, &[], Vec::with_capacity(cap))
    }

    pub fn loader(data: &'a [u8]) -> Io<'a> {
        Io::new(IoMode::Loader, data, Vec::new())
    }

    pub fn layout() -> Io<'static> {
        Io::new(IoMode::Layout, &[], Vec::new())
    }

    #[inline]
    fn saving(&self) -> bool {
        self.mode == IoMode::Saver
    }

    #[inline]
    fn loading(&self) -> bool {
        self.mode == IoMode::Loader
    }

    #[inline]
    fn describing(&self) -> bool {
        self.mode == IoMode::Layout
    }

    /// Nim `walk`'s `fname notin s.missing` (Saver and Loader only).
    #[inline]
    fn skip(&self, name: &str) -> bool {
        self.mode != IoMode::Layout && !self.missing.is_empty() && self.missing.iter().any(|m| m == name)
    }

    fn put(&mut self, b: &[u8]) {
        if b.is_empty() {
            return;
        }
        let end = self.pos + b.len();
        if self.pos == self.buf.len() {
            self.buf.extend_from_slice(b);
        } else {
            if end > self.buf.len() {
                self.buf.resize(end, 0);
            }
            self.buf[self.pos..end].copy_from_slice(b);
        }
        self.pos = end;
    }

    fn put_zeros(&mut self, n: usize) {
        let end = self.pos + n;
        if end > self.buf.len() {
            self.buf.resize(end, 0);
        }
        self.buf[self.pos..end].fill(0);
        self.pos = end;
    }

    fn put_nums<T: Num>(&mut self, xs: &[T]) {
        if xs.is_empty() {
            return;
        }
        if self.pos == self.buf.len() {
            T::append_slice(xs, &mut self.buf);
            self.pos = self.buf.len();
        } else {
            let end = self.pos + xs.len() * T::SIZE;
            if end > self.buf.len() {
                self.buf.resize(end, 0);
            }
            T::write_slice(xs, &mut self.buf[self.pos..end]);
            self.pos = end;
        }
    }

    fn put_u32(&mut self, v: u32) {
        self.put(&v.to_le_bytes());
    }

    fn note_block(&mut self, name: &str, at: usize, n: usize) {
        if self.min_block > 0 && n as isize >= self.min_block {
            self.blocks.push((name.to_string(), at as isize, (at + n) as isize));
        }
    }

    fn get(&mut self, n: usize) -> Result<&'a [u8], StateError> {
        if n == 0 {
            return Ok(&[]);
        }
        if self.data.len() - self.pos < n {
            return Err(truncated());
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn get_u32(&mut self) -> Result<u32, StateError> {
        Ok(u32::read_le(self.get(4)?))
    }

    fn note(&mut self, name: &str, kind: &str) {
        for _ in 0..self.depth {
            self.text.push_str("  ");
        }
        self.text.push_str(name);
        self.text.push_str(": ");
        self.text.push_str(kind);
        self.text.push('\n');
    }

    // ---- leaves

    pub fn b(&mut self, name: &str, x: &mut bool) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        match self.mode {
            IoMode::Layout => self.note(name, "bool"),
            IoMode::Saver => {
                let at = self.pos;
                self.put(&[*x as u8]);
                self.note_block(name, at, self.pos - at);
            }
            IoMode::Loader => *x = self.get(1)?[0] != 0,
        }
        Ok(())
    }

    pub fn num<T: Num>(&mut self, name: &str, x: &mut T) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        match self.mode {
            IoMode::Layout => self.note(name, T::NIM),
            IoMode::Saver => {
                let at = self.pos;
                let mut b = [0u8; 8];
                x.write_le(&mut b[..T::SIZE]);
                self.put(&b[..T::SIZE]);
                self.note_block(name, at, self.pos - at);
            }
            IoMode::Loader => *x = T::read_le(self.get(T::SIZE)?),
        }
        Ok(())
    }

    /// Nim `int`: 8 bytes (states move between 64-bit and 32-bit builds).
    pub fn int<T: NimInt>(&mut self, name: &str, x: &mut T) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        match self.mode {
            IoMode::Layout => self.note(name, "int"),
            IoMode::Saver => {
                let at = self.pos;
                self.put(&x.to_i64().to_le_bytes());
                self.note_block(name, at, self.pos - at);
            }
            IoMode::Loader => {
                let v = i64::read_le(self.get(8)?);
                match T::from_i64(v) {
                    Some(t) => *x = t,
                    None => {
                        return Err(state_error(&format!("DS state field '{name}' does not fit this build's int")));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn en<E: StEnum>(&mut self, name: &str, x: &mut E) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        match self.mode {
            IoMode::Layout => {
                let kind = format!("{}{}", E::NIM, enum_names::<E>());
                self.note(name, &kind);
            }
            IoMode::Saver => {
                let at = self.pos;
                self.put(&(x.ordinal() as i32).to_le_bytes());
                self.note_block(name, at, self.pos - at);
            }
            IoMode::Loader => {
                let v = i32::read_le(self.get(4)?);
                check_range(v as isize, enum_low::<E>(), enum_high::<E>(), name)?;
                match E::all().iter().find(|e| e.ordinal() == v as isize) {
                    Some(e) => *x = *e,
                    None => return Err(state_error(&format!("DS state field '{name}' names no member"))),
                }
            }
        }
        Ok(())
    }

    /// Nim `set[E]` (here a bit mask, bit = ordinal): its `sizeof` bytes.
    pub fn set<E: StEnum>(&mut self, name: &str, x: &mut u32) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        let nb = set_bytes::<E>();
        match self.mode {
            IoMode::Layout => {
                let kind = format!("set[{}]{}", E::NIM, enum_names::<E>());
                self.note(name, &kind);
            }
            IoMode::Saver => {
                let at = self.pos;
                let b = (*x as u64).to_le_bytes();
                self.put(&b[..nb]);
                self.note_block(name, at, self.pos - at);
            }
            IoMode::Loader => {
                let b = self.get(nb)?;
                let mut v = 0u64;
                for (i, &c) in b.iter().enumerate() {
                    v |= (c as u64) << (8 * i);
                }
                // no bit past the last element (the reader of a set iterates them all)
                let mut clean = 0u64;
                for e in E::all() {
                    clean |= 1u64 << e.ordinal();
                }
                if (v & !clean) != 0 {
                    return Err(state_error(&format!("DS state field '{name}' has undefined bits set")));
                }
                *x = v as u32;
            }
        }
        Ok(())
    }

    // ---- arrays

    /// A numeric array's bytes (Saver/Loader).
    fn arr_body<T: Num>(&mut self, name: &str, x: &mut [T]) -> Res {
        let size = x.len() * T::SIZE;
        if self.saving() {
            self.note_block(name, self.pos, size);
            if ["color", "frame", "line_cost"].contains(&name) {
                // the renderer's frame and line costs and the 3D frame handed to
                // the display: zeros when the next frame redraws them before any
                // read (dead_3d_frame), which is every V-blank
                if self.dead3d {
                    self.put_zeros(size);
                } else {
                    self.put_nums(x);
                }
            } else {
                self.put_nums(x);
            }
        } else {
            let src = self.get(size)?;
            T::read_slice(x, src);
        }
        Ok(())
    }

    /// A numeric array whose Nim type is `array[0..N-1, T]`.
    pub fn arr<T: Num>(&mut self, name: &str, x: &mut [T]) -> Res {
        let kind = format!("array[0..{}, {}]", x.len() as isize - 1, T::NIM);
        self.arr_named(name, &kind, x)
    }

    /// A numeric array with its Nim type spelled out (`array[VramBank,
    /// uint8]`, `Mat`).
    pub fn arr_named<T: Num>(&mut self, name: &str, kind: &str, x: &mut [T]) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        if self.describing() {
            self.note(name, kind);
            self.depth += 1;
            self.note("[]", T::NIM);
            self.depth -= 1;
            return Ok(());
        }
        self.arr_body(name, x)
    }

    /// An array of bools: element by element.
    pub fn arr_b(&mut self, name: &str, x: &mut [bool]) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        if self.describing() {
            let kind = format!("array[0..{}, bool]", x.len() as isize - 1);
            self.note(name, &kind);
            self.depth += 1;
            self.note("[]", "bool");
            self.depth -= 1;
            return Ok(());
        }
        for e in x.iter_mut() {
            self.b(name, e)?;
        }
        Ok(())
    }

    /// An array of numeric arrays (`inner` names the element type when it
    /// is an alias: `Mat`).
    pub fn arr2<T: Num, const M: usize>(&mut self, name: &str, x: &mut [[T; M]], inner: Option<&str>) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        if self.describing() {
            let inner_kind = match inner {
                Some(k) => k.to_string(),
                None => format!("array[0..{}, {}]", M as isize - 1, T::NIM),
            };
            let kind = format!("array[0..{}, {}]", x.len() as isize - 1, inner_kind);
            self.note(name, &kind);
            self.depth += 1;
            self.note("[]", &inner_kind);
            self.depth += 1;
            self.note("[]", T::NIM);
            self.depth -= 2;
            return Ok(());
        }
        for e in x.iter_mut() {
            self.arr_body(name, &mut e[..])?;
        }
        Ok(())
    }

    /// An array of objects.
    pub fn arr_obj<E: Default>(&mut self, name: &str, elem: &str, x: &mut [E], f: WalkFn<E>) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        if self.describing() {
            let kind = format!("array[0..{}, {}]", x.len() as isize - 1, elem);
            self.note(name, &kind);
            self.depth += 1;
            self.note("[]", elem);
            self.depth += 1;
            f(self, &mut E::default())?;
            self.depth -= 2;
            return Ok(());
        }
        for e in x.iter_mut() {
            f(self, e)?;
        }
        Ok(())
    }

    /// A nested object.
    pub fn obj<E>(&mut self, name: &str, kind: &str, x: &mut E, f: WalkFn<E>) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        if self.describing() {
            self.note(name, kind);
            self.depth += 1;
            f(self, x)?;
            self.depth -= 1;
            return Ok(());
        }
        f(self, x)
    }

    // ---- seqs and Deques

    /// A seq's or Deque's count: written, or read and checked.
    fn io_seq_len(&mut self, cur: usize, name: &str) -> Result<usize, StateError> {
        if self.saving() {
            self.put_u32(cur as u32);
            Ok(cur)
        } else {
            let n = self.get_u32()?;
            let maxlen = var_seq_max(name);
            if maxlen < 0 {
                if n as usize != cur {
                    return Err(state_error(&format!(
                        "DS state field '{name}' has length {n}, this machine's is {cur}"
                    )));
                }
            } else {
                check_range(n as isize, 0, maxlen, name)?;
            }
            Ok(n as usize)
        }
    }

    /// After a run-time-length seq's elements in an aligned payload: its
    /// room and the zeros up to it.
    fn io_room(&mut self, n: usize, size: usize, name: &str) -> Res {
        let maxlen = var_seq_max(name);
        if self.saving() {
            let room = room_for(&mut self.rooms, name, n as isize, maxlen, size as isize) as u32;
            self.put_u32(room);
            let pad = (room as isize - n as isize) * size as isize;
            if pad > 0 {
                self.put_zeros(pad as usize);
            }
        } else {
            let room = self.get_u32()?;
            check_range(room as isize, n as isize, maxlen, &format!("{name} room"))?;
            let pad = (room as isize - n as isize) * size as isize;
            if (self.data.len() - self.pos) as isize - pad < 0 {
                return Err(truncated());
            }
            self.pos += pad as usize;
        }
        Ok(())
    }

    /// A seq of numbers.
    pub fn seq<T: Num>(&mut self, name: &str, x: &mut Vec<T>) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        if self.describing() {
            let kind = format!("seq[{}]", T::NIM);
            self.note(name, &kind);
            self.depth += 1;
            self.note("[]", T::NIM);
            self.depth -= 1;
            return Ok(());
        }
        let n = self.io_seq_len(x.len(), name)?;
        if self.loading() {
            x.resize(n, T::default());
        }
        self.seq_body(name, x)
    }

    /// A seq whose length is its type's (`Ram<N>`): `seq`'s bytes; a state
    /// of another length is refused.
    pub fn seq_fixed<T: Num>(&mut self, name: &str, x: &mut [T]) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        if self.describing() {
            let kind = format!("seq[{}]", T::NIM);
            self.note(name, &kind);
            self.depth += 1;
            self.note("[]", T::NIM);
            self.depth -= 1;
            return Ok(());
        }
        debug_assert!(var_seq_max(name) < 0);
        self.io_seq_len(x.len(), name)?;
        self.seq_body(name, x)
    }

    fn seq_body<T: Num>(&mut self, name: &str, x: &mut [T]) -> Res {
        let n = x.len();
        if n > 0 {
            if self.saving() {
                self.note_block(name, self.pos, n * T::SIZE);
                self.put_nums(&x[..n]);
            } else {
                let src = self.get(n * T::SIZE)?;
                T::read_slice(&mut x[..n], src);
            }
        }
        if var_seq_max(name) >= 0 && self.aligned {
            self.io_room(n, T::SIZE, name)?;
        }
        Ok(())
    }

    /// A seq of objects.
    pub fn seq_obj<E: Default>(&mut self, name: &str, elem: &str, x: &mut Vec<E>, f: WalkFn<E>) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        if self.describing() {
            let kind = format!("seq[{elem}]");
            self.note(name, &kind);
            self.depth += 1;
            self.note("[]", elem);
            self.depth += 1;
            f(self, &mut E::default())?;
            self.depth -= 2;
            return Ok(());
        }
        let n = self.io_seq_len(x.len(), name)?;
        if self.loading() {
            x.resize_with(n, E::default);
        }
        if var_seq_max(name) >= 0 && self.aligned {
            return self.io_planes(x, n, name, f);
        }
        for e in &mut x[..n] {
            f(self, e)?;
        }
        Ok(())
    }

    /// A run-time-length seq of objects in an aligned payload (the 3D
    /// lists): its room, then the elements padded to the room as byte
    /// planes -- byte 0 of every element, then byte 1, ...
    fn io_planes<E: Default>(&mut self, x: &mut [E], n: usize, name: &str, f: WalkFn<E>) -> Res {
        let maxlen = var_seq_max(name);
        let size = elem_bytes(f);
        if self.saving() {
            let room = room_for(&mut self.rooms, name, n as isize, maxlen, size as isize) as usize;
            self.put_u32(room as u32);
            let mut t = Io::saver((n * size).max(1));
            for e in &mut x[..n] {
                f(&mut t, e)?;
            }
            let total = room * size;
            let at = self.pos;
            if at + total > self.buf.len() {
                self.buf.resize(at + total, 0);
            }
            let dst = &mut self.buf[at..at + total];
            for i in 0..n {
                // past n both sides are zeros
                let row = i * size;
                for k in 0..size {
                    dst[k * room + i] = t.buf[row + k];
                }
            }
            if room > n {
                for k in 0..size {
                    dst[k * room + n..k * room + room].fill(0);
                }
            }
            self.pos += total;
        } else {
            let r32 = self.get_u32()?;
            check_range(r32 as isize, n as isize, maxlen, &format!("{name} room"))?;
            let room = r32 as usize;
            let total = room * size;
            if self.data.len() - self.pos < total {
                return Err(truncated());
            }
            let mut rows = vec![0u8; (n * size).max(1)];
            let src = &self.data[self.pos..];
            for i in 0..n {
                let row = i * size;
                for k in 0..size {
                    rows[row + k] = src[k * room + i];
                }
            }
            self.pos += total;
            let mut t = Io::loader(&rows[..n * size]);
            t.missing = self.missing.clone();
            for e in &mut x[..n] {
                f(&mut t, e)?;
            }
        }
        Ok(())
    }

    /// The IPC FIFOs' `array[0..1, Deque[uint32]]` elements (Saver/Loader):
    /// a count, then element by element.
    fn deque_num<T: Num>(&mut self, name: &str, x: &mut VecDeque<T>) -> Res {
        if self.saving() {
            let _ = self.io_seq_len(x.len(), name)?;
            for mut v in x.iter().copied() {
                self.num(name, &mut v)?;
            }
            if var_seq_max(name) >= 0 && self.aligned {
                self.io_room(x.len(), T::SIZE, name)?;
            }
        } else {
            let n = self.io_seq_len(x.len(), name)?;
            x.clear();
            for _ in 0..n {
                let mut v = T::default();
                self.num(name, &mut v)?;
                x.push_back(v);
            }
            if var_seq_max(name) >= 0 && self.aligned {
                self.io_room(n, T::SIZE, name)?;
            }
        }
        Ok(())
    }

    /// A Deque of objects (`kind` is its Nim type as `$T` spells it).
    pub fn deque_obj<E: Default>(
        &mut self,
        name: &str,
        kind: &str,
        elem: &str,
        x: &mut VecDeque<E>,
        f: WalkFn<E>,
    ) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        match self.mode {
            IoMode::Layout => {
                self.note(name, kind);
                self.depth += 1;
                self.note("[]", elem);
                self.depth += 1;
                f(self, &mut E::default())?;
                self.depth -= 2;
            }
            IoMode::Saver => {
                let _ = self.io_seq_len(x.len(), name)?;
                for e in x.iter_mut() {
                    f(self, e)?;
                }
                if var_seq_max(name) >= 0 && self.aligned {
                    let size = elem_bytes(f);
                    self.io_room(x.len(), size, name)?;
                }
            }
            IoMode::Loader => {
                let n = self.io_seq_len(x.len(), name)?;
                x.clear();
                for _ in 0..n {
                    let mut v = E::default();
                    f(self, &mut v)?;
                    x.push_back(v);
                }
                if var_seq_max(name) >= 0 && self.aligned {
                    let size = elem_bytes(f);
                    self.io_room(n, size, name)?;
                }
            }
        }
        Ok(())
    }

    // ---- AirFrame

    /// A frame in flight, owned by this machine's transmitter or receiver:
    /// saved by value (present flag, then its fields).
    pub fn frame(&mut self, name: &str, x: &mut Option<Arc<AirFrame>>) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        match self.mode {
            IoMode::Layout => {
                self.note(name, "AirFrame");
                self.depth += 1;
                walk_air_frame(self, &mut AirFrame::default())?;
                self.depth -= 1;
            }
            IoMode::Saver => {
                let mut present = x.is_some();
                self.b(name, &mut present)?;
                if present {
                    // The Arc is shared and immutable: walk a copy.
                    let mut f = (**x.as_ref().unwrap()).clone();
                    walk_air_frame(self, &mut f)?;
                }
            }
            IoMode::Loader => {
                let mut present = false;
                self.b(name, &mut present)?;
                if present {
                    let mut f = AirFrame::default();
                    walk_air_frame(self, &mut f)?;
                    *x = Some(Arc::new(f));
                } else {
                    *x = None;
                }
            }
        }
        Ok(())
    }

    /// `RxSlot.f`: as `frame`. Here never nil (`Arc<AirFrame>`); Nim's
    /// zero element's nil is `zero_elem`, and a state's absent frame loads
    /// as an empty one.
    pub fn rx_frame(&mut self, name: &str, x: &mut Arc<AirFrame>) -> Res {
        if self.skip(name) {
            return Ok(());
        }
        match self.mode {
            IoMode::Layout => {
                self.note(name, "AirFrame");
                self.depth += 1;
                walk_air_frame(self, &mut AirFrame::default())?;
                self.depth -= 1;
            }
            IoMode::Saver => {
                let mut present = !self.zero_elem;
                self.b(name, &mut present)?;
                if present {
                    let mut f = (**x).clone();
                    walk_air_frame(self, &mut f)?;
                }
            }
            IoMode::Loader => {
                let mut present = false;
                self.b(name, &mut present)?;
                let mut f = AirFrame::default();
                if present {
                    walk_air_frame(self, &mut f)?;
                }
                *x = Arc::new(f);
            }
        }
        Ok(())
    }

    // ---- sections

    /// A marker byte between sections: a desynchronised read stops at the
    /// next one instead of loading garbage further on.
    pub fn section(&mut self, tag: u8, title: &str) -> Res {
        match self.mode {
            IoMode::Saver => {
                if self.min_block > 0 {
                    self.blocks.push((format!("[{title}]"), self.pos as isize, self.pos as isize));
                }
                self.put(&[tag]);
            }
            IoMode::Loader => {
                let t = self.get(1)?[0];
                if t != tag {
                    return Err(state_error(&format!("DS state section {title} marker mismatch")));
                }
            }
            IoMode::Layout => {
                self.depth = 0;
                self.text.push_str(&format!("[{tag} {title}]\n"));
            }
        }
        Ok(())
    }

    pub fn obj_section<E>(&mut self, tag: u8, title: &str, x: &mut E, f: WalkFn<E>) -> Res {
        self.section(tag, title)?;
        if self.describing() {
            self.depth += 1;
        }
        f(self, x)?;
        if self.describing() {
            self.depth -= 1;
        }
        Ok(())
    }
}

// Aligned payloads (`state_payload(aligned = true)`: the rewind ring's, in
// memory only): docs/nds/savestate.md "Rewind's aligned payloads" explains the
// rooms. ROOM_PAD_MAX: a seq that once ran long (a GX FIFO piled up behind a
// swap) does not pad every payload after it.

pub const ROOM_STEP: isize = 64;
pub const ROOM_PAD_MAX: isize = 1 << 20;

pub fn room_for(rooms: &mut Vec<(String, isize)>, name: &str, n: isize, maxlen: isize, size: isize) -> isize {
    let want = maxlen.min((n + ROOM_STEP - 1) / ROOM_STEP * ROOM_STEP);
    let room = match rooms.iter_mut().find(|r| r.0 == name) {
        Some(r) => {
            r.1 = r.1.max(want);
            r.1
        }
        None => {
            rooms.push((name.to_string(), want));
            want
        }
    };
    // Nim clamp(room, lo, hi)
    let lo = n;
    let hi = want.max(n + ROOM_PAD_MAX / size.max(1));
    if room < lo {
        lo
    } else if room > hi {
        hi
    } else {
        room
    }
}

/// Bytes one element of E takes (every seq element type here has a fixed
/// size: numbers and objects of numbers), as Nim's zero element walks.
/// Nim caches it per type in a `{.global.}`; it is a pure function
/// of the type, recomputed here.
pub fn elem_bytes<E: Default>(f: WalkFn<E>) -> usize {
    let mut t = Io::saver(64);
    t.zero_elem = true;
    let mut one = E::default();
    let _ = f(&mut t, &mut one);
    t.pos
}

// ---------------------------------------------------------------------------
// The walkers, one per object, fields in declaration order.

pub fn walk_cp15(s: &mut Io, x: &mut Cp15) -> Res {
    s.num("control", &mut x.control)?;
    s.num("dtcm_reg", &mut x.dtcm_reg)?;
    s.num("itcm_reg", &mut x.itcm_reg)?;
    s.num("dtcm_base", &mut x.dtcm_base)?;
    s.num("dtcm_size", &mut x.dtcm_size)?;
    s.num("itcm_size", &mut x.itcm_size)?;
    s.b("dtcm_enabled", &mut x.dtcm_enabled)?;
    s.b("itcm_enabled", &mut x.itcm_enabled)?;
    s.b("dtcm_load_mode", &mut x.dtcm_load_mode)?;
    s.b("itcm_load_mode", &mut x.itcm_load_mode)?;
    s.arr("prot_regions", &mut x.prot_regions)?;
    s.num("dcache_cfg", &mut x.dcache_cfg)?;
    s.num("icache_cfg", &mut x.icache_cfg)?;
    s.num("wbuf_cfg", &mut x.wbuf_cfg)?;
    s.num("data_perm", &mut x.data_perm)?;
    s.num("code_perm", &mut x.code_perm)?;
    s.num("dcache_lock", &mut x.dcache_lock)?;
    s.num("icache_lock", &mut x.icache_lock)?;
    s.num("trace_pid", &mut x.trace_pid)?;
    s.b("halt_request", &mut x.halt_request)
}

pub fn walk_slot_timing(s: &mut Io, x: &mut SlotTiming) -> Res {
    s.num("rom_n", &mut x.rom_n)?;
    s.num("rom_s", &mut x.rom_s)?;
    s.num("ram", &mut x.ram)
}

/// The machine (NDS_SKIP).
pub fn walk_nds(s: &mut Io, n: &mut Nds) -> Res {
    s.obj("cp15", "Cp15", &mut n.cp15, walk_cp15)?;
    s.seq_fixed("main_ram", &mut n.main_ram[..])?;
    s.seq("shared_wram", &mut n.shared_wram)?;
    s.seq("arm7_wram", &mut n.arm7_wram)?;
    s.seq_fixed("itcm", &mut n.itcm[..])?;
    s.seq_fixed("dtcm", &mut n.dtcm[..])?;
    s.num("wramcnt", &mut n.wramcnt)?;
    s.num("exmemcnt", &mut n.exmemcnt)?;
    s.num("exmem7_lo", &mut n.exmem7_lo)?;
    s.obj("slot9_t", "SlotTiming", &mut n.slot9_t, walk_slot_timing)?;
    s.obj("slot7_t", "SlotTiming", &mut n.slot7_t, walk_slot_timing)?;
    s.int("vcount_write", &mut n.vcount_write)?;
    s.num("postflg9", &mut n.postflg9)?;
    s.num("postflg7", &mut n.postflg7)?;
    s.num("powcnt2", &mut n.powcnt2)?;
    s.num("wifiwaitcnt", &mut n.wifiwaitcnt)?;
    s.num("biosprot", &mut n.biosprot)?;
    s.arr("pu_ok", &mut n.pu_ok)?;
    s.num("wait9", &mut n.wait9)?;
    s.num("wait7", &mut n.wait7)?;
    s.num("last_fetch9", &mut n.last_fetch9)?;
    s.num("last_data9", &mut n.last_data9)?;
    s.num("last_pc9", &mut n.last_pc9)?;
    s.num("last_fetch7", &mut n.last_fetch7)?;
    s.num("last_data7", &mut n.last_data7)?;
    s.arr_b("mmem_armed", &mut n.mmem_armed)?;
    s.b("frame_done", &mut n.frame_done)?;
    s.b("sleeping", &mut n.sleeping)?;
    s.num("line_start", &mut n.line_start)?;
    s.int("unmapped_count", &mut n.unmapped_count)
}

/// ArmCpu (CPU_SKIP).
pub fn walk_arm_cpu(s: &mut Io, x: &mut ArmCpu) -> Res {
    s.arr("r", &mut x.r)?;
    s.num("cpsr", &mut x.cpsr)?;
    s.num("spsr", &mut x.spsr)?;
    s.arr2("bank_sp_lr", &mut x.bank_sp_lr, None)?;
    s.arr("fiq_r8_12", &mut x.fiq_r8_12)?;
    s.arr("usr_r8_12", &mut x.usr_r8_12)?;
    s.arr("spsr_bank", &mut x.spsr_bank)?;
    s.num("next_pc", &mut x.next_pc)?;
    s.num("cur_pc", &mut x.cur_pc)?;
    s.b("halted", &mut x.halted)?;
    s.num("cycles", &mut x.cycles)?;
    s.num("base_cycles", &mut x.base_cycles)?;
    s.num("vector_base", &mut x.vector_base)?;
    s.b("no_load_interwork", &mut x.no_load_interwork)?;
    s.num("instr_count", &mut x.instr_count)?;
    s.num("icycles", &mut x.icycles)?;
    s.int("exc_count", &mut x.exc_count)?;
    s.num("abort", &mut x.abort)?;
    s.b("bank_xfer", &mut x.bank_xfer)?;
    s.num("exc_pc", &mut x.exc_pc)
}

pub fn walk_tag_cache(s: &mut Io, x: &mut TagCache) -> Res {
    let sets = (x.set_mask as usize + 1).min(TAG_SETS);
    s.seq_fixed("tags", &mut x.tags[..sets * 4])?;
    s.seq_fixed("rr", &mut x.rr[..sets])?;
    s.num("set_mask", &mut x.set_mask)?;
    s.num("last", &mut x.last)?;
    s.int("victim", &mut x.victim)
}

pub fn walk_dc_line(s: &mut Io, x: &mut DcLine) -> Res {
    s.num("line1", &mut x.line1)?;
    s.num("tag1", &mut x.tag1)?;
    s.b("dirty", &mut x.dirty)?;
    s.b("shadowed", &mut x.shadowed)?;
    s.arr("ram", &mut x.ram)
}

pub fn walk_ic_line(s: &mut Io, x: &mut IcLine) -> Res {
    s.num("line1", &mut x.line1)?;
    s.b("kept", &mut x.kept)?;
    s.arr("code", &mut x.code)
}

/// MemTiming (TIMING_SKIP).
pub fn walk_mem_timing(s: &mut Io, x: &mut MemTiming) -> Res {
    s.obj("icache", "TagCache", &mut x.icache, walk_tag_cache)?;
    s.obj("dcache", "TagCache", &mut x.dcache, walk_tag_cache)?;
    s.arr_obj("dline", "DcLine", &mut x.dline, walk_dc_line)?;
    s.arr_obj("iline", "IcLine", &mut x.iline, walk_ic_line)?;
    s.seq_fixed("slot_of", &mut x.slot_of[..])?;
    s.int("shadows", &mut x.shadows)?;
    s.arr("page_apart", &mut x.page_apart)?;
    s.b("pu_on", &mut x.pu_on)?;
    s.arr("dperm", &mut x.dperm)?;
    s.arr("cperm", &mut x.cperm)?;
    s.arr("mdperm", &mut x.mdperm)?;
    s.arr("mcperm", &mut x.mcperm)
}

pub fn walk_disp_stat(s: &mut Io, x: &mut DispStat) -> Res {
    s.num("vcount_setting", &mut x.vcount_setting)?;
    s.b("vblank_irq", &mut x.vblank_irq)?;
    s.b("hblank_irq", &mut x.hblank_irq)?;
    s.b("vcount_irq", &mut x.vcount_irq)
}

/// Gpu (GPU_SKIP).
pub fn walk_gpu(s: &mut Io, x: &mut Gpu) -> Res {
    s.arr("palette", &mut x.palette)?;
    s.arr("oam", &mut x.oam)?;
    s.b("capturing", &mut x.capturing)?;
    s.int("mmem_need", &mut x.mmem_need)?;
    s.num("powcnt1", &mut x.powcnt1)?;
    s.int("vcount", &mut x.vcount)?;
    s.b("in_hblank", &mut x.in_hblank)?;
    s.b("in_vblank", &mut x.in_vblank)?;
    s.obj("stat9", "DispStat", &mut x.stat9, walk_disp_stat)?;
    s.obj("stat7", "DispStat", &mut x.stat7, walk_disp_stat)?;
    s.arr("top", &mut x.top)?;
    s.arr("bottom", &mut x.bottom)?;
    s.int("frame_count", &mut x.frame_count)
}

/// Vram (VRAM_SKIP).
pub fn walk_vram(s: &mut Io, x: &mut Vram) -> Res {
    s.seq("mem", &mut x.mem)?;
    s.arr_named("cnt", "array[VramBank, uint8]", &mut x.cnt)
}

/// The 3D renderer (RENDER_SKIP).
pub fn walk_renderer(s: &mut Io, x: &mut Renderer) -> Res {
    s.arr("color", &mut x.color)?;
    s.arr("regs", &mut x.regs)?;
    s.arr("line_cost", &mut x.line_cost)?;
    s.num("rdlines", &mut x.rdlines)?;
    s.b("underflow", &mut x.underflow)
}

pub fn walk_irq_ctl(s: &mut Io, x: &mut IrqCtl) -> Res {
    s.num("ime", &mut x.ime)?;
    s.num("ie", &mut x.ie)?;
    s.num("iff", &mut x.iff)
}

/// Timers (TIMERS_SKIP).
pub fn walk_timers(s: &mut Io, x: &mut Timers) -> Res {
    s.en("first_event", &mut x.first_event)?;
    s.arr("reload", &mut x.reload)?;
    s.arr("control", &mut x.control)?;
    s.arr("counter", &mut x.counter)?;
    s.arr("start_at", &mut x.start_at)
}

pub fn walk_dma_channel(s: &mut Io, x: &mut DmaChannel) -> Res {
    s.num("sad", &mut x.sad)?;
    s.num("dad", &mut x.dad)?;
    s.num("cnt", &mut x.cnt)?;
    s.num("cur_src", &mut x.cur_src)?;
    s.num("cur_dst", &mut x.cur_dst)?;
    s.num("cur_count", &mut x.cur_count)?;
    s.b("enabled", &mut x.enabled)
}

/// Dma (DMA_SKIP).
pub fn walk_dma(s: &mut Io, x: &mut Dma) -> Res {
    s.b("is9", &mut x.is9)?;
    s.arr_obj("ch", "DmaChannel", &mut x.ch, walk_dma_channel)?;
    s.arr("fill", &mut x.fill)?;
    s.b("dma_access", &mut x.dma_access)
}

/// IpcEnd (IPC_END_SKIP).
pub fn walk_ipc_end(s: &mut Io, x: &mut IpcEnd) -> Res {
    s.num("sync_out", &mut x.sync_out)?;
    s.b("sync_irq_enable", &mut x.sync_irq_enable)?;
    s.b("fifo_enable", &mut x.fifo_enable)?;
    s.b("send_empty_irq", &mut x.send_empty_irq)?;
    s.b("recv_irq", &mut x.recv_irq)?;
    s.b("error", &mut x.error)?;
    s.num("last_recv", &mut x.last_recv)
}

/// Ipc (IPC_SKIP): `q: array[0..1, Deque[uint32]]`.
pub fn walk_ipc(s: &mut Io, x: &mut Ipc) -> Res {
    if s.skip("q") {
        return Ok(());
    }
    if s.describing() {
        s.note("q", "array[0..1, Deque[system.uint32]]");
        s.depth += 1;
        s.note("[]", "Deque[system.uint32]");
        s.depth += 1;
        s.note("[]", "uint32");
        s.depth -= 2;
        return Ok(());
    }
    for q in x.q.iter_mut() {
        s.deque_num("q", q)?;
    }
    Ok(())
}

/// DivSqrt (DIVSQRT_SKIP).
pub fn walk_divsqrt(s: &mut Io, x: &mut DivSqrt) -> Res {
    s.num("divcnt", &mut x.divcnt)?;
    s.num("numer", &mut x.numer)?;
    s.num("denom", &mut x.denom)?;
    s.num("quot", &mut x.quot)?;
    s.num("rem", &mut x.rem)?;
    s.num("div_done", &mut x.div_done)?;
    s.num("sqrtcnt", &mut x.sqrtcnt)?;
    s.num("sqrt_param", &mut x.sqrt_param)?;
    s.num("sqrt_result", &mut x.sqrt_result)?;
    s.num("sqrt_done", &mut x.sqrt_done)
}

pub fn walk_input(s: &mut Io, x: &mut Input) -> Res {
    s.set::<NdsButton>("held", &mut x.held)?;
    s.num("keycnt9", &mut x.keycnt9)?;
    s.num("keycnt7", &mut x.keycnt7)?;
    s.b("touching", &mut x.touching)?;
    s.int("touch_x", &mut x.touch_x)?;
    s.int("touch_y", &mut x.touch_y)?;
    s.b("lid_closed", &mut x.lid_closed)?;
    s.b("penirq_enabled", &mut x.penirq_enabled)
}

/// Spi (SPI_SKIP).
pub fn walk_spi(s: &mut Io, x: &mut Spi) -> Res {
    s.num("cnt", &mut x.cnt)?;
    s.num("data_out", &mut x.data_out)?;
    s.b("firmware_dirty", &mut x.firmware_dirty)?;
    s.num("pending", &mut x.pending)?;
    s.num("busy_until", &mut x.busy_until)?;
    s.b("hold_at_start", &mut x.hold_at_start)?;
    s.b("in_flight", &mut x.in_flight)?;
    s.en("fstate", &mut x.fstate)?;
    s.num("faddr", &mut x.faddr)?;
    s.int("faddr_bytes", &mut x.faddr_bytes)?;
    s.int("fid_idx", &mut x.fid_idx)?;
    s.num("fcmd", &mut x.fcmd)?;
    s.b("fwrote", &mut x.fwrote)?;
    s.b("write_enable", &mut x.write_enable)?;
    s.num("wip_until", &mut x.wip_until)?;
    s.b("deep_power_down", &mut x.deep_power_down)?;
    s.num("tsc_value", &mut x.tsc_value)?;
    s.int("tsc_byte", &mut x.tsc_byte)?;
    s.b("tsc_8bit", &mut x.tsc_8bit)?;
    s.num("pm_ctrl", &mut x.pm_ctrl)?;
    s.b("pm_lite", &mut x.pm_lite)?;
    s.b("battery_low", &mut x.battery_low)?;
    s.b("ext_power", &mut x.ext_power)?;
    s.num("mic_amp", &mut x.mic_amp)?;
    s.num("mic_gain", &mut x.mic_gain)?;
    s.num("bl_level", &mut x.bl_level)?;
    s.b("bl_force_max", &mut x.bl_force_max)?;
    s.b("power_off", &mut x.power_off)?;
    s.int("pm_index", &mut x.pm_index)?;
    s.int("selected", &mut x.selected)
}

/// GbaCart (SLOT2_SKIP).
pub fn walk_gba_cart(s: &mut Io, x: &mut GbaCart) -> Res {
    s.en("save_type", &mut x.save_type)?;
    s.seq("save", &mut x.save)?;
    s.b("has_rtc", &mut x.has_rtc)?;
    s.set::<FlashStateFlag>("flash_state", &mut x.flash_state)?;
    s.num("flash_bank", &mut x.flash_bank)?;
    s.arr("ee_in", &mut x.ee_in)?;
    s.int("ee_bits", &mut x.ee_bits)?;
    s.b("ee_sized", &mut x.ee_sized)?;
    s.num("ee_out", &mut x.ee_out)?;
    s.int("ee_out_left", &mut x.ee_out_left)?;
    s.num("gpio_data", &mut x.gpio_data)?;
    s.num("gpio_dir", &mut x.gpio_dir)?;
    s.num("gpio_ctl", &mut x.gpio_ctl)
}

pub fn walk_rumble_pak(s: &mut Io, x: &mut RumblePak) -> Res {
    s.b("rumble_latch", &mut x.rumble_latch)?;
    s.int("rumble_edges", &mut x.rumble_edges)?;
    s.int("rumble_last", &mut x.rumble_last)
}

pub fn walk_expansion_pak(s: &mut Io, x: &mut ExpansionPak) -> Res {
    s.seq("exp_ram", &mut x.exp_ram)?;
    s.b("exp_unlocked", &mut x.exp_unlocked)
}

pub fn walk_spu_channel(s: &mut Io, x: &mut SpuChannel) -> Res {
    s.num("cnt", &mut x.cnt)?;
    s.num("sad", &mut x.sad)?;
    s.num("tmr", &mut x.tmr)?;
    s.num("pnt", &mut x.pnt)?;
    s.num("len", &mut x.len)?;
    s.b("active", &mut x.active)?;
    s.num("ctr", &mut x.ctr)?;
    s.num("pos", &mut x.pos)?;
    s.num("output", &mut x.output)?;
    s.num("adpcm_pcm", &mut x.adpcm_pcm)?;
    s.num("adpcm_index", &mut x.adpcm_index)?;
    s.num("loop_pcm", &mut x.loop_pcm)?;
    s.num("loop_index", &mut x.loop_index)?;
    s.num("lfsr", &mut x.lfsr)?;
    s.arr("fifo", &mut x.fifo)?;
    s.num("sw", &mut x.sw)?;
    s.num("fetched", &mut x.fetched)?;
    s.num("cur_word", &mut x.cur_word)
}

pub fn walk_spu_capture(s: &mut Io, x: &mut SpuCapture) -> Res {
    s.num("cnt", &mut x.cnt)?;
    s.num("dad", &mut x.dad)?;
    s.num("len", &mut x.len)?;
    s.num("ctr", &mut x.ctr)?;
    s.num("addr_cur", &mut x.addr_cur)?;
    s.num("words_left", &mut x.words_left)?;
    s.num("acc", &mut x.acc)?;
    s.int("acc_bytes", &mut x.acc_bytes)
}

/// Spu (SPU_SKIP).
pub fn walk_spu(s: &mut Io, x: &mut Spu) -> Res {
    s.arr_obj("ch", "SpuChannel", &mut x.ch, walk_spu_channel)?;
    s.num("soundcnt", &mut x.soundcnt)?;
    s.num("bias", &mut x.bias)?;
    s.arr_obj("cap", "SpuCapture", &mut x.cap, walk_spu_capture)?;
    s.num("next_tick", &mut x.next_tick)?;
    s.num("last_l", &mut x.last_l)?;
    s.num("last_r", &mut x.last_r)
}

/// Rtc (RTC_SKIP).
pub fn walk_rtc(s: &mut Io, x: &mut Rtc) -> Res {
    s.num("reg", &mut x.reg)?;
    s.en("state", &mut x.state)?;
    s.int("command", &mut x.command)?;
    s.arr("buf", &mut x.buf)?;
    s.int("count", &mut x.count)?;
    s.int("index", &mut x.index)?;
    s.int("bit", &mut x.bit)?;
    s.num("shift", &mut x.shift)?;
    s.num("out_bit", &mut x.out_bit)?;
    s.num("stat1", &mut x.stat1)?;
    s.num("stat2", &mut x.stat2)?;
    s.arr("alarm1", &mut x.alarm1)?;
    s.arr("alarm2", &mut x.alarm2)?;
    s.num("adjust", &mut x.adjust)?;
    s.num("free", &mut x.free)?;
    s.num("offset", &mut x.offset)?;
    s.int("weekday_offset", &mut x.weekday_offset)?;
    s.num("adj_since", &mut x.adj_since)?;
    s.num("fixed_start", &mut x.fixed_start)?;
    s.num("slept", &mut x.slept)?;
    s.num("last_ticks", &mut x.last_ticks)?;
    s.b("int1_latch", &mut x.int1_latch)?;
    s.b("int2_latch", &mut x.int2_latch)?;
    s.b("minute_started", &mut x.minute_started)?;
    s.b("si_high", &mut x.si_high)?;
    s.num("next_due", &mut x.next_due)?;
    s.num("rcnt", &mut x.rcnt)
}

pub fn walk_air_frame(s: &mut Io, x: &mut AirFrame) -> Res {
    s.int("sender", &mut x.sender)?;
    s.int("serial", &mut x.serial)?;
    s.en("kind", &mut x.kind)?;
    s.int("channel", &mut x.channel)?;
    s.num("rate", &mut x.rate)?;
    s.int("aid", &mut x.aid)?;
    s.num("start", &mut x.start)?;
    s.num("data_at", &mut x.data_at)?;
    s.num("stop", &mut x.stop)?;
    s.seq("bytes", &mut x.bytes)
}

pub fn walk_rx_slot(s: &mut Io, x: &mut RxSlot) -> Res {
    s.rx_frame("f", &mut x.f)?;
    s.num("start_at", &mut x.start_at)?;
    s.num("end_at", &mut x.end_at)?;
    s.b("started", &mut x.started)
}

/// Wifi (WIFI_SKIP).
pub fn walk_wifi(s: &mut Io, x: &mut Wifi) -> Res {
    s.arr("regs", &mut x.regs)?;
    s.arr("ram", &mut x.ram)?;
    s.arr("bb", &mut x.bb)?;
    s.arr("rf", &mut x.rf)?;
    s.b("irq_active", &mut x.irq_active)?;
    s.num("random", &mut x.random)?;
    s.num("random_at", &mut x.random_at)?;
    s.num("us_base", &mut x.us_base)?;
    s.num("us_base_at", &mut x.us_base_at)?;
    s.b("us_running", &mut x.us_running)?;
    s.num("next_ms", &mut x.next_ms)?;
    s.num("irq15_at", &mut x.irq15_at)?;
    s.num("cmd_count_at", &mut x.cmd_count_at)?;
    s.b("short_preamble", &mut x.short_preamble)?;
    s.int("tx_src", &mut x.tx_src)?;
    s.en("tx_stage", &mut x.tx_stage)?;
    s.num("tx_at", &mut x.tx_at)?;
    s.int("tx_hdr", &mut x.tx_hdr)?;
    s.frame("tx_frame", &mut x.tx_frame)?;
    s.int("tx_serial", &mut x.tx_serial)?;
    s.b("tx_acked", &mut x.tx_acked)?;
    s.b("beacon_due", &mut x.beacon_due)?;
    s.num("mp_mask", &mut x.mp_mask)?;
    s.num("mp_replied", &mut x.mp_replied)?;
    s.num("reply_at", &mut x.reply_at)?;
    s.arr("reply_bssid", &mut x.reply_bssid)?;
    s.seq_obj("rx", "RxSlot", &mut x.rx, walk_rx_slot)?;
    s.int("channel", &mut x.channel)?;
    s.int("tx_frames", &mut x.tx_frames)?;
    s.int("rx_frames", &mut x.rx_frames)
}

/// Backup (BACKUP_SKIP).
pub fn walk_backup(s: &mut Io, x: &mut Backup) -> Res {
    s.en("kind", &mut x.kind)?;
    s.seq("data", &mut x.data)?;
    s.num("status", &mut x.status)?;
    s.en("phase", &mut x.phase)?;
    s.num("cmd", &mut x.cmd)?;
    s.num("address", &mut x.address)?;
    s.int("addr_left", &mut x.addr_left)?;
    s.int("dummy", &mut x.dummy)?;
    s.int("id_idx", &mut x.id_idx)?;
    s.seq("detect", &mut x.detect)?;
    s.num("detect_pc", &mut x.detect_pc)?;
    s.b("ir", &mut x.ir)?;
    s.en("ir_phase", &mut x.ir_phase)?;
    s.b("detected", &mut x.detected)?;
    s.b("loaded", &mut x.loaded)?;
    s.b("written", &mut x.written)?;
    s.b("flash_cmds", &mut x.flash_cmds)?;
    s.en("force", &mut x.force)?;
    s.int("dropped", &mut x.dropped)
}

/// Engine2D (ENGINE_SKIP).
pub fn walk_engine2d(s: &mut Io, x: &mut Engine2D) -> Res {
    s.en("id", &mut x.id)?;
    s.num("dispcnt", &mut x.dispcnt)?;
    s.arr("bgcnt", &mut x.bgcnt)?;
    s.arr("bghofs", &mut x.bghofs)?;
    s.arr("bgvofs", &mut x.bgvofs)?;
    s.arr("bgpa", &mut x.bgpa)?;
    s.arr("bgpb", &mut x.bgpb)?;
    s.arr("bgpc", &mut x.bgpc)?;
    s.arr("bgpd", &mut x.bgpd)?;
    s.arr("bgx", &mut x.bgx)?;
    s.arr("bgy", &mut x.bgy)?;
    s.arr("bgx_latch", &mut x.bgx_latch)?;
    s.arr("bgy_latch", &mut x.bgy_latch)?;
    s.arr("winh", &mut x.winh)?;
    s.arr("winv", &mut x.winv)?;
    s.num("winin", &mut x.winin)?;
    s.num("winout", &mut x.winout)?;
    s.num("mosaic", &mut x.mosaic)?;
    s.num("bldcnt", &mut x.bldcnt)?;
    s.num("bldalpha", &mut x.bldalpha)?;
    s.num("bldy", &mut x.bldy)?;
    s.num("dispcapcnt", &mut x.dispcapcnt)?;
    s.num("master_bright", &mut x.master_bright)?;
    s.b("enabled", &mut x.enabled)?;
    s.arr_b("win_inside", &mut x.win_inside)?;
    s.arr("mos_bgx", &mut x.mos_bgx)?;
    s.arr("mos_bgy", &mut x.mos_bgy)?;
    s.arr("mmem_fifo", &mut x.mmem_fifo)?;
    s.int("mmem_rd", &mut x.mmem_rd)?;
    s.int("mmem_n", &mut x.mmem_n)?;
    s.num("mmem_last", &mut x.mmem_last)?;
    s.arr("mmem_line", &mut x.mmem_line)
}

pub fn walk_key2(s: &mut Io, x: &mut Key2) -> Res {
    s.num("x", &mut x.x)?;
    s.num("y", &mut x.y)
}

/// Cart (CART_SKIP).
pub fn walk_cart(s: &mut Io, x: &mut Cart) -> Res {
    s.num("chip_id", &mut x.chip_id)?;
    s.en("mode", &mut x.mode)?;
    s.b("in_reset", &mut x.in_reset)?;
    s.obj("card_k2", "Key2", &mut x.card_k2, walk_key2)?;
    s.obj("con_k2", "Key2", &mut x.con_k2, walk_key2)?;
    s.b("card_k2_on", &mut x.card_k2_on)?;
    s.arr2("seed_lo", &mut x.seed_lo, None)?;
    s.arr2("seed_hi", &mut x.seed_hi, None)?;
    s.arr("last_cmd", &mut x.last_cmd)?;
    s.b("key1_repeat", &mut x.key1_repeat)?;
    s.int("sec_pos", &mut x.sec_pos)?;
    s.num("auxspicnt", &mut x.auxspicnt)?;
    s.num("romctrl", &mut x.romctrl)?;
    s.arr("command", &mut x.command)?;
    s.seq("buf", &mut x.buf)?;
    s.int("pos", &mut x.pos)?;
    s.num("last_word", &mut x.last_word)?;
    s.b("owner_arm7", &mut x.owner_arm7)?;
    s.num("spi_out", &mut x.spi_out)?;
    s.num("spi_busy_until", &mut x.spi_busy_until)
}

/// Mic (MIC_SKIP).
pub fn walk_mic(s: &mut Io, x: &mut Mic) -> Res {
    s.seq("buf", &mut x.buf)?;
    s.int("rd", &mut x.rd)?;
    s.num("acc", &mut x.acc)?;
    s.int("rate", &mut x.rate)?;
    s.num("last", &mut x.last)
}

pub fn walk_pending(s: &mut Io, x: &mut Pending) -> Res {
    s.num("at", &mut x.at)?;
    s.en("kind", &mut x.kind)
}

pub fn walk_scheduler(s: &mut Io, x: &mut NdsScheduler) -> Res {
    s.seq_obj("events", "Pending", &mut x.events, walk_pending)?;
    s.num("now", &mut x.now)?;
    s.num("next", &mut x.next)
}

pub fn walk_fifo_entry(s: &mut Io, x: &mut FifoEntry) -> Res {
    s.num("cmd", &mut x.cmd)?;
    s.num("param", &mut x.param)?;
    s.num("at", &mut x.at)
}

pub fn walk_polygon(s: &mut Io, x: &mut Polygon) -> Res {
    s.num("first", &mut x.first)?;
    s.num("count", &mut x.count)?;
    s.num("attr", &mut x.attr)?;
    s.num("tex", &mut x.tex)?;
    s.num("pltt", &mut x.pltt)?;
    s.num("ymin", &mut x.ymin)?;
    s.num("ymax", &mut x.ymax)?;
    s.b("translucent", &mut x.translucent)
}

pub fn walk_vertex(s: &mut Io, x: &mut Vertex) -> Res {
    s.num("x", &mut x.x)?;
    s.num("y", &mut x.y)?;
    s.num("z", &mut x.z)?;
    s.num("w", &mut x.w)?;
    s.num("r", &mut x.r)?;
    s.num("g", &mut x.g)?;
    s.num("b", &mut x.b)?;
    s.num("s", &mut x.s)?;
    s.num("t", &mut x.t)?;
    s.num("sx", &mut x.sx)?;
    s.num("sy", &mut x.sy)?;
    s.num("z24", &mut x.z24)
}

/// Gpu3d (GPU3D_SKIP).
pub fn walk_gpu3d(s: &mut Io, x: &mut Gpu3d) -> Res {
    s.num("disp3dcnt", &mut x.disp3dcnt)?;
    s.num("irq_mode", &mut x.irq_mode)?;
    s.deque_obj("fifo", "Deque[gpu3d.FifoEntry]", "FifoEntry", &mut x.fifo, walk_fifo_entry)?;
    s.num("pk_cmds", &mut x.pk_cmds)?;
    s.num("pk_cmd", &mut x.pk_cmd)?;
    s.int("pk_left", &mut x.pk_left)?;
    s.arr("ex_params", &mut x.ex_params)?;
    s.num("cur_cmd", &mut x.cur_cmd)?;
    s.num("cur_end", &mut x.cur_end)?;
    s.num("stall_until", &mut x.stall_until)?;
    s.num("next_vblank", &mut x.next_vblank)?;
    s.b("swap_pending", &mut x.swap_pending)?;
    s.num("swap_req", &mut x.swap_req)?;
    s.num("geo_param", &mut x.geo_param)?;
    s.num("ren_param", &mut x.ren_param)?;
    s.seq_obj("polys", "Polygon", &mut x.polys, walk_polygon)?;
    s.seq_obj("verts", "Vertex", &mut x.verts, walk_vertex)?;
    s.b("rendered", &mut x.rendered)?;
    s.num("rdlines", &mut x.rdlines)?;
    s.b("underflow_next", &mut x.underflow_next)?;
    s.arr("line", &mut x.line)?;
    s.num("render_t0", &mut x.render_t0)?;
    s.int("done_lines", &mut x.done_lines)?;
    s.b("scratch_ok", &mut x.scratch_ok)?;
    s.arr("frame", &mut x.frame)
}

/// Geometry (GEO_SKIP).
pub fn walk_geometry(s: &mut Io, x: &mut Geometry) -> Res {
    s.int("mode", &mut x.mode)?;
    s.arr_named("proj", "Mat", &mut x.proj)?;
    s.arr_named("pos", "Mat", &mut x.pos)?;
    s.arr_named("vec", "Mat", &mut x.vec)?;
    s.arr_named("tex", "Mat", &mut x.tex)?;
    s.arr_named("clip", "Mat", &mut x.clip)?;
    s.arr_named("proj_stack", "Mat", &mut x.proj_stack)?;
    s.arr_named("tex_stack", "Mat", &mut x.tex_stack)?;
    s.arr2("pos_stack", &mut x.pos_stack, Some("Mat"))?;
    s.arr2("vec_stack", &mut x.vec_stack, Some("Mat"))?;
    s.int("proj_sp", &mut x.proj_sp)?;
    s.int("pos_sp", &mut x.pos_sp)?;
    s.int("tex_sp", &mut x.tex_sp)?;
    s.b("stack_error", &mut x.stack_error)?;
    s.num("vx", &mut x.vx)?;
    s.num("vy", &mut x.vy)?;
    s.num("vz", &mut x.vz)?;
    s.num("cr", &mut x.cr)?;
    s.num("cg", &mut x.cg)?;
    s.num("cb", &mut x.cb)?;
    s.num("s_in", &mut x.s_in)?;
    s.num("t_in", &mut x.t_in)?;
    s.num("s", &mut x.s)?;
    s.num("t", &mut x.t)?;
    s.num("attr_next", &mut x.attr_next)?;
    s.num("attr", &mut x.attr)?;
    s.num("teximage", &mut x.teximage)?;
    s.num("pltt_base", &mut x.pltt_base)?;
    s.int("prim", &mut x.prim)?;
    s.arr_obj("vbuf", "Vertex", &mut x.vbuf, walk_vertex)?;
    s.int("nbuf", &mut x.nbuf)?;
    s.b("strip_odd", &mut x.strip_odd)?;
    s.b("strip_shared", &mut x.strip_shared)?;
    s.arr2("light_vec", &mut x.light_vec, None)?;
    s.arr2("half_vec", &mut x.half_vec, None)?;
    s.arr2("light_col", &mut x.light_col, None)?;
    s.arr("diffuse", &mut x.diffuse)?;
    s.arr("ambient", &mut x.ambient)?;
    s.arr("specular", &mut x.specular)?;
    s.arr("emission", &mut x.emission)?;
    s.b("shine_table_on", &mut x.shine_table_on)?;
    s.arr("shine", &mut x.shine)?;
    s.num("vp_x1", &mut x.vp_x1)?;
    s.num("vp_y1", &mut x.vp_y1)?;
    s.num("vp_x2", &mut x.vp_x2)?;
    s.num("vp_y2", &mut x.vp_y2)?;
    s.num("one_dot_depth", &mut x.one_dot_depth)?;
    s.seq_obj("polys", "Polygon", &mut x.polys, walk_polygon)?;
    s.seq_obj("verts", "Vertex", &mut x.verts, walk_vertex)?;
    s.int("vram_count", &mut x.vram_count)?;
    s.b("overflow", &mut x.overflow)?;
    s.arr("pos_result", &mut x.pos_result)?;
    s.arr("vec_result", &mut x.vec_result)?;
    s.b("box_result", &mut x.box_result)
}

/// The payload after the preamble: one section per subsystem object, those
/// of fixed size first, the ones whose seqs change length frame to frame
/// last. The tags are the sections' names, not their order.
pub fn io_machine(s: &mut Io, n: &mut Nds) -> Res {
    s.obj_section(1, "machine (NDS)", n, walk_nds)?;
    s.obj_section(3, "ARM9", &mut n.arm9, walk_arm_cpu)?;
    s.obj_section(4, "ARM7", &mut n.arm7, walk_arm_cpu)?;
    s.obj_section(5, "ARM9 memory timing (cache tags)", &mut n.tm, walk_mem_timing)?;
    s.obj_section(6, "display (Gpu)", &mut n.gpu, walk_gpu)?;
    s.obj_section(7, "VRAM", &mut n.gpu.vram, walk_vram)?;
    s.obj_section(12, "3D renderer", &mut n.gpu3d.ren, walk_renderer)?;
    s.obj_section(13, "ARM9 IRQ", &mut n.irq9, walk_irq_ctl)?;
    s.obj_section(14, "ARM7 IRQ", &mut n.irq7, walk_irq_ctl)?;
    s.obj_section(15, "ARM9 timers", &mut n.timers9, walk_timers)?;
    s.obj_section(16, "ARM7 timers", &mut n.timers7, walk_timers)?;
    s.obj_section(17, "ARM9 DMA", &mut n.dma9, walk_dma)?;
    s.obj_section(18, "ARM7 DMA", &mut n.dma7, walk_dma)?;
    s.obj_section(20, "IPC ARM9 side", &mut n.ipc.arm9, walk_ipc_end)?;
    s.obj_section(21, "IPC ARM7 side", &mut n.ipc.arm7, walk_ipc_end)?;
    s.obj_section(22, "DIV/SQRT", &mut n.divsqrt, walk_divsqrt)?;
    s.obj_section(23, "input", &mut n.input, walk_input)?;
    s.obj_section(24, "SPI (power manager, firmware flash, touch)", &mut n.spi, walk_spi)?;
    // The GBA slot: the device that is in (the preamble names it, so a load
    // meets the same one). The layout lists all three, whatever is in.
    if s.describing() {
        let mut cart = GbaCart::default();
        let mut rumble_pak = RumblePak::default();
        let mut expansion_pak = ExpansionPak::default();
        s.obj_section(31, "GBA slot: GBA cart", &mut cart, walk_gba_cart)?;
        s.obj_section(32, "GBA slot: Rumble Pak", &mut rumble_pak, walk_rumble_pak)?;
        s.obj_section(33, "GBA slot: Expansion Pak", &mut expansion_pak, walk_expansion_pak)?;
    } else {
        match &mut n.slot2.dev {
            SlotEmpty => {}
            SlotGbaCart(cart) => s.obj_section(31, "GBA slot: GBA cart", cart, walk_gba_cart)?,
            SlotRumblePak(pak) => s.obj_section(32, "GBA slot: Rumble Pak", pak, walk_rumble_pak)?,
            SlotExpansionPak(pak) => s.obj_section(33, "GBA slot: Expansion Pak", pak, walk_expansion_pak)?,
        }
    }
    s.obj_section(27, "sound", &mut n.spu, walk_spu)?;
    s.obj_section(28, "RTC", &mut n.rtc, walk_rtc)?;
    s.obj_section(29, "wifi", &mut n.wifi, walk_wifi)?;
    // the save chip's size is fixed once the game has used it
    s.obj_section(26, "backup chip", &mut n.cart.backup, walk_backup)?;
    // the main-memory display frame appears once and stays
    s.obj_section(8, "2D engine A", &mut n.gpu.engine_a, walk_engine2d)?;
    s.obj_section(9, "2D engine B", &mut n.gpu.engine_b, walk_engine2d)?;
    // lengths that change frame to frame
    s.obj_section(25, "card", &mut n.cart, walk_cart)?;
    s.obj_section(19, "IPC FIFOs", &mut n.ipc, walk_ipc)?;
    s.obj_section(30, "microphone queue", &mut n.spi.mic, walk_mic)?;
    s.obj_section(2, "scheduler", &mut n.sched, walk_scheduler)?;
    s.obj_section(10, "3D engine (Gpu3d)", &mut n.gpu3d, walk_gpu3d)?;
    s.obj_section(11, "3D geometry", &mut n.gpu3d.geo, walk_geometry)?;
    s.section(0xFFu8, "end")
}

// ---------------------------------------------------------------------------
// Identity: the ROM in the header, the BIOS and layout in the preamble

pub const ROM_ID_HEADER: isize = 0x200;
pub const ROM_ID_ARM9: isize = 0x10000;

pub fn rom_identity(rom: &[u8]) -> u32 {
    if rom.is_empty() {
        return 0x811C9DC5u32; // fnv1a of nothing
    }
    let len = rom.len() as isize;
    let h = len.min(ROM_ID_HEADER);
    let mut result = fnv1a(&rom[0..h as usize]);
    if len >= 0x30 {
        let off =
            (rom[0x20] as u32 | ((rom[0x21] as u32) << 8) | ((rom[0x22] as u32) << 16) | ((rom[0x23] as u32) << 24))
                as isize;
        let size =
            (rom[0x2C] as u32 | ((rom[0x2D] as u32) << 8) | ((rom[0x2E] as u32) << 16) | ((rom[0x2F] as u32) << 24))
                as isize;
        if off >= ROM_ID_HEADER && off < len {
            let last = len.min(off + size.min(ROM_ID_ARM9)) - 1;
            if last >= off {
                result = fnv1a_more(result, &rom[off as usize..=last as usize]);
            }
        }
    }
    result
}

static LAYOUT_HASH: OnceLock<u32> = OnceLock::new();

impl Nds {
    /// The payload's field walk as text: every saved field with its type, by
    /// section (ndsrun --state-layout prints it).
    pub fn state_layout(&mut self) -> String {
        let mut l = Io::layout();
        let _ = io_machine(&mut l, self);
        l.text
    }

    pub fn layout_hash(&mut self) -> u32 {
        *LAYOUT_HASH.get_or_init(|| fnv1a(self.state_layout().as_bytes()) | 1)
    }

    /// The layout hash of this build's layout without the newest k of
    /// ADDED_FIELDS: what a build from before them wrote.
    pub fn older_layout_hash(&mut self, k: isize) -> u32 {
        let layout = self.state_layout();
        let lines: Vec<&str> = layout.split('\n').collect();
        let mut gone: Vec<String> = Vec::new();
        for (name, kind) in &ADDED_FIELDS[ADDED_FIELDS.len() - k as usize..] {
            gone.push(format!("{name}: {kind}"));
        }
        let mut text = String::new();
        for (i, line) in lines.iter().enumerate() {
            if gone.iter().any(|g| g == line.trim()) {
                continue;
            }
            text.push_str(line);
            if i < lines.len() - 1 {
                text.push('\n');
            }
        }
        fnv1a(text.as_bytes()) | 1
    }

    /// How many of ADDED_FIELDS (the newest) a state with this layout hash
    /// lacks, when its layout is this one's without them; -1 for any other.
    pub fn older_layout_fields(&mut self, hash: u32) -> isize {
        for k in 1..=ADDED_FIELDS.len() as isize {
            if self.older_layout_hash(k) == hash {
                return k;
            }
        }
        -1
    }

    pub fn bios_identity(&self, arm9: bool) -> u32 {
        if arm9 { fnv1a(&self.bios9) } else { fnv1a(&self.bios7) }
    }
}

pub const PREAMBLE_MAGIC: u32 = 0x5344_534E; // "NDSS"
pub const PREAMBLE_ALIGNED: u32 = 0x4144_534E; // "NDSA": an aligned payload (rewind)

impl Nds {
    /// What is in the GBA slot: the device, and for a GBA cart fnv1a over its
    /// header (0xC0 bytes) and length.
    pub fn slot2_identity(&self) -> u32 {
        let rom = self.slot2.slot2_gba_cart_ref().map_or(&[][..], |c| &c.rom[..]);
        let len = rom.len();
        let mut result = fnv1a(&rom[..len.min(0xC0)]);
        result = (result ^ len as u32) * 0x01000193u32;
        result
    }
}

pub fn write_preamble(s: &mut Io, n: &mut Nds) {
    let w = [
        if s.aligned { PREAMBLE_ALIGNED } else { PREAMBLE_MAGIC },
        if !s.missing.is_empty() { n.older_layout_hash(s.missing.len() as isize) } else { n.layout_hash() },
        n.hle_bios9 as u32 | ((n.hle_bios7 as u32) << 1),
        n.bios_identity(true),
        n.bios_identity(false),
        n.slot2.kind().ord() as u32,
        n.slot2_identity(),
    ];
    for v in w {
        s.put_u32(v);
    }
}

pub fn check_preamble(l: &mut Io, n: &mut Nds) -> Res {
    let mut w = [0u32; 7];
    let b = l.get(28)?;
    for i in 0..7 {
        w[i] = u32::read_le(&b[4 * i..4 * i + 4]);
    }
    if w[0] != PREAMBLE_MAGIC && w[0] != PREAMBLE_ALIGNED {
        return Err(state_error("DS state payload has no preamble"));
    }
    l.aligned = w[0] == PREAMBLE_ALIGNED;
    if w[1] != n.layout_hash() {
        let k = n.older_layout_fields(w[1]);
        if k < 0 {
            return Err(state_error_kind(
                "DS state was made by a build whose DS state layout differs from this one's",
                StateRejectKind::Incompatible,
            ));
        }
        for (name, _) in &ADDED_FIELDS[ADDED_FIELDS.len() - k as usize..] {
            l.missing.push(name.to_string());
        }
    }
    for (arm9, name, hle_bit, hle) in [(true, "ARM9", 1u32, n.hle_bios9), (false, "ARM7", 2u32, n.hle_bios7)] {
        let state_hle = (w[2] & hle_bit) != 0;
        if state_hle != hle {
            return Err(state_error_kind(
                &format!(
                    "DS state was made with the {} {} BIOS, this machine runs the {} one",
                    if state_hle { "HLE" } else { "real" },
                    name,
                    if hle { "HLE" } else { "real" }
                ),
                StateRejectKind::Incompatible,
            ));
        }
        if w[if arm9 { 3 } else { 4 }] != n.bios_identity(arm9) {
            return Err(state_error_kind(
                &format!("DS state was made with a different {name} BIOS image"),
                StateRejectKind::Incompatible,
            ));
        }
    }
    if w[5] != n.slot2.kind().ord() as u32 || w[6] != n.slot2_identity() {
        return Err(state_error_kind(
            "DS state was made with something else in the GBA slot (insert the same cart or pak first)",
            StateRejectKind::Incompatible,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Payload

impl Nds {
    /// The renderer's frame and line costs and the 3D frame handed to the
    /// display are redrawn before anything reads them: true from V-blank until
    /// the first line of the next frame is drawn.
    pub fn dead_3d_frame(&self) -> bool {
        let g = &self.gpu3d;
        g.done_lines == 0 && !g.scratch_ok && !g.rendered
    }

    /// A Saver over the machine (Nim's `Saver(..., rooms: addr n.state_rooms,
    /// dead3d: n.dead_3d_frame())`); `finish_saver` puts the rooms back.
    fn machine_saver(&mut self, aligned: bool) -> Io<'static> {
        let mut s = Io::saver_cap(8 * 1024 * 1024);
        s.aligned = aligned;
        s.rooms = core::mem::take(&mut self.state_rooms);
        s.dead3d = self.dead_3d_frame();
        s
    }
}

fn finish_saver(s: &mut Io, n: &mut Nds) {
    n.state_rooms = core::mem::take(&mut s.rooms);
    s.buf.truncate(s.pos);
}

impl Nds {
    /// The machine as payload bytes (no header): what rewind deltas compare.
    /// `aligned`: each run-time-length seq padded to its room (the rewind
    /// ring; in memory only, never stored).
    pub fn state_payload(&mut self, aligned: bool) -> Vec<u8> {
        // mid-frame, a render the host-GPU skip left without dots draws them now
        if !self.dead_3d_frame() {
            self.gpu3d.settle_dots(&mut self.gpu.vram);
        }
        let mut s = self.machine_saver(aligned);
        write_preamble(&mut s, self);
        let _ = io_machine(&mut s, self); // a Saver does not fail
        finish_saver(&mut s, self);
        s.buf
    }

    /// The payload a build from before the newest k ADDED_FIELDS wrote
    /// (nds_savestate_test: such a state still loads).
    #[cfg(feature = "test_harness")]
    pub fn state_payload_older(&mut self, k: isize) -> Vec<u8> {
        // Nim's Saver here has no rooms and no dead3d (not aligned).
        let mut s = Io::saver_cap(8 * 1024 * 1024);
        for (name, _) in &ADDED_FIELDS[ADDED_FIELDS.len() - k as usize..] {
            s.missing.push(name.to_string());
        }
        write_preamble(&mut s, self);
        let _ = io_machine(&mut s, self);
        s.buf.truncate(s.pos);
        s.buf
    }

    /// The payload ranges (`state_payload` offsets) of the numeric arrays and
    /// seqs and the single fields of at least `min_bytes`, by field name; each
    /// section starts with an empty range named "[its title]". Nim's
    /// `tuple[name; lo, hi]`.
    pub fn state_blocks(&mut self, min_bytes: isize, aligned: bool) -> Vec<(String, isize, isize)> {
        let mut s = self.machine_saver(aligned);
        s.min_block = min_bytes.max(1);
        write_preamble(&mut s, self);
        let _ = io_machine(&mut s, self);
        finish_saver(&mut s, self);
        s.blocks
    }
}

/// `check_range` for 64-bit fields and uint32s (an int is 32 bits on wasm).
pub fn check_range64(v: i64, lo: i64, hi: i64, field: &str) -> Res {
    if v < lo || v > hi {
        return Err(state_error(&format!("DS state field '{field}' is out of range ({v} not in {lo}..{hi})")));
    }
    Ok(())
}

/// The master clock's bound (17 years of running).
pub const MAX_CLOCK: i64 = 1i64 << 55;
/// The furthest ahead an event may be booked (~4.5 hours).
pub const MAX_BOOKING: i64 = 1i64 << 40;

impl AirFrame {
    fn frame_times(&self) -> Res {
        for v in [self.start, self.data_at, self.stop] {
            check_range64(v, -MAX_CLOCK, MAX_CLOCK, "wifi frame time")?;
        }
        Ok(())
    }
}

impl Nds {
    /// The master clock and what is dated by it.
    pub fn check_clocks(&mut self) -> Res {
        let fc = sched::FRAME_CYCLES;
        let lc = sched::LINE_CYCLES;
        let time_in = check_range64;
        let now = self.sched.now;
        time_in(now, 0, MAX_CLOCK, "sched.now")?;
        time_in(self.arm9.cycles, now - fc, now + 64 * fc, "arm9.cycles")?;
        time_in(self.arm7.cycles, now - fc, now + 64 * fc, "arm7.cycles")?;
        // cycles an instruction has run up and not yet charged (0 between them)
        time_in(self.wait9, 0, fc, "wait9")?;
        time_in(self.wait7, 0, fc, "wait7")?;
        time_in(self.arm9.icycles, 0, fc, "arm9.icycles")?;
        time_in(self.arm7.icycles, 0, fc, "arm7.icycles")?;
        time_in(self.line_start, now - fc, now + lc, "line_start")?;
        time_in(self.spu.next_tick, now - fc, now + fc, "spu.next_tick")?;
        // the machine's constants, set when it is made
        if self.arm9.base_cycles != nds::ARM9_CYCLES_PER_INSTR as i64
            || self.arm7.base_cycles != nds::ARM7_CYCLES_PER_INSTR as i64
            || self.timers9.first_event != evTimer9_0
            || self.timers7.first_event != evTimer7_0
            || !self.dma9.is9
            || self.dma7.is9
            || self.gpu.engine_a.id != engA
            || self.gpu.engine_b.id != engB
        {
            return Err(state_error("DS state has another machine's constants"));
        }
        // the GBA slot's access times (bus cycles), from EXMEMCNT
        for t in [&self.slot9_t, &self.slot7_t] {
            for v in [t.rom_n, t.rom_s, t.ram] {
                time_in(v, 0, 18, "slot timing")?;
            }
        }
        // Times a unit counts from or compares with the clock: any time, past or
        // future, as long as a difference of two cannot overflow.
        let dated = |t: i64, name: &str| time_in(t, -MAX_CLOCK, MAX_CLOCK, name);
        for t in [&self.timers9, &self.timers7] {
            for v in t.start_at {
                dated(v, "timers.start_at")?;
            }
        }
        dated(self.divsqrt.div_done, "divsqrt.div_done")?;
        dated(self.divsqrt.sqrt_done, "divsqrt.sqrt_done")?;
        dated(self.spi.busy_until, "spi.busy_until")?;
        dated(self.spi.wip_until, "spi.wip_until")?;
        dated(self.cart.spi_busy_until, "cart.spi_busy_until")?;
        let w = &self.wifi;
        for v in [w.random_at, w.us_base_at, w.next_ms, w.irq15_at, w.cmd_count_at, w.tx_at, w.reply_at] {
            dated(v, "wifi time")?;
        }
        if let Some(f) = &w.tx_frame {
            f.frame_times()?;
        }
        for r in w.rx.iter() {
            r.f.frame_times()?;
            dated(r.start_at, "wifi.rx")?;
            dated(r.end_at, "wifi.rx")?;
        }
        let g = &self.gpu3d;
        for v in [g.cur_end, g.stall_until, g.next_vblank, g.render_t0] {
            dated(v, "gpu3d time")?;
        }
        for e in g.fifo.iter() {
            dated(e.at, "gpu3d.fifo")?;
        }
        check_range(g.done_lines as isize, 0, 192, "gpu3d.done_lines")?;
        let r = &self.rtc;
        for v in [r.offset, r.adj_since, r.fixed_start, r.last_ticks] {
            dated(v, "rtc ticks")?;
        }
        time_in(r.slept, 0, MAX_CLOCK, "rtc.slept")?;
        if r.next_due != i64::MAX {
            dated(r.next_due, "rtc.next_due")?;
        }
        // the microphone queue is played out from `last` to now at `rate`
        let m = &self.spi.mic;
        time_in(m.last, 0, now, "mic.last")?;
        check_range(m.rate, 0, 1 << 20, "mic.rate")?;
        time_in(m.acc, 0, sched::MASTER_HZ - 1, "mic.acc")?;
        // `next` is the earliest booking, kept by the scheduler as events come
        // and go
        let mut seen = 0u32;
        self.sched.next = i64::MAX;
        for i in 0..self.sched.events.len() {
            let e = self.sched.events[i].clone();
            let bit = 1u32 << e.kind.ord();
            if (seen & bit) != 0 {
                return Err(state_error("DS state books an event twice"));
            }
            seen |= bit;
            time_in(e.at, now - fc, now + MAX_BOOKING, "event")?;
            self.sched.next = self.sched.next.min(e.at);
        }
        Ok(())
    }

    /// The ARM9 caches' contents: every line held is a main RAM line in the
    /// set its address picks, the data cache holds a line in one slot only, an
    /// empty slot holds nothing dirty, and the round-robin and victim pointers
    /// stay inside their sets; the tables built from the slots are rebuilt.
    pub fn check_caches(&mut self) -> Res {
        let lines = (self.main_ram.len() / 32) as i64;
        let t = &mut self.tm;
        for (c, name, bytes) in [(&t.icache, "icache", ICACHE_BYTES), (&t.dcache, "dcache", DCACHE_BYTES)] {
            let sets = TagCache::sets_of(bytes);
            if c.set_mask as usize + 1 != sets {
                return Err(state_error(&format!("DS state {name} has the wrong number of sets")));
            }
            for &r in c.rr[..sets].iter() {
                check_range(r as isize, 0, 3, &format!("{name}.rr"))?;
            }
            check_range(c.victim as isize, 0, 4 * sets as isize - 1, &format!("{name}.victim"))?;
        }
        let in_its_set = |line1: u32, slot: usize, c: &TagCache, name: &str| -> Res {
            check_range64(line1 as i64, 0, lines, name)?;
            if line1 != 0 && ((line1 - 1) & c.set_mask) as usize != slot / 4 {
                return Err(state_error(&format!("DS state field '{name}' is a line outside its set")));
            }
            Ok(())
        };
        for v in t.slot_of.iter_mut() {
            *v = 0;
        }
        for v in t.page_apart.iter_mut() {
            *v = 0;
        }
        t.shadows = 0;
        for slot in 0..t.dline.len() {
            let line1 = t.dline[slot].line1;
            let dirty = t.dline[slot].dirty;
            let shadowed = t.dline[slot].shadowed;
            in_its_set(line1, slot, &t.dcache, "dline.line1")?;
            if line1 == 0 {
                if dirty || shadowed {
                    return Err(state_error("DS state has an empty data-cache slot holding data"));
                }
                continue;
            }
            let line = (line1 - 1) as usize;
            if t.slot_of[line] != 0 {
                return Err(state_error("DS state holds a main RAM line in two data-cache slots"));
            }
            t.slot_of[line] = (slot + 1) as u16;
            if shadowed {
                t.shadows += 1;
                t.page_apart[line >> 7] += 1;
            }
        }
        for slot in 0..t.iline.len() {
            let line1 = t.iline[slot].line1;
            let kept = t.iline[slot].kept;
            in_its_set(line1, slot, &t.icache, "iline.line1")?;
            if line1 == 0 {
                continue;
            }
            let line = (line1 - 1) as usize;
            t.slot_of[line] += timing::IC_ONE;
            if kept {
                t.page_apart[line >> 7] += 1;
            }
        }
        Ok(())
    }

    /// Rebuild what the state leaves out, then refuse values the machine would
    /// index out of range with (a state is a stranger's file).
    pub fn after_load(&mut self) -> Res {
        self.gpu.vram.remap();
        self.fetch_paths_off();
        self.idle_epoch += 1; // every idle-loop proof starts over
        self.tm.update_regions(&self.cp15);
        // the renderer's colour buffer is the state's
        self.gpu3d.px_ok = true;
        let g = &self.gpu3d.geo;
        check_range(g.nbuf as isize, 0, 3, "geometry.nbuf")?;
        check_range(self.gpu3d.pk_left as isize, 0, 32, "gpu3d.pk_left")?;
        check_range(g.vram_count as isize, 0, geometry::MAX_VERTS as isize, "geometry.vram_count")?;
        // what the commands mask them to (geometry.nim), so their next step
        // cannot overflow
        check_range(g.mode as isize, 0, 3, "geometry.mode")?;
        check_range(g.prim as isize, 0, 3, "geometry.prim")?;
        check_range(g.proj_sp as isize, 0, 1, "geometry.proj_sp")?;
        check_range(g.tex_sp as isize, 0, 1, "geometry.tex_sp")?;
        check_range(g.pos_sp as isize, 0, 63, "geometry.pos_sp")?;
        for v in [g.vp_x1, g.vp_y1, g.vp_x2, g.vp_y2] {
            check_range(v as isize, 0, 255, "geometry.viewport")?; // VIEWPORT's bytes
        }
        // a polygon's vertices are a run of its list's (render.nim draw_polygon)
        for (polys, verts) in [(&g.polys, &g.verts), (&self.gpu3d.polys, &self.gpu3d.verts)] {
            for p in polys.iter() {
                if p.first < 0 || p.count < 0 || p.first as isize + p.count as isize > verts.len() as isize {
                    return Err(state_error("DS state has a polygon past the end of its vertices"));
                }
            }
        }
        let c = &self.cart;
        check_range(c.buf.len() as isize, 0, 0x4000, "cart.buf")?;
        check_range(c.pos as isize, 0, c.buf.len() as isize, "cart.pos")?;
        check_range(c.sec_pos, 0, i32::MAX as isize, "cart.sec_pos")?;
        if (c.pos & 3) != 0 || (c.buf.len() & 3) != 0 {
            return Err(state_error("DS state card transfer is not word aligned"));
        }
        let b = &c.backup;
        check_range(b.id_idx, 0, i32::MAX as isize, "backup.id_idx")?;
        check_range(b.addr_left, 0, 3, "backup.addr_left")?;
        check_range(b.dummy, 0, 1, "backup.dummy")?;
        check_range(self.rtc.count, 0, 7, "rtc.count")?;
        check_range(self.rtc.index, 0, 7, "rtc.index")?;
        check_range(self.rtc.bit, 0, 8, "rtc.bit")?;
        check_range(self.rtc.command, 0, 7, "rtc.command")?;
        check_range(self.spi.fid_idx, 0, i32::MAX as isize, "spi.fid_idx")?;
        check_range(self.spi.pm_index, -1, 0xFF, "spi.pm_index")?;
        check_range(self.wifi.tx_src, -1, 6, "wifi.tx_src")?;
        check_range(self.wifi.tx_hdr, -1, 0xFFFF, "wifi.tx_hdr")?;
        check_range(self.spi.mic.rd, 0, self.spi.mic.buf.len() as isize, "mic.rd")?;
        // the stylus on the bottom screen (set_touch clamps it)
        check_range(self.input.touch_x, 0, 255, "input.touch_x")?;
        check_range(self.input.touch_y, 0, 191, "input.touch_y")?;
        let fifo_words = FIFO_WORDS as i64;
        for ch in self.spu.ch.iter() {
            check_range(ch.adpcm_index as isize, 0, 88, "spu.adpcm_index")?;
            check_range(ch.loop_index as isize, 0, 88, "spu.loop_index")?;
            // the decoder's sample, a header's int16 or clipped to it
            check_range(ch.adpcm_pcm as isize, -0x8000, 0x7FFF, "spu.adpcm_pcm")?;
            check_range(ch.loop_pcm as isize, -0x8000, 0x7FFF, "spu.loop_pcm")?;
            // SOUNDxLEN as written (22 bits); the read-ahead; the timer count;
            // a start delay is at most 11 samples
            check_range64(ch.len as i64, 0, 0x3F_FFFF, "spu.len")?;
            check_range(ch.sw as isize, 0, i32::MAX as isize - FIFO_WORDS as isize, "spu.sw")?;
            check_range64(ch.fetched as i64, ch.sw as i64, ch.sw as i64 + fifo_words, "spu.fetched")?;
            check_range64(ch.ctr as i64, 0, 0x1_0000 + spu::TIMER_STEP as i64, "spu.ctr")?;
            check_range(ch.pos as isize, -11, i32::MAX as isize, "spu.pos")?;
        }
        // a block runs to its end in one go (dma.nim `transfer`)
        for (d, most) in [(&self.dma9, 0x20_0000i64), (&self.dma7, 0x1_0000i64)] {
            for c in d.ch.iter() {
                check_range64(c.cur_count as i64, 0, most, "dma.cur_count")?;
            }
        }
        // Every branch aligns the PC to its state's opcode size, and the fetch
        // paths count on it: a state cannot say otherwise.
        // (`&mut` passes where cpu.rs takes `&ArmCpu` too)
        self.arm9.next_pc &= if self.arm9.thumb() { !1u32 } else { !3u32 };
        self.arm7.next_pc &= if self.arm7.thumb() { !1u32 } else { !3u32 };
        for k in self.spu.cap.iter() {
            // A capture stores whole words at an address SNDCAPxDAD keeps aligned
            if (k.addr_cur & 3) != 0 || (k.dad & 3) != 0 {
                return Err(state_error("save state has a sound capture at an address that is not a word's"));
            }
            // bytes of a word gathered (a shift: `capture_store`), words left of LEN
            check_range(k.acc_bytes, 0, 3, "capture.acc_bytes")?;
            check_range64(k.words_left as i64, 0, 0x1_0000, "capture.words_left")?;
        }
        // The GBA slot's save chip: its memory as long as its type's, the FLASH
        // bank inside it, and the EEPROM's bit counts
        if let Some(s2) = self.slot2.slot2_gba_cart_ref() {
            if s2.save_type == stEEPROM {
                check_one_of(s2.save.len() as isize, &[0x200, 0x2000], "slot2.save")?;
            } else {
                check_one_of(s2.save.len() as isize, &[storage_bytes(s2.save_type) as isize], "slot2.save")?;
            }
            if [stFLASH, stFLASH512, stFLASH1M].contains(&s2.save_type) {
                check_range(s2.flash_bank as isize, 0, s2.save.len() as isize / 0x10000 - 1, "slot2.flash_bank")?;
                if (s2.flash_state & (1u32 << fsSetBank.ord())) != 0 && s2.save_type != stFLASH1M {
                    return Err(state_error("DS state sets a bank on a one-bank FLASH"));
                }
            }
            check_range(s2.ee_bits, 0, i32::MAX as isize, "slot2.ee_bits")?;
            check_range(s2.ee_out_left, 0, 68, "slot2.ee_out_left")?;
        }
        for e in [&self.gpu.engine_a, &self.gpu.engine_b] {
            check_range(e.mmem_rd as isize, 0, MMEM_FIFO_WORDS as isize * 2 - 1, "engine.mmem_rd")?;
            check_range(e.mmem_n as isize, 0, MMEM_FIFO_WORDS as isize * 2, "engine.mmem_n")?;
        }
        check_range(self.gpu.vcount as isize, 0, sched::LINES as isize - 1, "gpu.vcount")?;
        check_range(self.gpu.mmem_need, 0, 256 * 192, "gpu.mmem_need")?;
        check_range(self.vcount_write, -1, sched::LINES as isize - 1, "vcount_write")?;
        self.check_clocks()?;
        self.check_caches()
    }

    pub fn apply_payload(&mut self, payload: &[u8]) -> Res {
        let mut l = Io::loader(payload);
        check_preamble(&mut l, self)?;
        io_machine(&mut l, self)?;
        if l.pos != l.data.len() {
            return Err(state_error("DS state payload has trailing bytes"));
        }
        self.after_load()
    }

    /// A state replacing the running game: its sound queue goes, and the save
    /// chip it carries is marked for the frontend to write out. HD 3D starts
    /// over from it unless the caller keeps HD's history itself (run-ahead).
    pub fn apply_new(&mut self, payload: &[u8], restart_hd: bool) -> Res {
        self.apply_payload(payload)?;
        if restart_hd {
            self.hd_restart();
        }
        self.spu.clear_samples();
        self.cart.backup.dirty = true;
        if let Some(cart2) = self.slot2.gba_cart()
            && !cart2.save.is_empty()
        {
            cart2.dirty = true;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Images

pub const THUMB_W: isize = 128; // both screens at half size, top above bottom
pub const THUMB_H: isize = 192;

impl Nds {
    pub fn thumbnail(&self) -> Vec<u8> {
        let mut both = vec![0u16; 256 * 384];
        for i in 0..256 * 192 {
            both[i] = self.gpu.top[i];
            both[256 * 192 + i] = self.gpu.bottom[i];
        }
        downscale_bgr555(&both, 256, 384, THUMB_W, THUMB_H)
    }

    /// The full plain state image: header, payload and (with `thumbnail`) a
    /// 128x192 BGR555 picture of both screens.
    pub fn state_bytes(&mut self, thumbnail: bool) -> Vec<u8> {
        self.state_image(thumbnail, true)
    }

    /// state_bytes, its payload hash left 0 unless `hashed` (seal_state).
    pub fn state_image(&mut self, thumbnail: bool, hashed: bool) -> Vec<u8> {
        let payload = self.state_payload(false);
        let rom_id = rom_identity(&self.cart.rom);
        let thumb = if thumbnail { self.thumbnail() } else { Vec::new() };
        let (w, h) = if thumbnail { (THUMB_W as u16, THUMB_H as u16) } else { (0, 0) };
        let n = self.cart.rom.len() as u32;
        make_state_image(CoreKind::Nds, rom_id, n, &payload, (&thumb, w, h), WholeRom::default(), hashed)
    }

    /// `state_bytes` as bytes.
    pub fn save_state(&mut self, thumbnail: bool) -> Vec<u8> {
        self.state_bytes(thumbnail)
    }

    /// A DS state image (plain or packed) made for this game. Never fails.
    pub fn state_is_for(&self, data: &[u8]) -> bool {
        // state_names_rom's Err needs a known whole-ROM identity; none here.
        state_names_rom(
            data,
            CoreKind::Nds,
            rom_identity(&self.cart.rom),
            self.cart.rom.len() as u32,
            &[],
            WholeRom::default(),
        )
        .unwrap_or(false)
    }

    /// Apply a payload; on any refusal put the machine back as it was.
    pub fn apply_checked(&mut self, payload: &[u8]) -> bool {
        // A copy, not the machine's own state: putting that back would pass
        // the checks a load applies, which this machine may not.
        let rom = std::mem::take(&mut self.cart.rom);
        let before = Box::new(self.clone());
        self.cart.rom = rom;
        match self.apply_new(payload, true) {
            Ok(()) => {
                self.state_refusal.start();
                true
            }
            Err(mut e) => {
                if e.kind == StateRejectKind::None {
                    e.kind = StateRejectKind::Corrupt;
                }
                let rom = std::mem::take(&mut self.cart.rom);
                *self = *before;
                self.cart.rom = rom;
                self.state_refusal.refuse(&e);
                false
            }
        }
    }

    /// Apply a bare payload (`state_payload`), for the in-memory snapshots of
    /// rewind and run-ahead: no header, ROM check or payload hash. The preamble
    /// and every range guard still apply, and a refusal leaves the machine
    /// untouched.
    pub fn load_state_payload(&mut self, payload: &[u8]) -> bool {
        self.state_refusal.start();
        self.state_refusal.note("");
        if payload.is_empty() {
            self.state_refusal.refuse(&state_error_kind("empty DS state payload", StateRejectKind::Truncated));
            return false;
        }
        self.apply_checked(payload)
    }

    /// A payload this machine took itself (a rewind ring's, run-ahead's
    /// snapshot), applied without a backup walk first (half the cost: the
    /// backup is for a refusal a payload of this build and game never meets). False (the machine
    /// part-applied) only if it is refused anyway. `as_new` = false keeps the
    /// save chips' dirty flags and HD 3D's history.
    pub fn load_own_payload(&mut self, payload: &[u8], as_new: bool) -> bool {
        self.state_refusal.start();
        self.state_refusal.note("");
        if payload.is_empty() {
            return false;
        }
        let dirty = self.cart.backup.dirty;
        let dirty2 = self.slot2.slot2_save_dirty();
        if let Err(e) = self.apply_new(payload, as_new) {
            self.state_refusal.refuse(&state_error_kind(&e.msg, StateRejectKind::Corrupt));
            return false;
        }
        if !as_new {
            self.cart.backup.dirty = dirty;
            self.slot2.slot2_set_save_dirty(dirty2);
        }
        true
    }

    /// Validate and apply a state image (plain or packed). False on refusal,
    /// the machine untouched; `state_refusal` says why.
    pub fn load_state_bytes(&mut self, data: &[u8]) -> bool {
        self.state_refusal.start();
        self.state_refusal.note("");
        let parsed = (|| -> Result<Vec<u8>, StateError> {
            let img = unpack_state(data)?;
            let sp = parse_state_payload(
                &img,
                CoreKind::Nds,
                rom_identity(&self.cart.rom),
                self.cart.rom.len() as u32,
                "DS state",
                &[],
                WholeRom::default(),
            )?;
            if sp.rev != NDS_PAYLOAD_VERSION {
                // no older DS revision exists to migrate from yet
                return Err(state_error_kind(
                    &format!("DS state payload revision {} is not this build's ({})", sp.rev, NDS_PAYLOAD_VERSION),
                    StateRejectKind::Incompatible,
                ));
            }
            if sp.payload.is_empty() {
                return Err(state_error("DS state payload is empty"));
            }
            Ok(sp.payload)
        })();
        let payload = match parsed {
            Ok(p) => p,
            Err(e) => {
                self.state_refusal.refuse(&e);
                return false;
            }
        };
        self.apply_checked(&payload)
    }

    /// `load_state_bytes` for bytes. NDS_SPLIT.md's runner form; Nim's
    /// never raises, so this is always `Ok`.
    pub fn load_state(&mut self, data: &[u8]) -> Result<bool, StateError> {
        Ok(self.load_state_bytes(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Nim build's `fnv1a(state_layout(n)) or 1` (ndsrun --state-layout).
    const NIM_LAYOUT_HASH: u32 = 1442393713;

    #[test]
    fn layout_hash_is_nims() {
        let mut n = Box::new(Nds::default());
        let text = n.state_layout();
        let h = fnv1a(text.as_bytes()) | 1;
        assert_eq!(h, NIM_LAYOUT_HASH, "layout differs from Nim's:\n{text}");
    }

    /// The names a walker visits at its own level.
    fn visited<E>(x: &mut E, f: WalkFn<E>) -> Vec<String> {
        let mut l = Io::layout();
        f(&mut l, x).unwrap();
        l.text.lines().filter(|s| !s.starts_with(' ')).map(|s| s.split(':').next().unwrap().to_string()).collect()
    }

    fn expected(fields: &[&str], skip: &[&str]) -> Vec<String> {
        fields.iter().filter(|f| !skip.contains(f)).map(|f| f.to_string()).collect()
    }

    macro_rules! covers {
        ($t:ty, $f:expr, $skip:expr) => {{
            let mut x = <$t>::default();
            assert_eq!(visited(&mut x, $f), expected(<$t>::FIELDS, $skip), "{}", stringify!($t));
        }};
    }

    #[test]
    fn walkers_cover_every_field() {
        let mut n = Box::new(Nds::default());
        assert_eq!(visited(&mut *n, walk_nds), expected(Nds::FIELDS, NDS_SKIP));
        covers!(Cp15, walk_cp15, NO_SKIP);
        covers!(SlotTiming, walk_slot_timing, NO_SKIP);
        covers!(ArmCpu, walk_arm_cpu, CPU_SKIP);
        covers!(TagCache, walk_tag_cache, NO_SKIP);
        covers!(DcLine, walk_dc_line, NO_SKIP);
        covers!(IcLine, walk_ic_line, NO_SKIP);
        covers!(MemTiming, walk_mem_timing, TIMING_SKIP);
        covers!(DispStat, walk_disp_stat, NO_SKIP);
        covers!(Gpu, walk_gpu, GPU_SKIP);
        covers!(Vram, walk_vram, VRAM_SKIP);
        covers!(IrqCtl, walk_irq_ctl, NO_SKIP);
        covers!(Timers, walk_timers, TIMERS_SKIP);
        covers!(DmaChannel, walk_dma_channel, NO_SKIP);
        covers!(Dma, walk_dma, DMA_SKIP);
        covers!(IpcEnd, walk_ipc_end, IPC_END_SKIP);
        covers!(Ipc, walk_ipc, IPC_SKIP);
        covers!(DivSqrt, walk_divsqrt, DIVSQRT_SKIP);
        covers!(Input, walk_input, NO_SKIP);
        covers!(Spi, walk_spi, SPI_SKIP);
        covers!(GbaCart, walk_gba_cart, SLOT2_SKIP);
        covers!(RumblePak, walk_rumble_pak, NO_SKIP);
        covers!(ExpansionPak, walk_expansion_pak, NO_SKIP);
        covers!(SpuChannel, walk_spu_channel, NO_SKIP);
        covers!(SpuCapture, walk_spu_capture, NO_SKIP);
        covers!(Spu, walk_spu, SPU_SKIP);
        covers!(Rtc, walk_rtc, RTC_SKIP);
        covers!(AirFrame, walk_air_frame, NO_SKIP);
        covers!(RxSlot, walk_rx_slot, NO_SKIP);
        covers!(Wifi, walk_wifi, WIFI_SKIP);
        covers!(Backup, walk_backup, BACKUP_SKIP);
        covers!(Engine2D, walk_engine2d, ENGINE_SKIP);
        covers!(Key2, walk_key2, NO_SKIP);
        covers!(Cart, walk_cart, CART_SKIP);
        covers!(Mic, walk_mic, MIC_SKIP);
        covers!(Pending, walk_pending, NO_SKIP);
        covers!(NdsScheduler, walk_scheduler, NO_SKIP);
        covers!(FifoEntry, walk_fifo_entry, NO_SKIP);
        covers!(Polygon, walk_polygon, NO_SKIP);
        covers!(Vertex, walk_vertex, NO_SKIP);
        covers!(Gpu3d, walk_gpu3d, GPU3D_SKIP);
        covers!(Geometry, walk_geometry, GEO_SKIP);
        // RendererOf is not an nds_struct: its fields by hand (types.rs order)
        let ren_fields = [
            "color",
            "px",
            "regs",
            "tex_pages",
            "pal_pages",
            "zero_page",
            "mixed",
            "order",
            "line_cost",
            "tc_gen",
            "tc_pool",
            "tc_used",
            "tc_index",
            "rdlines",
            "underflow",
        ];
        let mut r = Renderer::default();
        assert_eq!(visited(&mut r, walk_renderer), expected(&ren_fields, RENDER_SKIP));
    }

    #[test]
    fn elem_bytes_match_nims_zero_elements() {
        assert_eq!(elem_bytes(walk_pending), 12);
        assert_eq!(elem_bytes(walk_fifo_entry), 13);
        assert_eq!(elem_bytes(walk_polygon), 29);
        assert_eq!(elem_bytes(walk_vertex), 48);
        assert_eq!(elem_bytes(walk_rx_slot), 18); // f nil: its present flag only
    }

    #[test]
    fn machine_round_trips() {
        let mut n = Box::new(Nds::default());
        n.wifi = Wifi::new();
        n.sched.events.push(Pending { at: 5, kind: evWifi });
        n.gpu3d.polys.push(Polygon { first: 0, count: 3, ..Polygon::default() });
        n.gpu3d.verts = vec![Vertex { x: 0x1234_5678, ..Vertex::default() }; 3];
        n.ipc.q[1].push_back(0xDEAD_BEEF);
        n.wifi.tx_frame = Some(Arc::new(AirFrame { bytes: vec![1, 2, 3], serial: 7, ..AirFrame::default() }));
        for aligned in [false, true] {
            // Nim's aligned payload cannot carry a frame being received: the
            // planes are cut to the zero element's 18 bytes (as in Nim).
            n.wifi.rx.clear();
            if !aligned {
                let f = Arc::new(AirFrame { bytes: vec![9; 30], ..AirFrame::default() });
                n.wifi.rx.push(RxSlot { f, ..RxSlot::default() });
            }
            let mut s = Io::saver_cap(1 << 20);
            s.aligned = aligned;
            io_machine(&mut s, &mut n).unwrap();
            s.buf.truncate(s.pos);
            let mut m = Box::new(Nds::default());
            let mut l = Io::loader(&s.buf);
            l.aligned = aligned;
            io_machine(&mut l, &mut m).unwrap();
            assert_eq!(l.pos, s.buf.len());
            let mut s2 = Io::saver_cap(1 << 20);
            s2.aligned = aligned;
            io_machine(&mut s2, &mut m).unwrap();
            s2.buf.truncate(s2.pos);
            assert_eq!(s.buf, s2.buf);
        }
    }
}
