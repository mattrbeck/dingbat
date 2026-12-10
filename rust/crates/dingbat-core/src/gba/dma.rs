//! Port of `src/dingbat/gba/dma.nim`.

use super::*;

knob!(DMA_PREEMPT_AFTER_READ: bool = false);
knob!(DMA_STALL_FROM_CPU_STOP: bool = true);
knob!(DMA_IRQ_FROM_BUS_END: bool = true);
knob!(FIFO_IRQ_CREDIT: isize = 1);
knob!(DMA_ROM_BOUNDARY: bool = true);
knob!(DMA_START_DELAY: isize = if IMM_IDLE_GRANT { 2 } else { 3 });
knob!(IMM_NEEDS_EDGE: bool = true);
knob!(HDMA_DROP_BUSY: bool = true);

pub const DMA_SRC_MASK: [u32; 4] = [0x07FFFFFFu32, 0x0FFFFFFFu32, 0x0FFFFFFFu32, 0x0FFFFFFFu32];
// DAD keeps 28 bits on every channel; channels 0-2 DROP gamepak-bus
// destinations at transfer time (run_channel).
pub const DMA_DST_MASK: [u32; 4] = [0x0FFFFFFFu32, 0x0FFFFFFFu32, 0x0FFFFFFFu32, 0x0FFFFFFFu32];
pub const DMA_LEN_MASK: [u16; 4] = [0x3FFFu16, 0x3FFFu16, 0x3FFFu16, 0xFFFFu16];

pub fn dma_addr_delta(ctrl: isize, word_size: isize) -> isize {
    // ctrl: 0=Increment, 1=Decrement, 2=Fixed, 3=IncrementReload
    match ctrl {
        0 | 3 => word_size, // Increment / IncrementReload
        1 => -word_size,    // Decrement
        _ => 0,             // Fixed
    }
}

impl Gba {
    pub fn new_dma(&mut self) -> DMA {
        let _ = self;
        let mut result = DMA { current_priority: 4, ..Default::default() };
        for i in 0..=3usize {
            result.dmasad[i] = 0;
            result.dmadad[i] = 0;
            result.dmacnt_l[i] = 0;
            result.count[i] = 0;
            result.dmacnt_h[i] = DMACNT::default();
            result.src[i] = 0;
            result.dst[i] = 0;
        }
        result
    }

    /// Latch a request; run_pending grants it in priority order.
    #[inline]
    pub fn request(&mut self, channel: isize) {
        self.dma.pending = self.dma.pending | (1isize << channel) as u8;
        self.scheduler.pump_requested = true;
    }

    /// Nim `[]` on DMA.
    pub fn dma_read(&mut self, io_addr: u32) -> u8 {
        let channel = ((io_addr - 0xB0u32) / 12) as isize;
        let reg = ((io_addr - 0xB0u32) % 12) as isize;
        let ci = channel as usize;
        match reg {
            8 | 9 => 0u8,                                  // dmacnt_l is write-only
            10 => read(self.dma.dmacnt_h[ci], 0) & 0xE0u8, // bits 0-4 not readable
            11 => {
                // game_pak (bit 11) not readable for DMA0-2
                let mask = if channel < 3 { 0xF7u8 } else { 0xFFu8 };
                read(self.dma.dmacnt_h[ci], 1) & mask
            }
            _ => self.read_open_bus_value(io_addr),
        }
    }
}

#[inline]
pub fn write_reg_byte(reg: &mut u32, byte_idx: isize, value: u8, mask: u32) {
    let shift = 8 * byte_idx;
    let m = 0xFFu32 << shift as u32;
    *reg = ((*reg & !m) | ((value as u32) << shift as u32)) & mask;
}

#[inline]
pub fn write_reg_byte16(reg: &mut u16, byte_idx: isize, value: u8, mask: u16) {
    let shift = 8 * byte_idx;
    let m = 0xFFu16 << shift as u32;
    *reg = ((*reg & !m) | ((value as u16) << shift as u32)) & mask;
}

impl Gba {
    /// Nim `[]=` on DMA.
    pub fn dma_write(&mut self, io_addr: u32, value: u8) {
        let channel = ((io_addr - 0xB0u32) / 12) as isize;
        let reg = ((io_addr - 0xB0u32) % 12) as isize;
        let ci = channel as usize;
        match reg {
            0 | 1 | 2 | 3 => {
                // dmasad
                write_reg_byte(&mut self.dma.dmasad[ci], reg, value, DMA_SRC_MASK[ci]);
            }
            4 | 5 | 6 | 7 => {
                // dmadad
                write_reg_byte(&mut self.dma.dmadad[ci], reg - 4, value, DMA_DST_MASK[ci]);
            }
            8 | 9 => {
                // dmacnt_l
                write_reg_byte16(&mut self.dma.dmacnt_l[ci], reg - 8, value, DMA_LEN_MASK[ci]);
            }
            10 | 11 => {
                // dmacnt_h
                let enabled = self.dma.dmacnt_h[ci].enable();
                // Byte stores to CNT_H: an upper-byte store also copies its bit 7 into
                // the low byte's bit 7; a low-byte store drops bit 7.
                if self.bus.byte_io_write {
                    if (io_addr & 1) == 1 {
                        let lo = read(self.dma.dmacnt_h[ci], 0);
                        write(&mut self.dma.dmacnt_h[ci], (lo & 0x7Fu8) | (value & 0x80u8), 0);
                    } else {
                        write(&mut self.dma.dmacnt_h[ci], value & 0x7Fu8, 0);
                        return;
                    }
                }
                let timing_before = self.dma.dmacnt_h[ci].start_timing();
                write(&mut self.dma.dmacnt_h[ci], value, (io_addr & 1) as isize);
                if channel == 1 || channel == 2 {
                    self.dma.fifo_chain[ci - 1] = 0;
                }
                if IMM_NEEDS_EDGE {
                    let bit = (1isize << channel) as u8;
                    if !self.dma.dmacnt_h[ci].enable() || !enabled {
                        self.dma.imm_blocked = self.dma.imm_blocked & !bit;
                    } else if self.dma.dmacnt_h[ci].start_timing() == 0 && timing_before != 0 {
                        self.dma.imm_blocked = self.dma.imm_blocked | bit;
                    }
                }
                if self.dma.dmacnt_h[ci].enable() && !enabled {
                    // Addresses are force-aligned to the transfer size.
                    let align = if self.dma.dmacnt_h[ci].xfer_type() != 0 { !3u32 } else { !1u32 };
                    self.dma.src[ci] = self.dma.dmasad[ci] & align;
                    self.dma.dst[ci] = self.dma.dmadad[ci] & align;
                    self.dma.count[ci] = self.dma.dmacnt_l[ci];
                    if self.dma.dmacnt_h[ci].start_timing() == 0 {
                        // Immediate: requests the bus DMA_START_DELAY cycles after the
                        // enable write. Each channel requests at its own imm_due.
                        let due = self.scheduler.cycles + self.bus.cycles as CycleCount + DMA_START_DELAY as CycleCount;
                        self.dma.imm_due[ci] = due;
                        if IMM_IDLE_GRANT {
                            // Another channel armed a moment earlier keeps its own request.
                            if (self.bus.sync_bits & 1) == 0 || self.bus.imm_at < due - DMA_START_DELAY as CycleCount {
                                self.bus.imm_at = due;
                            }
                        }
                        self.bus.sync_bits = self.bus.sync_bits | 1;
                        if IMM_FETCH_WAIT {
                            // fetches leave the fast path while the request is pending
                            self.bus.fetch_key = 0xFFFFFFFFu32;
                        }
                        self.scheduler.schedule(DMA_START_DELAY, etDMA);
                    }
                }
            }
            _ => {
                eprintln!("Unmapped DMA write addr: {} val: {}", hex_str_u8(io_addr as u8, true), value);
            }
        }
    }

