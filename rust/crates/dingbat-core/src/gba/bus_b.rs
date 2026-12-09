use super::*;

// Port of bus.nim lines 1032-1994 (from "Instruction-fetch fast path"; lines
// 1-1031 are bus.rs).

// ---- Instruction-fetch fast path ----

#[inline]
pub fn imm_fetch_page(page: u32) -> bool {
    page == 0x2 || (page >= 0x8 && page <= 0xD)
}

pub fn install_fetch_cache(gba: &mut Gba, page: u32) -> bool {
    if DMA_ACCESS_WINDOW {
        if (gba.bus.sync_bits & 2) != 0 {
            return false;
        }
    }
    if IMM_FETCH_WAIT {
        if (gba.bus.sync_bits & 1) != 0 && imm_fetch_page(page) {
            return false;
        }
    }
    if FIFO_FETCH_WINDOW {
        if (gba.bus.sync_bits & 16) != 0 && imm_fetch_page(page) {
            return false;
        }
    }
    if IRQ_LAST_WAITS {
        if (gba.bus.sync_bits & 8) != 0 {
            return false;
        }
    }
    match page {
        0x2 => {
            if (gba.bus.sync_bits & SB_SWAP) != 0 {
                return false;
            }
            // PORT: `fetch_ptr = ew_ptr`: the buffer ew_ptr points at
            gba.bus.fetch_buf = if gba.bus.ewram_off { FetchBuf::WramChip } else { FetchBuf::WramBoard };
            gba.bus.fetch_mask = gba.bus.ew_mask;
        }
        0x3 => {
            if (gba.bus.sync_bits & SB_SWAP) != 0 {
                return false;
            }
            gba.bus.fetch_buf = FetchBuf::WramChip;
            gba.bus.fetch_mask = 0x7FFFu32;
        }
        0x8 | 0x9 | 0xA | 0xB | 0xC => {
            gba.bus.fetch_buf = FetchBuf::Rom;
            gba.bus.fetch_mask = gba.cartridge.rom_mask;
        }
        _ => {
            return false;
        }
    }
    gba.bus.fetch_page = page;
    gba.bus.fetch_key = page;
    gba.bus.fetch_c16 = gba.bus.wait16_n[page as usize] as isize;
    gba.bus.fetch_c32 = gba.bus.wait32_n[page as usize] as isize;
    true
}

knob!(OBUS_LEAD: isize = 0);
knob!(OBUS_BOUNDARY_HALF: bool = true);

// PORT: dropped when defined(obuslatchdbg) and when defined(obuslatch)
// (obus_stamp, obus_drive_word, obus_drive_half).

#[inline]
pub fn fetch_half_cached(gba: &mut Gba, address: u32, page: u32) -> u16 {
    if page >= 0x8 {
        if gba.bus.rom_hot && address == gba.bus.rom_next_addr {
            // PORT: dropped when defined(fetchprof) / defined(pftrace)
            if PF_WAIT_UNDER_BURST {
                if gba.bus.prefetch_on {
                    gba.bus.pf_wait_from = bus_now(gba);
                    gba.bus.pf_wait_to = gba.bus.pf_wait_from + gba.bus.wait16_s[page as usize] as CycleCount;
                }
            }
            gba.bus.cycles += gba.bus.wait16_s[page as usize] as isize;
            gba.bus.rom_next_addr = address + 2;
        } else {
            rom_cool(gba);
            let c = if gba.bus.dma_active {
                rom_access_cycles(gba, address, false, true)
            } else {
                rom_fetch_cycles::<false>(gba, address, page as isize)
            };
            gba.bus.cycles += c;
            if gba.bus.rom_free_since == bus_now(gba) {
                gba.bus.rom_hot = true;
            }
        }
    } else {
        gba.bus.cycles += gba.bus.fetch_c16;
    }
    read_u16_ptr_raw(fetch_buf(gba), (address & gba.bus.fetch_mask) & !1u32)
}

#[inline]
#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn fetch_half(gba: &mut Gba, address: u32) -> u16 {
    #[cfg(feature = "cpu_testbus")]
    {
        return gba_testbus_read.with(|h| h.get()).unwrap()(gba, 0, 2, address) as u16;
    }
    let page = bits_range(address, 24, 27);
    if page == gba.bus.fetch_key || install_fetch_cache(gba, page) {
        fetch_half_cached(gba, address, page)
    } else {
        fetch_half_miss(gba, address)
    }
}

