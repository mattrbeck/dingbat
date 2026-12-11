//! gba.nim's glue procs (1804-1813, 1834-2376): construction, the event
//! dispatch, post_init, frame stepping. The CPU accessors (1306-1332),
//! `note_waits` and the Sprite accessors are in types.rs.

use super::*;
use crate::common::cheats::{MemHooks, cpGBA, new_cheat_engine};

// gba.nim 1764 (between the includes): -d:mp2kwav's throwaway A/B capture
// buffers (see mp2k.rs).
#[cfg(feature = "mp2kwav")]
thread_local! {
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static mp2kWavCapture: std::cell::RefCell<Vec<i16>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static DBG_FIFO_EMPTY: std::cell::Cell<[isize; 2]> = const { std::cell::Cell::new([0; 2]) };
    pub static DBG_FIFO_SERVED: std::cell::Cell<[isize; 2]> = const { std::cell::Cell::new([0; 2]) };
    pub static DBG_FIFO_DROP: std::cell::Cell<[isize; 2]> = const { std::cell::Cell::new([0; 2]) };
    pub static DBG_FIFO_WRITES: std::cell::Cell<[isize; 2]> = const { std::cell::Cell::new([0; 2]) };
    // Pass placement oracle (DINGBAT_PASSDUMP): FIFO bytes tagged with their DMA
    // source; per pass, the capture index the HLE placed its frame at and the
    // index where the pass's first ring store (kind 0) / the model's slot
    // start (kind 1) left the FIFO.
    pub static DBG_PASS_STORE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub static DBG_WATCH: std::cell::RefCell<Vec<(u32, isize, isize)>> = const { std::cell::RefCell::new(Vec::new()) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgPassPlaced: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgPassReal: std::cell::RefCell<Vec<[isize; 2]>> = const { std::cell::RefCell::new(Vec::new()) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgPassInfo: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static realDmaCapture: std::cell::RefCell<Vec<i16>> = const { std::cell::RefCell::new(Vec::new()) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgRetrigCount: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgHookCapIdx: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) }; // HLE capture length (stereo frames) at each mixer hook
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgHookDmaSrc: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) }; // DMA1 internal source cursor at each mixer hook
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgHookDmaSrc2: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) }; // DMA2's
    pub static DBG_LAT_DUMP: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgHookRing: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) }; // the A half (up to 1584 bytes) as the hook saw it
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgHookSad: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) }; // DMA1 source register at each hook
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgHookSad2: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgHookCnt: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) }; // SoundInfo.pcmDmaCounter at each mixer hook
    // Note-on with non-zero SoundChannel.count: did the engine start there
    // (honoured) or at 0 (ignored)? Judged a pass later (apply_pending).
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgStartHonoured: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgStartIgnored: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    #[allow(non_upper_case_globals)] // name used by dingbat-tests
    pub static dbgStartUnclear: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

impl Gba {
    pub fn set_audio_silent(&mut self, on: bool) {
        if self.apu.silent && !on {
            if self.mp2k.is_some() {
                self.mp2k_state_loaded();
            }
            if self.gs_bon.is_some() {
                self.gs_state_loaded();
            }
        }
        self.apu.silent = on;
    }

    pub fn new_storage(&self, rom_path: &str) -> std::io::Result<Storage> {
        // changeFileExt, not "up to the last dot": an extensionless path would
        // otherwise give `<parent>.sav` or `.sav`
        let save_path = crate::gb::mbc::change_file_ext(rom_path, ".sav");
        let content = std::fs::read(rom_path)?;
        let data = if std::path::Path::new(&save_path).is_file() { std::fs::read(&save_path)? } else { Vec::new() };
        Ok(self.new_storage_from_bytes(&content, &data, &save_path))
    }

