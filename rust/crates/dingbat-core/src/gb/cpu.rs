use super::*;

pub fn new_gb_cpu() -> GbCpu {
    GbCpu {
        pc: 0,
        sp: 0,
        ime: false,
        halted: false,
        halt_bug: false,
        locked: false,
        stopped: false,
        cached_hl: -1,
        wl_head: -1,
        ..Default::default()
    }
}

impl Gb {
    // Nim `skip_boot(cpu: GbCpu; gb: GB)`; memory, ppu and timer have a
    // `skip_boot(<component>; gb)` of the same Rust signature, so each carries its
    // component as a suffix.
    pub fn skip_boot_cpu(&mut self) {
        // Registers at PC=0x100 per model (mooneye boot_regs-*, misc/boot_regs-*;
        // Pan Docs, "Power-Up Sequence").
        self.cpu.pc = 0x0100;
        self.cpu.sp = 0xFFFE;
        match self.boot_model {
            GbBootModel::Dmg0 => {
                self.cpu.af = 0x0100;
                self.cpu.bc = 0xFF13;
                self.cpu.de = 0x00C1;
                self.cpu.hl = 0x8403;
            }
            GbBootModel::DmgAbc | GbBootModel::Mgb => {
                let rom = &self.cartridge.rom;
                // H and C carry the header-checksum compare: both set unless $014D is $00 (Pan
                // Docs, "Power-Up Sequence" [^dmg_c]).
                let f = 0x80u16 | (if rom.len() > 0x014D && rom[0x014D] == 0 { 0u16 } else { 0x30u16 });
                self.cpu.af = (if self.boot_model == GbBootModel::Mgb { 0xFF00u16 } else { 0x0100u16 }) | f;
                self.cpu.bc = 0x0013;
                self.cpu.de = 0x00D8;
                self.cpu.hl = 0x014D;
            }
            GbBootModel::Sgb => {
                self.cpu.af = 0x0100;
                self.cpu.bc = 0x0014;
                self.cpu.de = 0x0000;
                self.cpu.hl = 0xC060;
            }
            GbBootModel::Sgb2 => {
                self.cpu.af = 0xFF00;
                self.cpu.bc = 0x0014;
                self.cpu.de = 0x0000;
                self.cpu.hl = 0xC060;
            }
            GbBootModel::Cgb0 | GbBootModel::CgbAbcde | GbBootModel::Agb => {
                if self.cgb_flag != CgbFlag::None {
                    // The AGB boot ROM's extra `INC B` gives B = $01, F = $00. D/E/H/L depend on the
                    // cart's CGB flag (mooneye misc/boot_regs-cgb vs -A).
                    if self.boot_model == GbBootModel::Agb {
                        self.cpu.af = 0x1100;
                        self.cpu.bc = 0x0100;
                    } else {
                        self.cpu.af = 0x1180;
                        self.cpu.bc = 0x0000;
                    }
                    self.cpu.de = 0xFF56;
                    self.cpu.hl = 0x000D;
                } else {
                    // DMG cart on CGB/AGB: B, F and HL come from the header (Pan Docs, "Power-Up
                    // Sequence" [^cgbdmg_b]/[^cgbdmg_hl]/[^agbdmg_f]). B: the title sum for a
                    // Nintendo-licensee cart; the AGB's `INC B` sets Z/H in F. HL = $991A marks the
                    // two logo-animation palette IDs.
                    let mut b = nintendo_title_sum(&self.cartridge.rom);
                    if self.boot_model == GbBootModel::Agb {
                        let half = (b & 0x0F) == 0x0F;
                        b += 1;
                        self.cpu.af =
                            0x1100u16 | (if b == 0 { 0x80u16 } else { 0u16 }) | (if half { 0x20u16 } else { 0u16 });
                        self.cpu.hl = if b == 0x44u8 || b == 0x59u8 { 0x991Au16 } else { 0x007Cu16 };
                    } else {
                        self.cpu.af = 0x1180;
                        self.cpu.hl = if b == 0x43u8 || b == 0x58u8 { 0x991Au16 } else { 0x007Cu16 };
                    }
                    self.cpu.bc = (b as u16) << 8;
                    self.cpu.de = 0x0008;
                }
            }
        }
    }

    pub fn cpu_memory_at_hl(&mut self) -> u8 {
        if self.cpu.cached_hl < 0 {
            self.cpu.cached_hl = self.mem_read_data(self.cpu.hl) as isize;
        }
        self.cpu.cached_hl as u8
    }

    /// Nim `cpu_memory_at_hl=`.
    pub fn set_cpu_memory_at_hl(&mut self, val: u8) {
        self.cpu.cached_hl = val as isize;
        self.mem_write(self.cpu.hl, val);
    }
}

impl GbCpu {
    pub fn cpu_inc_pc(&mut self) {
        if self.halt_bug {
            self.halt_bug = false;
        } else {
            self.pc += 1;
        }
    }
}

/// Opcodes whose only M-cycle is their fetch (VDMA_BUS_RESIDUE). Nim
/// `set[uint8]`: bit `op & 63` of word `op >> 6`.
pub const VDMA_ONE_MCYCLE_OPS: [u64; 4] = {
    const fn incl(ops: &mut [u64; 4], o: u8) {
        ops[(o >> 6) as usize] |= 1u64 << (o & 63);
    }
    let mut ops = [0u64; 4];
    let init: [u8; 11] = [0x00u8, 0x07, 0x0F, 0x17, 0x1F, 0x27, 0x2F, 0x37, 0x3F, 0xF3, 0xFB];
    let mut i = 0;
    while i < init.len() {
        incl(&mut ops, init[i]);
        i += 1;
    }
    let mut r = 0u8;
    while r <= 7u8 {
        if r != 6 {
            incl(&mut ops, 0x04u8 + 8 * r);
            incl(&mut ops, 0x05u8 + 8 * r);
        }
        r += 1;
    }
    let mut op = 0x40;
    while op <= 0xBF {
        let o = op as u8;
        if (o & 7) != 6 && !(o >= 0x70u8 && o <= 0x77u8) {
            incl(&mut ops, o);
        }
        op += 1;
    }
    ops
};