#[inline]
pub fn fetch_word_cached(gba: &mut Gba, address: u32, page: u32) -> u32 {
    if page >= 0x8 {
        if gba.bus.rom_hot && address == gba.bus.rom_next_addr {
            if PF_WAIT_UNDER_BURST {
                if gba.bus.prefetch_on {
                    gba.bus.pf_wait_from = bus_now(gba);
                    gba.bus.pf_wait_to = gba.bus.pf_wait_from + gba.bus.wait32_s[page as usize] as CycleCount;
                }
            }
            gba.bus.cycles += gba.bus.wait32_s[page as usize] as isize;
            gba.bus.rom_next_addr = address + 4;
        } else {
            rom_cool(gba);
            let c = if gba.bus.dma_active {
                rom_access_cycles(gba, address, true, true)
            } else {
                rom_fetch_cycles::<true>(gba, address, page as isize)
            };
            gba.bus.cycles += c;
            if gba.bus.rom_free_since == bus_now(gba) {
                gba.bus.rom_hot = true;
            }
        }
    } else {
        gba.bus.cycles += gba.bus.fetch_c32;
    }
    read_u32_ptr_raw(fetch_buf(gba), (address & gba.bus.fetch_mask) & !3u32)
}

#[inline]
#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn fetch_word(gba: &mut Gba, address: u32) -> u32 {
    #[cfg(feature = "cpu_testbus")]
    {
        return gba_testbus_read.with(|h| h.get()).unwrap()(gba, 0, 4, address);
    }
    let page = bits_range(address, 24, 27);
    if page == gba.bus.fetch_key || install_fetch_cache(gba, page) {
        fetch_word_cached(gba, address, page)
    } else {
        fetch_word_miss(gba, address)
    }
}

// ---- Public read/write with cycle accounting ----

pub fn catch_up_slow(gba: &mut Gba) {
    gba.bus.in_catch_up = true;
    while gba.bus.cycles > 0 {
        let pending = gba.bus.cycles;
        gba.bus.cycles = 0;
        gba.bus.synced += pending;
        sched_tick(gba, pending);
    }
    gba.bus.in_catch_up = false;
}

#[inline]
pub fn catch_up(gba: &mut Gba) {
    // PORT: `let s = bus.sched`: gba.scheduler
    if gba.scheduler.dispatching {
        return;
    }
    let target = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
    if target < gba.scheduler.next_event {
        gba.scheduler.cycles = target;
        gba.bus.synced += gba.bus.cycles;
        gba.bus.cycles = 0;
    } else {
        catch_up_slow(gba);
    }
}

#[inline]
pub fn catch_up_access(gba: &mut Gba, cost: isize) {
    gba.bus.access_end = bus_now(gba);
    gba.bus.access_start = gba.bus.access_end - cost as CycleCount;
    catch_up(gba);
}

#[inline(never)]
pub fn imm_post_grant(gba: &mut Gba) {
    gba.bus.imm_post = false;
    gba.bus.sync_bits = gba.bus.sync_bits & !4u8;
    request_immediate(gba, false);
    if gba.bus.swp_lock {
        return;
    }
    run_pending(gba);
}

pub fn imm_pre_grant(gba: &mut Gba, cost: isize) {
    gba.bus.cycles -= cost;
    catch_up(gba); // the one-cycle retry may take it here
    gba.bus.cycles += cost;
    if !gba.bus.imm_pre {
        return;
    }
    gba.bus.imm_pre = false;
    gba.bus.sync_bits = gba.bus.sync_bits & !4u8;
    gba.scheduler.clear(etDMA);
    gba.bus.cycles -= cost;
    request_immediate(gba, true);
    if !gba.bus.swp_lock {
        run_pending(gba);
    }
    gba.bus.cycles += cost;
}

pub fn window_fetch_sync(gba: &mut Gba, cost: isize) {
    gba.bus.fetch_page = 0xFFFFFFFFu32;
    gba.bus.fetch_key = 0xFFFFFFFFu32; // stay on the miss path while the window is open
    let closing = gba.bus.window_closing;
    gba.bus.access_rom = true;
    gba.bus.access_write = false;
    catch_up_access(gba, cost);
    if IMM_ACCESS_WAIT {
        if gba.bus.imm_post {
            imm_post_grant(gba);
        }
    }
    if closing {
        gba.bus.window_closing = false;
        gba.bus.sync_bits = gba.bus.sync_bits & !2u8;
    }
}

pub fn idle_window(gba: &mut Gba, n: isize) {
    rom_cool(gba);
    // FIFO_DMA_WINDOW: the internal cycles after a refill's grant close its window
    let closing = (gba.bus.sync_bits & 32) != 0;
    let mut n = n;
    let now = bus_now(gba);
    if gba.bus.dma_end_at == now && gba.bus.dma_held > 0 {
        // The burst began as the access before these cycles ended.
        let ran = n.min(gba.bus.dma_held);
        n -= ran;
        gba.bus.dma_held = 0;
        // And the interrupt synchroniser ran with them: the CPU was not stalled.
        unstall(gba, ran);
    }
    gba.bus.cycles += n;
    gba.bus.idle_until = bus_now(gba);
    catch_up(gba);
    if closing && (gba.bus.sync_bits & 32) != 0 {
        gba.bus.sync_bits = gba.bus.sync_bits & !48u8;
    }
}

