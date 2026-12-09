//! Port of src/dingbat/nds/nds.nim (one namespace with nds.nim's includes).

use crate::nds::*;
use crate::nds::{boot::*, bus7::*, bus9::*};
use crate::nds::sched::{FRAME_CYCLES, HBLANK_CYCLES, LINES, LINE_CYCLES, VISIBLE_LINES};
use crate::nds::timing::NO_ADDR;
use core::cmp::{max, min};

// DTLB_SIZE, DT_DTCM, DT_MAIN, DT_UNC, DT_BUF, DTLB_LOG and the types
// (NdsBoot, the bus tags, DtlbEntry, Nds) are in types.rs.

pub const MAIN_RAM_SIZE: isize = 4 * 1024 * 1024;
pub const ARM9_CYCLES_PER_INSTR: isize = 1;
pub const ARM7_CYCLES_PER_INSTR: isize = 0;
pub const SLICE: isize = 64;
pub const NO_PAGE: u32 = 0xFFFF_FFFF;

pub fn note_unmapped(n: &mut Nds, who: &str, a: u32, write: bool) {
    n.unmapped_count += 1;
    n.idle_epoch9 += 1;
    n.idle_epoch7 += 1;
    if n.unmapped_log < 32 {
        n.unmapped_log += 1;
        eprintln!("nds {}: unmapped {}0x{:08X}", who, if write { "write " } else { "read " }, a);
    }
}

pub fn log_io(n: &mut Nds, who: &str, a: u32, v: u32, mask: u32, write: bool, pc: u32) {
    let line = format!(
        "{}{}{:08X} = {:08X}{} pc={:08X}",
        who,
        if write { " W " } else { " R " },
        a,
        v,
        if write && mask != 0xFFFF_FFFFu32 { format!(" mask {:08X}", mask) } else { String::new() },
        pc
    );
    if line == n.io_last {
        n.io_repeat += 1;
        return;
    }
    if n.io_repeat > 0 {
        eprintln!("  (x{})", n.io_repeat + 1);
    }
    n.io_last = line;
    n.io_repeat = 0;
    eprintln!("{}", n.io_last);
}

// PORT: dropped watch_write (its whole body is `when defined(ndsdebug)`).

pub fn slot2_read<const width: isize>(n: &mut Nds, a: u32, is9: bool) -> u32 {
    let owner9 = (n.exmemcnt & 0x80) == 0;
    if owner9 != is9 {
        return 0;
    }
    if is9 {
        n.idle_epoch9 += 1;
    } else {
        n.idle_epoch7 += 1;
    }
    if is9 {
        n.arm9.attn = true;
    } else {
        n.arm7.attn = true;
    }
    let result: u32;
    if a >= 0x0A00_0000u32 {
        let b = slot2::ram_read8(&mut n.slot2, a);
        result = if width == 32 {
            b * 0x0101_0101u32
        } else if width == 16 {
            b * 0x0101u32
        } else {
            b
        };
    } else {
        let rom_n = (if is9 { n.slot9_t.rom_n } else { n.slot7_t.rom_n }) as isize;
        result = if width == 32 {
            let lo = slot2::rom_read16(&mut n.slot2, a & !3u32, rom_n);
            lo | (slot2::rom_read16(&mut n.slot2, (a & !3u32) + 2, rom_n) << 16)
        } else if width == 16 {
            slot2::rom_read16(&mut n.slot2, a & !1u32, rom_n)
        } else {
            (slot2::rom_read16(&mut n.slot2, a & !1u32, rom_n) >> ((a & 1) * 8)) & 0xFF
        };
    }
    // PORT: dropped when defined(ndsdebug) (iolog)
    result
}

pub fn slot2_write<const width: isize>(n: &mut Nds, a: u32, v: u32, is9: bool) {
    let owner9 = (n.exmemcnt & 0x80) == 0;
    // PORT: dropped when defined(ndsdebug) (iolog)
    if owner9 != is9 {
        return;
    }
    if is9 {
        n.arm9.attn = true;
    } else {
        n.arm7.attn = true;
    }
    if a >= 0x0A00_0000u32 {
        let b = if width == 8 { v as u8 } else { (v >> (8 * (a & ((width / 8 - 1) as u32)))) as u8 };
        slot2::ram_write8(&mut n.slot2, a, b);
    } else {
        if width == 32 {
            slot2::rom_write(&mut n.slot2, a & !3u32, v & 0xFFFF, 16);
            slot2::rom_write(&mut n.slot2, (a & !3u32) + 2, v >> 16, 16);
        } else {
            slot2::rom_write(&mut n.slot2, a, v, width);
        }
    }
}

