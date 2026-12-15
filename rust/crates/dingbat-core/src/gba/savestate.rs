//! Port of `src/dingbat/gba/savestate.nim`: GBA save-state serialization.
//! The payload must stay byte-identical to the Nim core's.

use super::*;

pub const GBA_SEC_CPU: u8 = 0xC1u8;
pub const GBA_SEC_BUS: u8 = 0xC2u8;
pub const GBA_SEC_SCHED: u8 = 0xC3u8;
pub const GBA_SEC_IRQ: u8 = 0xC4u8;
pub const GBA_SEC_MMIO: u8 = 0xC5u8;
pub const GBA_SEC_KEYPAD: u8 = 0xC6u8;
pub const GBA_SEC_TIMER: u8 = 0xC7u8;
pub const GBA_SEC_SERIAL: u8 = 0xC8u8;
pub const GBA_SEC_DMA: u8 = 0xC9u8;
pub const GBA_SEC_GPIO: u8 = 0xCAu8;
pub const GBA_SEC_PPU: u8 = 0xCBu8;
pub const GBA_SEC_APU: u8 = 0xCCu8;
pub const GBA_SEC_STORAGE: u8 = 0xCDu8;
pub const GBA_SEC_INFLIGHT: u8 = 0xCEu8; // rev 9
pub const GBA_SEC_PSG: u8 = 0xD0u8; // rev 10, last before END
pub const GBA_SEC_END: u8 = 0xCFu8;

/// A refusal of no particular kind (`state_error`'s is Corrupt).
fn new_state_error(msg: &str) -> StateError {
    StateError { msg: msg.to_string(), kind: StateRejectKind::None }
}

// ---- CPU ----

impl Gba {
    pub fn save_cpu_state(&self, w: &mut Writer) {
        let cpu = &self.cpu;
        w.write_tag(GBA_SEC_CPU);
        for i in 0..16usize {
            w.write_u32(cpu.r[i]);
        }
        w.write_u32(cpu.cpsr.0);
        w.write_u32(cpu.spsr.0);
        for bank in 0..6usize {
            for reg in 0..7usize {
                w.write_u32(cpu.reg_banks[bank][reg]);
            }
        }
        for bank in 0..6usize {
            w.write_u32(cpu.spsr_banks[bank]);
        }
        w.write_u32(cpu.pipeline.buffer[0]);
        w.write_u32(cpu.pipeline.buffer[1]);
        w.write_u8(cpu.pipeline.pos as u8);
        w.write_u8(cpu.pipeline.size as u8);
        w.write_bool(cpu.halted());
        w.write_bool(cpu.stopped);
        w.write_bool(cpu.intr_wait_active());
        w.write_u16(cpu.intr_wait_mask);
        w.write_u32(cpu.intr_wait_resume_addr);
        w.write_bool(cpu.halt_wake());
        w.write_u32(cpu.halt_resume_charge() as u32);
        w.write_u32(cpu.halt_resume_addr);
        w.write_bool(cpu.halt_resume_pop); // v5
    }

    pub fn load_cpu_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_CPU)?;
        let cpu = &mut self.cpu;
        for i in 0..16usize {
            cpu.r[i] = r.read_u32()?;
        }
        cpu.cpsr = PSR(r.read_u32()?);
        cpu.spsr = PSR(r.read_u32()?);
        for bank in 0..6usize {
            for reg in 0..7usize {
                cpu.reg_banks[bank][reg] = r.read_u32()?;
            }
        }
        for bank in 0..6usize {
            cpu.spsr_banks[bank] = r.read_u32()?;
        }
        cpu.pipeline.buffer[0] = r.read_u32()?;
        cpu.pipeline.buffer[1] = r.read_u32()?;
        cpu.pipeline.pos = r.read_u8()? as usize;
        cpu.pipeline.size = r.read_u8()? as usize;
        // `shift`/`peek` index the two-word buffer with `pos` before masking it
        check_range(cpu.pipeline.pos as isize, 0, 1, "pipeline.pos")?;
        check_range(cpu.pipeline.size as isize, 0, 2, "pipeline.size")?;
        let v = r.read_bool()?;
        cpu.set_halted(v);
        cpu.stopped = r.read_bool()?;
        let v = r.read_bool()?;
        cpu.set_intr_wait_active(v);
        cpu.intr_wait_mask = r.read_u16()?;
        cpu.intr_wait_resume_addr = r.read_u32()?;
        if rev >= 2 {
            let v = r.read_bool()?;
            cpu.set_halt_wake(v);
            let v = r.read_u32()? as i32;
            cpu.set_halt_resume_charge(v);
            cpu.halt_resume_addr = r.read_u32()?;
        } else {
            // rev 1 charged the post-wake return path up front, so nothing is
            // deferred; halt_wake is a transient consumed at the next instruction.
            cpu.set_halt_wake(false);
            cpu.set_halt_resume_charge(0);
            cpu.halt_resume_addr = 0;
        }
        if rev >= 4 {
            cpu.halt_resume_pop = r.read_bool()?;
        } else {
            // rev <= 3 Halt/Stop never lowered the System sp, so there is nothing to
            // pop. IntrWait's resume pops unconditionally; gba_apply_state retrofits
            // its frame (migrate_intr_wait_frame) where that is safe.
            cpu.halt_resume_pop = false;
        }
        cpu.entered_waitloop = false;
        cpu.wl_bound_addr = 0; // the next iteration measures afresh
        cpu.dyn_key = 0;
        self.bus.track_changes = false;
        Ok(())
    }

    // ---- Bus ----

    pub fn save_bus_state(&self, w: &mut Writer) {
        let bus = &self.bus;
        w.write_tag(GBA_SEC_BUS);
        w.write_i32(bus.cycles as i32);
        w.write_u32(bus.bios_latch);
        w.write_bytes(&bus.wram_board[..]);
        w.write_bytes(&bus.wram_chip[..]);
        // ROM burst / prefetch trackers persist across frame boundaries; without
        // them the first ROM access is a few cycles off and rollback replay drifts.
        w.write_u32(bus.rom_next_addr);
        w.write_u32(bus.rom_next_addr2);
        w.write_u64(bus.rom_free_since as u64);
        w.write_bool(bus.rom_hot);
        w.write_bool(bus.dma_active);
        w.write_bool(bus.pf_paused); // v8
        w.write_bool(bus.pf_running);
        w.write_u8(bus.pf_count as u8);
    }

    pub fn load_bus_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_BUS)?;
        let bus = &mut self.bus;
        // `bus.now` converts this to unsigned, so a negative value is a defect and
        // a huge one overflows. The web build can serialize mid-instruction, so
        // allow one scanline's worth.
        bus.cycles = r.read_i32()? as isize;
        check_range(bus.cycles, 0, 1_232, "bus.cycles")?;
        bus.bios_latch = r.read_u32()?;
        r.read_bytes(&mut bus.wram_board[..])?;
        r.read_bytes(&mut bus.wram_chip[..])?;
        if rev >= 3 {
            bus.rom_next_addr = r.read_u32()?;
            bus.rom_next_addr2 = r.read_u32()?;
            bus.rom_free_since = r.read_u64()? as CycleCount;
            bus.rom_hot = r.read_bool()?;
            bus.dma_active = r.read_bool()?;
        } else {
            // Start the trackers cold: rom_next_addr = 1 is the "no prior access"
            // sentinel (never matches a halfword-aligned address).
            bus.rom_next_addr = 1;
            bus.rom_next_addr2 = 1;
            bus.rom_free_since = 0;
            bus.rom_hot = false;
            bus.dma_active = false;
        }
        // PF_WAIT_UNDER_BURST's stamps live within one instruction: not saved
        bus.pf_wait_from = 0;
        bus.pf_wait_to = 0;
        if rev >= 8 {
            bus.pf_paused = r.read_bool()?;
            bus.pf_running = r.read_bool()?;
            bus.pf_count = r.read_u8()? as i8;
            check_range(bus.pf_count as isize, 0, 8, "bus.pf_count")?;
        } else {
            // rev <= 7 had no pause state: the credit alone was the buffer, and a
            // prefetcher with credit counts as running (bus.pf_serve)
            bus.pf_paused = false;
            bus.pf_running = false;
            bus.pf_count = 0;
        }
        bus.fetch_page = 0xFFFFFFFFu32;
        bus.fetch_key = 0xFFFFFFFFu32; // invalidate the fetch fast path
        // A frame boundary is between instructions, where cpu.tick has folded the
        // cycles catch-up handed the scheduler back in
        bus.synced = 0;
        Ok(())
    }

    // ---- Interrupts / MMIO / Keypad ----

    pub fn save_irq_state(&self, w: &mut Writer) {
        let intr = &self.interrupts;
        w.write_tag(GBA_SEC_IRQ);
        w.write_u16(intr.reg_ie.0);
        w.write_u16(intr.reg_if.0);
        w.write_bool(intr.ime);
    }

    pub fn load_irq_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_IRQ)?;
        self.interrupts.reg_ie = InterruptReg(r.read_u16()?);
        self.interrupts.reg_if = InterruptReg(r.read_u16()?);
        self.interrupts.ime = r.read_bool()?;
        // The synchroniser and stall span: rev 9 carries them in the in-flight
        // section (read later); older revisions start them empty.
        self.interrupts.pipe_raised = 0;
        self.interrupts.pipe2_raised = 0;
        // IRQ_LAST_WAITS's window from the events the state carries (the
        // scheduler section precedes this one).
        self.interrupts.win_open_at = self.scheduler.pending_at(EventType::IrqWindowOpen);
        self.interrupts.win_close_at = self.scheduler.pending_at(EventType::IrqWindowClose);
        if self.scheduler.has_event(EventType::Interrupts) {
            self.bus.sync_bits |= 8;
        } else {
            self.bus.sync_bits &= !8u8;
        }
        self.bus.fetch_key = 0xFFFFFFFFu32;
        self.interrupts.stall_from = 0;
        self.interrupts.stall_to = 0;
        Ok(())
    }

    pub fn save_mmio_state(&self, w: &mut Writer) {
        w.write_tag(GBA_SEC_MMIO);
        w.write_u16(self.mmio.waitcnt.0);
    }

    pub fn load_mmio_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_MMIO)?;
        self.mmio.waitcnt = WAITCNT(r.read_u16()?);
        Ok(())
    }

    pub fn save_keypad_state(&self, w: &mut Writer) {
        // keyinput stays live: it reflects currently held host keys
        w.write_tag(GBA_SEC_KEYPAD);
        w.write_u16(self.keypad.keycnt.0);
        w.write_bool(self.keypad.prev_irq_condition);
    }

    pub fn load_keypad_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_KEYPAD)?;
        self.keypad.keycnt = KEYCNT(r.read_u16()?);
        self.keypad.prev_irq_condition = r.read_bool()?;
        Ok(())
    }

    // ---- Timer / Serial / DMA ----

    pub fn save_timer_state(&self, w: &mut Writer) {
        let tim = &self.timer;
        w.write_tag(GBA_SEC_TIMER);
        for i in 0..4usize {
            w.write_u16(tim.tmcnt[i].0);
            w.write_u16(tim.tmd[i]);
            w.write_u16(tim.tm[i]);
            w.write_u64(tim.cycle_enabled[i] as u64);
        }
    }

    pub fn load_timer_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_TIMER)?;
        let tim = &mut self.timer;
        for i in 0..4usize {
            tim.tmcnt[i] = TMCNT(r.read_u16()?);
            tim.tmd[i] = r.read_u16()?;
            tim.tm[i] = r.read_u16()?;
            tim.tm_pre[i] = tim.tm[i];
            tim.cycle_enabled[i] = r.read_u64()? as CycleCount;
        }
        Ok(())
    }

    pub fn save_serial_state(&self, w: &mut Writer) {
        let serial = &self.serial;
        w.write_tag(GBA_SEC_SERIAL);
        w.write_u16(serial.siocnt);
        w.write_u16(serial.rcnt);
        w.write_u16(serial.siodata8);
        w.write_u32(serial.siodata32);
        w.write_u16(serial.siomulti2);
        w.write_u16(serial.siomulti3);
        w.write_u16(serial.joycnt);
        w.write_u32(serial.joy_recv);
        w.write_u32(serial.joy_trans);
        w.write_u16(serial.joystat);
    }

    pub fn load_serial_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_SERIAL)?;
        let serial = &mut self.serial;
        serial.siocnt = r.read_u16()?;
        serial.rcnt = r.read_u16()?;
        serial.siodata8 = r.read_u16()?;
        serial.siodata32 = r.read_u32()?;
        serial.siomulti2 = r.read_u16()?;
        serial.siomulti3 = r.read_u16()?;
        serial.joycnt = r.read_u16()?;
        serial.joy_recv = r.read_u32()?;
        serial.joy_trans = r.read_u32()?;
        serial.joystat = r.read_u16()?;
        Ok(())
    }

    pub fn save_dma_state(&self, w: &mut Writer) {
        let dma = &self.dma;
        w.write_tag(GBA_SEC_DMA);
        for i in 0..4usize {
            w.write_u32(dma.dmasad[i]);
            w.write_u32(dma.dmadad[i]);
            w.write_u32(dma.src[i]);
            w.write_u32(dma.dst[i]);
            w.write_u16(dma.dmacnt_l[i]);
            w.write_u16(dma.dmacnt_h[i].0);
            w.write_u32(dma.latch[i]);
            w.write_u16(dma.count[i]); // v5
        }
        // rev 11: FIFO_HANDBACK_CHAIN, a word read in a burst's hand-back cycle and
        // held for the FIFO's next refill. The first byte's spare high nibble
        // carries IMM_NEEDS_EDGE's DMA.imm_blocked, one bit per channel.
        w.write_u8(dma.fifo_chain[0] | (dma.imm_blocked << 4));
        // The second byte's spare high nibble: bit 4 Bus.dma_bus_left, bit 5
        // Bus.dma_first_rom. Older builds wrote 0 (both clear).
        let bus = &self.bus;
        w.write_u8(
            dma.fifo_chain[1]
                | (if bus.dma_bus_left { 0x10u8 } else { 0u8 })
                | (if bus.dma_first_rom { 0x20u8 } else { 0u8 }),
        );
    }

    pub fn load_dma_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_DMA)?;
        let dma = &mut self.dma;
        for i in 0..4usize {
            dma.dmasad[i] = r.read_u32()?;
            dma.dmadad[i] = r.read_u32()?;
            dma.src[i] = r.read_u32()?;
            dma.dst[i] = r.read_u32()?;
            dma.dmacnt_l[i] = r.read_u16()?;
            dma.dmacnt_h[i] = DMACNT(r.read_u16()?);
            dma.latch[i] = r.read_u32()?;
            // Pre-v5 states have no latched count; the user register is what those
            // builds ran on.
            dma.count[i] = if rev >= 5 { r.read_u16()? } else { dma.dmacnt_l[i] };
        }
        // Rev <= 10 builds took no read in a hand-back cycle: nothing held
        for f in 0..2usize {
            dma.fifo_chain[f] = if rev >= 11 { r.read_u8()? } else { 0u8 };
        }
        // IMM_NEEDS_EDGE: the channels switched to immediate without an enable
        // edge, in the spare high nibble (none before it was kept there)
        dma.imm_blocked = dma.fifo_chain[0] >> 4;
        dma.fifo_chain[0] &= 0x0Fu8;
        self.bus.dma_bus_left = (dma.fifo_chain[1] & 0x10u8) != 0;
        self.bus.dma_first_rom = (dma.fifo_chain[1] & 0x20u8) != 0;
        dma.fifo_chain[1] &= 0x0Fu8;
        // Arbitration state is idle at frame boundaries; not serialized
        dma.pending = 0;
        dma.current_priority = 4;
        // Every burst has let go of the bus by an instruction boundary
        for i in 0..4usize {
            dma.busy_until[i] = 0;
        }
        for f in 0..2usize {
            for i in 0..4usize {
                dma.fifo_word_at[f][i] = 0;
            }
        }
        Ok(())
    }

    // ---- GPIO + RTC ----

    pub fn save_gpio_state(&self, w: &mut Writer) {
        let gpio = &self.bus.gpio;
        w.write_tag(GBA_SEC_GPIO);
        w.write_u8(gpio.data);
        w.write_u8(gpio.direction);
        w.write_bool(gpio.allow_reads);
        let rtc = &gpio.rtc;
        w.write_bool(rtc.sck);
        w.write_bool(rtc.sio);
        w.write_bool(rtc.cs);
        w.write_u8(rtc.state.ord() as u8);
        w.write_i32(rtc.reg as i32);
        w.write_i32(rtc.buffer.size as i32);
        w.write_u64(rtc.buffer.value);
        w.write_u8(rtc.status);
        w.write_bool(rtc.deterministic);
        w.write_u64(rtc.epoch as u64);
        w.write_u64(rtc.bias as u64); // negative when a game sets an earlier clock
        w.write_bool(rtc.bias_set);
        w.write_u8(rtc.wday_bias as u8);
        w.write_bool(rtc.bias_host);
    }
}