// -d:biosdrvtrace, for tests/biosdrv_probe.nim: every CPU/DMA access.
// bdWatch and bdWatchRead are no-ops without the feature, as in Nim.
#[cfg(feature = "biosdrvtrace")]
thread_local! {
    // PORT: a Nim closure over the machine is a fn that is handed it.
    pub static bdMemHook: core::cell::Cell<Option<fn(&mut Gba, u32, isize, u32)>> = const { core::cell::Cell::new(None) };
    pub static bdReadHook: core::cell::Cell<Option<fn(&mut Gba, u32, isize)>> = const { core::cell::Cell::new(None) };
}
#[cfg(feature = "biosdrvtrace")]
#[inline(always)]
pub fn bdWatch(gba: &mut Gba, a: u32, w: isize, v: u32) {
    if let Some(h) = bdMemHook.with(|c| c.get()) {
        h(gba, a, w, v);
    }
}
#[cfg(feature = "biosdrvtrace")]
#[inline(always)]
pub fn bdWatchRead(gba: &mut Gba, a: u32, w: isize) {
    if let Some(h) = bdReadHook.with(|c| c.get()) {
        h(gba, a, w);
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
                $gba.bus.load_end = bus_now($gba);
                $gba.bus.load_start = $gba.bus.load_end - $cost as CycleCount;
            }
            if IMM_ACCESS_WAIT {
                $gba.bus.access_rom = bus_page($address) >= 0x8;
                $gba.bus.access_write = false;
                if $gba.bus.imm_pre {
                    imm_pre_grant($gba, $cost);
                }
            }
            catch_up_access($gba, $cost);
            if IMM_ACCESS_WAIT {
                if $gba.bus.imm_post {
                    let result = $access;
                    imm_post_grant($gba);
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
                note_waits($gba, $cost);
            }
        }
        if !IRQ_LAST_WAITS || bus_page($address) == 0x4 || ($gba.bus.sync_bits & 23) != 0 {
            if DMA_READS_CPU_BUS {
                $gba.bus.load_size = 0;
            }
            if IMM_ACCESS_WAIT {
                $gba.bus.access_rom = bus_page($address) >= 0x8;
                $gba.bus.access_write = true;
                if $gba.bus.imm_pre {
                    imm_pre_grant($gba, $cost);
                }
            }
            catch_up_access($gba, $cost);
            if IMM_ACCESS_WAIT {
                if $gba.bus.imm_post {
                    $access
                    imm_post_grant($gba);
                    return;
                }
            }
        }
    };
}

/// Nim `proc io_loaded[T: uint8 | uint16 | uint32](bus, address, v: T): T`.
#[inline]
pub fn io_loaded<T: Copy + Into<u32>>(gba: &mut Gba, address: u32, v: T) -> T {
    if DMA_READS_CPU_BUS && DMA_READS_IO_LOAD {
        let vv: u32 = v.into();
        gba.bus.load_io = vv << ((address & (4 - core::mem::size_of::<T>() as u32)) * 8);
        gba.bus.load_io_ok = true;
    }
    v
}

/// Nim `` `[]`(bus, address): uint8 ``.
#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn read_byte(gba: &mut Gba, address: u32) -> u8 {
    #[cfg(feature = "cpu_testbus")]
    {
        return gba_testbus_read.with(|h| h.get()).unwrap()(gba, 1, 1, address) as u8;
    }
    #[cfg(feature = "biosdrvtrace")]
    bdWatchRead(gba, address, 1);
    rom_cool(gba);
    let cost = access_cycles(gba, address, false, false);
    gba.bus.cycles += cost;
    if bus_page(address) == 0x4 {
        if !gba.bus.dma_active {
            load_sync!(gba, address, cost, (if gba.bus.ldrsh_odd { 2 } else { 1 }), {
                let v = read_byte_internal(gba, address);
                io_loaded(gba, address, v)
            });
            let v = read_byte_internal(gba, address);
            return io_loaded(gba, address, v);
        }
    } else if gba.bus.sync_bits != 0 {
        if !gba.bus.dma_active {
            load_sync!(gba, address, cost, (if gba.bus.ldrsh_odd { 2 } else { 1 }), read_byte_mapped(gba, address));
        }
        if address < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
            return swap_read_byte(gba, address);
        }
    }
    read_byte_internal(gba, address)
}

