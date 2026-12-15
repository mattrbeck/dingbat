// Hot path: clippy's rewrites of these shapes cost GBA 2-2.7% more
// instructions retired (measured 2026-12-10), so they stay as tuned.
#![allow(
    clippy::assign_op_pattern,
    clippy::collapsible_if,
    clippy::collapsible_match,
    clippy::manual_range_contains,
    clippy::manual_range_patterns,
    clippy::manual_rotate
)]

use super::*;

// The bus from the instruction-fetch fast path on; the rest is bus.rs.

// ---- Instruction-fetch fast path ----

/// IMM_FETCH_WAIT's pages: fetches longer than a cycle that were measured
/// (board WRAM, the gamepak). An IWRAM fetch takes one cycle, so no request
/// lands inside it.
#[inline]
pub fn imm_fetch_page(page: u32) -> bool {
    page == 0x2 || (page >= 0x8 && page <= 0xD)
}

impl Gba {
    pub fn install_fetch_cache(&mut self, page: u32) -> bool {
        if DMA_ACCESS_WINDOW {
            if (self.bus.sync_bits & 2) != 0 {
                return false;
            }
        }
        if IMM_FETCH_WAIT {
            if (self.bus.sync_bits & 1) != 0 && imm_fetch_page(page) {
                return false;
            }
        }
        if FIFO_FETCH_WINDOW {
            if (self.bus.sync_bits & 16) != 0 && imm_fetch_page(page) {
                return false;
            }
        }
        if IRQ_LAST_WAITS {
            if (self.bus.sync_bits & 8) != 0 {
                return false;
            }
        }
        match page {
            0x2 => {
                if (self.bus.sync_bits & SB_SWAP) != 0 {
                    return false;
                }
                self.bus.fetch_buf = if self.bus.ewram_off { FetchBuf::WramChip } else { FetchBuf::WramBoard };
                self.bus.fetch_mask = self.bus.ew_mask;
            }
            0x3 => {
                if (self.bus.sync_bits & SB_SWAP) != 0 {
                    return false;
                }
                self.bus.fetch_buf = FetchBuf::WramChip;
                self.bus.fetch_mask = 0x7FFFu32;
            }
            0x8 | 0x9 | 0xA | 0xB | 0xC => {
                self.bus.fetch_buf = FetchBuf::Rom;
                self.bus.fetch_mask = self.cartridge.rom_mask;
            }
            _ => {
                return false;
            }
        }
        self.bus.fetch_page = page;
        self.bus.fetch_key = page;
        self.bus.fetch_c16 = self.bus.wait16_n[page as usize] as isize;
        self.bus.fetch_c32 = self.bus.wait32_n[page as usize] as isize;
        true
    }
}

// Nothing reads OBUS_LEAD: it stamps the halves of a per-halfword open-bus
// latch (docs/dev/playtest-bugs.md §13) that is not built here. With it, the
// mGBA suite's Break test moved only in 34-read steps.
knob!(OBUS_LEAD: isize = 0);
knob!(OBUS_BOUNDARY_HALF: bool = true);

impl Gba {
    /// A gamepak fetch off the hot stream, entered as a tail call so the hot
    /// and on-chip fetches need no stack frame.
    #[inline(never)]
    pub fn fetch_half_rom_cold(&mut self, address: u32, page: u32) -> u16 {
        self.rom_cool();
        let c = if self.bus.dma_active {
            self.rom_access_cycles(address, false, true)
        } else {
            self.rom_fetch_cycles::<false>(address, page as usize)
        };
        self.bus.cycles += c;
        if self.bus.rom_free_since == self.bus_now() {
            self.bus.rom_hot = true;
        }
        read_u16_ptr_raw(self.fetch_buf(), (address & self.bus.fetch_mask) & !1u32)
    }