/// A bound for the RTC's epoch and bias (seconds, ~35,000 years), far from
/// where their sum overflows
pub const RTC_MAX_SECONDS: i64 = 1i64 << 40;

impl Gba {
    pub fn load_gpio_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_GPIO)?;
        let gpio = &mut self.bus.gpio;
        gpio.data = r.read_u8()?;
        gpio.direction = r.read_u8()?;
        gpio.allow_reads = r.read_bool()?;
        let rtc = &mut gpio.rtc;
        rtc.sck = r.read_bool()?;
        rtc.sio = r.read_bool()?;
        rtc.cs = r.read_bool()?;
        let st = r.read_u8()?;
        if st as isize > RtcState::COUNT as isize - 1 {
            return Err(new_state_error("invalid RTC state in save state"));
        }
        rtc.state = RtcState::from_ord(st as isize).unwrap();
        rtc.reg = r.read_i32()? as isize as usize;
        let bits = r.read_i32()? as isize;
        rtc.buffer.value = r.read_u64()?;
        // The bit count is a shift amount (rtc_rising, rtc_falling): legal only
        // inside the transfer the state is in
        check_range(bits, 0, 64, "rtc.buffer.size")?;
        match rtc.state {
            RtcState::Command => check_range(bits, 0, 7, "rtc.buffer.size")?,
            RtcState::Reading => check_range(bits, 1, 64, "rtc.buffer.size")?,
            RtcState::Writing => {
                if rtc.reg == 1 {
                    check_range(bits, 0, 16, "rtc.buffer.size")?;
                } else if rtc_register_bytes(rtc.reg) > 0 {
                    check_range(bits, 0, (rtc_register_bytes(rtc.reg) * 8 - 1) as isize, "rtc.buffer.size")?;
                }
            }
            RtcState::Waiting | RtcState::Done => {}
        }
        rtc.buffer.size = bits as usize;
        if rev >= 7 {
            rtc.status = r.read_u8()? & S3511_STATUS_RW_BITS;
        } else {
            // rev <= 6 kept two flags and reported bit 1 set on every read
            let irq = r.read_bool()?;
            let m24 = r.read_bool()?;
            rtc.status = 0x02u8 | (if irq { 0x08u8 } else { 0u8 }) | (if m24 { S3511_STATUS_24H } else { 0u8 });
        }
        rtc.irq = (rtc.status & 0x08u8) != 0;
        if rev >= 3 {
            rtc.deterministic = r.read_bool()?;
            rtc.epoch = r.read_u64()? as i64;
            if rtc.epoch < -RTC_MAX_SECONDS || rtc.epoch > RTC_MAX_SECONDS {
                return Err(state_error("save state field 'rtc.epoch' is out of range"));
            }
        } else {
            // rev <= 2 had no deterministic RTC mode; epoch is ignored while off.
            rtc.deterministic = false;
            rtc.epoch = 0;
        }
        if rev >= 7 {
            rtc.bias = r.read_u64()? as i64;
            rtc.bias_set = r.read_bool()?;
            let wd = r.read_u8()?;
            check_range(wd as isize, 0, 6, "rtc.wday_bias")?;
            rtc.wday_bias = wd as isize;
            rtc.bias_host = r.read_bool()?;
            // Seconds; added to the source clock and handed to std/times
            if rtc.bias < -RTC_MAX_SECONDS || rtc.bias > RTC_MAX_SECONDS {
                return Err(state_error("save state field 'rtc.bias' is out of range"));
            }
        } else {
            // rev <= 6 ignored clock writes and read no battery trailer: the clock
            // was always the source clock in the host zone (UTC when deterministic)
            rtc.bias = 0;
            rtc.bias_set = false;
            rtc.wday_bias = 0;
            rtc.bias_host = false;
        }
        Ok(())
    }

    // ---- PPU ----

    pub fn save_ppu_state(&self, w: &mut Writer) {
        let ppu = &self.ppu;
        w.write_tag(GBA_SEC_PPU);
        w.write_u16(ppu.dispcnt.0);
        w.write_u16(ppu.dispstat.0);
        w.write_u16(ppu.vcount);
        for i in 0..4usize {
            w.write_u16(ppu.bgcnt[i].0);
            w.write_u16(ppu.bghofs[i].0);
            w.write_u16(ppu.bgvofs[i].0);
        }
        for bg in 0..2usize {
            for i in 0..4usize {
                w.write_u16(ppu.bgaff[bg][i].0);
            }
            for i in 0..2usize {
                w.write_u32(ppu.bgref[bg][i].0);
                w.write_i32(ppu.bgref_int[bg][i]);
                w.write_i32(ppu.mosaic_bgref_int[bg][i]);
            }
        }
        w.write_u16(ppu.win0h.0);
        w.write_u16(ppu.win1h.0);
        w.write_u16(ppu.win0v.0);
        w.write_u16(ppu.win1v.0);
        w.write_u16(ppu.winin.0);
        w.write_u16(ppu.winout.0);
        w.write_u16(ppu.mosaic.0);
        w.write_u16(ppu.bldcnt.0);
        w.write_u16(ppu.bldalpha.0);
        w.write_u16(ppu.bldy.0);
        w.write_bytes(&ppu.pram[..]);
        w.write_bytes(&ppu.vram[..]);
        w.write_bytes(&ppu.oam[..]);
        w.write_seq_u16(&ppu.framebuffer);
        w.write_u16(ppu.bg_enable_hist | ((ppu.fb_hold as u16) << 12));
        w.write_bool(ppu.win0_inside);
        w.write_bool(ppu.win1_inside);
        w.write_bytes(&ppu.oam_view[..]);
        w.write_bool(ppu.oam_view_stale);
    }

    pub fn load_ppu_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_PPU)?;
        let ppu = &mut self.ppu;
        ppu.dispcnt = DISPCNT(r.read_u16()?);
        ppu.dispstat = DISPSTAT(r.read_u16()?);
        ppu.vcount = r.read_u16()?;
        for i in 0..4usize {
            ppu.bgcnt[i] = BGCNT(r.read_u16()?);
            ppu.bghofs[i] = BGOFS(r.read_u16()?);
            ppu.bgvofs[i] = BGOFS(r.read_u16()?);
        }
        for bg in 0..2usize {
            for i in 0..4usize {
                ppu.bgaff[bg][i] = BGAFF(r.read_u16()?);
            }
            for i in 0..2usize {
                ppu.bgref[bg][i] = BGREF(r.read_u32()?);
                ppu.bgref_int[bg][i] = r.read_i32()?;
                ppu.mosaic_bgref_int[bg][i] = r.read_i32()?;
                // A 28-bit reference point plus at most 160 lines of a 16-bit step;
                // wilder, the per-line add overflows an int32
                check_range(ppu.bgref_int[bg][i] as isize, -(1 << 28), 1 << 28, "ppu.bgref_int")?;
                check_range(ppu.mosaic_bgref_int[bg][i] as isize, -(1 << 28), 1 << 28, "ppu.mosaic_bgref_int")?;
            }
        }
        ppu.win0h = WINH(r.read_u16()?);
        ppu.win1h = WINH(r.read_u16()?);
        ppu.win0v = WINV(r.read_u16()?);
        ppu.win1v = WINV(r.read_u16()?);
        ppu.winin = WININ(r.read_u16()?);
        ppu.winout = WINOUT(r.read_u16()?);
        ppu.mosaic = MOSAIC(r.read_u16()?);
        ppu.bldcnt = BLDCNT(r.read_u16()?);
        ppu.bldalpha = BLDALPHA(r.read_u16()?);
        ppu.bldy = BLDY(r.read_u16()?);
        r.read_bytes(&mut ppu.pram[..])?;
        r.read_bytes(&mut ppu.vram[..])?;
        r.read_bytes(&mut ppu.oam[..])?;
        r.read_seq_u16_into(&mut ppu.framebuffer)?;
        if rev >= 6 {
            let hist = r.read_u16()?;
            ppu.bg_enable_hist = hist & 0xFFF;
            ppu.fb_hold = ((hist >> 12) & 3) as u8;
            ppu.win0_inside = r.read_bool()?;
            ppu.win1_inside = r.read_bool()?;
            r.read_bytes(&mut ppu.oam_view[..])?;
            ppu.oam_view_stale = r.read_bool()?;
        } else {
            // rev <= 5 had no line-start latches: every enabled BG as settled, the
            // windows as the comparators they were, OAM as current
            let bits = (ppu.dispcnt.0 >> 8) & 0xF;
            ppu.bg_enable_hist = bits | (bits << 4) | (bits << 8);
            ppu.fb_hold = 0;
            let vc = ppu.vcount;
            let inside =
                |y1: u16, y2: u16| -> bool { if y1 <= y2 { vc >= y1 && vc < y2 } else { vc >= y1 || vc < y2 } };
            ppu.win0_inside = inside(ppu.win0v.y1(), ppu.win0v.y2());
            ppu.win1_inside = inside(ppu.win1v.y1(), ppu.win1v.y2());
            ppu.oam_view[..0x400].copy_from_slice(&ppu.oam[..0x400]);
            ppu.oam_view_stale = false;
        }
        ppu.frame_start_latches = 0xFFFFFFFFu32; // never a real value: re-render
        ppu.line_start_bg_bits = (ppu.dispcnt.0 >> 8) & 0xF;
        ppu.bg_enable_cycle = [-1i32, -1, -1, -1];
        // The line's start cycle is not in the payload: the pending line event
        // (the scheduler section is already loaded) dates it
        self.ppu.line_start_cycle = i32::MIN as i64;
        for ev in self.scheduler.events() {
            match ev.kind {
                EventType::PpuStartLine => self.ppu.line_start_cycle = ev.cycles as i64,
                EventType::PpuStartHBlank => self.ppu.line_start_cycle = ev.cycles as i64 - 960,
                EventType::PpuEndHBlank => self.ppu.line_start_cycle = ev.cycles as i64 - 1232,
                _ => {}
            }
        }
        let ppu = &mut self.ppu;
        // Force a full re-render so render-skip cannot show stale pre-load pixels
        ppu.frame = 0;
        ppu.render_dirty = true;
        ppu.skip_render = false;
        ppu.frame_static = false;
        // The per-line OBJ candidate list is derived scratch, not in the payload
        ppu.obj_list_dirty = true;
        // So are the renderer contention maps and the pages they route
        ppu.cont_bg_key = 0xFFFFFFFFu32;
        ppu.cont_pram_key = 0xFFFFFFFFu32;
        ppu.cont_obj_key = -1;
        ppu.cont_regs_stale = true;
        self.contend_mask_update();
        self.ppu.obj_list_rebuilds = 0;
        Ok(())
    }
}

