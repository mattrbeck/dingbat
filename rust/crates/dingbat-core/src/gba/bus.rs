use super::*;

// Port of bus.nim lines 1-1031 (the rest, from "Instruction-fetch fast path",
// is bus_b.rs).

pub const ACCESS_TIMING_TABLE: [[isize; 16]; 2] = [
    [1, 1, 3, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2], // 8-bit / 16-bit
    [1, 1, 6, 1, 1, 2, 2, 1, 4, 4, 4, 4, 4, 4, 4, 4], // 32-bit
];

pub const ROM_N_WAITS: [isize; 4] = [4, 3, 2, 8];
pub const ROM_S_WAITS: [[isize; 2]; 3] = [[2, 1], [4, 1], [8, 1]];
pub const SRAM_WAITS: [isize; 4] = [4, 3, 2, 8];

impl Gba {
    pub fn update_waitcnt(&mut self, w: WAITCNT) {
        for page in 0..=7usize {
            self.bus.wait16_n[page] = ACCESS_TIMING_TABLE[0][page] as i8;
            self.bus.wait16_s[page] = ACCESS_TIMING_TABLE[0][page] as i8;
            self.bus.wait32_n[page] = ACCESS_TIMING_TABLE[1][page] as i8;
            self.bus.wait32_s[page] = ACCESS_TIMING_TABLE[1][page] as i8;
        }
        {
            let ws = bits_range(self.mmio.memctrl, 24, 27) as isize;
            let half = (1 + 15 - ws) as i8;
            self.bus.wait16_n[2] = half;
            self.bus.wait16_s[2] = half;
            self.bus.wait32_n[2] = 2 * half;
            self.bus.wait32_s[2] = 2 * half;
        }
        let ewram_off = !bit(self.mmio.memctrl, 5);
        self.bus.ewram_off = ewram_off;
        // PORT: the ew_ptr assignments are gone: ew_buf(&gba.bus) follows ewram_off.
        if ewram_off {
            self.bus.ew_mask = 0x7FFFu32;
        } else {
            self.bus.ew_mask = 0x3FFFFu32;
        }
        if ewram_off {
            self.bus.wait16_n[2] = 1;
            self.bus.wait16_s[2] = 1;
            self.bus.wait32_n[2] = 1;
            self.bus.wait32_s[2] = 1;
        }
        if bit(self.mmio.memctrl, 0) {
            self.bus.sync_bits = self.bus.sync_bits | SB_SWAP;
            for (a, b) in [(0usize, 2usize), (1, 3)] {
                self.bus.wait16_n.swap(a, b);
                self.bus.wait16_s.swap(a, b);
                self.bus.wait32_n.swap(a, b);
                self.bus.wait32_s.swap(a, b);
            }
        } else {
            self.bus.sync_bits = self.bus.sync_bits & !SB_SWAP;
        }
        let n_first = [
            w.wait_state_0_first_access() as isize,
            w.wait_state_1_first_access() as isize,
            w.wait_state_2_first_access() as isize,
        ];
        let n_second = [
            w.wait_state_0_second_access() as isize,
            w.wait_state_1_second_access() as isize,
            w.wait_state_2_second_access() as isize,
        ];
        for ws in 0..=2usize {
            let n = ROM_N_WAITS[n_first[ws] as usize] + 1;
            let s = ROM_S_WAITS[ws][n_second[ws] as usize] + 1;
            for page in [8 + ws * 2, 9 + ws * 2] {
                self.bus.wait16_n[page] = n as i8;
                self.bus.wait16_s[page] = s as i8;
                self.bus.wait32_n[page] = (n + s) as i8; // nonseq first half + seq second half
                self.bus.wait32_s[page] = (s + s) as i8;
            }
        }
        let sram = (SRAM_WAITS[w.sram_wait_control() as usize] + 1) as i8;
        for page in [0xEusize, 0xF] {
            self.bus.wait16_n[page] = sram;
            self.bus.wait16_s[page] = sram;
            self.bus.wait32_n[page] = sram;
            self.bus.wait32_s[page] = sram;
        }
        self.bus.prefetch_on = w.gamepack_prefetch_buffer();
        for page in 0x8..=0xDusize {
            let s = self.bus.wait16_s[page] as isize;
            let mut m = 0u64;
            for e in 0..64isize.min(8 * s) {
                if e % s == s - 1 {
                    m = m | (1u64 << e);
                }
            }
            self.bus.pf_commit[page] = m;
        }
    }

    // PORT: dropped when defined(fetchprof)

    #[inline]
    pub fn bus_now(&mut self) -> CycleCount {
        self.scheduler.cycles + self.bus.cycles as CycleCount
    }

    #[inline]
    pub fn rom_cool(&mut self) {
        if self.bus.rom_hot {
            self.bus.rom_hot = false;
            self.bus.rom_free_since = self.bus_now();
        }
    }

    #[inline]
    pub fn add_cycles(&mut self, n: isize) {
        self.rom_cool();
        self.bus.cycles += n;
    }

    pub fn write_waitcnt(&mut self, w: WAITCNT) {
        if !PREFETCH_TOGGLE_LAW {
        } else if self.bus.prefetch_on
            && !w.gamepack_prefetch_buffer()
            && self.bus.fetch_page - 0x8 <= 5
            && !self.bus.pf_paused
        {
            let now = self.bus_now();
            let s = self.bus.wait16_s[self.bus.fetch_page as usize] as isize;
            let mut have: isize = 0;
            if now > self.bus.rom_free_since {
                let gap = (now - self.bus.rom_free_since) as isize;
                have = 8isize.min(gap / s);
                if have < 8 && gap % s != 0 {
                    // The halfword in flight lands at rom_free_since (pf_serve waits)
                    have += 1;
                    self.bus.rom_free_since = now + (s - gap % s) as CycleCount;
                }
            }
            self.bus.pf_paused = true;
            self.bus.pf_count = have as i8;
            self.bus.rom_hot = false;
        } else if w.gamepack_prefetch_buffer() && !self.bus.prefetch_on && self.bus_now() > self.bus.rom_free_since {
            self.bus.rom_next_addr = 1;
            self.bus.rom_hot = false;
            self.bus.pf_running = false;
        }
        self.update_waitcnt(w);
    }