/// Where a CPU hands the bus to an owed HBlank block: the HALT of the
/// HDMA_HALT_REQ = 0 control build, the end of an opcode fetch, or an
/// instruction boundary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum HandOver {
    Halt,
    Fetch,
    Boundary,
}

impl Gb {
    pub fn vdma_bus_residue(&mut self, fetch_addr: Option<u16>, opcode: u8) -> i16 {
        // What the cartridge bus carried the M-cycle before a VRAM DMA takes it,
        // as `byte + 1`, 0 = undriven.
        let mem = &self.memory;
        if mem.dma_busy && mem.dma_bus == GbDmaBus::External {
            mem.dma_latch as i16 + 1
        } else if fetch_addr.is_some_and(|a| a < 0x8000 || (0xA000..=0xBFFF).contains(&a)) {
            opcode as i16 + 1
        } else {
            0i16
        }
    }

    pub fn vdma_hand_over_residue(&mut self, pc: u16, opcode: u8, point: HandOver) -> i16 {
        let fa = if point == HandOver::Fetch {
            Some(pc)
        } else if (VDMA_ONE_MCYCLE_OPS[(opcode >> 6) as usize] >> (opcode & 63)) & 1 != 0 {
            pc.checked_sub(1)
        } else {
            None
        };
        self.vdma_bus_residue(fa, opcode)
    }

    /// An owed HBlank block taking the bus at a CPU hand-over point. Nim
    /// defaults: pc = 0, opcode = 0, point = Halt.
    #[inline(never)]
    pub fn hdma_grant(&mut self, slack: i32, pc: u16, opcode: u8, point: HandOver) {
        if GDMA_GRANT_FETCH != 0 && self.gdma_req {
            if point != HandOver::Fetch {
                return;
            }
            self.gdma_req = false;
            self.ppu.hdma_block_due = false;
            if VDMA_BUS_RESIDUE != 0 {
                self.vdma_residue = self.vdma_hand_over_residue(pc, opcode, HandOver::Fetch);
            }
            self.ppu_run_gdma();
            if VDMA_BUS_RESIDUE != 0 {
                self.vdma_residue = 0;
            }
            return;
        }
        let hblank = self.ppu_hdma_hblank_level();
        let start_req = self.hdma_start_req
            && (hblank || (self.ppu.mode_flag() == 2u8 && self.ppu.cycle_counter <= HDMA_START_REQ_LAG as i32));
        if self.ppu.hdma_active && (hblank || start_req) {
            // i32::MAX = owed to a halted CPU at its wake. Reaching a fetch or boundary means
            // the wake has passed, so it is owed now (gambatte
            // dma/hdma_ei_m3halt_m0unhalt_ly_2).
            if self.ppu.hdma_due_deadline == i32::MAX {
                self.ppu.hdma_due_deadline = self.ppu.cycle_counter;
            }
            if self.ppu.cycle_counter + slack >= self.ppu.hdma_due_deadline || (start_req && !hblank) {
                self.hdma_start_req = false;
                if VDMA_BUS_RESIDUE != 0 && point != HandOver::Halt {
                    self.vdma_residue = self.vdma_hand_over_residue(pc, opcode, point);
                }
                if HDMA_BOUNDARY_ACQUIRE != 0 {
                    self.hdma_boundary_grant = point == HandOver::Boundary;
                }
                self.ppu_step_hdma(HDMA_GRANT_FETCH_HOLD, true);
                if HDMA_BOUNDARY_ACQUIRE != 0 {
                    self.hdma_boundary_grant = false;
                }
                if VDMA_BUS_RESIDUE != 0 {
                    self.vdma_residue = 0;
                }
            }
        } else {
            self.hdma_start_req = false;
            self.ppu.hdma_block_due = false;
        }
    }
}

// HALT with IME on and an interrupt already pending: the CPU does not halt, and
// the dispatch pushes the HALT's own address, so the handler returns onto the
// HALT again. The halt bug's failed PC step (Pan Docs, "Halt Bug"), spent by the
// dispatch, as `EI; HALT` does (gambatte halt/ifandie_ei_halt_sra). Pinned by
// gambatte `halt/late_m0int_halt_m0stat_*` and DocBoy
// `cpu/halt_ime1_interrupt1_ret`. 0 = it halts for no time and pushes the
// address after the HALT.
knob!(HALT_IME_PENDING_REDO: isize = 1);
// Halted M-cycles a DMG spends before a pending interrupt can end the HALT
// (counted from the HALT; 1 = the first halted M-cycle may end it). 2: a request
// rising in the DMG's first halted M-cycle is answered one M-cycle later than on
// a CGB (whose side is CGB_HALT_PPU_LEAD). Pinned both sides by gambatte
// `halt/late_m0{int,irq}_halt_m0stat_scx3_2*`.
knob!(DMG_HALT_MIN_MCYCLES: isize = 2);
// HALT asks "IF & IE != 0?" with the running CPU's view (interrupt_ready_run):
// it is still executing when it decides, so a TIMA overflow reaches it
// TIMER_IRQ_RUN_LEAD early. DocBoy `cpu/halt_ime1_interrupt1_ret` (DMG ABC:
// overflow on the HALT's fetch M-cycle; true reads DIV = $40, false $00).
knob!(HALT_PENDING_RUN_VIEW: bool = true);