    #[inline]
    pub fn fetch_half_cached(&mut self, address: u32, page: u32) -> u16 {
        if page >= 0x8 {
            if self.bus.rom_hot && address == self.bus.rom_next_addr {
                if PF_WAIT_UNDER_BURST {
                    if self.bus.prefetch_on {
                        self.bus.pf_wait_from = self.bus_now();
                        self.bus.pf_wait_to = self.bus.pf_wait_from + self.bus.wait16_s[page as usize] as CycleCount;
                    }
                }
                self.bus.cycles += self.bus.wait16_s[page as usize] as isize;
                self.bus.rom_next_addr = address + 2;
            } else {
                return self.fetch_half_rom_cold(address, page);
            }
        } else {
            self.bus.cycles += self.bus.fetch_c16;
        }
        // Every call here is a tail call: no stack frame on these paths.
        let o = (address & self.bus.fetch_mask) & !1u32;
        match self.fetch_mem().get(o as usize..o as usize + 2) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]),
            None => self.fetch_half_unmapped(o),
        }
    }

    /// Panics as the plain read does (`fetch_buf`, then the slice).
    #[cold]
    #[inline(never)]
    pub fn fetch_half_unmapped(&self, o: u32) -> u16 {
        read_u16_ptr_raw(self.fetch_buf(), o)
    }

    #[inline]
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn fetch_half(&mut self, address: u32) -> u16 {
        #[cfg(feature = "cpu_testbus")]
        {
            return GBA_TESTBUS_READ.with(|h| h.get()).unwrap()(self, 0, 2, address) as u16;
        }
        let page = bits_range(address, 24, 27);
        if page == self.bus.fetch_key || self.install_fetch_cache(page) {
            self.fetch_half_cached(address, page)
        } else {
            self.fetch_half_miss(address)
        }
    }

    /// As fetch_half_rom_cold.
    #[inline(never)]
    pub fn fetch_word_rom_cold(&mut self, address: u32, page: u32) -> u32 {
        self.rom_cool();
        let c = if self.bus.dma_active {
            self.rom_access_cycles(address, true, true)
        } else {
            self.rom_fetch_cycles::<true>(address, page as usize)
        };
        self.bus.cycles += c;
        if self.bus.rom_free_since == self.bus_now() {
            self.bus.rom_hot = true;
        }
        read_u32_ptr_raw(self.fetch_buf(), (address & self.bus.fetch_mask) & !3u32)
    }

    #[inline]
    pub fn fetch_word_cached(&mut self, address: u32, page: u32) -> u32 {
        if page >= 0x8 {
            if self.bus.rom_hot && address == self.bus.rom_next_addr {
                if PF_WAIT_UNDER_BURST {
                    if self.bus.prefetch_on {
                        self.bus.pf_wait_from = self.bus_now();
                        self.bus.pf_wait_to = self.bus.pf_wait_from + self.bus.wait32_s[page as usize] as CycleCount;
                    }
                }
                self.bus.cycles += self.bus.wait32_s[page as usize] as isize;
                self.bus.rom_next_addr = address + 4;
            } else {
                return self.fetch_word_rom_cold(address, page);
            }
        } else {
            self.bus.cycles += self.bus.fetch_c32;
        }
        // Every call here is a tail call: no stack frame on these paths.
        let o = (address & self.bus.fetch_mask) & !3u32;
        match self.fetch_mem().get(o as usize..o as usize + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => self.fetch_word_unmapped(o),
        }
    }

    /// Panics as the plain read does (`fetch_buf`, then the slice).
    #[cold]
    #[inline(never)]
    pub fn fetch_word_unmapped(&self, o: u32) -> u32 {
        read_u32_ptr_raw(self.fetch_buf(), o)
    }

    #[inline]
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn fetch_word(&mut self, address: u32) -> u32 {
        #[cfg(feature = "cpu_testbus")]
        {
            return GBA_TESTBUS_READ.with(|h| h.get()).unwrap()(self, 0, 4, address);
        }
        let page = bits_range(address, 24, 27);
        if page == self.bus.fetch_key || self.install_fetch_cache(page) {
            self.fetch_word_cached(address, page)
        } else {
            self.fetch_word_miss(address)
        }
    }

    // ---- Public read/write with cycle accounting ----

    pub fn catch_up_slow(&mut self) {
        self.bus.in_catch_up = true;
        while self.bus.cycles > 0 {
            let pending = self.bus.cycles;
            self.bus.cycles = 0;
            self.bus.synced += pending;
            self.sched_tick(pending);
        }
        self.bus.in_catch_up = false;
    }

    #[inline]
    pub fn catch_up(&mut self) {
        if self.scheduler.dispatching {
            return;
        }
        let target = self.bus_now();
        if target < self.scheduler.next_event {
            self.scheduler.cycles = target;
            self.bus.synced += self.bus.cycles;
            self.bus.cycles = 0;
        } else {
            self.catch_up_slow();
        }
    }

    #[inline]
    pub fn catch_up_access(&mut self, cost: isize) {
        self.bus.access_end = self.bus_now();
        self.bus.access_start = self.bus.access_end - cost as CycleCount;
        self.catch_up();
    }

    #[inline(never)]
    pub fn imm_post_grant(&mut self) {
        self.bus.imm_post = false;
        self.bus.sync_bits = self.bus.sync_bits & !4u8;
        self.request_immediate(false);
        if self.bus.swp_lock {
            return;
        }
        self.run_pending();
    }

    pub fn imm_pre_grant(&mut self, cost: isize) {
        self.bus.cycles -= cost;
        self.catch_up(); // the one-cycle retry may take it here
        self.bus.cycles += cost;
        if !self.bus.imm_pre {
            return;
        }
        self.bus.imm_pre = false;
        self.bus.sync_bits = self.bus.sync_bits & !4u8;
        self.scheduler.clear(EventType::Dma);
        self.bus.cycles -= cost;
        self.request_immediate(true);
        if !self.bus.swp_lock {
            self.run_pending();
        }
        self.bus.cycles += cost;
    }

    pub fn window_fetch_sync(&mut self, cost: isize) {
        self.bus.fetch_page = 0xFFFFFFFFu32;
        self.bus.fetch_key = 0xFFFFFFFFu32; // stay on the miss path while the window is open
        let closing = self.bus.window_closing;
        self.bus.access_rom = true;
        self.bus.access_write = false;
        self.catch_up_access(cost);
        if IMM_ACCESS_WAIT {
            if self.bus.imm_post {
                self.imm_post_grant();
            }
        }
        if closing {
            self.bus.window_closing = false;
            self.bus.sync_bits = self.bus.sync_bits & !2u8;
        }
    }

    /// Internal cycles with the access window open: the CPU does not need the
    /// bus, so a DMA overlapping them costs nothing. AGB SP, payloads/dmaphase.s:
    /// a 4-cycle H-blank DMA costs a multiply 4..0 as its request moves from
    /// the last internal cycle back to the fetch, and a load 3, not 4, when
    /// granted just before its internal cycle.
    pub fn idle_window(&mut self, n: isize) {
        self.rom_cool();
        // FIFO_DMA_WINDOW: the internal cycles after a refill's grant close its window
        let closing = (self.bus.sync_bits & 32) != 0;
        let mut n = n;
        let now = self.bus_now();
        if self.bus.dma_end_at == now && self.bus.dma_held > 0 {
            // The burst began as the access before these cycles ended.
            let ran = n.min(self.bus.dma_held);
            n -= ran;
            self.bus.dma_held = 0;
            // And the interrupt synchroniser ran with them: the CPU was not stalled.
            self.unstall(ran);
        }
        self.bus.cycles += n;
        self.bus.idle_until = self.bus_now();
        self.catch_up();
        if closing && (self.bus.sync_bits & 32) != 0 {
            self.bus.sync_bits = self.bus.sync_bits & !48u8;
        }
    }
}