    pub fn pf_serve_stopped(&mut self, now: CycleCount, page: isize, halves: isize) -> isize {
        let s = self.bus.wait16_s[page as usize] as isize;
        if !self.bus.pf_paused {
            self.bus.pf_paused = true;
            self.bus.pf_count = 8;
        }
        let wait = if self.bus.rom_free_since > now { (self.bus.rom_free_since - now) as isize } else { 0 };
        if self.bus.pf_count as isize >= halves {
            self.bus.pf_count -= halves as i8;
            return 1isize.max(wait);
        }
        let missing = halves - self.bus.pf_count as isize;
        self.bus.pf_paused = false;
        self.bus.pf_running = false;
        let cost = wait + self.bus.wait16_n[page as usize] as isize + (missing - 1) * s;
        self.bus.rom_free_since = now + cost as CycleCount;
        cost
    }

    #[inline]
    pub fn pf_serve(&mut self, now: CycleCount, page: isize, halves: isize) -> isize {
        if !self.bus.pf_paused {
            let s = self.bus.wait16_s[page as usize] as isize;
            let need = halves * s;
            if now <= self.bus.rom_free_since {
                self.bus.rom_free_since += need as CycleCount;
                return need;
            }
            let gap = now - self.bus.rom_free_since;
            if gap < (8 * s) as CycleCount {
                self.bus.pf_running = true;
                self.bus.rom_free_since += need as CycleCount;
                return 1isize.max(need - gap as isize); // a full buffer serves even a 32-bit fetch in one cycle
            }
        }
        self.pf_serve_stopped(now, page, halves)
    }
}

knob!(ROM_DATA_NONSEQ: bool = true);

impl Gba {
    #[inline]
    pub fn rom_access_cycles(&mut self, address: u32, is32: bool, fetch: bool) -> isize {
        let page = bits_range(address, 24, 27) as isize;
        let now = self.bus_now();
        let contiguous = now == self.bus.rom_free_since;
        let was_paused = self.bus.pf_paused;
        let seq: bool;
        if self.bus.dma_active {
            if address == self.bus.rom_next_addr {
                seq = true;
            } else if address == self.bus.rom_next_addr2 {
                seq = true;
                self.bus.rom_next_addr2 = self.bus.rom_next_addr;
                self.bus.rom_next_addr = address; // promoted; advanced below
                core::mem::swap(&mut self.bus.rom_skew, &mut self.bus.rom_skew2);
            } else if contiguous && self.bus.rom_next_addr != 1 {
                seq = true;
                let ahead = self.bus.rom_skew + (self.bus.rom_next_addr - address);
                self.bus.rom_skew2 = self.bus.rom_skew;
                self.bus.rom_skew = ahead;
                self.bus.rom_next_addr2 = self.bus.rom_next_addr;
                self.bus.rom_next_addr = address;
            } else {
                seq = false;
                self.bus.rom_skew2 = self.bus.rom_skew;
                self.bus.rom_skew = 0;
                self.bus.rom_next_addr2 = self.bus.rom_next_addr;
                self.bus.rom_next_addr = address;
            }
        } else if fetch || !ROM_DATA_NONSEQ {
            seq = address == self.bus.rom_next_addr
                && (self.bus.prefetch_on || contiguous || (fetch && self.bus.pf_paused));
        } else {
            seq = address == self.bus.rom_next_addr && contiguous && (address & 0x1FFFFu32) != 0;
        }
        // PORT: dropped when defined(fetchprof)
        let mut cost: isize;
        let mut new_free_since: CycleCount;
        if seq && fetch && (self.bus.prefetch_on || self.bus.pf_paused) {
            cost = self.pf_serve(now, page, if is32 { 2 } else { 1 });
            new_free_since = self.bus.rom_free_since;
        } else {
            if seq {
                cost =
                    (if is32 { self.bus.wait32_s[page as usize] } else { self.bus.wait16_s[page as usize] }) as isize;
            } else {
                cost =
                    (if is32 { self.bus.wait32_n[page as usize] } else { self.bus.wait16_n[page as usize] }) as isize;
            }
            new_free_since = now + cost as CycleCount;
            self.bus.pf_running = false;
            self.bus.pf_paused = !fetch && self.bus.prefetch_on;
            self.bus.pf_count = 0;
        }
        if !fetch
            && !contiguous
            && self.bus.prefetch_on
            && !self.bus.dma_active
            && !was_paused
            && self.bus.fetch_page - 0x8 <= 5
        {
            let elapsed = if now > self.bus.rom_free_since { (now - self.bus.rom_free_since) as isize } else { 0 };
            let commit = if elapsed < 64 {
                ((self.bus.pf_commit[page as usize] >> elapsed) & 1u64) != 0
            } else {
                let s = self.bus.wait16_s[page as usize] as isize;
                elapsed < 8 * s && elapsed % s == s - 1
            };
            if commit {
                cost += 1;
                new_free_since += 1;
            }
        } else if !fetch && self.bus.dma_active && self.bus.dma_first_rom {
            self.bus.dma_first_rom = false;
            if self.bus.prefetch_on && !was_paused && self.bus.fetch_page - 0x8 <= 5 {
                let s = self.bus.wait16_s[page as usize] as isize;
                let k = (now - self.bus.dma_grant_now) as isize;
                let idle = if now > self.bus.rom_free_since { (now - self.bus.rom_free_since) as isize } else { 0 };
                if k % s == 0 && idle < 8 * s {
                    cost += 1;
                    new_free_since += 1;
                }
            }
        }
        // PORT: dropped when defined(pftrace)
        self.bus.rom_next_addr = address + (if is32 { 4u32 } else { 2u32 });
        self.bus.rom_free_since = new_free_since;
        cost
    }