impl Gb {
    pub fn cpu_halt(&mut self) {
        // Pan Docs, "Halt Bug": with IME = 0 and IF & IE != 0 the CPU does not
        // halt and PC fails to increment. The deciding IME is the one the HALT was
        // FETCHED with: EI raises IME 4 T-cycles later, inside the HALT's fetch
        // (gambatte halt/ifandie_ei_halt_sra; SameSuite interrupt/ei_delay_halt).
        let ime_at_fetch = self.cpu.ime && self.cpu.ime_set_cycle + (4 as CycleCount) <= self.scheduler.cycles;
        let pending = if HALT_PENDING_RUN_VIEW {
            self.interrupts.interrupt_ready_run()
        } else {
            self.interrupts.interrupt_ready()
        };
        if pending && (HALT_IME_PENDING_REDO != 0 || !ime_at_fetch) {
            self.cpu.halt_bug = true;
            self.cpu.halted = false;
        } else {
            self.cpu.halted = true;
            if DMG_HALT_MIN_MCYCLES > 1 {
                self.halt_start = self.scheduler.cycles;
            }
            if HDMA_GRANT_FETCH_DOTS >= 0 {
                if HDMA_HALT_REQ != 0 {
                    if self.ppu.hdma_block_due
                        && self.ppu.hdma_due_deadline != i32::MAX
                        && self.ppu.hdma_active
                        && !self.gdma_req
                        && !self.hdma_start_req
                    {
                        if self.ppu.hdma_due_deadline <= self.ppu.cycle_counter + self.hdma_halt_mdots() {
                            self.ppu_hdma_halt_takenuest();
                        } else {
                            self.ppu.hdma_due_deadline = i32::MAX;
                        }
                    } else {
                        self.hdma_halt_open = self.ppu.hdma_active;
                    }
                } else {
                    if self.ppu.hdma_block_due && self.ppu.hdma_due_deadline != i32::MAX {
                        self.hdma_grant(HDMA_GRANT_FETCH_DOTS as i32, 0u16, 0u8, HandOver::Halt);
                    }
                }
            }
            if HDMA_HALT_M0_BLIND != 0 {
                self.ppu.hdma_halt_dot = self.ppu.cycle_counter;
            }
        }
    }
}

impl GbCpu {
    pub fn cpu_lock(&mut self) {
        // The undefined-opcode lockup (Pan Docs: only a reset ends it). `halted`
        // keeps the machine ticking as in HALT (gambatte undef_ops read back a real
        // frame); sticky `locked` stops handle_interrupts clearing `halted`. STOP
        // mode reuses the pair plus `stopped`.
        self.halted = true;
        self.locked = true;
    }
}

// ---- The dispatch's five M-cycles ----
// Pan Docs, "Interrupt Handling": two wait M-cycles, two pushes of PC, the
// jump. The pushes are the fourth and fifth (DISPATCH_PUSH_MCYCLE); the
// handler's first fetch follows. The vector is chosen between the pushes
// (mooneye acceptance/interrupts/ie_push); the taken IF bit clears inside the
// fifth M-cycle, PC's low byte on the bus (IRQ_SAMPLE_T).
// docs/dev/gb-derivations.md, "The dispatch pushes in its fourth and fifth
// M-cycles".

// Which of the dispatch's five M-cycles writes PC's high byte (low byte next).
// gambatte `oamdma/oamdma_src0000_busyint0002` pushes to $0001/$0000 under an OAM
// DMA from $0000, so PC lands in OAM at the transfer's last two slots: only 4
// reads $FE9E = $FF, $FE9F = $94. The vector choice and IF clear move with the
// pushes.
knob!(DISPATCH_PUSH_MCYCLE: isize = 4);
const _: () = assert!(DISPATCH_PUSH_MCYCLE >= 2 && DISPATCH_PUSH_MCYCLE <= 4);

// IRQ_SAMPLE_T for a double-speed dispatch, in CPU T-cycles; PPU sources are
// judged in dots (two T each), so 18 and 19 are one value: one dot into the
// fifth M-cycle. Pinned both sides by gambatte `*_late_retrigger_ds_*`.
knob!(IRQ_SAMPLE_T_DS: isize = 18);
// T-cycles into the dispatch at which the taken line's IF bit clears: 2 T into
// the fifth M-cycle, which writes PC's low byte (mem_write_head). Pinned both
// sides by gambatte *_late_retrigger (STAT sources, timer, serial): they
// re-request the handler's interrupt and read IF in the second dispatch. 16/17
// miss sources rising on an M-cycle's second dot (STAT_LYC_LY_LEAD_DOTS,
// STAT_M0_LEAD_T); 20 reaches the DMG timer and serial requests raised on T 20.
// IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD counts from here.
knob!(IRQ_SAMPLE_T: isize = 18);
// The end of a dispatch's first M-cycle is a hand-over point like the end of a
// fetch (HDMA_GRANT_FETCH_DOTS): an HBlank request up by then takes the bus ahead
// of the pushes. The tests show it; they do not say why. A mode 3 -> 0 edge on
// the dispatch's first dot is up in time; one dot later waits for the handler's
// fetch. Pinned by gambatte `irq_precedence/*hdma_vs_*` (the block copies the
// stack before or after the pushes). Only a dispatch under an armed transfer or
// requested burst stops to ask. 0 = no hand-over inside a dispatch.
knob!(HDMA_DISPATCH_FETCH: isize = 1);

