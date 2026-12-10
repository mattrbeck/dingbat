use super::*;

pub fn mode_bank(m: CpuMode) -> isize {
    // Dispatch on the raw ordinal: `m` can hold any 5-bit pattern.
    match m {
        modeUSR | modeSYS => 0,
        modeFIQ => 1,
        modeIRQ => 2,
        modeSVC => 3,
        modeABT => 4,
        modeUND => 5,
        _ => UNDEF_BANK,
    }
}

impl Gba {
    // PORT: Nim builds the CPU and calls clear_pipeline on it before returning
    // it; here the half-built CPU is installed in `gba.cpu` for that call and
    // taken back out (PORT_NOTES, component constructors). The caller assigns it.
    pub fn new_cpu(&mut self) -> CPU {
        let mut result = CPU {
            cpsr: PSR(modeSYS.0 as u32),
            spsr: PSR(modeSYS.0 as u32),
            pipeline: Pipeline::default(),
            halted_v: false,
            attempt_waitloop_detection: true,
            cache_waitloop_results: true,
            branch_dest: 0,
            entered_waitloop: false,
            wl_cross_events: true,
            wlt: Box::new(WLTables::default()),
            ..Default::default()
        };
        for i in 0..=15 {
            result.r[i] = 0;
        }
        for bank in 0..=5 {
            for reg in 0..=6 {
                result.reg_banks[bank][reg] = 0;
            }
            result.spsr_banks[bank] = modeSYS.0 as u32;
        }
        result.waitloop_instr_lut = build_waitloop_lut();
        self.cpu = result;
        self.clear_pipeline();
        core::mem::take(&mut self.cpu)
    }

    pub fn skip_bios(&mut self) {
        self.cpu.reg_banks[mode_bank(modeUSR) as usize][5] = 0x03007F00u32;
        self.cpu.r[13] = 0x03007F00u32;
        self.cpu.reg_banks[mode_bank(modeIRQ) as usize][5] = 0x03007FA0u32;
        self.cpu.reg_banks[mode_bank(modeSVC) as usize][5] = 0x03007FE0u32;
        self.cpu.r[15] = 0x08000000u32;
        // The BIOS branches to the entry point, leaving it in LR
        self.cpu.r[14] = 0x08000000u32;
        self.ppu.dispcnt = DISPCNT(0x0080u16);
        self.mmio.postflg = 1;
        self.timer.tm[0] = 0xFF8Bu16;
        self.timer.tm_pre[0] = 0xFF8Bu16;
        self.bus.bios_latch = 0xE129F000u32;
        self.clear_pipeline();
    }

    pub fn switch_mode(&mut self, new_mode: CpuMode) {
        if self.cpu.ldm_glitch != 0 {
            self.ldm_glitch_restore(true);
        }
        let old_mode = CpuMode(self.cpu.cpsr.mode() as u8);
        if new_mode == old_mode {
            return;
        }
        let new_bank = mode_bank(new_mode);
        let old_bank = mode_bank(old_mode);
        // r8-r12 and the SPSR of the empty bank are the user bank's (UNDEF_BANK)
        let new_high = if new_bank == UNDEF_BANK { 0 } else { new_bank };
        let old_high = if old_bank == UNDEF_BANK { 0 } else { old_bank };
        if new_mode == modeFIQ || old_mode == modeFIQ {
            let old_fiq: usize = if old_mode == modeFIQ { 1 } else { 0 };
            let new_fiq: usize = if new_mode == modeFIQ { 1 } else { 0 };
            for idx in 0..=4usize {
                self.cpu.reg_banks[old_fiq][idx] = self.cpu.r[8 + idx];
                self.cpu.r[8 + idx] = self.cpu.reg_banks[new_fiq][idx];
            }
        }
        self.cpu.reg_banks[old_bank as usize][5] = self.cpu.r[13];
        self.cpu.reg_banks[old_bank as usize][6] = self.cpu.r[14];
        self.cpu.spsr_banks[old_high as usize] = self.cpu.spsr.0;
        if new_bank == UNDEF_BANK {
            self.cpu.reg_banks[UNDEF_BANK as usize][5] = 0;
            self.cpu.reg_banks[UNDEF_BANK as usize][6] = 0;
        }
        self.cpu.r[13] = self.cpu.reg_banks[new_bank as usize][5];
        self.cpu.r[14] = self.cpu.reg_banks[new_bank as usize][6];
        // Load the destination mode's banked SPSR and nothing else.
        self.cpu.spsr = PSR(self.cpu.spsr_banks[new_high as usize]);
        self.cpu.cpsr.set_mode(new_mode.0 as u32);
        if new_bank == UNDEF_BANK {
            self.scheduler.clear(etUndefMode);
            self.scheduler.schedule(self.bus.cycles + 1, etUndefMode);
        } else if old_bank == UNDEF_BANK {
            self.scheduler.clear(etUndefMode);
        }
    }

    pub fn undef_mode_tick(&mut self) {
        if mode_bank(CpuMode(self.cpu.cpsr.mode() as u8)) != UNDEF_BANK {
            return;
        }
        self.cpu.r[13] = 0;
        self.cpu.r[14] = 0;
        self.scheduler.schedule(if self.cpu.halted() { 256 } else { 1 }, etUndefMode);
    }

    pub fn irq(&mut self) {
        if !self.cpu.cpsr.irq_disable() {
            self.irq_enter();
        }
    }

