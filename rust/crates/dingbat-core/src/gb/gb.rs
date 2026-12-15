//! gb.nim's procs and const tables.

use super::*;

use crate::common::cheats::{CheatEngine, CheatPlatform, MemHooks};

// ==================== FETCHER ORDER ====================

/// Nim `array[-5 .. 23, FetchStage]`: index with `(step + 5) as usize`.
pub const FETCHER_ORDER: [FetchStage; 29] = [
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::GetTile,
    FetchStage::Sleep,
    FetchStage::GetTileDataLow,
    FetchStage::Sleep,
    FetchStage::GetTileDataHigh,
    FetchStage::Sleep,
    FetchStage::PushPixel,
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::GetTileDataLow,
    FetchStage::Sleep,
    FetchStage::GetTileDataHigh,
    FetchStage::Sleep,
    FetchStage::PushPixel,
    FetchStage::Sleep,
    FetchStage::GetTile,
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::Sleep,
    FetchStage::GetTileDataHigh,
    FetchStage::Sleep,
    FetchStage::PushPixel,
];
const _: () = assert!(
    WIN_LINE_START_WX - 2 <= 5,
    "WIN_HEAD_ABSORB idles WX - 1 dots; FETCHER_ORDER's negative head must cover it"
);

pub const DMG_COLORS: [u16; 4] = [0x7FFFu16, 0x56B5u16, 0x294Au16, 0x0000u16];

pub const OLD_DMG_COLORS: [u16; 4] = [0x6BDFu16, 0x3ABFu16, 0x35BDu16, 0x2CEFu16];

pub fn dmg_shade(v: u16) -> isize {
    let c = v & 0x7FFFu16;
    for (i, d) in DMG_COLORS.iter().enumerate() {
        if c == *d {
            return i as isize;
        }
    }
    -1
}

// The CGB boot ROM's DMG-compatibility fallback for any cart without a Nintendo
// licensee code, i.e. every homebrew and test ROM (game-boy-test-roms' mealybug
// howto; AGE `ncm*`): BG #FFFFFF #7BFF31 #0063C6 #000000, OBJ #FFFFFF #FF8484
// #943939 #000000. The per-title table is Nintendo's boot ROM data and is not
// reproduced; no test ROM reaches it.
pub const CGB_COMPAT_BG_COLORS: [u16; 4] = [0x7FFFu16, 0x1BEFu16, 0x6180u16, 0x0000u16];
pub const CGB_COMPAT_OBJ_COLORS: [u16; 4] = [0x7FFFu16, 0x421Fu16, 0x1CF2u16, 0x0000u16];

pub const GB_WIDTH: usize = 160;
pub const GB_HEIGHT: usize = 144;
pub const GB_CLOCK_SPEED: isize = 4194304;

pub const GB_APU_BUFFER_SIZE: usize = 256;
pub const GB_SYNC_AHEAD_BYTES: u32 = 4096u32;
pub const GB_SYNC_BACKSTOP_BYTES: u32 = 32768u32;
pub const GB_SAMPLE_RATE: isize = 32768;
pub const GB_SAMPLE_PERIOD: isize = GB_CLOCK_SPEED / GB_SAMPLE_RATE;

// One DAC's share of the output range. Four DACs sum to -4..4 (Pan Docs, Audio
// Details) and the DC blocker emits `mix - cap`: 1/4 clips (a powered-off DAC
// parks at +1, the mean near a rail), 1/8 makes overflow impossible.
pub const GB_MIX_SCALE: f32 = 1.0f32 / 8.0f32;

// Pan Docs NR50: value 0 is a volume of 1 and 7 of 8, and the amplifier never
// mutes a non-silent input: (V+1)/8, not V/7.
pub const GB_MASTER_VOLUME: [f32; 8] = {
    let mut t = [0f32; 8];
    let mut v = 0;
    while v <= 7 {
        t[v] = (((v + 1) as f64 / 8.0) as f32) * GB_MIX_SCALE;
        v += 1;
    }
    t
};

// Output DC blocker: a DAC idles at a rail, so the mix carries a DC offset that
// steps whenever a DAC powers or the panning changes; hardware couples the
// mixer to the jack through a capacitor. Charge per sample
// 0.999958 ** (GB_CLOCK_SPEED / rate): a 28 Hz corner at 32768 Hz.
pub const GB_DC_CHARGE: f32 = 0.994_638_3_f32;
pub const GB_FRAME_SEQ_RATE: isize = 512;
pub const GB_FRAME_SEQ_PERIOD: isize = GB_CLOCK_SPEED / GB_FRAME_SEQ_RATE;

// Several mealybug ROMs rely on the tiles the boot ROM leaves: blank $00, the
// logo $01-$18 and the (R) $19. The logo is decompressed from the cart's own
// header ($104-$133) as the boot ROM does, so a corrupted header logo renders
// corrupted as on hardware.
pub const POST_BOOT_RA_TILE: [u8; 16] =
    [0x3Cu8, 0x00, 0x42, 0x00, 0xB9, 0x00, 0xA5, 0x00, 0xB9, 0x00, 0xA5, 0x00, 0x42, 0x00, 0x3C, 0x00];

pub fn write_boot_logo(rom: &[u8], vram: &mut [u8]) {
    if rom.len() < 0x134 || vram.len() < 400 {
        return;
    }
    fn double_bits(n: u8) -> u8 {
        let mut result = 0u8;
        for i in 0..4 {
            if (n & (1u8 << i)) != 0 {
                result |= 0b11u8 << (i * 2);
            }
        }
        result
    }
    let mut pos = 16usize; // tile $01, byte 0
    for k in 0..48 {
        let v = rom[0x104 + k];
        for nib in [v >> 4, v & 0x0F] {
            let e = double_bits(nib);
            vram[pos] = e;
            pos += 2;
            vram[pos] = e;
            pos += 2;
        }
    }
}

// ==================== PIXEL FIFO HELPERS ====================

impl GbPixelFifo {
    #[inline]
    pub fn fifo_push(&mut self, p: GbPixel) {
        self.data[self.tail] = p;
        self.tail = (self.tail + 1) & 15;
        self.size += 1;
    }

    #[inline]
    pub fn fifo_shift(&mut self) -> GbPixel {
        let result = self.data[self.head];
        self.head = (self.head + 1) & 15;
        self.size -= 1;
        result
    }

    #[inline]
    pub fn fifo_clear(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.size = 0;
    }

    #[inline]
    pub fn fifo_get(&self, idx: usize) -> GbPixel {
        self.data[(self.head + idx) & 15]
    }

    #[inline]
    pub fn fifo_set(&mut self, idx: usize, p: GbPixel) {
        self.data[(self.head + idx) & 15] = p;
    }
}

// ==================== CPU REGISTER ACCESSORS ====================

impl GbCpu {
    #[inline]
    pub fn a(&self) -> u8 {
        (self.af >> 8) as u8
    }
    #[inline]
    pub fn set_a(&mut self, v: u8) {
        self.af = (self.af & 0x00FFu16) | ((v as u16) << 8);
    }
    #[inline]
    pub fn f(&self) -> u8 {
        (self.af & 0xF0) as u8
    }
    #[inline]
    pub fn b(&self) -> u8 {
        (self.bc >> 8) as u8
    }
    #[inline]
    pub fn set_b(&mut self, v: u8) {
        self.bc = (self.bc & 0x00FFu16) | ((v as u16) << 8);
    }
    #[inline]
    pub fn c(&self) -> u8 {
        (self.bc & 0xFF) as u8
    }
    #[inline]
    pub fn set_c(&mut self, v: u8) {
        self.bc = (self.bc & 0xFF00u16) | (v as u16);
    }
    #[inline]
    pub fn d(&self) -> u8 {
        (self.de >> 8) as u8
    }
    #[inline]
    pub fn set_d(&mut self, v: u8) {
        self.de = (self.de & 0x00FFu16) | ((v as u16) << 8);
    }
    #[inline]
    pub fn e(&self) -> u8 {
        (self.de & 0xFF) as u8
    }
    #[inline]
    pub fn set_e(&mut self, v: u8) {
        self.de = (self.de & 0xFF00u16) | (v as u16);
    }
    #[inline]
    pub fn h(&self) -> u8 {
        (self.hl >> 8) as u8
    }
    #[inline]
    pub fn set_h(&mut self, v: u8) {
        self.hl = (self.hl & 0x00FFu16) | ((v as u16) << 8);
    }
    #[inline]
    pub fn l(&self) -> u8 {
        (self.hl & 0xFF) as u8
    }
    #[inline]
    pub fn set_l(&mut self, v: u8) {
        self.hl = (self.hl & 0xFF00u16) | (v as u16);
    }