impl Gb {
    /// The taken half of handle_interrupts: push PC, vector, charge 5 M-cycles.
    #[inline(never)]
    pub fn dispatch_interrupt(&mut self) {
        self.cpu.ime = false;
        // An armed halt bug is spent here: the HALT's own address is pushed, so
        // the bug recurs on the RET (gambatte halt/ifandie_ei_halt_sra). Holding
        // the dispatch off instead fails ifandie_ei_halt_m2int_m0stat_1.
        if self.cpu.halt_bug {
            self.cpu.halt_bug = false;
            self.cpu.pc -= 1;
        }
        let pushed_pc = self.cpu.pc;
        let mut waits = 4 * (DISPATCH_PUSH_MCYCLE - 2);
        if HDMA_DISPATCH_FETCH != 0
            && HDMA_GRANT_FETCH_DOTS >= 0
            && DISPATCH_PUSH_MCYCLE > 2
            && (self.ppu.hdma_active || self.ppu.hdma_block_due)
        {
            self.mem_tick_components(4, true, false);
            waits -= 4;
            if self.ppu.hdma_block_due {
                let pc = self.cpu.pc;
                let op = self.read_byte(self.cpu.pc);
                self.hdma_grant(0, pc, op, HandOver::Fetch);
            }
        }
        self.mem_tick_components(waits, true, false);
        self.oam_bug_if(self.cpu.sp, OamBugKind::Idu);
        self.mem_tick_components(4, true, false);
        self.cpu.sp -= 1;
        self.mem_write(self.cpu.sp, (self.cpu.pc >> 8) as u8);
        // The line is chosen between the push bytes, not at the clear: gambatte
        // irq_precedence/if_and_ie_0_vector pushes over $FFFF and vectors to $0000
        // from SP = $0000 (new IE seen) but $0050 from $0001.
        let interrupt = self.interrupts.highest_priority();
        self.cpu.sp -= 1;
        self.cpu.pc = interrupt;
        let sample_t = if self.memory.current_speed == 1 { IRQ_SAMPLE_T_DS } else { IRQ_SAMPLE_T };
        let rest = self.mem_write_head(self.cpu.sp, (pushed_pc & 0xFF) as u8, sample_t - 4 * DISPATCH_PUSH_MCYCLE);
        self.interrupts.clear_interrupt(interrupt);
        let cpu_line = interrupt == INT_TIMER || interrupt == INT_SERIAL;
        let clear_t = sample_t + (if cpu_line && self.cgb_enabled { IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD } else { 0 });
        if SERIAL_CPU_SAMPLE_T < 4
            && interrupt == INT_SERIAL
            && clear_t < 20
            && self.serial_cpu_pre()
            && self.serial.serial_edge_finished_byte()
        {
            self.interrupts.serial_interrupt = true;
        }
        if IRQ_SAMPLE_CGB_TIMER_SERIAL_ADD != 0 {
            if cpu_line && clear_t >= 20 {
                self.interrupts.clear_line = interrupt;
                self.interrupts.clear_until = self.scheduler.cycles - (20 as CycleCount)
                    + ((clear_t + (if interrupt == INT_TIMER { 4 } else { 0 })) as CycleCount);
            } else {
                self.interrupts.clear_line = 0u16;
            }
        }
        self.mem_write_rest(rest);
        self.mem_tick_extra(20);
    }

    pub fn handle_interrupts(&mut self) {
        if self.interrupts.interrupt_ready_run() {
            // STOP mode can be entered with an interrupt pending (Pan Docs' chart)
            // and only a joypad line ends it: do not un-halt here.
            if self.cpu.stopped {
                return;
            }
            if STAT_DISPATCH_MIN_AGE_DS != 0
                && self.memory.current_speed != 0u8
                && self.ppu.stat_if_m0
                && self.interrupts.highest_priority() == INT_STAT
                && self.ppu.ly == self.ppu.stat_if_ly
                && self.ppu.cycle_counter - self.ppu.stat_if_dot < STAT_DISPATCH_MIN_AGE_DS as i32
            {
                return;
            }
            self.cpu.halted = false;
            if self.cpu.ime {
                self.dispatch_interrupt();
            }
        }
    }
}

// T-cycles into a halted M-cycle at which the interrupt line is latched (a
// running CPU asks after all four T); 4 = the end. GBMicrotest int_hblank_nops_*
// vs int_hblank_halt_* put the halted latch at the midpoint (2): the halt is one
// M-cycle late exactly when the flag rises on T 2 or 3; head sources (lyc,
// vblank1, timer) are level, int_oam (tail) differs by one. A uniform "halt
// costs one M-cycle" cannot fit. 4 anyway: 2 fails mooneye
// acceptance/ppu/hblank_ly_scx_timing-GS (an LY read-side lag does not fix it
// and fails GBMicrotest LY tests).
knob!(HALT_IF_SAMPLE_T: isize = 4);
// STAT_M2_LEAD moves the mode 2 STAT source one M-cycle ahead of the line
// boundary, derived with the CPU running. The halted mooneye
// acceptance/interrupts/intr_2_* (hardware-verified) say a halted CPU does not
// see the lead: the source rises in its M-cycle's tail and a halted CPU catches
// it at the boundary, as HALT_IF_SAMPLE_T classifies the OAM source.
knob!(M2_LEAD_HALT_BLIND: bool = true);
// 0 = blind on every device, 1 = DMG family only (a halted CGB wakes inside the
// lead). 0 fails gambatte `halt/noime_m2irq_m0stat_1` [cgb].
knob!(M2_LEAD_HALT_BLIND_DMG_ONLY: isize = 1);

impl Gb {
    /// Is the line up only because the OAM source is inside its lead?
    #[inline(never)]
    pub fn halt_m2_lead_blind(&mut self) -> bool {
        if M2_LEAD_HALT_BLIND_DMG_ONLY != 0 && self.cgb_enabled {
            return false;
        }
        let irq = &self.interrupts;
        if !(irq.lcd_stat_interrupt && irq.lcd_stat_enabled) {
            return false;
        }
        if (irq.vblank_interrupt && irq.vblank_enabled)
            || (irq.timer_interrupt && irq.timer_enabled)
            || (irq.serial_interrupt && irq.serial_enabled)
            || (irq.joypad_interrupt && irq.joypad_enabled)
        {
            return false;
        }
        self.ppu.lcd_enabled()
            && self.ppu.oam_interrupt_enabled()
            && self.m2_lead_active()
            && self.ppu.m2_early()
            && self.ppu.cycle_counter >= self.m2_early_dot()
    }