// ---- APU ----

pub fn save_channel_base(ch: &SoundChannel, w: &mut Writer) {
    w.write_bool(ch.enabled);
    w.write_bool(ch.dac_enabled);
    w.write_i32(ch.length_counter as i32);
    w.write_bool(ch.length_enable);
}

pub fn load_channel_base(ch: &mut SoundChannel, r: &mut Reader) -> Result<(), StateError> {
    ch.enabled = r.read_bool()?;
    ch.dac_enabled = r.read_bool()?;
    ch.length_counter = r.read_i32()? as isize;
    ch.length_enable = r.read_bool()?;
    Ok(())
}

pub fn save_channel_env(ch: &VolumeEnvelopeChannel, w: &mut Writer) {
    save_channel_base(ch, w);
    w.write_u8(ch.starting_volume);
    w.write_bool(ch.envelope_add_mode);
    w.write_u8(ch.period);
    w.write_u8(ch.volume_envelope_timer);
    w.write_u8(ch.current_volume);
    w.write_bool(ch.vol_env_is_updating);
}

pub fn load_channel_env(ch: &mut VolumeEnvelopeChannel, r: &mut Reader) -> Result<(), StateError> {
    load_channel_base(ch, r)?;
    ch.starting_volume = r.read_u8()?;
    ch.envelope_add_mode = r.read_bool()?;
    ch.period = r.read_u8()?;
    ch.volume_envelope_timer = r.read_u8()?;
    ch.current_volume = r.read_u8()?;
    ch.vol_env_is_updating = r.read_bool()?;
    Ok(())
}

impl Gba {
    pub fn save_apu_state(&mut self, w: &mut Writer) {
        w.write_tag(GBA_SEC_APU);
        w.write_u16(self.apu.soundcnt_l.0);
        w.write_u16(self.apu.soundcnt_h.0);
        w.write_bool(self.apu.sound_enabled);
        w.write_u16(self.apu.soundbias.0);
        w.write_u8(self.apu.frame_sequencer_stage as u8);
        w.write_bool(self.apu.first_half_of_length_period);
        {
            save_channel_env(&self.apu.channel1, w);
            w.write_i32(self.apu.channel1.wave_duty_position as i32);
            // Revs 9 and earlier carried the shift-0 check (s0_slow, s0_anchor, the
            // arming, a pending stop) in spare bits of these three fields; rev 10
            // writes them clear and carries the check in the PSG section. A stop
            // already due is applied first: every reader would.
            self.ch1_settle();
            let ch = &self.apu.channel1;
            w.write_u8(ch.sweep_period);
            w.write_bool(ch.negate);
            w.write_u8(ch.shift);
            w.write_u8(ch.sweep_timer & 0x0F);
            w.write_u16(ch.frequency_shadow & 0x7FFu16);
            w.write_bool(ch.sweep_enabled);
            w.write_bool(ch.negate_used);
            w.write_u8(ch.duty);
            w.write_u8(ch.length_load);
            w.write_u16(ch.frequency);
        }
        {
            let ch = &self.apu.channel2;
            save_channel_env(ch, w);
            w.write_i32(ch.wave_duty_position as i32);
            w.write_u8(ch.duty);
            w.write_u8(ch.length_load);
            w.write_u16(ch.frequency);
        }
        {
            let ch = &self.apu.channel3;
            save_channel_base(ch, w);
            w.write_bytes(&ch.wave_ram[0..PSG_WAVE_BANK as usize]);
            w.write_bytes(&ch.wave_ram[PSG_WAVE_BANK as usize..(2 * PSG_WAVE_BANK) as usize]);
            w.write_u8(ch.wave_ram_position);
            w.write_u8(ch.wave_ram_sample_buffer);
            w.write_bool(ch.wave_ram_dimension);
            w.write_u8(ch.wave_ram_bank);
            w.write_u8(ch.length_load);
            w.write_u8(ch.volume_code);
            w.write_bool(ch.volume_force);
            w.write_u16(ch.frequency);
        }
        {
            let ch = &self.apu.channel4;
            save_channel_env(ch, w);
            w.write_u16(ch.lfsr);
            w.write_u8(ch.length_load);
            w.write_u8(ch.clock_shift);
            w.write_u8(ch.width_mode);
            w.write_u8(ch.divisor_code);
        }
        {
            let dc = &self.apu.dma_channels;
            for f in 0..2usize {
                for i in 0..32usize {
                    w.write_i8(dc.fifos[f][i]);
                }
                w.write_i32(dc.positions[f] as i32);
                w.write_i32(dc.sizes[f] as i32);
                w.write_i16(dc.latches[f]);
            }
        }
    }