    pub fn irq_enter(&mut self) {
        self.cpu.wl_volatile_at = 0; // a handler can stop what made a loop volatile
        self.cpu.irq_count += 1;
        {
            // PORT: dropped when defined(irqlog)
            // Taken between an LDM^ and its next instruction: the entry is that
            // instruction, and it reads none of the glitched registers.
            if self.cpu.ldm_glitch != 0 {
                self.ldm_glitch_restore(false);
            }
            let lr = self.cpu.r[15] - (if self.cpu.cpsr.thumb() { 0u32 } else { 4u32 });
            let mut inflight: isize = 0;
            let hle_body =
                self.cpu.halt_resume_charge() != 0 && !self.cpu.halt_resume_pop && lr - 4 == self.cpu.halt_resume_addr;
            if !self.cpu.halt_wake() && !hle_body {
                let page = bits_range(lr, 24, 27) as isize;
                if (8..=13).contains(&page) {
                    // A hot stream has not stamped where the gamepak went idle.
                    self.rom_cool();
                    if IRQ_FETCH_VIA_PREFETCH
                        && self.bus.prefetch_on
                        && (!self.bus.pf_paused || (IRQ_FETCH_STOPPED_BUFFER && self.bus.pf_count > 0))
                        && self.bus.rom_next_addr == lr - 4
                    {
                        let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
                        let halves = if self.cpu.cpsr.thumb() { 1 } else { 2 };
                        inflight = core::cmp::max(0, self.pf_serve(now, page, halves) - 1);
                    } else if IRQ_INFLIGHT_SEQ {
                        let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
                        let seq = self.bus.rom_next_addr == lr - 4 && now == self.bus.rom_free_since;
                        inflight = if self.cpu.cpsr.thumb() {
                            (if seq { self.bus.wait16_s[page as usize] } else { self.bus.wait16_n[page as usize] })
                                as isize
                                - 1
                        } else {
                            (if seq { self.bus.wait32_s[page as usize] } else { self.bus.wait32_n[page as usize] })
                                as isize
                                - 1
                        };
                    } else {
                        inflight = 2 * self.bus.wait16_s[page as usize] as isize;
                    }
                } else if page == 2 {
                    inflight = (if self.cpu.cpsr.thumb() {
                        self.bus.wait16_n[2] as isize
                    } else {
                        self.bus.wait32_n[2] as isize
                    }) - 1;
                }
            }
            // PORT: dropped when defined(itrace)
            let old_cpsr = self.cpu.cpsr;
            self.switch_mode(modeIRQ);
            self.cpu.spsr = old_cpsr;
            self.cpu.cpsr.set_thumb(false);
            self.cpu.cpsr.set_irq_disable(true);
            self.set_reg(14, lr);
            self.set_reg(15, 0x18u32);
            self.add_cycles(IRQ_ENTRY_EXTRA);
            if inflight != 0 {
                self.add_cycles(inflight);
            }
        }
    }