#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn read_half(gba: &mut Gba, address: u32) -> u16 {
    #[cfg(feature = "cpu_testbus")]
    {
        return gba_testbus_read.with(|h| h.get()).unwrap()(gba, 1, 2, address) as u16;
    }
    #[cfg(feature = "biosdrvtrace")]
    bdWatchRead(gba, address, 2);
    rom_cool(gba);
    let cost = access_cycles(gba, address, false, false);
    gba.bus.cycles += cost;
    if bus_page(address) == 0x4 {
        if !gba.bus.dma_active {
            load_sync!(gba, address, cost, 2, {
                let v = read_half_internal(gba, address);
                io_loaded(gba, address, v)
            });
            let v = read_half_internal(gba, address);
            return io_loaded(gba, address, v);
        }
    } else if gba.bus.sync_bits != 0 {
        if !gba.bus.dma_active {
            load_sync!(gba, address, cost, 2, read_half_mapped(gba, address));
        }
        if address < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
            return swap_read_half(gba, address);
        }
    }
    read_half_internal(gba, address)
}

pub fn sd_tw_begin(gba: &mut Gba, a0: u32, n: isize) {
    gba.bus.sd_tw_active = true;
    gba.bus.sd_tw_start = bus_now(gba);
    gba.bus.sd_tw_a0 = a0;
    gba.bus.sd_tw_n = n;
    gba.bus.sd_tw_pre.resize((2 * n) as usize, 0);
    gba.bus.sd_tw_head.resize((2 * n) as usize, 0);
    gba.bus.sd_tw_tail.resize((2 * n) as usize, 0);
    for i in 0..n {
        let v = read_byte_internal(gba, a0 + i as u32);
        gba.bus.sd_tw_pre[i as usize] = v;
        let v = read_byte_internal(gba, a0 + 0x630u32 + i as u32);
        gba.bus.sd_tw_pre[(n + i) as usize] = v;
    }
    for i in 0..2 * n {
        gba.bus.sd_tw_head[i as usize] = -1;
    }
    gba.bus.sd_tw_next.clear();
    gba.bus.sd_tw_t.clear();
    gba.bus.sd_tw_v.clear();
}

#[inline]
pub fn sd_tw_rec(gba: &mut Gba, o: isize, t: isize, v: u8) {
    let e = gba.bus.sd_tw_t.len() as i32;
    gba.bus.sd_tw_t.push(t as i32);
    gba.bus.sd_tw_v.push(v);
    gba.bus.sd_tw_next.push(-1);
    if gba.bus.sd_tw_head[o as usize] < 0 {
        gba.bus.sd_tw_head[o as usize] = e;
    } else {
        let tail = gba.bus.sd_tw_tail[o as usize];
        gba.bus.sd_tw_next[tail as usize] = e;
    }
    gba.bus.sd_tw_tail[o as usize] = e;
}

pub fn sd_tw_word(gba: &mut Gba, address: u32, word: u32) -> u32 {
    let mut result = word;
    let now = bus_now(gba);
    // PORT: `when CycleCount is uint32` (wasm32) / else
    let dt: i64 = if core::mem::size_of::<CycleCount>() == 4 {
        (now - gba.bus.sd_tw_start) as i32 as i64
    } else {
        (now - gba.bus.sd_tw_start) as i64
    };
    for k in 0u32..=3u32 {
        let a = (address & !3u32) + k;
        let mut o: isize = -1;
        let n = gba.bus.sd_tw_n as u32;
        if a >= gba.bus.sd_tw_a0 && a < gba.bus.sd_tw_a0 + n {
            o = (a - gba.bus.sd_tw_a0) as isize;
        } else if a >= gba.bus.sd_tw_a0 + 0x630u32 && a < gba.bus.sd_tw_a0 + 0x630u32 + n {
            o = (n + (a - gba.bus.sd_tw_a0 - 0x630u32)) as isize;
        }
        if o < 0 {
            continue;
        }
        let mut v = gba.bus.sd_tw_pre[o as usize];
        let mut e = gba.bus.sd_tw_head[o as usize];
        while e >= 0 && gba.bus.sd_tw_t[e as usize] as i64 <= dt {
            v = gba.bus.sd_tw_v[e as usize];
            e = gba.bus.sd_tw_next[e as usize];
        }
        result = (result & !(0xFFu32 << (8 * k))) | ((v as u32) << (8 * k));
    }
    result
}

#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn read_word(gba: &mut Gba, address: u32) -> u32 {
    #[cfg(feature = "cpu_testbus")]
    {
        return gba_testbus_read.with(|h| h.get()).unwrap()(gba, 1, 4, address);
    }
    #[cfg(feature = "biosdrvtrace")]
    bdWatchRead(gba, address, 4);
    rom_cool(gba);
    let cost = access_cycles(gba, address, true, false);
    gba.bus.cycles += cost;
    if bus_page(address) == 0x4 {
        if !gba.bus.dma_active {
            load_sync!(gba, address, cost, 4, {
                let v = read_word_internal(gba, address);
                io_loaded(gba, address, v)
            });
            let v = read_word_internal(gba, address);
            return io_loaded(gba, address, v);
        }
    } else if gba.bus.sync_bits != 0 {
        if !gba.bus.dma_active {
            load_sync!(gba, address, cost, 4, read_word_mapped(gba, address));
        }
        if address < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
            return swap_read_word(gba, address);
        }
    }
    read_word_internal(gba, address)
}