/// PORT: Nim passes `log`/`logged` as `var` aliases of `n.dtlb_log` +
/// `n.dtlb_logged` or `n.dtlb_dlog` + `n.dtlb_dlogged`; here `dlog` picks.
#[inline]
pub fn dtlb_clear(n: &mut Nds, dlog: bool) {
    let logged = if dlog { n.dtlb_dlogged } else { n.dtlb_logged };
    for k in 0..min(logged, DTLB_LOG as isize) {
        let l = if dlog { n.dtlb_dlog[k as usize] } else { n.dtlb_log[k as usize] };
        let i = (l & 0x7FFF) as usize;
        if (l & 0x8000) != 0 {
            n.wtlb9[i].tag = NO_PAGE;
        } else {
            n.rtlb9[i].tag = NO_PAGE;
        }
    }
    if dlog {
        n.dtlb_dlogged = 0;
    } else {
        n.dtlb_logged = 0;
    }
}

pub fn dtlb_off(n: &mut Nds) {
    if n.dtlb_logged > DTLB_LOG as isize || n.dtlb_dlogged > DTLB_LOG as isize {
        for i in 0..DTLB_SIZE {
            n.rtlb9[i].tag = NO_PAGE;
            n.wtlb9[i].tag = NO_PAGE;
        }
        n.dtlb_logged = 0;
        n.dtlb_dlogged = 0;
    } else {
        dtlb_clear(n, false);
        dtlb_clear(n, true);
    }
}

pub fn dtlb_dc_switched(n: &mut Nds) {
    if n.dtlb_dlogged > DTLB_LOG as isize {
        dtlb_off(n);
    } else {
        dtlb_clear(n, true);
    }
}

pub fn fetch_paths_off(n: &mut Nds) {
    n.fline9 = NO_PAGE;
    n.fpage7 = NO_PAGE;
    dtlb_off(n);
}

#[inline]
pub fn page_apart_now(n: &mut Nds, p: isize) {
    if (n.fline9 >> 19) == 2 && ((n.fline9 >> 7) & 0x3FF) as isize == p {
        n.fline9 = NO_PAGE;
    }
    if (n.fpage7 >> 12) == 2 && (n.fpage7 & 0x3FF) as isize == p {
        n.fpage7 = NO_PAGE;
    }
    let e = &mut n.rtlb9[(p & (DTLB_SIZE as isize - 1)) as usize];
    if (e.tag >> 12) == 2 && (e.tag & 0x3FF) as isize == p {
        e.tag = NO_PAGE;
    }
}

#[inline(always)]
pub fn rd16(s: &[u8], i: isize) -> u32 {
    let i = i as usize;
    (s[i] as u32) | ((s[i + 1] as u32) << 8)
}
#[inline(always)]
pub fn rd32(s: &[u8], i: isize) -> u32 {
    let i = i as usize;
    (s[i] as u32) | ((s[i + 1] as u32) << 8) | ((s[i + 2] as u32) << 16) | ((s[i + 3] as u32) << 24)
}
#[inline(always)]
pub fn wr16(s: &mut [u8], i: isize, v: u32) {
    let i = i as usize;
    s[i] = v as u8;
    s[i + 1] = (v >> 8) as u8;
}
#[inline(always)]
pub fn wr32(s: &mut [u8], i: isize, v: u32) {
    let i = i as usize;
    s[i] = v as u8;
    s[i + 1] = (v >> 8) as u8;
    s[i + 2] = (v >> 16) as u8;
    s[i + 3] = (v >> 24) as u8;
}

// include bus9, bus7, boot: bus9.rs, bus7.rs, boot.rs

// ---------------------------------------------------------------------------
// Burst-mode DMA

pub const GX_DMA_BURST: isize = 112;

pub fn gx_dma(n: &mut Nds) {
    for i in 0..=3usize {
        let mut left = n.dma9.ch[i].cur_count;
        while left > 0
            && n.dma9.ch[i].enabled
            && dma::timing(&mut n.dma9, i as isize) == dtGxFifo
            && gpu3d::fifo_wants_dma(&mut n.gpu3d)
        {
            let units = min(left, GX_DMA_BURST as u32);
            dma::transfer_units::<Dma9Bus>(n, i as isize, units);
            left -= units;
        }
    }
}

