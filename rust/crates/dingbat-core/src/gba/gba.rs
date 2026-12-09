//! gba.nim's glue procs (1804-1813, 1834-2376): construction, the event
//! dispatch, post_init, frame stepping. The CPU accessors (1306-1332),
//! `note_waits` and the Sprite accessors are in types.rs.

use super::*;
use crate::common::cheats::{apply_ram, apply_rom, cpGBA, new_cheat_engine, MemHooks};

// gba.nim 1764 (between the includes): -d:mp2kwav's throwaway A/B capture
// buffers (see mp2k.rs).
#[cfg(feature = "mp2kwav")]
thread_local! {
    pub static mp2kWavCapture: std::cell::RefCell<Vec<i16>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static dbgFifoEmpty: std::cell::Cell<[isize; 2]> = const { std::cell::Cell::new([0; 2]) };
    pub static dbgFifoServed: std::cell::Cell<[isize; 2]> = const { std::cell::Cell::new([0; 2]) };
    pub static dbgFifoDrop: std::cell::Cell<[isize; 2]> = const { std::cell::Cell::new([0; 2]) };
    pub static dbgFifoWrites: std::cell::Cell<[isize; 2]> = const { std::cell::Cell::new([0; 2]) };
    // Pass placement oracle (DINGBAT_PASSDUMP): FIFO bytes tagged with their DMA
    // source; per pass, the capture index the HLE placed its frame at and the
    // index where the pass's first ring store (kind 0) / the model's slot
    // start (kind 1) left the FIFO.
    pub static dbgPassStore: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub static dbgWatch: std::cell::RefCell<Vec<(u32, isize, isize)>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static dbgPassPlaced: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static dbgPassReal: std::cell::RefCell<Vec<[isize; 2]>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static dbgPassInfo: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static realDmaCapture: std::cell::RefCell<Vec<i16>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static dbgRetrigCount: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    pub static dbgHookCapIdx: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) }; // HLE capture length (stereo frames) at each mixer hook
    pub static dbgHookDmaSrc: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) }; // DMA1 internal source cursor at each mixer hook
    pub static dbgHookDmaSrc2: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) }; // DMA2's
    pub static dbgLatDump: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    pub static dbgHookRing: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) }; // the A half (up to 1584 bytes) as the hook saw it
    pub static dbgHookSad: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) }; // DMA1 source register at each hook
    pub static dbgHookSad2: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
    pub static dbgHookCnt: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) }; // SoundInfo.pcmDmaCounter at each mixer hook
    // Note-on with non-zero SoundChannel.count: did the engine start there
    // (honoured) or at 0 (ignored)? Judged a pass later (apply_pending).
    pub static dbgStartHonoured: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    pub static dbgStartIgnored: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    pub static dbgStartUnclear: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

pub fn set_audio_silent(gba: &mut Gba, on: bool) {
    if gba.apu.silent && !on {
        if gba.mp2k.is_some() {
            mp2k_state_loaded(gba);
        }
        if gba.gs_bon.is_some() {
            gs_state_loaded(gba);
        }
    }
    gba.apu.silent = on;
}

// PORT: an uncaught readFile becomes io::Result (PORT_NOTES).
pub fn new_storage(gba: &mut Gba, rom_path: &str) -> std::io::Result<Storage> {
    // changeFileExt, not "up to the last dot": an extensionless path would
    // otherwise give `<parent>.sav` or `.sav`
    let save_path = crate::gb::mbc::change_file_ext(rom_path, ".sav");
    let content = std::fs::read(rom_path)?;
    // PORT: dropped when defined(yoshi_eeprom_pin)
    let data = if std::path::Path::new(&save_path).is_file() { std::fs::read(&save_path)? } else { Vec::new() };
    Ok(new_storage_from_bytes(gba, &content, &data, &save_path))
}