    /// Requests the armed immediate channels whose DMA_START_DELAY is up.
    /// `reschedule`: the caller cleared the pending etDMA events. Nim default:
    /// `reschedule = false`.
    pub fn request_immediate(&mut self, reschedule: bool) {
        let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
        let mut later: CycleCount = 0;
        let mut waiting = false;
        for channel in 0..=3isize {
            let ci = channel as usize;
            if self.dma.dmacnt_h[ci].enable()
                && self.dma.dmacnt_h[ci].start_timing() == 0
                && (self.dma.imm_blocked & (1isize << channel) as u8) == 0
            {
                if self.dma.imm_due[ci] <= now {
                    self.request(channel);
                } else if !waiting || self.dma.imm_due[ci] < later {
                    later = self.dma.imm_due[ci];
                    waiting = true;
                }
            }
        }
        if waiting {
            if IMM_IDLE_GRANT {
                self.bus.imm_at = later;
            }
            if reschedule {
                let c = (later - self.scheduler.cycles) as isize;
                self.scheduler.schedule(c, etDMA);
            }
        } else {
            self.bus.sync_bits = self.bus.sync_bits & !1u8;
        }
    }

    /// DMA_CHAIN: at the end of `channel`'s burst, request every armed
    /// immediate channel whose request has come due under it.
    pub fn chain_next(&mut self, channel: isize) -> bool {
        let mut result = false;
        let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
        let mut waiting = false;
        let mut later: CycleCount = 0;
        for ch in 0..=3isize {
            let c = ch as usize;
            if ch != channel
                && self.dma.dmacnt_h[c].enable()
                && self.dma.dmacnt_h[c].start_timing() == 0
                && (self.dma.imm_blocked & (1isize << ch) as u8) == 0
            {
                if self.dma.imm_due[c] <= now {
                    self.request(ch);
                    result = true;
                } else if !waiting || self.dma.imm_due[c] < later {
                    waiting = true;
                    later = self.dma.imm_due[c];
                }
            }
        }
        if result {
            self.dma.chained = true;
            // Their etDMA events are spent; keep one for a channel still to come.
            self.scheduler.clear(etDMA);
            self.bus.sync_bits = self.bus.sync_bits & !4u8;
            self.bus.imm_post = false;
            if waiting {
                if IMM_IDLE_GRANT {
                    self.bus.imm_at = later;
                }
                let c = (later - self.scheduler.cycles) as isize;
                self.scheduler.schedule(c, etDMA);
            } else {
                self.bus.sync_bits = self.bus.sync_bits & !1u8;
            }
        }
        result
    }

    /// DMA_PENDING_CHAIN: at the end of `channel`'s burst, whether run_pending
    /// grants next another request that was already latched when this burst
    /// was granted.
    pub fn grant_follows(&mut self, channel: isize) -> bool {
        let mut p = self.dma.pending & self.dma.pending_at_grant & !((1isize << channel) as u8);
        while p != 0 {
            let ch = p.trailing_zeros() as isize;
            p = p & !((1isize << ch) as u8);
            let c = ch as usize;
            if !self.dma.dmacnt_h[c].enable() {
                continue;
            }
            if (ch == 1 || ch == 2)
                && self.dma.dmacnt_h[c].start_timing() == 3
                && self.apu.dma_channels.sizes[c - 1] >= 16
            {
                continue;
            }
            return true;
        }
        false
    }

    pub fn armed(&mut self, timing: isize) -> bool {
        for channel in 0..=3usize {
            if self.dma.dmacnt_h[channel].enable() && self.dma.dmacnt_h[channel].start_timing() as isize == timing {
                return true;
            }
        }
        false
    }

    #[inline]
    pub fn close_access_window(&mut self) {
        // Not yet: the burst this request starts, and the internal cycles that may
        // run under it, still need the window. The next opcode fetch closes it.
        if (self.bus.sync_bits & 2) != 0 {
            self.bus.window_closing = true;
        }
    }