pub fn gx_service(n: &mut Nds, appended: bool) {
    let mode = gpu3d::fifo_irq_mode(&mut n.gpu3d);
    let want_dma = dma::waiting(&mut n.dma9, dtGxFifo);
    if mode == 0 && !want_dma {
        return;
    }
    if appended && sched::is_scheduled(&n.sched, evGxFifo) {
        return;
    }
    let now = n.sched.now;
    gpu3d::catch_up(&mut n.gpu3d, &mut n.sched, now);
    gpu3d::update_irq(&mut n.gpu3d, &mut n.irq9, &mut n.sched);
    if want_dma {
        gx_dma(n);
    }
    let mut at = i64::MAX;
    if want_dma || mode == 1 {
        at = gpu3d::wake_at(&mut n.gpu3d, &mut n.sched, 128);
    }
    if mode == 2 {
        at = min(at, gpu3d::wake_at(&mut n.gpu3d, &mut n.sched, 1));
    }
    if at == i64::MAX {
        sched::cancel(&mut n.sched, evGxFifo);
    } else {
        let t = max(at, n.sched.now + 1);
        sched::schedule(&mut n.sched, t, evGxFifo);
    }
}

/// Nim's `mmem_request(ctx: pointer)` callback (gpu.nim calls it as
/// `nds::mmem_request(n)`).
pub fn mmem_request(n: &mut Nds) -> bool {
    for i in 0..=3usize {
        if n.mmem_armed[i] && n.dma9.ch[i].enabled && dma::timing(&mut n.dma9, i as isize) == dtMainMemDisplay {
            let units = n.dma9.ch[i].cur_count;
            dma::transfer_units::<Dma9Bus>(n, i as isize, units);
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Display timing events

/// PORT: Nim's `n` parameter is unused and `s`/`c` are fields of it
/// (stat9 + irq9 or stat7 + irq7); the machine is dropped so both can be
/// borrowed.
pub fn dispstat_irqs(s: &DispStat, c: &mut IrqCtl, src: IrqSource) {
    match src {
        irqVBlank => {
            if s.vblank_irq {
                irq::raise_irq(c, src);
            }
        }
        irqHBlank => {
            if s.hblank_irq {
                irq::raise_irq(c, src);
            }
        }
        irqVCount => {
            if s.vcount_irq {
                irq::raise_irq(c, src);
            }
        }
        _ => {}
    }
}

pub fn on_hblank(n: &mut Nds) {
    n.gpu.in_hblank = true;
    if n.gpu.vcount < VISIBLE_LINES {
        let y = n.gpu.vcount;
        gpu::render_line(n, y);
        dma::trigger::<Dma9Bus>(n, dtHBlank);
    }
    dispstat_irqs(&n.gpu.stat9, &mut n.irq9, irqHBlank);
    dispstat_irqs(&n.gpu.stat7, &mut n.irq7, irqHBlank);
}

pub fn on_line_end(n: &mut Nds) {
    n.gpu.in_hblank = false;
    if n.vcount_write >= 0 {
        n.gpu.vcount = n.vcount_write;
        n.vcount_write = -1;
    } else {
        n.gpu.vcount += 1;
        if n.gpu.vcount == LINES {
            n.gpu.vcount = 0;
        }
    }
    n.line_start = n.sched.now;
    // the next line 192, for a write stalled behind a pending swap
    let to_vblank = (VISIBLE_LINES - n.gpu.vcount + LINES) % LINES;
    n.gpu3d.next_vblank =
        n.line_start + (if to_vblank == 0 { LINES } else { to_vblank }) as i64 * LINE_CYCLES as i64;
    gpu::start_line(n);
    if n.gpu.vcount == VISIBLE_LINES {
        n.gpu.in_vblank = true;
        n.gpu.frame_count += 1;
        n.frame_done = true;
        dispstat_irqs(&n.gpu.stat9, &mut n.irq9, irqVBlank);
        dispstat_irqs(&n.gpu.stat7, &mut n.irq7, irqVBlank);
        dma::trigger::<Dma9Bus>(n, dtVBlank);
        dma::trigger::<Arm7Bus>(n, dtVBlank);
        gpu3d::on_vblank(&mut n.gpu3d, &mut n.irq9, &mut n.sched);
        gx_service(n, false); // the swap releases the FIFO
    } else if n.gpu.vcount == LINES - 1 {
        n.gpu.in_vblank = false;
    } else if n.gpu.vcount == 0 {
        dma::trigger::<Dma9Bus>(n, dtDisplayStart);
        for i in 0..=3usize {
            n.mmem_armed[i] = n.dma9.ch[i].enabled && dma::timing(&mut n.dma9, i as isize) == dtMainMemDisplay;
        }
    }
    if n.gpu.vcount == n.gpu.stat9.vcount_setting as isize {
        dispstat_irqs(&n.gpu.stat9, &mut n.irq9, irqVCount);
    }
    if n.gpu.vcount == n.gpu.stat7.vcount_setting as isize {
        dispstat_irqs(&n.gpu.stat7, &mut n.irq7, irqVCount);
    }
    let t = n.line_start + HBLANK_CYCLES as i64;
    sched::schedule(&mut n.sched, t, evHBlank);
    let t = n.line_start + LINE_CYCLES as i64;
    sched::schedule(&mut n.sched, t, evLineEnd);
}

pub fn dispatch(n: &mut Nds, ev: NdsEvent) {
    n.ev_epoch += 1; // devices; memory changes bump idle_epoch (arm/cpu.nim)
    match ev {
        evHBlank => on_hblank(n),
        evLineEnd => on_line_end(n),
        evTimer9_0 | evTimer9_1 | evTimer9_2 | evTimer9_3 => {
            timers::on_event(&mut n.timers9, &mut n.sched, &mut n.irq9, ev)
        }
        evTimer7_0 | evTimer7_1 | evTimer7_2 | evTimer7_3 => {
            timers::on_event(&mut n.timers7, &mut n.sched, &mut n.irq7, ev)
        }
        evCartDone => {
            cart::word_ready(&mut n.cart);
            if n.cart.owner_arm7 {
                dma::trigger::<Arm7Bus>(n, dtCart);
            } else {
                dma::trigger::<Dma9Bus>(n, dtCart);
            }
        }
        evSpuSample => {
            spu::tick(n);
            n.spu.next_tick += spu::SPU_TICK_CYCLES as i64;
            let t = n.spu.next_tick;
            sched::schedule(&mut n.sched, t, evSpuSample);
        }
        evGxFifo => gx_service(n, false),
        evWifi => wifi::on_event(&mut n.wifi, &mut n.sched, &mut n.irq7),
        evSpi => spi::transfer_end(&mut n.spi, &mut n.sched, &mut n.irq7),
        evRtc => rtc::on_event(&mut n.rtc, &mut n.sched, &mut n.irq7),
    }
}

// ---------------------------------------------------------------------------
// Construction and the frame loop

/// PORT: Nim's readFile raises on a read error; here the error is returned.
pub fn read_file_bytes(path: &str) -> std::io::Result<Vec<u8>> {
    if path.is_empty() || !std::path::Path::new(path).is_file() {
        return Ok(Vec::new());
    }
    std::fs::read(path)
}

pub fn can_firmware_boot(bios9: &[u8], bios7: &[u8], firmware: &[u8]) -> bool {
    bios9.len() as isize >= hle_bios::BIOS9_SIZE as isize
        && bios7.len() as isize >= hle_bios::BIOS7_SIZE as isize
        && firmware.len() >= 256 * 1024
}

pub fn new_nds(
    rom: Vec<u8>,
    bios9: Vec<u8>,
    bios7: Vec<u8>,
    firmware: Vec<u8>,
    force_hle: bool,
    boot: NdsBoot,
) -> Box<Nds> {
    let mut n: Box<Nds> = Box::new(Nds::default());
    n.sched = sched::new_nds_scheduler();
    n.vcount_write = -1;
    n.main_ram = vec![0u8; MAIN_RAM_SIZE as usize];
    n.shared_wram = vec![0u8; 32 * 1024];
    n.arm7_wram = vec![0u8; 64 * 1024];
    n.itcm = vec![0u8; 32 * 1024];
    n.dtcm = vec![0u8; 16 * 1024];
    n.hle_bios9 = force_hle || (bios9.len() as isize) < hle_bios::BIOS9_SIZE as isize;
    n.hle_bios7 = force_hle || (bios7.len() as isize) < hle_bios::BIOS7_SIZE as isize;
    n.bios9 = if n.hle_bios9 { hle_bios::hle_bios9_image() } else { bios9.clone() };
    n.bios7 = if n.hle_bios7 { hle_bios::hle_bios7_image() } else { bios7.clone() };
    n.irq9 = IrqCtl::default();
    n.irq7 = IrqCtl::default();
    n.input = Input::default();
    n.gpu = gpu::new_gpu();
    n.gpu3d = gpu3d::new_gpu3d();
    // PORT: dropped cursor wiring `n.gpu3d.sched = n.sched`
    n.gpu3d.next_vblank = VISIBLE_LINES as i64 * LINE_CYCLES as i64;
    // PORT: dropped cursor wiring `n.gpu.gpu3d = n.gpu3d`, `n.gpu.mmem_req =
    // mmem_request`, `n.gpu.mmem_ctx = n` (gpu.rs calls nds::mmem_request(n))
    n.timers9 = Timers { first_event: evTimer9_0, ..Default::default() };
    n.timers7 = Timers { first_event: evTimer7_0, ..Default::default() };
    n.dma9 = dma::new_dma(true);
    n.dma7 = dma::new_dma(false);
    n.ipc = ipc::new_ipc();
    n.divsqrt = divsqrt::new_divsqrt();
    n.spi = spi::new_spi(if firmware.len() > 0 { firmware.clone() } else { boot::synth_firmware() });
    // PORT: `n.spi.set_sched(n.sched)` without the cursor (it also makes the
    // mic and sets bl_level)
    spi::set_sched(&mut n.spi);
    n.cart = cart::new_cart(rom);
    cart::set_key1_table(&mut n.cart, cartcrypt::key1_table_from_bios7(&bios7));
    n.spu = spu::new_spu();
    n.rtc = rtc::new_rtc();
    // PORT: dropped cursor wiring `n.rtc.sched = n.sched`, `n.rtc.irq = n.irq7`
    n.wifi = wifi::new_wifi();
    n.slot2 = slot2::new_slot2();
    n.arm9 = cpu::new_arm_cpu(ARM9_CYCLES_PER_INSTR as i64);
    n.arm7 = cpu::new_arm_cpu(ARM7_CYCLES_PER_INSTR as i64);
    // DINGBAT_NDS_NO_SKIP=1: execute every idle loop pass and draw every 3D
    // frame, for checking that skipping changes nothing (docs/nds/perf.md)
    let skip = std::env::var("DINGBAT_NDS_NO_SKIP").unwrap_or_default() != "1";
    n.arm9.wl_on = skip;
    n.arm7.wl_on = skip;
    n.gpu3d.reuse_on = skip;
    n.gpu.engine_a.lc_on = skip;
    n.gpu.engine_b.lc_on = skip;
    n.long_on = skip;
    cp15::reset(&mut n.cp15);
    timing::init_timing(&mut n.tm);
    timing::update_regions(&mut n.tm, &n.cp15);
    n.pu_ok = [NO_PAGE, NO_PAGE, NO_PAGE];
    n.last_fetch9 = NO_ADDR;
    n.last_data9 = NO_ADDR;
    n.last_pc9 = NO_ADDR;
    n.dtlb_logged = DTLB_LOG as isize + 1; // every entry (tags start at 0, a page)
    n.dtlb_dlogged = 0;
    fetch_paths_off(&mut n);
    n.last_fetch7 = NO_ADDR;
    n.last_data7 = NO_ADDR;
    n.ovl9 = -1;
    n.ovlx9 = -1; // no opcode (bus9.nim overlap9)
    if boot == nbFirmware && !force_hle && can_firmware_boot(&bios9, &bios7, &firmware) {
        boot::firmware_boot(&mut n);
    } else {
        if boot == nbFirmware {
            eprintln!(
                "nds: firmware boot needs bios9.bin, bios7.bin and firmware.bin dumps (and no forced HLE); direct boot instead"
            );
        }
        boot::direct_boot(&mut n);
    }
    sched::schedule(&mut n.sched, HBLANK_CYCLES as i64, evHBlank);
    sched::schedule(&mut n.sched, LINE_CYCLES as i64, evLineEnd);
    let t = n.spu.next_tick;
    sched::schedule(&mut n.sched, t, evSpuSample);
    n
}

/// PORT: Nim raises IOError from readFile to the caller; here an
/// unreadable file (one that exists but cannot be read) panics.
pub fn load_nds(rom_path: &str, bios_dir: &str, boot: NdsBoot) -> Box<Nds> {
    let dir = if bios_dir.len() > 0 {
        bios_dir.to_string()
    } else {
        std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default()
    };
    let join = |f: &str| std::path::Path::new(&dir).join(f).to_string_lossy().into_owned();
    let read = |p: &str| read_file_bytes(p).unwrap_or_else(|e| panic!("{}: {}", p, e));
    let rom = read(rom_path);
    let bios9 = read(&join("bios9.bin"));
    let bios7 = read(&join("bios7.bin"));
    let firmware = read(&join("firmware.bin"));
    new_nds(
        rom,
        bios9,
        bios7,
        firmware,
        std::env::var("DINGBAT_NDS_HLE").unwrap_or_default() == "1",
        boot,
    )
}

// ---------------------------------------------------------------------------
// Sleep (GBATEK "DS Power Control", HALTCNT; "BIOS Halt Functions", Stop/Sleep)

pub const SLEEP_WAKE: u32 = (1u32 << (irqSerial as u32))
    | (1u32 << (irqKeypad as u32))
    | (1u32 << (irqGbaSlot as u32))
    | (1u32 << (irqLid as u32));

#[inline]
pub fn wake_pending(n: &mut Nds) -> bool {
    (n.irq7.ie & n.irq7.iff & SLEEP_WAKE) != 0
}

#[inline]
pub fn asleep(n: &mut Nds) -> bool {
    n.sleeping || n.spi.power_off
}

#[inline]
pub fn powered_off(n: &mut Nds) -> bool {
    n.spi.power_off
}

pub fn show_power_off(n: &mut Nds) {
    for i in 0..256 * 192 {
        n.gpu.top[i] = 0;
        n.gpu.bottom[i] = 0;
    }
}

pub fn wake_from_sleep(n: &mut Nds) {
    if n.sleeping && wake_pending(n) {
        n.sleeping = false;
    }
}

pub fn sleep_for(n: &mut Nds, cycles: i64) {
    if n.spi.power_off {
        return;
    }
    wake_from_sleep(n);
    if !n.sleeping {
        return;
    }
    // PORT: Nim passes the closure `proc(): bool = n.wake_pending()`.
    rtc::sleep_advance(n, cycles, wake_pending);
    wake_from_sleep(n);
}

#[inline(never)]
pub fn slice_cut(n: &mut Nds) -> i64 {
    let wakes = if n.long_h9 {
        <Arm9Bus as ArmBus>::irq_wake(n)
    } else {
        <Arm7Bus as ArmBus>::irq_wake(n)
    };
    if wakes || sched::next_at(&n.sched) != n.long_next || asleep(n) {
        let c = max(n.sched.now, n.slice_from);
        n.cut_at = min(
            n.cut_at,
            n.slice_from + SLICE as i64 * ((c - n.slice_from) / SLICE as i64 + 1),
        );
    }
    n.cut_at
}

// Nim `slice_cut*(b: Arm9Bus)` / `slice_cut*(b: Arm7Bus)` are the ArmBus
// mixins (bus9.rs / bus7.rs `impl ArmBus`): `if n.long_slice {
// nds::slice_cut(n) } else { i64::MAX }`.

pub fn run_long(n: &mut Nds, slice_end: i64, h9: bool) {
    let start = n.sched.now;
    n.long_slice = true;
    n.long_h9 = h9;
    n.slice_from = start;
    n.long_next = sched::next_at(&n.sched);
    n.cut_at = i64::MAX;
    let mut e = slice_end;
    if h9 {
        if n.arm7.cycles < slice_end {
            cpu::run::<Arm7Bus>(n, slice_end);
        }
        let _ = slice_cut(n); // the last access (its `attn` is not looked at
        n.long_slice = false; // when it took the clock past the end)
        e = min(e, n.cut_at);
        n.arm9.cycles = max(n.arm9.cycles, e); // halted to the end of the last step
    } else {
        if n.arm9.cycles < slice_end {
            cpu::run::<Arm9Bus>(n, slice_end);
        }
        let _ = slice_cut(n);
        n.long_slice = false;
        if n.cut_at != i64::MAX {
            // the ARM7 sat out the steps before the one it was cut in, then gets it
            e = min(e, n.cut_at);
            n.arm7.cycles = max(n.arm7.cycles, n.cut_at - SLICE as i64);
            n.sched.now = n.cut_at - SLICE as i64;
            if n.arm7.cycles < e {
                cpu::run::<Arm7Bus>(n, e);
            }
        } else {
            n.arm7.cycles = max(n.arm7.cycles, slice_end);
        }
    }
    n.sched.now = e;
}

#[inline]
pub fn quiet(n: &mut Nds) -> bool {
    #[inline(always)]
    fn spins<B: ArmBus>(n: &mut Nds) -> bool {
        cpu::idle_now::<B>(n) && !(B::irq_line(n) && (B::cpu(n).cpsr & cpu::FLAG_I) == 0)
    }
    (spins::<Arm9Bus>(n) || (n.arm9.halted && !<Arm9Bus as ArmBus>::irq_wake(n)))
        && (spins::<Arm7Bus>(n) || (n.arm7.halted && !<Arm7Bus as ArmBus>::irq_wake(n)))
}

pub fn run_until(n: &mut Nds, target: i64) {
    let mut ev: NdsEvent = evHBlank;
    let mut at: i64 = 0;
    n.ev_epoch += 1; // the frontend may have changed keys, touch, ...
    if asleep(n) {
        let c = max(0i64, target - n.sched.now);
        sleep_for(n, c);
        if n.spi.power_off {
            show_power_off(n);
        }
        return;
    }
    while n.sched.now < target {
        if asleep(n) {
            // the ARM7 went to sleep (or off) in the last slice
            if n.spi.power_off {
                show_power_off(n);
            }
            return;
        }
        let mut slice_end = min(target, sched::next_at(&n.sched));
        let both_halted = n.arm9.halted && n.arm7.halted;
        if !both_halted && !quiet(n) {
            let h9 = n.arm9.halted && !<Arm9Bus as ArmBus>::irq_wake(n);
            let h7 = n.arm7.halted && !<Arm7Bus as ArmBus>::irq_wake(n);
            if (h9 || h7)
                && n.long_on
                && slice_end - n.sched.now > SLICE as i64
                && n.arm9.trace == 0
                && n.arm7.trace == 0
            {
                run_long(n, slice_end, h9);
                while sched::pop_due(&mut n.sched, &mut ev, &mut at) {
                    dispatch(n, ev);
                }
                continue;
            }
            slice_end = min(slice_end, n.sched.now + SLICE as i64);
        }
        let start = n.sched.now;
        if n.arm9.cycles < slice_end {
            cpu::run::<Arm9Bus>(n, slice_end);
        }
        n.sched.now = start;
        if n.arm7.cycles < slice_end {
            cpu::run::<Arm7Bus>(n, slice_end);
        }
        n.sched.now = slice_end;
        while sched::pop_due(&mut n.sched, &mut ev, &mut at) {
            dispatch(n, ev);
        }
    }
}

pub fn run_frame(n: &mut Nds) {
    n.frame_done = false;
    if asleep(n) {
        // a frame's worth of sleep; the screens show what they last showed
        sleep_for(n, FRAME_CYCLES as i64);
        if n.spi.power_off {
            show_power_off(n);
        }
        if asleep(n) {
            return;
        }
    }
    let limit = n.sched.now + 2 * FRAME_CYCLES as i64;
    while !n.frame_done && n.sched.now < limit {
        let t = min(limit, n.sched.now + LINE_CYCLES as i64);
        run_until(n, t);
        if asleep(n) {
            if n.spi.power_off {
                show_power_off(n);
            }
            break;
        }
    }
    slot2::end_frame(&mut n.slot2);
}

pub fn insert_slot2(n: &mut Nds, kind: Slot2Kind, rom: Vec<u8>, save: Vec<u8>) {
    match kind {
        s2Empty => slot2::eject(&mut n.slot2),
        s2GbaCart => slot2::insert_gba(&mut n.slot2, rom, save),
        s2RumblePak => slot2::insert_rumble_pak(&mut n.slot2),
        s2ExpansionPak => slot2::insert_expansion_pak(&mut n.slot2),
    }
    if n.arm9.instr_count == 0 {
        let info = slot2::gba_header_info(&mut n.slot2);
        for i in 0..12usize {
            n.main_ram[0x3FFC30 + i] = info[i];
        }
    }
}

/// PORT: Nim reaches the cart through `n.slot2.gba_cart` (a nilable
/// pointer); here a match on `dev`, which is what gba_cart does.
pub fn slot2_save(n: &mut Nds) -> Vec<u8> {
    match &mut n.slot2.dev {
        SlotGbaCart(c) => {
            c.dirty = false;
            c.save.clone()
        }
        _ => Vec::new(),
    }
}

pub fn slot2_rumble(n: &mut Nds) -> isize {
    slot2::rumble(&mut n.slot2)
}

pub fn set_hd_scale(n: &mut Nds, scale: isize) {
    gpu::set_hd(n, scale);
}

pub fn hd_scale(n: &mut Nds) -> isize {
    n.gpu.hd
}

pub fn set_gpu_export(n: &mut Nds, on: bool) {
    gpu::set_gpu(n, on);
}

pub fn set_gpu_handback(n: &mut Nds, on: bool) {
    n.gpu.gpu_handback = on;
}

pub fn set_gpu_skip(n: &mut Nds, on: bool) {
    gpu3d::set_gpu_skip(&mut n.gpu3d, on);
}

pub fn set_button(n: &mut Nds, b: NdsButton, pressed: bool) {
    if pressed {
        n.input.held |= 1u32 << b.ord();
    } else {
        n.input.held &= !(1u32 << b.ord());
    }
    let k = n.input.keycnt9;
    input::check_keypad_irq(&mut n.input, k, &mut n.irq9);
    let k = n.input.keycnt7;
    input::check_keypad_irq(&mut n.input, k, &mut n.irq7);
}

pub fn set_lid(n: &mut Nds, closed: bool) {
    input::set_lid(&mut n.input, closed, &mut n.irq7);
}

pub fn push_mic(n: &mut Nds, samples: &[i16], rate: isize) {
    mic::push(&mut n.spi.mic, &mut n.sched, samples, rate);
}

pub fn set_battery_low(n: &mut Nds, low: bool) {
    n.spi.battery_low = low;
}

pub fn set_external_power(n: &mut Nds, on: bool) {
    n.spi.ext_power = on;
}

pub fn backlight(n: &mut Nds, top: bool) -> bool {
    spi::backlight(&mut n.spi, top)
}

pub fn set_touch(n: &mut Nds, x: isize, y: isize, down: bool) {
    n.input.touching = down;
    n.input.touch_x = x.clamp(0, 255);
    n.input.touch_y = y.clamp(0, 191);
}

/// PORT: headless glue, not in nds.nim: what the Nim runners write as
/// `n.rtc.set_fixed_clock(n.sched, calendar_seconds)` (io/rtc.nim): the RTC
/// runs from emulated time starting at `calendar_seconds`
/// (`crate::gba::rtc_calendar::to_calendar_seconds`), for reproducible runs.
pub fn set_fixed_clock(n: &mut Nds, calendar_seconds: i64) {
    rtc::set_fixed_clock(&mut n.rtc, &mut n.sched, calendar_seconds);
}

// --- A cheat device's view of memory (nds/cheats.nim) --------------------

pub fn cheat_read<const width: isize>(n: &mut Nds, a: u32) -> u32 {
    let a = a & !((width / 8 - 1) as u32);
    match a >> 24 {
        0x02 => {
            let i = (a & 0x3FFFFF) as isize;
            if width == 32 {
                rd32(&n.main_ram, i)
            } else if width == 16 {
                rd16(&n.main_ram, i)
            } else {
                n.main_ram[i as usize] as u32
            }
        }
        0x03 => bus7::read7::<width>(n, a),
        0x04 => {
            let w = match a & 0xFFFFFC {
                0x130 => (input::keyinput(&mut n.input) as u32) | ((n.input.keycnt9 as u32) << 16),
                0x134 => (input::extkeyin(&mut n.input) as u32) << 16,
                _ => 0u32,
            };
            if width == 32 {
                w
            } else if width == 16 {
                (w >> ((a & 2) * 8)) & 0xFFFF
            } else {
                (w >> ((a & 3) * 8)) & 0xFF
            }
        }
        _ => 0u32,
    }
}

pub fn cheat_write<const width: isize>(n: &mut Nds, a: u32, v: u32) {
    let a = a & !((width / 8 - 1) as u32);
    match a >> 24 {
        0x02 => {
            let i = (a & 0x3FFFFF) as isize;
            bus7::write7::<width>(n, a, v);
            if (n.tm.slot_of[(i >> 5) as usize] & 0xFF) != 0 {
                // the ARM9's copy of a line its data cache holds
                if width == 32 {
                    wr32(&mut n.main_ram, i, v);
                } else if width == 16 {
                    wr16(&mut n.main_ram, i, v);
                } else {
                    n.main_ram[i as usize] = v as u8;
                }
            }
        }
        0x03 => bus7::write7::<width>(n, a, v),
        _ => {}
    }
}

#[inline]
pub fn bgr555_to_rgba(c: u16) -> u32 {
    let r = (c & 0x1F) as u32;
    let g = ((c >> 5) & 0x1F) as u32;
    let b = ((c >> 10) & 0x1F) as u32;
    ((r << 3) | (r >> 2)) | (((g << 3) | (g >> 2)) << 8) | (((b << 3) | (b >> 2)) << 16) | 0xFF00_0000u32
}
