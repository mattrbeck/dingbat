//! Port of src/dingbat/nds/nds.nim (one namespace with nds.nim's includes).

use crate::nds::sched::{FRAME_CYCLES, HBLANK_CYCLES, LINE_CYCLES, LINES, VISIBLE_LINES};
use crate::nds::timing::NO_ADDR;
use crate::nds::*;
use crate::nds::{boot::*, bus7::*, bus9::*};
use core::cmp::{max, min};

// DTLB_SIZE, DT_DTCM, DT_MAIN, DT_UNC, DT_BUF, DTLB_LOG and the types
// (NdsBoot, the bus tags, DtlbEntry, Nds) are in types.rs.

pub const MAIN_RAM_SIZE: isize = 4 * 1024 * 1024;
pub const ARM9_CYCLES_PER_INSTR: isize = 1;
pub const ARM7_CYCLES_PER_INSTR: isize = 0;
pub const SLICE: isize = 64;
pub const NO_PAGE: u32 = 0xFFFF_FFFF;

impl Nds {
    pub fn note_unmapped(&mut self, who: &str, a: u32, write: bool) {
        self.unmapped_count += 1;
        self.idle_epoch9 += 1;
        self.idle_epoch7 += 1;
        if self.unmapped_log < 32 {
            self.unmapped_log += 1;
            eprintln!("nds {}: unmapped {}0x{:08X}", who, if write { "write " } else { "read " }, a);
        }
    }

    pub fn log_io(&mut self, who: &str, a: u32, v: u32, mask: u32, write: bool, pc: u32) {
        let line = format!(
            "{}{}{:08X} = {:08X}{} pc={:08X}",
            who,
            if write { " W " } else { " R " },
            a,
            v,
            if write && mask != 0xFFFF_FFFFu32 { format!(" mask {:08X}", mask) } else { String::new() },
            pc
        );
        if line == self.io_last {
            self.io_repeat += 1;
            return;
        }
        if self.io_repeat > 0 {
            eprintln!("  (x{})", self.io_repeat + 1);
        }
        self.io_last = line;
        self.io_repeat = 0;
        eprintln!("{}", self.io_last);
    }

    // PORT: dropped watch_write (its whole body is `when defined(ndsdebug)`).

    pub fn slot2_read<const width: isize>(&mut self, a: u32, is9: bool) -> u32 {
        let owner9 = (self.exmemcnt & 0x80) == 0;
        if owner9 != is9 {
            return 0;
        }
        if is9 {
            self.idle_epoch9 += 1;
        } else {
            self.idle_epoch7 += 1;
        }
        if is9 {
            self.arm9.attn = true;
        } else {
            self.arm7.attn = true;
        }
        let result: u32;
        if a >= 0x0A00_0000u32 {
            let b = self.slot2.ram_read8(a);
            result = if width == 32 {
                b * 0x0101_0101u32
            } else if width == 16 {
                b * 0x0101u32
            } else {
                b
            };
        } else {
            let rom_n = (if is9 { self.slot9_t.rom_n } else { self.slot7_t.rom_n }) as isize;
            result = if width == 32 {
                let lo = self.slot2.rom_read16(a & !3u32, rom_n);
                lo | (self.slot2.rom_read16((a & !3u32) + 2, rom_n) << 16)
            } else if width == 16 {
                self.slot2.rom_read16(a & !1u32, rom_n)
            } else {
                (self.slot2.rom_read16(a & !1u32, rom_n) >> ((a & 1) * 8)) & 0xFF
            };
        }
        // PORT: dropped when defined(ndsdebug) (iolog)
        result
    }

    pub fn slot2_write<const width: isize>(&mut self, a: u32, v: u32, is9: bool) {
        let owner9 = (self.exmemcnt & 0x80) == 0;
        // PORT: dropped when defined(ndsdebug) (iolog)
        if owner9 != is9 {
            return;
        }
        if is9 {
            self.arm9.attn = true;
        } else {
            self.arm7.attn = true;
        }
        if a >= 0x0A00_0000u32 {
            let b = if width == 8 { v as u8 } else { (v >> (8 * (a & ((width / 8 - 1) as u32)))) as u8 };
            self.slot2.ram_write8(a, b);
        } else {
            if width == 32 {
                self.slot2.rom_write(a & !3u32, v & 0xFFFF, 16);
                self.slot2.rom_write((a & !3u32) + 2, v >> 16, 16);
            } else {
                self.slot2.rom_write(a, v, width);
            }
        }
    }