    pub fn und(&mut self) {
        // Undefined Instruction trap; LR_und = the instruction after the faulting one.
        let lr = self.cpu.r[15] - (if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 });
        let old_cpsr = self.cpu.cpsr;
        self.switch_mode(modeUND);
        self.cpu.spsr = old_cpsr;
        self.cpu.cpsr.set_thumb(false);
        self.cpu.cpsr.set_irq_disable(true);
        self.set_reg(14, lr);
        self.set_reg(15, 0x04u32);
    }

    #[inline]
    pub fn fill_pipeline(&mut self) {
        if self.cpu.cpsr.thumb() {
            let pc = self.cpu.r[15] & !1u32;
            if self.cpu.pipeline.size == 0 {
                let v = self.fetch_half(pc - 2) as u32;
                if bits_range(pc - 2, 24, 27) == 0 && (self.bus.sync_bits & SB_SWAP) == 0 {
                    self.bus.bios_latch = v | (v << 16);
                }
                self.cpu.pipeline.push(v);
            }
            if self.cpu.pipeline.size == 1 {
                let v = self.fetch_half(pc) as u32;
                if bits_range(pc, 24, 27) == 0 && (self.bus.sync_bits & SB_SWAP) == 0 {
                    self.bus.bios_latch = v | (v << 16);
                }
                self.cpu.pipeline.push(v);
            }
        } else {
            let pc = self.cpu.r[15] & !3u32;
            if self.cpu.pipeline.size == 0 {
                let v = self.fetch_word(pc - 4);
                if bits_range(pc - 4, 24, 27) == 0 && (self.bus.sync_bits & SB_SWAP) == 0 {
                    self.bus.bios_latch = v;
                }
                self.cpu.pipeline.push(v);
            }
            if self.cpu.pipeline.size == 1 {
                let v = self.fetch_word(pc);
                if bits_range(pc, 24, 27) == 0 && (self.bus.sync_bits & SB_SWAP) == 0 {
                    self.bus.bios_latch = v;
                }
                self.cpu.pipeline.push(v);
            }
        }
    }

    #[inline(never)]
    pub fn contend_refill(&mut self, s: isize) {
        self.bus.contended_access = true;
        self.bus.dyn_cont = true;
        let target = self.cpu.r[15] & (if self.cpu.cpsr.thumb() { !1u32 } else { !3u32 });
        let step = if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
        for f in 0u32..=1u32 {
            self.add_cycles(s);
            let is32 = !self.cpu.cpsr.thumb();
            let w = self.contend_wait(target + f * step, is32, s);
            self.add_cycles(w);
        }
        self.cpu.r[15] += if self.cpu.cpsr.thumb() { 4u32 } else { 8u32 };
        if IRQ_LAST_WAITS {
            if (self.bus.sync_bits & 8) != 0 {
                self.note_waits(s);
            }
        }
    }

    #[inline(never)]
    pub fn window_refill(&mut self, s: isize) {
        let step = if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
        // A burst granted at a fetch's end finds that fetch on the bus: r15 moves
        // on after each sync, not before.
        for _ in 0..=1 {
            self.add_cycles(s);
            self.window_fetch_sync(s);
            self.cpu.r[15] += step;
        }
        if IRQ_LAST_WAITS {
            if (self.bus.sync_bits & 8) != 0 {
                self.note_waits(s);
            }
        }
    }

    // PORT: Nim `leave_rom(bus: Bus; old_ahead)`; the bus's back-reference makes
    // it take the machine.
    #[inline(never)]
    pub fn leave_rom(&mut self, old_ahead: i8) {
        self.rom_cool();
        if self.bus.prefetch_on
            && !self.bus.pf_paused
            && self.bus.fetch_page - 0x8 <= 5
            && (self.bus.rom_next_addr & 1) == 0
        {
            self.bus.rom_next_addr = (self.bus.rom_next_addr + old_ahead as u32) | 1;
        } else {
            self.bus.rom_next_addr = 1;
        }
    }

    #[inline(never)]
    pub fn refill_from_head(&mut self, page: isize, noting: bool) -> bool {
        let head = self.bus.rom_next_addr & !1u32;
        let mut thumb = self.cpu.cpsr.thumb();
        if !thumb && self.cpu.spsr.thumb() {
            let b = mode_bank(CpuMode(self.cpu.cpsr.mode() as u8));
            if b != 0 && b != UNDEF_BANK {
                if (self.cpu.r[15] & !1u32) == head {
                    thumb = true;
                } else if (self.cpu.r[15] & 2u32) != 0 {
                    // Not the head, and a halfword only a Thumb return reaches.
                    return false;
                }
            }
        }
        let target = self.cpu.r[15] & (if thumb { !1u32 } else { !3u32 });
        if !self.bus.prefetch_on || self.bus.pf_paused || head != target {
            return false;
        }
        let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
        if now <= self.bus.rom_free_since {
            return false;
        }
        let halves: isize = if thumb { 1 } else { 2 };
        let first = self.pf_serve(now, page, halves);
        let last = self.pf_serve(now + first as CycleCount, page, halves);
        self.bus.cycles += first + last;
        if IRQ_LAST_WAITS {
            if noting {
                self.note_waits(last);
            }
        }
        self.bus.rom_next_addr = target;
        if thumb {
            self.cpu.r[15] = target + 4;
            if !self.cpu.cpsr.thumb() {
                self.cpu.ret_refilled_thumb = true;
                self.cpu.ret_refill_at = target;
            }
        } else {
            self.cpu.r[15] = target + 8;
        }
        self.bus.rom_ahead = if thumb { 4i8 } else { 8i8 };
        self.bus.rom_hot = self.bus.rom_free_since == self.scheduler.cycles + self.bus.cycles as CycleCount;
        true
    }

    #[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
    pub fn clear_pipeline(&mut self) {
        #[cfg(feature = "cpu_testbus")]
        {
            // The test bus has no regions, prefetcher or waits: note the refill
            // and move r15.
            gba_testbus_refill.with(|h| h.get()).unwrap()(self);
            self.cpu.pipeline.clear();
            self.cpu.refill_pending = true;
            self.cpu.r[15] += if self.cpu.cpsr.thumb() { 4u32 } else { 8u32 };
            return;
        }
        if IMM_FETCH_WAIT {
            if self.bus.imm_pre {
                self.imm_refill_handover();
            }
        }
        self.cpu.pipeline.clear();
        self.cpu.refill_pending = true;
        // Refill = two sequential fetches at the destination.
        let page = bits_range(self.cpu.r[15], 24, 27) as isize;
        // The refill's prefetch check needs the lead the branch ran at.
        let old_ahead = self.bus.rom_ahead;
        self.bus.rom_ahead = if self.cpu.cpsr.thumb() { 4i8 } else { 8i8 };
        if page < 0x8 || page > 0xD {
            // Leaving the gamepak: the CPU stops fetching from it.
            if PF_RUNS_OFF_ROM {
                if old_ahead != 0 {
                    self.leave_rom(old_ahead);
                } else if (self.bus.rom_next_addr & 1) == 0 {
                    self.bus.rom_next_addr = 1;
                }
                self.bus.rom_ahead = 0;
            } else {
                self.bus.rom_next_addr = 1;
            }
            self.bus.rom_hot = false;
        }
        if ROM_REFILL_ORDERED {
            if page >= 0x8 && page <= 0xD && (ROM_REFILL_ORDERED_PF || !self.bus.prefetch_on) {
                // The refill in the console's order: N at the target, S after it.
                // IRQ_LAST_WAITS: decided before the catch-up, which can run the
                // check and close the window.
                let noting = (self.bus.sync_bits & 8) != 0;
                self.catch_up();
                self.rom_cool();
                if PF_RUNS_OFF_ROM {
                    // Back from outside the gamepak onto the prefetcher's head
                    if old_ahead == 0
                        && self.bus.rom_next_addr != 1
                        && (self.bus.rom_next_addr & 1) != 0
                        && (self.bus.sync_bits & 2) == 0
                    {
                        if self.refill_from_head(page, noting) {
                            return;
                        }
                    }
                }
                let (n, s) = if self.cpu.cpsr.thumb() {
                    (self.bus.wait16_n[page as usize] as isize, self.bus.wait16_s[page as usize] as isize)
                } else {
                    (self.bus.wait32_n[page as usize] as isize, self.bus.wait32_s[page as usize] as isize)
                };
                let mut both = n + s;
                let mut last = s; // the refill's second access
                let mut broken = false;
                let mut credit: isize = 0;
                let mut streamed = false; // the refill came through the prefetcher
                let mut windowed = false;
                if DMA_ACCESS_WINDOW {
                    windowed = (self.bus.sync_bits & 2) != 0;
                }
                if !windowed && self.bus.prefetch_on {
                    let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
                    let target = self.cpu.r[15] & !1u32;
                    let from_rom = self.bus.fetch_page - 0x8 <= 5;
                    if from_rom
                        && self.bus.rom_next_addr + old_ahead as u32 == target
                        && (self.cpu.cpsr.thumb() || (target & 2) == 0)
                        && (self.bus.pf_paused || now > self.bus.rom_free_since || self.bus.pf_running)
                    {
                        // A branch to the halfword the prefetcher reads next keeps
                        // the buffer.
                        let halves: isize = if self.cpu.cpsr.thumb() { 1 } else { 2 };
                        let first = self.pf_serve(now, page, halves);
                        last = self.pf_serve(now + first as CycleCount, page, halves);
                        both = first + last;
                        streamed = true;
                    } else if from_rom && !self.bus.pf_paused && now > self.bus.rom_free_since {
                        // Any other target flushes the buffer. A halfword in its
                        // final cycle has committed and the fetch waits it out.
                        let elapsed = (now - self.bus.rom_free_since) as isize;
                        let commit = if elapsed < 64 {
                            ((self.bus.pf_commit[page as usize] >> elapsed) & 1u64) != 0
                        } else {
                            let sp = self.bus.wait16_s[page as usize] as isize;
                            elapsed < 8 * sp && elapsed % sp == sp - 1
                        };
                        if commit && BRANCH_COMMIT_WAIT {
                            both += 1;
                        }
                    }
                }
                if !streamed {
                    // The CPU's own fetches: the prefetcher starts behind them
                    self.bus.pf_paused = false;
                    self.bus.pf_running = false;
                }
                if DMA_ACCESS_WINDOW {
                    if windowed {
                        // Two accesses, each with an end a DMA grant can wait for.
                        self.bus.cycles += n;
                        self.bus.access_rom = true;
                        self.bus.access_write = false;
                        self.catch_up_access(n);
                        both = s;
                        let after_first = self.bus.dma_end_at == self.scheduler.cycles + self.bus.cycles as CycleCount;
                        if after_first {
                            if DMA_KEEPS_PREFETCH && self.bus.prefetch_on && self.bus.dma_first_rom {
                                both = core::cmp::max(1, s - self.bus.dma_held);
                                credit = self.bus.dma_held - (s - both);
                            } else {
                                both = n;
                            }
                        }
                        self.bus.cycles += both;
                        last = both;
                        self.bus.access_rom = true;
                        self.bus.access_write = false;
                        self.catch_up_access(both);
                        both = 0;
                        // One granted at the end of the second leaves the burst
                        // broken for the target's own fetch.
                        if !after_first && self.bus.dma_end_at == self.scheduler.cycles + self.bus.cycles as CycleCount
                        {
                            if DMA_KEEPS_PREFETCH && self.bus.prefetch_on && self.bus.dma_first_rom {
                                credit = self.bus.dma_held;
                            } else {
                                broken = true;
                            }
                        }
                    }
                }
                // PORT: dropped when defined(itrace)
                self.bus.cycles += both;
                if IRQ_LAST_WAITS {
                    if noting {
                        self.note_waits(last);
                    }
                }
                if self.cpu.cpsr.thumb() {
                    self.bus.rom_next_addr = self.cpu.r[15] & !1u32;
                    self.cpu.r[15] += 4;
                } else {
                    self.bus.rom_next_addr = self.cpu.r[15] & !1u32;
                    self.cpu.r[15] += 8;
                }
                if broken {
                    self.bus.rom_next_addr = 1;
                    return;
                }
                if streamed {
                    self.bus.rom_hot = self.bus.rom_free_since == self.scheduler.cycles + self.bus.cycles as CycleCount;
                    return;
                }
                self.bus.rom_free_since = self.scheduler.cycles + self.bus.cycles as CycleCount - credit as CycleCount;
                self.bus.rom_hot = credit == 0;
                return;
            }
        }
        let s = if self.cpu.cpsr.thumb() {
            self.bus.wait16_s[page as usize] as isize
        } else {
            self.bus.wait32_s[page as usize] as isize
        };
        if self.bus.contended[page as usize] {
            self.contend_refill(s);
            return;
        }
        if DMA_ACCESS_WINDOW && REFILL_WINDOW_SPLIT {
            if (self.bus.sync_bits & 2) != 0 {
                self.window_refill(s);
                return;
            }
        }
        self.cpu.r[15] += if self.cpu.cpsr.thumb() { 4u32 } else { 8u32 };
        self.add_cycles(2 * s);
        if IRQ_LAST_WAITS {
            if (self.bus.sync_bits & 8) != 0 {
                self.note_waits(s);
            }
        }
    }

    // PORT: dropped when defined(obuslatch) (obus_drive_pipeline)

    #[inline]
    pub fn read_instr(&mut self) -> u32 {
        self.cpu.refill_pending = false;
        // PORT: dropped when defined(obuslatch)
        if self.cpu.pipeline.size == 0 {
            if self.cpu.cpsr.thumb() {
                self.cpu.r[15] = self.cpu.r[15] & !1u32;
                let fetch_addr = self.cpu.r[15] - 4;
                let v = self.fetch_half(fetch_addr) as u32;
                if bits_range(fetch_addr, 24, 27) == 0 && (self.bus.sync_bits & SB_SWAP) == 0 {
                    // else swap_fetch_half
                    // The BIOS latch is the newest pipeline fetch, two
                    // instructions ahead of execution.
                    let ahead = self.read_half_internal((fetch_addr + 4) & 0x3FFFu32) as u32;
                    self.bus.bios_latch = ahead | (ahead << 16);
                }
                v
            } else {
                // Bit 1 survives: a `bx` to an address with it set leaves the ARM
                // PC there. The fetched word is the aligned one.
                self.cpu.r[15] = self.cpu.r[15] & !1u32;
                let fetch_addr = self.cpu.r[15] - 8;
                let v = self.fetch_word(fetch_addr);
                if bits_range(fetch_addr, 24, 27) == 0 && (self.bus.sync_bits & SB_SWAP) == 0 {
                    // else swap_fetch_word
                    self.bus.bios_latch = self.read_word_internal((fetch_addr + 8) & 0x3FFCu32);
                }
                v
            }
        } else {
            self.cpu.pipeline.shift()
        }
    }

    #[inline(never)]
    pub fn idle_synced(&mut self, n: isize) {
        if IRQ_LAST_WAITS {
            if (self.bus.sync_bits & 23) == 0 {
                // only an interrupt's window
                self.add_cycles(n);
                return;
            }
        }
        if DMA_ACCESS_WINDOW {
            if (self.bus.sync_bits & 18) != 0 {
                self.idle_window(n);
                return;
            }
        }
        if IMM_ACCESS_WAIT {
            if self.bus.imm_post {
                self.catch_up();
                self.imm_post_grant();
            }
        }
        if IMM_IDLE_GRANT {
            let now = self.scheduler.cycles + self.bus.cycles as CycleCount;
            self.bus.imm_idle_from = now;
            self.bus.imm_idle_until = now + n as CycleCount;
            if (self.bus.sync_bits & 4) != 0 && now == self.bus.imm_at && !self.bus.dma_active {
                // The request found the CPU going idle: granted now, and these
                // internal cycles run under the burst.
                self.catch_up();
                self.scheduler.clear(etDMA);
                self.bus.sync_bits = self.bus.sync_bits & !4u8;
                self.bus.imm_pre = false;
                self.request_immediate(true);
                self.run_pending();
            }
        }
        self.add_cycles(n);
    }

    #[inline]
    pub fn idle(&mut self, n: isize) {
        // Internal (I) cycles: no bus access.
        #[cfg(feature = "cpu_testbus")]
        gba_testbus_idle.with(|h| h.get()).unwrap()(self, n);
        if self.bus.sync_bits != 0 {
            self.idle_synced(n);
            return;
        }
        self.add_cycles(n);
    }
}