    // Flags: Z=bit7, N=bit6, H=bit5, C=bit4
    #[inline]
    pub fn fz(&self) -> bool {
        (self.af & 0x0080u16) != 0
    }
    #[inline]
    pub fn set_fz(&mut self, v: bool) {
        if v {
            self.af |= 0x0080u16;
        } else {
            self.af &= !0x0080u16;
        }
    }
    /// Nim `fn` (a Rust keyword).
    #[inline]
    pub fn fn_(&self) -> bool {
        (self.af & 0x0040u16) != 0
    }
    #[inline]
    pub fn set_fn(&mut self, v: bool) {
        if v {
            self.af |= 0x0040u16;
        } else {
            self.af &= !0x0040u16;
        }
    }
    #[inline]
    pub fn fh(&self) -> bool {
        (self.af & 0x0020u16) != 0
    }
    #[inline]
    pub fn set_fh(&mut self, v: bool) {
        if v {
            self.af |= 0x0020u16;
        } else {
            self.af &= !0x0020u16;
        }
    }
    #[inline]
    pub fn fc(&self) -> bool {
        (self.af & 0x0010u16) != 0
    }
    #[inline]
    pub fn set_fc(&mut self, v: bool) {
        if v {
            self.af |= 0x0010u16;
        } else {
            self.af &= !0x0010u16;
        }
    }
}

// ==================== MBC HELPERS (shared) ====================

impl Mbc {
    pub fn mbc_rom_bank_offset(&self, bank_num: usize) -> usize {
        (bank_num * 0x4000) % self.rom.len()
    }
}

pub fn mbc_rom_offset(idx: u16) -> usize {
    (idx - 0x4000) as usize
}

impl Mbc {
    pub fn mbc_ram_bank_offset(&self, bank_num: usize) -> usize {
        if self.ram.is_empty() {
            return 0;
        }
        (bank_num * 0x2000) % self.ram.len()
    }

    // RAM smaller than the window (header code $01, 2 KiB; "PD" ROMs use it) has
    // its high address lines unwired, so the window mirrors it (Pan Docs, MBCs).
    pub fn mbc_ram_offset(&self, idx: u16) -> usize {
        if self.ram.len() >= 0x2000 || self.ram.is_empty() {
            (idx - 0xA000) as usize
        } else {
            (idx - 0xA000) as usize % self.ram.len()
        }
    }
}

pub const RTC_SECOND_CYCLES: isize = 4194304;
pub const MINUTES_PER_DAY: isize = 60 * 24;

/// Deterministic-RTC override for netplay: >= 0 freezes the clock at that
/// unix second; -1 = real, free-running clock. Process-wide, as in Nim.
pub static GB_RTC_NOW_OVERRIDE: crate::common::host::SharedI64 = crate::common::host::SharedI64::new(-1);

pub fn enable_deterministic_gb_rtc(epoch: i64) {
    GB_RTC_NOW_OVERRIDE.set(epoch);
}

#[inline]
pub fn gb_rtc_now() -> i64 {
    let o = GB_RTC_NOW_OVERRIDE.get();
    if o >= 0 { o } else { unix_now() }
}

#[inline]
pub fn gb_rtc_frozen() -> bool {
    GB_RTC_NOW_OVERRIDE.get() >= 0
}

impl Mbc {
    pub fn rtc_halted(&self) -> bool {
        (self.mbc3_ref().rtc_live[4] & 0x40) != 0
    }
}

impl Gb {
    pub fn rtc_schedule_full(&mut self) {
        if gb_rtc_frozen() {
            return;
        }
        self.scheduler.clear(EventType::RtcSecond);
        self.scheduler.schedule_gb(RTC_SECOND_CYCLES, EventType::RtcSecond);
    }

    pub fn rtc_remaining(&mut self) -> isize {
        let s = &self.scheduler;
        for ev in s.events() {
            if ev.kind == EventType::RtcSecond {
                return s.cycles_until(ev);
            }
        }
        RTC_SECOND_CYCLES
    }
}

impl Mbc {
    // Counters roll over at their natural bounds with carry; an out-of-range
    // value (the registers are wider than needed) counts to the register limit
    // and wraps without carrying.
    pub fn rtc_increment(&mut self) {
        let cart = self;
        let cart = cart.mbc3();
        let s = cart.rtc_live[0] & 0x3F;
        if s != 59 {
            cart.rtc_live[0] = if s == 63 { 0u8 } else { s + 1 };
            return;
        }
        cart.rtc_live[0] = 0;
        let m = cart.rtc_live[1] & 0x3F;
        if m != 59 {
            cart.rtc_live[1] = if m == 63 { 0u8 } else { m + 1 };
            return;
        }
        cart.rtc_live[1] = 0;
        let h = cart.rtc_live[2] & 0x1F;
        if h != 23 {
            cart.rtc_live[2] = if h == 31 { 0u8 } else { h + 1 };
            return;
        }
        cart.rtc_live[2] = 0;
        let day = (((cart.rtc_live[4] & 1) as u16) << 8) | (cart.rtc_live[3] as u16);
        let new_day = (day + 1) & 0x1FF;
        cart.rtc_live[3] = (new_day & 0xFF) as u8;
        cart.rtc_live[4] = (cart.rtc_live[4] & 0xC0) | ((new_day >> 8) as u8);
        if day == 511 {
            cart.rtc_live[4] |= 0x80;
        }
    }
}

impl Gb {
    pub fn rtc_tick(&mut self) {
        if gb_rtc_frozen() {
            return;
        }
        self.scheduler.schedule_gb(RTC_SECOND_CYCLES, EventType::RtcSecond);
        self.cartridge.rtc_increment();
    }
}

impl Mbc {
    pub fn rtc_catch_up(&mut self, elapsed: i64) {
        let cart = self;
        if cart.rtc_halted() || elapsed <= 0 {
            return;
        }
        let cart = cart.mbc3();
        let secs = ((cart.rtc_live[0] & 0x3F) as i64) + elapsed;
        cart.rtc_live[0] = (secs % 60) as u8;
        let mins = ((cart.rtc_live[1] & 0x3F) as i64) + secs / 60;
        cart.rtc_live[1] = (mins % 60) as u8;
        let hours = ((cart.rtc_live[2] & 0x1F) as i64) + mins / 60;
        cart.rtc_live[2] = (hours % 24) as u8;
        let days = (((cart.rtc_live[4] & 1) as i64) << 8) + (cart.rtc_live[3] as i64) + hours / 24;
        cart.rtc_live[3] = (days & 0xFF) as u8;
        cart.rtc_live[4] = (cart.rtc_live[4] & 0xC0) | (((days >> 8) & 1) as u8);
        if days > 511 {
            cart.rtc_live[4] |= 0x80;
        }
    }
}

