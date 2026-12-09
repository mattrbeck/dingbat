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

// PORT: Nim builds the CPU and calls clear_pipeline on it before returning
// it; here the half-built CPU is installed in `gba.cpu` for that call and
// taken back out (PORT_NOTES, component constructors). The caller assigns it.
pub fn new_cpu(gba: &mut Gba) -> CPU {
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
    gba.cpu = result;
    clear_pipeline(gba);
    core::mem::take(&mut gba.cpu)
}

pub fn skip_bios(gba: &mut Gba) {
    gba.cpu.reg_banks[mode_bank(modeUSR) as usize][5] = 0x03007F00u32;
    gba.cpu.r[13] = 0x03007F00u32;
    gba.cpu.reg_banks[mode_bank(modeIRQ) as usize][5] = 0x03007FA0u32;
    gba.cpu.reg_banks[mode_bank(modeSVC) as usize][5] = 0x03007FE0u32;
    gba.cpu.r[15] = 0x08000000u32;
    // The BIOS branches to the entry point, leaving it in LR
    gba.cpu.r[14] = 0x08000000u32;
    gba.ppu.dispcnt = DISPCNT(0x0080u16);
    gba.mmio.postflg = 1;
    gba.timer.tm[0] = 0xFF8Bu16;
    gba.timer.tm_pre[0] = 0xFF8Bu16;
    gba.bus.bios_latch = 0xE129F000u32;
    clear_pipeline(gba);
}

pub fn switch_mode(gba: &mut Gba, new_mode: CpuMode) {
    if gba.cpu.ldm_glitch != 0 {
        ldm_glitch_restore(gba, true);
    }
    let old_mode = CpuMode(gba.cpu.cpsr.mode() as u8);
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
            gba.cpu.reg_banks[old_fiq][idx] = gba.cpu.r[8 + idx];
            gba.cpu.r[8 + idx] = gba.cpu.reg_banks[new_fiq][idx];
        }
    }
    gba.cpu.reg_banks[old_bank as usize][5] = gba.cpu.r[13];
    gba.cpu.reg_banks[old_bank as usize][6] = gba.cpu.r[14];
    gba.cpu.spsr_banks[old_high as usize] = gba.cpu.spsr.0;
    if new_bank == UNDEF_BANK {
        gba.cpu.reg_banks[UNDEF_BANK as usize][5] = 0;
        gba.cpu.reg_banks[UNDEF_BANK as usize][6] = 0;
    }
    gba.cpu.r[13] = gba.cpu.reg_banks[new_bank as usize][5];
    gba.cpu.r[14] = gba.cpu.reg_banks[new_bank as usize][6];
    // Load the destination mode's banked SPSR and nothing else.
    gba.cpu.spsr = PSR(gba.cpu.spsr_banks[new_high as usize]);
    gba.cpu.cpsr.set_mode(new_mode.0 as u32);
    if new_bank == UNDEF_BANK {
        gba.scheduler.clear(etUndefMode);
        gba.scheduler.schedule(gba.bus.cycles + 1, etUndefMode);
    } else if old_bank == UNDEF_BANK {
        gba.scheduler.clear(etUndefMode);
    }
}

pub fn undef_mode_tick(gba: &mut Gba) {
    if mode_bank(CpuMode(gba.cpu.cpsr.mode() as u8)) != UNDEF_BANK {
        return;
    }
    gba.cpu.r[13] = 0;
    gba.cpu.r[14] = 0;
    gba.scheduler.schedule(if halted(&gba.cpu) { 256 } else { 1 }, etUndefMode);
}

pub fn irq(gba: &mut Gba) {
    if !gba.cpu.cpsr.irq_disable() {
        irq_enter(gba);
    }
}