    pub fn load_apu_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_APU)?;
        let now = self.scheduler.cycles;
        let apu = &mut self.apu;
        apu.soundcnt_l = SoundcntL(r.read_u16()?);
        apu.soundcnt_h = SoundcntH(r.read_u16()?);
        apu.sound_enabled = r.read_bool()?;
        apu.soundbias = SOUNDBIAS(r.read_u16()?);
        apu.frame_sequencer_stage = r.read_u8()? as isize;
        apu.first_half_of_length_period = r.read_bool()?;
        {
            let ch = &mut apu.channel1;
            load_channel_env(ch, r)?;
            ch.wave_duty_position = r.read_i32()? as isize;
            // Rev <= 9: spare bits carry the shift-0 check (see save_apu_state);
            // rev 10 writes them clear and load_psg_state sets the real fields.
            let period = r.read_u8()?;
            ch.sweep_period = period & 0x7F;
            ch.s0_slow = (period & 0x80) != 0;
            ch.negate = r.read_bool()?;
            ch.shift = r.read_u8()?;
            let timer = r.read_u8()?;
            ch.sweep_timer = timer & 0x0F;
            ch.s0_anchor = timer >> 4;
            ch.s0_after_shift = 0;
            let shadow = r.read_u16()?;
            ch.frequency_shadow = shadow & 0x7FFu16;
            let kill_in = (shadow >> 11) & 0xFu16;
            ch.kill_at = if kill_in == 0 { GBA_NO_STEP } else { now + kill_in as CycleCount };
            ch.sweep_armed = (shadow & 0x8000u16) != 0;
            ch.sweep_enabled = r.read_bool()?;
            ch.negate_used = r.read_bool()?;
            ch.duty = r.read_u8()?;
            ch.length_load = r.read_u8()?;
            ch.frequency = r.read_u16()?;
            // A shift amount (ch1_sweep_calc), PSG_DUTY's index, and the period
            // (0x800 - f), which a 0x800 makes 0: a divisor in psg_steps_due
            check_range(ch.shift as isize, 0, 7, "channel1.shift")?;
            check_range(ch.duty as isize, 0, 3, "channel1.duty")?;
            check_range(ch.frequency as isize, 0, 0x7FF, "channel1.frequency")?;
        }
        {
            let ch = &mut apu.channel2;
            load_channel_env(ch, r)?;
            ch.wave_duty_position = r.read_i32()? as isize;
            ch.duty = r.read_u8()?;
            ch.length_load = r.read_u8()?;
            ch.frequency = r.read_u16()?;
            check_range(ch.duty as isize, 0, 3, "channel2.duty")?;
            check_range(ch.frequency as isize, 0, 0x7FF, "channel2.frequency")?;
        }
        {
            let ch = &mut apu.channel3;
            load_channel_base(ch, r)?;
            r.read_bytes(&mut ch.wave_ram[0..PSG_WAVE_BANK as usize])?;
            r.read_bytes(&mut ch.wave_ram[PSG_WAVE_BANK as usize..(2 * PSG_WAVE_BANK) as usize])?;
            ch.wave_ram_position = r.read_u8()?;
            ch.wave_ram_sample_buffer = r.read_u8()?;
            ch.wave_ram_dimension = r.read_bool()?;
            ch.wave_ram_bank = r.read_u8()?;
            ch.length_load = r.read_u8()?;
            ch.volume_code = r.read_u8()?;
            ch.volume_force = r.read_bool()?;
            ch.frequency = r.read_u16()?;
            // The bank picks a half of wave_ram (the guest's 0x90-0x9F accesses)
            check_range(ch.wave_ram_bank as isize, 0, 1, "channel3.wave_ram_bank")?;
            check_range(ch.frequency as isize, 0, 0x7FF, "channel3.frequency")?;
        }
        {
            let ch = &mut apu.channel4;
            load_channel_env(ch, r)?;
            ch.lfsr = r.read_u16()?;
            ch.length_load = r.read_u8()?;
            ch.clock_shift = r.read_u8()?;
            ch.width_mode = r.read_u8()?;
            ch.divisor_code = r.read_u8()?;
            // A shift amount into the period (ch4_timer, which the load itself calls)
            check_range(ch.clock_shift as isize, 0, 15, "channel4.clock_shift")?;
        }
        {
            let dc = &mut apu.dma_channels;
            for f in 0..2usize {
                for i in 0..32usize {
                    dc.fifos[f][i] = r.read_i8()?;
                }
                let position = r.read_i32()? as isize;
                let size = r.read_i32()? as isize;
                // Both index `fifos` (dma_channels.nim) unmasked
                check_range(position, 0, 31, "fifo.position")?;
                check_range(size, 0, 32, "fifo.size")?;
                dc.positions[f] = position as usize;
                dc.sizes[f] = size as usize;
                dc.latches[f] = r.read_i16()?;
            }
        }
        // Drop the half-filled sample buffer and the pre-load audio queue backlog
        apu.buffer_pos = 0;
        #[cfg(not(any(feature = "test_harness", target_arch = "wasm32")))]
        {
            if apu.owns_audio {
                audio_clear();
            }
        }
        Ok(())
    }
}

// ---- Backup storage ----

impl Storage {
    pub fn storage_kind_tag(&self) -> u8 {
        if self.is_eeprom() {
            2u8
        } else if self.is_flash() {
            1u8
        } else if self.is_no_backup() {
            3u8
        } else if self.is_pending() {
            4u8 // chip not chosen yet (storage/pending.nim)
        } else {
            0u8
        }
    }

    pub fn save_storage_state(&self, w: &mut Writer) {
        w.write_tag(GBA_SEC_STORAGE);
        w.write_u8(self.storage_kind_tag());
        w.write_seq_u8(&self.memory);
        if self.is_flash() {
            let fl = self.flash_ref();
            w.write_u8(fl.flash_type.ord() as u8);
            w.write_u8(fl.state as u8);
            w.write_u8(fl.bank);
        } else if self.is_eeprom() {
            let ep = self.eeprom_ref();
            w.write_u8(match ep.eeprom_size {
                None => 0u8,
                Some(EepromSize::Kbit4) => 1u8,
                Some(_) => 2u8,
            });
            w.write_u16(ep.state as u16);
            w.write_i32(ep.buffer.size as i32);
            w.write_u64(ep.buffer.value);
            w.write_u32(ep.address);
            w.write_i32(ep.ignored_reads as i32);
            w.write_i32(ep.read_bits as i32);
            w.write_i32(ep.wrote_bits as i32);
        } else if self.is_pending() {
            w.write_i32(self.pending_ref().sram_reads as i32);
        }
    }
}

impl Gba {
    pub fn load_storage_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_STORAGE)?;
        let kind = r.read_u8()?;
        if kind != self.storage.storage_kind_tag() {
            // A cart whose chip its first save access chooses (storage/pending.nim):
            // the state may come from before that access and this session from
            // after, or the other way round. Any of the cart's candidates, or the
            // undecided chip, is the same cart.
            let c = self.storage.candidates;
            let t = match kind {
                4u8 => stNone,
                2u8 => stEEPROM,
                1u8 => flash_candidate(c),
                0u8 => stSRAM,
                _ => stEEPROM, // refused below: c holds no such chip
            };
            let fits = c.count_ones() > 1 && (kind == 4u8 || (kind <= 2u8 && c & (1u32 << t.ord()) != 0));
            if !fits {
                return Err(new_state_error("save state backup type mismatch"));
            }
            self.settle_storage(t);
        }
        // Into the live buffer (a failed load rolls back from its backup), not a
        // fresh seq: a restore runs every frame under run-ahead.
        let n = r.read_seq_u8_len()?;
        if self.storage.is_eeprom() {
            // EEPROM buffers are sized lazily, so the file chooses the length. The
            // write path indexes `memory` unmasked, so only the two legal sizes pass.
            check_one_of(n, &[0x200, 0x2000], "eeprom.memory.len")?;
        } else if n != self.storage.memory.len() as isize {
            return Err(state_error("save state backup size mismatch"));
        }
        // Mark the .sav dirty only if the RAM differs: run-ahead restores every
        // frame, and each dirty flush rewrites (and natively fsyncs) the file.
        let st = &mut self.storage;
        let changed = n != st.memory.len() as isize
            || (n > 0 && st.memory[..n as usize] != r.buf[r.pos as usize..(r.pos + n) as usize]);
        st.memory.resize(n as usize, 0);
        r.read_bytes(&mut st.memory)?;
        if st.is_flash() {
            let ft = r.read_u8()?;
            if ft as isize > stFLASH1M.ord() {
                return Err(state_error("invalid flash type in save state"));
            }
            // The type decides whether SET_BANK works, so it has to describe the
            // part whose memory length was checked above
            let ftype = StorageType::from_ord(ft as isize).unwrap();
            if storage_bytes(ftype) as isize != n {
                return Err(state_error("save state flash type does not fit its memory"));
            }
            let fl = st.flash();
            fl.flash_type = ftype;
            let fst = r.read_u8()?;
            check_no_undefined_bits(fst as u32, FlashStateFlag::COUNT as isize, "flash.state")?;
            fl.state = fst as u32;
            fl.bank = r.read_u8()?;
            // memory[0x10000 * bank + a], unmasked
            check_range(fl.bank as isize, 0, n / 0x10000 - 1, "flash.bank")?;
            if fl.state & (1u32 << fsSetBank.ord()) != 0 && fl.flash_type != stFLASH1M {
                return Err(state_error("save state sets a bank on a one-bank flash"));
            }
        } else if st.is_eeprom() {
            let mem_len = st.memory.len() as isize;
            let ep = st.eeprom();
            let sz = r.read_u8()?;
            // The size decides the address width, so it has to fit the buffer: a
            // 64 Kbit address over a 512-byte buffer writes past it. Undetected, the
            // buffer is still the largest one (new_eeprom).
            check_range(sz as isize, 0, 2, "eeprom.size")?;
            check_one_of(n, &[if sz == 1u8 { 0x200 } else { 0x2000 }], "eeprom.memory.len")?;
            ep.eeprom_size = match sz {
                0u8 => None,
                1u8 => Some(EepromSize::Kbit4),
                _ => Some(EepromSize::Kbit64),
            };
            let est = r.read_u16()?;
            check_no_undefined_bits(est as u32, EepromStateFlag::COUNT as isize, "eeprom.state")?;
            ep.state = est as u32;
            let size = r.read_i32()? as isize;
            check_range(size, 0, 64, "eeprom.buffer.size")?; // bits into a u64
            ep.buffer.size = size as usize;
            ep.buffer.value = r.read_u64()?;
            ep.address = r.read_u32()?;
            // The address reaches the unmasked write before the next 10-bit mask
            check_range(ep.address as isize, 0, 0x3FF, "eeprom.address")?;
            let ignored_reads = r.read_i32()? as isize;
            let read_bits = r.read_i32()? as isize;
            let wrote_bits = r.read_i32()? as isize;
            // address * 8 + wrote_bits div 8 indexes `memory` directly, and the
            // counters stop only by reaching exactly 64 (which resets them), so 64
            // itself would run on past the block
            check_range(ignored_reads, 0, 4, "eeprom.ignored_reads")?;
            check_range(read_bits, 0, 63, "eeprom.read_bits")?;
            check_range(wrote_bits, 0, 63, "eeprom.wrote_bits")?;
            ep.ignored_reads = ignored_reads as usize;
            ep.read_bits = read_bits as usize;
            ep.wrote_bits = wrote_bits as usize;
            // A 10-bit address can exceed a 4 Kbit part
            if ep.address as isize * 8 + 8 > mem_len {
                return Err(state_error(&format!(
                    "eeprom address {} is past the end of a {}-byte EEPROM",
                    ep.address, mem_len
                )));
            }
            // busy_until is not in the format: treat in-flight programming as settled
            ep.busy_until = 0;
        } else if st.is_pending() {
            let p = st.pending();
            p.sram_reads = r.read_i32()? as isize;
            check_range(p.sram_reads, -1, SRAM_LOAD_READS, "pending.sram_reads")?;
        }
        if changed {
            st.dirty = true; // persist to the .sav on the next flush
        }
        Ok(())
    }
}