    pub fn trigger_hdma(&mut self) {
        // Line 159's window stays open for the V-blank DMA behind it.
        if !(self.ppu.vcount == 159 && self.armed(1)) {
            self.close_access_window();
        }
        for channel in 0..=3isize {
            let ci = channel as usize;
            if self.dma.dmacnt_h[ci].enable() && self.dma.dmacnt_h[ci].start_timing() == 2 {
                // HBlank
                // HDMA_DROP_BUSY: a request that finds the channel's own burst still
                // running is lost.
                if HDMA_DROP_BUSY && self.scheduler.cycles < self.dma.busy_until[ci] {
                    continue;
                }
                self.request(channel);
            }
        }
    }

    pub fn trigger_vdma(&mut self) {
        self.close_access_window();
        for channel in 0..=3isize {
            let ci = channel as usize;
            if self.dma.dmacnt_h[ci].enable() && self.dma.dmacnt_h[ci].start_timing() == 1 {
                // VBlank
                self.request(channel);
            }
        }
    }

    /// DMA3 special timing = video capture.
    pub fn trigger_video_capture(&mut self, vcount: u16) {
        if self.dma.dmacnt_h[3].enable() && self.dma.dmacnt_h[3].start_timing() == 3 {
            if vcount == 2 {
                self.dma.video_active = true;
            }
            if self.dma.video_active {
                if vcount >= 2 && vcount < 162 {
                    // Each line reloads src from SAD.
                    let align = if self.dma.dmacnt_h[3].xfer_type() != 0 { !3u32 } else { !1u32 };
                    self.dma.src[3] = self.dma.dmasad[3] & align;
                    self.request(3);
                } else if vcount == 162 {
                    self.dma.video_active = false;
                    self.dma.dmacnt_h[3].set_enable(false);
                }
            }
        } else {
            self.dma.video_active = false;
        }
    }

    pub fn trigger_fifo(&mut self, fifo_channel: isize) {
        let ch = fifo_channel + 1;
        let c = ch as usize;
        let f = fifo_channel as usize;
        if self.dma.dmacnt_h[c].enable() && self.dma.dmacnt_h[c].start_timing() == 3 {
            // Special
            // FIFO_DROP_BUSY: a refill request that finds the channel's own burst
            // still holding the bus is lost.
            if FIFO_DROP_BUSY {
                let now = self.scheduler.cycles;
                if FIFO_CART_CHAIN_LATE {
                    if now == self.dma.busy_until[c]
                        && self.dma.fifo_chain[f] == 0
                        && self.bus.fetch_page - 0x8 <= 5
                        && !self.bus.prefetch_on
                        && !self.cpu.halted()
                    {
                        self.dma.fifo_chain[f] = 3;
                        self.request(ch);
                        return;
                    }
                }
                if now < self.dma.busy_until[c] {
                    // FIFO_HANDBACK_CHAIN: one landing in the burst's last cycle, the
                    // hand-back, takes the next burst's first read there
                    if FIFO_HANDBACK_CHAIN {
                        if now + 1 == self.dma.busy_until[c] && self.dma.fifo_chain[f] == 0 {
                            self.dma.fifo_chain[f] = 1;
                            self.request(ch);
                        }
                    }
                    return;
                }
                // FIFO_CHAIN_GOES_ON: one landing as that hand-back read ends keeps the
                // bus for the rest of its burst
                if FIFO_CHAIN_GOES_ON {
                    if now == self.dma.busy_until[c] && self.dma.fifo_chain[f] == 2 {
                        self.dma.fifo_chain[f] = 4;
                    }
                }
            }
            self.request(ch);
        }
    }

    /// Whether sound FIFO f's refill request can land on cycle `at`.
    pub fn fifo_request_due(&mut self, f: isize, at: CycleCount) -> bool {
        let kind = if f == 0 { etFifoARequest } else { etFifoBRequest };
        for ev in self.scheduler.pending() {
            if ev.kind == kind && ev.cycles == at {
                return true;
            }
        }
        let cnt = self.apu.soundcnt_h;
        let tn = (if f == 0 { cnt.dma_sound_a_timer() } else { cnt.dma_sound_b_timer() }) as isize;
        let t = tn as usize;
        if !self.timer.tmcnt[t].enable() || self.timer.tmcnt[t].cascade() {
            return false;
        }
        let ovf = at - FIFO_DMA_REQUEST_DELAY as CycleCount;
        let next = self.scheduler.pending_at(TIMER_EVENT_TYPES[t]);
        if next == CycleCount::MAX || ovf < next {
            return false;
        }
        let period = TIMER_PERIODS[self.timer.tmcnt[t].frequency() as usize] * (0x10000 - self.timer.tmd[t] as isize);
        (ovf - next) % period as CycleCount == 0
    }

    /// Dispatch the events due by the burst's cycle, as preempt_point does
    pub fn fifo_drain(&mut self) {
        self.apu_catchup_all();
        let next_step = self.apu_next_step();
        if self.scheduler.cycles + self.bus.cycles as CycleCount >= core::cmp::min(self.scheduler.next_event, next_step)
        {
            let inside = self.bus.in_catch_up;
            self.catch_up();
            self.bus.in_catch_up = inside;
        }
    }

    /// FIFO_CHAIN_GOES_ON, at a sound-FIFO burst's hand-back cycle.
    pub fn fifo_handback_read(&mut self, channel: isize, delta_source: isize) -> bool {
        let f = (channel - 1) as usize;
        let ci = channel as usize;
        let bit = (1isize << channel) as u8;
        let h = self.scheduler.cycles + self.bus.cycles as CycleCount;
        if self.dma.fifo_chain[f] != 0 || !self.fifo_request_due(channel - 1, h) {
            return false;
        }
        self.dma.busy_until[ci] = h + 1;
        self.fifo_drain();
        if (self.dma.pending & bit) == 0 || self.dma.fifo_chain[f] != 1 {
            return false;
        }
        self.dma.pending = self.dma.pending & !bit;
        let a = self.dma.src[ci];
        self.dma.latch[ci] = self.read_word(a);
        if self.bus.sd_tw_active {
            let a = self.dma.src[ci];
            let w = self.dma.latch[ci];
            self.dma.latch[ci] = self.sd_tw_word(a, w);
        }
        self.bus.dma_open_bus = self.dma.latch[ci];
        self.dma.src[ci] = (self.dma.src[ci] as isize + delta_source) as u32;
        self.dma.fifo_chain[f] = 2;
        let e = self.scheduler.cycles + self.bus.cycles as CycleCount;
        self.dma.busy_until[ci] = e;
        if !self.fifo_request_due(channel - 1, e) {
            return false;
        }
        self.fifo_drain();
        if (self.dma.pending & bit) == 0 || self.dma.fifo_chain[f] != 4 {
            return false;
        }
        self.dma.pending = self.dma.pending & !bit;
        self.dma.fifo_chain[f] = 0;
        self.dma.busy_until[ci] = CycleCount::MAX;
        true
    }