pub fn irq_enter(gba: &mut Gba) {
    gba.cpu.wl_volatile_at = 0; // a handler can stop what made a loop volatile
    gba.cpu.irq_count += 1;
    {
        // PORT: dropped when defined(irqlog)
        // Taken between an LDM^ and its next instruction: the entry is that
        // instruction, and it reads none of the glitched registers.
        if gba.cpu.ldm_glitch != 0 {
            ldm_glitch_restore(gba, false);
        }
        let lr = gba.cpu.r[15] - (if gba.cpu.cpsr.thumb() { 0u32 } else { 4u32 });
        let mut inflight: isize = 0;
        let hle_body = halt_resume_charge(&gba.cpu) != 0
            && !gba.cpu.halt_resume_pop
            && lr - 4 == gba.cpu.halt_resume_addr;
        if !halt_wake(&gba.cpu) && !hle_body {
            let page = bits_range(lr, 24, 27) as isize;
            if (8..=13).contains(&page) {
                // A hot stream has not stamped where the gamepak went idle.
                rom_cool(gba);
                if IRQ_FETCH_VIA_PREFETCH
                    && gba.bus.prefetch_on
                    && (!gba.bus.pf_paused || (IRQ_FETCH_STOPPED_BUFFER && gba.bus.pf_count > 0))
                    && gba.bus.rom_next_addr == lr - 4
                {
                    let now = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
                    let halves = if gba.cpu.cpsr.thumb() { 1 } else { 2 };
                    inflight = core::cmp::max(0, pf_serve(gba, now, page, halves) - 1);
                } else if IRQ_INFLIGHT_SEQ {
                    let now = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
                    let seq = gba.bus.rom_next_addr == lr - 4 && now == gba.bus.rom_free_since;
                    inflight = if gba.cpu.cpsr.thumb() {
                        (if seq { gba.bus.wait16_s[page as usize] } else { gba.bus.wait16_n[page as usize] })
                            as isize
                            - 1
                    } else {
                        (if seq { gba.bus.wait32_s[page as usize] } else { gba.bus.wait32_n[page as usize] })
                            as isize
                            - 1
                    };
                } else {
                    inflight = 2 * gba.bus.wait16_s[page as usize] as isize;
                }
            } else if page == 2 {
                inflight = (if gba.cpu.cpsr.thumb() {
                    gba.bus.wait16_n[2] as isize
                } else {
                    gba.bus.wait32_n[2] as isize
                }) - 1;
            }
        }
        // PORT: dropped when defined(itrace)
        let old_cpsr = gba.cpu.cpsr;
        switch_mode(gba, modeIRQ);
        gba.cpu.spsr = old_cpsr;
        gba.cpu.cpsr.set_thumb(false);
        gba.cpu.cpsr.set_irq_disable(true);
        set_reg(gba, 14, lr);
        set_reg(gba, 15, 0x18u32);
        add_cycles(gba, IRQ_ENTRY_EXTRA);
        if inflight != 0 {
            add_cycles(gba, inflight);
        }
    }
}

pub fn und(gba: &mut Gba) {
    // Undefined Instruction trap; LR_und = the instruction after the faulting one.
    let lr = gba.cpu.r[15] - (if gba.cpu.cpsr.thumb() { 2u32 } else { 4u32 });
    let old_cpsr = gba.cpu.cpsr;
    switch_mode(gba, modeUND);
    gba.cpu.spsr = old_cpsr;
    gba.cpu.cpsr.set_thumb(false);
    gba.cpu.cpsr.set_irq_disable(true);
    set_reg(gba, 14, lr);
    set_reg(gba, 15, 0x04u32);
}

#[inline]
pub fn fill_pipeline(gba: &mut Gba) {
    if gba.cpu.cpsr.thumb() {
        let pc = gba.cpu.r[15] & !1u32;
        if gba.cpu.pipeline.size == 0 {
            let v = fetch_half(gba, pc - 2) as u32;
            if bits_range(pc - 2, 24, 27) == 0 && (gba.bus.sync_bits & SB_SWAP) == 0 {
                gba.bus.bios_latch = v | (v << 16);
            }
            push(&mut gba.cpu.pipeline, v);
        }
        if gba.cpu.pipeline.size == 1 {
            let v = fetch_half(gba, pc) as u32;
            if bits_range(pc, 24, 27) == 0 && (gba.bus.sync_bits & SB_SWAP) == 0 {
                gba.bus.bios_latch = v | (v << 16);
            }
            push(&mut gba.cpu.pipeline, v);
        }
    } else {
        let pc = gba.cpu.r[15] & !3u32;
        if gba.cpu.pipeline.size == 0 {
            let v = fetch_word(gba, pc - 4);
            if bits_range(pc - 4, 24, 27) == 0 && (gba.bus.sync_bits & SB_SWAP) == 0 {
                gba.bus.bios_latch = v;
            }
            push(&mut gba.cpu.pipeline, v);
        }
        if gba.cpu.pipeline.size == 1 {
            let v = fetch_word(gba, pc);
            if bits_range(pc, 24, 27) == 0 && (gba.bus.sync_bits & SB_SWAP) == 0 {
                gba.bus.bios_latch = v;
            }
            push(&mut gba.cpu.pipeline, v);
        }
    }
}

#[inline(never)]
pub fn contend_refill(gba: &mut Gba, s: isize) {
    gba.bus.contended_access = true;
    gba.bus.dyn_cont = true;
    let target = gba.cpu.r[15] & (if gba.cpu.cpsr.thumb() { !1u32 } else { !3u32 });
    let step = if gba.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
    for f in 0u32..=1u32 {
        add_cycles(gba, s);
        let is32 = !gba.cpu.cpsr.thumb();
        let w = contend_wait(gba, target + f * step, is32, s);
        add_cycles(gba, w);
    }
    gba.cpu.r[15] += if gba.cpu.cpsr.thumb() { 4u32 } else { 8u32 };
    if IRQ_LAST_WAITS {
        if (gba.bus.sync_bits & 8) != 0 {
            note_waits(gba, s);
        }
    }
}

#[inline(never)]
pub fn window_refill(gba: &mut Gba, s: isize) {
    let step = if gba.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
    // A burst granted at a fetch's end finds that fetch on the bus: r15 moves
    // on after each sync, not before.
    for _ in 0..=1 {
        add_cycles(gba, s);
        window_fetch_sync(gba, s);
        gba.cpu.r[15] += step;
    }
    if IRQ_LAST_WAITS {
        if (gba.bus.sync_bits & 8) != 0 {
            note_waits(gba, s);
        }
    }
}