    /// PORT: Nim passes `log`/`logged` as `var` aliases of `n.dtlb_log` +
    /// `n.dtlb_logged` or `n.dtlb_dlog` + `n.dtlb_dlogged`; here `dlog` picks.
    #[inline]
    pub fn dtlb_clear(&mut self, dlog: bool) {
        let logged = if dlog { self.dtlb_dlogged } else { self.dtlb_logged };
        for k in 0..min(logged, DTLB_LOG as isize) {
            let l = if dlog { self.dtlb_dlog[k as usize] } else { self.dtlb_log[k as usize] };
            let i = (l & 0x7FFF) as usize;
            if (l & 0x8000) != 0 {
                self.wtlb9[i].tag = NO_PAGE;
            } else {
                self.rtlb9[i].tag = NO_PAGE;
            }
        }
        if dlog {
            self.dtlb_dlogged = 0;
        } else {
            self.dtlb_logged = 0;
        }
    }

    pub fn dtlb_off(&mut self) {
        if self.dtlb_logged > DTLB_LOG as isize || self.dtlb_dlogged > DTLB_LOG as isize {
            for i in 0..DTLB_SIZE {
                self.rtlb9[i].tag = NO_PAGE;
                self.wtlb9[i].tag = NO_PAGE;
            }
            self.dtlb_logged = 0;
            self.dtlb_dlogged = 0;
        } else {
            self.dtlb_clear(false);
            self.dtlb_clear(true);
        }
    }

    pub fn dtlb_dc_switched(&mut self) {
        if self.dtlb_dlogged > DTLB_LOG as isize {
            self.dtlb_off();
        } else {
            self.dtlb_clear(true);
        }
    }

    pub fn fetch_paths_off(&mut self) {
        self.fline9 = NO_PAGE;
        self.fpage7 = NO_PAGE;
        self.dtlb_off();
    }