    pub fn run_channel(&mut self, channel: isize, nested: bool) {
        let ci = channel as usize;
        let start_timing = self.dma.dmacnt_h[ci].start_timing() as isize;
        let source_control = self.dma.dmacnt_h[ci].source_control() as isize;
        let dest_control = self.dma.dmacnt_h[ci].dest_control() as isize;
        let mut word_size: isize = 2isize << self.dma.dmacnt_h[ci].xfer_type() as u32; // 2 or 4
        let mut len = self.dma.count[ci] as isize;
        if len == 0 {
            len = DMA_LEN_MASK[ci] as isize + 1;
        }
        let mut dest_ctrl = dest_control;

        if source_control == 3 {
            // IncrementReload - prohibited
            eprintln!("Prohibited source address control");
        }

        if start_timing == 3 {
            // Special
            if channel == 1 || channel == 2 {
                // FIFO
                len = 4;
                word_size = 4;
                dest_ctrl = 2; // Fixed
            } else if channel == 3 {
                // video capture: programmed length/size, one burst per line
            } else {
                eprintln!("Prohibited special dma");
            }
        }

        // A gamepak ROM source gives successive data whatever the source control
        // bits say; the burst's own address (`ctl_src`) still moves as programmed.
        let src_page = bits_range(self.dma.src[ci], 24, 27);
        let src_in_rom = src_page >= 0x8 && src_page <= 0xD;
        let delta_source = if src_in_rom { word_size } else { dma_addr_delta(source_control, word_size) };
        let delta_ctl = dma_addr_delta(source_control, word_size);
        let delta_dest = dma_addr_delta(dest_ctrl, word_size);

        // PORT: dropped when defined(itrace), when defined(pftrace),
        // when defined(dmacount), when defined(hdmalog)
        // Handlers and catch-up run an event at its own cycle, so this is the
        // cycle the burst was requested at (read_open_bus_value).
        self.bus.dma_request_at =
            if self.bus.dma_deferred { self.bus.dma_deferred_from } else { self.scheduler.cycles };
        // FIFO_OBUS_TAKEOVER: a sound-FIFO request takes the bus a cycle before its
        // event (defer_fifo_request)
        if FIFO_OBUS_TAKEOVER {
            if start_timing == 3 && (channel == 1 || channel == 2) {
                self.bus.dma_request_at -= 1;
            }
        }
        self.bus.dma_deferred = false;
        self.bus.dma_has_run = true;
        self.dma_bursts += 1;
        if WL_QUIET_EVENTS {
            self.wl_unsafe = true;
        }
        if DMA_READS_CPU_BUS {
            // A load that began after the request came second: the burst went first
            self.bus.dma_bus_req = if start_timing == 0 && IMM_IDLE_GRANT {
                core::cmp::min(self.bus.dma_request_at, self.bus.imm_at)
            } else {
                self.bus.dma_request_at
            };
            if DMA_SEES_REFILL_FETCH {
                self.bus.dma_bus_tail =
                    if nested || self.bus.in_catch_up { 0 } else { self.scheduler.tick_left as isize };
            }
            // and one the CPU has moved on from is not on the bus
            if !nested
                && self.bus.load_size != 0
                && self.scheduler.cycles + self.bus.cycles as CycleCount > self.bus.load_end + 1
            {
                self.bus.load_size = 0;
            }
        }
        // The cycle the ROM bus changes hands, before burst cycles are charged.
        self.bus.dma_grant_now =
            self.scheduler.cycles + self.bus.cycles as CycleCount - (2 - DMA_LEAD_CYCLES) as CycleCount;
        self.bus.dma_first_rom = true;

        // CPU->DMA bus hand-off cost. A channel that preempts another mid-burst
        // pays nothing. FIFO_HANDBACK_CHAIN's read and the rest of its burst start
        // with the bus already the DMA's.
        let fifo_burst = start_timing == 3 && (channel == 1 || channel == 2);
        let chain_read = FIFO_HANDBACK_CHAIN && fifo_burst && matches!(self.dma.fifo_chain[ci - 1], 1u8 | 3u8);
        let resumed = FIFO_HANDBACK_CHAIN && fifo_burst && matches!(self.dma.fifo_chain[ci - 1], 2u8 | 4u8);
        if !nested {
            if self.dma.chained {
                self.dma.chained = false;
            } else if !(chain_read || resumed) {
                self.add_cycles(DMA_LEAD_CYCLES);
            }
        }

        self.bus.dma_active = true;
        self.dma.busy_until[ci] = CycleCount::MAX;
        if DMA_READS_CPU_BUS {
            // A nested burst finds the outer one's word on the bus, and so does one
            // that follows another with the CPU kept off the bus between them
            // (DMA_BUS_BACK_TO_BACK) or halted since (DMA_BUS_WHILE_HALTED)
            if !nested {
                self.bus.dma_bus_fresh = !((DMA_BUS_BACK_TO_BACK || DMA_BUS_WHILE_HALTED) && self.bus.dma_bus_kept);
            }
        }
        // start both burst trackers cold, but for a read chained onto the burst
        // before, which never let go of the bus (FIFO_HANDBACK_CHAIN)
        if chain_read {
            self.bus.rom_next_addr = self.dma.fifo_rom_next[ci - 1];
            self.bus.rom_next_addr2 = 1;
        } else {
            self.bus.rom_next_addr = 1;
            self.bus.rom_next_addr2 = 1;
        }
        self.bus.rom_skew = 0;
        self.bus.rom_skew2 = 0;

        // Drain events mid-burst only when a higher-priority channel is armed on
        // a hardware trigger; otherwise they dispatch after the burst.
        let mut preemptible = false;
        for ch2 in 0..channel {
            let c2 = ch2 as usize;
            if self.dma.dmacnt_h[c2].enable() && self.dma.dmacnt_h[c2].start_timing() != 0 {
                preemptible = true;
                break;
            }
        }

        // PORT: computed whatever DMA_READS_CPU_BUS says (Nim declares it under
        // `when DMA_READS_CPU_BUS`); a pure read, used only under that knob.
        let touches_iwram = bits_range(self.dma.src[ci], 24, 27) == 3 || bits_range(self.dma.dst[ci], 24, 27) == 3;
        let mut ctl_src = self.dma.src[ci];
        let mut src_break = false; // the read before was of a block's last unit
        let mut first_xfer: isize = 0;
        if FIFO_HANDBACK_CHAIN {
            if chain_read {
                // The next burst's first read, on the bus the last one kept; its write
                // waits for the FIFO's next request
                let a = self.dma.src[ci];
                self.dma.latch[ci] = self.read_word(a);
                if self.bus.sd_tw_active {
                    let a = self.dma.src[ci];
                    let w = self.dma.latch[ci];
                    self.dma.latch[ci] = self.sd_tw_word(a, w);
                }
                self.bus.dma_open_bus = self.dma.latch[ci];
                self.dma.src[ci] = (self.dma.src[ci] as isize + delta_source) as u32;
                self.dma.fifo_chain[ci - 1] = 2;
                self.dma.busy_until[ci] = self.scheduler.cycles + self.bus.cycles as CycleCount;
                return;
            }
            if resumed {
                // The word read in that hand-back goes first: its write alone
                // PORT: read whatever FIFO_HELD_WORD_LOST says (Nim: under `when`);
                // a pure read, used only under that knob.
                let kept = self.apu.dma_channels.sizes[ci - 1];
                let d = self.dma.dst[ci];
                let l = self.dma.latch[ci];
                self.write_word(d, l);
                if FIFO_HELD_WORD_LOST {
                    self.apu.dma_channels.sizes[ci - 1] = kept;
                }
                if FIFO_LEVEL_AT_OVERFLOW {
                    self.dma.fifo_word_at[ci - 1][0] = self.scheduler.cycles + self.bus.cycles as CycleCount;
                }
                self.dma.dst[ci] = (self.dma.dst[ci] as isize + delta_dest) as u32;
                self.dma.fifo_chain[ci - 1] = 0;
                first_xfer = 1;
            }
        }
        // PORT: `goes_on` / `went_on` are declared before the two templates
        // (Nim: after them) so the macros below can name `went_on`.
        let mut goes_on = true;
        let mut went_on = false;

        // Nim `template preempt_point()`: handlers only latch requests, so a
        // higher-priority channel is granted here and runs nested via run_pending
        // while this loop's locals hold our progress.
        macro_rules! preempt_point {
            () => {
                if preemptible {
                    // The PSG waveform deadlines are not in evbuf but must gate the
                    // drain, or scheduler.cycles lags and schedule() anchors early.
                    self.apu_catchup_all();
                    let next_step = self.apu_next_step();
                    if self.scheduler.cycles + self.bus.cycles as CycleCount
                        >= core::cmp::min(self.scheduler.next_event, next_step)
                    {
                        self.catch_up();
                    }
                    if self.dma.pending != 0 {
                        self.run_pending();
                    }
                }
            };
        }

        // Nim `template transfers(stamp: static bool)`: FIFO_LEVEL_AT_OVERFLOW
        // stamps each word a sound-FIFO burst writes.
        macro_rules! transfers {
            ($stamp:expr) => {
                for xfer in first_xfer..len {
                    if !DMA_PREEMPT_AFTER_READ {
                        preempt_point!();
                    }
                    // A source that started in the gamepak and has moved out of it reads
                    // the memory its own address names
                    let ctl_region = bits_range(ctl_src, 24, 27);
                    let ctl_in_rom = ctl_region >= 0x8 && ctl_region <= 0xD && ctl_src < 0x10000000u32;
                    let src_addr = if src_in_rom && !ctl_in_rom { ctl_src } else { self.dma.src[ci] };
                    if src_break {
                        if self.bus.rom_next_addr == src_addr {
                            self.bus.rom_next_addr = 1;
                        } else if self.bus.rom_next_addr2 == src_addr {
                            self.bus.rom_next_addr2 = 1;
                        }
                    }
                    src_break =
                        DMA_ROM_BOUNDARY && ctl_in_rom && (ctl_src & 0x1FFFFu32) >= (0x20000 - word_size) as u32;
                    ctl_src = (ctl_src as isize + delta_ctl) as u32;
                    let src_region = bits_range(src_addr, 24, 27);
                    let src_accessible = src_region != 0x0 && src_region != 0x1 && src_addr < 0x10000000u32;
                    // Only DMA3 can write the gamepak bus; channels 0-2 drop such writes
                    let dst_writable = channel == 3 || self.dma.dst[ci] < 0x08000000u32;
                    // A source the DMA cannot read still costs its read cycle; the
                    // latch keeps its value.
                    if !src_accessible {
                        self.add_cycles(1);
                    }
                    if word_size == 4 {
                        if src_accessible {
                            self.dma.latch[ci] = self.read_word(src_addr);
                            if src_region >= 0x8 && src_region <= 0xD && self.bus.rom_skew != 0 {
                                // the cartridge's count is not at this address
                                let a = src_addr + self.bus.rom_skew;
                                self.dma.latch[ci] = self.read_word_internal(a);
                            }
                            if self.bus.sd_tw_active && start_timing == 3 {
                                // a sound FIFO DMA during an HLE SoundDriverMain pass
                                let w = self.dma.latch[ci];
                                self.dma.latch[ci] = self.sd_tw_word(src_addr, w);
                            }
                        }
                        if DMA_PREEMPT_AFTER_READ {
                            preempt_point!();
                        }
                        // a burst gone on writes on the FIFO's level of its cycle
                        if $stamp && FIFO_CHAIN_GOES_ON {
                            if went_on {
                                self.fifo_drain();
                            }
                        }
                        if dst_writable {
                            let d = self.dma.dst[ci];
                            let l = self.dma.latch[ci];
                            self.write_word(d, l);
                        }
                        if $stamp {
                            self.dma.fifo_word_at[ci - 1][xfer as usize] =
                                self.scheduler.cycles + self.bus.cycles as CycleCount;
                        }
                    } else {
                        if src_accessible {
                            let mut half = self.read_half(src_addr) as u32;
                            if src_region >= 0x8 && src_region <= 0xD && self.bus.rom_skew != 0 {
                                let a = src_addr + self.bus.rom_skew;
                                half = self.read_half_internal(a) as u32;
                            }
                            self.dma.latch[ci] = half | (half << 16);
                        }
                        if DMA_PREEMPT_AFTER_READ {
                            preempt_point!();
                        }
                        if dst_writable {
                            // The whole latch is driven; the store takes the half the
                            // destination's address bit 1 names.
                            let d = self.dma.dst[ci];
                            let v = (self.dma.latch[ci] >> ((self.dma.dst[ci] & 2) * 8)) as u16;
                            self.write_half(d, v);
                        }
                    }
                    // The moved word stays on the data bus for open-bus reads.
                    self.bus.dma_open_bus = self.dma.latch[ci];
                    if DMA_READS_CPU_BUS {
                        self.bus.dma_bus_fresh = false;
                        if touches_iwram {
                            self.bus.iwram_latch = self.dma.latch[ci];
                        }
                    }
                    self.dma.src[ci] = (self.dma.src[ci] as isize + delta_source) as u32;
                    self.dma.dst[ci] = (self.dma.dst[ci] as isize + delta_dest) as u32;
                }
            };
        }

        while goes_on {
            goes_on = false;
            if FIFO_LEVEL_AT_OVERFLOW {
                if fifo_burst {
                    transfers!(true);
                } else {
                    transfers!(false);
                }
            } else {
                transfers!(false);
            }
            if FIFO_CHAIN_GOES_ON {
                if fifo_burst && !nested && self.fifo_handback_read(channel, delta_source) {
                    // the read's write, then the other three, with no hand-back between
                    let d = self.dma.dst[ci];
                    let l = self.dma.latch[ci];
                    self.write_word(d, l);
                    if FIFO_LEVEL_AT_OVERFLOW {
                        self.dma.fifo_word_at[ci - 1][0] = self.scheduler.cycles + self.bus.cycles as CycleCount;
                    }
                    self.dma.dst[ci] = (self.dma.dst[ci] as isize + delta_dest) as u32;
                    first_xfer = 1;
                    goes_on = true;
                    went_on = true;
                }
            }
        }

        if FIFO_HANDBACK_CHAIN {
            if fifo_burst {
                self.dma.fifo_rom_next[ci - 1] = self.bus.rom_next_addr;
            }
        }

        if !nested && DMA_LEAD_CYCLES < 2 {
            if !(DMA_CHAIN && self.chain_next(channel)) {
                if DMA_PENDING_CHAIN && self.grant_follows(channel) {
                    self.dma.chained = true;
                } else {
                    self.add_cycles(2 - DMA_LEAD_CYCLES); // the hand-back
                }
            }
        }
        self.dma.busy_until[ci] = self.scheduler.cycles + self.bus.cycles as CycleCount;

        if start_timing == 3 && (channel == 1 || channel == 2) {
            self.dma.fifo_xfer_cycle[ci] = self.scheduler.cycles as i64;
        }

        if dest_ctrl == 3 {
            // IncrementReload
            self.dma.dst[ci] = self.dma.dmadad[ci];
        }

        if !self.dma.dmacnt_h[ci].repeat() || start_timing == 0 {
            // not (repeat && not Immediate)
            self.dma.dmacnt_h[ci].set_enable(false);
        } else {
            // Repeat reloads the count from DMACNT_L.
            self.dma.count[ci] = self.dma.dmacnt_l[ci];
        }

        if self.dma.dmacnt_h[ci].irq_enable() {
            let bit = IRQ_DMA_BIT_BASE + channel;
            let was_set = (self.interrupts.reg_if.0 & (1u16 << bit as u32)) != 0;
            self.set_interrupt_flag(bit);
            if DMA_IRQ_FROM_BUS_END {
                // run_pending books the check from where the burst let go of the bus
                // when the CPU was running under it; anything else books it here.
                if nested || self.cpu.halted() {
                    self.schedule_raise_check(was_set, IRQ_SYNC_DELAY);
                } else {
                    self.dma.irq_after_burst = true;
                    self.dma.irq_was_set = was_set;
                }
            } else {
                self.schedule_raise_check(was_set, IRQ_SYNC_DELAY);
            }
        }
    }