// -d:biosdrvtrace, for tests/biosdrv_probe.nim: every CPU/DMA access.
// bd_watch and bd_watch_read are no-ops without the feature, as in Nim.
#[cfg(feature = "biosdrvtrace")]
thread_local! {
    pub static BD_MEM_HOOK: core::cell::Cell<Option<fn(&mut Gba, u32, isize, u32)>> = const { core::cell::Cell::new(None) };
    pub static BD_READ_HOOK: core::cell::Cell<Option<fn(&mut Gba, u32, isize)>> = const { core::cell::Cell::new(None) };
}
impl Gba {
    #[cfg(feature = "biosdrvtrace")]
    #[inline(always)]
    pub fn bd_watch(&mut self, a: u32, w: isize, v: u32) {
        if let Some(h) = BD_MEM_HOOK.with(|c| c.get()) {
            h(self, a, w, v);
        }
    }
    #[cfg(feature = "biosdrvtrace")]
    #[inline(always)]
    pub fn bd_watch_read(&mut self, a: u32, w: isize) {
        if let Some(h) = BD_READ_HOOK.with(|c| c.get()) {
            h(self, a, w);
        }
    }
}

/// Nim `template load_sync(bus, address, cost, size, access)`: injects a
/// `return` of `access` into the caller.
macro_rules! load_sync {
    ($gba:ident, $address:ident, $cost:ident, $size:expr, $access:expr) => {
        if !IRQ_LAST_WAITS || bus_page($address) == 0x4 || ($gba.bus.sync_bits & 23) != 0 {
            if DMA_READS_CPU_BUS {
                $gba.bus.load_addr = $address;
                $gba.bus.load_size = $size;
                $gba.bus.load_pc = $gba.cpu.r[15];
                if DMA_READS_IO_LOAD {
                    $gba.bus.load_io_ok = false;
                }
                $gba.bus.load_end = $gba.bus_now();
                $gba.bus.load_start = $gba.bus.load_end - $cost as CycleCount;
            }
            if IMM_ACCESS_WAIT {
                $gba.bus.access_rom = bus_page($address) >= 0x8;
                $gba.bus.access_write = false;
                if $gba.bus.imm_pre {
                    $gba.imm_pre_grant($cost);
                }
            }
            $gba.catch_up_access($cost);
            if IMM_ACCESS_WAIT {
                if $gba.bus.imm_post {
                    let result = $access;
                    $gba.imm_post_grant();
                    return result;
                }
            }
        }
    };
}

/// Nim `template store_sync(bus, address, cost, access)`: injects a
/// `return` after `access` into the caller.
macro_rules! store_sync {
    ($gba:ident, $address:ident, $cost:ident, $access:block) => {
        if IRQ_LAST_WAITS {
            if ($gba.bus.sync_bits & 8) != 0 {
                $gba.note_waits($cost);
            }
        }
        if !IRQ_LAST_WAITS || bus_page($address) == 0x4 || ($gba.bus.sync_bits & 23) != 0 {
            // A store ends the load's claim on the bus (dma_bus_word): a burst
            // after it sees the fetched opcode, not the load or the store's data
            // (dbsuite/payloads/dmaobus2.s variant 7).
            if DMA_READS_CPU_BUS {
                $gba.bus.load_size = 0;
            }
            if IMM_ACCESS_WAIT {
                $gba.bus.access_rom = bus_page($address) >= 0x8;
                $gba.bus.access_write = true;
                if $gba.bus.imm_pre {
                    $gba.imm_pre_grant($cost);
                }
            }
            $gba.catch_up_access($cost);
            if IMM_ACCESS_WAIT {
                if $gba.bus.imm_post {
                    $access
                    $gba.imm_post_grant();
                    return;
                }
            }
        }
    };
}

impl Gba {
    /// Nim `proc io_loaded[T: uint8 | uint16 | uint32](bus, address, v: T): T`.
    #[inline]
    pub fn io_loaded<T: Copy + Into<u32>>(&mut self, address: u32, v: T) -> T {
        if DMA_READS_CPU_BUS && DMA_READS_IO_LOAD {
            let vv: u32 = v.into();
            self.bus.load_io = vv << ((address & (4 - core::mem::size_of::<T>() as u32)) * 8);
            self.bus.load_io_ok = true;
        }
        v
    }