#[inline]
pub fn mul_i_cycles(rs: u32, signed_early_term: bool) -> isize {
    if rs < 0x100u32 || (signed_early_term && rs >= 0xFFFFFF00u32) {
        1
    } else if rs < 0x10000u32 || (signed_early_term && rs >= 0xFFFF0000u32) {
        2
    } else if rs < 0x1000000u32 || (signed_early_term && rs >= 0xFF000000u32) {
        3
    } else {
        4
    }
}

impl Gba {
    #[inline]
    pub fn set_reg(&mut self, reg: isize, value: u32) -> u32 {
        self.cpu.r[reg as usize] = value;
        if reg == 15 {
            self.clear_pipeline();
        }
        value
    }

    #[inline]
    pub fn set_neg_and_zero_flags(&mut self, value: u32) {
        self.cpu.cpsr.set_negative(bit(value, 31));
        self.cpu.cpsr.set_zero(value == 0);
    }

    #[inline]
    pub fn step_arm(&mut self) {
        self.cpu.r[15] += 4;
    }

    #[inline]
    pub fn step_thumb(&mut self) {
        self.cpu.r[15] += 2;
    }

    #[inline]
    pub fn check_cond(&mut self, cond: u32) -> bool {
        let cpsr = self.cpu.cpsr;
        match cond {
            0x0 => cpsr.zero(),
            0x1 => !cpsr.zero(),
            0x2 => cpsr.carry(),
            0x3 => !cpsr.carry(),
            0x4 => cpsr.negative(),
            0x5 => !cpsr.negative(),
            0x6 => cpsr.overflow(),
            0x7 => !cpsr.overflow(),
            0x8 => cpsr.carry() && !cpsr.zero(),
            0x9 => !cpsr.carry() || cpsr.zero(),
            0xA => cpsr.negative() == cpsr.overflow(),
            0xB => cpsr.negative() != cpsr.overflow(),
            0xC => !cpsr.zero() && cpsr.negative() == cpsr.overflow(),
            0xD => cpsr.zero() || cpsr.negative() != cpsr.overflow(),
            0xE => true,
            _ => false, // NV: reserved on ARMv4T, executes as no-op
        }
    }