    /// Arbitration pump: grants latched requests in priority order (channel 0
    /// highest).
    pub fn run_pending(&mut self) {
        // DMA_BUS_BACK_TO_BACK: a burst this loop ran kept the CPU off the bus
        // until the next grant here
        let mut bus_driven = false;
        while self.dma.pending != 0 {
            let ch = self.dma.pending.trailing_zeros() as isize;
            if ch >= self.dma.current_priority {
                break; // waits for the equal/higher-priority burst in progress
            }
            let c = ch as usize;
            self.dma.pending = self.dma.pending & !((1isize << ch) as u8);
            // FIFO_DMA_WINDOW: a sound FIFO's grant closes the window its request
            // was made in at the CPU's next internal cycles
            let fifo_window =
                (self.bus.sync_bits & 16) != 0 && (ch == 1 || ch == 2) && self.dma.dmacnt_h[c].start_timing() == 3;
            if fifo_window {
                self.bus.sync_bits = self.bus.sync_bits | 32;
            }
            // A burst between request and grant may have rewritten this channel's CNT_H.
            if !self.dma.dmacnt_h[c].enable() {
                continue;
            }
            // FIFO_GRANT_RECHECK (refuted, off): a request is granted as made.
            if FIFO_GRANT_RECHECK && (ch == 1 || ch == 2) && self.dma.dmacnt_h[c].start_timing() == 3 {
                if self.apu.dma_channels.sizes[c - 1] >= 16 {
                    // a hand-back read not granted at once is not taken later
                    if matches!(self.dma.fifo_chain[c - 1], 1u8 | 3u8) {
                        self.dma.fifo_chain[c - 1] = 0;
                    }
                    continue;
                }
            }
            let saved = self.dma.current_priority;
            self.dma.current_priority = ch;
            let granted_at = self.scheduler.cycles + self.bus.cycles as CycleCount;
            // FIFO_IRQ_CREDIT: a sound-FIFO burst's completion interrupt
            let fifo_irq_credit_kind = (ch == 1 || ch == 2) && self.dma.dmacnt_h[c].start_timing() == 3;
            let fifo_irq_credit = if fifo_irq_credit_kind { FIFO_IRQ_CREDIT } else { 0 };
            // FIFO_CART_CHAIN_LATE: a hand-back read granted after the CPU's gamepak
            // fetch on its cycle was charged came before that fetch on the bus
            let late_chain = FIFO_CART_CHAIN_LATE && (ch == 1 || ch == 2) && self.dma.fifo_chain[c - 1] == 3;
            let late_next = self.bus.rom_next_addr;
            let late_free = self.bus.rom_free_since;
            if DMA_KEEPS_PREFETCH {
                if saved == 4 {
                    self.rom_cool();
                }
            }
            // PORT: Nim declares these two under `when DMA_KEEPS_PREFETCH`; pure
            // reads, used only under that knob.
            let cpu_stream = self.bus.rom_next_addr;
            let cpu_free = self.bus.rom_free_since;
            if DMA_BUS_BACK_TO_BACK || DMA_BUS_WHILE_HALTED {
                // ... or nothing has used the bus since the last burst, the CPU
                // having stayed halted (DMA_BUS_WHILE_HALTED)
                self.bus.dma_bus_kept = (DMA_BUS_BACK_TO_BACK && bus_driven)
                    || (DMA_BUS_WHILE_HALTED && saved == 4 && self.bus.dma_bus_left && self.cpu.halted());
                bus_driven = true;
            }
            if DMA_PENDING_CHAIN {
                if saved == 4 {
                    self.dma.pending_at_grant = self.dma.pending;
                }
            }
            // FIFO_IRQ_PF_EXTRA: a FIFO burst's end interrupt with the CPU fetching
            // from the gamepak through the prefetcher
            let mut pf_extra = if fifo_irq_credit_kind
                && saved == 4
                && self.bus.prefetch_on
                && self.bus.fetch_page - 0x8 <= 5
                && !self.cpu.halted()
            {
                FIFO_IRQ_PF_EXTRA
            } else {
                0
            };
            let own_end = self.dma.busy_until[c]; // this channel's burst before
            self.run_channel(ch, saved < 4);
            if DMA_BUS_WHILE_HALTED {
                if saved == 4 {
                    self.bus.dma_bus_left = self.cpu.halted();
                }
            }
            self.dma.current_priority = saved;
            // PF_WAIT_UNDER_BURST: the CPU was waiting on the prefetcher for an
            // opcode when the burst took the bus.
            let mut pf_left: isize = 0;
            let mut pf_early: isize = 0; // the stopped cycle the CPU has back
            if PF_WAIT_UNDER_BURST {
                if saved == 4
                && !self.cpu.halted()
                && self.bus.prefetch_on
                && fifo_irq_credit_kind
                && self.bus.dma_first_rom
                && self.bus.pf_wait_from <= granted_at
                && self.bus.pf_wait_to >= granted_at
                // granted in internal cycles, the CPU waits on no opcode
                && self.bus.idle_until <= granted_at
                {
                    let rest = (self.bus.pf_wait_to - granted_at) as isize;
                    // The wait runs under the burst only as far as the burst lasts,
                    // and only cycles still on the CPU's clock can be given back.
                    let held = (self.scheduler.cycles + self.bus.cycles as CycleCount - granted_at) as isize;
                    if self.bus.pf_wait_from + 1 >= granted_at {
                        let mut back = core::cmp::min(rest, held);
                        if self.bus.pf_wait_from + 1 == granted_at && rest < held {
                            // stopped there: the cycle back, and FIFO_IRQ_PF_EXTRA's
                            // exception (its request-cycle phase)
                            back += 1;
                            pf_extra = 0;
                            pf_early = 1;
                        }
                        back = core::cmp::min(back, core::cmp::max(self.bus.cycles, 0));
                        pf_left = -back;
                    }
                    // PORT: dropped when defined(itrace)
                }
            }
            if DMA_STALLS_IRQ_SYNC {
                // The CPU's interrupt synchroniser runs on the CPU's clock, which
                // stops while a DMA has the bus. A halted CPU's wake is cpu.nim's.
                if saved == 4 && !self.cpu.halted() {
                    // where the burst let go of the bus, before cycles the CPU ran under
                    // it are taken back out below
                    let burst_end = self.scheduler.cycles + self.bus.cycles as CycleCount;
                    let mut held = burst_end - granted_at;
                    // When the CPU stopped and started again, if not as the burst did
                    let mut cpu_back: CycleCount = 0;
                    let mut cpu_ran = false;
                    if DMA_ACCESS_WINDOW {
                        if (self.bus.sync_bits & 2) != 0 || fifo_window {
                            if self.bus.idle_until > granted_at
                                || (self.bus.dma_idle_edge && self.bus.idle_until == granted_at)
                            {
                                // Granted inside a run of internal cycles: the rest of them ran
                                // under the burst (bus.idle_window).
                                let free = core::cmp::min(
                                    held,
                                    core::cmp::max(self.bus.idle_until - granted_at, 1 as CycleCount),
                                );
                                self.bus.cycles -= free as isize;
                                held -= free;
                                self.bus.dma_held = 0;
                            } else if FIFO_BACK_TO_BACK_HELD
                                && fifo_irq_credit_kind
                                && granted_at <= self.bus.dma_end_at + 1
                                && own_end == self.bus.dma_end_at
                            {
                                // FIFO_BACK_TO_BACK_HELD: what the CPU waits on is unchanged
                                if self.bus.dma_held > 0 {
                                    self.bus.dma_held += held as isize;
                                }
                            } else {
                                self.bus.dma_held = if self.bus.dma_before_access { 0 } else { held as isize };
                            }
                            self.bus.dma_end_at = self.scheduler.cycles + self.bus.cycles as CycleCount;
                        } else if IMM_IDLE_GRANT
                            && self.dma.dmacnt_h[c].start_timing() == 0
                            && self.bus.imm_idle_from <= granted_at
                            && granted_at < self.bus.imm_idle_until
                        {
                            // An immediate burst granted inside internal cycles: they ran
                            // under it, and the CPU was stopped only from their end.
                            let free = core::cmp::min(held, self.bus.imm_idle_until - granted_at);
                            cpu_back = self.scheduler.cycles + self.bus.cycles as CycleCount;
                            cpu_ran = true;
                            self.bus.cycles -= free as isize;
                            held -= free;
                        }
                    }
                    // One raised under the burst counts from its end (raise_synced): the
                    // synchroniser starts again with the CPU.
                    self.interrupts.stall_to = if cpu_ran {
                        cpu_back
                    } else {
                        self.scheduler.cycles + self.bus.cycles as CycleCount - pf_early as CycleCount
                    };
                    self.interrupts.stall_from = self.interrupts.stall_to - held;
                    // A recognition due before the CPU stopped is not held back.
                    let stall_start = if DMA_STALL_FROM_CPU_STOP { self.interrupts.stall_from } else { granted_at };
                    self.interrupts.stall_pushed = self.scheduler.delay_pending(etInterrupts, stall_start, held);
                    if self.interrupts.pipe_raised != 0 && self.interrupts.pipe_at >= stall_start {
                        // Raised under this burst and drained at a transfer boundary before
                        // this span was known: count it from the burst's end instead.
                        let due = core::cmp::max(
                            self.interrupts.pipe_at + IRQ_SYNC_DELAY as CycleCount,
                            self.interrupts.stall_to + (IRQ_SYNC_DELAY - UNDER_BURST_CREDIT) as CycleCount,
                        );
                        self.interrupts.pipe_due = due;
                        let d = if due > self.scheduler.cycles { (due - self.scheduler.cycles) as isize } else { 0 };
                        self.schedule_interrupt_check(d);
                    } else if self.interrupts.pipe_raised != 0 && self.interrupts.pipe_due > stall_start {
                        self.interrupts.pipe_due += held;
                    }
                    if self.interrupts.pipe_raised != 0
                        && self.scheduler.pending_at(etInterrupts) > self.interrupts.pipe_due
                    {
                        // The raise's own check was drained inside the burst
                        // (preempt_point), leaving delay_pending nothing to move.
                        let d = if self.interrupts.pipe_due > self.scheduler.cycles {
                            (self.interrupts.pipe_due - self.scheduler.cycles) as isize
                        } else {
                            0
                        };
                        self.schedule_interrupt_check(d);
                    }
                    if DMA_IRQ_FROM_BUS_END {
                        if self.dma.irq_after_burst {
                            self.dma.irq_after_burst = false;
                            let ahead = if burst_end > self.scheduler.cycles {
                                (burst_end - self.scheduler.cycles) as isize
                            } else {
                                0
                            };
                            let was_set = self.dma.irq_was_set;
                            self.schedule_raise_check(was_set, ahead + pf_extra + IRQ_SYNC_DELAY - fifo_irq_credit);
                        }
                    }
                }
            }
            if DMA_IRQ_FROM_BUS_END {
                if self.dma.irq_after_burst {
                    self.dma.irq_after_burst = false;
                    let was_set = self.dma.irq_was_set;
                    self.schedule_raise_check(was_set, IRQ_SYNC_DELAY - fifo_irq_credit);
                }
            }
            if PF_WAIT_UNDER_BURST {
                if pf_left != 0 {
                    self.bus.cycles += pf_left;
                }
                self.bus.pf_wait_to = 0;
            }
            if saved == 4 {
                self.bus.dma_stall_total += (self.scheduler.cycles + self.bus.cycles as CycleCount - granted_at) as i64;
            }
            // The CPU (or a paused outer burst) resumes with a nonsequential access.
            self.bus.dma_active = saved < 4;
            // PORT: dropped when defined(itrace), when defined(pftrace)
            self.bus.rom_next_addr = 1;
            self.bus.rom_next_addr2 = 1;
            if late_chain {
                // ... so the CPU's stream goes on behind it
                self.bus.rom_next_addr = late_next;
                self.bus.rom_free_since =
                    late_free + (self.scheduler.cycles + self.bus.cycles as CycleCount - granted_at);
            }
            if DMA_KEEPS_PREFETCH {
                if saved == 4 && self.bus.prefetch_on && self.bus.dma_first_rom && cpu_stream != 1 {
                    self.bus.rom_next_addr = cpu_stream;
                    self.bus.rom_free_since = cpu_free;
                }
            }
        }
        self.bus.dma_before_access = false;
        self.bus.dma_idle_edge = false;
    }
}