    /// Nim `` `[]`(bus, address): uint8 ``.
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn read_byte(&mut self, address: u32) -> u8 {
        #[cfg(feature = "cpu_testbus")]
        {
            return GBA_TESTBUS_READ.with(|h| h.get()).unwrap()(self, 1, 1, address) as u8;
        }
        #[cfg(feature = "biosdrvtrace")]
        self.bd_watch_read(address, 1);
        self.rom_cool();
        let cost = self.access_cycles(address, false, false);
        self.bus.cycles += cost;
        if bus_page(address) == 0x4 {
            if !self.bus.dma_active {
                load_sync!(self, address, cost, if self.bus.ldrsh_odd { 2 } else { 1 }, {
                    let v = self.read_byte_internal(address);
                    self.io_loaded(address, v)
                });
                let v = self.read_byte_internal(address);
                return self.io_loaded(address, v);
            }
        } else if self.bus.sync_bits != 0 {
            if !self.bus.dma_active {
                load_sync!(self, address, cost, if self.bus.ldrsh_odd { 2 } else { 1 }, self.read_byte_mapped(address));
            }
            if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
                return self.swap_read_byte(address);
            }
        }
        self.read_byte_internal(address)
    }

    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn read_half(&mut self, address: u32) -> u16 {
        #[cfg(feature = "cpu_testbus")]
        {
            return GBA_TESTBUS_READ.with(|h| h.get()).unwrap()(self, 1, 2, address) as u16;
        }
        #[cfg(feature = "biosdrvtrace")]
        self.bd_watch_read(address, 2);
        self.rom_cool();
        let cost = self.access_cycles(address, false, false);
        self.bus.cycles += cost;
        if bus_page(address) == 0x4 {
            if !self.bus.dma_active {
                load_sync!(self, address, cost, 2, {
                    let v = self.read_half_internal(address);
                    self.io_loaded(address, v)
                });
                let v = self.read_half_internal(address);
                return self.io_loaded(address, v);
            }
        } else if self.bus.sync_bits != 0 {
            if !self.bus.dma_active {
                load_sync!(self, address, cost, 2, self.read_half_mapped(address));
            }
            if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
                return self.swap_read_half(address);
            }
        }
        self.read_half_internal(address)
    }

    pub fn sd_tw_begin(&mut self, a0: u32, n: usize) {
        self.bus.sd_tw_active = true;
        self.bus.sd_tw_start = self.bus_now();
        self.bus.sd_tw_a0 = a0;
        self.bus.sd_tw_n = n;
        self.bus.sd_tw_pre.resize(2 * n, 0);
        self.bus.sd_tw_head.resize(2 * n, 0);
        self.bus.sd_tw_tail.resize(2 * n, 0);
        for i in 0..n {
            let v = self.read_byte_internal(a0 + i as u32);
            self.bus.sd_tw_pre[i] = v;
            let v = self.read_byte_internal(a0 + 0x630u32 + i as u32);
            self.bus.sd_tw_pre[n + i] = v;
        }
        for i in 0..2 * n {
            self.bus.sd_tw_head[i] = -1;
        }
        self.bus.sd_tw_next.clear();
        self.bus.sd_tw_t.clear();
        self.bus.sd_tw_v.clear();
    }

    #[inline]
    pub fn sd_tw_rec(&mut self, o: usize, t: isize, v: u8) {
        let e = self.bus.sd_tw_t.len() as i32;
        self.bus.sd_tw_t.push(t as i32);
        self.bus.sd_tw_v.push(v);
        self.bus.sd_tw_next.push(-1);
        if self.bus.sd_tw_head[o] < 0 {
            self.bus.sd_tw_head[o] = e;
        } else {
            let tail = self.bus.sd_tw_tail[o];
            self.bus.sd_tw_next[tail as usize] = e;
        }
        self.bus.sd_tw_tail[o] = e;
    }

    pub fn sd_tw_word(&self, address: u32, word: u32) -> u32 {
        let mut result = word;
        let now = self.bus_now();
        // CycleCount is u32 on wasm32: the difference wraps there
        let dt: i64 = if core::mem::size_of::<CycleCount>() == 4 {
            (now - self.bus.sd_tw_start) as i32 as i64
        } else {
            (now - self.bus.sd_tw_start) as i64
        };
        for k in 0u32..4u32 {
            let a = (address & !3u32) + k;
            let n = self.bus.sd_tw_n as u32;
            let o = if a >= self.bus.sd_tw_a0 && a < self.bus.sd_tw_a0 + n {
                (a - self.bus.sd_tw_a0) as usize
            } else if a >= self.bus.sd_tw_a0 + 0x630u32 && a < self.bus.sd_tw_a0 + 0x630u32 + n {
                (n + (a - self.bus.sd_tw_a0 - 0x630u32)) as usize
            } else {
                continue;
            };
            let mut v = self.bus.sd_tw_pre[o];
            let mut e = self.bus.sd_tw_head[o];
            while e >= 0 && self.bus.sd_tw_t[e as usize] as i64 <= dt {
                v = self.bus.sd_tw_v[e as usize];
                e = self.bus.sd_tw_next[e as usize];
            }
            result = (result & !(0xFFu32 << (8 * k))) | ((v as u32) << (8 * k));
        }
        result
    }

    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn read_word(&mut self, address: u32) -> u32 {
        #[cfg(feature = "cpu_testbus")]
        {
            return GBA_TESTBUS_READ.with(|h| h.get()).unwrap()(self, 1, 4, address);
        }
        #[cfg(feature = "biosdrvtrace")]
        self.bd_watch_read(address, 4);
        self.rom_cool();
        let cost = self.access_cycles(address, true, false);
        self.bus.cycles += cost;
        if bus_page(address) == 0x4 {
            if !self.bus.dma_active {
                load_sync!(self, address, cost, 4, {
                    let v = self.read_word_internal(address);
                    self.io_loaded(address, v)
                });
                let v = self.read_word_internal(address);
                return self.io_loaded(address, v);
            }
        } else if self.bus.sync_bits != 0 {
            if !self.bus.dma_active {
                load_sync!(self, address, cost, 4, self.read_word_mapped(address));
            }
            if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
                return self.swap_read_word(address);
            }
        }
        self.read_word_internal(address)
    }

    /// A fetch from pages 0-3 under MEMCNT's swap, priced as read_half. The
    /// BIOS latch follows r15 when r15 is in the BIOS, including code in chip
    /// WRAM just below it (01FFFFF8, r15 02000000: png183 gba-tests memory
    /// t108, payloads/memcnt.s cell 17).
    #[inline(never)]
    pub fn swap_fetch_half(&mut self, address: u32) -> u16 {
        self.bus.swap_fetching = true;
        let result = self.read_half(address);
        self.bus.swap_fetching = false;
        let pc = self.cpu.r[15];
        if bits_range(pc, 24, 31) == 0x02u32 {
            let v = read_u16_ptr(&self.bus.bios, pc & 0x3FFEu32) as u32;
            self.bus.bios_latch = v | (v << 16);
        }
        result
    }

    #[inline(never)]
    pub fn swap_fetch_word(&mut self, address: u32) -> u32 {
        self.bus.swap_fetching = true;
        let result = self.read_word(address);
        self.bus.swap_fetching = false;
        let pc = self.cpu.r[15];
        if bits_range(pc, 24, 31) == 0x02u32 {
            self.bus.bios_latch = read_u32_ptr(&self.bus.bios, pc & 0x3FFCu32);
        }
        result
    }

    pub fn imm_refill_handover(&mut self) {
        if self.bus.imm_pre && !self.bus.dma_active {
            self.imm_pre_grant(0);
        }
    }
}