    #[inline(never)]
    pub fn rom_fetch_unbuffered(&mut self, now: CycleCount, page: isize, halves: isize) -> isize {
        let s = self.bus.wait16_s[page as usize] as isize;
        let mut wait: isize = 0;
        if self.bus.rom_free_since >= now {
            wait = (self.bus.rom_free_since - now) as isize;
        } else if !self.bus.pf_paused {
            let elapsed = (now - self.bus.rom_free_since) as isize;
            if elapsed < 8 * s && elapsed % s == s - 1 {
                wait = 1;
            }
        }
        let cost = wait + self.bus.wait16_n[page as usize] as isize + (halves - 1) * s;
        self.bus.rom_free_since = now + cost as CycleCount;
        self.bus.pf_paused = false;
        self.bus.pf_running = false;
        cost
    }

    #[inline]
    pub fn rom_fetch_cycles<const is32: bool>(&mut self, address: u32, page: isize) -> isize {
        let now = self.bus_now();
        let cost: isize;
        // PORT: dropped when defined(pftrace) / defined(itrace)
        if address == self.bus.rom_next_addr && (self.bus.prefetch_on || self.bus.pf_paused) {
            let unbuffered = ((address + self.bus.rom_ahead as u32) & 0x1FFFFu32) == 0
                || (if is32 {
                    (address & 2) != 0 && (self.bus.pf_paused || now > self.bus.rom_free_since)
                } else {
                    false
                });
            if unbuffered {
                cost = self.rom_fetch_unbuffered(now, page, if is32 { 2 } else { 1 });
            } else {
                cost = self.pf_serve(now, page, if is32 { 2 } else { 1 });
            }
            if PF_WAIT_UNDER_BURST {
                if cost > 1 {
                    self.bus.pf_wait_from = now;
                    self.bus.pf_wait_to = now + cost as CycleCount;
                }
            }
        } else {
            cost = if address == self.bus.rom_next_addr && now == self.bus.rom_free_since {
                (if is32 { self.bus.wait32_s[page as usize] } else { self.bus.wait16_s[page as usize] }) as isize
            } else {
                (if is32 { self.bus.wait32_n[page as usize] } else { self.bus.wait16_n[page as usize] }) as isize
            };
            self.bus.rom_free_since = now + cost as CycleCount;
            self.bus.pf_paused = false;
            self.bus.pf_running = false;
        }
        self.bus.rom_next_addr = address + (if is32 { 4u32 } else { 2u32 });
        cost
    }

    #[inline(never)]
    pub fn contend_cost(&mut self, address: u32, is32: bool, cost: isize) -> isize {
        self.bus.contended_access = true;
        self.bus.dyn_cont = true;
        let dot = (self.scheduler.cycles as i64 + self.bus.cycles as i64 - self.ppu.line_start_cycle) as isize;
        if dot >= 0 && dot < 1232 && self.ppu.vcount < 160 && !self.ppu.cont_regs_stale && address < 0x10000000u32 {
            let page = bits_range(address, 24, 27);
            let wi = (dot >> 5) as usize;
            let win: u64;
            if page == 5 {
                win = ((self.ppu.cont_pram[wi] as u64) | ((self.ppu.cont_pram[wi + 1] as u64) << 32)) >> (dot & 31);
            } else if page == 6
                && (address & 0x1FFFFu32) < (if self.ppu.dispcnt.bg_mode() >= 3 { 0x14000u32 } else { 0x10000u32 })
            {
                win = ((self.ppu.cont_bg[wi] as u64) | ((self.ppu.cont_bg[wi + 1] as u64) << 32)) >> (dot & 31);
            } else {
                return self.contend_slow(address, is32, cost);
            }
            // the first free dot (a halfword's), and for a word the one after it
            let f1 = (!win).trailing_zeros() as isize;
            if f1 < 16 {
                if !is32 {
                    return cost + f1;
                }
                let f2 = (!(win >> (f1 + 1))).trailing_zeros() as isize;
                if f2 < 16 {
                    return cost + f1 + f2;
                }
            }
        }
        self.contend_slow(address, is32, cost)
    }

    #[inline]
    pub fn access_cycles(&mut self, address: u32, is32: bool, fetch: bool) -> isize {
        if bits_range(address, 28, 31) > 0 {
            return 1;
        }
        let page = bits_range(address, 24, 27) as isize;
        if page >= 0x8 {
            if page <= 0xD {
                self.rom_access_cycles(address, is32, fetch)
            } else {
                self.bus.wait16_n[page as usize] as isize // SRAM: 8-bit bus, same cost either way
            }
        } else {
            let c = (if is32 { self.bus.wait32_n[page as usize] } else { self.bus.wait16_n[page as usize] }) as isize;
            if self.bus.contended[page as usize] { self.contend_cost(address, is32, c) } else { c }
        }
    }
}

pub fn write_stub_u32(bios: &mut [u8], offset: isize, value: u32) {
    bios[(offset + 0) as usize] = value as u8;
    bios[(offset + 1) as usize] = (value >> 8) as u8;
    bios[(offset + 2) as usize] = (value >> 16) as u8;
    bios[(offset + 3) as usize] = (value >> 24) as u8;
}