// PORT: Nim `leave_rom(bus: Bus; old_ahead)`; the bus's back-reference makes
// it take the machine.
#[inline(never)]
pub fn leave_rom(gba: &mut Gba, old_ahead: i8) {
    rom_cool(gba);
    if gba.bus.prefetch_on
        && !gba.bus.pf_paused
        && gba.bus.fetch_page - 0x8 <= 5
        && (gba.bus.rom_next_addr & 1) == 0
    {
        gba.bus.rom_next_addr = (gba.bus.rom_next_addr + old_ahead as u32) | 1;
    } else {
        gba.bus.rom_next_addr = 1;
    }
}

#[inline(never)]
pub fn refill_from_head(gba: &mut Gba, page: isize, noting: bool) -> bool {
    let head = gba.bus.rom_next_addr & !1u32;
    let mut thumb = gba.cpu.cpsr.thumb();
    if !thumb && gba.cpu.spsr.thumb() {
        let b = mode_bank(CpuMode(gba.cpu.cpsr.mode() as u8));
        if b != 0 && b != UNDEF_BANK {
            if (gba.cpu.r[15] & !1u32) == head {
                thumb = true;
            } else if (gba.cpu.r[15] & 2u32) != 0 {
                // Not the head, and a halfword only a Thumb return reaches.
                return false;
            }
        }
    }
    let target = gba.cpu.r[15] & (if thumb { !1u32 } else { !3u32 });
    if !gba.bus.prefetch_on || gba.bus.pf_paused || head != target {
        return false;
    }
    let now = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
    if now <= gba.bus.rom_free_since {
        return false;
    }
    let halves: isize = if thumb { 1 } else { 2 };
    let first = pf_serve(gba, now, page, halves);
    let last = pf_serve(gba, now + first as CycleCount, page, halves);
    gba.bus.cycles += first + last;
    if IRQ_LAST_WAITS {
        if noting {
            note_waits(gba, last);
        }
    }
    gba.bus.rom_next_addr = target;
    if thumb {
        gba.cpu.r[15] = target + 4;
        if !gba.cpu.cpsr.thumb() {
            gba.cpu.ret_refilled_thumb = true;
            gba.cpu.ret_refill_at = target;
        }
    } else {
        gba.cpu.r[15] = target + 8;
    }
    gba.bus.rom_ahead = if thumb { 4i8 } else { 8i8 };
    gba.bus.rom_hot = gba.bus.rom_free_since == gba.scheduler.cycles + gba.bus.cycles as CycleCount;
    true
}