#[inline(never)]
pub fn swap_fetch_half(gba: &mut Gba, address: u32) -> u16 {
    gba.bus.swap_fetching = true;
    let result = read_half(gba, address);
    gba.bus.swap_fetching = false;
    let pc = gba.cpu.r[15];
    if bits_range(pc, 24, 31) == 0x02u32 {
        let v = read_u16_ptr(&gba.bus.bios, pc & 0x3FFEu32) as u32;
        gba.bus.bios_latch = v | (v << 16);
    }
    result
}

#[inline(never)]
pub fn swap_fetch_word(gba: &mut Gba, address: u32) -> u32 {
    gba.bus.swap_fetching = true;
    let result = read_word(gba, address);
    gba.bus.swap_fetching = false;
    let pc = gba.cpu.r[15];
    if bits_range(pc, 24, 31) == 0x02u32 {
        gba.bus.bios_latch = read_u32_ptr(&gba.bus.bios, pc & 0x3FFCu32);
    }
    result
}

pub fn imm_refill_handover(gba: &mut Gba) {
    if gba.bus.imm_pre && !gba.bus.dma_active {
        imm_pre_grant(gba, 0);
    }
}

/// Nim `template imm_fetch(bus, address, fetch)`: injects a `return` into
/// the caller.
macro_rules! imm_fetch {
    ($gba:ident, $address:ident, $fetch:expr) => {
        if IMM_FETCH_WAIT {
            if ($gba.bus.sync_bits & 3) == 1
                && !$gba.bus.dma_active
                && imm_fetch_page(bits_range($address, 24, 27))
            {
                imm_refill_handover($gba);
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
                    catch_up_access($gba, cost);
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
            if ($gba.bus.sync_bits & 16) != 0
                && !$gba.bus.dma_active
                && imm_fetch_page(bits_range($address, 24, 27))
            {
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
                        note_waits($gba, cost);
                    }
                }
                let fstart = bus_now($gba) - cost as CycleCount;
                catch_up_access($gba, cost);
                if IRQ_LAST_WAITS {
                    let fnow = bus_now($gba);
                    if ($gba.bus.sync_bits & 8) != 0
                        && $gba.bus.dma_end_at > fstart
                        && $gba.bus.dma_end_at <= fnow
                    {
                        $gba.bus.lw_end = fnow;
                        $gba.bus.lw_waits = (fnow - fstart) as isize - 1;
                    }
                }
                return result;
            }
        }
    };
}

pub fn fetch_half_miss(gba: &mut Gba, address: u32) -> u16 {
    imm_fetch!(gba, address, fetch_half(gba, address));
    fifo_fetch!(gba, address, fetch_half(gba, address));
    if (gba.bus.sync_bits & (SB_SWAP | 2u8)) != 0 {
        if (gba.bus.sync_bits & SB_SWAP) != 0 && address < 0x04000000u32 {
            return swap_fetch_half(gba, address);
        }
        if DMA_ACCESS_WINDOW {
            if (gba.bus.sync_bits & 2) != 0 {
                gba.bus.sync_bits = gba.bus.sync_bits & !2u8;
                let before = gba.bus.cycles;
                let result = fetch_half(gba, address);
                gba.bus.sync_bits = gba.bus.sync_bits | 2;
                let c = gba.bus.cycles - before;
                window_fetch_sync(gba, c);
                return result;
            }
        }
    }
    if IRQ_LAST_WAITS {
        if (gba.bus.sync_bits & 8) != 0 {
            let before = gba.bus.cycles;
            let page = bits_range(address, 24, 27);
            let result;
            if page == gba.bus.fetch_page {
                result = fetch_half_cached(gba, address, page);
            } else {
                gba.bus.sync_bits = gba.bus.sync_bits & !8u8;
                result = fetch_half(gba, address);
                gba.bus.sync_bits = gba.bus.sync_bits | 8;
                gba.bus.fetch_key = 0xFFFFFFFFu32;
            }
            let c = gba.bus.cycles - before;
            note_waits(gba, c);
            return result;
        }
    }
    read_half(gba, address)
}