impl Mbc {
    pub fn rtc_footer(&self) -> Vec<u8> {
        let cart = self;
        fn add_u32(s: &mut Vec<u8>, v: u32) {
            for i in 0..4 {
                s.push(((v >> (8 * i)) & 0xFF) as u8);
            }
        }
        let cart = cart.mbc3_ref();
        let mut result: Vec<u8> = Vec::new();
        for i in 0..5 {
            add_u32(&mut result, cart.rtc_live[i] as u32);
        }
        for i in 0..5 {
            add_u32(&mut result, cart.rtc_latched[i] as u32);
        }
        let ts = gb_rtc_now() as u64;
        for i in 0..8 {
            result.push(((ts >> (8 * i)) & 0xFF) as u8);
        }
        result
    }
}

impl Mbc {
    // BGB, mGBA and 64-bit VBA builds write RAM + 48 bytes, old 32-bit VBA
    // RAM + 44. Any other tail is not a clock (typically a download padded to a
    // power of two): an all-zero one reads as "saved January 1970" and walks the
    // day counter through decades. A timestamp before 2000 cannot be a real dump
    // time: the registers stand, the catch-up is skipped.
    pub fn rtc_load_footer(&mut self, data: &[u8]) {
        fn get_u32(data: &[u8], off: usize) -> u32 {
            let mut result = 0u32;
            for i in 0..4 {
                result |= (data[off + i] as u32) << (8 * i);
            }
            result
        }
        let base = self.ram.len();
        let extra = data.len().wrapping_sub(base);
        if extra != 44 && extra != 48 {
            return;
        }
        {
            let c = self.mbc3();
            for i in 0..5 {
                c.rtc_live[i] = (get_u32(data, base + i * 4) & 0xFF) as u8;
            }
            for i in 0..5 {
                c.rtc_latched[i] = (get_u32(data, base + 20 + i * 4) & 0xFF) as u8;
            }
        }
        let mut ts: i64 = get_u32(data, base + 40) as i64;
        if extra == 48 {
            ts |= (get_u32(data, base + 44) as i64) << 32;
        }
        if ts >= 946684800 {
            self.rtc_catch_up(gb_rtc_now() - ts);
        }
    }
}

// HuC3's clock: nibble addresses inside its register window. Only these are
// pinned down; the games use plenty more that nobody has identified.
pub const HUC3_SNAPSHOT: usize = 0x00;
pub const HUC3_CLOCK: usize = 0x10;
// A cartridge dump shows 0x10-0x16 copied across whole.
pub const HUC3_CLOCK_LEN: usize = 7;
pub const HUC3_EVENT: usize = 0x58;
pub const HUC3_DAY_WRAP: isize = 0x1000;

impl Mbc {
    pub fn nyb3(&self, at: usize) -> isize {
        let c = self.huc3_ref();
        (c.regs[at] as isize) | ((c.regs[at + 1] as isize) << 4) | ((c.regs[at + 2] as isize) << 8)
    }

    pub fn set_nyb3(&mut self, at: usize, v: isize) {
        let c = self.huc3();
        c.regs[at] = (v & 0xF) as u8;
        c.regs[at + 1] = ((v >> 4) & 0xF) as u8;
        c.regs[at + 2] = ((v >> 8) & 0xF) as u8;
    }

    pub fn huc3_now_minutes(&self) -> isize {
        self.nyb3(HUC3_CLOCK + 3) * MINUTES_PER_DAY + self.nyb3(HUC3_CLOCK)
    }

    pub fn huc3_advance_minutes(&mut self, count: isize) {
        if count <= 0 {
            return;
        }
        let minutes = self.nyb3(HUC3_CLOCK) + count;
        self.set_nyb3(HUC3_CLOCK, minutes % MINUTES_PER_DAY);
        let days = (self.nyb3(HUC3_CLOCK + 3) + minutes / MINUTES_PER_DAY) % HUC3_DAY_WRAP;
        self.set_nyb3(HUC3_CLOCK + 3, days);
    }

    pub fn huc3_advance_to(&mut self, now: i64) {
        let elapsed = now / 60 - self.huc3_ref().last_second / 60;
        if elapsed <= 0 {
            return;
        }
        self.huc3().last_second += elapsed * 60;
        self.huc3_advance_minutes(core::cmp::min(elapsed, (HUC3_DAY_WRAP * MINUTES_PER_DAY) as i64) as isize);
    }
}

impl Gb {
    pub fn huc3_rtc_schedule(&mut self) {
        if gb_rtc_frozen() {
            return;
        }
        self.scheduler.clear(EventType::RtcSecond);
        self.scheduler.schedule_gb(RTC_SECOND_CYCLES, EventType::RtcSecond);
    }

    pub fn huc3_rtc_tick(&mut self) {
        if gb_rtc_frozen() {
            return;
        }
        self.scheduler.schedule_gb(RTC_SECOND_CYCLES, EventType::RtcSecond);
        let now = self.cartridge.huc3_ref().last_second + 1;
        self.cartridge.huc3_advance_to(now);
    }
}

// dingbat's own layout: the whole 256-nibble window is the state, and no other
// emulator keeps it whole.
pub const HUC3_FOOTER_LEN: usize = 8 + 128;

impl Mbc {
    pub fn huc3_footer(&self) -> Vec<u8> {
        let cart = self;
        let cart = cart.huc3_ref();
        let mut result: Vec<u8> = Vec::with_capacity(HUC3_FOOTER_LEN);
        let ts = cart.last_second as u64;
        for i in 0..8 {
            result.push(((ts >> (8 * i)) & 0xFF) as u8);
        }
        for i in 0..128 {
            result.push(cart.regs[i * 2] | (cart.regs[i * 2 + 1] << 4));
        }
        result
    }
}

impl Mbc {
    pub fn huc3_load_footer(&mut self, data: &[u8]) {
        let base = self.ram.len();
        if data.len().wrapping_sub(base) != HUC3_FOOTER_LEN {
            return;
        }
        let mut ts: i64 = 0;
        for i in 0..8 {
            ts |= (data[base + i] as i64) << (8 * i);
        }
        {
            let c = self.huc3();
            for i in 0..128 {
                let b = data[base + 8 + i];
                c.regs[i * 2] = b & 0x0F;
                c.regs[i * 2 + 1] = b >> 4;
            }
            c.last_second = ts;
        }
        let now = gb_rtc_now();
        if ts > now {
            self.huc3().last_second = now;
        } else {
            self.huc3_advance_to(now);
        }
    }
}

// TAMA5's clock (TC8521AM): four pages of thirteen 4-bit registers plus three
// shared, from endrift's tables (gbdev thread
// https://gbdev.gg8.se/forums/viewtopic.php?id=469, post #1). Page 0 timer:
// sec, min, hour (1s, 10s), weekday, day, month, year (1s, 10s); page 1 alarm:
// the same fields where an alarm has one, A = 24-hour mode, B = leap-year
// counter; pages 2-3 free RAM. Unwired bits read as zero (TAMA5_RTC_MASK).

pub const TAMA5_RTC_MASK: [[u8; 13]; 4] = [
    [0xFu8, 0x7, 0xF, 0x7, 0xF, 0x3, 0x7, 0xF, 0x3, 0xF, 0x1, 0xF, 0xF],
    [0x0u8, 0x0, 0xF, 0x7, 0xF, 0x3, 0x7, 0xF, 0x3, 0x0, 0x1, 0x3, 0x0],
    [0xFu8, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF],
    [0xFu8, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF],
];

pub const TAMA5_MAX_CATCHUP_DAYS: isize = 4000;

impl Mbc {
    pub fn tama5_24h(&self) -> bool {
        (self.tama5_ref().rtc_pages[1][0x0A] & 1) != 0
    }

    pub fn tama5_get_minutes(&self) -> isize {
        let c = self.tama5_ref();
        (c.rtc_pages[0][3] as isize) * 10 + (c.rtc_pages[0][2] as isize)
    }