#[cfg_attr(feature = "cpu_testbus", allow(unreachable_code))]
pub fn clear_pipeline(gba: &mut Gba) {
    #[cfg(feature = "cpu_testbus")]
    {
        // The test bus has no regions, prefetcher or waits: note the refill
        // and move r15.
        gba_testbus_refill.with(|h| h.get()).unwrap()(gba);
        clear(&mut gba.cpu.pipeline);
        gba.cpu.refill_pending = true;
        gba.cpu.r[15] += if gba.cpu.cpsr.thumb() { 4u32 } else { 8u32 };
        return;
    }
    if IMM_FETCH_WAIT {
        if gba.bus.imm_pre {
            imm_refill_handover(gba);
        }
    }
    clear(&mut gba.cpu.pipeline);
    gba.cpu.refill_pending = true;
    // Refill = two sequential fetches at the destination.
    let page = bits_range(gba.cpu.r[15], 24, 27) as isize;
    // The refill's prefetch check needs the lead the branch ran at.
    let old_ahead = gba.bus.rom_ahead;
    gba.bus.rom_ahead = if gba.cpu.cpsr.thumb() { 4i8 } else { 8i8 };
    if page < 0x8 || page > 0xD {
        // Leaving the gamepak: the CPU stops fetching from it.
        if PF_RUNS_OFF_ROM {
            if old_ahead != 0 {
                leave_rom(gba, old_ahead);
            } else if (gba.bus.rom_next_addr & 1) == 0 {
                gba.bus.rom_next_addr = 1;
            }
            gba.bus.rom_ahead = 0;
        } else {
            gba.bus.rom_next_addr = 1;
        }
        gba.bus.rom_hot = false;
    }
    if ROM_REFILL_ORDERED {
        if page >= 0x8 && page <= 0xD && (ROM_REFILL_ORDERED_PF || !gba.bus.prefetch_on) {
            // The refill in the console's order: N at the target, S after it.
            // IRQ_LAST_WAITS: decided before the catch-up, which can run the
            // check and close the window.
            let noting = (gba.bus.sync_bits & 8) != 0;
            catch_up(gba);
            rom_cool(gba);
            if PF_RUNS_OFF_ROM {
                // Back from outside the gamepak onto the prefetcher's head
                if old_ahead == 0
                    && gba.bus.rom_next_addr != 1
                    && (gba.bus.rom_next_addr & 1) != 0
                    && (gba.bus.sync_bits & 2) == 0
                {
                    if refill_from_head(gba, page, noting) {
                        return;
                    }
                }
            }
            let (n, s) = if gba.cpu.cpsr.thumb() {
                (gba.bus.wait16_n[page as usize] as isize, gba.bus.wait16_s[page as usize] as isize)
            } else {
                (gba.bus.wait32_n[page as usize] as isize, gba.bus.wait32_s[page as usize] as isize)
            };
            let mut both = n + s;
            let mut last = s; // the refill's second access
            let mut broken = false;
            let mut credit: isize = 0;
            let mut streamed = false; // the refill came through the prefetcher
            let mut windowed = false;
            if DMA_ACCESS_WINDOW {
                windowed = (gba.bus.sync_bits & 2) != 0;
            }
            if !windowed && gba.bus.prefetch_on {
                let now = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
                let target = gba.cpu.r[15] & !1u32;
                let from_rom = gba.bus.fetch_page - 0x8 <= 5;
                if from_rom
                    && gba.bus.rom_next_addr + old_ahead as u32 == target
                    && (gba.cpu.cpsr.thumb() || (target & 2) == 0)
                    && (gba.bus.pf_paused || now > gba.bus.rom_free_since || gba.bus.pf_running)
                {
                    // A branch to the halfword the prefetcher reads next keeps
                    // the buffer.
                    let halves: isize = if gba.cpu.cpsr.thumb() { 1 } else { 2 };
                    let first = pf_serve(gba, now, page, halves);
                    last = pf_serve(gba, now + first as CycleCount, page, halves);
                    both = first + last;
                    streamed = true;
                } else if from_rom && !gba.bus.pf_paused && now > gba.bus.rom_free_since {
                    // Any other target flushes the buffer. A halfword in its
                    // final cycle has committed and the fetch waits it out.
                    let elapsed = (now - gba.bus.rom_free_since) as isize;
                    let commit = if elapsed < 64 {
                        ((gba.bus.pf_commit[page as usize] >> elapsed) & 1u64) != 0
                    } else {
                        let sp = gba.bus.wait16_s[page as usize] as isize;
                        elapsed < 8 * sp && elapsed % sp == sp - 1
                    };
                    if commit && BRANCH_COMMIT_WAIT {
                        both += 1;
                    }
                }
            }
            if !streamed {
                // The CPU's own fetches: the prefetcher starts behind them
                gba.bus.pf_paused = false;
                gba.bus.pf_running = false;
            }
            if DMA_ACCESS_WINDOW {
                if windowed {
                    // Two accesses, each with an end a DMA grant can wait for.
                    gba.bus.cycles += n;
                    gba.bus.access_rom = true;
                    gba.bus.access_write = false;
                    catch_up_access(gba, n);
                    both = s;
                    let after_first =
                        gba.bus.dma_end_at == gba.scheduler.cycles + gba.bus.cycles as CycleCount;
                    if after_first {
                        if DMA_KEEPS_PREFETCH && gba.bus.prefetch_on && gba.bus.dma_first_rom {
                            both = core::cmp::max(1, s - gba.bus.dma_held);
                            credit = gba.bus.dma_held - (s - both);
                        } else {
                            both = n;
                        }
                    }
                    gba.bus.cycles += both;
                    last = both;
                    gba.bus.access_rom = true;
                    gba.bus.access_write = false;
                    catch_up_access(gba, both);
                    both = 0;
                    // One granted at the end of the second leaves the burst
                    // broken for the target's own fetch.
                    if !after_first
                        && gba.bus.dma_end_at == gba.scheduler.cycles + gba.bus.cycles as CycleCount
                    {
                        if DMA_KEEPS_PREFETCH && gba.bus.prefetch_on && gba.bus.dma_first_rom {
                            credit = gba.bus.dma_held;
                        } else {
                            broken = true;
                        }
                    }
                }
            }
            // PORT: dropped when defined(itrace)
            gba.bus.cycles += both;
            if IRQ_LAST_WAITS {
                if noting {
                    note_waits(gba, last);
                }
            }
            if gba.cpu.cpsr.thumb() {
                gba.bus.rom_next_addr = gba.cpu.r[15] & !1u32;
                gba.cpu.r[15] += 4;
            } else {
                gba.bus.rom_next_addr = gba.cpu.r[15] & !1u32;
                gba.cpu.r[15] += 8;
            }
            if broken {
                gba.bus.rom_next_addr = 1;
                return;
            }
            if streamed {
                gba.bus.rom_hot =
                    gba.bus.rom_free_since == gba.scheduler.cycles + gba.bus.cycles as CycleCount;
                return;
            }
            gba.bus.rom_free_since =
                gba.scheduler.cycles + gba.bus.cycles as CycleCount - credit as CycleCount;
            gba.bus.rom_hot = credit == 0;
            return;
        }
    }
    let s = if gba.cpu.cpsr.thumb() {
        gba.bus.wait16_s[page as usize] as isize
    } else {
        gba.bus.wait32_s[page as usize] as isize
    };
    if gba.bus.contended[page as usize] {
        contend_refill(gba, s);
        return;
    }
    if DMA_ACCESS_WINDOW && REFILL_WINDOW_SPLIT {
        if (gba.bus.sync_bits & 2) != 0 {
            window_refill(gba, s);
            return;
        }
    }
    gba.cpu.r[15] += if gba.cpu.cpsr.thumb() { 4u32 } else { 8u32 };
    add_cycles(gba, 2 * s);
    if IRQ_LAST_WAITS {
        if (gba.bus.sync_bits & 8) != 0 {
            note_waits(gba, s);
        }
    }
}