    /// Is this halted M-cycle the head of a CGB halt, whose PPU half is held back
    /// (CGB_HALT_PPU_LEAD)? Shared with wl_halt_skip. No lead on the LY 153 -> 0
    /// snapback (CGB_HALT_LEAD_SKIP_LYC0: daid ppu_scanline_bgp, LYC = 0 wake);
    /// on other lines the lead is assumed, no ROM pins it. CGB_HALT_LEAD_LYC_ONLY,
    /// an experiment off by default, leads the LYC comparator only, not
    /// mode-sourced STAT edges (gambatte halt/m0*_m0stat_scx*).
    #[inline(always)]
    pub fn halt_lead_live(&mut self) -> bool {
        self.cgb_enabled
            && self.cpu.halt_ppu_debt < (CGB_HALT_PPU_LEAD_DOTS >> self.memory.current_speed) as i32
            && (if CGB_HALT_LEAD_SKIP_LYC0 != 0 {
                !(self.ppu.lyc == 0u8 && (self.ppu.lcd_status & 0x40u8) != 0u8)
            } else {
                true
            })
            && (if CGB_HALT_LEAD_LYC_ONLY != 0 { (self.ppu.lcd_status & 0x38u8) == 0u8 } else { true })
    }

    /// One halted M-cycle; returns whether it ends with the CPU awake.
    #[inline]
    pub fn cpu_halt_tick(&mut self) -> bool {
        let mut result: bool;
        if CGB_HALT_PPU_LEAD_ANY {
            // The head of a CGB halt: the bus half runs, the PPU half does not, so
            // the PPU spends the halt one M-cycle behind and the wake pays it back
            // (CGB_HALT_PPU_LEAD): a STAT/LYC/vblank wake lands one M-cycle later,
            // a timer wake does not move.
            if self.halt_lead_live() {
                let mdots = (4isize >> self.memory.current_speed) as i32;
                let lead = (CGB_HALT_PPU_LEAD_DOTS >> self.memory.current_speed) as i32;
                let take = core::cmp::min(mdots, lead - self.cpu.halt_ppu_debt);
                self.cpu.halt_ppu_debt += take;
                self.mem_tick_bus(4, true, false);
                if take < mdots {
                    self.mem_tick_ppu((mdots - take) as isize, true);
                }
                self.memory.mem_reset_cycle_count();
                result = self.interrupts.interrupt_ready();
                if SERIAL_CPU_SAMPLE_T < 4 && SERIAL_HALT_TAIL_BLIND != 0 && result && self.halt_serial_tail_blind() {
                    result = false;
                }
                return result;
            }
        }
        if HALT_IF_SAMPLE_T >= 4 {
            self.mem_tick_extra(4);
            result = self.interrupts.interrupt_ready();
            if SERIAL_CPU_SAMPLE_T < 4 && SERIAL_HALT_TAIL_BLIND != 0 && result && self.halt_serial_tail_blind() {
                result = false;
            }
            if STAT_M2_EARLY && M2_LEAD_HALT_BLIND && result && self.halt_m2_lead_blind() {
                result = false;
            }
            if (M0_HALT_BLIND_DOTS > 0 || CGB_M0_HALT_BLIND_DOTS > 0 || CGB_M0_HALT_BLIND_DS_DOTS > 0)
                && result
                && self.halt_m0_tail_blind()
            {
                result = false;
            }
        } else {
            // Bus half whole, PPU half split.
            self.mem_tick_bus(4, true, false);
            let ly0 = self.ppu.ly;
            self.mem_tick_ppu(HALT_IF_SAMPLE_T, false);
            result = self.interrupts.interrupt_ready();
            self.mem_tick_ppu(4 - HALT_IF_SAMPLE_T, false);
            self.memory.mem_reset_cycle_count();
            // LY-derived sources are head sources too (GBMicrotest int_lyc_*), but the line
            // boundary runs on the line's last dot, after the latch; an LY change in the
            // tail is exactly that case.
            if !result && self.ppu.ly != ly0 {
                result = self.interrupts.interrupt_ready();
            }
        }
        result
    }

    /// One step of STOP mode (stop_instr, memory.rs). Pan Docs: "STOP is
    /// terminated by one of the P10 to P13 lines going low". The same edge sets
    /// the joypad interrupt, so with IME set the CPU vectors once the oscillator
    /// restart (stop_mode_exit) is over.
    #[inline(never)]
    pub fn cpu_stop_tick(&mut self) {
        self.mem_tick_stopped();
        if self.joypad.joypad_lines() != 0x0Fu8 {
            self.cpu.stopped = false;
            self.cpu.locked = false;
            self.cpu.halted = false;
            self.stop_mode_exit();
        }
    }