    pub fn tama5_set_minutes(&mut self, v: isize) {
        let c = self.tama5();
        c.rtc_pages[0][3] = ((v / 10) & 0x7) as u8;
        c.rtc_pages[0][2] = (v % 10) as u8;
    }

    pub fn tama5_get_hours(&self) -> isize {
        let c = self.tama5_ref();
        (c.rtc_pages[0][5] as isize) * 10 + (c.rtc_pages[0][4] as isize)
    }

    pub fn tama5_set_hours(&mut self, v: isize) {
        let c = self.tama5();
        c.rtc_pages[0][5] = ((v / 10) & 0x3) as u8;
        c.rtc_pages[0][4] = (v % 10) as u8;
    }

    // 12-hour mode: bit 1 of the tens digit is PM, bit 0 the digit (endrift).
    pub fn tama5_hour24(&self) -> isize {
        let t = self.tama5_ref().rtc_pages[0];
        if self.tama5_24h() {
            (((t[5] & 3) as isize) * 10 + (t[4] as isize)) % 24
        } else {
            let h12 = ((t[5] & 1) as isize) * 10 + (t[4] as isize);
            ((h12 % 12) + (if (t[5] & 2) != 0 { 12 } else { 0 })) % 24
        }
    }

    pub fn tama5_set_hour24(&mut self, h: isize) {
        if self.tama5_24h() {
            let c = self.tama5();
            c.rtc_pages[0][5] = ((h / 10) & 3) as u8;
            c.rtc_pages[0][4] = (h % 10) as u8;
        } else {
            let c = self.tama5();
            let mut h12 = h % 12;
            if h12 == 0 {
                h12 = 12;
            }
            c.rtc_pages[0][5] = ((h12 / 10) | (if h >= 12 { 2 } else { 0 })) as u8;
            c.rtc_pages[0][4] = (h12 % 10) as u8;
        }
    }
}