/// PORT: no Nim counterpart. The body of `new_storage` after its two file
/// reads: `content` is the ROM file, `data` the battery file (empty: none),
/// `save_path` the path written later (empty: none, the host keeps saves).
pub fn new_storage_from_bytes(gba: &mut Gba, content: &[u8], data: &[u8], save_path: &str) -> Storage {
    let mut t = find_storage_type(content);
    // Several candidate chips: the battery file's size picks one; with no file,
    // the game's save accesses do (storage/pending.nim). A file of no chip's
    // size keeps the scan's guess.
    let candidates = storage_candidates(content);
    let mut pending = false;
    if candidates.count_ones() > 1 {
        if data.len() == 0 {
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
    let mut result = if pending { new_pending_storage(gba) } else { chip_of(gba, t) };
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
    if data.len() > 0 {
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

/// PORT: no Nim counterpart. `new_gba` for a host with no file system: the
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

pub fn defer_dma_request(gba: &mut Gba, kind: EventType) -> bool {
    if DMA_ACCESS_WINDOW {
        if gba.bus.dma_deferred && gba.scheduler.cycles != gba.bus.access_end {
            gba.bus.dma_deferred = false; // a deferral whose grant found no channel
        }
        if (gba.bus.sync_bits & 2) != 0
            && !halted(&gba.cpu)
            && gba.bus.access_end > gba.scheduler.cycles
            && gba.scheduler.cycles > gba.bus.dma_end_at + DMA_REGRAB as CycleCount
        {
            gba.bus.dma_deferred = true;
            gba.bus.dma_deferred_from = gba.scheduler.cycles;
            let c = (gba.bus.access_end - gba.scheduler.cycles) as isize;
            gba.scheduler.schedule(c, kind);
            return true;
        }
    }
    false
}

pub fn defer_fifo_request(gba: &mut Gba, kind: EventType) -> bool {
    if DMA_ACCESS_WINDOW {
        let now = gba.scheduler.cycles;
        if gba.bus.dma_deferred && now != gba.bus.access_end {
            gba.bus.dma_deferred = false;
        }
        if (gba.bus.sync_bits & 16) != 0 && !halted(&gba.cpu) {
            if gba.bus.access_end > now {
                if gba.bus.access_start + 2 <= now && now > gba.bus.dma_end_at + DMA_REGRAB as CycleCount {
                    gba.bus.dma_deferred = true;
                    gba.bus.dma_deferred_from = now;
                    let c = (gba.bus.access_end - now) as isize;
                    gba.scheduler.schedule(c, kind);
                    return true;
                }
                gba.bus.dma_before_access = true;
            } else if gba.bus.access_end == now {
                if gba.bus.access_start + 1 == now {
                    gba.bus.dma_before_access = true;
                }
            } else if gba.bus.idle_until == now {
                gba.bus.dma_idle_edge = true;
            }
        }
    }
    false
}

const _: () = assert!(WL_CROSS_PERIOD_MAX < HBLANK_FLAG_DELAY as isize);

pub fn wl_passable(gba: &mut Gba, kind: EventType) -> bool {
    let vcount = gba.ppu.vcount;
    let st = gba.ppu.dispstat;
    match kind {
        etAPUSample | etAPUFrameSeq | etPPUStartLine => true,
        etPPUStartHBlank => {
            // It opens the H-blank / V-blank DMA window. The IRQ windows it books
            // (IRQ_LAST_WAITS) are only bookings: IrqWindowOpen is not passable, and
            // the H-blank one lands 31 cycles on (wl_crossable keeps the period under).
            !(vcount < 160 && armed(gba, 2)) && !(vcount == 159 && armed(gba, 1))
        }
        etPPUSetHBlankFlag => {
            !st.hblank_irq_enable() && (vcount >= 160 || (!gba.bus.dma_deferred && !armed(gba, 2)))
        }
        etHDMARequest => {
            // defer_dma_request reads the CPU's access only for a deferral or with a
            // window open; trigger_hdma requests nothing with no channel armed
            !gba.bus.dma_deferred && !armed(gba, 2)
        }
        etPPUEndHBlank => {
            // Not lines 160, 227 or 0 (contention and flags change there); no V-count
            // match to raise, no video capture to request
            let next = (vcount as isize + 1) % 228;
            next != 0
                && next != 160
                && next != 227
                && !(st.vcounter_irq_enable() && next == st.vcount_setting() as isize)
                && !(gba.dma.dmacnt_h[3].enable() && gba.dma.dmacnt_h[3].start_timing() == 3)
        }
        etTimer0 | etTimer1 | etTimer2 | etTimer3 => {
            let num = (kind.ord() - etTimer0.ord()) as usize;
            let c = gba.timer.tmcnt[num];
            if c.irq_enable() {
                return false;
            }
            if num < 3 && gba.timer.tmcnt[num + 1].cascade() && gba.timer.tmcnt[num + 1].enable() {
                return false;
            }
            // Its next overflow lands past the iteration (either reload it may take)
            let reload = core::cmp::max(gba.timer.tmd[num], gba.timer.tmd_prev[num]);
            if (0x10000 - reload as isize) * (TIMER_PERIODS[c.frequency() as usize] as isize)
                < 2 * WL_CROSS_PERIOD_MAX + 2
            {
                return false;
            }
            if num <= 1 && (gba.apu.sound_enabled || !FIFO_MASTER_RESET) {
                // A FIFO it drives neither asks for a refill nor books a window for
                // one (dma_channels.timer_overflow): 17 bytes or more before the pop
                let sh = gba.apu.soundcnt_h;
                for ch in 0..=1usize {
                    let t = if ch == 0 { sh.dma_sound_a_timer() as usize } else { sh.dma_sound_b_timer() as usize };
                    if t == num && gba.apu.dma_channels.sizes[ch] < 17 {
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
fn wl_mark(gba: &mut Gba) {
    if WL_QUIET_EVENTS {
        gba.wl_unsafe = true;
    }
}

/// Nim's `gba_dispatch` returns a closure for the scheduler; this is its body
/// (`impl SchedHost for Gba` calls it).
pub fn gba_dispatch(gba: &mut Gba, kind: EventType) {
    gba.dyn_kinds = gba.dyn_kinds | (1u64 << (kind.ord() as u64));
    gba.verdict_kinds = gba.verdict_kinds | (1u64 << (kind.ord() as u64));
    if kind == etFifoWindow {
        // Changes nothing a program can read (FIFO_DMA_WINDOW), so a waitloop
        // need not count it
        fifo_window_open(gba);
        if WL_QUIET_EVENTS {
            gba.wl_unsafe = true; // but it opens a window
        }
        return;
    }
    // Waitloop exactness: when, and at which PC, the last event ran
    gba.dispatch_count += 1;
    gba.last_dispatch_pc = gba.cpu.r[15];
    match kind {
        etAPUFrameSeq => tick_frame_sequencer(gba),
        etAPUSample => get_sample(gba),
        // PSG channels use next_step deadlines (apu.nim); these arms only serve
        // events in older states, which gba_apply_state drains first.
        etAPUChannel1 | etAPUChannel2 | etAPUChannel3 | etAPUChannel4 => wl_mark(gba),
        etPPUStartLine => start_line(gba),
        etPPUStartHBlank => start_hblank(gba),
        etPPUSetHBlankFlag => set_hblank_flag(gba),
        etPPUEndHBlank => end_hblank(gba),
        etSaves => {
            wl_mark(gba);
            handle_saves(gba);
        }
        etInterrupts => check_interrupts(gba),
        etTimer0 => timer_overflow_event(gba, 0, true),
        etTimer1 => timer_overflow_event(gba, 1, true),
        etTimer2 => timer_overflow_event(gba, 2, true),
        etTimer3 => timer_overflow_event(gba, 3, true),
        etSerial => {
            wl_mark(gba);
            serial_transfer_complete(gba);
        }
        etDMA => {
            wl_mark(gba);
            if IMM_IDLE_GRANT {
                let now = gba.scheduler.cycles;
                let mut at_boundary = false;
                if IMM_BOUNDARY_GRANT {
                    // Due exactly as an instruction ends (the CPU's closing tick, not an
                    // access's sync): the request wins the bus from the next fetch.
                    at_boundary = !gba.bus.in_catch_up && gba.scheduler.tick_left == 0 && !halted(&gba.cpu);
                }
                let mut in_access = false;
                let mut access_starts = false;
                let mut at_end = false;
                if IMM_ACCESS_WAIT {
                    // Measured for IWRAM/EWRAM/IO data accesses and (IMM_FETCH_WAIT)
                    // EWRAM and gamepak fetches; a gamepak data access keeps the
                    // one-cycle wait (none can be in flight at W+2).
                    if gba.bus.in_catch_up
                        && !gba.bus.access_rom
                        && !halted(&gba.cpu)
                        && gba.bus.access_start <= now
                        && now <= gba.bus.access_end
                    {
                        if gba.bus.access_start == now {
                            access_starts = now < gba.bus.access_end;
                        } else if now < gba.bus.access_end {
                            in_access = true;
                        } else {
                            at_end = true;
                        }
                    }
                }
                if (gba.bus.sync_bits & 4) == 0 && in_access && gba.bus.access_write {
                    // A store under way takes effect first; its accessor grants the
                    // burst at its end.
                    gba.bus.sync_bits = gba.bus.sync_bits | 4;
                    gba.bus.imm_at = gba.bus.access_end;
                    gba.bus.imm_post = true;
                } else if (gba.bus.sync_bits & 4) == 0 && in_access {
                    // A load under way reads memory as it was; the CPU's next step at
                    // its end hands over (its internal cycle, run under the burst, or an
                    // ldm's next access).
                    gba.bus.sync_bits = gba.bus.sync_bits | 4;
                    gba.bus.imm_at = gba.bus.access_end;
                    gba.bus.imm_pre = true;
                    let c = (gba.bus.access_end - now) as isize + 1;
                    gba.scheduler.schedule(c, etDMA);
                } else if (gba.bus.sync_bits & 4) == 0 && at_end && gba.bus.access_write {
                    // A store's last cycle: the fetch after it would lose the bus.
                    gba.bus.sync_bits = gba.bus.sync_bits | 4;
                    gba.bus.imm_at = now;
                    gba.bus.imm_post = true;
                } else if (gba.bus.sync_bits & 4) == 0 && at_end {
                    gba.bus.sync_bits = gba.bus.sync_bits | 4;
                    gba.bus.imm_at = now;
                    gba.bus.imm_pre = true;
                    gba.scheduler.schedule(1, etDMA);
                } else if (gba.bus.sync_bits & 4) == 0 && access_starts {
                    // An access starting on the request cycle loses the bus to it.
                    request_immediate(gba, false);
                } else if (gba.bus.sync_bits & 4) == 0
                    && !at_boundary
                    && !(gba.bus.imm_idle_from <= now && now < gba.bus.imm_idle_until)
                    && !(IMM_FAST_FETCH_GRANT
                        && !gba.bus.in_catch_up
                        && !halted(&gba.cpu)
                        && (gba.bus.fetch_page == 0x3 || gba.bus.fetch_page == 0x0))
                {
                    gba.bus.sync_bits = gba.bus.sync_bits | 4;
                    gba.scheduler.schedule(1, etDMA);
                } else {
                    gba.bus.sync_bits = gba.bus.sync_bits & !4u8;
                    gba.bus.imm_pre = false;
                    request_immediate(gba, false);
                }
            } else {
                request_immediate(gba, false);
            }
        }
        etRtcSecond => {
            wl_mark(gba);
            rtc_irq_poll(gba);
        }
        etHDMARequest => {
            wl_mark(gba);
            if !defer_dma_request(gba, kind) {
                trigger_hdma(gba);
            }
        }
        etVDMARequest => {
            wl_mark(gba);
            if !defer_dma_request(gba, kind) {
                trigger_vdma(gba);
            }
        }
        etLdmGlitch => {
            wl_mark(gba);
            ldm_glitch_restore(gba, true);
        }
        etFifoARequest | etFifoBRequest => {
            wl_mark(gba);
            let f: isize = if kind == etFifoARequest { 0 } else { 1 };
            let d = gba.dma.dmacnt_h[(f + 1) as usize];
            if d.enable() && d.start_timing() == 3 {
                // Special: a sound DMA to request
                if !defer_fifo_request(gba, kind) {
                    trigger_fifo(gba, f);
                }
            }
        }
        etUndefMode => {
            wl_mark(gba);
            undef_mode_tick(gba);
        }
        etFifoWindow => {} // handled above
        etIrqWindowOpen => window_open_event(gba),
        etIrqWindowClose => window_close_event(gba),
        etKeypadIrq => {
            wl_mark(gba);
            keypad_irq_event(gba);
        }
        etHandleInput | etIME | etCameraDone | etGbLycEdge => wl_mark(gba),
    }
}

/// Nim: the `scheduler.pump` closure post_init installs
/// (`impl SchedHost for Gba` calls it).
pub fn gba_pump(gba: &mut Gba) {
    // Inside a DMA burst (clock rewound to the event's cycle) the request
    // stays latched; the burst loop runs run_pending at its next transfer
    if gba.dma.pending != 0 && !gba.bus.dma_active && !gba.bus.swp_lock {
        run_pending(gba);
    }
}

// PORT: an uncaught readFile (new_storage) becomes io::Result.
pub fn post_init(gba: &mut Gba) -> std::io::Result<()> {
    // PORT: a machine from new_gba_from_bytes (empty rom_path / bios_path)
    // holds its battery file in gba.storage.memory and its BIOS in
    // gba.bus.bios until the storage and the bus below replace them; take
    // them first. With paths this is a no-op and everything runs as in Nim.
    let from_bytes = gba.rom_path.len() == 0;
    let bytes_save = if from_bytes { core::mem::take(&mut gba.storage.memory) } else { Vec::new() };
    let bytes_bios = if gba.bios_path.len() == 0 { core::mem::take(&mut gba.bus.bios) } else { Vec::new() };
    if !gba.run_bios {
        gba.scheduler.cycles = SKIP_BIOS_PRESCALER_PHASE as CycleCount;
    }
    if from_bytes {
        // PORT: the ROM file's bytes are the cartridge buffer's first rom_size
        // (new_cartridge reads the file there).
        let content = gba.cartridge.rom[..gba.cartridge.rom_size as usize].to_vec();
        gba.storage = new_storage_from_bytes(gba, &content, &bytes_save, "");
    } else {
        let rom_path = gba.rom_path.clone();
        gba.storage = new_storage(gba, &rom_path)?;
    }
    gba.mmio = new_mmio(gba);
    gba.timer = new_timer(gba);
    gba.keypad = new_keypad(gba);
    if bytes_bios.len() > 0 {
        gba.bus = new_bus_from_bytes(gba, Some(&bytes_bios));
    } else {
        let bios_path = gba.bios_path.clone();
        gba.bus = new_bus(gba, &bios_path);
    }
    gba.interrupts = new_interrupts(gba);
    gba.cpu = new_cpu(gba);
    gba.ppu = new_ppu(gba);
    gba.apu = new_apu(gba);
    gba.dma = new_dma(gba);
    gba.serial = new_serial(gba);
    // PORT: `gba.scheduler.dispatch = gba_dispatch(gba)` and the pump closure
    // are gone: `impl SchedHost for Gba` calls gba_dispatch and gba_pump.
    handle_saves(gba);
    // MP2K HLE: runtime-detected (mp2k.nim); nothing runs unless gba.mp2k_hle
    let m = new_mp2k(gba);
    gba.mp2k = Some(Box::new(m));
    init_mp2k(gba);
    // Camelot "Bon" HLE only with -d:gsbon (off by default): its shadow mixer
    // frame-quantizes note attacks, audibly worse on percussion. Consumers
    // nil-check gs_bon, so not creating it is the off-switch.
    // PORT: dropped when defined(gsbon)
    if !gba.run_bios {
        // The state the BIOS leaves at ROM entry: the whole register/RAM diff
        // between a full BIOS boot and a skipped one, the same for every ROM.
        skip_bios(gba);
        // Link port in general-purpose mode (the BIOS's last RCNT write is
        // 0x8000); from RCNT = 0 Sonic Advance 1 and 2 hang at boot
        gba.serial.rcnt = 0x8000;
        // PSG and both DMA channels at full volume (the BIOS's FIFO reset bits
        // are write-only).
        gba.apu.soundcnt_h = SOUNDCNT_H(0x000Eu16);
        // The BIOS clears wave RAM; a cold Channel3 holds the GB power-on pattern
        for i in 0..(2 * PSG_WAVE_BANK) as usize {
            gba.apu.channel3.wave_ram[i] = 0;
        }
        skip_boot_phase(gba);
    }
    Ok(())
}

pub fn handle_saves(gba: &mut Gba) {
    gba.scheduler.schedule(280896, etSaves);
    write_save(gba);
}

/// Frame-boundary bookkeeping: rebase the scheduler and every absolute-cycle
/// anchor (keeping the timer prescaler phase). Returns the base.
pub fn end_frame(gba: &mut Gba) -> CycleCount {
    if gba.ppu.frame > 0 {
        gba.ppu.frame -= 1;
    }
    // PSG next_step deadlines are absolute cycles outside the scheduler: catch
    // up first (all deadlines then lie ahead) and move them with the events.
    apu_catchup_all(gba);
    // Channel 4's divisor deadline can be in the past (catch-up stops at the
    // last LFSR shift): settle it before the clock moves (as gb_rebase).
    ch4_advance_divisor(gba);
    let base = gba.scheduler.rebase(1023);
    gba.rebased += base as i64;
    // PORT: dropped when defined(switrace)
    apu_rebase(gba, base);
    // FIFO transfer stamps and the MP2K HLE's slot hooks are absolute too
    for c in 1..=2usize {
        gba.dma.fifo_xfer_cycle[c] -= base as i64;
    }
    gba.ppu.line_start_cycle -= base as i64;
    if gba.mp2k.is_some() {
        for i in 0..gba.mp2k().lat_n as usize {
            gba.mp2k().lat_at[i] -= base as i64;
        }
        for k in 0..=3usize {
            gba.mp2k().watch_pass_cyc[k] -= base as i64;
            gba.apu.dma_channels.watch_cyc[k] -= base as i64;
        }
        gba.mp2k().meas_cyc -= base as i64;
    }
    for i in 0..=3usize {
        if gba.timer.cycle_enabled[i] >= base {
            gba.timer.cycle_enabled[i] -= base;
        } else if gba.timer.tmcnt[i].enable() && !gba.timer.tmcnt[i].cascade() {
            // Anchor predates the base: fold the ticks over (anchor, base] into the
            // counter and anchor on cycle 0, in the same prescaler period (base is
            // a multiple of 1024).
            let period = TIMER_PERIODS[gba.timer.tmcnt[i].frequency() as usize] as CycleCount;
            let k = base / period - gba.timer.cycle_enabled[i] / period;
            gba.timer.cycle_enabled[i] = 0;
            gba.timer.tm[i] += k as u16;
        } else {
            // Cascade/disabled: the anchor is unused; keep it in range
            gba.timer.cycle_enabled[i] = 0;
        }
        if gba.timer.tmd_write_cycle[i] >= base {
            gba.timer.tmd_write_cycle[i] -= base;
        } else {
            gba.timer.tmd_write_cycle[i] = 0;
        }
    }
    if gba.bus.rom_free_since >= base {
        gba.bus.rom_free_since -= base;
    } else {
        gba.bus.rom_free_since = 0;
    }
    // The post-DMA open-bus window compares this stamp with scheduler cycles;
    // unrebased, it would hold the window shut until the next burst.
    if gba.bus.dma_request_at >= base {
        gba.bus.dma_request_at -= base;
    } else {
        gba.bus.dma_request_at = 0;
    }
    if gba.bus.idle_until >= base {
        gba.bus.idle_until -= base;
    } else {
        gba.bus.idle_until = 0;
    }
    gba.bus.imm_idle_from = 0;
    gba.bus.load_size = 0; // its stamps are not rebased; a frame edge ends it
    gba.bus.pf_wait_to = 0; // PF_WAIT_UNDER_BURST: one instruction's; a frame edge ends it
    gba.bus.imm_idle_until = 0;
    if gba.bus.imm_at >= base {
        gba.bus.imm_at -= base;
    } else {
        gba.bus.imm_at = 0;
    }
    if gba.bus.dma_end_at >= base {
        gba.bus.dma_end_at -= base;
    } else {
        gba.bus.dma_end_at = 0;
    }
    if gba.bus.access_end >= base {
        gba.bus.access_end -= base;
    } else {
        gba.bus.access_end = 0;
    }
    if gba.bus.access_start >= base {
        gba.bus.access_start -= base;
    } else {
        gba.bus.access_start = 0;
    }
    for ch in 0..=3usize {
        if gba.dma.imm_due[ch] >= base {
            gba.dma.imm_due[ch] -= base;
        } else {
            gba.dma.imm_due[ch] = 0;
        }
        if gba.dma.busy_until[ch] >= base {
            gba.dma.busy_until[ch] -= base;
        } else {
            gba.dma.busy_until[ch] = 0;
        }
    }
    for f in 0..=1usize {
        for i in 0..=3usize {
            if gba.dma.fifo_word_at[f][i] >= base {
                gba.dma.fifo_word_at[f][i] -= base;
            } else {
                gba.dma.fifo_word_at[f][i] = 0;
            }
        }
    }
    if gba.interrupts.gate_open_at >= base {
        gba.interrupts.gate_open_at -= base;
    } else {
        gba.interrupts.gate_open_at = 0;
    }
    // IRQ_LAST_WAITS compares these with the clock at the next boundary. The
    // frame ends four cycles before the V-blank IRQ is recognised, so unrebased
    // they would never match for it (alyosha irq/IRQ_sub_2_slow).
    if gba.cpu.irq_line_at >= base {
        gba.cpu.irq_line_at -= base;
    } else {
        gba.cpu.irq_line_at = 0;
    }
    if gba.bus.lw_end >= base {
        gba.bus.lw_end -= base;
    } else {
        gba.bus.lw_end = 0;
        gba.bus.lw_waits = 0;
    }
    if gba.interrupts.stall_to >= base {
        gba.interrupts.stall_from -= core::cmp::min(gba.interrupts.stall_from, base);
        gba.interrupts.stall_to -= base;
    } else {
        gba.interrupts.stall_from = 0;
        gba.interrupts.stall_to = 0;
    }
    // PORT: Nim loops over `addr` of the two fields; unrolled.
    for t in [&mut gba.interrupts.win_open_at, &mut gba.interrupts.win_close_at] {
        if *t != CycleCount::MAX {
            *t = if *t >= base { *t - base } else { 0 };
        }
    }
    if gba.interrupts.pipe_due >= base {
        gba.interrupts.pipe_at -= core::cmp::min(gba.interrupts.pipe_at, base);
        gba.interrupts.pipe_due -= base;
    } else {
        gba.interrupts.pipe_raised = 0;
    }
    if gba.interrupts.pipe2_due >= base {
        gba.interrupts.pipe2_at -= core::cmp::min(gba.interrupts.pipe2_at, base);
        gba.interrupts.pipe2_due -= base;
    } else {
        gba.interrupts.pipe2_raised = 0;
    }
    if gba.storage.is_eeprom() {
        let ep = gba.storage.eeprom();
        if ep.busy_until >= base {
            ep.busy_until -= base;
        } else {
            ep.busy_until = 0;
        }
    }
    base
}

/// PORT: Nim's `gba.cheat_hooks`, six closures over the bus built once and
/// kept on the machine; here a borrow of the machine for one `apply_ram` call.
struct GbaCheatHooks<'a> {
    gba: &'a mut Gba,
}

impl<'a> MemHooks for GbaCheatHooks<'a> {
    fn read8(&mut self, a: u32) -> u8 {
        read_byte_internal(self.gba, a)
    }
    fn read16(&mut self, a: u32) -> u16 {
        read_half_internal(self.gba, a)
    }
    fn read32(&mut self, a: u32) -> u32 {
        read_word_internal(self.gba, a)
    }
    fn write8(&mut self, a: u32, v: u8) {
        write_byte_internal(self.gba, a, v)
    }
    fn write16(&mut self, a: u32, v: u16) {
        write_half_internal(self.gba, a, v)
    }
    fn write32(&mut self, a: u32, v: u32) {
        write_word_internal(self.gba, a, v)
    }
}

pub fn apply_cheats(gba: &mut Gba) {
    if gba.cheats.is_none() || gba.cheats.as_ref().unwrap().cheats.len() == 0 {
        return;
    }
    // PORT: the engine is moved out of the machine for the call (the hooks
    // borrow the whole machine) and put back after it.
    let cheats = gba.cheats.take();
    apply_ram(cheats.as_deref().unwrap(), &mut GbaCheatHooks { gba: &mut *gba });
    gba.cheats = cheats;
}

pub fn refresh_cheat_rom_patches(gba: &mut Gba) {
    if let Some(c) = gba.cheats.as_deref_mut() {
        apply_rom(c, &mut gba.cartridge.rom);
    }
}

pub fn step_frame(gba: &mut Gba) {
    apply_cheats(gba);
    if gba.mp2k_hle && gba.mp2k.is_some() {
        mp2k_frame_poll(gba);
    }
    if gba.mp2k_hle && gba.gs_bon.is_some() {
        gs_frame_poll(gba);
    }
    // The MP2K sound window closes when the setting is off (the frame poll
    // opens it while a driver is published)
    if !gba.mp2k_hle {
        gba.bus.snd_wlen = 0;
    }
    gba.frame_start_cycles = gba.scheduler.cycles;
    let mut steps = FRAME_STEP_LIMIT;
    while gba.ppu.frame == 0 && steps > 0 {
        tick(gba);
        steps -= 1;
    }
    end_frame(gba);
}

/// Nim `method run_until_frame` (an `Emu` override).
pub fn run_until_frame(gba: &mut Gba) {
    step_frame(gba);
}

pub fn handle_input(gba: &mut Gba, input: Input, pressed: bool) {
    handle_input_keypad(gba, input, pressed);
}

/// Nim `method toggle_sync` on GBA (an `Emu` override).
pub fn toggle_sync(gba: &mut Gba) {
    toggle_sync_apu(gba);
}