    // PORT: `carry_out: ptr bool` -> `&mut bool`. The `log(...)` calls of the
    // shift and ALU helpers are dropped (a no-op template in every build).

    #[inline]
    pub fn lsl(&mut self, word: u32, bits: u32, carry_out: &mut bool) -> u32 {
        if bits == 0 {
            return word;
        }
        if bits < 32 {
            *carry_out = bit(word, (32 - bits) as isize);
            word << bits
        } else if bits == 32 {
            *carry_out = bit(word, 0);
            0u32
        } else {
            *carry_out = false;
            0u32
        }
    }

    #[inline]
    pub fn lsr(&mut self, word: u32, bits: u32, immediate: bool, carry_out: &mut bool) -> u32 {
        let mut b = bits;
        if b == 0 {
            if !immediate {
                return word;
            }
            b = 32;
        }
        if b < 32 {
            *carry_out = bit(word, (b - 1) as isize);
            word >> b
        } else if b == 32 {
            *carry_out = bit(word, 31);
            0u32
        } else {
            *carry_out = false;
            0u32
        }
    }

    #[inline]
    pub fn asr(&mut self, word: u32, bits: u32, immediate: bool, carry_out: &mut bool) -> u32 {
        let mut b = bits;
        if b == 0 {
            if !immediate {
                return word;
            }
            b = 32;
        }
        if b <= 31 {
            *carry_out = bit(word, (b - 1) as isize);
            (word >> b) | ((0xFFFFFFFFu32 * (word >> 31)) << (32 - b))
        } else {
            *carry_out = bit(word, 31);
            0xFFFFFFFFu32 * (word >> 31)
        }
    }