/// Nim `template imm_fetch(bus, address, fetch)`: injects a `return` into
/// the caller.
macro_rules! imm_fetch {
    ($gba:ident, $address:ident, $fetch:expr) => {
        if IMM_FETCH_WAIT {
            if ($gba.bus.sync_bits & 3) == 1 && !$gba.bus.dma_active && imm_fetch_page(bits_range($address, 24, 27)) {
                $gba.imm_refill_handover();
                let result;
                if ($gba.bus.sync_bits & 3) == 1 && !$gba.bus.dma_active {
                    $gba.bus.sync_bits = $gba.bus.sync_bits & !1u8;
                    let before = $gba.bus.cycles;
                    result = $fetch;
                    $gba.bus.sync_bits = $gba.bus.sync_bits | 1;
                    let cost = $gba.bus.cycles - before;
                    $gba.bus.fetch_key = 0xFFFFFFFFu32;
                    $gba.bus.access_rom = false;
                    $gba.bus.access_write = false;
                    $gba.catch_up_access(cost);
                } else {
                    result = $fetch;
                }
                return result;
            }
        }
    };
}

/// Nim `template fifo_fetch(bus, address, fetch)`: injects a `return` into
/// the caller.
macro_rules! fifo_fetch {
    ($gba:ident, $address:ident, $fetch:expr) => {
        if FIFO_FETCH_WINDOW {
            if ($gba.bus.sync_bits & 16) != 0 && !$gba.bus.dma_active && imm_fetch_page(bits_range($address, 24, 27)) {
                $gba.bus.sync_bits = $gba.bus.sync_bits & !16u8;
                let before = $gba.bus.cycles;
                let result = $fetch;
                $gba.bus.sync_bits = $gba.bus.sync_bits | 16;
                let cost = $gba.bus.cycles - before;
                $gba.bus.fetch_key = 0xFFFFFFFFu32;
                $gba.bus.access_rom = false;
                $gba.bus.access_write = false;
                if IRQ_LAST_WAITS {
                    if ($gba.bus.sync_bits & 8) != 0 {
                        $gba.note_waits(cost);
                    }
                }
                let fstart = $gba.bus_now() - cost as CycleCount;
                $gba.catch_up_access(cost);
                if IRQ_LAST_WAITS {
                    let fnow = $gba.bus_now();
                    if ($gba.bus.sync_bits & 8) != 0 && $gba.bus.dma_end_at > fstart && $gba.bus.dma_end_at <= fnow {
                        $gba.bus.lw_end = fnow;
                        $gba.bus.lw_waits = (fnow - fstart) as isize - 1;
                    }
                }
                return result;
            }
        }
    };
}

impl Gba {
    pub fn fetch_half_miss(&mut self, address: u32) -> u16 {
        imm_fetch!(self, address, self.fetch_half(address));
        fifo_fetch!(self, address, self.fetch_half(address));
        if (self.bus.sync_bits & (SB_SWAP | 2u8)) != 0 {
            if (self.bus.sync_bits & SB_SWAP) != 0 && address < 0x04000000u32 {
                return self.swap_fetch_half(address);
            }
            if DMA_ACCESS_WINDOW {
                if (self.bus.sync_bits & 2) != 0 {
                    self.bus.sync_bits = self.bus.sync_bits & !2u8;
                    let before = self.bus.cycles;
                    let result = self.fetch_half(address);
                    self.bus.sync_bits = self.bus.sync_bits | 2;
                    let c = self.bus.cycles - before;
                    self.window_fetch_sync(c);
                    return result;
                }
            }
        }
        if IRQ_LAST_WAITS {
            if (self.bus.sync_bits & 8) != 0 {
                let before = self.bus.cycles;
                let page = bits_range(address, 24, 27);
                let result;
                if page == self.bus.fetch_page {
                    result = self.fetch_half_cached(address, page);
                } else {
                    self.bus.sync_bits = self.bus.sync_bits & !8u8;
                    result = self.fetch_half(address);
                    self.bus.sync_bits = self.bus.sync_bits | 8;
                    self.bus.fetch_key = 0xFFFFFFFFu32;
                }
                let c = self.bus.cycles - before;
                self.note_waits(c);
                return result;
            }
        }
        self.read_half(address)
    }