    /// Everything after the opcode fetch.
    #[inline(always)]
    pub fn cpu_exec_fetched(&mut self, opcode: u8) {
        #[cfg(feature = "test_harness")]
        {
            // Timed input keyed on an opcode fetch (joypad.rs, GB_HARNESS_OP).
            if (GB_HARNESS_OPS.get()[(opcode >> 6) as usize] >> (opcode & 63)) & 1 != 0 {
                if let Some(op) = GB_HARNESS_OP.get() {
                    op(self, opcode);
                }
            }
        }
        if HDMA_GRANT_FETCH_DOTS >= 0 {
            // Hand-over point 1: end of the opcode fetch.
            if self.ppu.hdma_block_due {
                self.hdma_grant(0, self.cpu.pc, opcode, HandOver::Fetch);
            }
        }
        if STAT_M0_TAIL_MAX_MC != 0 {
            self.cpu.cur_opcode = opcode;
        }
        let cycles_taken = UNPREFIXED[opcode as usize](self);
        self.cpu.cached_hl = -1;
        self.mem_tick_extra(cycles_taken);
        if HDMA_GRANT_FETCH_DOTS >= 0 {
            // Hand-over point 2: the instruction boundary, BEFORE handle_interrupts
            // so an owed block goes ahead of the dispatch (gambatte
            // irq_precedence/*hdma_vs_*).
            if self.ppu.hdma_block_due {
                self.hdma_grant(
                    (HDMA_GRANT_FETCH_DOTS - HDMA_GRANT_BOUNDARY_DOTS) as i32,
                    self.cpu.pc,
                    opcode,
                    HandOver::Boundary,
                );
            }
        }
        // A block due on a mode-0 edge takes the bus after HDMA_STEAL_DELAY_M
        // boundaries; before handle_interrupts (gambatte irq_precedence/*hdma_vs_*).
        if HDMA_STEAL_DELAY_M != 0 && HDMA_STEAL_LEAD_DOTS < 0 && HDMA_GRANT_FETCH_DOTS < 0 && self.ppu.hdma_block_due {
            if self.ppu.hdma_active && (self.ppu.lcd_status & 3u8) == 0u8 {
                if self.ppu.hdma_due_delay > 0i8 {
                    self.ppu.hdma_due_delay -= 1;
                } else {
                    self.ppu_step_hdma(true, true);
                }
            } else {
                self.ppu.hdma_block_due = false;
            }
        }
        self.handle_interrupts();
    }

    /// The byte a HALT's or STOP's execute cycle latched, run as an opcode with no
    /// read and no PC step; returns its T-count, the first M-cycle already run.
    pub fn cpu_latched_op(&mut self) -> u32 {
        self.memory.mem_reset_cycle_count();
        self.mem_tick_components(4, true, false);
        self.hdma_absorb = false;
        self.hdma_latch_run = false;
        self.cpu.halt_bug = true;
        UNPREFIXED[self.hdma_latch as usize](self)
    }

    /// cpu_exec_fetched for the latched opcode after a HALT.
    pub fn cpu_run_latched(&mut self) {
        let cycles_taken = self.cpu_latched_op();
        self.cpu.cached_hl = -1;
        self.mem_tick_extra(cycles_taken);
        if self.ppu.hdma_block_due {
            self.hdma_grant(
                (HDMA_GRANT_FETCH_DOTS - HDMA_GRANT_BOUNDARY_DOTS) as i32,
                self.cpu.pc,
                self.hdma_latch,
                HandOver::Boundary,
            );
        }
        self.handle_interrupts();
    }

    /// The M-cycle a halt ends on.
    #[inline(never)]
    pub fn cpu_halt_wake(&mut self) {
        if DMG_HALT_MIN_MCYCLES > 1
            && !self.cgb_enabled
            && self.scheduler.cycles - self.halt_start < (4 * DMG_HALT_MIN_MCYCLES) as CycleCount
        {
            return;
        }
        // Here, not at the dispatch: IME-clear wakes want it too (gambatte
        // halt/*_irq_*); ahead of the HBlank block.
        if CGB_HALT_EXIT_MCYCLES != 0 && self.cgb_enabled {
            self.mem_tick_extra((4 * CGB_HALT_EXIT_MCYCLES) as u32);
        }
        if HDMA_WAKE_BLIND_DOTS > 0 {
            self.hdma_wake_dot = self.ppu.cycle_counter;
        }
        // Nim declares `latched` only when HDMA_HALT_REQ != 0; false otherwise.
        let latched = if HDMA_HALT_REQ != 0 { self.hdma_halt_taken } else { false };
        if HDMA_HALT_REQ != 0 {
            if latched {
                self.ppu_hdma_pay_halt_request();
            } else {
                self.ppu_hdma_wake(0);
            }
        } else {
            self.ppu_hdma_wake(0);
        }
        if CGB_HALT_PPU_LEAD_ANY {
            // The dots this halt's head held back, paid with no bus half.
            if self.cpu.halt_ppu_debt != 0 {
                self.mem_tick_ppu(self.cpu.halt_ppu_debt as isize, true);
                self.cpu.halt_ppu_debt = 0;
            }
        }
        self.cpu.halted = false;
        if HDMA_HALT_REQ != 0 && latched {
            // The latched opcode runs before the interrupt.
            self.cpu_run_latched();
            return;
        }
        if self.cpu.ime {
            self.dispatch_interrupt();
        }
    }
}

// ==================== IDLE-LOOP SKIP ====================

#[derive(Clone, Copy, Default)]
pub struct WlScan {
    pub ok: bool,
    pub period: isize,
    pub reads_ly: bool,
    pub reads_stat: bool,
}

impl Gb {
    /// Is a read of `a` side-effect free, and constant between idle stops?
    pub fn wl_read_ok(&mut self, a: u16, sc: &mut WlScan) -> bool {
        match a {
            0x0000..=0x7FFF | 0xC000..=0xFDFF | 0xFF80..=0xFFFF | 0xFF0F => true,
            0xFF00 => self.sgb.is_none(),
            0xFF44 => {
                sc.reads_ly = true;
                true
            }
            0xFF41 => {
                sc.reads_stat = true;
                true
            }
            0xFF40 | 0xFF42 | 0xFF43 | 0xFF45 | 0xFF47..=0xFF4B | 0xFF4D => true,
            _ => false,
        }
    }
}

#[inline]
pub fn wl_code_ok(a: u32) -> bool {
    a < 0x8000 || (0xC000..0xE000).contains(&a) || (0xFF80..0xFFFF).contains(&a)
}