pub fn fetch_word_miss(gba: &mut Gba, address: u32) -> u32 {
    imm_fetch!(gba, address, fetch_word(gba, address));
    fifo_fetch!(gba, address, fetch_word(gba, address));
    if (gba.bus.sync_bits & (SB_SWAP | 2u8)) != 0 {
        if (gba.bus.sync_bits & SB_SWAP) != 0 && address < 0x04000000u32 {
            return swap_fetch_word(gba, address);
        }
        if DMA_ACCESS_WINDOW {
            if (gba.bus.sync_bits & 2) != 0 {
                gba.bus.sync_bits = gba.bus.sync_bits & !2u8;
                let before = gba.bus.cycles;
                let result = fetch_word(gba, address);
                gba.bus.sync_bits = gba.bus.sync_bits | 2;
                let c = gba.bus.cycles - before;
                window_fetch_sync(gba, c);
                return result;
            }
        }
    }
    if IRQ_LAST_WAITS {
        if (gba.bus.sync_bits & 8) != 0 {
            let before = gba.bus.cycles;
            let page = bits_range(address, 24, 27);
            let result;
            if page == gba.bus.fetch_page {
                result = fetch_word_cached(gba, address, page);
            } else {
                gba.bus.sync_bits = gba.bus.sync_bits & !8u8;
                result = fetch_word(gba, address);
                gba.bus.sync_bits = gba.bus.sync_bits | 8;
                gba.bus.fetch_key = 0xFFFFFFFFu32;
            }
            let c = gba.bus.cycles - before;
            note_waits(gba, c);
            return result;
        }
    }
    read_word(gba, address)
}

#[inline(never)]
pub fn note_store(gba: &mut Gba, address: u32, width: isize, value: u32) {
    if gba.scheduler.cycles as i64 + gba.bus.cycles as i64 > gba.bus.dyn_deadline {
        gba.bus.track_changes = false;
        gba.cpu.dyn_key = 0;
        return;
    }
    let page = address >> 24;
    let pc = gba.cpu.r[15];
    if (page == 2 || page == 3)
        && (address - gba.bus.snd_wbase) >= gba.bus.snd_wlen
        && !(address + 8 >= pc && address <= pc + 8)
    {
        let same = match width {
            1 => read_byte_internal(gba, address) as u32 == value,
            2 => read_half_internal(gba, address) as u32 == (value & 0xFFFFu32),
            _ => read_word_internal(gba, address) == value,
        };
        if same {
            return;
        }
    }
    gba.bus.dyn_changes += 1;
}

/// Nim `` `[]=`(bus, address, value: uint8) ``.
#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn write_byte(gba: &mut Gba, address: u32, value: u8) {
    #[cfg(feature = "cpu_testbus")]
    {
        gba_testbus_write.with(|h| h.get()).unwrap()(gba, 1, address, value as u32);
        return;
    }
    #[cfg(feature = "biosdrvtrace")]
    bdWatch(gba, address, 1, value as u32);
    if gba.bus.track_changes {
        note_store(gba, address, 1, value as u32);
    }
    rom_cool(gba);
    let cost = access_cycles(gba, address, false, false);
    gba.bus.cycles += cost;
    if bus_page(address) == 0x4 {
        if !gba.bus.dma_active {
            store_sync!(gba, address, cost, {
                gba.bus.byte_io_write = true;
                write_byte_internal(gba, address, value);
                gba.bus.byte_io_write = false;
            });
        }
    } else if gba.bus.sync_bits != 0 {
        if !gba.bus.dma_active {
            store_sync!(gba, address, cost, {
                gba.bus.byte_io_write = true;
                write_byte_mapped(gba, address, value);
                gba.bus.byte_io_write = false;
            });
        }
        if address < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
            swap_write_byte(gba, address, value);
            return;
        }
    }
    gba.bus.byte_io_write = true;
    write_byte_internal(gba, address, value);
    gba.bus.byte_io_write = false;
}

#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn write_half(gba: &mut Gba, address: u32, value: u16) {
    #[cfg(feature = "cpu_testbus")]
    {
        gba_testbus_write.with(|h| h.get()).unwrap()(gba, 2, address, value as u32);
        return;
    }
    #[cfg(feature = "biosdrvtrace")]
    bdWatch(gba, address, 2, value as u32);
    if gba.bus.track_changes {
        note_store(gba, address, 2, value as u32);
    }
    rom_cool(gba);
    let cost = access_cycles(gba, address, false, false);
    gba.bus.cycles += cost;
    if bus_page(address) == 0x4 {
        if !gba.bus.dma_active {
            store_sync!(gba, address, cost, {
                write_half_internal(gba, address, value);
            });
        }
    } else if gba.bus.sync_bits != 0 {
        if !gba.bus.dma_active {
            store_sync!(gba, address, cost, {
                write_half_mapped(gba, address, value);
            });
        }
        if address < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
            swap_write_half(gba, address, value);
            return;
        }
    }
    write_half_internal(gba, address, value);
}

