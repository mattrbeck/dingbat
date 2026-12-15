//! Port of src/dingbat/nds/nds.nim (one namespace with nds.nim's includes).

use crate::nds::sched::{FRAME_CYCLES, HBLANK_CYCLES, LINE_CYCLES, LINES, VISIBLE_LINES};
use crate::nds::timing::NO_ADDR;
use crate::nds::*;
use core::cmp::{max, min};

// DTLB_SIZE, DT_DTCM, DT_MAIN, DT_UNC, DT_BUF, DTLB_LOG and the types
// (NdsBoot, the bus tags, DtlbEntry, Nds) are in types.rs.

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
            echo!("nds {}: unmapped {}0x{:08X}", who, if write { "write " } else { "read " }, a);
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
            echo!("  (x{})", self.io_repeat + 1);
        }
        self.io_last = line;
        self.io_repeat = 0;
        echo!("{}", self.io_last);
    }

    /// The CPU EXMEMCNT.7 gives the slot to reads the device or open bus, the
    /// other reads zeros (GBATEK "GBA Slot"). The ROM region is a 16-bit bus (a
    /// word is two halfword accesses); the SRAM region an 8-bit one, whose byte a
    /// 16/32-bit load reads repeated (as on the GBA: Assumed for the DS).
    pub fn slot2_read<const WIDTH: isize>(&mut self, a: u32, is9: bool) -> u32 {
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
        if a >= 0x0A00_0000u32 {
            let b = self.slot2.ram_read8(a);
            if WIDTH == 32 {
                b * 0x0101_0101u32
            } else if WIDTH == 16 {
                b * 0x0101u32
            } else {
                b
            }
        } else {
            let rom_n = if is9 { self.slot9_t.rom_n } else { self.slot7_t.rom_n };
            if WIDTH == 32 {
                let lo = self.slot2.rom_read16(a & !3u32, rom_n);
                lo | (self.slot2.rom_read16((a & !3u32) + 2, rom_n) << 16)
            } else if WIDTH == 16 {
                self.slot2.rom_read16(a & !1u32, rom_n)
            } else {
                (self.slot2.rom_read16(a & !1u32, rom_n) >> ((a & 1) * 8)) & 0xFF
            }
        }
    }

    /// Stores from the CPU that does not own the slot go nowhere (Assumed: its
    /// reads see zeros, GBATEK). A store to the 8-bit SRAM bus keeps the byte
    /// its address selects (GBA rule, Assumed for the DS).
    pub fn slot2_write<const WIDTH: isize>(&mut self, a: u32, v: u32, is9: bool) {
        let owner9 = (self.exmemcnt & 0x80) == 0;
        if owner9 != is9 {
            return;
        }
        if is9 {
            self.arm9.attn = true;
        } else {
            self.arm7.attn = true;
        }
        if a >= 0x0A00_0000u32 {
            let b = if WIDTH == 8 { v as u8 } else { (v >> (8 * (a & ((WIDTH / 8 - 1) as u32)))) as u8 };
            self.slot2.ram_write8(a, b);
        } else {
            if WIDTH == 32 {
                self.slot2.rom_write(a & !3u32, v & 0xFFFF, 16);
                self.slot2.rom_write((a & !3u32) + 2, v >> 16, 16);
            } else {
                self.slot2.rom_write(a, v, WIDTH as u32);
            }
        }
    }

    /// Nim passes `log`/`logged` as `var` aliases of `n.dtlb_log` +
    /// `n.dtlb_logged` or `n.dtlb_dlog` + `n.dtlb_dlogged`; here `dlog` picks.
    #[inline]
    pub fn dtlb_clear(&mut self, dlog: bool) {
        let logged = if dlog { self.dtlb_dlogged } else { self.dtlb_logged };
        for k in 0..min(logged, DTLB_LOG) {
            let l = if dlog { self.dtlb_dlog[k] } else { self.dtlb_log[k] };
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
        if self.dtlb_logged > DTLB_LOG || self.dtlb_dlogged > DTLB_LOG {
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

    /// Only the entries the data cache's enable decides go; DTCM and pages no
    /// region caches stay (a BIOS that toggles the PU in a loop keeps them: "The
    /// Strongest Demo").
    pub fn dtlb_dc_switched(&mut self) {
        if self.dtlb_dlogged > DTLB_LOG {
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
    pub fn page_apart_now(&mut self, p: usize) {
        if (self.fline9 >> 19) == 2 && ((self.fline9 >> 7) & 0x3FF) as usize == p {
            self.fline9 = NO_PAGE;
        }
        if (self.fpage7 >> 12) == 2 && (self.fpage7 & 0x3FF) as usize == p {
            self.fpage7 = NO_PAGE;
        }
        let e = &mut self.rtlb9[p & (DTLB_SIZE - 1)];
        if (e.tag >> 12) == 2 && (e.tag & 0x3FF) as usize == p {
            e.tag = NO_PAGE;
        }
    }
}

#[inline(always)]
pub fn rd16(s: &[u8], i: usize) -> u32 {
    (s[i] as u32) | ((s[i + 1] as u32) << 8)
}
#[inline(always)]
pub fn rd32(s: &[u8], i: usize) -> u32 {
    (s[i] as u32) | ((s[i + 1] as u32) << 8) | ((s[i + 2] as u32) << 16) | ((s[i + 3] as u32) << 24)
}
#[inline(always)]
pub fn wr16(s: &mut [u8], i: usize, v: u32) {
    s[i] = v as u8;
    s[i + 1] = (v >> 8) as u8;
}
#[inline(always)]
pub fn wr32(s: &mut [u8], i: usize, v: u32) {
    s[i] = v as u8;
    s[i + 1] = (v >> 8) as u8;
    s[i + 2] = (v >> 16) as u8;
    s[i + 3] = (v >> 24) as u8;
}

// include bus9, bus7, boot: bus9.rs, bus7.rs, boot.rs

// ---------------------------------------------------------------------------
// Burst-mode DMA

pub const GX_DMA_BURST: isize = 112; // words per geometry-FIFO request (GBATEK)

impl Nds {
    pub fn gx_dma(&mut self) {
        for i in 0..4usize {
            let mut left = self.dma9.ch[i].cur_count;
            while left > 0
                && self.dma9.ch[i].enabled
                && self.dma9.timing(i) == DmaTiming::GxFifo
                && self.gpu3d.fifo_wants_dma()
            {
                let units = min(left, GX_DMA_BURST as u32);
                self.transfer_units::<Dma9Bus>(i, units);
                left -= units;
            }
        }
    }

    /// `appended`: only writes happened since the last booking, which can only
    /// push the FIFO's crossing later, so a booked wake-up stands.
    pub fn gx_service(&mut self, appended: bool) {
        let mode = self.gpu3d.fifo_irq_mode();
        let want_dma = self.dma9.waiting(DmaTiming::GxFifo);
        if mode == 0 && !want_dma {
            return;
        }
        if appended && self.sched.is_scheduled(evGxFifo) {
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
            self.sched.cancel(evGxFifo);
        } else {
            let t = max(at, self.sched.now + 1);
            self.sched.schedule(t, evGxFifo);
        }
    }

    /// ARM9 DMA mode 4: the main-memory display FIFO has room for 4 words; the
    /// first channel armed for this frame moves one block (its count: GBATEK
    /// sets it to 4, larger blocks overflow the FIFO and the rest is dropped). A
    /// channel enabled mid-frame waits for the next frame ("Transfer starts at
    /// next frame", GBATEK).
    pub fn nds_mmem_request(&mut self) -> bool {
        for i in 0..4usize {
            if self.mmem_armed[i] && self.dma9.ch[i].enabled && self.dma9.timing(i) == DmaTiming::MainMemDisplay {
                let units = self.dma9.ch[i].cur_count;
                self.transfer_units::<Dma9Bus>(i, units);
                return true;
            }
        }
        false
    }
}

// ---------------------------------------------------------------------------
// Display timing events

impl DispStat {
    /// Raises `src` (V-blank, H-blank or V-count) on `c` if this DISPSTAT
    /// enables it.
    pub fn dispstat_irqs(&self, c: &mut IrqCtl, src: IrqSource) {
        match src {
            IrqSource::VBlank => {
                if self.vblank_irq {
                    c.raise_irq(src);
                }
            }
            IrqSource::HBlank => {
                if self.hblank_irq {
                    c.raise_irq(src);
                }
            }
            IrqSource::VCount if self.vcount_irq => {
                c.raise_irq(src);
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
            self.trigger::<Dma9Bus>(DmaTiming::HBlank);
        }
        self.gpu.stat9.dispstat_irqs(&mut self.irq9, IrqSource::HBlank);
        self.gpu.stat7.dispstat_irqs(&mut self.irq7, IrqSource::HBlank);
    }

    pub fn on_line_end(&mut self) {
        self.gpu.in_hblank = false;
        if self.vcount_write >= 0 {
            self.gpu.vcount = self.vcount_write as usize;
            self.vcount_write = -1;
        } else {
            self.gpu.vcount += 1;
            if self.gpu.vcount == LINES {
                self.gpu.vcount = 0;
            }
        }
        self.line_start = self.sched.now;
        // the next line 192, for a write stalled behind a pending swap
        let to_vblank = (VISIBLE_LINES + LINES - self.gpu.vcount) % LINES;
        self.gpu3d.next_vblank =
            self.line_start + (if to_vblank == 0 { LINES } else { to_vblank }) as i64 * LINE_CYCLES;
        self.start_line();
        if self.gpu.vcount == VISIBLE_LINES {
            self.gpu.in_vblank = true;
            self.gpu.frame_count += 1;
            self.frame_done = true;
            self.gpu.stat9.dispstat_irqs(&mut self.irq9, IrqSource::VBlank);
            self.gpu.stat7.dispstat_irqs(&mut self.irq7, IrqSource::VBlank);
            self.trigger::<Dma9Bus>(DmaTiming::VBlank);
            self.trigger::<Arm7Bus>(DmaTiming::VBlank);
            self.gpu3d.on_vblank(&mut self.irq9, &mut self.sched);
            self.gx_service(false); // the swap releases the FIFO
        } else if self.gpu.vcount == LINES - 1 {
            self.gpu.in_vblank = false;
        } else if self.gpu.vcount == 0 {
            self.trigger::<Dma9Bus>(DmaTiming::DisplayStart);
            for i in 0..4usize {
                self.mmem_armed[i] = self.dma9.ch[i].enabled && self.dma9.timing(i) == DmaTiming::MainMemDisplay;
            }
        }
        if self.gpu.vcount == self.gpu.stat9.vcount_setting as usize {
            self.gpu.stat9.dispstat_irqs(&mut self.irq9, IrqSource::VCount);
        }
        if self.gpu.vcount == self.gpu.stat7.vcount_setting as usize {
            self.gpu.stat7.dispstat_irqs(&mut self.irq7, IrqSource::VCount);
        }
        let t = self.line_start + HBLANK_CYCLES;
        self.sched.schedule(t, evHBlank);
        let t = self.line_start + LINE_CYCLES;
        self.sched.schedule(t, evLineEnd);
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
                    self.trigger::<Arm7Bus>(DmaTiming::Cart);
                } else {
                    self.trigger::<Dma9Bus>(DmaTiming::Cart);
                }
            }
            evSpuSample => {
                self.tick();
                self.spu.next_tick += spu::SPU_TICK_CYCLES;
                let t = self.spu.next_tick;
                self.sched.schedule(t, evSpuSample);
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

/// Nim's readFile raises on a read error; here the error is returned.
pub fn read_file_bytes(path: &str) -> std::io::Result<Vec<u8>> {
    if path.is_empty() || !std::path::Path::new(path).is_file() {
        return Ok(Vec::new());
    }
    std::fs::read(path)
}

pub fn can_firmware_boot(bios9: &[u8], bios7: &[u8], firmware: &[u8]) -> bool {
    bios9.len() as isize >= hle_bios::BIOS9_SIZE
        && bios7.len() as isize >= hle_bios::BIOS7_SIZE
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
    let mut n: Box<Nds> = Box::default();
    n.sched = NdsScheduler::new();
    n.vcount_write = -1;
    n.shared_wram = vec![0u8; 32 * 1024];
    n.arm7_wram = vec![0u8; 64 * 1024];
    n.hle_bios9 = force_hle || (bios9.len() as isize) < hle_bios::BIOS9_SIZE;
    n.hle_bios7 = force_hle || (bios7.len() as isize) < hle_bios::BIOS7_SIZE;
    n.bios9 = if n.hle_bios9 { hle_bios::hle_bios9_image() } else { bios9.clone() };
    n.bios7 = if n.hle_bios7 { hle_bios::hle_bios7_image() } else { bios7.clone() };
    n.irq9 = IrqCtl::default();
    n.irq7 = IrqCtl::default();
    n.input = Input::default();
    n.gpu = gpu::new_gpu();
    n.gpu3d = gpu3d::new_gpu3d();
    n.gpu3d.next_vblank = VISIBLE_LINES as i64 * LINE_CYCLES;
    n.timers9 = Timers { first_event: evTimer9_0, ..Default::default() };
    n.timers7 = Timers { first_event: evTimer7_0, ..Default::default() };
    n.dma9 = dma::new_dma(true);
    n.dma7 = dma::new_dma(false);
    n.ipc = ipc::new_ipc();
    n.divsqrt = divsqrt::new_divsqrt();
    n.spi = Spi::new(if !firmware.is_empty() { firmware.clone() } else { boot::synth_firmware() });
    n.spi.set_sched();
    n.cart = Cart::new(rom);
    n.cart.set_key1_table(cartcrypt::key1_table_from_bios7(&bios7));
    n.spu = spu::new_spu();
    n.rtc = Rtc::new();
    n.wifi = Wifi::new();
    n.slot2 = Slot2::default();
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
    n.dtlb_logged = DTLB_LOG + 1; // every entry (tags start at 0, a page)
    n.dtlb_dlogged = 0;
    n.fetch_paths_off();
    n.last_fetch7 = NO_ADDR;
    n.last_data7 = NO_ADDR;
    n.ovl9 = -1;
    n.ovlx9 = -1; // no opcode (bus9.nim overlap9)
    if boot == NdsBoot::Firmware && !force_hle && can_firmware_boot(&bios9, &bios7, &firmware) {
        n.firmware_boot();
    } else {
        if boot == NdsBoot::Firmware {
            echo!(
                "nds: firmware boot needs bios9.bin, bios7.bin and firmware.bin dumps (and no forced HLE); direct boot instead"
            );
        }
        n.direct_boot();
    }
    n.sched.schedule(HBLANK_CYCLES, evHBlank);
    n.sched.schedule(LINE_CYCLES, evLineEnd);
    let t = n.spu.next_tick;
    n.sched.schedule(t, evSpuSample);
    n
}

/// Nim raises IOError from readFile to the caller; here an
/// unreadable file (one that exists but cannot be read) panics.
pub fn load_nds(rom_path: &str, bios_dir: &str, boot: NdsBoot) -> Box<Nds> {
    let dir =
        if !bios_dir.is_empty() { bios_dir.to_string() } else { std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default() };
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

// What ends sleep, as far as IE allows: the GBA's Stop list (keypad, game pak,
// general-purpose SIO, which carries the RTC) plus the hinge.

pub const SLEEP_WAKE: u32 = (1u32 << (IrqSource::Serial as u32))
    | (1u32 << (IrqSource::Keypad as u32))
    | (1u32 << (IrqSource::GbaSlot as u32))
    | (1u32 << (IrqSource::Lid as u32));

impl Nds {
    #[inline]
    pub fn wake_pending(&mut self) -> bool {
        (self.irq7.ie & self.irq7.iff & SLEEP_WAKE) != 0
    }

    #[inline]
    pub fn asleep(&self) -> bool {
        self.sleeping || self.spi.power_off
    }

    /// The power manager's register 0 bit 6 was written ("DS System Power: Shut
    /// Down", GBATEK "DS Power Management Device"): off for good (only a new
    /// machine turns it on again).
    #[inline]
    pub fn powered_off(&self) -> bool {
        self.spi.power_off
    }

    /// Powered off, the LCDs are unpowered: both screens black (reference runs,
    /// docs/dev/oracles.md). Cheap enough to repeat on every call while off,
    /// which also covers a state loaded off.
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

    /// Asleep, both CPUs, video, sound, timers and DMA stand still (Assumed for
    /// the ARM9 and video: GBATEK says "most of the hardware ... paused"), so the
    /// master clock does not move; the RTC's crystal runs on and an alarm can
    /// end the sleep. Powered off, nothing ends it.
    pub fn sleep_for(&mut self, cycles: i64) {
        if self.spi.power_off {
            return;
        }
        self.wake_from_sleep();
        if !self.sleeping {
            return;
        }
        self.sleep_advance(cycles, Nds::wake_pending);
        self.wake_from_sleep();
    }

    #[inline(never)]
    pub fn slice_cut(&mut self) -> i64 {
        let wakes =
            if self.long_h9 { <Arm9Bus as ArmBus>::irq_wake(self) } else { <Arm7Bus as ArmBus>::irq_wake(self) };
        if wakes || self.sched.next_at() != self.long_next || self.asleep() {
            let c = max(self.sched.now, self.slice_from);
            self.cut_at = min(self.cut_at, self.slice_from + SLICE as i64 * ((c - self.slice_from) / SLICE as i64 + 1));
        }
        self.cut_at
    }

    // Nim `slice_cut*(b: Arm9Bus)` / `slice_cut*(b: Arm7Bus)` are the ArmBus
    // mixins (bus9.rs / bus7.rs `impl ArmBus`): `if n.long_slice {
    // nds::slice_cut(n) } else { i64::MAX }`.

    /// One CPU halted with no interrupt to wake it: the other runs straight to
    /// `slice_end` unless `slice_cut` stops it where its SLICE step would end;
    /// the result is the step loop's (docs/nds/perf.md "Long slices").
    pub fn run_long(&mut self, slice_end: i64, h9: bool) {
        let start = self.sched.now;
        self.long_slice = true;
        self.long_h9 = h9;
        self.slice_from = start;
        self.long_next = self.sched.next_at();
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

impl Nds {
    /// Whether both CPUs are halted or spinning in an idle loop with no IRQ
    /// to take: neither can change anything the other or the devices see before
    /// the next event, so SLICE steps until then would give the same result as
    /// running each straight to it. (An event that leaves the loop proven may
    /// raise an IRQ; its handler then runs, which is work.)
    #[inline]
    fn quiet(&mut self) -> bool {
        #[inline(always)]
        fn spins<B: ArmBus>(n: &mut Nds) -> bool {
            n.idle_now::<B>() && !(B::irq_line(n) && (B::cpu(n).cpsr & cpu::FLAG_I) == 0)
        }
        (spins::<Arm9Bus>(self) || (self.arm9.halted && !<Arm9Bus as ArmBus>::irq_wake(self)))
            && (spins::<Arm7Bus>(self) || (self.arm7.halted && !<Arm7Bus as ArmBus>::irq_wake(self)))
    }

    pub fn run_until(&mut self, target: i64) {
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
            let mut slice_end = min(target, self.sched.next_at());
            let both_halted = self.arm9.halted && self.arm7.halted;
            if !both_halted && !self.quiet() {
                let h9 = self.arm9.halted && !<Arm9Bus as ArmBus>::irq_wake(self);
                let h7 = self.arm7.halted && !<Arm7Bus as ArmBus>::irq_wake(self);
                if (h9 || h7)
                    && self.long_on
                    && slice_end - self.sched.now > SLICE as i64
                    && self.arm9.trace == 0
                    && self.arm7.trace == 0
                {
                    self.run_long(slice_end, h9);
                    while let Some((ev, _)) = self.sched.take_due() {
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
            while let Some((ev, _)) = self.sched.take_due() {
                self.dispatch(ev);
            }
        }
    }

    pub fn run_frame(&mut self) {
        self.frame_done = false;
        if self.asleep() {
            // a frame's worth of sleep; the screens show what they last showed
            self.sleep_for(FRAME_CYCLES);
            if self.spi.power_off {
                self.show_power_off();
            }
            if self.asleep() {
                return;
            }
        }
        let limit = self.sched.now + 2 * FRAME_CYCLES;
        while !self.frame_done && self.sched.now < limit {
            let t = min(limit, self.sched.now + LINE_CYCLES);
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
            Slot2Kind::Empty => self.slot2.eject(),
            Slot2Kind::GbaCart => self.slot2.insert_gba(rom, save),
            Slot2Kind::RumblePak => self.slot2.insert_rumble_pak(),
            Slot2Kind::ExpansionPak => self.slot2.insert_expansion_pak(),
        }
        if self.arm9.instr_count == 0 {
            let info = self.slot2.gba_header_info();
            self.main_ram[0x3FFC30..0x3FFC3C].copy_from_slice(&info);
        }
    }

    /// Nim reaches the cart through `n.slot2.gba_cart` (a nilable
    /// pointer); here a match on `dev`, which is what gba_cart does.
    pub fn slot2_save(&mut self) -> Vec<u8> {
        match &mut self.slot2.dev {
            SlotGbaCart(c) => {
                c.dirty = false;
                c.save.clone()
            }
            SlotEmpty | SlotRumblePak(_) | SlotExpansionPak(_) => Vec::new(),
        }
    }

    pub fn slot2_rumble(&self) -> u8 {
        self.slot2.rumble()
    }

    /// HD 3D (docs/nds/hd3d.md): 1 = off; 2..4 also draw the screens at that
    /// multiple of 256x192 into gpu.hd_top / hd_bottom, the 3D scene rendered at
    /// that resolution. Display only: the 1x screens, the machine and its state
    /// are unchanged.
    pub fn set_hd_scale(&mut self, scale: isize) {
        self.set_hd(scale);
    }

    pub fn hd_scale(&self) -> isize {
        self.gpu.hd as isize
    }

    /// Host-GPU 3D (docs/nds/gpu3d.md): export each frame's 3D scene and engine
    /// A's composite planes for a renderer outside the core. Display only.
    pub fn set_gpu_export(&mut self, on: bool) {
        self.set_gpu(on);
    }

    /// With the host GPU drawing at 1x: a frame whose 3D the CPU draws anyway (a
    /// display capture, a rewind thumbnail) is shown from the core's screens and
    /// not exported (docs/nds/gpu3d.md, the handback).
    pub fn set_gpu_handback(&mut self, on: bool) {
        self.gpu.gpu_handback = on;
    }

    /// With the host GPU drawing the 3D: frames whose 3D dots nothing on the
    /// machine reads (no display capture) are not rasterised on the CPU; the
    /// core's screens then show engine A without its 3D layer (docs/nds/gpu3d.md,
    /// the skip). The machine is the same either way.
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

    pub fn push_mic(&mut self, samples: &[i16], rate: u32) {
        self.spi.mic.push(&mut self.sched, samples, rate);
    }

    pub fn backlight(&self, top: bool) -> bool {
        self.spi.backlight(top)
    }

    pub fn set_touch(&mut self, x: isize, y: isize, down: bool) {
        self.input.touching = down;
        self.input.touch_x = x.clamp(0, 255);
        self.input.touch_y = y.clamp(0, 191);
    }

    /// Headless glue, not in nds.nim: what the Nim runners write as
    /// `n.rtc.set_fixed_clock(n.sched, calendar_seconds)` (io/rtc.nim): the RTC
    /// runs from emulated time starting at `calendar_seconds`
    /// (`crate::gba::rtc_calendar::to_calendar_seconds`), for reproducible runs.
    pub fn set_fixed_clock(&mut self, calendar_seconds: i64) {
        self.rtc.set_fixed_clock(&mut self.sched, calendar_seconds);
    }

    // --- A cheat device's view of memory (nds/cheats.rs) ---------------------
    // Outside the CPUs' timelines: no cycles, no I/O side effects. Reads give
    // what the game sees (main RAM through the ARM9's data cache). A store
    // reaches memory's side as an ARM7 store does and the ARM9's cached copy as
    // well, so a poke into a line the data cache holds survives a clean
    // eviction. WRAM is the ARM7's view (a cheat device runs its list on the
    // ARM7). Of I/O only KEYINPUT and EXTKEYIN read (the button activators);
    // the rest of I/O, VRAM, the TCMs and slot 2 read 0 and ignore stores.

    pub fn cheat_read<const WIDTH: isize>(&mut self, a: u32) -> u32 {
        let a = a & !((WIDTH / 8 - 1) as u32);
        match a >> 24 {
            0x02 => {
                let i = (a & 0x3FFFFF) as usize;
                if WIDTH == 32 {
                    rd32(&self.main_ram[..], i)
                } else if WIDTH == 16 {
                    rd16(&self.main_ram[..], i)
                } else {
                    self.main_ram[i] as u32
                }
            }
            0x03 => self.read7::<WIDTH>(a),
            0x04 => {
                let w = match a & 0xFFFFFC {
                    0x130 => (self.input.keyinput() as u32) | ((self.input.keycnt9 as u32) << 16),
                    0x134 => (self.input.extkeyin() as u32) << 16,
                    _ => 0u32,
                };
                if WIDTH == 32 {
                    w
                } else if WIDTH == 16 {
                    (w >> ((a & 2) * 8)) & 0xFFFF
                } else {
                    (w >> ((a & 3) * 8)) & 0xFF
                }
            }
            _ => 0u32,
        }
    }

    pub fn cheat_write<const WIDTH: isize>(&mut self, a: u32, v: u32) {
        let a = a & !((WIDTH / 8 - 1) as u32);
        match a >> 24 {
            0x02 => {
                let i = (a & 0x3FFFFF) as usize;
                self.write7::<WIDTH>(a, v);
                if (self.tm.slot_of[i >> 5] & 0xFF) != 0 {
                    // the ARM9's copy of a line its data cache holds
                    if WIDTH == 32 {
                        wr32(&mut self.main_ram[..], i, v);
                    } else if WIDTH == 16 {
                        wr16(&mut self.main_ram[..], i, v);
                    } else {
                        self.main_ram[i] = v as u8;
                    }
                }
            }
            0x03 => self.write7::<WIDTH>(a, v),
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