// ---- In-flight machine state (rev 9) ----
// What a frame boundary can leave in motion and revs <= 8 did not carry; one
// section at the end keeps every older section's layout as it was. Each item,
// and why a load needs it: docs/dev/savestate_compat.md "The in-flight section
// (GBA rev 9)"; state_soak_test (dingbat-tests) pins each.

impl Writer {
    #[inline]
    pub fn write_stamp(&mut self, c: CycleCount) {
        self.write_u64(c as u64);
    }
}

impl Reader {
    /// A cycle stamp, at most MAX_EVENT_HORIZON past the scheduler's clock.
    pub fn read_stamp(&mut self, now: CycleCount, field: &str) -> Result<CycleCount, StateError> {
        let v = self.read_u64()?;
        if v > (now as u64) + (MAX_EVENT_HORIZON as u64) || v > CycleCount::MAX as u64 {
            return Err(state_error(&format!("save state field '{}' is an implausible cycle", field)));
        }
        Ok(v as CycleCount)
    }
}

impl Gba {
    pub fn save_inflight_state(&self, w: &mut Writer) {
        w.write_tag(GBA_SEC_INFLIGHT);
        let cpu = &self.cpu;
        w.write_bool(cpu.irq_line());
        w.write_stamp(cpu.irq_line_at);
        w.write_bool(cpu.refill_pending);
        w.write_u32(cpu.copy_cont_pc);
        for i in 0..3usize {
            w.write_u32(cpu.copy_cont_regs[i]);
        }
        let bus = &self.bus;
        w.write_u32(bus.fetch_page);
        w.write_bool(bus.fetch_key == bus.fetch_page);
        w.write_u8(bus.fetch_c16 as u8);
        w.write_u8(bus.fetch_c32 as u8);
        // SB_SWAP is derived from memory control (update_waitcnt, after the load)
        w.write_u8(bus.sync_bits & !SB_SWAP);
        w.write_bool(bus.window_closing);
        w.write_stamp(bus.dma_end_at);
        w.write_i32(bus.dma_held as i32);
        w.write_stamp(bus.dma_request_at);
        w.write_bool(bus.dma_has_run);
        w.write_u32(bus.dma_open_bus);
        w.write_u32(bus.iwram_latch);
        w.write_bool(bus.dma_deferred);
        w.write_stamp(bus.dma_deferred_from);
        w.write_stamp(bus.access_end);
        w.write_stamp(bus.access_start);
        w.write_bool(bus.access_rom);
        w.write_bool(bus.access_write);
        w.write_stamp(bus.idle_until);
        w.write_stamp(bus.imm_at);
        w.write_bool(bus.imm_pre);
        w.write_bool(bus.imm_post);
        w.write_stamp(bus.lw_end);
        w.write_i32(bus.lw_waits as i32);
        let intr = &self.interrupts;
        w.write_stamp(intr.gate_open_at);
        w.write_u16(intr.pipe_raised);
        w.write_u16(intr.pipe_new);
        w.write_u16(intr.pipe_bits);
        w.write_bool(intr.pipe_sampled);
        w.write_stamp(intr.pipe_at);
        w.write_stamp(intr.pipe_due);
        w.write_stamp(intr.stall_from);
        w.write_stamp(intr.stall_to);
        w.write_bool(intr.stall_pushed);
        let tim = &self.timer;
        for i in 0..4usize {
            w.write_u16(tim.tm_pre[i]);
            w.write_u16(tim.tmd_prev[i]);
            w.write_stamp(tim.tmd_write_cycle[i]);
        }
        w.write_bool(self.dma.video_active);
        for i in 0..4usize {
            w.write_stamp(self.dma.imm_due[i]);
        }
        w.write_u32(self.mmio.memctrl);
        w.write_u8(self.mmio.postflg);
        w.write_u32(self.apu.channel1.arm_delay);
        w.write_u32(self.apu.channel2.arm_delay);
        w.write_u32(self.apu.channel3.arm_delay);
        w.write_u32(self.apu.channel4.arm_delay);
        w.write_u32(self.ppu.frame as u32);
        // rev 12, last: the synchroniser's second raise in flight
        w.write_u16(intr.pipe2_raised);
        w.write_u16(intr.pipe2_new);
        w.write_stamp(intr.pipe2_at);
    }

    /// Rev >= 9. Read after every other section (the scheduler's clock bounds
    /// the stamps); gba_apply_state finishes the fetch page once the wait tables
    /// are rebuilt.
    pub fn load_inflight_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_INFLIGHT)?;
        let now = self.scheduler.cycles;
        let v = r.read_bool()?;
        self.cpu.set_irq_line(v);
        let cpu = &mut self.cpu;
        cpu.irq_line_at = r.read_stamp(now, "cpu.irq_line_at")?;
        cpu.refill_pending = r.read_bool()?;
        cpu.copy_cont_pc = r.read_u32()?;
        for i in 0..3usize {
            cpu.copy_cont_regs[i] = r.read_u32()?;
        }
        let bus = &mut self.bus;
        let page = r.read_u32()?;
        // Only install_fetch_cache sets it, and only to a cacheable page
        if page != 0xFFFFFFFFu32 && ![2u32, 3, 8, 9, 0xA, 0xB, 0xC].contains(&page) {
            return Err(state_error(&format!("save state field 'bus.fetch_page' has an impossible value ({})", page)));
        }
        bus.fetch_page = page;
        // The fast path is keyed on the page unless a window sent fetches to the
        // miss path (and a key that was dropped reinstalls, recosting the page)
        bus.fetch_key = if r.read_bool()? { page } else { 0xFFFFFFFFu32 };
        bus.fetch_c16 = r.read_u8()? as isize;
        bus.fetch_c32 = r.read_u8()? as isize;
        let sb = r.read_u8()?;
        check_no_undefined_bits(sb as u32, 6, "bus.sync_bits")?;
        bus.sync_bits = sb;
        bus.window_closing = r.read_bool()?;
        bus.dma_end_at = r.read_stamp(now, "bus.dma_end_at")?;
        bus.dma_held = r.read_i32()? as isize;
        check_range(bus.dma_held, 0, 1 << 26, "bus.dma_held")?;
        bus.dma_request_at = r.read_stamp(now, "bus.dma_request_at")?;
        bus.dma_has_run = r.read_bool()?;
        bus.dma_open_bus = r.read_u32()?;
        bus.iwram_latch = r.read_u32()?;
        bus.dma_deferred = r.read_bool()?;
        bus.dma_deferred_from = r.read_stamp(now, "bus.dma_deferred_from")?;
        bus.access_end = r.read_stamp(now, "bus.access_end")?;
        bus.access_start = r.read_stamp(now, "bus.access_start")?;
        bus.access_rom = r.read_bool()?;
        bus.access_write = r.read_bool()?;
        bus.idle_until = r.read_stamp(now, "bus.idle_until")?;
        bus.imm_at = r.read_stamp(now, "bus.imm_at")?;
        bus.imm_pre = r.read_bool()?;
        bus.imm_post = r.read_bool()?;
        bus.lw_end = r.read_stamp(now, "bus.lw_end")?;
        bus.lw_waits = r.read_i32()? as isize;
        check_range(bus.lw_waits, 0, 1023, "bus.lw_waits")?;
        let intr = &mut self.interrupts;
        intr.gate_open_at = r.read_stamp(now, "intr.gate_open_at")?;
        intr.pipe_raised = r.read_u16()?;
        intr.pipe_new = r.read_u16()?;
        intr.pipe_bits = r.read_u16()?;
        for (v, name) in [
            (intr.pipe_raised, "intr.pipe_raised"),
            (intr.pipe_new, "intr.pipe_new"),
            (intr.pipe_bits, "intr.pipe_bits"),
        ] {
            check_no_undefined_bits(v as u32, 14, name)?;
        }
        intr.pipe_sampled = r.read_bool()?;
        intr.pipe_at = r.read_stamp(now, "intr.pipe_at")?;
        intr.pipe_due = r.read_stamp(now, "intr.pipe_due")?;
        intr.stall_from = r.read_stamp(now, "intr.stall_from")?;
        intr.stall_to = r.read_stamp(now, "intr.stall_to")?;
        intr.stall_pushed = r.read_bool()?;
        let tim = &mut self.timer;
        for i in 0..4usize {
            tim.tm_pre[i] = r.read_u16()?;
            tim.tmd_prev[i] = r.read_u16()?;
            tim.tmd_write_cycle[i] = r.read_stamp(now, "timer.tmd_write_cycle")?;
        }
        self.dma.video_active = r.read_bool()?;
        for i in 0..4usize {
            self.dma.imm_due[i] = r.read_stamp(now, "dma.imm_due")?;
        }
        self.mmio.memctrl = r.read_u32()?;
        let pf = r.read_u8()?;
        check_range(pf as isize, 0, 1, "mmio.postflg")?;
        self.mmio.postflg = pf;
        self.apu.channel1.arm_delay = r.read_u32()?;
        self.apu.channel2.arm_delay = r.read_u32()?;
        self.apu.channel3.arm_delay = r.read_u32()?;
        self.apu.channel4.arm_delay = r.read_u32()?;
        let owed = r.read_u32()? as isize;
        check_range(owed, 0, 1 << 20, "ppu.frame")?;
        self.ppu.frame = owed;
        let intr = &mut self.interrupts;
        if rev >= 12 {
            intr.pipe2_raised = r.read_u16()?;
            intr.pipe2_new = r.read_u16()?;
            check_no_undefined_bits(intr.pipe2_raised as u32, 14, "intr.pipe2_raised")?;
            check_no_undefined_bits(intr.pipe2_new as u32, 14, "intr.pipe2_new")?;
            intr.pipe2_at = r.read_stamp(now, "intr.pipe2_at")?;
            intr.pipe2_due = intr.pipe2_at + IRQ_SYNC_DELAY as CycleCount;
        } else {
            intr.pipe2_raised = 0;
            intr.pipe2_new = 0;
        }
        Ok(())
    }

    /// Rev <= 8: what that build dropped at load stays dropped; what it kept
    /// from the pre-load machine starts as on a fresh boot -- except memory
    /// control and POSTFLG. irq_line and the fetch page are settled in
    /// gba_apply_state.
    pub fn default_inflight_state(&mut self) {
        let cpu = &mut self.cpu;
        cpu.irq_line_at = 0;
        cpu.refill_pending = false;
        cpu.copy_cont_pc = 0;
        cpu.copy_cont_regs = [0u32, 0, 0];
        let bus = &mut self.bus;
        bus.sync_bits &= 8u8; // load_irq_state derived bit 3
        bus.window_closing = false;
        bus.dma_end_at = 0;
        bus.dma_held = 0;
        bus.dma_request_at = 0;
        bus.dma_has_run = false;
        bus.dma_open_bus = 0;
        bus.iwram_latch = 0;
        bus.dma_deferred = false;
        bus.dma_deferred_from = 0;
        bus.access_end = 0;
        bus.access_start = 0;
        bus.access_rom = false;
        bus.access_write = false;
        bus.idle_until = 0;
        bus.imm_at = 0;
        bus.imm_pre = false;
        bus.imm_post = false;
        bus.lw_end = 0;
        bus.lw_waits = 0;
        let intr = &mut self.interrupts;
        intr.gate_open_at = 0;
        intr.pipe_raised = 0;
        intr.pipe2_raised = 0;
        intr.pipe2_new = 0;
        intr.pipe_new = 0;
        intr.pipe_bits = 0;
        intr.pipe_sampled = false;
        intr.pipe_at = 0;
        intr.pipe_due = 0;
        intr.stall_from = 0;
        intr.stall_to = 0;
        intr.stall_pushed = false;
        for i in 0..4usize {
            self.timer.tmd_prev[i] = 0;
            self.timer.tmd_write_cycle[i] = 0; // tm_pre: load_timer_state set it to tm
        }
        self.dma.video_active = false;
        for i in 0..4usize {
            self.dma.imm_due[i] = 0;
        }
        // arm_delay: apu_extract_state_events set the current period;
        // ppu.frame: load_ppu_state cleared it
    }
}