impl Gba {
    /// Nim `new_bus`: reads the BIOS file (when `bios_path` names one), then
    /// builds the bus with `new_bus_from_bytes`.
    /// PORT: Nim's `open`/`readBytes` raise on an I/O error, uncaught; this
    /// panics instead, keeping the settled `-> Bus` signature.
    pub fn new_bus(&mut self, bios_path: &str) -> Bus {
        let bios: Option<Vec<u8>> = if bios_path != "" && std::path::Path::new(bios_path).is_file() {
            Some(std::fs::read(bios_path).expect("cannot read the BIOS file"))
        } else {
            None
        };
        self.new_bus_from_bytes(bios.as_deref())
    }

    /// PORT: no Nim counterpart as a separate proc: `new_bus` after its file
    /// read, for hosts without a file system. `bios`: the BIOS image (Nim reads
    /// at most 0x4000 bytes into a zeroed buffer; so does this), or `None` for
    /// the stub BIOS (Nim: no path, or no such file).
    pub fn new_bus_from_bytes(&mut self, bios: Option<&[u8]>) -> Bus {
        let mut result = Bus::default();
        // PORT: `result.sched = gba.scheduler` is gone (write gba.scheduler).
        result.cycles = 0;
        result.rom_ahead = 8;
        result.fetch_page = 0xFFFFFFFFu32; // no fetch page cached yet
        result.fetch_key = 0xFFFFFFFFu32;
        result.bios = vec![0u8; 0x4000];
        // PORT: `rom_ptr` is gone (read gba.cartridge.rom).
        result.rom_len = self.cartridge.rom.len() as u32;
        if let Some(b) = bios {
            let n = b.len().min(result.bios.len());
            result.bios[..n].copy_from_slice(&b[..n]);
        } else {
            result.stub_bios = true;
            for seg in HLE_BIOS_SEGMENTS {
                for (i, b) in seg.1.iter().enumerate() {
                    result.bios[seg.0 as usize + i] = *b;
                }
            }
            let mut sum = 0u32;
            for a in (0..=0x3FFCisize).step_by(4) {
                if a != HLE_BIOS_CHECKSUM_FIX {
                    for k in 0..=3isize {
                        sum += (result.bios[(a + k) as usize] as u32) << (8 * k);
                    }
                }
            }
            write_stub_u32(&mut result.bios, HLE_BIOS_CHECKSUM_FIX, 0xBAAE187Fu32 - sum);
        }
        // PORT: constructor rule (PORT_NOTES): install, call on gba, take it back.
        self.bus = result;
        let g = self.new_gpio();
        self.bus.gpio = g;
        // PORT: always non-nil (gba.cartridge != nil)
        let code = self.cartridge.game_code();
        self.bus.tilt_present = true && [b"KYGE", b"KYGJ", b"KYGP", b"KHPJ"].iter().any(|c| code.as_slice() == &c[..]);
        self.update_waitcnt(WAITCNT(0)); // reset-state waitstates
        core::mem::take(&mut self.bus)
    }
}

#[inline]
pub fn bus_page(address: u32) -> isize {
    bits_range(address, 24, 27) as isize
}

pub const TILT_X_CENTER: isize = 0x392;
pub const TILT_Y_CENTER: isize = 0x3A0;
pub const TILT_RANGE: isize = 0xE0; // counts per 1.0 of frontend input

impl Gba {
    #[inline]
    pub fn tilt_hit(&mut self, address: u32) -> bool {
        self.bus.tilt_present && (address & 0xFFFFu32) >= 0x8000u32
    }
}

pub fn tilt_sample(input: f64, center: isize) -> u16 {
    0isize.max(0xFFFisize.min(center + (TILT_RANGE as f64 * input) as isize)) as u16
}

impl Gba {
    pub fn tilt_read(&mut self, address: u32) -> u8 {
        match address & 0xFF00u32 {
            0x8200u32 => (self.bus.tilt_x & 0xFF) as u8,
            0x8300u32 => (((self.bus.tilt_x >> 8) & 0xF) | 0x80) as u8, // bit7 = ready
            0x8400u32 => (self.bus.tilt_y & 0xFF) as u8,
            0x8500u32 => ((self.bus.tilt_y >> 8) & 0xF) as u8,
            _ => 0xFFu8,
        }
    }

    pub fn tilt_write(&mut self, address: u32, value: u8) {
        match address & 0xFF00u32 {
            0x8000u32 => {
                if value == 0x55 {
                    self.bus.tilt_armed = true;
                }
            }
            0x8100u32 => {
                if value == 0xAA && self.bus.tilt_armed {
                    self.bus.tilt_armed = false;
                    self.bus.tilt_x = tilt_sample(self.bus.tilt_in_x, TILT_X_CENTER);
                    self.bus.tilt_y = tilt_sample(self.bus.tilt_in_y, TILT_Y_CENTER);
                }
            }
            _ => {}
        }
    }
}

// ---- low-level pointer reads (bus.nim 548-567) ----

// PORT: bus.nim 548-567 ("low-level pointer reads"), ported ahead of the rest
// of the file because every translator needs them: they replace every
// `cast[ptr uint16/uint32](addr buf[i])[]` in the core (little-endian, as the
// Nim casts are on every target dingbat builds for). The `_raw` forms took a
// `ptr UncheckedArray[byte]` (bus.fetch_ptr); here they take the slice that
// pointer pointed into (see `fetch_buf`).

#[inline(always)]
pub fn read_u16_ptr(buf: &[u8], offset: u32) -> u16 {
    let o = offset as usize;
    u16::from_le_bytes(*buf[o..].first_chunk::<2>().unwrap())
}

#[inline(always)]
pub fn read_u32_ptr(buf: &[u8], offset: u32) -> u32 {
    let o = offset as usize;
    u32::from_le_bytes(*buf[o..].first_chunk::<4>().unwrap())
}

#[inline(always)]
pub fn read_u16_ptr_raw(p: &[u8], offset: u32) -> u16 {
    read_u16_ptr(p, offset)
}

#[inline(always)]
pub fn read_u32_ptr_raw(p: &[u8], offset: u32) -> u32 {
    read_u32_ptr(p, offset)
}