    /// The body of `new_storage` after its two file
    /// reads: `content` is the ROM file, `data` the battery file (empty: none),
    /// `save_path` the path written later (empty: none, the host keeps saves).
    pub fn new_storage_from_bytes(&self, content: &[u8], data: &[u8], save_path: &str) -> Storage {
        let mut t = find_storage_type(content);
        // Several candidate chips: the battery file's size picks one; with no file,
        // the game's save accesses do (storage/pending.nim). A file of no chip's
        // size keeps the scan's guess.
        let candidates = storage_candidates(content);
        let mut pending = false;
        if candidates.count_ones() > 1 {
            if data.is_empty() {
                pending = true;
            } else {
                let toff = trailer_offset(data.len() as isize);
                let chip_len = if toff >= 0 { toff } else { data.len() as isize };
                let by_size = if chip_len == 0x200 || chip_len == 0x2000 {
                    stEEPROM
                } else if chip_len == 0x8000 {
                    stSRAM
                } else if chip_len == 0x10000 {
                    flash_candidate(((1u32 << stFLASH512.ord()) | (1u32 << stFLASH.ord())) & candidates)
                } else if chip_len == 0x20000 {
                    if candidates & (1u32 << stFLASH1M.ord()) != 0 { stFLASH1M } else { stNone }
                } else {
                    stNone
                };
                if by_size != stNone && candidates & (1u32 << by_size.ord()) != 0 {
                    t = by_size;
                }
            }
        }
        let mut result = if pending { self.new_pending_storage() } else { self.chip_of(t) };
        result.candidates = candidates;
        result.no_save_library = names_no_save_library(content);
        result.rtc_cart = rom_has_rtc(content);
        if t == stNone && !pending {
            return result; // no chip: no battery file is read or written
        }
        result.save_path = save_path.to_string();
        if pending {
            return result; // no battery file to load
        }
        if !data.is_empty() {
            // A trailing RTC record (rtc_calendar.nim "Trailer location") is never
            // chip data, even when it does not decode as a clock.
            let toff = trailer_offset(data.len() as isize);
            let chip_len = if toff >= 0 { toff } else { data.len() as isize };
            if toff >= 0 {
                result.has_trailer = true;
                for i in 0..RTC_TRAILER_LEN as usize {
                    result.trailer[i] = data[toff as usize + i];
                }
            }
            let n = core::cmp::min(chip_len, result.memory.len() as isize);
            if n > 0 {
                result.memory[..n as usize].copy_from_slice(&data[..n as usize]);
            }
            if t == stEEPROM && n > 0x200 {
                result.eeprom_file_tail = vec![0u8; (n - 0x200) as usize];
                result.eeprom_file_tail.copy_from_slice(&data[0x200..n as usize]);
            }
        }
        result
    }
}

pub fn new_gba(
    bios_path: &str,
    rom_path: &str,
    run_bios: bool,
    use_hle: bool,
    hle_after_bios: bool,
) -> std::io::Result<Box<Gba>> {
    let mut result: Box<Gba> = Box::new(Gba {
        trace_hook: None,
        bios_path: bios_path.to_string(),
        rom_path: rom_path.to_string(),
        run_bios,
        use_hle,
        hle_after_bios,
        ..Default::default()
    });
    result.scheduler = new_scheduler();
    result.cartridge = new_cartridge(rom_path)?;
    result.cheats = Some(Box::new(new_cheat_engine(cpGBA)));
    Ok(result)
}

/// `new_gba` for a host with no file system: the
/// ROM, BIOS and battery file arrive as bytes, and `bios_path` / `rom_path`
/// stay empty. Until `post_init` builds the bus and the storage, the BIOS
/// waits in `gba.bus.bios` and the battery file in `gba.storage.memory`
/// (post_init takes them from there; see there). The storage has no `.sav`
/// path (the host keeps saves). A BIOS of no bytes is no BIOS (the stub),
/// as is a save of no bytes no save.
pub fn new_gba_from_bytes(
    rom: Vec<u8>,
    bios: Option<Vec<u8>>,
    save: Option<Vec<u8>>,
    run_bios: bool,
    use_hle: bool,
    hle_after_bios: bool,
) -> Box<Gba> {
    let mut result: Box<Gba> = Box::new(Gba {
        trace_hook: None,
        bios_path: String::new(),
        rom_path: String::new(),
        run_bios,
        use_hle,
        hle_after_bios,
        ..Default::default()
    });
    result.scheduler = new_scheduler();
    result.cartridge = new_cartridge_from_bytes(rom);
    result.cheats = Some(Box::new(new_cheat_engine(cpGBA)));
    if let Some(b) = bios {
        result.bus.bios = b;
    }
    if let Some(s) = save {
        result.storage.memory = s;
    }
    result
}