    pub fn fetch_word_miss(&mut self, address: u32) -> u32 {
        imm_fetch!(self, address, self.fetch_word(address));
        fifo_fetch!(self, address, self.fetch_word(address));
        if (self.bus.sync_bits & (SB_SWAP | 2u8)) != 0 {
            if (self.bus.sync_bits & SB_SWAP) != 0 && address < 0x04000000u32 {
                return self.swap_fetch_word(address);
            }
            if DMA_ACCESS_WINDOW {
                if (self.bus.sync_bits & 2) != 0 {
                    self.bus.sync_bits = self.bus.sync_bits & !2u8;
                    let before = self.bus.cycles;
                    let result = self.fetch_word(address);
                    self.bus.sync_bits = self.bus.sync_bits | 2;
                    let c = self.bus.cycles - before;
                    self.window_fetch_sync(c);
                    return result;
                }
            }
        }
        if IRQ_LAST_WAITS {
            if (self.bus.sync_bits & 8) != 0 {
                let before = self.bus.cycles;
                let page = bits_range(address, 24, 27);
                let result;
                if page == self.bus.fetch_page {
                    result = self.fetch_word_cached(address, page);
                } else {
                    self.bus.sync_bits = self.bus.sync_bits & !8u8;
                    result = self.fetch_word(address);
                    self.bus.sync_bits = self.bus.sync_bits | 8;
                    self.bus.fetch_key = 0xFFFFFFFFu32;
                }
                let c = self.bus.cycles - before;
                self.note_waits(c);
                return result;
            }
        }
        self.read_word(address)
    }

    #[inline(never)]
    pub fn note_store(&mut self, address: u32, width: u32, value: u32) {
        if self.scheduler.cycles as i64 + self.bus.cycles as i64 > self.bus.dyn_deadline {
            self.bus.track_changes = false;
            self.cpu.dyn_key = 0;
            return;
        }
        let page = address >> 24;
        let pc = self.cpu.r[15];
        if (page == 2 || page == 3)
            && (address - self.bus.snd_wbase) >= self.bus.snd_wlen
            && !(address + 8 >= pc && address <= pc + 8)
        {
            let same = match width {
                1 => self.read_byte_internal(address) as u32 == value,
                2 => self.read_half_internal(address) as u32 == (value & 0xFFFFu32),
                _ => self.read_word_internal(address) == value,
            };
            if same {
                return;
            }
        }
        self.bus.dyn_changes += 1;
    }