#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn write_word(gba: &mut Gba, address: u32, value: u32) {
    #[cfg(feature = "cpu_testbus")]
    {
        gba_testbus_write.with(|h| h.get()).unwrap()(gba, 4, address, value);
        return;
    }
    #[cfg(feature = "biosdrvtrace")]
    bdWatch(gba, address, 4, value);
    if gba.bus.track_changes {
        note_store(gba, address, 4, value);
    }
    rom_cool(gba);
    let cost = access_cycles(gba, address, true, false);
    gba.bus.cycles += cost;
    if bus_page(address) == 0x4 {
        if !gba.bus.dma_active {
            store_sync!(gba, address, cost, {
                write_word_internal(gba, address, value);
            });
        }
    } else if gba.bus.sync_bits != 0 {
        if !gba.bus.dma_active {
            store_sync!(gba, address, cost, {
                write_word_mapped(gba, address, value);
            });
        }
        if address < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
            swap_write_word(gba, address, value);
            return;
        }
    }
    write_word_internal(gba, address, value);
}

/// Nim `` `[]=`(bus, address, value: uint32) ``: writes a WORD.
pub fn write_byte_u32(gba: &mut Gba, address: u32, value: u32) {
    write_word(gba, address, value);
}

pub fn read_half_rotate(gba: &mut Gba, address: u32) -> u32 {
    let half = read_half(gba, address) as u32;
    let bits = (address & 1) * 8;
    (half >> bits) | (half << (32 - bits))
}

pub fn read_half_signed(gba: &mut Gba, address: u32) -> u32 {
    if bit(address, 0) {
        gba.bus.ldrsh_odd = true;
        let b = read_byte(gba, address);
        gba.bus.ldrsh_odd = false;
        b as i8 as i32 as u32
    } else {
        read_half(gba, address) as i16 as i32 as u32
    }
}

pub fn read_word_rotate(gba: &mut Gba, address: u32) -> u32 {
    let word = read_word(gba, address);
    let bits = (address & 3) * 8;
    (word >> bits) | (word << (32 - bits))
}

pub fn code_home(gba: &mut Gba, pc: u32) -> u32 {
    let mut result = bits_range(pc, 24, 27);
    if pc < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
        result = result ^ 2;
    }
    if result == 0x2 && gba.bus.ewram_off {
        result = 0x3;
    }
    result
}

pub fn code_half(gba: &mut Gba, a: u32) -> u32 {
    if a < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
        let p = bits_range(a, 24, 27);
        if p == 0x2 {
            read_u16_ptr(&gba.bus.bios, a & 0x3FFEu32) as u32
        } else if p < 0x2 {
            read_half_internal(gba, a ^ 0x02000000u32) as u32
        } else {
            0u32
        }
    } else {
        read_half_internal(gba, a) as u32
    }
}

pub fn code_word(gba: &mut Gba, a: u32) -> u32 {
    if a < 0x04000000u32 && (gba.bus.sync_bits & SB_SWAP) != 0 {
        let p = bits_range(a, 24, 27);
        if p == 0x2 {
            read_u32_ptr(&gba.bus.bios, a & 0x3FFCu32)
        } else if p < 0x2 {
            read_word_internal(gba, a ^ 0x02000000u32)
        } else {
            0u32
        }
    } else {
        read_word_internal(gba, a)
    }
}

pub fn read_open_bus_word(gba: &mut Gba, address: u32) -> u32 {
    // PORT: log("Reading open bus ...") is a no-op unless -d:log
    // PORT: dropped when defined(obuslatch) / defined(obuslatchdbg)
    if gba.bus.dma_active {
        if DMA_READS_CPU_BUS {
            if gba.bus.dma_bus_fresh {
                return dma_bus_word(gba);
            }
        }
        return gba.bus.dma_open_bus;
    }
    let fetch_start = gba.scheduler.cycles - gba.bus.synced as CycleCount;
    let access: isize = if bits_range(address, 28, 31) > 0 {
        1
    } else {
        gba.bus.wait16_n[bits_range(address, 24, 27) as usize] as isize
    };
    let read_end = if gba.bus.cycles == 0 { gba.bus.access_end } else { bus_now(gba) };
    let read_start = read_end - access as CycleCount;
    if !gba.scheduler.dispatching {
        catch_up(gba);
    }
    // PORT: dropped when defined(obusdbg)
    if gba.bus.dma_has_run && gba.bus.dma_request_at > fetch_start && gba.bus.dma_request_at <= read_start {
        return gba.bus.dma_open_bus;
    }
    if OBUS_BOUNDARY_HALF {
        if gba.bus.dma_has_run && gba.bus.dma_request_at == fetch_start && gba.cpu.cpsr.thumb() {
            let pc = gba.cpu.r[15];
            let pc_region = code_home(gba, pc);
            if (pc_region == 0x0 || pc_region == 0x3) && bits_range(pc, 28, 31) == 0 && pc >= 2 {
                let newer = code_half(gba, pc & !1u32);
                return if (pc & 2) != 0 {
                    (newer << 16) | (gba.bus.dma_open_bus & 0xFFFFu32)
                } else {
                    (gba.bus.dma_open_bus & 0xFFFF0000u32) | newer
                };
            }
        }
    }
    let pc = gba.cpu.r[15];
    fetch_bus_word(gba, pc)
}