impl Gba {
    pub fn defer_dma_request(&mut self, kind: EventType) -> bool {
        if DMA_ACCESS_WINDOW {
            if self.bus.dma_deferred && self.scheduler.cycles != self.bus.access_end {
                self.bus.dma_deferred = false; // a deferral whose grant found no channel
            }
            if (self.bus.sync_bits & 2) != 0
                && !self.cpu.halted()
                && self.bus.access_end > self.scheduler.cycles
                && self.scheduler.cycles > self.bus.dma_end_at + DMA_REGRAB as CycleCount
            {
                self.bus.dma_deferred = true;
                self.bus.dma_deferred_from = self.scheduler.cycles;
                let c = (self.bus.access_end - self.scheduler.cycles) as isize;
                self.scheduler.schedule(c, kind);
                return true;
            }
        }
        false
    }

    pub fn defer_fifo_request(&mut self, kind: EventType) -> bool {
        if DMA_ACCESS_WINDOW {
            let now = self.scheduler.cycles;
            if self.bus.dma_deferred && now != self.bus.access_end {
                self.bus.dma_deferred = false;
            }
            if (self.bus.sync_bits & 16) != 0 && !self.cpu.halted() {
                if self.bus.access_end > now {
                    if self.bus.access_start + 2 <= now && now > self.bus.dma_end_at + DMA_REGRAB as CycleCount {
                        self.bus.dma_deferred = true;
                        self.bus.dma_deferred_from = now;
                        let c = (self.bus.access_end - now) as isize;
                        self.scheduler.schedule(c, kind);
                        return true;
                    }
                    self.bus.dma_before_access = true;
                } else if self.bus.access_end == now {
                    if self.bus.access_start + 1 == now {
                        self.bus.dma_before_access = true;
                    }
                } else if self.bus.idle_until == now {
                    self.bus.dma_idle_edge = true;
                }
            }
        }
        false
    }
}

const _: () = assert!(WL_CROSS_PERIOD_MAX < HBLANK_FLAG_DELAY);