    #[inline]
    pub fn ror(&mut self, word: u32, bits: u32, immediate: bool, carry_out: &mut bool) -> u32 {
        if bits == 0 {
            if !immediate {
                return word;
            }
            // RRX
            let res = (word >> 1) | ((self.cpu.cpsr.carry() as u32) << 31);
            *carry_out = bit(word, 0);
            return res;
        }
        let mut b = bits & 31;
        if b == 0 {
            b = 32; // ROR by 32
        }
        *carry_out = bit(word, (b - 1) as isize);
        (word >> b) | (word << (32 - b))
    }

    #[inline]
    pub fn sub(&mut self, operand_1: u32, operand_2: u32, set_conditions: bool) -> u32 {
        let res = operand_1 - operand_2;
        if set_conditions {
            self.set_neg_and_zero_flags(res);
            self.cpu.cpsr.set_carry(operand_1 >= operand_2);
            self.cpu.cpsr.set_overflow(bit((operand_1 ^ operand_2) & (operand_1 ^ res), 31));
        }
        res
    }

    #[inline]
    pub fn sbc(&mut self, operand_1: u32, operand_2: u32, set_conditions: bool) -> u32 {
        let c = self.cpu.cpsr.carry() as u32;
        let res = operand_1 - operand_2 - 1 + c;
        if set_conditions {
            self.set_neg_and_zero_flags(res);
            self.cpu.cpsr.set_carry(operand_1 as u64 >= operand_2 as u64 + 1 - c as u64);
            self.cpu.cpsr.set_overflow(bit((operand_1 ^ operand_2) & (operand_1 ^ res), 31));
        }
        res
    }

    #[inline]
    pub fn add(&mut self, operand_1: u32, operand_2: u32, set_conditions: bool) -> u32 {
        let res = operand_1 + operand_2;
        if set_conditions {
            self.set_neg_and_zero_flags(res);
            self.cpu.cpsr.set_carry(res < operand_1);
            self.cpu.cpsr.set_overflow(bit(!(operand_1 ^ operand_2) & (operand_2 ^ res), 31));
        }
        res
    }

    #[inline]
    pub fn adc(&mut self, operand_1: u32, operand_2: u32, set_conditions: bool) -> u32 {
        let c = self.cpu.cpsr.carry() as u32;
        let res = operand_1 + operand_2 + c;
        if set_conditions {
            self.set_neg_and_zero_flags(res);
            self.cpu.cpsr.set_carry((res as u64) < operand_1 as u64 + c as u64);
            self.cpu.cpsr.set_overflow(bit(!(operand_1 ^ operand_2) & (operand_2 ^ res), 31));
        }
        res
    }

    // PORT: dropped when defined(pcprofile) (prof_cycles, prof_iwram) and
    // when defined(gsprobe) (gsProbePc, gsProbeLog, gsProbeIn).

    #[inline]
    pub fn wl_crossable(&mut self, land: CycleCount) -> bool {
        if !self.cpu.wl_cross_events
            || (self.cpu.wl_reads_io & IO_OTHER) != 0
            || self.cpu.wl_contended
            || self.cpu.wl_period >= APU_SAMPLE_PERIOD as i64
            || self.cpu.irq_line()
            || (self.bus.sync_bits & !SB_SWAP) != 0
        {
            return false;
        }
        let reads_status = (self.cpu.wl_reads_io & IO_PPU_STATUS) != 0;
        // PORT: Nim iterates `scheduler.due_before(land)` (an inline iterator
        // over the live event buffer) while calling wl_passable(gba); the same
        // walk by index, so the machine is not borrowed across the call.
        let mut i = self.scheduler.nevents - 1;
        while i >= 0 && self.scheduler.evbuf[i as usize].cycles < land {
            let kind = self.scheduler.evbuf[i as usize].kind;
            if kind != etAPUSample
                && (self.cpu.wl_period > WL_CROSS_PERIOD_MAX as i64
                    || !self.wl_passable(kind)
                    || (reads_status && (kind == etPPUSetHBlankFlag || kind == etPPUEndHBlank)))
            {
                return false;
            }
            // StartHBlank books the H-blank raise's interrupt window 31 cycles
            // on: past the iteration only if it is shorter
            if kind == etPPUStartHBlank && self.ppu.dispstat.hblank_irq_enable() && self.cpu.wl_period > 30 {
                return false;
            }
            i -= 1;
        }
        true
    }