#[inline(always)]
pub fn write_u16_ptr(buf: &mut [u8], offset: u32, val: u16) {
    let o = offset as usize;
    buf[o..o + 2].copy_from_slice(&val.to_le_bytes());
}

#[inline(always)]
pub fn write_u32_ptr(buf: &mut [u8], offset: u32, val: u32) {
    let o = offset as usize;
    buf[o..o + 4].copy_from_slice(&val.to_le_bytes());
}

// ---- video stores (bus.nim 569-610) ----

// PORT: Nim's `vid_store16(ppu, buf, ...)` takes the PPU and one of its own
// buffers (pram or vram) and touches only `ppu.render_dirty` besides the
// buffer; here it takes those two fields, borrowed apart:
// `vid_store16(&mut gba.ppu.render_dirty, &mut gba.ppu.pram, o, v)`.
#[inline]
pub fn vid_store16(render_dirty: &mut bool, buf: &mut [u8], offset: u32, val: u16) {
    if read_u16_ptr(buf, offset) != val {
        *render_dirty = true;
        write_u16_ptr(buf, offset, val);
    }
}

#[inline]
pub fn vid_store32(render_dirty: &mut bool, buf: &mut [u8], offset: u32, val: u32) {
    if read_u32_ptr(buf, offset) != val {
        *render_dirty = true;
        write_u32_ptr(buf, offset, val);
    }
}

pub const OAM_CONT_MASK16: [u16; 4] = [0xC3FFu16, 0xC000u16, 0u16, 0u16];

impl Gba {
    #[inline]
    pub fn oam_store16(&mut self, offset: u32, val: u16) {
        self.ppu.oam_view_stale = true; // as every OAM store (serialized); see oam_touched
        let old = read_u16_ptr(&self.ppu.oam[..], offset);
        if old != val {
            self.ppu.render_dirty = true;
            write_u16_ptr(&mut self.ppu.oam[..], offset, val);
            if ((old ^ val) & OAM_CONT_MASK16[((offset >> 1) & 3) as usize]) != 0 {
                let e = offset & !7u32;
                let a0 = if (offset & 2) == 0 { old } else { read_u16_ptr(&self.ppu.oam[..], e) };
                let a1 = if (offset & 2) != 0 { old } else { read_u16_ptr(&self.ppu.oam[..], e + 2) };
                self.cont_obj_entry_moved((offset >> 3) as isize, a0, a1);
            }
        }
    }

    #[inline]
    pub fn oam_store32(&mut self, offset: u32, val: u32) {
        self.ppu.oam_view_stale = true; // as every OAM store (serialized); see oam_touched
        let old = read_u32_ptr(&self.ppu.oam[..], offset);
        if old != val {
            self.ppu.render_dirty = true;
            write_u32_ptr(&mut self.ppu.oam[..], offset, val);
            if (offset & 4) == 0 && ((old ^ val) & 0xC000C3FFu32) != 0 {
                self.cont_obj_entry_moved((offset >> 3) as isize, old as u16, (old >> 16) as u16);
            }
        }
    }

    // ROM reads: the buffer is sized to the next power of two >= the cart; reads
    // past it return the open-bus pattern

    #[inline]
    pub fn rom_read8(&mut self, address: u32) -> u8 {
        let idx = address & 0x01FFFFFFu32;
        if idx < self.bus.rom_len { self.cartridge.rom[idx as usize] } else { rom_open_bus(idx) }
    }

    #[inline]
    pub fn rom_read16(&mut self, address: u32) -> u16 {
        let idx = address & 0x01FFFFFFu32;
        if idx + 1 < self.bus.rom_len {
            read_u16_ptr_raw(&self.cartridge.rom, idx)
        } else {
            (rom_open_bus(idx) as u16) | ((rom_open_bus(idx + 1) as u16) << 8)
        }
    }

    #[inline]
    pub fn rom_read32(&mut self, address: u32) -> u32 {
        let idx = address & 0x01FFFFFFu32;
        if idx + 3 < self.bus.rom_len {
            read_u32_ptr_raw(&self.cartridge.rom, idx)
        } else {
            (rom_open_bus(idx) as u32)
                | ((rom_open_bus(idx + 1) as u32) << 8)
                | ((rom_open_bus(idx + 2) as u32) << 16)
                | ((rom_open_bus(idx + 3) as u32) << 24)
        }
    }

    // ---- internal read implementations ----

    #[inline]
    pub fn vram_mirror_dead(&mut self, a: u32) -> bool {
        (a & 0x1C000u32) == 0x18000u32 && self.bitmap()
    }

    #[inline]
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn read_byte_internal(&mut self, address: u32) -> u8 {
        #[cfg(feature = "cpu_testbus")]
        {
            return gba_testbus_peek.with(|h| h.get()).unwrap()(self, 1, address) as u8;
        }
        if bits_range(address, 28, 31) > 0 {
            return self.read_open_bus_value(address);
        }
        match bits_range(address, 24, 27) {
            0x0 => {
                if bits_range(self.cpu.r[15], 24, 27) == 0 {
                    self.bus.bios[(address & 0x3FFFu32) as usize]
                } else if (address & 0x00FFFFFFu32) >= 0x4000u32 && !self.bus.dma_active {
                    self.read_open_bus_value(address)
                } else {
                    let shift = (address & 3) * 8;
                    (self.bus.bios_latch >> shift) as u8
                }
            }
            0x1 => self.read_open_bus_value(address),
            0x2 => self.bus.ew_buf()[(address & self.bus.ew_mask) as usize],
            0x3 => self.bus.wram_chip[(address & 0x7FFFu32) as usize],
            0x4 => self.mmio_read(address),
            0x5 => self.ppu.pram[(address & 0x3FFu32) as usize],
            0x6 => {
                let mut a = 0x1FFFFu32 & address;
                if self.vram_mirror_dead(a) {
                    return 0;
                }
                if a > 0x17FFFu32 {
                    a -= 0x8000u32;
                }
                self.ppu.vram[a as usize]
            }
            0x7 => self.ppu.oam[(address & 0x3FFu32) as usize],
            0x8 | 0x9 | 0xA | 0xB | 0xC | 0xD => {
                if address_in_gpio(address) && self.bus.gpio.allow_reads {
                    self.gpio_read(address)
                } else if self.storage.eeprom_at(address) {
                    self.storage_read(address)
                } else {
                    self.rom_read8(address)
                }
            }
            0xE | 0xF => {
                if self.tilt_hit(address) {
                    self.tilt_read(address)
                } else {
                    self.storage_read(address)
                }
            }
            _ => panic!("Unmapped bus read: {}", hex_str_u32(address, true)),
        }
    }