// ---- The PSG's in-flight state (rev 10) ----

impl Writer {
    /// An absolute deadline as its distance from the payload's clock, which may
    /// be negative for a stamp in the past; GBA_NO_STEP as a flag.
    pub fn gba_savestate_write_deadline(&mut self, at: CycleCount, now: CycleCount) {
        self.write_bool(at != GBA_NO_STEP);
        self.write_i32(if at == GBA_NO_STEP { 0i32 } else { (at as i64 - now as i64) as i32 });
    }
}

impl Reader {
    pub fn gba_savestate_read_deadline(&mut self, now: CycleCount, field: &str) -> Result<CycleCount, StateError> {
        let pending = self.read_bool()?;
        let d = self.read_i32()? as i64;
        if !pending {
            return Ok(GBA_NO_STEP);
        }
        // Every one carried is settled at the frame rebase (a stamp older than the
        // frame is dropped there), so it is within a frame of the clock.
        check_range(d as isize, -(1 << 20), 1 << 20, field)?;
        if now as i64 + d < 0 {
            return Ok(GBA_NO_STEP);
        }
        Ok((now as i64 + d) as CycleCount)
    }
}

impl Gba {
    pub fn save_psg_state(&self, w: &mut Writer) {
        w.write_tag(GBA_SEC_PSG);
        let now = self.scheduler.cycles;
        let apu = &self.apu;
        let ch1 = &apu.channel1;
        w.write_bool(ch1.s0_slow);
        w.write_u8(ch1.s0_anchor | (ch1.s0_after_shift << 5));
        w.write_bool(ch1.sweep_armed);
        w.gba_savestate_write_deadline(ch1.kill_at, now);
        w.gba_savestate_write_deadline(apu.power_on_at, now);
        w.write_u8(ch1.sample_bit);
        w.write_u8(apu.channel2.sample_bit);
        w.write_bool(ch1.env_extra_tick != 0);
        w.write_bool(apu.channel2.env_extra_tick != 0);
        w.write_bool(apu.channel4.env_extra_tick != 0);
        w.write_u16(apu.channel4.div_counter);
        w.gba_savestate_write_deadline(apu.channel4.div_next, now);
        w.write_u8(apu.channel3.wave_play_bank);
    }

    /// Rev >= 10.
    pub fn load_psg_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GBA_SEC_PSG)?;
        let now = self.scheduler.cycles;
        let apu = &mut self.apu;
        let ch1 = &mut apu.channel1;
        ch1.s0_slow = r.read_bool()?;
        let anchor = r.read_u8()?;
        ch1.s0_anchor = anchor & 31;
        ch1.s0_after_shift = (anchor >> 5) & 3;
        ch1.sweep_armed = r.read_bool()?;
        ch1.kill_at = r.gba_savestate_read_deadline(now, "ch1.kill_at")?;
        apu.power_on_at = r.gba_savestate_read_deadline(now, "apu.power_on_at")?;
        apu.channel1.sample_bit = r.read_u8()? & 1;
        apu.channel2.sample_bit = r.read_u8()? & 1;
        apu.channel1.env_extra_tick = r.read_bool()? as u8;
        apu.channel2.env_extra_tick = r.read_bool()? as u8;
        apu.channel4.env_extra_tick = r.read_bool()? as u8;
        apu.channel4.div_counter = r.read_u16()?;
        apu.channel4.div_next = r.gba_savestate_read_deadline(now, "ch4.div_next")?;
        apu.channel3.wave_play_bank = r.read_u8()? & 1;
        // Not in the payload: the frame rebase clears it, so it is GBA_NO_STEP at
        // every boundary a state is written on.
        apu.channel1.last_step_at = GBA_NO_STEP;
        apu.channel2.last_step_at = GBA_NO_STEP;
        Ok(())
    }

    /// Rev <= 9: the shift-0 check came from the spare bits (load_apu_state);
    /// no master-on window, and each square's latched output is the one its
    /// position selects.
    pub fn default_psg_state(&mut self) {
        let apu = &mut self.apu;
        apu.power_on_at = GBA_NO_STEP;
        for ch in [&mut *apu.channel1, &mut apu.channel2] {
            ch.sample_bit = PSG_DUTY[(ch.duty & 3) as usize][(ch.wave_duty_position & 7) as usize];
            ch.last_step_at = GBA_NO_STEP;
        }
        for ch in [&mut **apu.channel1, &mut *apu.channel2, &mut *apu.channel4] {
            ch.env_extra_tick = 0;
        }
        apu.channel4.ch4_resync_divisor();
        // The wave channel held the fetched nibble; it holds the byte now. The
        // byte under the pointer is the one it fetched (wave RAM only changes
        // under a catch-up).
        let ch3 = &mut apu.channel3;
        // Revs <= 9 flipped the register's bank bit itself at each wrap.
        ch3.wave_play_bank = ch3.wave_ram_bank & 1;
        ch3.wave_ram_sample_buffer = ch3.wave_ram
            [(ch3.wave_ram_bank & 1) as usize * PSG_WAVE_BANK as usize + ((ch3.wave_ram_position & 31) / 2) as usize];
    }

    // ---- PSG waveform deadlines <-> scheduler events ----

    pub fn apu_arm_state_events(&mut self) {
        // The catch-up guarantees each deadline is in the future (positive delay)
        self.apu_catchup_all();
        macro_rules! arm {
            ($ch:ident, $et:expr) => {
                if self.apu.$ch.next_step != GBA_NO_STEP {
                    let c = (self.apu.$ch.next_step - self.scheduler.cycles) as isize;
                    self.scheduler.schedule(c, $et);
                }
            };
        }
        arm!(channel1, EventType::ApuChannel1);
        arm!(channel2, EventType::ApuChannel2);
        arm!(channel3, EventType::ApuChannel3);
        arm!(channel4, EventType::ApuChannel4);
    }

    pub fn apu_disarm_state_events(&mut self) {
        self.scheduler.clear(EventType::ApuChannel1);
        self.scheduler.clear(EventType::ApuChannel2);
        self.scheduler.clear(EventType::ApuChannel3);
        self.scheduler.clear(EventType::ApuChannel4);
    }

    pub fn apu_extract_state_events(&mut self) {
        // Nim's template substitutes `arm` at its one use, after the clear;
        // so does this macro.
        macro_rules! take {
            ($ch:ident, $et:expr, $arm:expr) => {
                self.apu.$ch.next_step = GBA_NO_STEP;
                for ev in self.scheduler.events() {
                    if ev.kind == $et {
                        self.apu.$ch.next_step = ev.cycles;
                    }
                }
                self.scheduler.clear($et);
                // arm_delay is not recoverable from an event's target; the current
                // period is right except across an unstepped frequency write (one sample
                // off, once). Rev 9 carries it (the in-flight section, read after this).
                let arm: u32 = $arm;
                self.apu.$ch.arm_delay = arm;
            };
        }
        take!(channel1, EventType::ApuChannel1, sq_period(self, Ch1) as u32);
        take!(channel2, EventType::ApuChannel2, sq_period(self, Ch2) as u32);
        take!(channel3, EventType::ApuChannel3, {
            let t = self.apu.channel3.ch3_timer();
            psg_period(self, t) as u32
        });
        take!(channel4, EventType::ApuChannel4, {
            let t = self.apu.channel4.ch4_timer();
            psg_period(self, t) as u32
        });
    }

    // ---- The in-process / file boundary ----
    // `in_process` = true pads the scheduler section to a fixed length so the
    // rewind ring's XOR delta aligns; false for anything that can reach a file.

    pub fn gba_state_payload(&mut self, in_process: bool) -> Vec<u8> {
        let mut w = Writer { buf: Vec::with_capacity(self.payload_len_hint as usize) };
        // Settle an LDM^ glitch (its instruction has not run yet) rather than
        // serialize it: no state carries it, or its event.
        if self.cpu.ldm_glitch != 0 {
            self.ldm_glitch_restore(false);
        }
        self.save_cpu_state(&mut w);
        self.save_bus_state(&mut w);
        w.write_tag(GBA_SEC_SCHED);
        self.apu_arm_state_events();
        self.scheduler.save_to(&mut w, in_process);
        self.apu_disarm_state_events();
        self.save_irq_state(&mut w);
        self.save_mmio_state(&mut w);
        self.save_keypad_state(&mut w);
        self.save_timer_state(&mut w);
        self.save_serial_state(&mut w);
        self.save_dma_state(&mut w);
        self.save_gpio_state(&mut w);
        self.save_ppu_state(&mut w);
        self.save_apu_state(&mut w);
        self.storage.save_storage_state(&mut w);
        self.save_inflight_state(&mut w);
        self.save_psg_state(&mut w);
        w.write_tag(GBA_SEC_END);
        self.payload_len_hint = w.buf.len() as isize;
        w.buf
    }

    /// Rev >= 9: point the fetch cache at the carried page again, keeping the
    /// carried key and costs.
    pub fn restore_fetch_page(&mut self) {
        let page = self.bus.fetch_page;
        if page == 0xFFFFFFFFu32 {
            return;
        }
        let key = self.bus.fetch_key;
        let c16 = self.bus.fetch_c16;
        let c32 = self.bus.fetch_c32;
        let sb = self.bus.sync_bits;
        self.bus.sync_bits = 0; // the windows veto the install; this is not a fetch
        let _ = self.install_fetch_cache(page);
        self.bus.sync_bits = sb;
        self.bus.fetch_key = key;
        self.bus.fetch_c16 = c16;
        self.bus.fetch_c32 = c32;
    }

    // ---- rev <= 3 -> 4: retrofit the HLE IntrWait System-stack frames ----

    pub fn migrate_intr_wait_frame(&mut self) {
        let usp = self.sys_sp();
        // Layout check_intr_wait pops: [usp-16] r4, [usp-12] 0x170, [usp-8] r2,
        // [usp-4] lr.
        let lr = self.sys_lr();
        self.write_word_internal(usp - 4, lr);
        let r2 = self.cpu.r[2];
        self.write_word_internal(usp - 8, r2);
        self.write_word_internal(usp - 12, 0x170u32);
        let r4 = self.cpu.r[4];
        self.write_word_internal(usp - 16, r4);
        self.set_sys_sp(usp - 16);
        // The halt loop's register convention (r4 = 1, r2 = the mirror, lr_sys =
        // 0x34C, as check_intr_wait re-halts with)
        self.cpu.r[4] = 1;
        self.cpu.r[2] = self.read_intr_mirror() as u32;
        self.set_sys_lr(0x34Cu32);
    }
}