    #[inline(never)]
    pub fn waitloop_skip(&mut self, remaining: isize) {
        self.cpu.entered_waitloop = false;
        let boundary = self.scheduler.cycles + remaining as CycleCount;
        // The prefetcher's state at the iteration boundary, time made relative.
        let sig_free = self.bus.rom_free_since as i64 - boundary as i64;
        let sig_bits = (self.bus.rom_hot as u32)
            | ((self.bus.pf_paused as u32) << 1)
            | ((self.bus.pf_running as u32) << 2)
            | ((self.bus.pf_count as u8 as u32) << 8)
            | ((self.bus.rom_ahead as u8 as u32) << 16);
        // ... and took as long by itself: no DMA held the bus and no access
        // waited on the renderer.
        let repeated = self.cpu.wl_bound_addr == self.cpu.wl_addr
            && boundary as i64 - self.cpu.wl_bound == self.cpu.wl_period
            && self.cpu.wl_sig_next == self.bus.rom_next_addr
            && self.cpu.wl_sig_free == sig_free
            && self.cpu.wl_sig_bits == sig_bits
            && self.cpu.wl_bound_dma == self.dma_bursts
            && !self.cpu.wl_contended;
        self.cpu.wl_bound_dma = self.dma_bursts;
        self.cpu.wl_bound_addr = self.cpu.wl_addr;
        self.cpu.wl_bound = boundary as i64;
        self.cpu.wl_sig_next = self.bus.rom_next_addr;
        self.cpu.wl_sig_free = sig_free;
        self.cpu.wl_sig_bits = sig_bits;
        if boundary >= self.scheduler.next_event || !self.cpu.wl_skip_ok || !repeated {
            sched_tick(self, remaining);
            return;
        }
        if (self.bus.sync_bits & !SB_SWAP) != 0 {
            // An access window is open: a skip leaves a stale stamp.
            sched_tick(self, remaining);
            return;
        }
        if self.dispatch_count != self.cpu.wl_dispatch_mark {
            // The verdict came before the branch's refill, which caught the bus
            // up and ran events after the loop's read.
            let mut quiet = false;
            if WL_QUIET_EVENTS {
                quiet = self.cpu.wl_quiet && !self.wl_unsafe && !self.cpu.irq_line();
            }
            if !quiet {
                sched_tick(self, remaining);
                return;
            }
        }
        let period = self.cpu.wl_period as CycleCount;
        let mut at = boundary;
        loop {
            at += (self.scheduler.next_event - at) / period * period;
            self.scheduler.cycles = at;
            let land = at + period;
            if !self.wl_crossable(land) {
                break;
            }
            while self.scheduler.next_event < land {
                // PORT: dropped when defined(wlcheck)
                self.scheduler.cycles = self.scheduler.next_event;
                sched_call_current(self);
            }
            at = land;
            self.scheduler.cycles = at;
        }
        let adv = at - boundary;
        // PORT: dropped when defined(wlcheck) and when defined(wltrace)
        self.cpu.wl_bound = at as i64; // the loop starts there, in the same state
        if adv > 0 {
            self.bus.rom_free_since += adv;
            self.cpu.wl_time += adv as i64;
            if self.cpu.dyn_key == self.cpu.wl_addr {
                self.cpu.dyn_time += adv as i64;
                self.bus.dyn_deadline += adv as i64;
            }
            if self.cpu.wl_reads_io != 0 {
                // Each IO load stamps where it ran; the skipped ones would have
                // moved the stamps on
                self.bus.access_start += adv;
                self.bus.access_end += adv;
                self.bus.load_start += adv;
                self.bus.load_end += adv;
            }
        }
        if self.scheduler.cycles == self.scheduler.next_event {
            sched_call_current(self);
        }
    }

    #[inline]
    pub fn irq_in_last_waits(&mut self) -> bool {
        if IRQ_LAST_WAITS {
            let now = self.scheduler.cycles;
            !self.cpu.halt_wake()
                && self.bus.lw_waits > 0
                && self.bus.lw_end == now
                && self.cpu.irq_line_at > now - self.bus.lw_waits as CycleCount
        } else {
            false
        }
    }

