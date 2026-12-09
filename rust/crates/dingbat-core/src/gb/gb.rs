//! gb.nim's procs and const tables.

use super::*;

use std::cell::Cell;

// ==================== FETCHER ORDER ====================

/// Nim `array[-5 .. 23, FetchStage]`: index with `(step + 5) as usize`.
pub const FETCHER_ORDER: [FetchStage; 29] = [
    fsSleep, fsSleep, fsSleep, fsSleep, fsSleep,
    fsSleep, fsGetTile, fsSleep, fsGetTileDataLow,
    fsSleep, fsGetTileDataHigh, fsSleep, fsPushPixel,
    fsSleep, fsSleep, fsSleep, fsGetTileDataLow,
    fsSleep, fsGetTileDataHigh, fsSleep, fsPushPixel,
    fsSleep, fsGetTile, fsSleep, fsSleep,
    fsSleep, fsGetTileDataHigh, fsSleep, fsPushPixel,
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

pub const CGB_COMPAT_BG_COLORS: [u16; 4] = [0x7FFFu16, 0x1BEFu16, 0x6180u16, 0x0000u16];
pub const CGB_COMPAT_OBJ_COLORS: [u16; 4] = [0x7FFFu16, 0x421Fu16, 0x1CF2u16, 0x0000u16];

pub const GB_WIDTH: isize = 160;
pub const GB_HEIGHT: isize = 144;
pub const GB_CLOCK_SPEED: isize = 4194304;

pub const GB_APU_BUFFER_SIZE: isize = 256;
pub const GB_SYNC_AHEAD_BYTES: u32 = 4096u32;
pub const GB_SYNC_BACKSTOP_BYTES: u32 = 32768u32;
pub const GB_SAMPLE_RATE: isize = 32768;
pub const GB_SAMPLE_PERIOD: isize = GB_CLOCK_SPEED / GB_SAMPLE_RATE;

pub const GB_MIX_SCALE: f32 = 1.0f32 / 8.0f32;

pub const GB_MASTER_VOLUME: [f32; 8] = {
    let mut t = [0f32; 8];
    let mut v = 0;
    while v <= 7 {
        t[v] = (((v + 1) as f64 / 8.0) as f32) * GB_MIX_SCALE;
        v += 1;
    }
    t
};

pub const GB_DC_CHARGE: f32 = 0.9946383125f32;
pub const GB_FRAME_SEQ_RATE: isize = 512;
pub const GB_FRAME_SEQ_PERIOD: isize = GB_CLOCK_SPEED / GB_FRAME_SEQ_RATE;

pub const POST_BOOT_RA_TILE: [u8; 16] = [
    0x3Cu8, 0x00, 0x42, 0x00, 0xB9, 0x00, 0xA5, 0x00,
    0xB9, 0x00, 0xA5, 0x00, 0x42, 0x00, 0x3C, 0x00,
];

pub fn write_boot_logo(rom: &[u8], vram: &mut [u8]) {
    if rom.len() < 0x134 || vram.len() < 400 {
        return;
    }
    fn double_bits(n: u8) -> u8 {
        let mut result = 0u8;
        for i in 0..4 {
            if (n & (1u8 << i)) != 0 {
                result = result | (0b11u8 << (i * 2));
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

#[inline]
pub fn fifo_push(f: &mut GbPixelFifo, p: GbPixel) {
    f.data[f.tail as usize] = p;
    f.tail = (f.tail + 1) & 15;
    f.size += 1;
}

#[inline]
pub fn fifo_shift(f: &mut GbPixelFifo) -> GbPixel {
    let result = f.data[f.head as usize];
    f.head = (f.head + 1) & 15;
    f.size -= 1;
    result
}

#[inline]
pub fn fifo_clear(f: &mut GbPixelFifo) {
    f.head = 0;
    f.tail = 0;
    f.size = 0;
}

#[inline]
pub fn fifo_get(f: &GbPixelFifo, idx: isize) -> GbPixel {
    f.data[((f.head + idx) & 15) as usize]
}

#[inline]
pub fn fifo_set(f: &mut GbPixelFifo, idx: isize, p: GbPixel) {
    f.data[((f.head + idx) & 15) as usize] = p;
}

// ==================== CPU REGISTER ACCESSORS ====================

#[inline]
pub fn a(cpu: &GbCpu) -> u8 {
    (cpu.af >> 8) as u8
}
#[inline]
pub fn set_a(cpu: &mut GbCpu, v: u8) {
    cpu.af = (cpu.af & 0x00FFu16) | ((v as u16) << 8);
}
#[inline]
pub fn f(cpu: &GbCpu) -> u8 {
    (cpu.af & 0xF0) as u8
}
#[inline]
pub fn set_f(cpu: &mut GbCpu, v: u8) {
    cpu.af = (cpu.af & 0xFF00u16) | ((v & 0xF0) as u16);
}
#[inline]
pub fn b(cpu: &GbCpu) -> u8 {
    (cpu.bc >> 8) as u8
}
#[inline]
pub fn set_b(cpu: &mut GbCpu, v: u8) {
    cpu.bc = (cpu.bc & 0x00FFu16) | ((v as u16) << 8);
}
#[inline]
pub fn c(cpu: &GbCpu) -> u8 {
    (cpu.bc & 0xFF) as u8
}
#[inline]
pub fn set_c(cpu: &mut GbCpu, v: u8) {
    cpu.bc = (cpu.bc & 0xFF00u16) | (v as u16);
}
#[inline]
pub fn d(cpu: &GbCpu) -> u8 {
    (cpu.de >> 8) as u8
}
#[inline]
pub fn set_d(cpu: &mut GbCpu, v: u8) {
    cpu.de = (cpu.de & 0x00FFu16) | ((v as u16) << 8);
}
#[inline]
pub fn e(cpu: &GbCpu) -> u8 {
    (cpu.de & 0xFF) as u8
}
#[inline]
pub fn set_e(cpu: &mut GbCpu, v: u8) {
    cpu.de = (cpu.de & 0xFF00u16) | (v as u16);
}
#[inline]
pub fn h(cpu: &GbCpu) -> u8 {
    (cpu.hl >> 8) as u8
}
#[inline]
pub fn set_h(cpu: &mut GbCpu, v: u8) {
    cpu.hl = (cpu.hl & 0x00FFu16) | ((v as u16) << 8);
}
#[inline]
pub fn l(cpu: &GbCpu) -> u8 {
    (cpu.hl & 0xFF) as u8
}
#[inline]
pub fn set_l(cpu: &mut GbCpu, v: u8) {
    cpu.hl = (cpu.hl & 0xFF00u16) | (v as u16);
}

// Flags: Z=bit7, N=bit6, H=bit5, C=bit4
#[inline]
pub fn fz(cpu: &GbCpu) -> bool {
    (cpu.af & 0x0080u16) != 0
}
#[inline]
pub fn set_fz(cpu: &mut GbCpu, v: bool) {
    if v {
        cpu.af = cpu.af | 0x0080u16;
    } else {
        cpu.af = cpu.af & !0x0080u16;
    }
}
/// Nim `fn` (a Rust keyword).
#[inline]
pub fn fn_(cpu: &GbCpu) -> bool {
    (cpu.af & 0x0040u16) != 0
}
#[inline]
pub fn set_fn(cpu: &mut GbCpu, v: bool) {
    if v {
        cpu.af = cpu.af | 0x0040u16;
    } else {
        cpu.af = cpu.af & !0x0040u16;
    }
}
#[inline]
pub fn fh(cpu: &GbCpu) -> bool {
    (cpu.af & 0x0020u16) != 0
}
#[inline]
pub fn set_fh(cpu: &mut GbCpu, v: bool) {
    if v {
        cpu.af = cpu.af | 0x0020u16;
    } else {
        cpu.af = cpu.af & !0x0020u16;
    }
}
#[inline]
pub fn fc(cpu: &GbCpu) -> bool {
    (cpu.af & 0x0010u16) != 0
}
#[inline]
pub fn set_fc(cpu: &mut GbCpu, v: bool) {
    if v {
        cpu.af = cpu.af | 0x0010u16;
    } else {
        cpu.af = cpu.af & !0x0010u16;
    }
}

// ==================== MBC HELPERS (shared) ====================

pub fn mbc_rom_bank_offset(cart: &Mbc, bank_num: isize) -> isize {
    (bank_num * 0x4000) % (cart.rom.len() as isize)
}

pub fn mbc_rom_offset(idx: isize) -> isize {
    idx - 0x4000
}

pub fn mbc_ram_bank_offset(cart: &Mbc, bank_num: isize) -> isize {
    if cart.ram.len() == 0 {
        return 0;
    }
    (bank_num * 0x2000) % (cart.ram.len() as isize)
}

pub fn mbc_ram_offset(cart: &Mbc, idx: isize) -> isize {
    if cart.ram.len() >= 0x2000 || cart.ram.len() == 0 {
        idx - 0xA000
    } else {
        (idx - 0xA000) % (cart.ram.len() as isize)
    }
}

pub const RTC_SECOND_CYCLES: isize = 4194304;
pub const MINUTES_PER_DAY: isize = 60 * 24;

thread_local! {
    /// Deterministic-RTC override for netplay: >= 0 freezes the clock at that
    /// unix second; -1 = real, free-running clock.
    pub static gbRtcNowOverride: Cell<i64> = const { Cell::new(-1) };
}

pub fn enable_deterministic_gb_rtc(epoch: i64) {
    gbRtcNowOverride.set(epoch);
}

#[inline]
pub fn gb_rtc_now() -> i64 {
    let o = gbRtcNowOverride.get();
    if o >= 0 { o } else { unix_now() }
}

#[inline]
pub fn gb_rtc_frozen() -> bool {
    gbRtcNowOverride.get() >= 0
}

pub fn rtc_halted(cart: &Mbc) -> bool {
    (cart.mbc3_ref().rtc_live[4] & 0x40) != 0
}

pub fn rtc_schedule_full(gb: &mut Gb) {
    if gb_rtc_frozen() {
        return;
    }
    gb.scheduler.clear(etRtcSecond);
    gb.scheduler.schedule_gb(RTC_SECOND_CYCLES, etRtcSecond);
}

pub fn rtc_remaining(gb: &mut Gb) -> isize {
    let s = &gb.scheduler;
    for ev in s.events() {
        if ev.kind == etRtcSecond {
            return s.cycles_until(ev);
        }
    }
    RTC_SECOND_CYCLES
}

pub fn rtc_increment(cart: &mut Mbc) {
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
        cart.rtc_live[4] = cart.rtc_live[4] | 0x80;
    }
}

pub fn rtc_tick(gb: &mut Gb) {
    if gb_rtc_frozen() {
        return;
    }
    gb.scheduler.schedule_gb(RTC_SECOND_CYCLES, etRtcSecond);
    rtc_increment(&mut gb.cartridge);
}

pub fn rtc_catch_up(cart: &mut Mbc, elapsed: i64) {
    if rtc_halted(cart) || elapsed <= 0 {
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
        cart.rtc_live[4] = cart.rtc_live[4] | 0x80;
    }
}

pub fn rtc_footer(cart: &Mbc) -> Vec<u8> {
    fn add_u32(s: &mut Vec<u8>, v: u32) {
        for i in 0..=3 {
            s.push(((v >> (8 * i)) & 0xFF) as u8);
        }
    }
    let cart = cart.mbc3_ref();
    let mut result: Vec<u8> = Vec::new();
    for i in 0..=4 {
        add_u32(&mut result, cart.rtc_live[i] as u32);
    }
    for i in 0..=4 {
        add_u32(&mut result, cart.rtc_latched[i] as u32);
    }
    let ts = gb_rtc_now() as u64;
    for i in 0..=7 {
        result.push(((ts >> (8 * i)) & 0xFF) as u8);
    }
    result
}

pub fn rtc_load_footer(cart: &mut Mbc, data: &[u8]) {
    fn get_u32(data: &[u8], off: isize) -> u32 {
        let mut result = 0u32;
        for i in 0..=3 {
            result = result | ((data[(off + i) as usize] as u32) << (8 * i));
        }
        result
    }
    let base = cart.ram.len() as isize;
    let extra = data.len() as isize - base;
    if extra != 44 && extra != 48 {
        return;
    }
    {
        let c = cart.mbc3();
        for i in 0..=4isize {
            c.rtc_live[i as usize] = (get_u32(data, base + i * 4) & 0xFF) as u8;
        }
        for i in 0..=4isize {
            c.rtc_latched[i as usize] = (get_u32(data, base + 20 + i * 4) & 0xFF) as u8;
        }
    }
    let mut ts: i64 = get_u32(data, base + 40) as i64;
    if extra == 48 {
        ts = ts | ((get_u32(data, base + 44) as i64) << 32);
    }
    if ts >= 946684800 {
        rtc_catch_up(cart, gb_rtc_now() - ts);
    }
}

// HuC3's clock: nibble addresses inside its register window.
pub const HUC3_SNAPSHOT: isize = 0x00;
pub const HUC3_CLOCK: isize = 0x10;
pub const HUC3_CLOCK_LEN: isize = 7;
pub const HUC3_EVENT: isize = 0x58;
pub const HUC3_DAY_WRAP: isize = 0x1000;

pub fn nyb3(cart: &Mbc, at: isize) -> isize {
    let c = cart.huc3_ref();
    (c.regs[at as usize] as isize)
        | ((c.regs[(at + 1) as usize] as isize) << 4)
        | ((c.regs[(at + 2) as usize] as isize) << 8)
}

pub fn set_nyb3(cart: &mut Mbc, at: isize, v: isize) {
    let c = cart.huc3();
    c.regs[at as usize] = (v & 0xF) as u8;
    c.regs[(at + 1) as usize] = ((v >> 4) & 0xF) as u8;
    c.regs[(at + 2) as usize] = ((v >> 8) & 0xF) as u8;
}

pub fn huc3_now_minutes(cart: &Mbc) -> isize {
    nyb3(cart, HUC3_CLOCK + 3) * MINUTES_PER_DAY + nyb3(cart, HUC3_CLOCK)
}

pub fn huc3_advance_minutes(cart: &mut Mbc, count: isize) {
    if count <= 0 {
        return;
    }
    let minutes = nyb3(cart, HUC3_CLOCK) + count;
    set_nyb3(cart, HUC3_CLOCK, minutes % MINUTES_PER_DAY);
    let days = (nyb3(cart, HUC3_CLOCK + 3) + minutes / MINUTES_PER_DAY) % HUC3_DAY_WRAP;
    set_nyb3(cart, HUC3_CLOCK + 3, days);
}

pub fn huc3_advance_to(cart: &mut Mbc, now: i64) {
    let elapsed = now / 60 - cart.huc3_ref().last_second / 60;
    if elapsed <= 0 {
        return;
    }
    cart.huc3().last_second += elapsed * 60;
    huc3_advance_minutes(
        cart,
        core::cmp::min(elapsed, (HUC3_DAY_WRAP * MINUTES_PER_DAY) as i64) as isize,
    );
}

pub fn huc3_rtc_schedule(gb: &mut Gb) {
    if gb_rtc_frozen() {
        return;
    }
    gb.scheduler.clear(etRtcSecond);
    gb.scheduler.schedule_gb(RTC_SECOND_CYCLES, etRtcSecond);
}

pub fn huc3_rtc_tick(gb: &mut Gb) {
    if gb_rtc_frozen() {
        return;
    }
    gb.scheduler.schedule_gb(RTC_SECOND_CYCLES, etRtcSecond);
    let now = gb.cartridge.huc3_ref().last_second + 1;
    huc3_advance_to(&mut gb.cartridge, now);
}

pub const HUC3_FOOTER_LEN: isize = 8 + 128;

pub fn huc3_footer(cart: &Mbc) -> Vec<u8> {
    let cart = cart.huc3_ref();
    let mut result: Vec<u8> = Vec::with_capacity(HUC3_FOOTER_LEN as usize);
    let ts = cart.last_second as u64;
    for i in 0..=7 {
        result.push(((ts >> (8 * i)) & 0xFF) as u8);
    }
    for i in 0..128 {
        result.push(cart.regs[i * 2] | (cart.regs[i * 2 + 1] << 4));
    }
    result
}

pub fn huc3_load_footer(cart: &mut Mbc, data: &[u8]) {
    let base = cart.ram.len();
    if data.len() as isize - base as isize != HUC3_FOOTER_LEN {
        return;
    }
    let mut ts: i64 = 0;
    for i in 0..=7 {
        ts = ts | ((data[base + i] as i64) << (8 * i));
    }
    {
        let c = cart.huc3();
        for i in 0..128 {
            let b = data[base + 8 + i];
            c.regs[i * 2] = b & 0x0F;
            c.regs[i * 2 + 1] = b >> 4;
        }
        c.last_second = ts;
    }
    let now = gb_rtc_now();
    if ts > now {
        cart.huc3().last_second = now;
    } else {
        huc3_advance_to(cart, now);
    }
}

// TAMA5's clock (TC8521AM): four pages of thirteen 4-bit registers.

pub const TAMA5_RTC_MASK: [[u8; 13]; 4] = [
    [0xFu8, 0x7, 0xF, 0x7, 0xF, 0x3, 0x7, 0xF, 0x3, 0xF, 0x1, 0xF, 0xF],
    [0x0u8, 0x0, 0xF, 0x7, 0xF, 0x3, 0x7, 0xF, 0x3, 0x0, 0x1, 0x3, 0x0],
    [0xFu8, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF],
    [0xFu8, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF, 0xF],
];

pub const TAMA5_MAX_CATCHUP_DAYS: isize = 4000;

pub fn tama5_24h(cart: &Mbc) -> bool {
    (cart.tama5_ref().rtc_pages[1][0x0A] & 1) != 0
}

pub fn tama5_get_minutes(cart: &Mbc) -> isize {
    let c = cart.tama5_ref();
    (c.rtc_pages[0][3] as isize) * 10 + (c.rtc_pages[0][2] as isize)
}

pub fn tama5_set_minutes(cart: &mut Mbc, v: isize) {
    let c = cart.tama5();
    c.rtc_pages[0][3] = ((v / 10) & 0x7) as u8;
    c.rtc_pages[0][2] = (v % 10) as u8;
}

pub fn tama5_get_hours(cart: &Mbc) -> isize {
    let c = cart.tama5_ref();
    (c.rtc_pages[0][5] as isize) * 10 + (c.rtc_pages[0][4] as isize)
}

pub fn tama5_set_hours(cart: &mut Mbc, v: isize) {
    let c = cart.tama5();
    c.rtc_pages[0][5] = ((v / 10) & 0x3) as u8;
    c.rtc_pages[0][4] = (v % 10) as u8;
}

pub fn tama5_hour24(cart: &Mbc) -> isize {
    let t = cart.tama5_ref().rtc_pages[0];
    if tama5_24h(cart) {
        (((t[5] & 3) as isize) * 10 + (t[4] as isize)) % 24
    } else {
        let h12 = ((t[5] & 1) as isize) * 10 + (t[4] as isize);
        ((h12 % 12) + (if (t[5] & 2) != 0 { 12 } else { 0 })) % 24
    }
}

pub fn tama5_set_hour24(cart: &mut Mbc, h: isize) {
    if tama5_24h(cart) {
        let c = cart.tama5();
        c.rtc_pages[0][5] = ((h / 10) & 3) as u8;
        c.rtc_pages[0][4] = (h % 10) as u8;
    } else {
        let c = cart.tama5();
        let mut h12 = h % 12;
        if h12 == 0 {
            h12 = 12;
        }
        c.rtc_pages[0][5] = ((h12 / 10) | (if h >= 12 { 2 } else { 0 })) as u8;
        c.rtc_pages[0][4] = (h12 % 10) as u8;
    }
}

pub fn tama5_days_in_month(month: isize, leap_counter: isize) -> isize {
    match month {
        2 => {
            if leap_counter == 0 { 29 } else { 28 }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub fn tama5_advance(cart: &mut Mbc, seconds: i64) {
    if seconds <= 0 {
        return;
    }
    let total = {
        let c = cart.tama5_ref();
        ((c.rtc_pages[0][1] as isize) * 10 + (c.rtc_pages[0][0] as isize)) as i64
    } + (tama5_get_minutes(cart) as i64) * 60
        + (tama5_hour24(cart) as i64) * 3600
        + seconds;
    let mut days = core::cmp::min(total / 86400, TAMA5_MAX_CATCHUP_DAYS as i64) as isize;
    let tod = (total % 86400) as isize;

    {
        let c = cart.tama5();
        c.rtc_pages[0][0] = ((tod % 60) % 10) as u8;
        c.rtc_pages[0][1] = ((tod % 60) / 10) as u8;
    }
    tama5_set_minutes(cart, (tod / 60) % 60);
    tama5_set_hour24(cart, tod / 3600);
    if days <= 0 {
        return;
    }

    // PORT: Nim's `t = addr cart.rtc_pages[0]` is `c.rtc_pages[0]` here.
    let c = cart.tama5();
    let mut dow = (c.rtc_pages[0][6] as isize) % 7;
    let mut day = core::cmp::max((c.rtc_pages[0][8] as isize) * 10 + (c.rtc_pages[0][7] as isize), 1);
    let mut month =
        ((c.rtc_pages[0][0x0A] as isize) * 10 + (c.rtc_pages[0][9] as isize)).clamp(1, 12);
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

/// PORT: Nim's `utc(fromUnix(t))` from std/times, cut down to the fields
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

pub fn tama5_seed_clock(cart: &mut Mbc) {
    let now = utc_from_unix(gb_rtc_now());
    cart.tama5().rtc_pages[1][0x0A] = 1;
    tama5_set_hour24(cart, now.hour);
    tama5_set_minutes(cart, now.minute);
    let c = cart.tama5();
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

pub fn tama5_rtc_schedule(gb: &mut Gb) {
    if gb_rtc_frozen() {
        return;
    }
    gb.scheduler.clear(etRtcSecond);
    gb.scheduler.schedule_gb(RTC_SECOND_CYCLES, etRtcSecond);
}

pub fn tama5_rtc_tick(gb: &mut Gb) {
    if gb_rtc_frozen() {
        return;
    }
    gb.scheduler.schedule_gb(RTC_SECOND_CYCLES, etRtcSecond);
    if (gb.cartridge.tama5_ref().page_reg & 0x08) != 0 {
        tama5_advance(&mut gb.cartridge, 1);
        gb.cartridge.ram_dirty = true;
    }
    gb.cartridge.tama5().last_second += 1;
}

pub const TAMA5_FOOTER_LEN: isize = 4 * 8 + 8;

pub fn tama5_page_nibble(cart: &Mbc, page: isize, reg: isize) -> u8 {
    let c = cart.tama5_ref();
    if reg <= 0x0C {
        c.rtc_pages[page as usize][reg as usize]
    } else if reg == 0x0D {
        c.page_reg & 0x0F
    } else {
        0u8
    }
}

pub fn tama5_footer(cart: &Mbc) -> Vec<u8> {
    let mut result: Vec<u8> = Vec::with_capacity(TAMA5_FOOTER_LEN as usize);
    for p in 0..=3 {
        for i in 0..=7 {
            result.push(tama5_page_nibble(cart, p, i * 2) | (tama5_page_nibble(cart, p, i * 2 + 1) << 4));
        }
    }
    let ts = cart.tama5_ref().last_second as u64;
    for i in 0..=7 {
        result.push(((ts >> (8 * i)) & 0xFF) as u8);
    }
    result
}

pub fn tama5_load_footer(cart: &mut Mbc, data: &[u8]) {
    let base = cart.ram.len();
    if data.len() as isize - base as isize != TAMA5_FOOTER_LEN {
        return;
    }
    {
        let c = cart.tama5();
        for p in 0..=3usize {
            for i in 0..=7usize {
                let b = data[base + p * 8 + i];
                if i * 2 <= 0x0C {
                    c.rtc_pages[p][i * 2] = b & 0x0F;
                }
                if i * 2 + 1 <= 0x0C {
                    c.rtc_pages[p][i * 2 + 1] = b >> 4;
                }
                if i * 2 + 1 == 0x0D && p == 0 {
                    c.page_reg = b >> 4;
                }
            }
        }
    }
    let mut ts: i64 = 0;
    for i in 0..=7 {
        ts = ts | ((data[base + 32 + i] as i64) << (8 * i));
    }
    let now = gb_rtc_now();
    if ts <= 0 || ts > now {
        cart.tama5().last_second = now;
    } else {
        cart.tama5().last_second = now;
        if (cart.tama5_ref().page_reg & 0x08) != 0 {
            tama5_advance(cart, now - ts);
        }
    }
}

pub const MBC6_FOOTER_LEN: isize = 0x100000 + 0x100 + 1;

pub fn mbc6_footer(cart: &Mbc) -> Vec<u8> {
    let cart = cart.mbc6_ref();
    let mut result: Vec<u8> = Vec::with_capacity(MBC6_FOOTER_LEN as usize);
    for b in cart.flash.iter() {
        result.push(*b);
    }
    for b in cart.flash_hidden.iter() {
        result.push(*b);
    }
    result.push(if cart.flash_sector0_protected { 1 } else { 0 });
    result
}

pub fn mbc6_load_footer(cart: &mut Mbc, data: &[u8]) {
    let base = cart.ram.len();
    if data.len() as isize - base as isize != MBC6_FOOTER_LEN {
        return;
    }
    let c = cart.mbc6();
    for i in 0..c.flash.len() {
        c.flash[i] = data[base + i];
    }
    for i in 0..c.flash_hidden.len() {
        c.flash_hidden[i] = data[base + c.flash.len() + i];
    }
    c.flash_sector0_protected = data[base + c.flash.len() + c.flash_hidden.len()] != 0;
}

pub fn mbc_save(cart: &mut Mbc) {
    if cart.ram_dirty && cart.has_battery && cart.sav_path.len() > 0 && cart.ram.len() > 0 {
        let mut data = cart.ram.clone();
        if matches!(&cart.kind, MbcKind::Mbc3(m) if m.has_rtc) {
            data.extend_from_slice(&rtc_footer(cart));
        } else if matches!(cart.kind, MbcKind::Huc3(_)) {
            data.extend_from_slice(&huc3_footer(cart));
        } else if matches!(cart.kind, MbcKind::Tama5(_)) {
            data.extend_from_slice(&tama5_footer(cart));
        } else if matches!(cart.kind, MbcKind::Mbc6(_)) {
            data.extend_from_slice(&mbc6_footer(cart));
        }
        // Never a half-written file: see gba storage.nim write_save.
        match crate::common::atomicfile::write_file_atomic(&cart.sav_path, &data, true) {
            Ok(()) => {
                cart.ram_dirty = false;
                cart.save_error = String::new();
            }
            Err(e) => {
                if cart.save_error.len() == 0 {
                    cart.save_error_new = true;
                    eprintln!("Failed to write save file: {}", cart.sav_path);
                }
                cart.save_error = e.to_string();
            }
        }
    }
}

/// PORT: Nim's `readFile` raises on an I/O error, uncaught here; the error is
/// returned instead.
pub fn mbc_load(cart: &mut Mbc) -> std::io::Result<()> {
    if cart.has_battery && cart.sav_path.len() > 0 && std::path::Path::new(&cart.sav_path).is_file() {
        let data = std::fs::read(&cart.sav_path)?;
        for i in 0..core::cmp::min(data.len(), cart.ram.len()) {
            cart.ram[i] = data[i];
        }
        if matches!(&cart.kind, MbcKind::Mbc3(m) if m.has_rtc) {
            rtc_load_footer(cart, &data);
        } else if matches!(cart.kind, MbcKind::Huc3(_)) {
            huc3_load_footer(cart, &data);
        } else if matches!(cart.kind, MbcKind::Tama5(_)) {
            tama5_load_footer(cart, &data);
        } else if matches!(cart.kind, MbcKind::Mbc6(_)) {
            mbc6_load_footer(cart, &data);
        }
    }
    Ok(())
}

#[inline]
pub fn gb_mixer_latency(gb: &mut Gb) -> i32 {
    if gb.cgb_enabled && !gb.quirks.mixer_write_immediate {
        CGB_MIXER_LATENCY as i32
    } else {
        0i32
    }
}

#[inline]
pub fn gb_lcdc_mixer_latency(gb: &mut Gb) -> i32 {
    if gb.cgb_enabled { CGB_LCDC_MIXER_LATENCY as i32 } else { 0i32 }
}