    #[inline]
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn read_half_internal(&mut self, address: u32) -> u16 {
        #[cfg(feature = "cpu_testbus")]
        {
            return gba_testbus_peek.with(|h| h.get()).unwrap()(self, 2, address) as u16;
        }
        let orig = address;
        let address = address & !1u32;
        if bits_range(address, 28, 31) > 0 {
            return (self.read_open_bus_word(address) >> ((address & 2) * 8)) as u16;
        }
        match bits_range(address, 24, 27) {
            0x0 => {
                if bits_range(self.cpu.r[15], 24, 27) == 0 {
                    read_u16_ptr(&self.bus.bios, address & 0x3FFFu32)
                } else if (address & 0x00FFFFFFu32) >= 0x4000u32 && !self.bus.dma_active {
                    (self.read_open_bus_word(address) >> ((address & 2) * 8)) as u16
                } else {
                    let shift = (address & 2) * 8;
                    (self.bus.bios_latch >> shift) as u16
                }
            }
            0x1 => (self.read_open_bus_word(address) >> ((address & 2) * 8)) as u16,
            0x2 => read_u16_ptr_raw(self.bus.ew_buf(), address & self.bus.ew_mask),
            0x3 => read_u16_ptr(&self.bus.wram_chip[..], address & 0x7FFFu32),
            0x4 => {
                let lo = self.read_byte_internal(address) as u16;
                let hi = self.read_byte_internal(address + 1) as u16;
                lo | (hi << 8)
            }
            0x5 => read_u16_ptr(&self.ppu.pram[..], address & 0x3FFu32),
            0x6 => {
                let mut a = 0x1FFFFu32 & address;
                if self.vram_mirror_dead(a) {
                    return 0;
                }
                if a > 0x17FFFu32 {
                    a -= 0x8000u32;
                }
                read_u16_ptr(&self.ppu.vram[..], a)
            }
            0x7 => read_u16_ptr(&self.ppu.oam[..], address & 0x3FFu32),
            0x8 | 0x9 | 0xA | 0xB | 0xC | 0xD => {
                if address_in_gpio(address) && self.bus.gpio.allow_reads {
                    self.gpio_read(address) as u16
                } else if self.storage.eeprom_at(address) {
                    self.storage_read(address) as u16
                } else {
                    self.rom_read16(address)
                }
            }
            0xE | 0xF => {
                if self.tilt_hit(address) {
                    (self.tilt_read(orig) as u16) * 0x0101u16
                } else {
                    self.read_half_storage(orig)
                }
            }
            _ => panic!("Unmapped bus read_half: {}", hex_str_u32(address, true)),
        }
    }

    #[inline]
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn read_word_internal(&mut self, address: u32) -> u32 {
        #[cfg(feature = "cpu_testbus")]
        {
            return gba_testbus_peek.with(|h| h.get()).unwrap()(self, 4, address);
        }
        let orig = address;
        let address = address & !3u32;
        if bits_range(address, 28, 31) > 0 {
            return self.read_open_bus_word(address);
        }
        match bits_range(address, 24, 27) {
            0x0 => {
                if bits_range(self.cpu.r[15], 24, 27) == 0 {
                    read_u32_ptr(&self.bus.bios, address & 0x3FFFu32)
                } else if (address & 0x00FFFFFFu32) >= 0x4000u32 && !self.bus.dma_active {
                    self.read_open_bus_word(address)
                } else {
                    self.bus.bios_latch
                }
            }
            0x1 => self.read_open_bus_word(address),
            0x2 => read_u32_ptr_raw(self.bus.ew_buf(), address & self.bus.ew_mask),
            0x3 => read_u32_ptr(&self.bus.wram_chip[..], address & 0x7FFFu32),
            0x4 => {
                let b0 = self.read_byte_internal(address) as u32;
                let b1 = self.read_byte_internal(address + 1) as u32;
                let b2 = self.read_byte_internal(address + 2) as u32;
                let b3 = self.read_byte_internal(address + 3) as u32;
                b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
            }
            0x5 => read_u32_ptr(&self.ppu.pram[..], address & 0x3FFu32),
            0x6 => {
                let mut a = 0x1FFFFu32 & address;
                if self.vram_mirror_dead(a) {
                    return 0;
                }
                if a > 0x17FFFu32 {
                    a -= 0x8000u32;
                }
                read_u32_ptr(&self.ppu.vram[..], a)
            }
            0x7 => read_u32_ptr(&self.ppu.oam[..], address & 0x3FFu32),
            0x8 | 0x9 | 0xA | 0xB | 0xC | 0xD => {
                if address_in_gpio(address) && self.bus.gpio.allow_reads {
                    self.gpio_read(address) as u32
                } else if self.storage.eeprom_at(address) {
                    self.storage_read(address) as u32
                } else {
                    self.rom_read32(address)
                }
            }
            0xE | 0xF => {
                if self.tilt_hit(address) {
                    (self.tilt_read(orig) as u32) * 0x01010101u32
                } else {
                    self.read_word_storage(orig)
                }
            }
            _ => panic!("Unmapped bus read_word: {}", hex_str_u32(address, true)),
        }
    }