    /// Nim `` `[]=`(bus, address, value: uint8) ``.
    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn write_byte(&mut self, address: u32, value: u8) {
        #[cfg(feature = "cpu_testbus")]
        {
            GBA_TESTBUS_WRITE.with(|h| h.get()).unwrap()(self, 1, address, value as u32);
            return;
        }
        #[cfg(feature = "biosdrvtrace")]
        self.bd_watch(address, 1, value as u32);
        if self.bus.track_changes {
            self.note_store(address, 1, value as u32);
        }
        self.rom_cool();
        let cost = self.access_cycles(address, false, false);
        self.bus.cycles += cost;
        if bus_page(address) == 0x4 {
            if !self.bus.dma_active {
                store_sync!(self, address, cost, {
                    self.bus.byte_io_write = true;
                    self.write_byte_internal(address, value);
                    self.bus.byte_io_write = false;
                });
            }
        } else if self.bus.sync_bits != 0 {
            if !self.bus.dma_active {
                store_sync!(self, address, cost, {
                    self.bus.byte_io_write = true;
                    self.write_byte_mapped(address, value);
                    self.bus.byte_io_write = false;
                });
            }
            if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
                self.swap_write_byte(address, value);
                return;
            }
        }
        self.bus.byte_io_write = true;
        self.write_byte_internal(address, value);
        self.bus.byte_io_write = false;
    }

    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn write_half(&mut self, address: u32, value: u16) {
        #[cfg(feature = "cpu_testbus")]
        {
            GBA_TESTBUS_WRITE.with(|h| h.get()).unwrap()(self, 2, address, value as u32);
            return;
        }
        #[cfg(feature = "biosdrvtrace")]
        self.bd_watch(address, 2, value as u32);
        if self.bus.track_changes {
            self.note_store(address, 2, value as u32);
        }
        self.rom_cool();
        let cost = self.access_cycles(address, false, false);
        self.bus.cycles += cost;
        if bus_page(address) == 0x4 {
            if !self.bus.dma_active {
                store_sync!(self, address, cost, {
                    self.write_half_internal(address, value);
                });
            }
        } else if self.bus.sync_bits != 0 {
            if !self.bus.dma_active {
                store_sync!(self, address, cost, {
                    self.write_half_mapped(address, value);
                });
            }
            if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
                self.swap_write_half(address, value);
                return;
            }
        }
        self.write_half_internal(address, value);
    }

    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn write_word(&mut self, address: u32, value: u32) {
        #[cfg(feature = "cpu_testbus")]
        {
            GBA_TESTBUS_WRITE.with(|h| h.get()).unwrap()(self, 4, address, value);
            return;
        }
        #[cfg(feature = "biosdrvtrace")]
        self.bd_watch(address, 4, value);
        if self.bus.track_changes {
            self.note_store(address, 4, value);
        }
        self.rom_cool();
        let cost = self.access_cycles(address, true, false);
        self.bus.cycles += cost;
        if bus_page(address) == 0x4 {
            if !self.bus.dma_active {
                store_sync!(self, address, cost, {
                    self.write_word_internal(address, value);
                });
            }
        } else if self.bus.sync_bits != 0 {
            if !self.bus.dma_active {
                store_sync!(self, address, cost, {
                    self.write_word_mapped(address, value);
                });
            }
            if address < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
                self.swap_write_word(address, value);
                return;
            }
        }
        self.write_word_internal(address, value);
    }

    pub fn read_half_rotate(&mut self, address: u32) -> u32 {
        let half = self.read_half(address) as u32;
        let bits = (address & 1) * 8;
        (half >> bits) | (half << (32 - bits))
    }

    pub fn read_half_signed(&mut self, address: u32) -> u32 {
        if bit(address, 0) {
            // A misaligned LDRSH loads the byte over a halfword access, which
            // puts the whole halfword on the bus (alyosha Bus/LDRSH_misaligned;
            // AGB SP, dbsuite/payloads/dmaobus.s).
            self.bus.ldrsh_odd = true;
            let b = self.read_byte(address);
            self.bus.ldrsh_odd = false;
            b as i8 as i32 as u32
        } else {
            self.read_half(address) as i16 as i32 as u32
        }
    }

    pub fn read_word_rotate(&mut self, address: u32) -> u32 {
        let word = self.read_word(address);
        let bits = (address & 3) * 8;
        (word >> bits) | (word << (32 - bits))
    }

    /// The memory code at `pc` is really fetched from (swap and EWRAM-off
    /// applied): what the open bus's composition follows. png183 gba-tests
    /// memory t114: Thumb code at 02FFFFF8 with board WRAM off leaves chip
    /// WRAM's composition on the bus.
    pub fn code_home(&self, pc: u32) -> u32 {
        let mut result = bits_range(pc, 24, 27);
        if pc < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            result = result ^ 2;
        }
        if result == 0x2 && self.bus.ewram_off {
            result = 0x3;
        }
        result
    }

    pub fn code_half(&mut self, a: u32) -> u32 {
        if a < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            let p = bits_range(a, 24, 27);
            if p == 0x2 {
                read_u16_ptr(&self.bus.bios, a & 0x3FFEu32) as u32
            } else if p < 0x2 {
                self.read_half_internal(a ^ 0x02000000u32) as u32
            } else {
                0u32
            }
        } else {
            self.read_half_internal(a) as u32
        }
    }

    pub fn code_word(&mut self, a: u32) -> u32 {
        if a < 0x04000000u32 && (self.bus.sync_bits & SB_SWAP) != 0 {
            let p = bits_range(a, 24, 27);
            if p == 0x2 {
                read_u32_ptr(&self.bus.bios, a & 0x3FFCu32)
            } else if p < 0x2 {
                self.read_word_internal(a ^ 0x02000000u32)
            } else {
                0u32
            }
        } else {
            self.read_word_internal(a)
        }
    }

    /// The whole 32-bit latch, decided once per access: the verdict runs
    /// catch-up, which can run a DMA, so per-byte verdicts tear (AGB SP,
    /// payloads/slotdma.s hop 2: FFFFFFFF, not 000000FF).
    ///
    /// GBATEK "Reading from Unused Memory": the recently prefetched opcode,
    /// which can change if a DMA transfer occurs. The DMA's own unmapped reads
    /// see its latch; otherwise its last word is seen only by the CPU's first
    /// access after the burst, and any later access, opcode fetch included,
    /// replaces it (AGB SP, gbaedge DMAOPENBUS, docs/dev/hwprobe-results-agb.md
    /// session 5). Hence: seen when the request came after this instruction's
    /// fetch began and no later than this read began.
    pub fn read_open_bus_word(&mut self, address: u32) -> u32 {
        if self.bus.dma_active {
            if DMA_READS_CPU_BUS {
                if self.bus.dma_bus_fresh {
                    return self.dma_bus_word();
                }
            }
            return self.bus.dma_open_bus;
        }
        let fetch_start = self.scheduler.cycles - self.bus.synced as CycleCount;
        let access: isize = if bits_range(address, 28, 31) > 0 {
            1
        } else {
            self.bus.wait16_n[bits_range(address, 24, 27) as usize] as isize
        };
        let read_end = if self.bus.cycles == 0 { self.bus.access_end } else { self.bus_now() };
        let read_start = read_end - access as CycleCount;
        if !self.scheduler.dispatching {
            self.catch_up();
        }
        // KNOWN WRONG SHAPE: the latch is per halfword (AGB SP,
        // payloads/obuswint.s, Thumb, two NOPs after a burst: DEAD6019, half DMA
        // word, half opcode), so no all-or-nothing bound is right. fetch_start + 1
        // (payloads/obuswin.s, ARM in IWRAM) fails mGBA suite `DMA Prefetch Read`
        // and zeroes `DMA Prefetch Break` (docs/dev/playtest-bugs.md §13).
        if self.bus.dma_has_run && self.bus.dma_request_at > fetch_start && self.bus.dma_request_at <= read_start {
            return self.bus.dma_open_bus;
        }
        if OBUS_BOUNDARY_HALF {
            // A burst requested exactly as this instruction began won the bus
            // from its opcode fetch (IMM_BOUNDARY_GRANT). Where a Thumb fetch
            // drives only its own half (IWRAM, BIOS) the other half keeps the
            // DMA's word: obuswint.s's DEAD6019.
            if self.bus.dma_has_run && self.bus.dma_request_at == fetch_start && self.cpu.cpsr.thumb() {
                let pc = self.cpu.r[15];
                let pc_region = self.code_home(pc);
                if (pc_region == 0x0 || pc_region == 0x3) && bits_range(pc, 28, 31) == 0 && pc >= 2 {
                    let newer = self.code_half(pc & !1u32);
                    return if (pc & 2) != 0 {
                        (newer << 16) | (self.bus.dma_open_bus & 0xFFFFu32)
                    } else {
                        (self.bus.dma_open_bus & 0xFFFF0000u32) | newer
                    };
                }
            }
        }
        let pc = self.cpu.r[15];
        self.fetch_bus_word(pc)
    }

    pub fn fetch_bus_word(&mut self, pc: u32) -> u32 {
        let pc_region = self.code_home(pc);
        if pc_region == 0x1 || pc_region == 0x4 || pc_region > 0xD || bits_range(pc, 28, 31) > 0 {
            return 0u32;
        }
        // Thumb: how much of the latch one fetch fills, by memory (AGB SP,
        // payloads/obusprobe.s and obusbus.s; docs/dev/hwprobe-questions.md,
        // "Thumb open-bus halfword composition"). IWRAM: $+2 and $+4 each in
        // the half its own address bit 1 selects; 16-bit memories: [$+4] in
        // both halves (the mGBA suite's I/O and Timing rows from ROM fail
        // otherwise); OAM: the aligned word, as ARM. The BIOS cannot run a
        // payload: unmeasured, treated as IWRAM (same bus).
        let word: u32 = if self.cpu.cpsr.thumb() {
            if pc_region == 0x7 {
                self.read_word_internal(pc & !3u32)
            } else if pc_region == 0x0 || pc_region == 0x3 {
                let older = if pc < 2 { self.code_half(pc & !1u32) } else { self.code_half((pc - 2) & !1u32) };
                let newer = self.code_half(pc & !1u32);
                if (pc & 2) != 0 { (newer << 16) | older } else { (older << 16) | newer }
            } else {
                let opcode = self.code_half(pc & !1u32);
                (opcode << 16) | opcode
            }
        } else {
            self.code_word(pc & !3u32)
        };
        word
    }

    /// The data bus as a burst's first transfer finds it (DMA_READS_CPU_BUS):
    /// the CPU's data load if nothing was fetched since, else its fetched
    /// opcode. AGB SP, dbsuite/payloads/dmaobus.s, Thumb in IWRAM, burst right
    /// after the load: EWRAM ldrh / misaligned ldrsh FF24FF24, ldrb FFFFFFFF,
    /// ldr 11223344; no load 46C046C0. A 16-bit memory mirrors the halfword or
    /// byte; OAM drives the aligned word (alyosha Bus/DMA_OAM_Bus); unused
    /// memory drives nothing (Bus/Unused_location_update_bus).
    pub fn dma_bus_word(&mut self) -> u32 {
        if self.bus.load_size != 0 && self.bus.load_pc == self.cpu.r[15] && self.bus.load_start < self.bus.dma_bus_req {
            let a = self.bus.load_addr;
            match bits_range(a, 24, 27) {
                0x2 | 0x5 | 0x6 | 0x8 | 0x9 | 0xA | 0xB | 0xC => {
                    if bits_range(a, 28, 31) == 0 && !(bits_range(a, 24, 27) >= 0x8 && address_in_gpio(a)) {
                        match self.bus.load_size {
                            4 => return self.read_word_internal(a),
                            2 => {
                                let h = self.read_half_internal(a) as u32;
                                return h | (h << 16);
                            }
                            _ => return (self.read_byte_internal(a) as u32) * 0x01010101u32,
                        }
                    }
                }
                0x7 => {
                    if bits_range(a, 28, 31) == 0 {
                        return self.read_word_internal(a & !3u32);
                    }
                }
                0x4 => {
                    // The 32-bit I/O bus: a load of any width drives the whole word
                    // (AGB SP, payloads/hdmaphase.s: ldrh/ldrb of VCOUNT leaves
                    // DISPSTAT 2E26 on the low half). Loaded lanes keep the value
                    // read; the others are read now.
                    if DMA_READS_IO_LOAD {
                        if bits_range(a, 28, 31) == 0 {
                            let lanes: u32 = if !self.bus.load_io_ok {
                                0u32
                            } else {
                                match self.bus.load_size {
                                    4 => 0xFFFFFFFFu32,
                                    2 => {
                                        if (a & 1) != 0 {
                                            0xFFu32 << ((a & 3) * 8) // ldrsh_odd's byte
                                        } else {
                                            0xFFFFu32 << ((a & 2) * 8)
                                        }
                                    }
                                    _ => 0xFFu32 << ((a & 3) * 8),
                                }
                            };
                            let mut w = self.bus.load_io & lanes;
                            self.bus.dma_bus_fresh = false;
                            for k in 0u32..4u32 {
                                if (lanes & (0xFFu32 << (8 * k))) == 0 {
                                    w = w | ((self.read_byte_internal((a & !3u32) + k) as u32) << (8 * k));
                                }
                            }
                            self.bus.dma_bus_fresh = true;
                            return w;
                        }
                    }
                }
                0x3 => {
                    if bits_range(a, 28, 31) == 0 {
                        let w = self.read_word_internal(a & !3u32);
                        if self.bus.load_size == 4 {
                            return w;
                        }
                        // IWRAM's 32-bit bus keeps what it last carried: a narrower
                        // load drives only its lanes (alyosha Bus/DMA_IWRAM_Bus). The
                        // rest: the fetched opcodes with code in IWRAM, else the last
                        // DMA word through IWRAM (CPU accesses are not tracked).
                        let other = if bits_range(self.cpu.r[15], 24, 27) == 3 {
                            let pc = self.cpu.r[15];
                            self.fetch_bus_word(pc)
                        } else {
                            self.bus.iwram_latch
                        };
                        let mask =
                            if self.bus.load_size == 2 { 0xFFFFu32 << ((a & 2) * 8) } else { 0xFFu32 << ((a & 3) * 8) };
                        return (w & mask) | (other & !mask);
                    }
                }
                _ => {}
            }
        }
        let mut pc = self.cpu.r[15];
        if self.bus.synced == 0 && !self.cpu.halted() {
            let step = if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
            pc -= step;
            if DMA_SEES_REFILL_FETCH {
                if self.cpu.refill_pending && self.bus.dma_bus_tail > 0 {
                    let page = bits_range(self.cpu.r[15], 24, 27) as usize;
                    let second = if self.cpu.cpsr.thumb() {
                        self.bus.wait16_s[page] as isize
                    } else {
                        self.bus.wait32_s[page] as isize
                    };
                    if self.bus.dma_bus_tail >= second {
                        pc -= step;
                    }
                }
            }
        }
        self.fetch_bus_word(pc)
    }

    pub fn read_open_bus_value(&mut self, address: u32) -> u8 {
        (self.read_open_bus_word(address) >> ((address & 3) * 8)) as u8
    }
}