// PORT: dropped when defined(obuslatch) (obus_drive_pipeline)

#[inline]
pub fn read_instr(gba: &mut Gba) -> u32 {
    gba.cpu.refill_pending = false;
    // PORT: dropped when defined(obuslatch)
    if gba.cpu.pipeline.size == 0 {
        if gba.cpu.cpsr.thumb() {
            gba.cpu.r[15] = gba.cpu.r[15] & !1u32;
            let fetch_addr = gba.cpu.r[15] - 4;
            let v = fetch_half(gba, fetch_addr) as u32;
            if bits_range(fetch_addr, 24, 27) == 0 && (gba.bus.sync_bits & SB_SWAP) == 0 {
                // else swap_fetch_half
                // The BIOS latch is the newest pipeline fetch, two
                // instructions ahead of execution.
                let ahead = read_half_internal(gba, (fetch_addr + 4) & 0x3FFFu32) as u32;
                gba.bus.bios_latch = ahead | (ahead << 16);
            }
            v
        } else {
            // Bit 1 survives: a `bx` to an address with it set leaves the ARM
            // PC there. The fetched word is the aligned one.
            gba.cpu.r[15] = gba.cpu.r[15] & !1u32;
            let fetch_addr = gba.cpu.r[15] - 8;
            let v = fetch_word(gba, fetch_addr);
            if bits_range(fetch_addr, 24, 27) == 0 && (gba.bus.sync_bits & SB_SWAP) == 0 {
                // else swap_fetch_word
                gba.bus.bios_latch = read_word_internal(gba, (fetch_addr + 8) & 0x3FFCu32);
            }
            v
        }
    } else {
        shift(&mut gba.cpu.pipeline)
    }
}

#[inline(never)]
pub fn idle_synced(gba: &mut Gba, n: isize) {
    if IRQ_LAST_WAITS {
        if (gba.bus.sync_bits & 23) == 0 {
            // only an interrupt's window
            add_cycles(gba, n);
            return;
        }
    }
    if DMA_ACCESS_WINDOW {
        if (gba.bus.sync_bits & 18) != 0 {
            idle_window(gba, n);
            return;
        }
    }
    if IMM_ACCESS_WAIT {
        if gba.bus.imm_post {
            catch_up(gba);
            imm_post_grant(gba);
        }
    }
    if IMM_IDLE_GRANT {
        let now = gba.scheduler.cycles + gba.bus.cycles as CycleCount;
        gba.bus.imm_idle_from = now;
        gba.bus.imm_idle_until = now + n as CycleCount;
        if (gba.bus.sync_bits & 4) != 0 && now == gba.bus.imm_at && !gba.bus.dma_active {
            // The request found the CPU going idle: granted now, and these
            // internal cycles run under the burst.
            catch_up(gba);
            gba.scheduler.clear(etDMA);
            gba.bus.sync_bits = gba.bus.sync_bits & !4u8;
            gba.bus.imm_pre = false;
            request_immediate(gba, true);
            run_pending(gba);
        }
    }
    add_cycles(gba, n);
}