    // PORT: dropped when defined(linkTrace) (chipWatch) and
    // when defined(mp2kwcensus) (wcWatch); both are no-ops in Nim's default build.

    /// Nim `template sndWatch(bus, a, w, v)`.
    #[inline(always)]
    pub fn snd_watch(&mut self, a: u32, w: isize, v: u32) {
        if (a - self.bus.snd_wbase) < self.bus.snd_wlen {
            self.mp2k_sound_write(a, w, v);
        }
    }

    pub fn write_byte_internal(&mut self, address: u32, value: u8) {
        if bits_range(address, 28, 31) > 0 {
            return;
        }
        if !self.cpu.refill_pending && address <= self.cpu.r[15] && address >= self.cpu.r[15] - 4 {
            self.fill_pipeline();
        }
        match bits_range(address, 24, 27) {
            0x2 => {
                self.snd_watch(address, 1, value as u32);
                let m = self.bus.ew_mask;
                self.bus.ew_buf_mut()[(address & m) as usize] = value;
            }
            0x3 => {
                self.snd_watch(address, 1, value as u32);
                self.bus.wram_chip[(address & 0x7FFFu32) as usize] = value;
            }
            0x4 => self.mmio_write(address, value),
            0x5 => {
                vid_store16(
                    &mut self.ppu.render_dirty,
                    &mut self.ppu.pram[..],
                    address & 0x3FEu32,
                    0x0101u16 * value as u16,
                );
            }
            0x6 => {
                let limit: u32 = if self.bitmap() { 0x13FFFu32 } else { 0x0FFFFu32 };
                let mut a = 0x1FFFEu32 & address;
                if self.vram_mirror_dead(a) {
                    return;
                }
                if a > 0x17FFFu32 {
                    a -= 0x8000u32;
                }
                if a <= limit {
                    vid_store16(&mut self.ppu.render_dirty, &mut self.ppu.vram[..], a, 0x0101u16 * value as u16);
                }
            }
            0x7 => {} // can't write bytes to oam
            0x8 | 0xD => {
                if address_in_gpio(address) {
                    self.gpio_write(address, value);
                } else if self.storage.eeprom_at(address) {
                    self.storage_write(address, value);
                }
            }
            0xE | 0xF => {
                if self.tilt_hit(address) {
                    self.tilt_write(address, value);
                } else {
                    self.storage_write(address, value);
                }
            }
            _ => {} // PORT: log("Unmapped write") is a no-op unless -d:log
        }
    }

    pub fn write_half_internal(&mut self, address: u32, value: u16) {
        if bits_range(address, 28, 31) > 0 {
            return;
        }
        let orig = address;
        let address = address & !1u32;
        if !self.cpu.refill_pending && address <= self.cpu.r[15] && address >= self.cpu.r[15] - 4 {
            self.fill_pipeline();
        }
        match bits_range(address, 24, 27) {
            0x2 => {
                self.snd_watch(address, 2, value as u32);
                let m = self.bus.ew_mask;
                write_u16_ptr(self.bus.ew_buf_mut(), address & m, value);
            }
            0x3 => {
                self.snd_watch(address, 2, value as u32);
                write_u16_ptr(&mut self.bus.wram_chip[..], address & 0x7FFFu32, value);
            }
            0x4 => {
                if (address & 0xFFFFFFu32) == 0x132u32 {
                    // KEYCNT: one 16-bit store, so the keypad IRQ check never sees half
                    self.write_keycnt16(value);
                } else {
                    self.write_byte_internal(address, value as u8);
                    self.write_byte_internal(address + 1, (value >> 8) as u8);
                }
            }
            0x5 => {
                vid_store16(&mut self.ppu.render_dirty, &mut self.ppu.pram[..], address & 0x3FFu32, value);
            }
            0x6 => {
                let mut a = 0x1FFFFu32 & address;
                if self.vram_mirror_dead(a) {
                    return;
                }
                if a > 0x17FFFu32 {
                    a -= 0x8000u32;
                }
                vid_store16(&mut self.ppu.render_dirty, &mut self.ppu.vram[..], a, value);
            }
            0x7 => {
                self.oam_store16(address & 0x3FFu32, value);
            }
            0x8 | 0xD => {
                if address_in_gpio(address) {
                    self.gpio_write(address, value as u8);
                } else if self.storage.eeprom_at(address) {
                    self.storage_write(address, value as u8);
                }
            }
            0xE | 0xF => {
                let b = (value >> (8u32 * (orig & 1u32))) as u8;
                if self.tilt_hit(orig) {
                    self.tilt_write(orig, b);
                } else {
                    self.storage_write(orig, b);
                }
            }
            _ => {} // PORT: log("Unmapped write half") is a no-op unless -d:log
        }
    }