// ---- rev <= 12 -> 13: a stub-BIOS call an older build left in progress ----
// The old stub kept IntrWait's wait at 0x1000, other routines in 0xBC0-0x152F
// and 0x3A00-0x3FFF, and pushed a three-word Halt frame. Which calls move,
// which grow and which are refused: docs/dev/savestate_compat.md "Stub-BIOS
// calls in progress (GBA rev 13)".

pub const OLD_INTRWAIT_WAKE: u32 = 0x1004u32; // the instruction after IntrWait's halt
pub const OLD_INTRWAIT_IRQ_LR: u32 = 0x1018u32; // what a handler over the wait returned to
pub const HALT_WAKE: u32 = 0x01B4u32; // hle_bios.s, the same before and after
pub const HALT_IRQ_LRS: [u32; 2] = [0x0174u32, 0x01B8u32];
pub const IRQ_STACK_TOP: u32 = 0x03007FA0u32;
pub const SVC_STACK_TOP: u32 = 0x03007FE0u32;

pub fn old_stub_code(a: u32) -> bool {
    (0x0BC0u32..0x1530u32).contains(&a) || (0x3A00u32..0x4000u32).contains(&a)
}

impl Gba {
    pub fn migrate_old_bios_call(&mut self, rev: u32) -> Result<(), StateError> {
        let refuse = || -> Result<(), StateError> {
            Err(state_error_kind(
                "this save state was saved inside a BIOS call by an older build of dingbat, which this build cannot resume",
                StateRejectKind::Incompatible,
            ))
        };
        if rev >= 4 && self.cpu.halt_resume_charge() != 0 && !self.cpu.halt_resume_pop {
            return refuse();
        }
        let next = self.cpu.r[15] - (if self.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
        let in_irq = CpuMode(self.cpu.cpsr.mode() as u8) == CpuMode::IRQ;
        let irq_sp = if in_irq { self.cpu.r[13] } else { self.cpu.reg_banks[mode_bank(CpuMode::IRQ)][5] };
        // The return addresses of interrupts in flight: 0 = none
        let lr_reg = if in_irq && [0x18u32, 0x128u32].contains(&next) { self.cpu.r[14] } else { 0u32 };
        let framed = (0x03007F00u32..=IRQ_STACK_TOP - 24).contains(&irq_sp);
        let lr_frame = if framed { self.read_word_internal(IRQ_STACK_TOP - 4) } else { 0u32 };
        let mut halt = next == HALT_WAKE;
        for lr in [lr_reg, lr_frame] {
            if lr == 0 || lr == OLD_INTRWAIT_IRQ_LR {
            } else if HALT_IRQ_LRS.contains(&lr) {
                halt = true;
            } else if old_stub_code(lr - 4) {
                return refuse();
            }
        }
        if next != OLD_INTRWAIT_WAKE && old_stub_code(next) {
            return refuse();
        }
        let ssp = self.svc_sp();
        let depth = SVC_STACK_TOP - ssp;
        if halt {
            // Two old Halt frames (one called from a handler over the other): the
            // lower cannot grow
            if depth >= 24 && depth.is_multiple_of(12) {
                return refuse();
            }
            // A call that already pushed four words returns through 0x170 too
            if next != HALT_WAKE && depth == 16 {
                halt = false;
            }
        }
        if halt {
            let v = self.read_word_internal(ssp);
            self.write_word_internal(ssp - 4, v);
            let r11 = self.cpu.r[11];
            self.write_word_internal(ssp, r11);
            if CpuMode(self.cpu.cpsr.mode() as u8) == CpuMode::SVC {
                self.cpu.r[13] = ssp - 4;
            } else {
                self.cpu.reg_banks[mode_bank(CpuMode::SVC)][5] = ssp - 4;
            }
        }
        if next == OLD_INTRWAIT_WAKE {
            self.cpu.r[15] = HLE_BIOS_INTRWAIT_WAKE + 8;
            self.cpu.pipeline.clear();
            // The old wait raised lr to its re-halt address after the wake; today's
            // holds it from before the halt
            self.set_sys_lr(0x34Cu32);
        }
        if lr_reg == OLD_INTRWAIT_IRQ_LR {
            self.cpu.r[14] = HLE_BIOS_INTRWAIT_WAKE + 8;
        }
        if lr_frame == OLD_INTRWAIT_IRQ_LR {
            self.write_word_internal(IRQ_STACK_TOP - 4, HLE_BIOS_INTRWAIT_WAKE + 8);
        }
        Ok(())
    }

    pub fn gba_apply_state(&mut self, payload: &[u8], rev: u32, in_process: bool) -> Result<(), StateError> {
        let mut r = Reader::new(payload.to_vec());
        self.load_cpu_state(&mut r, rev)?;
        // No payload carries an LDM^ glitch (gba_state_payload settles it); one
        // pending in this machine would restore its own registers over the
        // loaded ones
        self.cpu.ldm_glitch = 0;
        if rev < 4 && self.cpu.intr_wait_active() && !self.cpu.halted() {
            return Err(new_state_error(
                "this save state was taken inside a BIOS IntrWait with the interrupt handler still running, under an older HLE stack model that cannot be reconstructed (it would resume with a corrupted stack pointer)",
            ));
        }
        self.load_bus_state(&mut r, rev)?;
        self.bus.sd_tw_active = false; // an HLE sound pass's timing is not stored
        // The tilt sensor's latch is not stored: a loaded core reads what a new one
        // does until the game latches again (it latches before each read)
        self.bus.tilt_armed = false;
        self.bus.tilt_x = 0;
        self.bus.tilt_y = 0;
        self.rebased = 0; // the debug clock restarts with the state
        self.wl_unsafe = true; // the waitloop detector starts over
        // Derived, not stored: at a frame boundary it is the executing mode's lead,
        // or 0 while the CPU runs off the gamepak (PF_RUNS_OFF_ROM, cpu.nim)
        let pc_page = bits_range(self.cpu.r[15], 24, 27) as isize;
        self.bus.rom_ahead = if PF_RUNS_OFF_ROM && !(0x8..=0xD).contains(&pc_page) {
            0i8
        } else if self.cpu.cpsr.thumb() {
            4i8
        } else {
            8i8
        };
        r.expect_tag(GBA_SEC_SCHED)?;
        self.scheduler.load_from(&mut r, in_process)?;
        // Only the PPU event chain increments ppu.frame, and a running machine
        // carries exactly one link of it. The H-blank flag event is not a link.
        {
            let mut counts = [0isize; 4];
            for ev in self.scheduler.events() {
                match ev.kind {
                    EventType::PpuStartLine => counts[0] += 1,
                    EventType::PpuStartHBlank => counts[1] += 1,
                    EventType::PpuEndHBlank => counts[2] += 1,
                    EventType::PpuSetHBlankFlag => counts[3] += 1,
                    _ => {}
                }
            }
            let links = counts[0] + counts[1] + counts[2];
            if links == 0 {
                return Err(state_error("save state has no pending PPU event, so its display could never advance"));
            }
            if links > 1 || counts[3] > counts[2] {
                return Err(state_error("save state's PPU events are not one chain"));
            }
        }
        // The prefetch stamp, now that there is a clock to check it against
        {
            let now = self.scheduler.cycles;
            let rfs = self.bus.rom_free_since;
            if rfs >= now {
                if rfs - now > MAX_EVENT_HORIZON {
                    return Err(state_error("save state field 'bus.rom_free_since' is an implausible cycle"));
                }
            } else if now - rfs > MAX_EVENT_OVERDUE {
                self.bus.rom_free_since = now - MAX_EVENT_OVERDUE;
            }
        }
        self.load_irq_state(&mut r)?;
        self.load_mmio_state(&mut r)?;
        self.load_keypad_state(&mut r)?;
        self.load_timer_state(&mut r)?;
        self.load_serial_state(&mut r)?;
        self.load_dma_state(&mut r, rev)?;
        self.load_gpio_state(&mut r, rev)?;
        self.load_ppu_state(&mut r, rev)?;
        self.load_apu_state(&mut r)?;
        self.apu_extract_state_events();
        self.load_storage_state(&mut r)?;
        if rev >= 9 {
            self.load_inflight_state(&mut r, rev)?;
        } else {
            self.default_inflight_state();
        }
        if rev >= 10 {
            self.load_psg_state(&mut r)?;
        } else {
            self.default_psg_state();
        }
        r.expect_tag(GBA_SEC_END)?;
        // After the payload, so the stack it writes into is the restored WRAM
        if rev < 4 && self.cpu.intr_wait_active() {
            self.migrate_intr_wait_frame();
        }
        if rev < 13 && self.bus.stub_bios {
            self.migrate_old_bios_call(rev)?;
        }
        if rev < 9 {
            // Rev <= 8 did not carry irq_line: recompute it, but keep
            // halted/halt_wake/stopped. With a check pending, irq_line is taken as
            // low; with none pending the recompute is exact.
            let check_pending = self.scheduler.has_event(EventType::Interrupts);
            let halted_ = self.cpu.halted();
            let wake = self.cpu.halt_wake();
            let stopped = self.cpu.stopped;
            self.check_interrupts();
            self.cpu.set_halted(halted_);
            self.cpu.set_halt_wake(wake);
            self.cpu.stopped = stopped;
            if check_pending {
                self.cpu.set_irq_line(false);
            }
        }
        // The WAITCNT timing tables are derived (memory control is loaded by now)
        let waitcnt = self.mmio.waitcnt;
        self.update_waitcnt(waitcnt);
        if rev >= 9 {
            self.restore_fetch_page();
        }
        // The audio HLE shadow mixers are not serialized (state files are
        // byte-identical with the HLE on or off); they re-latch from restored RAM.
        if self.mp2k.is_some() {
            self.mp2k_state_loaded();
        }
        #[cfg(feature = "gsbon")]
        if self.gs_bon.is_some() {
            self.gs_state_loaded();
        }
        Ok(())
    }
}

/// Header "ROM size" slot: a validation tag only, kept at the historical
/// 32 MB constant. ROM identity is gba_rom_checksum.
pub const GBA_STATE_ROM_TAG: u32 = 0x02000000u32;

impl Gba {
    /// ROM identity: hash of the first 1 MB of the ROM file, cached at load.
    pub fn gba_rom_checksum(&self) -> u32 {
        self.cartridge.rom_identity
    }