    pub fn tick_checks(&mut self) -> bool {
        // IRQ before the IntrWait re-halt check: the handler must run (and set
        // the BIOS mirror flags) or IntrWait re-halts forever.
        if !self.cpu.halted() && self.cpu.irq_line() && !self.cpu.cpsr.irq_disable() && !self.irq_in_last_waits() {
            // A halted CPU's interrupt input is synchronised on a stopped clock:
            // the wake comes first, the exception an instruction later.
            if HALT_WAKE_RUNS_ONE && self.cpu.halt_wake() && (!self.bus.stub_bios || self.cpu.r[15] < 0x4000u32) {
            } else {
                if HALT_WAKE_RUNS_ONE && self.cpu.halt_wake() {
                    // The HLE's stand-in for that instruction (3 cycles), taken
                    // out of the later return charge.
                    if self.cpu.intr_wait_active() {
                        self.add_cycles(HALT_WAKE_INSTR_COST);
                    } else if self.cpu.halt_resume_charge() >= HALT_WAKE_INSTR_COST as i32 {
                        self.add_cycles(HALT_WAKE_INSTR_COST);
                        let v = self.cpu.halt_resume_charge() - HALT_WAKE_INSTR_COST as i32;
                        self.cpu.set_halt_resume_charge(v);
                    }
                }
                self.irq();
            }
        }
        // The halt-wake entry exemption covers only the first boundary after the wake.
        self.cpu.set_halt_wake(false);
        if self.cpu.intr_wait_active() && !self.cpu.halted() {
            // Back at the instruction after an IntrWait SWI: re-halt unless satisfied.
            let cur = self.cpu.r[15] - (if self.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
            if cur == self.cpu.intr_wait_resume_addr {
                // These cycles stand in for BIOS code that ran BEFORE the
                // return's refill: they must not cool the burst.
                let hot = self.bus.rom_hot;
                self.check_intr_wait();
                if ROM_REFILL_ORDERED {
                    if hot && !self.cpu.halted() {
                        self.bus.rom_hot = true;
                    }
                }
            }
        }
        if self.cpu.halt_resume_charge() != 0 && !self.cpu.halted() {
            // Back at the instruction after an HLE Halt/Stop SWI: charge the BIOS
            // return path the real BIOS runs after the wake.
            let cur = self.cpu.r[15] - (if self.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
            if cur == self.cpu.halt_resume_addr {
                // Paid in interruptible chunks; a remainder stays parked for the
                // next return.
                let hot = self.bus.rom_hot; // as for IntrWait above
                let mut owed = self.cpu.halt_resume_charge() as isize;
                if !self.cpu.halt_resume_pop {
                    let extra = self.hle_handler_refill_extra(cur);
                    if extra > 0 {
                        owed -= core::cmp::min(extra, owed);
                    }
                }
                let remain = self.hle_charge_units_interruptible(owed);
                if ROM_REFILL_ORDERED {
                    if hot {
                        self.bus.rom_hot = true;
                    }
                }
                self.cpu.set_halt_resume_charge(remain as i32);
                if remain != 0 {
                    if !self.cpu.halt_resume_pop {
                        let a = self.cpu.halt_resume_charge();
                        let e = self.hle_park_frame_extra(cur);
                        self.cpu.set_halt_resume_charge(a + e as i32);
                    }
                    return true;
                }
                if !self.cpu.halt_resume_pop {
                    // The routine's return to the caller flushes the gamepak
                    // stream, as the uninterrupted SWI's does (hle_swi).
                    self.bus.rom_hot = false;
                    self.bus.rom_next_addr = 1;
                }
                // The SWI's return restores the caller's r12 from its SVC-stack slot.
                let a = self.svc_sp() - 8;
                self.cpu.r[12] = self.read_word_internal(a);
                if self.cpu.halt_resume_pop {
                    // Stop kept the SWI's {r2, lr} frame live on the System stack.
                    self.cpu.halt_resume_pop = false;
                    let usp = self.sys_sp() + 8;
                    self.cpu.r[2] = self.read_word_internal(usp - 8);
                    let lr = self.read_word_internal(usp - 4);
                    self.set_sys_lr(lr);
                    self.set_sys_sp(usp);
                }
            }
        }
        false
    }

    pub fn tick(&mut self) {
        // With none of the fields it reads set (cpu_slow), tick_checks does nothing
        if self.cpu.cpu_slow && self.tick_checks() {
            return;
        }
        if !self.cpu.halted() {
            // PORT: dropped when defined(gsbon), gsprobe, pcprofile, switrace
            #[cfg(feature = "biosdrvtrace")]
            {
                if let Some(h) = bdPcHook.with(|c| c.get()) {
                    let pc = self.cpu.r[15] - (if self.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
                    h(self, pc);
                }
            }
            // PORT: dropped when defined(pftrace), itrace
            #[cfg(feature = "trace_hook")]
            if let Some(hook) = self.trace_hook {
                hook(self);
            }
            let instr = self.read_instr();
            if self.cpu.cpsr.thumb() {
                self.thumb_execute(instr);
            } else {
                self.arm_execute(instr);
            }
            let mut remaining = self.bus.cycles;
            let total = remaining + self.bus.synced;
            if total == 0 {
                remaining = 1; // forward-progress guarantee
            }
            self.bus.cycles = 0;
            self.bus.synced = 0;
            if self.cpu.entered_waitloop {
                self.waitloop_skip(remaining);
            } else {
                sched_tick(self, remaining);
            }
        } else {
            // Halted: drain events until something wakes the CPU or the frame ends.
            while self.cpu.halted() && self.ppu.frame == 0 {
                sched_fast_forward(self);
                // A DMA dispatched from a handler bills bus.cycles, which a
                // halted CPU never closes out: commit it here. A wake while a DMA
                // has the bus resumes on the DMA's LAST cycle.
                let pending = self.bus.cycles;
                if pending > 0 {
                    self.bus.cycles = 0;
                    sched_tick(self, pending - 1);
                    if self.cpu.halted() {
                        sched_tick(self, 1);
                    }
                }
            }
        }
    }

    /// One instruction, nothing else (tests/singlestep_arm7.nim): no
    /// interrupt, halt, waitloop or scheduler.
    #[cfg(feature = "cpu_testbus")]
    pub fn testbus_step(&mut self) {
        let instr = self.read_instr();
        if self.cpu.cpsr.thumb() {
            self.thumb_execute(instr);
        } else {
            self.arm_execute(instr);
        }
    }
}