impl Gba {
    pub fn wl_passable(&self, kind: EventType) -> bool {
        let vcount = self.ppu.vcount;
        let st = self.ppu.dispstat;
        match kind {
            etAPUSample | etAPUFrameSeq | etPPUStartLine => true,
            etPPUStartHBlank => {
                // It opens the H-blank / V-blank DMA window. The IRQ windows it books
                // (IRQ_LAST_WAITS) are only bookings: IrqWindowOpen is not passable, and
                // the H-blank one lands 31 cycles on (wl_crossable keeps the period under).
                !(vcount < 160 && self.armed(DmaStartTiming::HBlank))
                    && !(vcount == 159 && self.armed(DmaStartTiming::VBlank))
            }
            etPPUSetHBlankFlag => {
                !st.hblank_irq_enable()
                    && (vcount >= 160 || (!self.bus.dma_deferred && !self.armed(DmaStartTiming::HBlank)))
            }
            etHDMARequest => {
                // defer_dma_request reads the CPU's access only for a deferral or with a
                // window open; trigger_hdma requests nothing with no channel armed
                !self.bus.dma_deferred && !self.armed(DmaStartTiming::HBlank)
            }
            etPPUEndHBlank => {
                // Not lines 160, 227 or 0 (contention and flags change there); no V-count
                // match to raise, no video capture to request
                let next = (vcount + 1) % 228;
                next != 0
                    && next != 160
                    && next != 227
                    && !(st.vcounter_irq_enable() && next == st.vcount_setting())
                    && !(self.dma.dmacnt_h[3].enable() && self.dma.dmacnt_h[3].start_timing() == 3)
            }
            etTimer0 | etTimer1 | etTimer2 | etTimer3 => {
                let num = (kind.ord() - etTimer0.ord()) as usize;
                let c = self.timer.tmcnt[num];
                if c.irq_enable() {
                    return false;
                }
                if num < 3 && self.timer.tmcnt[num + 1].cascade() && self.timer.tmcnt[num + 1].enable() {
                    return false;
                }
                // Its next overflow lands past the iteration (either reload it may take)
                let reload = core::cmp::max(self.timer.tmd[num], self.timer.tmd_prev[num]);
                if (0x10000 - reload as isize) * TIMER_PERIODS[c.frequency() as usize] < 2 * WL_CROSS_PERIOD_MAX + 2 {
                    return false;
                }
                if num <= 1 && (self.apu.sound_enabled || !FIFO_MASTER_RESET) {
                    // A FIFO it drives neither asks for a refill nor books a window for
                    // one (dma_channels.timer_overflow): 17 bytes or more before the pop
                    let sh = self.apu.soundcnt_h;
                    for ch in 0..2usize {
                        let t = if ch == 0 { sh.dma_sound_a_timer() as usize } else { sh.dma_sound_b_timer() as usize };
                        if t == num && self.apu.dma_channels.sizes[ch] < 17 {
                            return false;
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Nim `template wl_mark()` inside the dispatch closure.
    #[inline(always)]
    fn wl_mark(&mut self) {
        if WL_QUIET_EVENTS {
            self.wl_unsafe = true;
        }
    }

    /// Nim's `gba_dispatch` returns a closure for the scheduler; this is its body
    /// (`impl SchedHost for Gba` calls it).
    pub fn gba_dispatch(&mut self, kind: EventType) {
        self.dyn_kinds |= 1u64 << (kind.ord() as u64);
        self.verdict_kinds |= 1u64 << (kind.ord() as u64);
        if kind == etFifoWindow {
            // Changes nothing a program can read (FIFO_DMA_WINDOW), so a waitloop
            // need not count it
            self.fifo_window_open();
            if WL_QUIET_EVENTS {
                self.wl_unsafe = true; // but it opens a window
            }
            return;
        }
        // Waitloop exactness: when, and at which PC, the last event ran
        self.dispatch_count += 1;
        self.last_dispatch_pc = self.cpu.r[15];
        match kind {
            etAPUFrameSeq => self.tick_frame_sequencer(),
            etAPUSample => self.get_sample(),
            // PSG channels use next_step deadlines (apu.nim); these arms only serve
            // events in older states, which gba_apply_state drains first.
            etAPUChannel1 | etAPUChannel2 | etAPUChannel3 | etAPUChannel4 => self.wl_mark(),
            etPPUStartLine => self.start_line(),
            etPPUStartHBlank => self.start_hblank(),
            etPPUSetHBlankFlag => self.set_hblank_flag(),
            etPPUEndHBlank => self.end_hblank(),
            etSaves => {
                self.wl_mark();
                self.handle_saves();
            }
            etInterrupts => self.check_interrupts(),
            etTimer0 => self.timer_overflow_event(0, true),
            etTimer1 => self.timer_overflow_event(1, true),
            etTimer2 => self.timer_overflow_event(2, true),
            etTimer3 => self.timer_overflow_event(3, true),
            etSerial => {
                self.wl_mark();
                self.serial_transfer_complete();
            }
            etDMA => {
                self.wl_mark();
                if IMM_IDLE_GRANT {
                    let now = self.scheduler.cycles;
                    let mut at_boundary = false;
                    if IMM_BOUNDARY_GRANT {
                        // Due exactly as an instruction ends (the CPU's closing tick, not an
                        // access's sync): the request wins the bus from the next fetch.
                        at_boundary = !self.bus.in_catch_up && self.scheduler.tick_left == 0 && !self.cpu.halted();
                    }
                    let mut in_access = false;
                    let mut access_starts = false;
                    let mut at_end = false;
                    if IMM_ACCESS_WAIT {
                        // Measured for IWRAM/EWRAM/IO data accesses and (IMM_FETCH_WAIT)
                        // EWRAM and gamepak fetches; a gamepak data access keeps the
                        // one-cycle wait (none can be in flight at W+2).
                        if self.bus.in_catch_up
                            && !self.bus.access_rom
                            && !self.cpu.halted()
                            && self.bus.access_start <= now
                            && now <= self.bus.access_end
                        {
                            if self.bus.access_start == now {
                                access_starts = now < self.bus.access_end;
                            } else if now < self.bus.access_end {
                                in_access = true;
                            } else {
                                at_end = true;
                            }
                        }
                    }
                    if (self.bus.sync_bits & 4) == 0 && in_access && self.bus.access_write {
                        // A store under way takes effect first; its accessor grants the
                        // burst at its end.
                        self.bus.sync_bits |= 4;
                        self.bus.imm_at = self.bus.access_end;
                        self.bus.imm_post = true;
                    } else if (self.bus.sync_bits & 4) == 0 && in_access {
                        // A load under way reads memory as it was; the CPU's next step at
                        // its end hands over (its internal cycle, run under the burst, or an
                        // ldm's next access).
                        self.bus.sync_bits |= 4;
                        self.bus.imm_at = self.bus.access_end;
                        self.bus.imm_pre = true;
                        let c = (self.bus.access_end - now) as isize + 1;
                        self.scheduler.schedule(c, etDMA);
                    } else if (self.bus.sync_bits & 4) == 0 && at_end && self.bus.access_write {
                        // A store's last cycle: the fetch after it would lose the bus.
                        self.bus.sync_bits |= 4;
                        self.bus.imm_at = now;
                        self.bus.imm_post = true;
                    } else if (self.bus.sync_bits & 4) == 0 && at_end {
                        self.bus.sync_bits |= 4;
                        self.bus.imm_at = now;
                        self.bus.imm_pre = true;
                        self.scheduler.schedule(1, etDMA);
                    } else if (self.bus.sync_bits & 4) == 0 && access_starts {
                        // An access starting on the request cycle loses the bus to it.
                        self.request_immediate(false);
                    } else if (self.bus.sync_bits & 4) == 0
                        && !at_boundary
                        && !(self.bus.imm_idle_from <= now && now < self.bus.imm_idle_until)
                        && !(IMM_FAST_FETCH_GRANT
                            && !self.bus.in_catch_up
                            && !self.cpu.halted()
                            && (self.bus.fetch_page == 0x3 || self.bus.fetch_page == 0x0))
                    {
                        self.bus.sync_bits |= 4;
                        self.scheduler.schedule(1, etDMA);
                    } else {
                        self.bus.sync_bits &= !4u8;
                        self.bus.imm_pre = false;
                        self.request_immediate(false);
                    }
                } else {
                    self.request_immediate(false);
                }
            }
            etRtcSecond => {
                self.wl_mark();
                self.rtc_irq_poll();
            }
            etHDMARequest => {
                self.wl_mark();
                if !self.defer_dma_request(kind) {
                    self.trigger_hdma();
                }
            }
            etVDMARequest => {
                self.wl_mark();
                if !self.defer_dma_request(kind) {
                    self.trigger_vdma();
                }
            }
            etLdmGlitch => {
                self.wl_mark();
                self.ldm_glitch_restore(true);
            }
            etFifoARequest | etFifoBRequest => {
                self.wl_mark();
                let f: usize = if kind == etFifoARequest { 0 } else { 1 };
                let d = self.dma.dmacnt_h[f + 1];
                if d.enable() && d.start_timing() == 3 {
                    // Special: a sound DMA to request
                    if !self.defer_fifo_request(kind) {
                        self.trigger_fifo(f);
                    }
                }
            }
            etUndefMode => {
                self.wl_mark();
                self.undef_mode_tick();
            }
            etFifoWindow => {} // handled above
            etIrqWindowOpen => self.window_open_event(),
            etIrqWindowClose => self.window_close_event(),
            etKeypadIrq => {
                self.wl_mark();
                self.keypad_irq_event();
            }
            etHandleInput | etIME | etCameraDone | etGbLycEdge => self.wl_mark(),
        }
    }

    /// Nim: the `scheduler.pump` closure post_init installs
    /// (`impl SchedHost for Gba` calls it).
    pub fn gba_pump(&mut self) {
        // Inside a DMA burst (clock rewound to the event's cycle) the request
        // stays latched; the burst loop runs run_pending at its next transfer
        if self.dma.pending != 0 && !self.bus.dma_active && !self.bus.swp_lock {
            self.run_pending();
        }
    }

    pub fn post_init(&mut self) -> std::io::Result<()> {
        // a machine from new_gba_from_bytes (empty rom_path / bios_path)
        // holds its battery file in gba.storage.memory and its BIOS in
        // gba.bus.bios until the storage and the bus below replace them; take
        // them first. With paths this is a no-op.
        let from_bytes = self.rom_path.is_empty();
        let bytes_save = if from_bytes { core::mem::take(&mut self.storage.memory) } else { Vec::new() };
        let bytes_bios = if self.bios_path.is_empty() { core::mem::take(&mut self.bus.bios) } else { Vec::new() };
        if !self.run_bios {
            self.scheduler.cycles = SKIP_BIOS_PRESCALER_PHASE as CycleCount;
        }
        if from_bytes {
            // the ROM file's bytes are the cartridge buffer's first rom_size
            // (new_cartridge reads the file there).
            let content = self.cartridge.rom[..self.cartridge.rom_size as usize].to_vec();
            self.storage = self.new_storage_from_bytes(&content, &bytes_save, "");
        } else {
            let rom_path = self.rom_path.clone();
            self.storage = self.new_storage(&rom_path)?;
        }
        self.mmio = self.new_mmio();
        self.timer = self.new_timer();
        self.keypad = self.new_keypad();
        if !bytes_bios.is_empty() {
            self.bus = self.new_bus_from_bytes(Some(&bytes_bios));
        } else {
            let bios_path = self.bios_path.clone();
            self.bus = self.new_bus(&bios_path);
        }
        self.interrupts = self.new_interrupts();
        self.cpu = self.new_cpu();
        self.ppu = self.new_ppu();
        self.apu = self.new_apu();
        self.dma = self.new_dma();
        self.serial = self.new_serial();
        self.handle_saves();
        // MP2K HLE: runtime-detected (mp2k.nim); nothing runs unless gba.mp2k_hle
        let m = self.new_mp2k();
        self.mp2k = Some(Box::new(m));
        self.init_mp2k();
        // Camelot "Bon" HLE only with -d:gsbon (off by default): its shadow mixer
        // frame-quantizes note attacks, audibly worse on percussion. Consumers
        // nil-check gs_bon, so not creating it is the off-switch.
        if !self.run_bios {
            // The state the BIOS leaves at ROM entry: the whole register/RAM diff
            // between a full BIOS boot and a skipped one, the same for every ROM.
            self.skip_bios();
            // Link port in general-purpose mode (the BIOS's last RCNT write is
            // 0x8000); from RCNT = 0 Sonic Advance 1 and 2 hang at boot
            self.serial.rcnt = 0x8000;
            // PSG and both DMA channels at full volume (the BIOS's FIFO reset bits
            // are write-only).
            self.apu.soundcnt_h = SOUNDCNT_H(0x000Eu16);
            // The BIOS clears wave RAM; a cold Channel3 holds the GB power-on pattern
            for i in 0..(2 * PSG_WAVE_BANK) as usize {
                self.apu.channel3.wave_ram[i] = 0;
            }
            self.skip_boot_phase();
        }
        Ok(())
    }

    pub fn handle_saves(&mut self) {
        self.scheduler.schedule(280896, etSaves);
        self.write_save();
    }

    /// Frame-boundary bookkeeping: rebase the scheduler and every absolute-cycle
    /// anchor (keeping the timer prescaler phase). Returns the base.
    pub fn end_frame(&mut self) -> CycleCount {
        if self.ppu.frame > 0 {
            self.ppu.frame -= 1;
        }
        // PSG next_step deadlines are absolute cycles outside the scheduler: catch
        // up first (all deadlines then lie ahead) and move them with the events.
        self.apu_catchup_all();
        // Channel 4's divisor deadline can be in the past (catch-up stops at the
        // last LFSR shift): settle it before the clock moves (as gb_rebase).
        ch4_advance_divisor(self);
        let base = self.scheduler.rebase(1023);
        self.rebased += base as i64;
        self.apu_rebase(base);
        // FIFO transfer stamps and the MP2K HLE's slot hooks are absolute too
        for c in 1..3usize {
            self.dma.fifo_xfer_cycle[c] -= base as i64;
        }
        self.ppu.line_start_cycle -= base as i64;
        if self.mp2k.is_some() {
            for i in 0..self.mp2k().lat_n as usize {
                self.mp2k().lat_at[i] -= base as i64;
            }
            for k in 0..4usize {
                self.mp2k().watch_pass_cyc[k] -= base as i64;
                self.apu.dma_channels.watch_cyc[k] -= base as i64;
            }
            self.mp2k().meas_cyc -= base as i64;
        }
        for i in 0..4usize {
            if self.timer.cycle_enabled[i] >= base {
                self.timer.cycle_enabled[i] -= base;
            } else if self.timer.tmcnt[i].enable() && !self.timer.tmcnt[i].cascade() {
                // Anchor predates the base: fold the ticks over (anchor, base] into the
                // counter and anchor on cycle 0, in the same prescaler period (base is
                // a multiple of 1024).
                let period = TIMER_PERIODS[self.timer.tmcnt[i].frequency() as usize] as CycleCount;
                let k = base / period - self.timer.cycle_enabled[i] / period;
                self.timer.cycle_enabled[i] = 0;
                self.timer.tm[i] += k as u16;
            } else {
                // Cascade/disabled: the anchor is unused; keep it in range
                self.timer.cycle_enabled[i] = 0;
            }
            if self.timer.tmd_write_cycle[i] >= base {
                self.timer.tmd_write_cycle[i] -= base;
            } else {
                self.timer.tmd_write_cycle[i] = 0;
            }
        }
        if self.bus.rom_free_since >= base {
            self.bus.rom_free_since -= base;
        } else {
            self.bus.rom_free_since = 0;
        }
        // The post-DMA open-bus window compares this stamp with scheduler cycles;
        // unrebased, it would hold the window shut until the next burst.
        if self.bus.dma_request_at >= base {
            self.bus.dma_request_at -= base;
        } else {
            self.bus.dma_request_at = 0;
        }
        if self.bus.idle_until >= base {
            self.bus.idle_until -= base;
        } else {
            self.bus.idle_until = 0;
        }
        self.bus.imm_idle_from = 0;
        self.bus.load_size = 0; // its stamps are not rebased; a frame edge ends it
        self.bus.pf_wait_to = 0; // PF_WAIT_UNDER_BURST: one instruction's; a frame edge ends it
        self.bus.imm_idle_until = 0;
        if self.bus.imm_at >= base {
            self.bus.imm_at -= base;
        } else {
            self.bus.imm_at = 0;
        }
        if self.bus.dma_end_at >= base {
            self.bus.dma_end_at -= base;
        } else {
            self.bus.dma_end_at = 0;
        }
        if self.bus.access_end >= base {
            self.bus.access_end -= base;
        } else {
            self.bus.access_end = 0;
        }
        if self.bus.access_start >= base {
            self.bus.access_start -= base;
        } else {
            self.bus.access_start = 0;
        }
        for ch in 0..4usize {
            if self.dma.imm_due[ch] >= base {
                self.dma.imm_due[ch] -= base;
            } else {
                self.dma.imm_due[ch] = 0;
            }
            if self.dma.busy_until[ch] >= base {
                self.dma.busy_until[ch] -= base;
            } else {
                self.dma.busy_until[ch] = 0;
            }
        }
        for f in 0..2usize {
            for i in 0..4usize {
                if self.dma.fifo_word_at[f][i] >= base {
                    self.dma.fifo_word_at[f][i] -= base;
                } else {
                    self.dma.fifo_word_at[f][i] = 0;
                }
            }
        }
        if self.interrupts.gate_open_at >= base {
            self.interrupts.gate_open_at -= base;
        } else {
            self.interrupts.gate_open_at = 0;
        }
        // IRQ_LAST_WAITS compares these with the clock at the next boundary. The
        // frame ends four cycles before the V-blank IRQ is recognised, so unrebased
        // they would never match for it (alyosha irq/IRQ_sub_2_slow).
        if self.cpu.irq_line_at >= base {
            self.cpu.irq_line_at -= base;
        } else {
            self.cpu.irq_line_at = 0;
        }
        if self.bus.lw_end >= base {
            self.bus.lw_end -= base;
        } else {
            self.bus.lw_end = 0;
            self.bus.lw_waits = 0;
        }
        if self.interrupts.stall_to >= base {
            self.interrupts.stall_from -= core::cmp::min(self.interrupts.stall_from, base);
            self.interrupts.stall_to -= base;
        } else {
            self.interrupts.stall_from = 0;
            self.interrupts.stall_to = 0;
        }
        for t in [&mut self.interrupts.win_open_at, &mut self.interrupts.win_close_at] {
            if *t != CycleCount::MAX {
                *t = (*t).saturating_sub(base);
            }
        }
        if self.interrupts.pipe_due >= base {
            self.interrupts.pipe_at -= core::cmp::min(self.interrupts.pipe_at, base);
            self.interrupts.pipe_due -= base;
        } else {
            self.interrupts.pipe_raised = 0;
        }
        if self.interrupts.pipe2_due >= base {
            self.interrupts.pipe2_at -= core::cmp::min(self.interrupts.pipe2_at, base);
            self.interrupts.pipe2_due -= base;
        } else {
            self.interrupts.pipe2_raised = 0;
        }
        if self.storage.is_eeprom() {
            let ep = self.storage.eeprom();
            if ep.busy_until >= base {
                ep.busy_until -= base;
            } else {
                ep.busy_until = 0;
            }
        }
        base
    }
}

/// The cheat engine's memory hooks: a borrow of the machine for one
/// `apply_ram` call.
struct GbaCheatHooks<'a> {
    gba: &'a mut Gba,
}

impl<'a> MemHooks for GbaCheatHooks<'a> {
    fn read8(&mut self, a: u32) -> u8 {
        self.gba.read_byte_internal(a)
    }
    fn read16(&mut self, a: u32) -> u16 {
        self.gba.read_half_internal(a)
    }
    fn read32(&mut self, a: u32) -> u32 {
        self.gba.read_word_internal(a)
    }
    fn write8(&mut self, a: u32, v: u8) {
        self.gba.write_byte_internal(a, v)
    }
    fn write16(&mut self, a: u32, v: u16) {
        self.gba.write_half_internal(a, v)
    }
    fn write32(&mut self, a: u32, v: u32) {
        self.gba.write_word_internal(a, v)
    }
}

impl Gba {
    pub fn apply_cheats(&mut self) {
        if self.cheats.is_none() || self.cheats.as_ref().unwrap().cheats.is_empty() {
            return;
        }
        // the engine is moved out of the machine for the call (the hooks
        // borrow the whole machine) and put back after it.
        let cheats = self.cheats.take();
        cheats.as_deref().unwrap().apply_ram(&mut GbaCheatHooks { gba: &mut *self });
        self.cheats = cheats;
    }

    pub fn refresh_cheat_rom_patches(&mut self) {
        if let Some(c) = self.cheats.as_deref_mut() {
            c.apply_rom(&mut self.cartridge.rom);
        }
    }

    pub fn step_frame(&mut self) {
        self.apply_cheats();
        if self.mp2k_hle && self.mp2k.is_some() {
            self.mp2k_frame_poll();
        }
        if self.mp2k_hle && self.gs_bon.is_some() {
            self.gs_frame_poll();
        }
        // The MP2K sound window closes when the setting is off (the frame poll
        // opens it while a driver is published)
        if !self.mp2k_hle {
            self.bus.snd_wlen = 0;
        }
        self.frame_start_cycles = self.scheduler.cycles;
        let mut steps = FRAME_STEP_LIMIT;
        while self.ppu.frame == 0 && steps > 0 {
            self.tick();
            steps -= 1;
        }
        self.end_frame();
        // The audio dump is buffered: complete on disk at every frame boundary.
        #[cfg(not(target_arch = "wasm32"))]
        if super::apu::gba_audio_dump_on() {
            super::apu::gba_audio_dump_flush();
        }
    }

    /// Nim `method run_until_frame` (an `Emu` override).
    pub fn run_until_frame(&mut self) {
        self.step_frame();
    }

    pub fn handle_input(&mut self, input: Input, pressed: bool) {
        self.handle_input_keypad(input, pressed);
    }

    /// Nim `method toggle_sync` on GBA (an `Emu` override).
    pub fn toggle_sync(&mut self) {
        self.toggle_sync_apu();
    }
}