    /// Whole-ROM identity, written in a trailer and matched when a state has one.
    pub fn gba_whole_rom(&self) -> WholeRom {
        WholeRom {
            known: true,
            hash: self.cartridge.rom_identity_whole,
            size: core::cmp::max(self.cartridge.rom_size, 0) as u32,
        }
    }

    /// Identities older builds computed for this cart, accepted on read only.
    pub fn gba_legacy_rom_checksums(&self) -> Vec<u32> {
        let mut result: Vec<u32> = Vec::new();
        let sz = self.cartridge.rom_size;
        if sz <= 0 || sz >= 0x100000 {
            return Vec::new();
        }
        let current = self.gba_rom_checksum();

        let add_legacy = |s: &mut Vec<u32>, v: u32| {
            if v != current && !s.contains(&v) {
                s.push(v);
            }
        };

        // (a) next_pow2 buffer with a 32 KB floor, zero-filled past the file.
        {
            let mut pad: isize = 0x8000;
            while pad < sz {
                pad <<= 1;
            }
            let n = core::cmp::min(pad, 0x100000);
            let mut h = 0x811C9DC5u32;
            for a in 0..n {
                let b = if a < sz { self.cartridge.rom[a as usize] } else { 0u8 };
                h = (h ^ b as u32) * 0x01000193u32;
            }
            add_legacy(&mut result, h);
        }

        // (b) a flat 32 MB buffer pre-filled with the open-bus pattern, the file at
        //     the front, [sz, next_pow2) zeroed (empty when sz is a power of two).
        let mut pow2: isize = 1;
        while pow2 < sz {
            pow2 <<= 1;
        }
        let mut h = 0x811C9DC5u32;
        for a in 0..0x100000isize {
            let b = if a < sz {
                self.cartridge.rom[a as usize]
            } else if a < pow2 {
                0u8
            } else {
                rom_open_bus(a as u32)
            };
            h = (h ^ b as u32) * 0x01000193u32;
        }
        add_legacy(&mut result, h);
        result
    }

    /// Raw in-process payload (padded, no header); frame boundaries only.
    pub fn state_payload(&mut self) -> Vec<u8> {
        self.gba_state_payload(true)
    }

    /// Apply a state_payload. Err on corrupt input, no rollback.
    pub fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        self.gba_apply_state(payload, GBA_PAYLOAD_VERSION, true)
    }

    /// As above for an older revision (format tests exercise migrations).
    pub fn apply_state_payload_rev(&mut self, payload: &[u8], rev: u32) -> Result<(), StateError> {
        self.gba_apply_state(payload, rev, true)
    }
}

pub const GBA_THUMB_W: isize = 120;
pub const GBA_THUMB_H: isize = GBA_THUMB_W * 160 / 240; // preserve 3:2 -> 120x80

impl Gba {
    pub fn gba_thumbnail(&self) -> Vec<u8> {
        downscale_bgr555(&self.ppu.framebuffer, 240, 160, GBA_THUMB_W, GBA_THUMB_H)
    }

    /// Full state image (header + payload + the whole-ROM trailer), the .state
    /// file format. (Nim default: thumbnail = false.)
    pub fn state_bytes(&mut self, thumbnail: bool) -> Vec<u8> {
        self.state_image(thumbnail, true)
    }

    /// state_bytes, its payload hash left 0 unless `hashed` (seal_state).
    pub fn state_image(&mut self, thumbnail: bool, hashed: bool) -> Vec<u8> {
        let payload = self.gba_state_payload(false);
        let cs = self.gba_rom_checksum();
        let thumb = if thumbnail { self.gba_thumbnail() } else { Vec::new() };
        let (w, h) = if thumbnail { (GBA_THUMB_W as u16, GBA_THUMB_H as u16) } else { (0, 0) };
        let whole = self.gba_whole_rom();
        make_state_image(CoreKind::Gba, cs, GBA_STATE_ROM_TAG, &payload, (&thumb, w, h), whole, hashed)
    }

    /// Apply a validated payload, restoring the live machine if it fails midway.
    pub fn gba_apply_checked(&mut self, payload: &[u8], rev: u32) -> bool {
        // A copy, not the machine's own state: putting that back would pass
        // the checks a load applies, which a long-running machine may not.
        let rom = std::mem::take(&mut self.cartridge.rom);
        let backup = Box::new(self.clone());
        self.cartridge.rom = rom;
        match self.gba_apply_state(payload, rev, false) {
            Ok(()) => {
                self.state_refusal.start();
                return true;
            }
            Err(e) => {
                let rom = std::mem::take(&mut self.cartridge.rom);
                *self = *backup;
                self.cartridge.rom = rom;
                self.refuse_state(&e);
            }
        }
        false
    }

    /// Header validation against this cart, including legacy ROM identities.
    /// (Nim default: origin = "state data".)
    pub fn parse_state_image(&self, data: &[u8], origin: &str) -> Result<StatePayload, StateError> {
        let cs = self.gba_rom_checksum();
        let legacy = self.gba_legacy_rom_checksums();
        let whole = self.gba_whole_rom();
        parse_state_payload(data, CoreKind::Gba, cs, GBA_STATE_ROM_TAG, origin, &legacy, whole)
    }

    /// The whole-ROM identity; the desktop names slot files by it.
    pub fn state_rom_identity(&self) -> u32 {
        self.cartridge.rom_identity_whole
    }

    /// What builds before the whole-ROM identity named slot files by.
    pub fn state_prior_rom_identity(&self) -> u32 {
        self.gba_rom_checksum()
    }

    /// Whether a state image names this cart.
    // Result because serialize.rs's state_names_rom can fail (see there).
    pub fn state_is_for(&self, data: &[u8]) -> Result<bool, StateError> {
        let cs = self.gba_rom_checksum();
        let legacy = self.gba_legacy_rom_checksums();
        let whole = self.gba_whole_rom();
        state_names_rom(data, CoreKind::Gba, cs, GBA_STATE_ROM_TAG, &legacy, whole)
    }

    fn refuse_state(&mut self, e: &StateError) {
        self.state_refusal.refuse(e);
        echo!("Load state failed: {}", e.msg);
    }

    /// Validate and apply a full state image. Mirrors load_state's rollback.
    pub fn load_state_bytes(&mut self, data: &[u8]) -> bool {
        self.state_refusal.start();
        let image = match self.parse_state_image(data, "state data") {
            Ok(i) => i,
            Err(e) => {
                self.refuse_state(&e);
                return false;
            }
        };
        self.gba_apply_checked(&image.payload, image.rev)
    }

    /// Write the full state to path; frame boundary only. False on failure.
    pub fn save_state(&mut self, path: &str, thumbnail: bool) -> bool {
        let res = if thumbnail {
            let cs = self.gba_rom_checksum();
            let payload = self.gba_state_payload(false);
            let thumb = self.gba_thumbnail();
            let whole = self.gba_whole_rom();
            write_state_file(
                path,
                CoreKind::Gba,
                cs,
                GBA_STATE_ROM_TAG,
                &payload,
                (&thumb, GBA_THUMB_W as u16, GBA_THUMB_H as u16),
                whole,
            )
        } else {
            let cs = self.gba_rom_checksum();
            let payload = self.gba_state_payload(false);
            let whole = self.gba_whole_rom();
            write_state_file_plain(path, CoreKind::Gba, cs, GBA_STATE_ROM_TAG, &payload, whole)
        };
        match res {
            Ok(()) => true,
            Err(e) => {
                self.state_refusal.note(&e.to_string());
                echo!("Save state failed: {}", e);
                false
            }
        }
    }

    /// Restore state from path; frame boundary only.
    pub fn load_state(&mut self, path: &str) -> bool {
        self.state_refusal.start();
        let cs = self.gba_rom_checksum();
        let legacy = self.gba_legacy_rom_checksums();
        let whole = self.gba_whole_rom();
        let image = match read_state_payload(path, CoreKind::Gba, cs, GBA_STATE_ROM_TAG, &legacy, whole) {
            Ok(i) => i,
            Err(e) => {
                self.refuse_state(&e);
                return false;
            }
        };
        self.gba_apply_checked(&image.payload, image.rev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_load_leaves_the_machine_as_it_was() {
        let rom = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/roms/linktest.gba")).unwrap();
        let mut g = new_gba_from_bytes(rom, None, None, false, true, false).unwrap();
        g.post_init().unwrap();
        for _ in 0..3 {
            g.step_frame();
        }
        let before = g.state_bytes(false);
        let good = g.gba_state_payload(false);
        g.step_frame();
        let own = g.state_bytes(false);
        assert!(own != before);
        let cs = g.gba_rom_checksum();
        let whole = g.gba_whole_rom();
        let bad = make_state_bytes_plain(CoreKind::Gba, cs, GBA_STATE_ROM_TAG, &good[..good.len() - 1], whole);
        assert!(!g.load_state_bytes(&bad));
        assert!(g.state_bytes(false) == own);
    }
}