    #[inline]
    pub fn page_apart_now(&mut self, p: isize) {
        if (self.fline9 >> 19) == 2 && ((self.fline9 >> 7) & 0x3FF) as isize == p {
            self.fline9 = NO_PAGE;
        }
        if (self.fpage7 >> 12) == 2 && (self.fpage7 & 0x3FF) as isize == p {
            self.fpage7 = NO_PAGE;
        }
        let e = &mut self.rtlb9[(p & (DTLB_SIZE as isize - 1)) as usize];
        if (e.tag >> 12) == 2 && (e.tag & 0x3FF) as isize == p {
            e.tag = NO_PAGE;
        }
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

impl Nds {
    pub fn gx_dma(&mut self) {
        for i in 0..=3usize {
            let mut left = self.dma9.ch[i].cur_count;
            while left > 0
                && self.dma9.ch[i].enabled
                && self.dma9.timing(i as isize) == dtGxFifo
                && self.gpu3d.fifo_wants_dma()
            {
                let units = min(left, GX_DMA_BURST as u32);
                self.transfer_units::<Dma9Bus>(i as isize, units);
                left -= units;
            }
        }
    }

    pub fn gx_service(&mut self, appended: bool) {
        let mode = self.gpu3d.fifo_irq_mode();
        let want_dma = self.dma9.waiting(dtGxFifo);
        if mode == 0 && !want_dma {
            return;
        }
        if appended && sched::is_scheduled(&self.sched, evGxFifo) {
            return;
        }
        let now = self.sched.now;
        self.gpu3d.catch_up(&mut self.sched, now);
        self.gpu3d.update_irq(&mut self.irq9, &mut self.sched);
        if want_dma {
            self.gx_dma();
        }
        let mut at = i64::MAX;
        if want_dma || mode == 1 {
            at = self.gpu3d.wake_at(&mut self.sched, 128);
        }
        if mode == 2 {
            at = min(at, self.gpu3d.wake_at(&mut self.sched, 1));
        }
        if at == i64::MAX {
            sched::cancel(&mut self.sched, evGxFifo);
        } else {
            let t = max(at, self.sched.now + 1);
            sched::schedule(&mut self.sched, t, evGxFifo);
        }
    }

    /// Nim's `mmem_request(ctx: pointer)` callback (gpu.nim calls it as
    /// `nds::mmem_request(n)`).
    pub fn nds_mmem_request(&mut self) -> bool {
        for i in 0..=3usize {
            if self.mmem_armed[i] && self.dma9.ch[i].enabled && self.dma9.timing(i as isize) == dtMainMemDisplay {
                let units = self.dma9.ch[i].cur_count;
                self.transfer_units::<Dma9Bus>(i as isize, units);
                return true;
            }
        }
        false
    }
}

// ---------------------------------------------------------------------------
// Display timing events

impl DispStat {
    /// PORT: Nim's `n` parameter is unused and `s`/`c` are fields of it
    /// (stat9 + irq9 or stat7 + irq7); the machine is dropped so both can be
    /// borrowed.
    pub fn dispstat_irqs(&self, c: &mut IrqCtl, src: IrqSource) {
        match src {
            irqVBlank => {
                if self.vblank_irq {
                    c.raise_irq(src);
                }
            }
            irqHBlank => {
                if self.hblank_irq {
                    c.raise_irq(src);
                }
            }
            irqVCount => {
                if self.vcount_irq {
                    c.raise_irq(src);
                }
            }
            _ => {}
        }
    }
}

impl Nds {
    pub fn on_hblank(&mut self) {
        self.gpu.in_hblank = true;
        if self.gpu.vcount < VISIBLE_LINES {
            let y = self.gpu.vcount;
            self.render_line(y);
            self.trigger::<Dma9Bus>(dtHBlank);
        }
        self.gpu.stat9.dispstat_irqs(&mut self.irq9, irqHBlank);
        self.gpu.stat7.dispstat_irqs(&mut self.irq7, irqHBlank);
    }

    pub fn on_line_end(&mut self) {
        self.gpu.in_hblank = false;
        if self.vcount_write >= 0 {
            self.gpu.vcount = self.vcount_write;
            self.vcount_write = -1;
        } else {
            self.gpu.vcount += 1;
            if self.gpu.vcount == LINES {
                self.gpu.vcount = 0;
            }
        }
        self.line_start = self.sched.now;
        // the next line 192, for a write stalled behind a pending swap
        let to_vblank = (VISIBLE_LINES - self.gpu.vcount + LINES) % LINES;
        self.gpu3d.next_vblank =
            self.line_start + (if to_vblank == 0 { LINES } else { to_vblank }) as i64 * LINE_CYCLES as i64;
        self.start_line();
        if self.gpu.vcount == VISIBLE_LINES {
            self.gpu.in_vblank = true;
            self.gpu.frame_count += 1;
            self.frame_done = true;
            self.gpu.stat9.dispstat_irqs(&mut self.irq9, irqVBlank);
            self.gpu.stat7.dispstat_irqs(&mut self.irq7, irqVBlank);
            self.trigger::<Dma9Bus>(dtVBlank);
            self.trigger::<Arm7Bus>(dtVBlank);
            self.gpu3d.on_vblank(&mut self.irq9, &mut self.sched);
            self.gx_service(false); // the swap releases the FIFO
        } else if self.gpu.vcount == LINES - 1 {
            self.gpu.in_vblank = false;
        } else if self.gpu.vcount == 0 {
            self.trigger::<Dma9Bus>(dtDisplayStart);
            for i in 0..=3usize {
                self.mmem_armed[i] = self.dma9.ch[i].enabled && self.dma9.timing(i as isize) == dtMainMemDisplay;
            }
        }
        if self.gpu.vcount == self.gpu.stat9.vcount_setting as isize {
            self.gpu.stat9.dispstat_irqs(&mut self.irq9, irqVCount);
        }
        if self.gpu.vcount == self.gpu.stat7.vcount_setting as isize {
            self.gpu.stat7.dispstat_irqs(&mut self.irq7, irqVCount);
        }
        let t = self.line_start + HBLANK_CYCLES as i64;
        sched::schedule(&mut self.sched, t, evHBlank);
        let t = self.line_start + LINE_CYCLES as i64;
        sched::schedule(&mut self.sched, t, evLineEnd);
    }

    pub fn dispatch(&mut self, ev: NdsEvent) {
        self.ev_epoch += 1; // devices; memory changes bump idle_epoch (arm/cpu.nim)
        match ev {
            evHBlank => self.on_hblank(),
            evLineEnd => self.on_line_end(),
            evTimer9_0 | evTimer9_1 | evTimer9_2 | evTimer9_3 => {
                self.timers9.on_event(&mut self.sched, &mut self.irq9, ev)
            }
            evTimer7_0 | evTimer7_1 | evTimer7_2 | evTimer7_3 => {
                self.timers7.on_event(&mut self.sched, &mut self.irq7, ev)
            }
            evCartDone => {
                self.cart.word_ready();
                if self.cart.owner_arm7 {
                    self.trigger::<Arm7Bus>(dtCart);
                } else {
                    self.trigger::<Dma9Bus>(dtCart);
                }
            }
            evSpuSample => {
                self.tick();
                self.spu.next_tick += spu::SPU_TICK_CYCLES as i64;
                let t = self.spu.next_tick;
                sched::schedule(&mut self.sched, t, evSpuSample);
            }
            evGxFifo => self.gx_service(false),
            evWifi => self.wifi.on_event(&mut self.sched, &mut self.irq7),
            evSpi => self.spi.transfer_end(&mut self.sched, &mut self.irq7),
            evRtc => self.rtc.on_event(&mut self.sched, &mut self.irq7),
        }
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
    n.spi.set_sched();
    n.cart = cart::new_cart(rom);
    n.cart.set_key1_table(cartcrypt::key1_table_from_bios7(&bios7));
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
    n.cp15.reset();
    n.tm.init_timing();
    n.tm.update_regions(&n.cp15);
    n.pu_ok = [NO_PAGE, NO_PAGE, NO_PAGE];
    n.last_fetch9 = NO_ADDR;
    n.last_data9 = NO_ADDR;
    n.last_pc9 = NO_ADDR;
    n.dtlb_logged = DTLB_LOG as isize + 1; // every entry (tags start at 0, a page)
    n.dtlb_dlogged = 0;
    n.fetch_paths_off();
    n.last_fetch7 = NO_ADDR;
    n.last_data7 = NO_ADDR;
    n.ovl9 = -1;
    n.ovlx9 = -1; // no opcode (bus9.nim overlap9)
    if boot == nbFirmware && !force_hle && can_firmware_boot(&bios9, &bios7, &firmware) {
        n.firmware_boot();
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
    let dir =
        if bios_dir.len() > 0 { bios_dir.to_string() } else { std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default() };
    let join = |f: &str| std::path::Path::new(&dir).join(f).to_string_lossy().into_owned();
    let read = |p: &str| read_file_bytes(p).unwrap_or_else(|e| panic!("{}: {}", p, e));
    let rom = read(rom_path);
    let bios9 = read(&join("bios9.bin"));
    let bios7 = read(&join("bios7.bin"));
    let firmware = read(&join("firmware.bin"));
    new_nds(rom, bios9, bios7, firmware, std::env::var("DINGBAT_NDS_HLE").unwrap_or_default() == "1", boot)
}

// ---------------------------------------------------------------------------
// Sleep (GBATEK "DS Power Control", HALTCNT; "BIOS Halt Functions", Stop/Sleep)

pub const SLEEP_WAKE: u32 = (1u32 << (irqSerial as u32))
    | (1u32 << (irqKeypad as u32))
    | (1u32 << (irqGbaSlot as u32))
    | (1u32 << (irqLid as u32));

impl Nds {
    #[inline]
    pub fn wake_pending(&mut self) -> bool {
        (self.irq7.ie & self.irq7.iff & SLEEP_WAKE) != 0
    }

    #[inline]
    pub fn asleep(&mut self) -> bool {
        self.sleeping || self.spi.power_off
    }

    #[inline]
    pub fn powered_off(&mut self) -> bool {
        self.spi.power_off
    }

    pub fn show_power_off(&mut self) {
        for i in 0..256 * 192 {
            self.gpu.top[i] = 0;
            self.gpu.bottom[i] = 0;
        }
    }

    pub fn wake_from_sleep(&mut self) {
        if self.sleeping && self.wake_pending() {
            self.sleeping = false;
        }
    }

    pub fn sleep_for(&mut self, cycles: i64) {
        if self.spi.power_off {
            return;
        }
        self.wake_from_sleep();
        if !self.sleeping {
            return;
        }
        // PORT: Nim passes the closure `proc(): bool = n.wake_pending()`.
        self.sleep_advance(cycles, Nds::wake_pending);
        self.wake_from_sleep();
    }

    #[inline(never)]
    pub fn slice_cut(&mut self) -> i64 {
        let wakes =
            if self.long_h9 { <Arm9Bus as ArmBus>::irq_wake(self) } else { <Arm7Bus as ArmBus>::irq_wake(self) };
        if wakes || sched::next_at(&self.sched) != self.long_next || self.asleep() {
            let c = max(self.sched.now, self.slice_from);
            self.cut_at = min(self.cut_at, self.slice_from + SLICE as i64 * ((c - self.slice_from) / SLICE as i64 + 1));
        }
        self.cut_at
    }

    // Nim `slice_cut*(b: Arm9Bus)` / `slice_cut*(b: Arm7Bus)` are the ArmBus
    // mixins (bus9.rs / bus7.rs `impl ArmBus`): `if n.long_slice {
    // nds::slice_cut(n) } else { i64::MAX }`.

    pub fn run_long(&mut self, slice_end: i64, h9: bool) {
        let start = self.sched.now;
        self.long_slice = true;
        self.long_h9 = h9;
        self.slice_from = start;
        self.long_next = sched::next_at(&self.sched);
        self.cut_at = i64::MAX;
        let mut e = slice_end;
        if h9 {
            if self.arm7.cycles < slice_end {
                self.run::<Arm7Bus>(slice_end);
            }
            let _ = self.slice_cut(); // the last access (its `attn` is not looked at
            self.long_slice = false; // when it took the clock past the end)
            e = min(e, self.cut_at);
            self.arm9.cycles = max(self.arm9.cycles, e); // halted to the end of the last step
        } else {
            if self.arm9.cycles < slice_end {
                self.run::<Arm9Bus>(slice_end);
            }
            let _ = self.slice_cut();
            self.long_slice = false;
            if self.cut_at != i64::MAX {
                // the ARM7 sat out the steps before the one it was cut in, then gets it
                e = min(e, self.cut_at);
                self.arm7.cycles = max(self.arm7.cycles, self.cut_at - SLICE as i64);
                self.sched.now = self.cut_at - SLICE as i64;
                if self.arm7.cycles < e {
                    self.run::<Arm7Bus>(e);
                }
            } else {
                self.arm7.cycles = max(self.arm7.cycles, slice_end);
            }
        }
        self.sched.now = e;
    }
}

#[inline]
pub fn quiet(n: &mut Nds) -> bool {
    #[inline(always)]
    fn spins<B: ArmBus>(n: &mut Nds) -> bool {
        n.idle_now::<B>() && !(B::irq_line(n) && (B::cpu(n).cpsr & cpu::FLAG_I) == 0)
    }
    (spins::<Arm9Bus>(n) || (n.arm9.halted && !<Arm9Bus as ArmBus>::irq_wake(n)))
        && (spins::<Arm7Bus>(n) || (n.arm7.halted && !<Arm7Bus as ArmBus>::irq_wake(n)))
}

impl Nds {
    pub fn run_until(&mut self, target: i64) {
        let mut ev: NdsEvent = evHBlank;
        let mut at: i64 = 0;
        self.ev_epoch += 1; // the frontend may have changed keys, touch, ...
        if self.asleep() {
            let c = max(0i64, target - self.sched.now);
            self.sleep_for(c);
            if self.spi.power_off {
                self.show_power_off();
            }
            return;
        }
        while self.sched.now < target {
            if self.asleep() {
                // the ARM7 went to sleep (or off) in the last slice
                if self.spi.power_off {
                    self.show_power_off();
                }
                return;
            }
            let mut slice_end = min(target, sched::next_at(&self.sched));
            let both_halted = self.arm9.halted && self.arm7.halted;
            if !both_halted && !quiet(self) {
                let h9 = self.arm9.halted && !<Arm9Bus as ArmBus>::irq_wake(self);
                let h7 = self.arm7.halted && !<Arm7Bus as ArmBus>::irq_wake(self);
                if (h9 || h7)
                    && self.long_on
                    && slice_end - self.sched.now > SLICE as i64
                    && self.arm9.trace == 0
                    && self.arm7.trace == 0
                {
                    self.run_long(slice_end, h9);
                    while sched::pop_due(&mut self.sched, &mut ev, &mut at) {
                        self.dispatch(ev);
                    }
                    continue;
                }
                slice_end = min(slice_end, self.sched.now + SLICE as i64);
            }
            let start = self.sched.now;
            if self.arm9.cycles < slice_end {
                self.run::<Arm9Bus>(slice_end);
            }
            self.sched.now = start;
            if self.arm7.cycles < slice_end {
                self.run::<Arm7Bus>(slice_end);
            }
            self.sched.now = slice_end;
            while sched::pop_due(&mut self.sched, &mut ev, &mut at) {
                self.dispatch(ev);
            }
        }
    }

    pub fn run_frame(&mut self) {
        self.frame_done = false;
        if self.asleep() {
            // a frame's worth of sleep; the screens show what they last showed
            self.sleep_for(FRAME_CYCLES as i64);
            if self.spi.power_off {
                self.show_power_off();
            }
            if self.asleep() {
                return;
            }
        }
        let limit = self.sched.now + 2 * FRAME_CYCLES as i64;
        while !self.frame_done && self.sched.now < limit {
            let t = min(limit, self.sched.now + LINE_CYCLES as i64);
            self.run_until(t);
            if self.asleep() {
                if self.spi.power_off {
                    self.show_power_off();
                }
                break;
            }
        }
        self.slot2.end_frame();
    }

    pub fn insert_slot2(&mut self, kind: Slot2Kind, rom: Vec<u8>, save: Vec<u8>) {
        match kind {
            s2Empty => self.slot2.eject(),
            s2GbaCart => self.slot2.insert_gba(rom, save),
            s2RumblePak => self.slot2.insert_rumble_pak(),
            s2ExpansionPak => self.slot2.insert_expansion_pak(),
        }
        if self.arm9.instr_count == 0 {
            let info = self.slot2.gba_header_info();
            for i in 0..12usize {
                self.main_ram[0x3FFC30 + i] = info[i];
            }
        }
    }

    /// PORT: Nim reaches the cart through `n.slot2.gba_cart` (a nilable
    /// pointer); here a match on `dev`, which is what gba_cart does.
    pub fn slot2_save(&mut self) -> Vec<u8> {
        match &mut self.slot2.dev {
            SlotGbaCart(c) => {
                c.dirty = false;
                c.save.clone()
            }
            _ => Vec::new(),
        }
    }

    pub fn slot2_rumble(&mut self) -> isize {
        self.slot2.rumble()
    }

    pub fn set_hd_scale(&mut self, scale: isize) {
        self.set_hd(scale);
    }

    pub fn hd_scale(&mut self) -> isize {
        self.gpu.hd
    }

    pub fn set_gpu_export(&mut self, on: bool) {
        self.set_gpu(on);
    }

    pub fn set_gpu_handback(&mut self, on: bool) {
        self.gpu.gpu_handback = on;
    }

    pub fn set_gpu_skip(&mut self, on: bool) {
        self.gpu3d.set_gpu_skip(on);
    }

    pub fn set_button(&mut self, b: NdsButton, pressed: bool) {
        if pressed {
            self.input.held |= 1u32 << b.ord();
        } else {
            self.input.held &= !(1u32 << b.ord());
        }
        let k = self.input.keycnt9;
        self.input.check_keypad_irq(k, &mut self.irq9);
        let k = self.input.keycnt7;
        self.input.check_keypad_irq(k, &mut self.irq7);
    }

    pub fn set_lid(&mut self, closed: bool) {
        self.input.set_lid(closed, &mut self.irq7);
    }

    pub fn push_mic(&mut self, samples: &[i16], rate: isize) {
        self.spi.mic.push(&mut self.sched, samples, rate);
    }

    pub fn set_battery_low(&mut self, low: bool) {
        self.spi.battery_low = low;
    }

    pub fn set_external_power(&mut self, on: bool) {
        self.spi.ext_power = on;
    }

    pub fn backlight(&mut self, top: bool) -> bool {
        self.spi.backlight(top)
    }

    pub fn set_touch(&mut self, x: isize, y: isize, down: bool) {
        self.input.touching = down;
        self.input.touch_x = x.clamp(0, 255);
        self.input.touch_y = y.clamp(0, 191);
    }

    /// PORT: headless glue, not in nds.nim: what the Nim runners write as
    /// `n.rtc.set_fixed_clock(n.sched, calendar_seconds)` (io/rtc.nim): the RTC
    /// runs from emulated time starting at `calendar_seconds`
    /// (`crate::gba::rtc_calendar::to_calendar_seconds`), for reproducible runs.
    pub fn set_fixed_clock(&mut self, calendar_seconds: i64) {
        self.rtc.set_fixed_clock(&mut self.sched, calendar_seconds);
    }

    // --- A cheat device's view of memory (nds/cheats.nim) --------------------

    pub fn cheat_read<const width: isize>(&mut self, a: u32) -> u32 {
        let a = a & !((width / 8 - 1) as u32);
        match a >> 24 {
            0x02 => {
                let i = (a & 0x3FFFFF) as isize;
                if width == 32 {
                    rd32(&self.main_ram, i)
                } else if width == 16 {
                    rd16(&self.main_ram, i)
                } else {
                    self.main_ram[i as usize] as u32
                }
            }
            0x03 => self.read7::<width>(a),
            0x04 => {
                let w = match a & 0xFFFFFC {
                    0x130 => (self.input.keyinput() as u32) | ((self.input.keycnt9 as u32) << 16),
                    0x134 => (self.input.extkeyin() as u32) << 16,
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

    pub fn cheat_write<const width: isize>(&mut self, a: u32, v: u32) {
        let a = a & !((width / 8 - 1) as u32);
        match a >> 24 {
            0x02 => {
                let i = (a & 0x3FFFFF) as isize;
                self.write7::<width>(a, v);
                if (self.tm.slot_of[(i >> 5) as usize] & 0xFF) != 0 {
                    // the ARM9's copy of a line its data cache holds
                    if width == 32 {
                        wr32(&mut self.main_ram, i, v);
                    } else if width == 16 {
                        wr16(&mut self.main_ram, i, v);
                    } else {
                        self.main_ram[i as usize] = v as u8;
                    }
                }
            }
            0x03 => self.write7::<width>(a, v),
            _ => {}
        }
    }
}

#[inline]
pub fn bgr555_to_rgba(c: u16) -> u32 {
    let r = (c & 0x1F) as u32;
    let g = ((c >> 5) & 0x1F) as u32;
    let b = ((c >> 10) & 0x1F) as u32;
    ((r << 3) | (r >> 2)) | (((g << 3) | (g >> 2)) << 8) | (((b << 3) | (b >> 2)) << 16) | 0xFF00_0000u32
}