pub fn fetch_bus_word(gba: &mut Gba, pc: u32) -> u32 {
    let pc_region = code_home(gba, pc);
    if pc_region == 0x1 || pc_region == 0x4 || pc_region > 0xD || bits_range(pc, 28, 31) > 0 {
        return 0u32;
    }
    let word: u32 = if gba.cpu.cpsr.thumb() {
        if pc_region == 0x7 {
            read_word_internal(gba, pc & !3u32)
        } else if pc_region == 0x0 || pc_region == 0x3 {
            let older = if pc < 2 { code_half(gba, pc & !1u32) } else { code_half(gba, (pc - 2) & !1u32) };
            let newer = code_half(gba, pc & !1u32);
            if (pc & 2) != 0 {
                (newer << 16) | older
            } else {
                (older << 16) | newer
            }
        } else {
            let opcode = code_half(gba, pc & !1u32);
            (opcode << 16) | opcode
        }
    } else {
        code_word(gba, pc & !3u32)
    };
    word
}

pub fn dma_bus_word(gba: &mut Gba) -> u32 {
    if gba.bus.load_size != 0 && gba.bus.load_pc == gba.cpu.r[15] && gba.bus.load_start < gba.bus.dma_bus_req {
        let a = gba.bus.load_addr;
        match bits_range(a, 24, 27) {
            0x2 | 0x5 | 0x6 | 0x8 | 0x9 | 0xA | 0xB | 0xC => {
                if bits_range(a, 28, 31) == 0 && !(bits_range(a, 24, 27) >= 0x8 && address_in_gpio(a)) {
                    match gba.bus.load_size {
                        4 => return read_word_internal(gba, a),
                        2 => {
                            let h = read_half_internal(gba, a) as u32;
                            return h | (h << 16);
                        }
                        _ => return (read_byte_internal(gba, a) as u32) * 0x01010101u32,
                    }
                }
            }
            0x7 => {
                if bits_range(a, 28, 31) == 0 {
                    return read_word_internal(gba, a & !3u32);
                }
            }
            0x4 => {
                if DMA_READS_IO_LOAD {
                    if bits_range(a, 28, 31) == 0 {
                        let lanes: u32 = if !gba.bus.load_io_ok {
                            0u32
                        } else {
                            match gba.bus.load_size {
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
                        let mut w = gba.bus.load_io & lanes;
                        gba.bus.dma_bus_fresh = false;
                        for k in 0u32..=3u32 {
                            if (lanes & (0xFFu32 << (8 * k))) == 0 {
                                w = w | ((read_byte_internal(gba, (a & !3u32) + k) as u32) << (8 * k));
                            }
                        }
                        gba.bus.dma_bus_fresh = true;
                        return w;
                    }
                }
            }
            0x3 => {
                if bits_range(a, 28, 31) == 0 {
                    let w = read_word_internal(gba, a & !3u32);
                    if gba.bus.load_size == 4 {
                        return w;
                    }
                    let other = if bits_range(gba.cpu.r[15], 24, 27) == 3 {
                        let pc = gba.cpu.r[15];
                        fetch_bus_word(gba, pc)
                    } else {
                        gba.bus.iwram_latch
                    };
                    let mask = if gba.bus.load_size == 2 {
                        0xFFFFu32 << ((a & 2) * 8)
                    } else {
                        0xFFu32 << ((a & 3) * 8)
                    };
                    return (w & mask) | (other & !mask);
                }
            }
            _ => {}
        }
    }
    let mut pc = gba.cpu.r[15];
    if gba.bus.synced == 0 && !halted(&gba.cpu) {
        let step = if gba.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
        pc -= step;
        if DMA_SEES_REFILL_FETCH {
            if gba.cpu.refill_pending && gba.bus.dma_bus_tail > 0 {
                let page = bits_range(gba.cpu.r[15], 24, 27) as usize;
                let second = if gba.cpu.cpsr.thumb() {
                    gba.bus.wait16_s[page] as isize
                } else {
                    gba.bus.wait32_s[page] as isize
                };
                if gba.bus.dma_bus_tail >= second {
                    pc -= step;
                }
            }
        }
    }
    fetch_bus_word(gba, pc)
}

pub fn read_open_bus_value(gba: &mut Gba, address: u32) -> u8 {
    (read_open_bus_word(gba, address) >> ((address & 3) * 8)) as u8
}