#[inline]
pub fn idle(gba: &mut Gba, n: isize) {
    // Internal (I) cycles: no bus access.
    #[cfg(feature = "cpu_testbus")]
    gba_testbus_idle.with(|h| h.get()).unwrap()(gba, n);
    if gba.bus.sync_bits != 0 {
        idle_synced(gba, n);
        return;
    }
    add_cycles(gba, n);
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

#[inline]
pub fn set_reg(gba: &mut Gba, reg: isize, value: u32) -> u32 {
    gba.cpu.r[reg as usize] = value;
    if reg == 15 {
        clear_pipeline(gba);
    }
    value
}

#[inline]
pub fn set_neg_and_zero_flags(gba: &mut Gba, value: u32) {
    gba.cpu.cpsr.set_negative(bit(value, 31));
    gba.cpu.cpsr.set_zero(value == 0);
}

#[inline]
pub fn step_arm(gba: &mut Gba) {
    gba.cpu.r[15] += 4;
}

#[inline]
pub fn step_thumb(gba: &mut Gba) {
    gba.cpu.r[15] += 2;
}

#[inline]
pub fn check_cond(gba: &mut Gba, cond: u32) -> bool {
    let cpsr = gba.cpu.cpsr;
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
pub fn lsl(gba: &mut Gba, word: u32, bits: u32, carry_out: &mut bool) -> u32 {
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
pub fn lsr(gba: &mut Gba, word: u32, bits: u32, immediate: bool, carry_out: &mut bool) -> u32 {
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
pub fn asr(gba: &mut Gba, word: u32, bits: u32, immediate: bool, carry_out: &mut bool) -> u32 {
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
pub fn ror(gba: &mut Gba, word: u32, bits: u32, immediate: bool, carry_out: &mut bool) -> u32 {
    if bits == 0 {
        if !immediate {
            return word;
        }
        // RRX
        let res = (word >> 1) | ((gba.cpu.cpsr.carry() as u32) << 31);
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
pub fn sub(gba: &mut Gba, operand_1: u32, operand_2: u32, set_conditions: bool) -> u32 {
    let res = operand_1 - operand_2;
    if set_conditions {
        set_neg_and_zero_flags(gba, res);
        gba.cpu.cpsr.set_carry(operand_1 >= operand_2);
        gba.cpu.cpsr.set_overflow(bit((operand_1 ^ operand_2) & (operand_1 ^ res), 31));
    }
    res
}

#[inline]
pub fn sbc(gba: &mut Gba, operand_1: u32, operand_2: u32, set_conditions: bool) -> u32 {
    let c = gba.cpu.cpsr.carry() as u32;
    let res = operand_1 - operand_2 - 1 + c;
    if set_conditions {
        set_neg_and_zero_flags(gba, res);
        gba.cpu.cpsr.set_carry(operand_1 as u64 >= operand_2 as u64 + 1 - c as u64);
        gba.cpu.cpsr.set_overflow(bit((operand_1 ^ operand_2) & (operand_1 ^ res), 31));
    }
    res
}

#[inline]
pub fn add(gba: &mut Gba, operand_1: u32, operand_2: u32, set_conditions: bool) -> u32 {
    let res = operand_1 + operand_2;
    if set_conditions {
        set_neg_and_zero_flags(gba, res);
        gba.cpu.cpsr.set_carry(res < operand_1);
        gba.cpu.cpsr.set_overflow(bit(!(operand_1 ^ operand_2) & (operand_2 ^ res), 31));
    }
    res
}

#[inline]
pub fn adc(gba: &mut Gba, operand_1: u32, operand_2: u32, set_conditions: bool) -> u32 {
    let c = gba.cpu.cpsr.carry() as u32;
    let res = operand_1 + operand_2 + c;
    if set_conditions {
        set_neg_and_zero_flags(gba, res);
        gba.cpu.cpsr.set_carry((res as u64) < operand_1 as u64 + c as u64);
        gba.cpu.cpsr.set_overflow(bit(!(operand_1 ^ operand_2) & (operand_2 ^ res), 31));
    }
    res
}

// PORT: dropped when defined(pcprofile) (prof_cycles, prof_iwram) and
// when defined(gsprobe) (gsProbePc, gsProbeLog, gsProbeIn).

#[inline]
pub fn wl_crossable(gba: &mut Gba, land: CycleCount) -> bool {
    if !gba.cpu.wl_cross_events
        || (gba.cpu.wl_reads_io & IO_OTHER) != 0
        || gba.cpu.wl_contended
        || gba.cpu.wl_period >= APU_SAMPLE_PERIOD as i64
        || irq_line(&gba.cpu)
        || (gba.bus.sync_bits & !SB_SWAP) != 0
    {
        return false;
    }
    let reads_status = (gba.cpu.wl_reads_io & IO_PPU_STATUS) != 0;
    // PORT: Nim iterates `scheduler.due_before(land)` (an inline iterator
    // over the live event buffer) while calling wl_passable(gba); the same
    // walk by index, so the machine is not borrowed across the call.
    let mut i = gba.scheduler.nevents - 1;
    while i >= 0 && gba.scheduler.evbuf[i as usize].cycles < land {
        let kind = gba.scheduler.evbuf[i as usize].kind;
        if kind != etAPUSample
            && (gba.cpu.wl_period > WL_CROSS_PERIOD_MAX as i64
                || !wl_passable(gba, kind)
                || (reads_status && (kind == etPPUSetHBlankFlag || kind == etPPUEndHBlank)))
        {
            return false;
        }
        // StartHBlank books the H-blank raise's interrupt window 31 cycles
        // on: past the iteration only if it is shorter
        if kind == etPPUStartHBlank && gba.ppu.dispstat.hblank_irq_enable() && gba.cpu.wl_period > 30 {
            return false;
        }
        i -= 1;
    }
    true
}

#[inline(never)]
pub fn waitloop_skip(gba: &mut Gba, remaining: isize) {
    gba.cpu.entered_waitloop = false;
    let boundary = gba.scheduler.cycles + remaining as CycleCount;
    // The prefetcher's state at the iteration boundary, time made relative.
    let sig_free = gba.bus.rom_free_since as i64 - boundary as i64;
    let sig_bits = (gba.bus.rom_hot as u32)
        | ((gba.bus.pf_paused as u32) << 1)
        | ((gba.bus.pf_running as u32) << 2)
        | ((gba.bus.pf_count as u8 as u32) << 8)
        | ((gba.bus.rom_ahead as u8 as u32) << 16);
    // ... and took as long by itself: no DMA held the bus and no access
    // waited on the renderer.
    let repeated = gba.cpu.wl_bound_addr == gba.cpu.wl_addr
        && boundary as i64 - gba.cpu.wl_bound == gba.cpu.wl_period
        && gba.cpu.wl_sig_next == gba.bus.rom_next_addr
        && gba.cpu.wl_sig_free == sig_free
        && gba.cpu.wl_sig_bits == sig_bits
        && gba.cpu.wl_bound_dma == gba.dma_bursts
        && !gba.cpu.wl_contended;
    gba.cpu.wl_bound_dma = gba.dma_bursts;
    gba.cpu.wl_bound_addr = gba.cpu.wl_addr;
    gba.cpu.wl_bound = boundary as i64;
    gba.cpu.wl_sig_next = gba.bus.rom_next_addr;
    gba.cpu.wl_sig_free = sig_free;
    gba.cpu.wl_sig_bits = sig_bits;
    if boundary >= gba.scheduler.next_event || !gba.cpu.wl_skip_ok || !repeated {
        sched_tick(gba, remaining);
        return;
    }
    if (gba.bus.sync_bits & !SB_SWAP) != 0 {
        // An access window is open: a skip leaves a stale stamp.
        sched_tick(gba, remaining);
        return;
    }
    if gba.dispatch_count != gba.cpu.wl_dispatch_mark {
        // The verdict came before the branch's refill, which caught the bus
        // up and ran events after the loop's read.
        let mut quiet = false;
        if WL_QUIET_EVENTS {
            quiet = gba.cpu.wl_quiet && !gba.wl_unsafe && !irq_line(&gba.cpu);
        }
        if !quiet {
            sched_tick(gba, remaining);
            return;
        }
    }
    let period = gba.cpu.wl_period as CycleCount;
    let mut at = boundary;
    loop {
        at += (gba.scheduler.next_event - at) / period * period;
        gba.scheduler.cycles = at;
        let land = at + period;
        if !wl_crossable(gba, land) {
            break;
        }
        while gba.scheduler.next_event < land {
            // PORT: dropped when defined(wlcheck)
            gba.scheduler.cycles = gba.scheduler.next_event;
            sched_call_current(gba);
        }
        at = land;
        gba.scheduler.cycles = at;
    }
    let adv = at - boundary;
    // PORT: dropped when defined(wlcheck) and when defined(wltrace)
    gba.cpu.wl_bound = at as i64; // the loop starts there, in the same state
    if adv > 0 {
        gba.bus.rom_free_since += adv;
        gba.cpu.wl_time += adv as i64;
        if gba.cpu.dyn_key == gba.cpu.wl_addr {
            gba.cpu.dyn_time += adv as i64;
            gba.bus.dyn_deadline += adv as i64;
        }
        if gba.cpu.wl_reads_io != 0 {
            // Each IO load stamps where it ran; the skipped ones would have
            // moved the stamps on
            gba.bus.access_start += adv;
            gba.bus.access_end += adv;
            gba.bus.load_start += adv;
            gba.bus.load_end += adv;
        }
    }
    if gba.scheduler.cycles == gba.scheduler.next_event {
        sched_call_current(gba);
    }
}

#[inline]
pub fn irq_in_last_waits(gba: &mut Gba) -> bool {
    if IRQ_LAST_WAITS {
        let now = gba.scheduler.cycles;
        !halt_wake(&gba.cpu)
            && gba.bus.lw_waits > 0
            && gba.bus.lw_end == now
            && gba.cpu.irq_line_at > now - gba.bus.lw_waits as CycleCount
    } else {
        false
    }
}

pub fn tick_checks(gba: &mut Gba) -> bool {
    // IRQ before the IntrWait re-halt check: the handler must run (and set
    // the BIOS mirror flags) or IntrWait re-halts forever.
    if !halted(&gba.cpu)
        && irq_line(&gba.cpu)
        && !gba.cpu.cpsr.irq_disable()
        && !irq_in_last_waits(gba)
    {
        // A halted CPU's interrupt input is synchronised on a stopped clock:
        // the wake comes first, the exception an instruction later.
        if HALT_WAKE_RUNS_ONE
            && halt_wake(&gba.cpu)
            && (!gba.bus.stub_bios || gba.cpu.r[15] < 0x4000u32)
        {
        } else {
            if HALT_WAKE_RUNS_ONE && halt_wake(&gba.cpu) {
                // The HLE's stand-in for that instruction (3 cycles), taken
                // out of the later return charge.
                if intr_wait_active(&gba.cpu) {
                    add_cycles(gba, HALT_WAKE_INSTR_COST);
                } else if halt_resume_charge(&gba.cpu) >= HALT_WAKE_INSTR_COST as i32 {
                    add_cycles(gba, HALT_WAKE_INSTR_COST);
                    let v = halt_resume_charge(&gba.cpu) - HALT_WAKE_INSTR_COST as i32;
                    set_halt_resume_charge(&mut gba.cpu, v);
                }
            }
            irq(gba);
        }
    }
    // The halt-wake entry exemption covers only the first boundary after the wake.
    set_halt_wake(&mut gba.cpu, false);
    if intr_wait_active(&gba.cpu) && !halted(&gba.cpu) {
        // Back at the instruction after an IntrWait SWI: re-halt unless satisfied.
        let cur = gba.cpu.r[15] - (if gba.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
        if cur == gba.cpu.intr_wait_resume_addr {
            // These cycles stand in for BIOS code that ran BEFORE the
            // return's refill: they must not cool the burst.
            let hot = gba.bus.rom_hot;
            check_intr_wait(gba);
            if ROM_REFILL_ORDERED {
                if hot && !halted(&gba.cpu) {
                    gba.bus.rom_hot = true;
                }
            }
        }
    }
    if halt_resume_charge(&gba.cpu) != 0 && !halted(&gba.cpu) {
        // Back at the instruction after an HLE Halt/Stop SWI: charge the BIOS
        // return path the real BIOS runs after the wake.
        let cur = gba.cpu.r[15] - (if gba.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
        if cur == gba.cpu.halt_resume_addr {
            // Paid in interruptible chunks; a remainder stays parked for the
            // next return.
            let hot = gba.bus.rom_hot; // as for IntrWait above
            let mut owed = halt_resume_charge(&gba.cpu) as isize;
            if !gba.cpu.halt_resume_pop {
                let extra = hle_handler_refill_extra(gba, cur);
                if extra > 0 {
                    owed -= core::cmp::min(extra, owed);
                }
            }
            let remain = hle_charge_units_interruptible(gba, owed);
            if ROM_REFILL_ORDERED {
                if hot {
                    gba.bus.rom_hot = true;
                }
            }
            set_halt_resume_charge(&mut gba.cpu, remain as i32);
            if remain != 0 {
                if !gba.cpu.halt_resume_pop {
                    let a = halt_resume_charge(&gba.cpu);
                    let e = hle_park_frame_extra(gba, cur);
                    set_halt_resume_charge(&mut gba.cpu, a + e as i32);
                }
                return true;
            }
            if !gba.cpu.halt_resume_pop {
                // The routine's return to the caller flushes the gamepak
                // stream, as the uninterrupted SWI's does (hle_swi).
                gba.bus.rom_hot = false;
                gba.bus.rom_next_addr = 1;
            }
            // The SWI's return restores the caller's r12 from its SVC-stack slot.
            let a = svc_sp(gba) - 8;
            gba.cpu.r[12] = read_word_internal(gba, a);
            if gba.cpu.halt_resume_pop {
                // Stop kept the SWI's {r2, lr} frame live on the System stack.
                gba.cpu.halt_resume_pop = false;
                let usp = sys_sp(gba) + 8;
                gba.cpu.r[2] = read_word_internal(gba, usp - 8);
                let lr = read_word_internal(gba, usp - 4);
                set_sys_lr(gba, lr);
                set_sys_sp(gba, usp);
            }
        }
    }
    false
}

// Nim's -d:gbatrace hook: called before each instruction (lockstep tracer).
#[cfg(feature = "test_harness")]
thread_local! {
    pub static gbatrace_hook: std::cell::Cell<Option<fn(&mut Gba)>> = const { std::cell::Cell::new(None) };
}

pub fn tick(gba: &mut Gba) {
    // With none of the fields it reads set (cpu_slow), tick_checks does nothing
    if gba.cpu.cpu_slow && tick_checks(gba) {
        return;
    }
    if !halted(&gba.cpu) {
        // PORT: dropped when defined(gsbon), gsprobe, pcprofile, switrace
        #[cfg(feature = "biosdrvtrace")]
        {
            if let Some(h) = bdPcHook.with(|c| c.get()) {
                let pc = gba.cpu.r[15] - (if gba.cpu.cpsr.thumb() { 4u32 } else { 8u32 });
                h(gba, pc);
            }
        }
        // PORT: dropped when defined(pftrace), itrace
        #[cfg(feature = "test_harness")]
        if let Some(hook) = gbatrace_hook.get() {
            hook(gba);
        }
        let instr = read_instr(gba);
        if gba.cpu.cpsr.thumb() {
            thumb_execute(gba, instr);
        } else {
            arm_execute(gba, instr);
        }
        let mut remaining = gba.bus.cycles;
        let total = remaining + gba.bus.synced;
        if total == 0 {
            remaining = 1; // forward-progress guarantee
        }
        gba.bus.cycles = 0;
        gba.bus.synced = 0;
        if gba.cpu.entered_waitloop {
            waitloop_skip(gba, remaining);
        } else {
            sched_tick(gba, remaining);
        }
    } else {
        // Halted: drain events until something wakes the CPU or the frame ends.
        while halted(&gba.cpu) && gba.ppu.frame == 0 {
            sched_fast_forward(gba);
            // A DMA dispatched from a handler bills bus.cycles, which a
            // halted CPU never closes out: commit it here. A wake while a DMA
            // has the bus resumes on the DMA's LAST cycle.
            let pending = gba.bus.cycles;
            if pending > 0 {
                gba.bus.cycles = 0;
                sched_tick(gba, pending - 1);
                if halted(&gba.cpu) {
                    sched_tick(gba, 1);
                }
            }
        }
    }
}

/// One instruction, nothing else (tests/singlestep_arm7.nim): no
/// interrupt, halt, waitloop or scheduler.
#[cfg(feature = "cpu_testbus")]
pub fn testbus_step(gba: &mut Gba) {
    let instr = read_instr(gba);
    if gba.cpu.cpsr.thumb() {
        thumb_execute(gba, instr);
    } else {
        arm_execute(gba, instr);
    }
}