// The year is a leap year when the alarm page's 2-bit counter is 0 (endrift),
// separate from the year so year 00 can still be common, as 2100 will be.
pub fn tama5_days_in_month(month: isize, leap_counter: isize) -> isize {
    match month {
        2 => {
            if leap_counter == 0 {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Mbc {
    pub fn tama5_advance(&mut self, seconds: i64) {
        if seconds <= 0 {
            return;
        }
        let total = {
            let c = self.tama5_ref();
            ((c.rtc_pages[0][1] as isize) * 10 + (c.rtc_pages[0][0] as isize)) as i64
        } + (self.tama5_get_minutes() as i64) * 60
            + (self.tama5_hour24() as i64) * 3600
            + seconds;
        let mut days = core::cmp::min(total / 86400, TAMA5_MAX_CATCHUP_DAYS as i64) as isize;
        let tod = (total % 86400) as isize;

        {
            let c = self.tama5();
            c.rtc_pages[0][0] = ((tod % 60) % 10) as u8;
            c.rtc_pages[0][1] = ((tod % 60) / 10) as u8;
        }
        self.tama5_set_minutes((tod / 60) % 60);
        self.tama5_set_hour24(tod / 3600);
        if days <= 0 {
            return;
        }

        let c = self.tama5();
        let mut dow = (c.rtc_pages[0][6] as isize) % 7;
        let mut day = core::cmp::max((c.rtc_pages[0][8] as isize) * 10 + (c.rtc_pages[0][7] as isize), 1);
        let mut month = ((c.rtc_pages[0][0x0A] as isize) * 10 + (c.rtc_pages[0][9] as isize)).clamp(1, 12);
        let mut year = (c.rtc_pages[0][0x0C] as isize) * 10 + (c.rtc_pages[0][0x0B] as isize);
        let mut leap = (c.rtc_pages[1][0x0B] & 3) as isize;
        while days > 0 {
            days -= 1;
            day += 1;
            dow = (dow + 1) % 7;
            if day > tama5_days_in_month(month, leap) {
                day = 1;
                month += 1;
                if month > 12 {
                    month = 1;
                    year = (year + 1) % 100;
                    // Unpublished what the chip does with the counter on
                    // rollover; counting it keeps "0 means leap" meaningful.
                    leap = (leap + 1) & 3;
                }
            }
        }
        c.rtc_pages[0][6] = dow as u8;
        c.rtc_pages[0][7] = (day % 10) as u8;
        c.rtc_pages[0][8] = (day / 10) as u8;
        c.rtc_pages[0][9] = (month % 10) as u8;
        c.rtc_pages[0][0x0A] = (month / 10) as u8;
        c.rtc_pages[0][0x0B] = (year % 10) as u8;
        c.rtc_pages[0][0x0C] = (year / 10) as u8;
        c.rtc_pages[1][0x0B] = leap as u8;
    }
}

/// Nim's `utc(fromUnix(t))` from std/times, cut down to the fields
/// tama5_seed_clock reads. `weekday` is Nim's `ord(WeekDay)` (Monday = 0),
/// `month` is `ord(Month)` (January = 1).
#[derive(Clone, Copy, Default)]
pub struct UtcTime {
    pub second: isize,
    pub minute: isize,
    pub hour: isize,
    pub monthday: isize,
    pub month: isize,
    pub year: isize,
    pub weekday: isize,
}

pub fn utc_from_unix(t: i64) -> UtcTime {
    let days = t.div_euclid(86400);
    let secs = t.rem_euclid(86400);
    // 1970-01-01 was a Thursday (Nim ord 3)
    let weekday = (days + 3).rem_euclid(7);
    // days -> civil date, proleptic Gregorian
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (if m <= 2 { 1 } else { 0 });
    UtcTime {
        second: (secs % 60) as isize,
        minute: ((secs / 60) % 60) as isize,
        hour: (secs / 3600) as isize,
        monthday: d as isize,
        month: m as isize,
        year: y as isize,
        weekday: weekday as isize,
    }
}

impl Mbc {
    // No battery file: the TC8521AM runs off its own cell, so a cartridge always
    // has some time in it. UTC, so the deterministic-RTC override gives both
    // netplay peers the same answer.
    pub fn tama5_seed_clock(&mut self) {
        let now = utc_from_unix(gb_rtc_now());
        self.tama5().rtc_pages[1][0x0A] = 1;
        self.tama5_set_hour24(now.hour);
        self.tama5_set_minutes(now.minute);
        let c = self.tama5();
        c.rtc_pages[0][0] = (now.second % 10) as u8;
        c.rtc_pages[0][1] = (now.second / 10) as u8;
        c.rtc_pages[0][6] = (now.weekday % 7) as u8;
        c.rtc_pages[0][7] = (now.monthday % 10) as u8;
        c.rtc_pages[0][8] = (now.monthday / 10) as u8;
        c.rtc_pages[0][9] = (now.month % 10) as u8;
        c.rtc_pages[0][0x0A] = (now.month / 10) as u8;
        c.rtc_pages[0][0x0B] = ((now.year % 100) % 10) as u8;
        c.rtc_pages[0][0x0C] = ((now.year % 100) / 10) as u8;
        c.rtc_pages[1][0x0B] = (now.year % 4) as u8;
        c.last_second = gb_rtc_now();
    }
}

impl Gb {
    pub fn tama5_rtc_schedule(&mut self) {
        if gb_rtc_frozen() {
            return;
        }
        self.scheduler.clear(EventType::RtcSecond);
        self.scheduler.schedule_gb(RTC_SECOND_CYCLES, EventType::RtcSecond);
    }

    pub fn tama5_rtc_tick(&mut self) {
        if gb_rtc_frozen() {
            return;
        }
        self.scheduler.schedule_gb(RTC_SECOND_CYCLES, EventType::RtcSecond);
        // PAGE bit 3 is TIMER ENABLE (endrift): clear, as a cartridge powers
        // up until the game issues TAMA6 command 0x41, the counters stand still.
        if (self.cartridge.tama5_ref().page_reg & 0x08) != 0 {
            self.cartridge.tama5_advance(1);
            self.cartridge.ram_dirty = true;
        }
        self.cartridge.tama5().last_second += 1;
    }
}

// FlashGBX (a cartridge reader) and mGBA write a TAMA5 .sav as 32 bytes of SRAM,
// four pages of sixteen nibbles packed low nibble first, then a 64-bit
// little-endian unix timestamp. No document specifies it; matching them lets a
// save move between dingbat, mGBA and a real cartridge.
pub const TAMA5_FOOTER_LEN: usize = 4 * 8 + 8;

impl Mbc {
    pub fn tama5_page_nibble(&self, page: usize, reg: usize) -> u8 {
        let c = self.tama5_ref();
        if reg <= 0x0C {
            c.rtc_pages[page][reg]
        } else if reg == 0x0D {
            c.page_reg & 0x0F
        } else {
            0u8
        }
    }

    pub fn tama5_footer(&self) -> Vec<u8> {
        let mut result: Vec<u8> = Vec::with_capacity(TAMA5_FOOTER_LEN);
        for p in 0..4 {
            for i in 0..8 {
                result.push(self.tama5_page_nibble(p, i * 2) | (self.tama5_page_nibble(p, i * 2 + 1) << 4));
            }
        }
        let ts = self.tama5_ref().last_second as u64;
        for i in 0..8 {
            result.push(((ts >> (8 * i)) & 0xFF) as u8);
        }
        result
    }

    pub fn tama5_load_footer(&mut self, data: &[u8]) {
        let base = self.ram.len();
        if data.len().wrapping_sub(base) != TAMA5_FOOTER_LEN {
            return;
        }
        {
            let c = self.tama5();
            for p in 0..4usize {
                for i in 0..8usize {
                    let b = data[base + p * 8 + i];
                    if i * 2 <= 0x0C {
                        c.rtc_pages[p][i * 2] = b & 0x0F;
                    }
                    if i * 2 < 0x0C {
                        c.rtc_pages[p][i * 2 + 1] = b >> 4;
                    }
                    if i * 2 + 1 == 0x0D && p == 0 {
                        c.page_reg = b >> 4;
                    }
                }
            }
        }
        let mut ts: i64 = 0;
        for i in 0..8 {
            ts |= (data[base + 32 + i] as i64) << (8 * i);
        }
        let now = gb_rtc_now();
        if ts <= 0 || ts > now {
            self.tama5().last_second = now;
        } else {
            self.tama5().last_second = now;
            if (self.tama5_ref().page_reg & 0x08) != 0 {
                self.tama5_advance(now - ts);
            }
        }
    }
}

// dingbat's own layout (the flash is what the game downloaded); no other
// emulator implements MBC6.
pub const MBC6_FOOTER_LEN: usize = 0x100000 + 0x100 + 1;

impl Mbc {
    pub fn mbc6_footer(&self) -> Vec<u8> {
        let cart = self;
        let cart = cart.mbc6_ref();
        let mut result: Vec<u8> = Vec::with_capacity(MBC6_FOOTER_LEN);
        for b in cart.flash.iter() {
            result.push(*b);
        }
        for b in cart.flash_hidden.iter() {
            result.push(*b);
        }
        result.push(if cart.flash_sector0_protected { 1 } else { 0 });
        result
    }
}

impl Mbc {
    pub fn mbc6_load_footer(&mut self, data: &[u8]) {
        let base = self.ram.len();
        if data.len().wrapping_sub(base) != MBC6_FOOTER_LEN {
            return;
        }
        let c = self.mbc6();
        let (nf, nh) = (c.flash.len(), c.flash_hidden.len());
        c.flash.copy_from_slice(&data[base..base + nf]);
        c.flash_hidden.copy_from_slice(&data[base + nf..base + nf + nh]);
        c.flash_sector0_protected = data[base + c.flash.len() + c.flash_hidden.len()] != 0;
    }

    pub fn mbc_save(&mut self) {
        if self.ram_dirty && self.has_battery && !self.sav_path.is_empty() && !self.ram.is_empty() {
            let mut data = self.ram.clone();
            if matches!(&self.kind, MbcKind::Mbc3(m) if m.has_rtc) {
                data.extend_from_slice(&self.rtc_footer());
            } else if matches!(self.kind, MbcKind::Huc3(_)) {
                data.extend_from_slice(&self.huc3_footer());
            } else if matches!(self.kind, MbcKind::Tama5(_)) {
                data.extend_from_slice(&self.tama5_footer());
            } else if matches!(self.kind, MbcKind::Mbc6(_)) {
                data.extend_from_slice(&self.mbc6_footer());
            }
            // Never a half-written file: see gba storage.nim write_save.
            match crate::common::atomicfile::write_save_file(&self.sav_path, &data, true) {
                Ok(()) => {
                    self.ram_dirty = false;
                    self.save_error = String::new();
                }
                Err(e) => {
                    if self.save_error.is_empty() {
                        self.save_error_new = true;
                        echo!("Failed to write save file: {}", self.sav_path);
                    }
                    self.save_error = e.to_string();
                }
            }
        }
    }

    /// Returns the I/O error.
    pub fn mbc_load(&mut self) -> std::io::Result<()> {
        if self.has_battery && !self.sav_path.is_empty() && std::path::Path::new(&self.sav_path).is_file() {
            let data = std::fs::read(&self.sav_path)?;
            let n = data.len().min(self.ram.len());
            self.ram[..n].copy_from_slice(&data[..n]);
            if matches!(&self.kind, MbcKind::Mbc3(m) if m.has_rtc) {
                self.rtc_load_footer(&data);
            } else if matches!(self.kind, MbcKind::Huc3(_)) {
                self.huc3_load_footer(&data);
            } else if matches!(self.kind, MbcKind::Tama5(_)) {
                self.tama5_load_footer(&data);
            } else if matches!(self.kind, MbcKind::Mbc6(_)) {
                self.mbc6_load_footer(&data);
            }
        }
        Ok(())
    }
}

impl Gb {
    #[inline]
    pub fn gb_mixer_latency(&mut self) -> i32 {
        if self.cgb_enabled && !self.quirks.mixer_write_immediate { CGB_MIXER_LATENCY as i32 } else { 0i32 }
    }

    #[inline]
    pub fn gb_lcdc_mixer_latency(&mut self) -> i32 {
        if self.cgb_enabled { CGB_LCDC_MIXER_LATENCY as i32 } else { 0i32 }
    }

    // ==================== MACHINE GLUE (gb.nim, between and after the includes) ====================

    #[inline]
    pub fn gb_sync_cgb_native(&mut self) {
        // Nim's `gb.memory != nil` is always true here; a machine before
        // post_init has the default memory, whose empty boot ROM gives the nil answer.
        self.cgb_native = self.cgb_enabled && (self.cgb_flag != CgbFlag::None || !self.memory.bootrom.is_empty());
        // The boot ROM copies a bit-7 header byte to KEY0; bit 3 wins over bit 2.
        self.cgb_ext_io = self.cgb_native || (self.cgb_enabled && (self.cartridge.rom[0x0143] & 0x88u8) == 0x88u8);
    }

    /// Nim template `fifo_sync`.
    #[inline(always)]
    pub fn fifo_sync(&mut self) {
        if self.ppu.lazy_end != 0 {
            self.fifo_lazy_sync();
        }
    }
}

knob!(GB_IDLE_SKIP: isize = 1);

/// Nim `set[EventType]`: bit = ordinal.
pub const GB_APU_EVENTS: u64 = (1u64 << (EventType::ApuFrameSeq as u64))
    | (1u64 << (EventType::ApuSample as u64))
    | (1u64 << (EventType::ApuChannel1 as u64))
    | (1u64 << (EventType::ApuChannel2 as u64))
    | (1u64 << (EventType::ApuChannel3 as u64))
    | (1u64 << (EventType::ApuChannel4 as u64));

// The single-instruction test build (tests/singlestep_test.nim): the CPU's
// reads and writes go to a flat 64 KB test bus instead of the memory map.
// The M-cycle is still ticked, so the driver can place each access in it.
#[cfg(feature = "cpu_testbus")]
thread_local! {
    // the driver's machine global (gbref) is the hooks' first parameter.
    pub static GB_TESTBUS_READ: core::cell::Cell<Option<fn(&mut Gb, u16) -> u8>> = const { core::cell::Cell::new(None) };
    pub static GB_TESTBUS_WRITE: core::cell::Cell<Option<fn(&mut Gb, u16, u8)>> = const { core::cell::Cell::new(None) };
}

// ==================== HARDWARE REVISION ====================

// Nim `const GB_UNUSABLE_ZERO = defined(gb_unusable_zero)`; a knob here,
// so the control arm stays reachable (DINGBAT_GB_UNUSABLE_ZERO=1).
knob!(GB_UNUSABLE_ZERO: bool = false);

pub fn gb_quirks_for(rev: GbRevision) -> GbQuirks {
    GbQuirks {
        length_clock_any_nrx4: matches!(rev, GbRevision::Cgb0 | GbRevision::CgbAb),
        mixer_write_immediate: matches!(rev, GbRevision::CgbD | GbRevision::CgbE),
        wx_write_late: rev == GbRevision::Agb,
        scy_fetch_latch: matches!(rev, GbRevision::CgbD | GbRevision::CgbE | GbRevision::Agb),
        pcm_read_edge_zero: matches!(rev, GbRevision::Cgb0 | GbRevision::CgbAb | GbRevision::CgbC),
        cgb_c_or_older: matches!(rev, GbRevision::Cgb0 | GbRevision::CgbAb | GbRevision::CgbC),
        square_reload_halftick: matches!(rev, GbRevision::CgbD | GbRevision::CgbE),
        lyc_compare_hold: matches!(rev, GbRevision::CgbD | GbRevision::CgbE | GbRevision::Agb),
        oam_read_open_late: rev == GbRevision::CgbE,
        spsw_div_mid_taps_slow: rev == GbRevision::CgbE,
        spsw_irq_leaf_hold_short: rev == GbRevision::CgbE,
        spsw_apu_rephase_2mhz: rev == GbRevision::CgbE,
        env_clock_ds_late: rev == GbRevision::CgbE,
        ly_read_edge_late: matches!(rev, GbRevision::CgbD | GbRevision::CgbE | GbRevision::Agb),
        m1_end_no_mode0: matches!(rev, GbRevision::CgbD | GbRevision::CgbE | GbRevision::Agb),
        unusable_region: if GB_UNUSABLE_ZERO {
            GbUnusableRegion::Zero
        } else {
            match rev {
                GbRevision::Cgb0 | GbRevision::CgbAb | GbRevision::CgbC => GbUnusableRegion::RamMasked,
                GbRevision::CgbD => GbUnusableRegion::RamPlain,
                GbRevision::CgbE | GbRevision::Agb => GbUnusableRegion::NibbleEcho,
                GbRevision::Dmg0 | GbRevision::DmgAbc | GbRevision::Mgb | GbRevision::Sgb | GbRevision::Sgb2 => {
                    GbUnusableRegion::Zero
                }
            }
        },
    }
}

pub fn gb_boot_model_for(rev: GbRevision) -> GbBootModel {
    match rev {
        GbRevision::Dmg0 => GbBootModel::Dmg0,
        GbRevision::DmgAbc => GbBootModel::DmgAbc,
        GbRevision::Mgb => GbBootModel::Mgb,
        GbRevision::Sgb => GbBootModel::Sgb,
        GbRevision::Sgb2 => GbBootModel::Sgb2,
        GbRevision::Cgb0 => GbBootModel::Cgb0,
        GbRevision::CgbAb | GbRevision::CgbC | GbRevision::CgbD | GbRevision::CgbE => GbBootModel::CgbAbcde,
        GbRevision::Agb => GbBootModel::Agb,
    }
}

impl Gb {
    pub fn gb_set_revision(&mut self, rev: GbRevision) {
        self.revision = rev;
        self.boot_model = gb_boot_model_for(rev);
        self.quirks = gb_quirks_for(rev);
    }
}

pub fn gb_revision_from_name(name: &str) -> (GbRevision, bool) {
    match name.to_ascii_lowercase().as_str() {
        "dmg0" => (GbRevision::Dmg0, true),
        "dmg" | "dmga" | "dmgb" | "dmgc" | "dmgabc" | "dmgabcmgb" => (GbRevision::DmgAbc, true),
        "mgb" => (GbRevision::Mgb, true),
        "sgb" | "s" => (GbRevision::Sgb, true),
        "sgb2" => (GbRevision::Sgb2, true),
        "cgb0" => (GbRevision::Cgb0, true),
        "cgb0b" | "cgba" | "cgbab" | "cgbb" => (GbRevision::CgbAb, true),
        "cgbc" | "cgb0bc" | "cgbbc" => (GbRevision::CgbC, true),
        "cgbd" | "cgbcd" => (GbRevision::CgbD, true),
        "cgb" | "cgbe" | "cgbde" | "cgbcde" | "cgbabcde" | "c" => (GbRevision::CgbE, true),
        "agb" | "ags" | "a" => (GbRevision::Agb, true),
        _ => (GbRevision::CgbE, false),
    }
}

// ==================== NEW_GB + POST_INIT ====================

// force_cgb runs a DMG-flagged cart in CGB mode, as a Game Boy Color does
// (mooneye misc/ asserts it). force_dmg runs a CGB-flagged cart as a DMG, which
// no console does but gambatte's suite needs (the runner picks the device).
pub fn new_gb(
    bootrom_path: &str,
    rom_path: &str,
    headless: bool,
    run_bios: bool,
    force_cgb: bool,
    force_dmg: bool,
) -> std::io::Result<Box<Gb>> {
    let cartridge = load_cartridge(rom_path)?;
    // A boot ROM only implies CGB mode when it *is* a CGB boot ROM: the DMG one
    // is 256 bytes, the CGB one 0x900.
    let cgb_bootrom = !bootrom_path.is_empty()
        && run_bios
        && std::path::Path::new(bootrom_path).is_file()
        && std::fs::metadata(bootrom_path)?.len() > 0x100;
    Ok(new_gb_from_cartridge(cartridge, bootrom_path, rom_path, headless, run_bios, force_cgb, force_dmg, cgb_bootrom))
}

/// `new_gb` for a host with no file system (web):
/// the ROM and boot ROM arrive as bytes. The cartridge has no `.sav` path (the
/// host keeps saves). The boot ROM goes into `gb.memory.bootrom`, which
/// `post_init` keeps (see there) because `bootrom_path` is empty.
pub fn new_gb_from_bytes(
    rom: Vec<u8>,
    bootrom: Option<Vec<u8>>,
    headless: bool,
    run_bios: bool,
    force_cgb: bool,
    force_dmg: bool,
) -> std::io::Result<Box<Gb>> {
    // Without a `.sav` path the cartridge does no I/O: it fails only on a ROM
    // too large for any mapper.
    let cartridge = load_cartridge_bytes(rom, "")?;
    let cgb_bootrom = run_bios && bootrom.as_ref().is_some_and(|b| b.len() > 0x100);
    let mut gb = new_gb_from_cartridge(cartridge, "", "", headless, run_bios, force_cgb, force_dmg, cgb_bootrom);
    if run_bios && let Some(b) = bootrom {
        gb.memory.bootrom = b;
    }
    Ok(gb)
}

/// The part of Nim's `new_gb` after the cartridge is loaded, shared by
/// `new_gb` and `new_gb_from_bytes`. `cgb_bootrom`: a CGB-sized boot ROM will run.
#[allow(clippy::too_many_arguments)]
pub fn new_gb_from_cartridge(
    cartridge: Mbc,
    bootrom_path: &str,
    rom_path: &str,
    headless: bool,
    run_bios: bool,
    force_cgb: bool,
    force_dmg: bool,
    cgb_bootrom: bool,
) -> Box<Gb> {
    let mut result: Box<Gb> = Box::new(Gb {
        trace_hook: None,
        bootrom_path: bootrom_path.to_string(),
        rom_path: rom_path.to_string(),
        headless,
        run_bios,
        sgb_requested: false,
        ..Default::default()
    });
    result.cartridge = cartridge;
    result.cheats = Some(Box::new(CheatEngine::new(CheatPlatform::Gb)));
    // Pan Docs, "0143 — CGB flag": bit 7 asks for a CGB; KEY0 bit 2 (and bit 3)
    // is compatibility mode; bit 6 is ignored. The CGB boot ROM tests bit 7
    // alone, then writes $04 to KEY0 (clear) or copies the whole byte (set), so
    // $81-$83, $90, $C0 are CGB carts and $84-$87 are not.
    let cgb_byte = result.cartridge.rom[0x0143];
    let cgb_device = (cgb_byte & 0x80u8) != 0;
    result.cgb_flag = if (cgb_byte & 0x8Cu8) != 0x80u8 {
        CgbFlag::None
    } else if (cgb_byte & 0x40u8) != 0 {
        CgbFlag::Exclusive
    } else {
        CgbFlag::Support
    };
    result.cgb_enabled = force_cgb || ((cgb_bootrom || cgb_device) && !force_dmg);
    if CGB_LYC_CMP_LATCH {
        result.lyc_land_left = -1;
    }
    // Default revision: CGB C / DMG ABC, the ones the references are scored against.
    let rev = if result.cgb_enabled { GbRevision::CgbC } else { GbRevision::DmgAbc };
    result.gb_set_revision(rev);
    result.rom_title = {
        let mut s = String::new();
        for i in 0x0134..0x013F {
            let ch = result.cartridge.rom[i];
            if (0x20u8..=0x7Eu8).contains(&ch) {
                s.push(ch as char);
            }
        }
        s.trim().to_string()
    };
    result.rom_size = 0x8000u32 << result.cartridge.rom[0x0148];
    result.ram_size = match result.cartridge.rom[0x0149] {
        0x01 => 0x0800,
        0x02 => 0x2000,
        0x03 => 0x2000 * 4,
        0x04 => 0x2000 * 16,
        0x05 => 0x2000 * 8,
        _ => 0,
    };
    result
}

impl Gb {
    pub fn gb_skip_boot(&mut self) {
        // IF reads 0xE1 at PC=0x100 on DMG and CGB: the boot ROM leaves a VBlank
        // interrupt pending.
        self.interrupts.vblank_interrupt = true;
        self.skip_boot_cpu();
        self.skip_boot_memory();
        self.skip_boot_ppu();
        self.skip_boot_timer();
        // The boot ROM powered the APU on and switched no speed.
        self.apu.spsw_rephase_pending = true;
    }

    pub fn handle_saves(&mut self) {
        self.scheduler.schedule_gb(70224, EventType::Saves);
        self.cartridge.mbc_save();
    }

    /// Nim's `gb_dispatch` returns a closure for the scheduler; this is its body
    /// (`impl SchedHost for Gb` calls it).
    pub fn gb_dispatch(&mut self, kind: EventType) {
        if (GB_APU_EVENTS >> (kind as u64)) & 1 == 0 {
            self.wl_mark = self.scheduler.cycles;
        }
        match kind {
            EventType::ApuFrameSeq => {
                // The falling edge of the divider's APU tap; a DIV write re-aims it.
                self.tick_frame_sequencer();
                let period = self.apu_div_period();
                self.scheduler.schedule(period, EventType::ApuFrameSeq);
            }
            EventType::ApuSample => self.get_sample(),
            // Only reachable from a state saved by an older build: dropped.
            EventType::ApuChannel1 | EventType::ApuChannel2 | EventType::ApuChannel3 | EventType::ApuChannel4 => {}
            EventType::Ime => {
                // Stamp the cycle a delayed EI raises IME on (false -> true only).
                if !self.cpu.ime {
                    self.cpu.ime = true;
                    self.cpu.ime_set_cycle = self.scheduler.cycles;
                }
            }
            EventType::Saves => self.handle_saves(),
            EventType::RtcSecond => {
                if matches!(self.cartridge.kind, MbcKind::Mbc3(_)) {
                    self.rtc_tick();
                } else if matches!(self.cartridge.kind, MbcKind::Huc3(_)) {
                    self.huc3_rtc_tick();
                } else if matches!(self.cartridge.kind, MbcKind::Tama5(_)) {
                    self.tama5_rtc_tick();
                }
            }
            EventType::CameraDone => {
                if matches!(self.cartridge.kind, MbcKind::PocketCamera(_)) {
                    self.cartridge.camera_done();
                }
            }
            EventType::GbLycEdge => {
                // A CGB LYC write's STAT edge, one M-cycle past its boundary.
                if CGB_LYC_EDGE_DEFER && !CGB_LYC_EDGE_POLL {
                    if LCDON_M0_LAG_DS != 0 && self.m0_late_fire {
                        self.m0_late_fire = false;
                        if self.ppu.first_line && (self.ppu.lcd_status & 3u8) == 0u8 {
                            self.ppu_set_irq_mode(0u8);
                        }
                        return;
                    }
                    self.ppu_handle_stat_interrupt();
                }
            }
            EventType::HandleInput => {
                // Booked only by the test harness's timed input (joypad.rs).
                #[cfg(feature = "test_harness")]
                {
                    if let Some(f) = GB_HARNESS_INPUT.get() {
                        f(self, false);
                    }
                }
            }
            EventType::Interrupts
            | EventType::PpuStartLine
            | EventType::PpuStartHBlank
            | EventType::PpuSetHBlankFlag
            | EventType::PpuEndHBlank
            | EventType::Timer0
            | EventType::Timer1
            | EventType::Timer2
            | EventType::Timer3
            | EventType::Serial
            | EventType::Dma
            | EventType::HdmaRequest
            | EventType::VdmaRequest
            | EventType::LdmGlitch
            | EventType::FifoARequest
            | EventType::FifoBRequest
            | EventType::UndefMode
            | EventType::IrqWindowOpen
            | EventType::IrqWindowClose
            | EventType::FifoWindow
            | EventType::KeypadIrq => {}
        }
    }

    pub fn post_init(&mut self) {
        // a boot ROM given as bytes (new_gb_from_bytes, empty bootrom_path)
        // sits in gb.memory.bootrom; keep it across the new memory below. With a
        // path this is a no-op.
        let bytes_bootrom =
            if self.bootrom_path.is_empty() { core::mem::take(&mut self.memory.bootrom) } else { Vec::new() };
        let mut bytes_bootrom_mapped = false;
        self.scheduler = Scheduler::new();
        self.interrupts = new_gb_interrupts();
        let headless = self.headless;
        self.apu = self.new_gb_apu(headless);
        self.joypad = new_gb_joypad();
        let p = self.new_gb_fifo_ppu();
        self.ppu = p;
        self.timer = new_gb_timer();
        self.serial = new_gb_serial();
        self.memory = self.new_gb_memory();
        if self.run_bios && !bytes_bootrom.is_empty() {
            self.memory.bootrom = bytes_bootrom;
            bytes_bootrom_mapped = true;
        }
        // Needs the memory: whether the boot ROM is mapped is one of its three inputs.
        self.gb_sync_cgb_native();
        self.cpu = new_gb_cpu();
        // Super Game Boy: an SGB-unlocking cart NOT run as a CGB gets the adapter.
        // Exclusive on hardware (an SGB has no CGB in it, a CGB ignores the packet
        // stream): a CGB cart with the SGB flag runs as a CGB, as in a Game Boy Color.
        if self.sgb_requested && !self.cgb_enabled && sgb_unlocked(&self.cartridge.rom) {
            self.sgb = Some(Box::new(new_sgb_state()));
            // The GB in an SGB reports itself through the boot handoff registers
            // (C = 0x14).
            if self.boot_model == GbBootModel::DmgAbc {
                self.boot_model = GbBootModel::Sgb;
            }
            self.sgb_attach();
        }
        // `gb.scheduler.dispatch = gb_dispatch(gb)` and `cartridge.gb_ref = gb`
        // are gone: SchedHost calls gb_dispatch, and cart procs take the machine.
        if matches!(self.cartridge.kind, MbcKind::Mbc3(_)) {
            if self.cartridge.mbc3_ref().has_rtc && !self.cartridge.rtc_halted() {
                self.rtc_schedule_full();
            }
        } else if matches!(self.cartridge.kind, MbcKind::Huc3(_)) {
            self.huc3_rtc_schedule();
        } else if matches!(self.cartridge.kind, MbcKind::Tama5(_)) {
            self.tama5_rtc_schedule();
        }
        self.handle_saves();
        if (self.bootrom_path.is_empty() && !bytes_bootrom_mapped) || !self.run_bios {
            self.gb_skip_boot();
        } else {
            self.timer.tdiv = BOOT_ROM_DIV_START_T as u16;
        }
        // Align the frame sequencer to the divider's phase (tdiv was just seeded).
        self.scheduler.clear(EventType::ApuFrameSeq);
        let phase = self.apu_div_phase();
        self.scheduler.schedule(phase, EventType::ApuFrameSeq);
    }
}

/// The cheat engine's memory hooks: a borrow of the machine for one
/// `apply_ram` call.
struct GbCheatHooks<'a> {
    gb: &'a mut Gb,
}

impl<'a> MemHooks for GbCheatHooks<'a> {
    fn read8(&mut self, a: u32) -> u8 {
        self.gb.read_byte(a as u16)
    }
    fn read16(&mut self, a: u32) -> u16 {
        (self.gb.read_byte(a as u16) as u16) | ((self.gb.read_byte(a.wrapping_add(1) as u16) as u16) << 8)
    }
    fn read32(&mut self, a: u32) -> u32 {
        let mut v = 0u32;
        for i in 0u32..4u32 {
            v |= (self.gb.read_byte(a.wrapping_add(i) as u16) as u32) << (i * 8);
        }
        v
    }
    fn write8(&mut self, a: u32, v: u8) {
        // A GameShark code's SRAM bank rides bits 16-23: an external-RAM target
        // writes THAT bank's storage directly, not through the MBC.
        let idx = a as u16;
        if (0xA000..=0xBFFF).contains(&idx) && !self.gb.cartridge.ram.is_empty() {
            let cart = &mut self.gb.cartridge;
            let off = cart.mbc_ram_bank_offset(((a >> 16) & 0xFF) as usize) + cart.mbc_ram_offset(idx);
            cart.ram[off] = v;
            cart.ram_dirty = true;
        } else {
            self.gb.write_byte(idx, v);
        }
    }
    fn write16(&mut self, a: u32, v: u16) {
        self.gb.write_byte(a as u16, v as u8);
        self.gb.write_byte(a.wrapping_add(1) as u16, (v >> 8) as u8);
    }
    fn write32(&mut self, a: u32, v: u32) {
        for i in 0u32..4u32 {
            self.gb.write_byte(a.wrapping_add(i) as u16, (v >> (i * 8)) as u8);
        }
    }
}

impl Gb {
    pub fn apply_cheats(&mut self) {
        if self.cheats.is_none() || self.cheats.as_ref().unwrap().cheats.is_empty() {
            return;
        }
        // the engine is moved out of the machine for the call (the hooks
        // borrow the whole machine) and put back after it.
        let cheats = self.cheats.take();
        cheats.as_deref().unwrap().apply_ram(&mut GbCheatHooks { gb: &mut *self });
        self.cheats = cheats;
        // A poke into IF or LCDC/STAT/LYC leaves something deferred and is not a CPU
        // M-cycle, so nothing else would apply it (see mem_flush_deferred).
        self.mem_flush_deferred();
    }

    pub fn refresh_cheat_rom_patches(&mut self) {
        if let Some(c) = self.cheats.as_deref_mut() {
            c.apply_rom(&mut self.cartridge.rom);
        }
    }
}

/// The most CPU steps one step_frame takes: sixteen frames of dots.
pub const FRAME_STEP_LIMIT: isize = 16 * 70224;

impl Gb {
    pub fn step_frame(&mut self) {
        self.apply_cheats();
        let mut steps = FRAME_STEP_LIMIT;
        while !self.ppu.frame {
            self.tick();
            steps -= 1;
            if steps == 0 {
                break; // the frame is closed below as any other
            }
        }
        // Run on past anything the state format does not hold (see gb.nim): a VRAM
        // DMA an FF55 write requested but the CPU has not granted;
        if self.gdma_req || self.hdma_start_req {
            self.tick();
        }
        // a CGB dispatch's hold on its timer or serial line;
        while self.interrupts.irq_clear_live(self.scheduler.cycles) && steps > 0 {
            self.tick();
            steps -= 1;
        }
        // a DMG HALT inside its minimum window;
        if DMG_HALT_MIN_MCYCLES > 1 {
            while !self.cgb_enabled
                && self.cpu.halted
                && !self.cpu.stopped
                && self.scheduler.cycles - self.halt_start < (4 * DMG_HALT_MIN_MCYCLES) as CycleCount
                && steps > 0
            {
                self.tick();
                steps -= 1;
            }
        }
        // mode 3; a CGB LYC write in flight; a dispatch hold met again. `settle`
        // bounds all but mode 3. A CPU in STOP is left where it is.
        let mut settle = 4;
        while self.ppu.lcd_enabled() && !self.cpu.stopped && steps > 0 {
            steps -= 1;
            if (self.ppu.lcd_status & 3u8) == 3u8 {
            } else if CGB_LYC_CMP_LATCH && self.lyc_land_left >= 0 && settle > 0 {
                settle -= 1;
            } else if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0
                && settle > 0
                && self.interrupts.irq_clear_live(self.scheduler.cycles)
            {
                settle -= 1;
            } else {
                break;
            }
            self.tick();
        }
        self.ppu.frame = false;
        if self.sgb.is_some() {
            self.sgb_frame_end();
        }
        let moved = self.gb_rebase();
        // The HALT start is a scheduler time too (wrapping, so the age survives).
        if DMG_HALT_MIN_MCYCLES > 1 {
            self.halt_start -= moved;
        }
        // Times the rebase would leave pointing into the new frame.
        self.interrupts.clear_line = 0;
        if SERIAL_CPU_SAMPLE_T < 4 {
            self.serial.edge_cycle = CycleCount::MAX;
        }
    }

    /// Nim `method run_until_frame` (an `Emu` override).
    pub fn run_until_frame(&mut self) {
        self.step_frame();
    }

    /// Nim `method handle_input` on GB (an `Emu` override).
    pub fn handle_input(&mut self, inp: Input, pressed: bool) {
        self.handle_input_joypad(inp, pressed);
    }

    /// Nim `method toggle_sync` on GB (an `Emu` override).
    // apu.rs's `toggle_sync(apu: &mut GbApu)` has the same name; called by
    // path here.
    pub fn toggle_sync(&mut self) {
        self.apu.toggle_sync_apu();
    }
}