impl Gb {
    /// Decode head..last as one straight line (no internal branch taken) of
    /// side-effect-free instructions ending in the backward branch at `last`.
    pub fn wl_scan(&mut self, head: u16, last: u16) -> WlScan {
        let (head, last) = (head as u32, last as u32);
        let mut result = WlScan::default();
        if last < head || last - head > 64 || !wl_code_ok(head) || !wl_code_ok(last + 2) {
            return result;
        }
        macro_rules! rd {
            ($a:expr) => {
                self.read_byte($a as u16) as u16
            };
        }
        let mut pc = head;
        let mut cyc = 0isize;
        while pc <= last {
            let op = rd!(pc);
            let mut len = 1;
            let mut c = 4isize;
            let mut ra: Option<u16> = None; // address read, if any
            match op {
                0x00 => {}                                                                                            // NOP
                0x07 | 0x0F | 0x17 | 0x1F | 0x27 | 0x2F | 0x37 | 0x3F => {} // A rotates, DAA, CPL, SCF, CCF
                0x04 | 0x05 | 0x0C | 0x0D | 0x14 | 0x15 | 0x1C | 0x1D | 0x24 | 0x25 | 0x2C | 0x2D | 0x3C | 0x3D => {} // INC/DEC r
                0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x3E => {
                    // LD r,n
                    len = 2;
                    c = 8;
                }
                0x01 | 0x11 | 0x21 | 0x31 => {
                    // LD rr,nn
                    len = 3;
                    c = 12;
                }
                0x0A => {
                    // LD A,(BC)
                    ra = Some(self.cpu.bc);
                    c = 8;
                }
                0x1A => {
                    // LD A,(DE)
                    ra = Some(self.cpu.de);
                    c = 8;
                }
                0x40..=0x6F | 0x78..=0xBF => {
                    // LD r,r' and ALU A,r
                    if (op & 7) == 6 {
                        ra = Some(self.cpu.hl);
                        c = 8;
                    }
                }
                0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                    // ALU A,n
                    len = 2;
                    c = 8;
                }
                0xF0 => {
                    // LDH A,(n)
                    len = 2;
                    c = 12;
                    ra = Some(0xFF00 + rd!(pc + 1));
                }
                0xF2 => {
                    // LD A,(C)
                    c = 8;
                    ra = Some(0xFF00 + self.cpu.c() as u16);
                }
                0xFA => {
                    // LD A,(nn)
                    len = 3;
                    c = 16;
                    ra = Some(rd!(pc + 1) | (rd!(pc + 2) << 8));
                }
                0xCB => {
                    let cb = rd!(pc + 1);
                    len = 2;
                    c = 8;
                    if (cb & 7) == 6 {
                        if (0x40..0x80).contains(&cb) {
                            // BIT b,(HL)
                            ra = Some(self.cpu.hl);
                            c = 12;
                        } else {
                            // writes (HL)
                            return result;
                        }
                    }
                }
                0x20 | 0x28 | 0x30 | 0x38 | 0x18 => {
                    // JR
                    len = 2;
                    if pc == last {
                        c = 12;
                    } else if op == 0x18 {
                        // always taken
                        return result;
                    } else {
                        c = 8;
                    }
                }
                0xC2 | 0xCA | 0xD2 | 0xDA | 0xC3 => {
                    // JP
                    len = 3;
                    if pc == last {
                        c = 16;
                    } else if op == 0xC3 {
                        return result;
                    } else {
                        c = 12;
                    }
                }
                _ => return result,
            }
            if let Some(ra) = ra
                && !self.wl_read_ok(ra, &mut result)
            {
                return result;
            }
            cyc += c;
            if pc == last {
                result.ok = true;
                result.period = cyc;
                return result;
            }
            pc += len;
        }
        // Ran past `last` without landing on it: not the branch we came from.
        result
    }

    /// CPU cycles to the first point anything an idle loop reads can change: a
    /// non-APU scheduler event, the PPU's next stop, a timer overflow. 0 when
    /// something in flight rules a skip out. Nim default: period = 0.
    pub fn wl_horizon(&mut self, reads_ly: bool, reads_stat: bool, period: isize) -> isize {
        if self.memory.requested_oam_dma
            || self.memory.dma_position <= 0xA0
            || self.memory.dma_busy
            || self.memory.write_deferred
        {
            return 0;
        }
        if CGB_WRITE_LATENCY_ANY && self.memory.pipe_reg != 0 {
            return 0;
        }
        if self.ppu.hdma_block_due || self.serial.shifting {
            return 0;
        }
        // A requested transfer with a peer ends when the coordinator catches this
        // core up, which a skip would run past.
        if (self.serial.sc & 0x80u8) != 0
            && self.serial.driver.is_some()
            && self.serial.driver.as_ref().unwrap().serial_peer_committed()
        {
            return 0;
        }
        if self.timer.countdown >= 0 || self.timer.hold_t != 0 {
            return 0;
        }
        let mut dots: i32;
        let mut lcd_off = false;
        // A CGB LYC write in flight lands on a dot of its own (CGB_LYC_CMP_LATCH).
        if CGB_LYC_CMP_LATCH && self.lyc_land_left >= 0 {
            return 0;
        }
        if !self.ppu.lcd_enabled() {
            // Off and settled: registers hold until the blank frame.
            if self.ppu.off_wc != self.memory.write_count || self.ppu.hdma_bytes_held {
                return 0;
            }
            dots = DOTS_PER_FRAME as i32 - 1i32 - self.ppu.dots_since_frame;
            lcd_off = true;
        } else if (self.ppu.lcd_status & 3u8) == 3u8 {
            if self.ppu.lazy_end == 0 {
                return 0;
            }
            dots = self.ppu.lazy_end - self.ppu.cycle_counter;
        } else {
            let m = self.ppu.lcd_status & 3u8;
            if m == 1 && self.ppu.cycle_counter <= LYC_RELATCH_DOT {
                return 0;
            }
            dots = self.fifo_skip_target(m) - self.ppu.cycle_counter;
        }
        if reads_ly && !lcd_off {
            // LY ripples on the line's last dot and line 153 reads 0 part way through.
            if self.ppu.ly == 153u8 {
                return 0;
            }
            dots = core::cmp::min(dots, self.ppu.gb_line_end() - 2i32 - self.ppu.cycle_counter);
        }
        if reads_stat && !lcd_off {
            // STAT reads the mode a few dots back from a change: the copied
            // iteration, begun `period` cycles ago, must be clear of it.
            if self.ppu.first_line
                || self.ppu.cycle_counter - self.ppu.stat_chg_dot - ((period >> self.memory.current_speed) as i32)
                    < 32i32
            {
                return 0;
            }
        }
        if dots <= 0 {
            return 0;
        }
        let mut result = (dots as isize) << self.memory.current_speed;
        let s = &self.scheduler;
        for ev in s.pending() {
            if (GB_APU_EVENTS & (1u64 << ev.kind.ord())) == 0 {
                // One already due leaves nothing to skip.
                if ev.cycles <= s.cycles {
                    return 0;
                }
                result = core::cmp::min(result, core::cmp::min(ev.cycles - s.cycles, i32::MAX as CycleCount) as isize);
                break;
            }
        }
        let t = &self.timer;
        if t.enabled {
            if t.previous_bit != ((t.tdiv & (1u16 << t.bit_for_tima)) != 0) {
                return 0;
            }
            let sh = t.bit_for_tima + 1;
            let to_ovf = ((((t.tdiv as isize) >> sh) + (256 - t.tima as isize)) << sh) - t.tdiv as isize;
            result = core::cmp::min(result, to_ovf);
        }
        result
    }

    #[inline]
    pub fn wl_advance(&mut self, adv: isize) {
        self.mem_tick_components(adv, true, false);
        self.memory.mem_reset_cycle_count();
    }

    /// The fetch after a taken backward branch: is this the head of an iteration
    /// that repeated the last one, and how far can it be skipped?
    #[inline(never)]
    pub fn wl_head_check(&mut self) {
        self.cpu.wl_edge = false;
        let now = self.scheduler.cycles;
        let regs: [u16; 5] = [self.cpu.af & 0xFFF0u16, self.cpu.bc, self.cpu.de, self.cpu.hl, self.cpu.sp];
        // The finished iteration predicts the next only if nothing it reads
        // changed since it started (gb.wl_mark).
        if self.cpu.pc as i32 == self.cpu.wl_head
            && self.cpu.wl_from == self.cpu.wl_head_from
            && self.memory.write_count == self.cpu.wl_writes
            && regs == self.cpu.wl_snap
            && self.wl_mark <= self.cpu.wl_stamp
            && !(self.cpu.ime && self.interrupts.interrupt_ready())
            && self.wl_horizon(false, false, 0) > 0
        {
            // Horizon before decode: the decode only shortens it.
            let sc = self.wl_scan(self.cpu.pc, self.cpu.wl_from);
            if sc.ok && now - self.cpu.wl_stamp == sc.period as CycleCount {
                let h = self.wl_horizon(sc.reads_ly, sc.reads_stat, sc.period);
                let n = (h - 1) / sc.period;
                if n >= 1 {
                    self.wl_advance(n * sc.period);
                    self.cpu.wl_stamp = self.scheduler.cycles;
                    return;
                }
            }
        }
        self.cpu.wl_head = self.cpu.pc as i32;
        self.cpu.wl_head_from = self.cpu.wl_from;
        self.cpu.wl_snap = regs;
        self.cpu.wl_stamp = now;
        self.cpu.wl_writes = self.memory.write_count;
    }

    #[inline(always)]
    pub fn wl_m3_undeferred(&mut self) -> bool {
        (self.ppu.lcd_status & 3u8) == 3u8 && self.ppu.lazy_end <= 0
    }

    /// A halted CPU with nothing to wake it before the horizon spends those
    /// M-cycles in one step. true = advanced.
    #[inline(never)]
    pub fn wl_halt_skip(&mut self) -> bool {
        if self.interrupts.interrupt_ready() {
            return false;
        }
        if CGB_HALT_PPU_LEAD_ANY && self.halt_lead_live() {
            return false;
        }
        let h = self.wl_horizon(false, false, 0);
        let n = (h - 1) / 4;
        if n < 2 {
            self.cpu.wl_halt_m3 = h <= 0 && self.wl_m3_undeferred();
            return false;
        }
        self.wl_advance(n * 4);
        true
    }

    pub fn tick(&mut self) {
        // `locked` is tested only behind `halted`, so the running CPU pays nothing.
        if self.cpu.halted {
            self.cpu.cached_hl = -1;
            // The halts no interrupt ends: opcode lockup and STOP mode.
            if self.cpu.locked {
                if self.cpu.stopped {
                    self.cpu_stop_tick();
                } else {
                    self.mem_tick_extra(4);
                }
                return;
            }
            if GB_IDLE_SKIP != 0
                && self.wl_mark != self.cpu.wl_halt_fail
                && !(self.cpu.wl_halt_m3 && self.wl_m3_undeferred())
            {
                if self.wl_halt_skip() {
                    return;
                }
                self.cpu.wl_halt_fail = self.wl_mark;
            }
            // The halt ends on IF & IE regardless of IME (HALT_IF_SAMPLE_T).
            if self.cpu_halt_tick() {
                self.cpu_halt_wake();
            }
            return;
        }
        #[cfg(feature = "trace_hook")]
        if let Some(hook) = self.trace_hook {
            let pc = self.cpu.pc;
            let op = self.read_byte(self.cpu.pc);
            hook(self, pc, op);
        }
        if GB_IDLE_SKIP != 0 && self.cpu.wl_edge {
            self.wl_head_check();
        }
        let opcode = self.mem_read(self.cpu.pc);
        self.cpu_exec_fetched(opcode);
    }
}