    pub fn write_word_internal(&mut self, address: u32, value: u32) {
        if bits_range(address, 28, 31) > 0 {
            return;
        }
        let orig = address;
        let address = address & !3u32;
        if !self.cpu.refill_pending && address <= self.cpu.r[15] && address >= self.cpu.r[15] - 4 {
            self.fill_pipeline();
        }
        match bits_range(address, 24, 27) {
            0x2 => {
                self.snd_watch(address, 4, value);
                let m = self.bus.ew_mask;
                write_u32_ptr(self.bus.ew_buf_mut(), address & m, value);
            }
            0x3 => {
                self.snd_watch(address, 4, value);
                write_u32_ptr(&mut self.bus.wram_chip[..], address & 0x7FFFu32, value);
            }
            0x4 => {
                if (address & 0xFFFFFFu32) == 0x130u32 {
                    // Word store over KEYINPUT (read-only) + KEYCNT: KEYCNT in one store
                    self.write_byte_internal(address, value as u8);
                    self.write_byte_internal(address + 1, (value >> 8) as u8);
                    self.write_keycnt16((value >> 16) as u16);
                } else {
                    self.write_byte_internal(address, value as u8);
                    self.write_byte_internal(address + 1, (value >> 8) as u8);
                    self.write_byte_internal(address + 2, (value >> 16) as u8);
                    self.write_byte_internal(address + 3, (value >> 24) as u8);
                }
            }
            0x5 => {
                vid_store32(&mut self.ppu.render_dirty, &mut self.ppu.pram[..], address & 0x3FFu32, value);
            }
            0x6 => {
                let mut a = 0x1FFFFu32 & address;
                if self.vram_mirror_dead(a) {
                    return;
                }
                if a > 0x17FFFu32 {
                    a -= 0x8000u32;
                }
                vid_store32(&mut self.ppu.render_dirty, &mut self.ppu.vram[..], a, value);
            }
            0x7 => {
                self.oam_store32(address & 0x3FFu32, value);
            }
            0x8 | 0xD => {
                if address_in_gpio(address) {
                    self.gpio_write(address, value as u8);
                } else if self.storage.eeprom_at(address) {
                    self.storage_write(address, value as u8);
                }
            }
            0xE | 0xF => {
                let b = (value >> (8u32 * (orig & 3u32))) as u8;
                if self.tilt_hit(orig) {
                    self.tilt_write(orig, b);
                } else {
                    self.storage_write(orig, b);
                }
            }
            _ => {} // PORT: log("Unmapped write word") is a no-op unless -d:log
        }
    }

    // ---- MEMCNT bit 0: the swap ----

    #[inline]
    pub fn swap_privileged(&mut self) -> bool {
        (self.bus.swap_fetching && !self.bus.dma_active) || bits_range(self.cpu.r[15], 24, 31) == 0x02u32
    }

    pub fn swap_bios_word(&mut self, address: u32) -> u32 {
        if self.swap_privileged() {
            read_u32_ptr(&self.bus.bios, address & 0x3FFCu32)
        } else if (address & 0x00FFFFFFu32) >= 0x4000u32 && !self.bus.dma_active {
            self.read_open_bus_word(address)
        } else {
            self.bus.bios_latch
        }
    }

    pub fn swap_low_word(&mut self, address: u32) -> u32 {
        if bits_range(address, 24, 27) == 0x2 { self.swap_bios_word(address) } else { self.read_open_bus_word(address) }
    }

    #[inline(never)]
    pub fn swap_read_byte(&mut self, address: u32) -> u8 {
        if bits_range(address, 24, 27) < 0x2 {
            self.read_byte_internal(address ^ 0x02000000u32)
        } else {
            (self.swap_low_word(address & !3u32) >> ((address & 3) * 8)) as u8
        }
    }

    #[inline(never)]
    pub fn swap_read_half(&mut self, address: u32) -> u16 {
        if bits_range(address, 24, 27) < 0x2 {
            self.read_half_internal(address ^ 0x02000000u32)
        } else {
            (self.swap_low_word(address & !3u32) >> ((address & 2) * 8)) as u16
        }
    }

    #[inline(never)]
    pub fn swap_read_word(&mut self, address: u32) -> u32 {
        if bits_range(address, 24, 27) < 0x2 {
            self.read_word_internal(address ^ 0x02000000u32)
        } else {
            self.swap_low_word(address & !3u32)
        }
    }

    /// Nim `template swap_smc(bus, address)`.
    #[inline(always)]
    pub fn swap_smc(&mut self, address: u32) {
        let a = address & !3u32;
        if !self.cpu.refill_pending && a <= self.cpu.r[15] && a >= self.cpu.r[15] - 4 {
            self.fill_pipeline();
        }
    }

    #[inline(never)]
    pub fn swap_write_byte(&mut self, address: u32, value: u8) {
        if bits_range(address, 24, 27) < 0x2 {
            // the BIOS and unused memory ignore it
            self.swap_smc(address);
            self.write_byte_internal(address ^ 0x02000000u32, value);
        }
    }

    #[inline(never)]
    pub fn swap_write_half(&mut self, address: u32, value: u16) {
        if bits_range(address, 24, 27) < 0x2 {
            self.swap_smc(address);
            self.write_half_internal(address ^ 0x02000000u32, value);
        }
    }

    #[inline(never)]
    pub fn swap_write_word(&mut self, address: u32, value: u32) {
        if bits_range(address, 24, 27) < 0x2 {
            self.swap_smc(address);
            self.write_word_internal(address ^ 0x02000000u32, value);
        }
    }

    pub fn read_byte_mapped(&mut self, address: u32) -> u8 {
        if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            self.swap_read_byte(address)
        } else {
            self.read_byte_internal(address)
        }
    }

    pub fn read_half_mapped(&mut self, address: u32) -> u16 {
        if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            self.swap_read_half(address)
        } else {
            self.read_half_internal(address)
        }
    }

    pub fn read_word_mapped(&mut self, address: u32) -> u32 {
        if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            self.swap_read_word(address)
        } else {
            self.read_word_internal(address)
        }
    }

    pub fn write_byte_mapped(&mut self, address: u32, value: u8) {
        if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            self.swap_write_byte(address, value);
        } else {
            self.write_byte_internal(address, value);
        }
    }

    pub fn write_half_mapped(&mut self, address: u32, value: u16) {
        if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            self.swap_write_half(address, value);
        } else {
            self.write_half_internal(address, value);
        }
    }

    pub fn write_word_mapped(&mut self, address: u32, value: u32) {
        if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            self.swap_write_word(address, value);
        } else {
            self.write_word_internal(address, value);
        }
    }
}
