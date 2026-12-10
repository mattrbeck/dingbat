//! ppu.nim, second half: from `ppu_handle_stat_interrupt` to the end of the
//! file (the STAT line, the CGB LYC comparator, VRAM DMA, `mode_flag=`, the
//! pipeline-register stores and the register read/write switch).

use super::*;

impl Gb {
    pub fn ppu_handle_stat_interrupt(&mut self) {
        if !self.ppu.lcd_enabled() {
            return;
        }
        if self.ppu.stat_drop_pending {
            self.stat_drop_settle();
        }
        let settling = self.ppu.ly == 0u8 && self.ppu.lyc_settling() && !self.lyc_settle_halt_skip();
        let v = self.ppu.ly == self.ppu.lyc && !settling;
        self.ppu.set_coincidence_flag(v);
        if settling
            && self.ppu.lyc == 153u8
            && (self.quirks.lyc_compare_hold
                || (LYC153_HOLD_DS != 0 && self.memory.current_speed != 0u8 && self.cgb_enabled))
        {
            self.ppu.set_coincidence_flag(true);
        }
        // Nim's `src_settled()` template, captured locals and all.
        macro_rules! src_settled {
            () => {
                if LYC_SRC_RELATCH_LEAD == 0 {
                    !settling
                } else {
                    !settling || self.ppu.cycle_counter >= self.lyc_src_relatch_dot()
                }
            };
        }
        let en = self.stat_enables_now();
        let stat_flag = (self.ppu.irq_ly_of() == self.lyc_sampled_of() && (en & 0x40u8) != 0 && src_settled!())
            || (CGB_LYC153_SRC_HOLD
                && settling
                && self.ppu.lyc == 153u8
                && (en & 0x40u8) != 0
                && self.lyc153_src_held())
            || (self.m2_source() && (en & 0x20u8) != 0)
            || ((en & 0x20u8) != 0 && self.m2_line144())
            || (self.m0_source() && (en & 0x08u8) != 0)
            || (self.irq_m1_of() == 1 && (en & 0x10u8) != 0);
        if !self.ppu.old_stat_flag && stat_flag {
            // PORT: dropped when defined(gb_stat_read_trace), defined(gb_phase_trace),
            // defined(gb_stat_src_trace)
            self.interrupts.lcd_stat_interrupt = true;
            // PORT: `or defined(gb_dispatch_trace)` dropped from the condition
            if STAT_DISPATCH_MIN_AGE_DS != 0 {
                self.ppu.stat_if_dot = self.ppu.cycle_counter;
                self.ppu.stat_if_ly = self.ppu.ly;
                self.ppu.stat_if_m0 = self.ppu.stat_if_m0_rise;
            }
        }
        self.ppu.old_stat_flag = stat_flag;
    }

    // ---- The CGB comparator samples LYC ----

    #[inline]
    pub fn lyc_sample_step_dot(&mut self) -> i32 {
        self.ppu.gb_line_end()
            - (if self.memory.current_speed == 0u8 { STAT_LYC_LY_LEAD_DOTS as i32 } else { STAT_LYC_LY_LEAD_DS as i32 })
    }

    #[inline(never)]
    pub fn lyc_sample_land(&mut self) {
        self.lyc_land_left = -1;
        let old = self.lyc_sampled;
        self.lyc_sampled = self.lyc_land_val;
        // PORT: dropped when defined(gb_stat_read_trace)
        self.lyc_bridge = self.ppu.cycle_counter == self.lyc_sample_step_dot()
            && (CGB_LYC_BRIDGE == 2 || old == self.ppu.irq_ly_of())
            && !(self.ppu.ly == 0u8 && self.ppu.mode_flag() == 1u8);
    }

    #[inline(never)]
    pub fn lyc_sample_settle(&mut self) {
        if !self.ppu.lcd_enabled() {
            return;
        }
        let bit = self.ppu.lcd_status & 0x04u8;
        self.ppu_handle_stat_interrupt();
        self.ppu.lcd_status = (self.ppu.lcd_status & !0x04u8) | bit;
    }

    pub fn lyc_sample_write(&mut self, val: u8) {
        if self.lyc_land_left >= 0 {
            self.lyc_sample_land();
            self.lyc_bridge = false;
            self.lyc_sample_settle();
        }
        if !self.ppu.lcd_enabled() {
            self.lyc_sampled = val;
            return;
        }
        let at = self.ppu.cycle_counter + ((CGB_LYC_LAND_T as i32) >> self.memory.current_speed);
        let grid = self.lyc_sample_step_dot() + CGB_LYC_LATCH_PHASE as i32;
        let wait = ((grid - at) % 4 + 4) % 4;
        self.lyc_land_val = val;
        self.lyc_land_left = (at + wait - self.ppu.cycle_counter) as i8;
    }

    // ---- An ordinary LY advance is an edge the STAT line has to see too ----

    #[inline]
    pub fn ly_advance_open(&mut self) -> u8 {
        if self.ppu.stat_write_pending && !(LYC_PARK_OPEN_DMG != 0 && self.lyc_park_open) {
            return 0u8;
        }
        if CGB_LYC_CMP_LATCH && CGB_LYC_BRIDGE != 0 {
            if self.lyc_bridge {
                return 0u8;
            }
        }
        let result = self.ppu.lcd_status & 0x40u8;
        self.ppu.lcd_status = self.ppu.lcd_status & 0b1011_1111u8;
        result
    }

    #[inline]
    pub fn ly_advance_close(&mut self, lyc_en: u8) {
        self.ppu.lcd_status = self.ppu.lcd_status | lyc_en;
        self.ppu_handle_stat_interrupt();
    }

    pub fn ppu_stat_write_glitch(&mut self) {
        if !self.ppu.lcd_enabled() {
            return;
        }
        if self.ppu.old_stat_flag {
            return;
        }
        let mut m0 = self.ppu.mode_flag() == 0;
        if STAT_GLITCH_M0_LEAD != 0 && STAT_IRQ_SPLIT {
            if !m0
                && self.ppu.mode_flag() == 3
                && self.ppu.irq_mode == 0u8
                && self.ppu.cycle_counter >= (self.ppu.irq_chg_dot as i32) + STAT_GLITCH_M0_LEAD as i32
            {
                m0 = true;
            }
        }
        if self.ppu.ly == self.ppu.lyc || m0 || self.ppu.mode_flag() == 1 {
            // PORT: dropped when defined(gb_stat_read_trace)
            self.interrupts.lcd_stat_interrupt = true;
            self.ppu.old_stat_flag = true;
        }
    }

    #[inline(never)]
    pub fn ppu_stat_write_lcd_off(&mut self, val: u8) {
        let matched = self.ppu.coincidence_flag();
        let level = matched && (val & 0x40u8) != 0;
        if !self.ppu.old_stat_flag && (level || (matched && !self.cgb_enabled)) {
            self.interrupts.lcd_stat_interrupt = true;
        }
        self.ppu.old_stat_flag = level;
    }

    pub fn ppu_flush_stat_write(&mut self) {
        if self.ppu.stat_write_pending {
            self.ppu.stat_write_pending = false;
            if LYC_PARK_OPEN_DMG != 0 {
                self.lyc_park_open = false;
            }
            self.ppu_handle_stat_interrupt();
        }
    }

    pub fn ppu_flush_hdma_bytes(&mut self) {
        if !self.ppu.hdma_bytes_held {
            return;
        }
        self.ppu.hdma_bytes_held = false;
        let lost: u16 = if VDMA_M3_PORT != 0 { self.ppu.vdma_held_lost } else { 0u16 };
        for byte in 0..0x10isize {
            if ((lost >> byte) & 1u16) == 0u16 {
                let idx = self.ppu.hdma_held_dst as isize + byte;
                let v = self.ppu.hdma_held[byte as usize];
                self.write_byte(idx, v);
            }
        }
    }

    #[inline(never)]
    pub fn ppu_land_hdma_if_due(&mut self) {
        let cc = self.ppu.cycle_counter;
        if cc >= self.ppu.hdma_hold_until || cc < self.ppu.hdma_hold_from {
            self.ppu_flush_hdma_bytes();
        }
    }

    #[inline]
    pub fn ppu_charge_hdma_overhead(&mut self) {
        if HDMA_BLOCK_OVERHEAD_BUS != 0 {
            self.mem_tick_components(HDMA_BLOCK_OVERHEAD_BUS, false, false);
        }
    }

    #[inline(never)]
    pub fn ppu_charge_hdma_overhead_cold(&mut self) {
        self.ppu_charge_hdma_overhead();
    }

    pub fn ppu_copy_hdma_block(&mut self, in_cpu_cycle: bool, charge_overhead: bool) -> bool {
        let src_base = self.ppu.hdma_src as isize;
        let dst_base = 0x8000isize | ((self.ppu.hdma_dst & 0x1FF0u16) as isize);
        let src_legal = src_base < 0x8000 || (src_base >= 0xA000 && src_base < 0xE000);
        let hold = HDMA_VISIBLE_DOTS != 0 && in_cpu_cycle;
        if hold {
            self.ppu_flush_hdma_bytes();
        }
        // PORT: Nim's `fp = gb.fifo_ppu` alias is `gb.ppu` here.
        let port = VDMA_M3_PORT != 0 && self.ppu.lcd_enabled() && (self.ppu.mode_flag() >= 2u8 || self.ppu.first_line);
        if VDMA_M3_PORT != 0 {
            if hold {
                self.ppu.vdma_held_lost = 0u16;
            }
            self.ppu.vdma_copying = port;
        }
        let lead = HDMA_OVERHEAD_LEADS != 0 || (HDMA_BOUNDARY_ACQUIRE != 0 && self.hdma_boundary_grant);
        if VDMA_OVERHEAD_FREES_BUS != 0 {
            if lead && charge_overhead {
                self.ppu_charge_hdma_overhead_cold();
            }
        }
        // PORT: declared under `when VDMA_OAM_BUS_CAPTURE != 0` in Nim.
        let mut vdma_bus_was = false;
        if VDMA_OAM_BUS_CAPTURE != 0 {
            vdma_bus_was = self.memory.vdma_bus_hold;
            self.memory.vdma_bus_hold = true;
        }
        if VDMA_OVERHEAD_FREES_BUS == 0 {
            if lead && charge_overhead {
                self.ppu_charge_hdma_overhead_cold();
            }
        }
        // Nim's `copy_bytes` template: `$byte` is the injected loop index the
        // value expression reads.
        macro_rules! copy_bytes {
            ($byte:ident, $value:expr) => {
                for $byte in 0..0x10isize {
                    let val: u8 = $value;
                    if VDMA_M3_PORT != 0 {
                        let lost = port
                            && (if self.ppu.vdma_lost_dot == self.ppu.cycle_counter {
                                self.ppu.vdma_lost
                            } else {
                                self.vdma_port_busy()
                            });
                        if hold {
                            self.ppu.hdma_held[$byte as usize] = val;
                            if lost {
                                self.ppu.vdma_held_lost = self.ppu.vdma_held_lost | (1u16 << $byte);
                            }
                        } else if !lost {
                            self.write_byte(dst_base + $byte, val);
                        }
                    } else {
                        if hold {
                            self.ppu.hdma_held[$byte as usize] = val;
                        } else {
                            self.write_byte(dst_base + $byte, val);
                        }
                    }
                    let n = 2isize << (self.memory.current_speed as isize);
                    self.mem_tick_bus(n, false, false);
                    if VDMA_M3_PORT != 0 {
                        if port {
                            self.mem_tick_ppu(1, true);
                            self.ppu.vdma_lost = self.vdma_port_busy();
                            self.ppu.vdma_lost_dot = self.ppu.cycle_counter + 1;
                            self.mem_tick_ppu(1, true);
                        } else {
                            self.mem_tick_ppu(2, true);
                        }
                    } else {
                        self.mem_tick_ppu(2, true);
                    }
                    if VDMA_OAM_BUS_CAPTURE != 0 {
                        if (self.scheduler.cycles & 3) == 0 {
                            self.mem_vdma_bus_capture(((src_base + $byte) & 0xFF) as u8, val);
                        }
                    }
                }
            };
        }
        if src_legal {
            if VDMA_BUS_RESIDUE != 0 {
                self.vdma_residue = 0;
            }
            copy_bytes!(byte, self.read_byte(src_base + byte));
        } else {
            let mut residue = 0i16;
            if VDMA_BUS_RESIDUE != 0 {
                residue = self.vdma_residue;
                self.vdma_residue = 0;
                // PORT: dropped when defined(gb_dma_trace)
            }
            copy_bytes!(byte, if byte == 0 && residue != 0 { (residue - 1) as u8 } else { 0xFFu8 });
        }
        if VDMA_M3_PORT != 0 {
            self.ppu.vdma_copying = false;
            if charge_overhead {
                self.ppu.vdma_lost_dot = -1;
            }
        }
        if VDMA_OVERHEAD_FREES_BUS == 0 {
            if !lead && charge_overhead {
                self.ppu_charge_hdma_overhead();
            }
        }
        if VDMA_OAM_BUS_CAPTURE != 0 {
            self.memory.vdma_bus_hold = vdma_bus_was;
        }
        if VDMA_OVERHEAD_FREES_BUS != 0 {
            if !lead && charge_overhead {
                self.ppu_charge_hdma_overhead();
            }
        }
        if hold {
            self.ppu.hdma_held_dst = dst_base as i32;
            self.ppu.hdma_hold_from = self.ppu.cycle_counter;
            self.ppu.hdma_hold_until = self.ppu.cycle_counter + HDMA_VISIBLE_DOTS as i32;
            self.ppu.hdma_bytes_held = true;
        }
        self.ppu.hdma_src = self.ppu.hdma_src + 0x10;
        let dst_overflow = self.ppu.hdma_dst == 0xFFF0u16;
        self.ppu.hdma_dst = self.ppu.hdma_dst + 0x10;
        self.ppu.hdma5 = self.ppu.hdma5 - 1;
        !dst_overflow
    }

    pub fn ppu_step_hdma(&mut self, in_cpu_cycle: bool, charge_overhead: bool) {
        if self.ppu.hdma_copying {
            return;
        }
        // PORT: dropped when defined(gb_dma_trace)
        self.ppu.hdma_copying = true;
        self.ppu.hdma_block_due = false;
        let may_continue = self.ppu_copy_hdma_block(in_cpu_cycle, charge_overhead);
        if self.ppu.hdma5 == 0xFF || !may_continue {
            self.ppu.hdma_active = false;
        }
        self.ppu.hdma_copying = false;
    }

    #[inline]
    pub fn ppu_set_irq_mode(&mut self, mode: u8) {
        if self.ppu.irq_mode != mode {
            self.ppu.irq_mode = mode;
            self.ppu.irq_chg_dot = self.ppu.cycle_counter as i16;
            if STAT_DISPATCH_MIN_AGE_DS != 0 {
                self.ppu.stat_if_m0_rise = mode == 0u8;
                self.ppu_handle_stat_interrupt();
                self.ppu.stat_if_m0_rise = false;
            } else {
                self.ppu_handle_stat_interrupt();
            }
        }
    }

    pub fn ppu_hdma_wake(&mut self, lead_paid: i32) {
        if !self.ppu.hdma_block_due {
            return;
        }
        let margin =
            core::cmp::max(0i32, ((HDMA_WAKE_M0_MARGIN >> (self.memory.current_speed as isize)) as i32) - lead_paid);
        if self.ppu.hdma_active
            && (self.ppu.lcd_status & 3u8) == 0u8
            && (HDMA_WAKE_M0_MARGIN == 0 || self.ppu.cycle_counter + margin < self.ppu.gb_line_end())
        {
            self.ppu_step_hdma(false, true);
        } else {
            self.ppu.hdma_block_due = false;
        }
    }

    #[inline(always)]
    pub fn hdma_halt_mdots(&mut self) -> i32 {
        (4isize >> ((self.memory.current_speed ^ (if self.hdma_switch_stall { 1u8 } else { 0u8 })) as isize)) as i32
    }

    pub fn ppu_hdma_block_untimed(&mut self) {
        let src_base = self.ppu.hdma_src as isize;
        let dst_base = 0x8000isize | ((self.ppu.hdma_dst & 0x1FF0u16) as isize);
        let src_legal = src_base < 0x8000 || (src_base >= 0xA000 && src_base < 0xE000);
        for byte in 0..0x10isize {
            let v = if src_legal { self.read_byte(src_base + byte) } else { 0xFFu8 };
            self.write_byte(dst_base + byte, v);
        }
        self.ppu.hdma_src = self.ppu.hdma_src + 0x10;
        self.ppu.hdma_dst = self.ppu.hdma_dst + 0x10;
    }

    #[inline(never)]
    pub fn ppu_hdma_halt_takenuest(&mut self) {
        // PORT: dropped when defined(gb_dma_trace)
        self.ppu.hdma_block_due = false;
        self.hdma_halt_open = false;
        let pc = self.cpu.pc as isize;
        self.hdma_latch = self.read_byte(pc);
        if self.hdma_switch_stall && self.memory.current_speed == 1u8 {
            self.ppu_hdma_block_untimed();
            self.ppu.hdma_active = false;
            self.hdma_latch_run = true;
        } else {
            self.hdma_halt_taken = true;
        }
    }

    #[inline(never)]
    pub fn ppu_hdma_pay_halt_request(&mut self) {
        self.hdma_halt_taken = false;
        self.hdma_absorb = true;
        self.ppu.hdma_block_due = false;
        if self.ppu.hdma_active {
            self.ppu_step_hdma(false, false);
            if VDMA_M3_PORT != 0 {
                self.ppu.vdma_lost_dot = -1;
            }
        }
    }
}

impl GbPpu {
    pub fn win_check_push(&mut self, dot: i32, wr: bool) {
        let w = if wr { 1u8 } else { 0u8 };
        if self.win_check_dot < 0 {
            self.win_check_dot = dot;
            self.win_check_wr = w;
            return;
        }
        if self.win_check_dot2 >= 0 {
            if (self.win_check_wr & 1u8) != 0 {
                self.wy_cmp = self.wy;
            }
            self.win_check_dot = self.win_check_dot2;
            self.win_check_wr = self.win_check_wr >> 1;
            self.win_check_dot2 = -1;
        }
        if dot >= self.win_check_dot {
            self.win_check_dot2 = dot;
            self.win_check_wr = (self.win_check_wr & 1u8) | (w << 1);
        } else {
            self.win_check_dot2 = self.win_check_dot;
            self.win_check_dot = dot;
            self.win_check_wr = ((self.win_check_wr & 1u8) << 1) | w;
        }
    }

    #[inline(always)]
    pub fn win_check_rebase(&mut self, n: i32) {
        if self.win_check_dot >= 0 {
            self.win_check_dot -= n;
        }
        if self.win_check_dot2 >= 0 {
            self.win_check_dot2 -= n;
        }
    }

    #[inline(always)]
    pub fn win_check_clear(&mut self) {
        self.win_check_dot = -1;
        self.win_check_dot2 = -1;
        self.win_check_wr = 0;
        self.wy_cmp = self.wy;
    }
}

impl Gb {
    #[inline]
    pub fn win_line_wy(&mut self) -> u8 {
        let mut result = self.ppu.wy_cmp;
        if WIN_LINE_CHECK_DOT_SS != 0 && WIN_CHECK_DEFER_ANY {
            if self.ppu.win_check_dot >= 0 && self.memory.current_speed == 0u8 {
                if ((self.ppu.win_check_wr & 1u8) != 0 && self.ppu.win_check_dot <= WIN_LINE_CHECK_DOT_SS as i32)
                    || ((self.ppu.win_check_wr & 2u8) != 0
                        && self.ppu.win_check_dot2 >= 0
                        && self.ppu.win_check_dot2 <= WIN_LINE_CHECK_DOT_SS as i32)
                {
                    result = self.ppu.wy;
                }
            }
        }
        result
    }

    /// Nim `mode_flag=`.
    pub fn set_mode_flag(&mut self, mode: u8) {
        let prev_mode = self.ppu.mode_flag();
        if HDMA_VISIBLE_DOTS != 0 {
            if self.ppu.hdma_bytes_held {
                self.ppu_flush_hdma_bytes();
            }
        }
        // PORT: dropped when defined(gb_dma_trace)
        if self.ppu.first_line && self.ppu.mode_flag() == 0 && mode == 2 {
            self.ppu.first_line = false;
        }
        if mode == 1 {
            self.ppu.window_trigger = false;
        } else if mode == 2 && WIN_LINE0_CHECK_DOT_CGB != 0 && self.ppu.ly == 0u8 && self.cgb_enabled {
            let d = if self.memory.current_speed != 0u8 {
                WIN_LINE0_CHECK_DOT_CGB_DS as i32
            } else {
                WIN_LINE0_CHECK_DOT_CGB as i32
            };
            self.ppu.win_check_push(d, false);
        } else if mode == 2 && self.win_line_wy() == self.ppu.ly && self.ppu.window_enabled() {
            // PORT: dropped when defined(gb_win_trace)
            self.ppu.window_trigger = true;
            self.ppu.fifo_arm_window();
        }
        if mode != prev_mode {
            self.ppu.stat_prev_mode = prev_mode;
            if STAT_MODE3_LAG != 0 || STAT_MODE3_LAG_CGB != 0 {
                self.ppu.stat_chg_dot = self.ppu.cycle_counter
                    + (if mode == 3 {
                        STAT_MODE3_LAG as i32 + (if self.cgb_enabled { STAT_MODE3_LAG_CGB as i32 } else { 0i32 })
                    } else {
                        0i32
                    });
            } else {
                self.ppu.stat_chg_dot = self.ppu.cycle_counter;
            }
        }
        self.ppu.lcd_status = (self.ppu.lcd_status & 0b1111_1100u8) | mode;
        if STAT_IRQ_SPLIT {
            if self.ppu.irq_mode != mode {
                if LCDON_M0_LAG_DS != 0 {
                    if mode == 0u8 && self.ppu.first_line && self.memory.current_speed != 0u8 {
                        self.m0_late_fire = true;
                        self.scheduler.schedule(LCDON_M0_LAG_DS, etGbLycEdge);
                    } else {
                        self.ppu.irq_mode = mode;
                        self.ppu.irq_chg_dot = self.ppu.cycle_counter as i16;
                    }
                } else {
                    self.ppu.irq_mode = mode;
                    self.ppu.irq_chg_dot = self.ppu.cycle_counter as i16;
                }
            }
        }
        self.ppu_handle_stat_interrupt();
        let hdma_cpu_stopped = self.cpu.halted || self.hdma_switch_stall;
        // PORT: declared under `when HDMA_HALT_REQ != 0` in Nim.
        let mut hdma_halt_first = false;
        if HDMA_HALT_REQ != 0 {
            hdma_halt_first = self.hdma_halt_open;
            self.hdma_halt_open = false;
        }
        // PORT: declared under `when HDMA_HALT_M0_BLIND != 0` in Nim.
        let mut hdma_seen_was = 0u8;
        if HDMA_HALT_M0_BLIND != 0 {
            hdma_seen_was = self.ppu.hdma_seen_mode;
            let mut hdma_since_halt = self.ppu.cycle_counter - self.ppu.hdma_halt_dot;
            if hdma_since_halt < 0 {
                hdma_since_halt += self.ppu.gb_line_end();
            }
            let hdma_blind_lag =
                (if self.memory.current_speed != 0u8 { HDMA_HALT_BLIND_LAG_DS } else { HDMA_HALT_BLIND_LAG }) as i32;
            if (!hdma_cpu_stopped) || hdma_since_halt <= hdma_blind_lag {
                self.ppu.hdma_seen_mode = mode;
            }
        }
        if mode == 0 && prev_mode != 0 && self.ppu.hdma_active && self.ppu.lcd_enabled() {
            if HDMA_HALT_REQ != 0 {
                if self.hdma_absorb || self.ppu.hdma_copying {
                    return;
                }
                if hdma_cpu_stopped
                    && hdma_halt_first
                    && self.ppu.cycle_counter >= self.ppu.hdma_halt_dot
                    && self.ppu.cycle_counter + HDMA_GRANT_FETCH_DOTS as i32
                        <= self.ppu.hdma_halt_dot + self.hdma_halt_mdots()
                {
                    self.ppu_hdma_halt_takenuest();
                    return;
                }
            }
            if HDMA_SPEEDSWITCH_KILL_W != 0 && HDMA_HALT_REQ == 0 {
                if self.ppu.hdma_kill_from >= 0 {
                    let d = self.ppu.cycle_counter - self.ppu.hdma_kill_from;
                    // PORT: dropped when defined(gb_dma_trace)
                    self.ppu.hdma_kill_from = -1;
                    if d >= 0 && d < HDMA_SPEEDSWITCH_KILL_W as i32 {
                        self.ppu.hdma_active = false;
                        self.ppu.hdma_block_due = false;
                        return;
                    }
                }
            }
            if HDMA_DISABLE_GRACE_DOTS != 0 {
                self.ppu.hdma_due_dot = self.ppu.cycle_counter;
            }
            // PORT: dropped when defined(gb_dma_trace)
            if HDMA_HALT_M0_BLIND != 0 && HDMA_WAKE_BLIND_DOTS > 0 {
                if !hdma_cpu_stopped && hdma_seen_was == 0u8 {
                    let mut since_wake = self.ppu.cycle_counter - self.hdma_wake_dot;
                    if since_wake < 0 {
                        since_wake += self.ppu.gb_line_end();
                    }
                    if since_wake <= (HDMA_WAKE_BLIND_DOTS >> (self.memory.current_speed as isize)) as i32 {
                        return;
                    }
                }
            }
            if hdma_cpu_stopped {
                if HDMA_HALT_M0_BLIND != 0 {
                    if hdma_seen_was == 0u8 {
                        return;
                    }
                }
                self.ppu.hdma_block_due = true;
                self.ppu.hdma_due_delay = 0;
                if HDMA_GRANT_FETCH_DOTS >= 0 {
                    self.ppu.hdma_due_deadline = i32::MAX;
                }
                if HDMA_STEAL_LEAD_DOTS >= 0 {
                    self.ppu.hdma_due_deadline = i32::MAX;
                }
            } else {
                if HDMA_GRANT_FETCH_DOTS >= 0 {
                    self.ppu.hdma_block_due = true;
                    self.ppu.hdma_due_delay = 0;
                    let mut dl = self.ppu.cycle_counter + HDMA_GRANT_FETCH_DOTS as i32;
                    if HDMA_LCDON_LINE0_LAG != 0 && LCD_ON_STAT_READ_LAG != 0 {
                        if self.ppu.first_line {
                            dl += LCD_ON_STAT_READ_LAG as i32;
                        }
                    }
                    let le = self.ppu.gb_line_end();
                    if dl >= le {
                        dl = le - 1;
                    }
                    self.ppu.hdma_due_deadline = dl;
                } else if HDMA_STEAL_LEAD_DOTS >= 0 {
                    self.ppu.hdma_block_due = true;
                    self.ppu.hdma_due_delay = 0;
                    self.ppu.hdma_due_deadline = self.ppu.cycle_counter
                        + HDMA_STEAL_LEAD_DOTS as i32
                        + (4isize >> self.memory.current_speed) as i32;
                } else if HDMA_STEAL_DELAY_M != 0 {
                    self.ppu.hdma_block_due = true;
                    self.ppu.hdma_due_delay = (HDMA_STEAL_DELAY_M - 1) as i8;
                } else {
                    self.ppu_step_hdma(true, true);
                }
            }
        }
    }

    #[inline(never)]
    pub fn ly_advance_line(&mut self) {
        let lyc_en = self.ly_advance_open();
        self.set_mode_flag(2u8);
        self.ly_advance_close(lyc_en);
    }

    #[inline(never)]
    pub fn ly_advance_vblank(&mut self) {
        if STAT_LYC_LY_LEAD_ANY && LYC_STEPPED_VBLANK_SHUT != 0 {
            if (if self.memory.current_speed == 0u8 { STAT_LYC_LY_LEAD_DOTS } else { STAT_LYC_LY_LEAD_DS }) != 0 {
                self.ppu_handle_stat_interrupt();
                return;
            }
        }
        let lyc_en = self.ly_advance_open();
        self.ppu_handle_stat_interrupt();
        self.ly_advance_close(lyc_en);
    }
}

knob!(VBLANK_ENTRY_MODE_AFTER: isize = 1);

impl Gb {
    #[inline(never)]
    pub fn ly_advance_vblank_entry(&mut self) {
        if CGB_LINE_END_ACTIVE {
            if self.cgb_enabled && self.memory.current_speed == 0u8 {
                self.ppu_handle_stat_interrupt();
                self.set_mode_flag(1u8);
                return;
            }
        }
        let lyc_en = self.ly_advance_open();
        self.ppu_handle_stat_interrupt();
        if VBLANK_ENTRY_MODE_AFTER != 0 {
            self.ly_advance_close(lyc_en);
            self.set_mode_flag(1u8);
        } else {
            self.set_mode_flag(1u8);
            self.ly_advance_close(lyc_en);
        }
    }
}

pub fn ppu_update_palette(palette: &mut [u8; 4], val: u8) {
    palette[0] = val & 0x3;
    palette[1] = (val >> 2) & 0x3;
    palette[2] = (val >> 4) & 0x3;
    palette[3] = (val >> 6) & 0x3;
}

pub fn ppu_palette_from_array(palette: [u8; 4]) -> u8 {
    palette[0] | (palette[1] << 2) | (palette[2] << 4) | (palette[3] << 6)
}

impl Gb {
    pub fn ppu_run_gdma(&mut self) {
        if HDMA_OVERHEAD_LEADS != 0 {
            self.ppu_charge_hdma_overhead();
        }
        for _ in 0..=(self.ppu.hdma5 as isize) {
            if !self.ppu_copy_hdma_block(false, false) {
                break;
            }
        }
        if VDMA_M3_PORT != 0 {
            self.ppu.vdma_lost_dot = -1;
        }
        if HDMA_OVERHEAD_LEADS == 0 {
            self.ppu_charge_hdma_overhead();
        }
        if GDMA_SETUP_MCYCLES != 0 {
            self.mem_tick_components(4 * GDMA_SETUP_MCYCLES, false, false);
        }
    }
}

knob!(HDMA_START_REQ_LAG: isize = 1);
knob!(HDMA_M2_DMA_HBLANK: isize = 1);

impl Gb {
    #[inline(always)]
    pub fn ppu_hdma_hblank_level(&mut self) -> bool {
        self.ppu.mode_flag() == 0
            || (HDMA_LCDON_LINE0_M0 != 0 && self.ppu.first_line && self.ppu.mode_flag() == 2)
            || (HDMA_M2_DMA_HBLANK != 0 && self.ppu.mode_flag() == 2 && self.memory.dma_busy)
    }

    pub fn ppu_start_hdma(&mut self, val: u8) {
        // PORT: dropped when defined(gb_dma_trace)
        self.ppu.hdma5 = val & 0x7F;
        if HDMA_SPEEDSWITCH_KILL_W != 0 {
            self.ppu.hdma_kill_from = -1;
        }
        if (val & 0x80) != 0 {
            self.ppu.hdma_active = true;
            let in_m0 = self.ppu_hdma_hblank_level();
            if HDMA_START_GRANT_FETCH != 0 && HDMA_GRANT_FETCH_DOTS >= 0 {
                if in_m0 && self.ppu.lcd_enabled() && !self.cpu.halted {
                    self.ppu.hdma_block_due = true;
                    self.ppu.hdma_due_delay = 0;
                    self.ppu.hdma_due_deadline = self.ppu.cycle_counter + HDMA_START_GRANT_FETCH as i32;
                    self.hdma_start_req = true;
                    if HDMA_DISABLE_GRACE_DOTS != 0 {
                        self.ppu.hdma_due_dot = self.ppu.cycle_counter;
                    }
                } else if in_m0 || !self.ppu.lcd_enabled() {
                    self.ppu_step_hdma(false, true);
                }
            } else {
                if in_m0 || !self.ppu.lcd_enabled() {
                    self.ppu_step_hdma(false, true);
                }
            }
        } else {
            if !self.ppu.hdma_active {
                if GDMA_GRANT_FETCH != 0 && HDMA_GRANT_FETCH_DOTS >= 0 {
                    if self.cpu.halted {
                        self.ppu_run_gdma();
                    } else {
                        self.gdma_req = true;
                        self.ppu.hdma_block_due = true;
                        return;
                    }
                } else {
                    self.ppu_run_gdma();
                }
            } else {
                if HDMA_DISABLE_GRACE_DOTS != 0 {
                    if self.ppu.hdma_block_due
                        && self.ppu.hdma_active
                        && self.ppu.cycle_counter - self.ppu.hdma_due_dot >= HDMA_DISABLE_GRACE_DOTS as i32
                    {
                        self.ppu_step_hdma(true, true);
                    }
                }
                self.ppu.hdma_block_due = false;
            }
            self.ppu.hdma_active = false;
        }
    }

    // ---- Which half of a CPU write moves, and which does not ----

    pub fn ppu_write_machinery(&mut self, idx: isize, val: u8) {
        self.fifo_sync();
        match idx {
            0xFF41 => {
                if M2_PULSE_END_EDGE != 0 {
                    self.stat_m2_pulse_settle();
                }
                self.ppu.lcd_status = (self.ppu.lcd_status & 0b1000_0111u8) | (val & 0b0111_1000u8);
                self.ppu_handle_stat_interrupt();
            }
            0xFF55 => {
                self.ppu_start_hdma(val);
            }
            0xFF45 => {
                if CGB_LYC_WRITE_DEFER {
                    self.ppu.lyc = val;
                    if CGB_LYC_EDGE_DEFER {
                        if CGB_LYC_EDGE_POLL {
                            self.memory.lyc_edge_owed = true;
                        } else {
                            self.scheduler.schedule(CGB_LYC_EDGE_SCHED_T, etGbLycEdge);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub fn ppu_defer_machinery_write(&mut self, idx: isize, val: u8) {
        if self.memory.deferred_reg != 0 {
            let reg = self.memory.deferred_reg as isize;
            let v = self.memory.deferred_val;
            self.ppu_write_machinery(reg, v);
        }
        self.memory.deferred_reg = idx as u16;
        self.memory.deferred_val = val;
        self.memory.write_deferred = true;
    }

    #[inline]
    pub fn ppu_store_scy(&mut self, val: u8) {
        self.fifo_sync();
        self.ppu.scy = val;
    }

    #[inline]
    pub fn ppu_store_scx(&mut self, val: u8) {
        self.fifo_sync();
        // PORT: declared under `when SCX_STORE_STALL_DOTS != 0` in Nim.
        let old_scx = self.ppu.scx;
        self.ppu.scx = val;
        self.ppu.fifo_arm_scx();
        if SCX_STORE_STALL_DOTS != 0 {
            self.ppu.fifo_scx_store_stall(old_scx);
        }
    }

    #[inline]
    pub fn ppu_store_wx(&mut self, val: u8) {
        self.fifo_sync();
        let old = self.ppu.wx;
        self.ppu.wx = val;
        self.ppu.fifo_arm_window();
        if WIN_HEAD_WX_SCAN != 0 {
            if old != val && (self.ppu.lcd_status & 3u8) == 3u8 {
                self.ppu.fifo_wx_store_head(old);
            }
        }
    }

    #[inline(always)]
    pub fn win_check_defer(&mut self) -> i32 {
        if WIN_CHECK_DEFER_CGB_DS >= 0 && self.memory.current_speed != 0u8 {
            WIN_CHECK_DEFER_CGB_DS as i32
        } else {
            (if self.cgb_enabled { WIN_CHECK_DEFER_CGB as i32 } else { WIN_CHECK_DEFER_DMG as i32 })
                >> self.memory.current_speed
        }
    }

    pub fn win_check_now(&mut self) {
        let wr = (self.ppu.win_check_wr & 1u8) != 0;
        self.ppu.win_check_dot = self.ppu.win_check_dot2;
        self.ppu.win_check_dot2 = -1;
        self.ppu.win_check_wr = self.ppu.win_check_wr >> 1;
        if wr {
            self.ppu.wy_cmp = self.ppu.wy;
        }
        if WIN_CHECK_CUT_DOTS != 0 || WIN_CHECK_CUT_DOTS_DS != 0 {
            if (self.ppu.lcd_status & 3u8) == 0u8
                && self.ppu.cycle_counter
                    >= self.ppu.gb_line_end()
                        - (if self.memory.current_speed != 0u8 {
                            WIN_CHECK_CUT_DOTS_DS as i32
                        } else {
                            WIN_CHECK_CUT_DOTS as i32
                        })
            {
                return;
            }
        }
        if self.ppu.lcd_enabled()
            && self.ppu.window_enabled()
            && (self.ppu.lcd_status & 3u8) != 1u8
            && self.ppu.ly == self.ppu.wy_cmp
        {
            // PORT: dropped when defined(gb_win_trace)
            // PORT: declared under `when WIN_HEAD_LATE_DOT != 0` in Nim.
            let was = self.ppu.window_trigger;
            self.ppu.window_trigger = true;
            self.ppu.fifo_arm_window();
            if WIN_HEAD_LATE_DOT != 0 {
                if !was
                    && (self.ppu.lcd_status & 3u8) == 3u8
                    && self.ppu.cycle_counter <= WIN_HEAD_LATE_DOT as i32 + (self.ppu.scx & 7) as i32
                {
                    self.ppu.fifo_head_window_late();
                }
            }
        }
    }

    #[inline(never)]
    pub fn win_check_due(&mut self) {
        while self.ppu.win_check_dot == self.ppu.cycle_counter {
            self.win_check_now();
        }
    }

    #[inline]
    pub fn win_check_schedule(&mut self, dots: i32, wr: bool) {
        let dot = self.ppu.cycle_counter + dots;
        self.ppu.win_check_push(dot, wr);
    }

    #[inline]
    pub fn ppu_store_wy(&mut self, val: u8) {
        self.fifo_sync();
        self.ppu.wy = val;
    }

    #[inline]
    pub fn ppu_latch_wy(&mut self, val: u8) {
        self.fifo_sync();
        if WIN_CHECK_DEFER_ANY {
            if self.win_check_defer() != 0 {
                return;
            }
        }
        self.ppu.wy_cmp = val;
        if self.ppu.ly == val
            && (self.ppu.lcd_status & 3u8) != 1u8
            && self.ppu.lcd_enabled()
            && self.ppu.window_enabled()
        {
            self.ppu.window_trigger = true;
            self.ppu.fifo_arm_window();
        }
    }

    #[inline]
    pub fn ppu_store_lcdc(&mut self, val: u8) {
        self.fifo_sync();
        let moved = self.ppu.lcd_control ^ val;
        let flip2 = (moved & 0x04u8) != 0;
        if WIN_CHECK_DEFER_ANY {
            if (moved & 0xA0u8) != 0 && (val & 0xA0u8) == 0xA0u8 && self.win_check_defer() != 0 {
                let dots = self.win_check_defer();
                self.win_check_schedule(dots, false);
            }
        }
        // PORT: dropped when defined(gb_lcdc2_trace)
        self.ppu.lcd_control = val;
        if (moved & 0xA0u8) != 0 && (val & 0xA0u8) == 0xA0u8 {
            let mut imm = true;
            if WIN_CHECK_DEFER_ANY {
                imm = self.win_check_defer() == 0;
            }
            if imm && self.ppu.ly == self.ppu.wy_cmp && (self.ppu.lcd_status & 3u8) != 1u8 {
                // PORT: dropped when defined(gb_win_trace)
                self.ppu.window_trigger = true;
            }
        }
        if CGB_WE_DISABLE_LATE != 0 {
            if (moved & 0x20u8) != 0 && (val & 0x20u8) == 0u8 {
                self.we_off_dot = self.ppu.cycle_counter + CGB_WE_DISABLE_LATE as i32;
            }
        }
        if CGB_WE_ENABLE_FETCH_LATE != 0 {
            if (moved & val & 0x20u8) != 0 && self.ppu.cgb {
                self.we_on_dot = self.ppu.cycle_counter + CGB_WE_ENABLE_FETCH_LATE as i32;
            }
        }
        self.ppu.fifo_arm_window();
        if WIN_REVOKE_DS_PUSH != 0 {
            if (moved & 0x20u8) != 0 && (val & 0x20u8) == 0u8 && self.wd_ds_push {
                self.win_revoke_ds_push();
            }
        }
        if CGB_WE_ENABLE_LATE != 0 {
            if (moved & val & 0x20u8) != 0
                && self.ppu.cgb
                && self.memory.current_speed == 0u8
                && (self.ppu.lcd_status & 3u8) == 3u8
                && !self.ppu.fetching_window
                && self.ppu.lx == self.ppu.win_lx
                && self.ppu.fifo.size > 0
            {
                self.ppu.win_lx = WIN_LX_OFF_V;
            }
        }
        if CGB_TDSEL_ANY {
            if (moved & 0x10u8) != 0 && self.ppu.cgb {
                self.ppu.tdsel_dot = self.ppu.cycle_counter
                    + core::cmp::max(0isize, CGB_TDSEL_LATENCY - self.memory.current_speed as isize) as i32;
            }
        }
        if CGB_MAP_ANY {
            if (moved & 0x48u8) != 0 && self.ppu.cgb {
                self.ppu.map_old = (val ^ moved) & 0x48u8;
                self.ppu.map_dot = self.ppu.cycle_counter
                    + core::cmp::max(0isize, CGB_MAP_LATENCY - self.memory.current_speed as isize) as i32;
            }
        }
        if flip2 {
            self.ppu.lcdc2_flip[1] = self.ppu.lcdc2_flip[0];
            self.ppu.lcdc2_flip[0] = self.ppu.cycle_counter;
            if self.ppu.obj_fix_from <= self.ppu.cycle_counter {
                self.fifo_obj_size_write();
            }
        }
    }

    pub fn ppu_apply_pipeline_write(&mut self, idx: isize, val: u8) {
        match idx {
            0xFF40 => self.ppu_store_lcdc(val),
            0xFF42 => self.ppu_store_scy(val),
            0xFF43 => self.ppu_store_scx(val),
            0xFF4A => {
                self.ppu_store_wy(val);
                self.ppu_latch_wy(val);
            }
            0xFF4B => self.ppu_store_wx(val),
            _ => {}
        }
    }

    pub fn ppu_park_pipeline_write(&mut self, idx: isize, val: u8) {
        if self.memory.pipe_reg != 0 {
            let reg = self.memory.pipe_reg as isize;
            let v = self.memory.pipe_val;
            self.ppu_apply_pipeline_write(reg, v);
        }
        self.memory.pipe_reg = idx as u16;
        self.memory.pipe_val = val;
        self.memory.write_deferred = true;
    }
}

// Sprite helpers

pub fn sprite_on_line(s: GbSprite, line: u8, sprite_height: isize) -> bool {
    (s.y as isize) <= (line as isize) + 16 && (line as isize) + 16 < (s.y as isize) + sprite_height
}

pub fn sprite_priority(s: GbSprite) -> u8 {
    (s.attributes >> 7) & 0x1
}
pub fn sprite_y_flip(s: GbSprite) -> bool {
    ((s.attributes >> 6) & 0x1) == 1
}
pub fn sprite_x_flip(s: GbSprite) -> bool {
    ((s.attributes >> 5) & 0x1) == 1
}
pub fn sprite_dmg_palette(s: GbSprite) -> u8 {
    (s.attributes >> 4) & 0x1
}
pub fn sprite_bank_num(s: GbSprite) -> u8 {
    (s.attributes >> 3) & 0x1
}
pub fn sprite_cgb_palette(s: GbSprite) -> u8 {
    s.attributes & 0b111
}

/// PORT: Nim's `tuple[lo: uint16; hi: uint16]` is `(lo, hi)`.
pub fn sprite_tile_bytes(s: GbSprite, line: u8, sprite_height: isize) -> (u16, u16) {
    let actual_y = s.y as isize - 16;
    let tile_ptr: u16;
    if sprite_height == 8 {
        tile_ptr = (s.tile_num as u16) * 16;
    } else {
        if (actual_y + 8 <= line as isize) != sprite_y_flip(s) {
            tile_ptr = ((s.tile_num | 0x01) as u16) * 16;
        } else {
            tile_ptr = ((s.tile_num & 0xFE) as u16) * 16;
        }
    }
    let sprite_row = (line as isize - actual_y) & 7;
    if sprite_y_flip(s) {
        (tile_ptr + ((7 - sprite_row) as u16) * 2, tile_ptr + ((7 - sprite_row) as u16) * 2 + 1)
    } else {
        (tile_ptr + (sprite_row as u16) * 2, tile_ptr + (sprite_row as u16) * 2 + 1)
    }
}

// PPU register read/write

impl Gb {
    pub fn ppu_read(&mut self, idx: isize) -> u8 {
        match idx {
            0x8000..=0x9FFF => {
                let bank = self.ppu.vram_bank as usize;
                self.ppu.vram[bank][(idx - 0x8000) as usize]
            }
            0xFE00..=0xFE9F => {
                let open = self.ppu.cpu_oam_open(
                    false,
                    0i32,
                    self.quirks.oam_read_open_late,
                    self.memory.current_speed != 0,
                    true,
                );
                // PORT: dropped when defined(gb_oamr_trace)
                if open { self.ppu.sprite_table[(idx - 0xFE00) as usize] } else { 0xFFu8 }
            }
            0xFF40 => self.ppu.lcd_control,
            0xFF41 => {
                let mut rm = self.stat_read_mode();
                if STAT_M2_DMA_READS_0 != 0 {
                    if rm == 2u8 && self.memory.dma_busy {
                        rm = 0u8;
                    }
                }
                // PORT: dropped when defined(gb_stat_read_trace)
                let mut live = (self.ppu.lcd_status & 0b1111_1100u8) | rm;
                if (self.ppu.read_mode & LY_JUST_CHANGED) != 0 {
                    live = live & !0b0000_0100u8;
                    if (self.quirks.lyc_compare_hold
                        || (LYC_JUST_CHANGED_HOLD_DS != 0
                            && self.memory.current_speed != 0u8
                            && self.ppu.cycle_counter < LYC_JUST_CHANGED_HOLD_DS as i32))
                        && self.ppu.lyc == (if self.ppu.ly == 0u8 { 153u8 } else { self.ppu.ly - 1u8 })
                    {
                        live = live | 0b0000_0100u8;
                    }
                }
                if (self.ppu.first_line && rm == 2)
                    || (rm == 1
                        && (self.ppu.lcd_status & 3u8) == 2
                        && !(self.quirks.m1_end_no_mode0 || self.memory.current_speed == 1u8))
                {
                    live & 0b1111_1100u8
                } else {
                    live
                }
            }
            0xFF42 => self.ppu.scy,
            0xFF43 => self.ppu.scx,
            0xFF44 => {
                // PORT: dropped when defined(gb_ly153_probe), defined(gb_lyread_probe)
                if LY153_READ_SPLIT {
                    if self.ppu.ly == 153u8
                        && self.ppu.cycle_counter
                            >= (if self.cgb_enabled
                                && (self.quirks.ly_read_edge_late || self.memory.current_speed == 1u8)
                            {
                                LY153_READ_SNAP_CGB as i32
                            } else {
                                LY153_READ_SNAP as i32
                            })
                    {
                        0u8
                    } else if self.ly_edge_rippling() {
                        self.ppu.ly & (self.ppu.ly + 1u8)
                    } else {
                        self.ppu.ly
                    }
                } else if self.ly_edge_rippling() {
                    self.ppu.ly & (self.ppu.ly + 1u8)
                } else {
                    self.ppu.ly
                }
            }
            0xFF45 => self.ppu.lyc,
            0xFF46 => 0xFFu8,
            0xFF47 => ppu_palette_from_array(self.ppu.bgp),
            0xFF48 => ppu_palette_from_array(self.ppu.obp0),
            0xFF49 => ppu_palette_from_array(self.ppu.obp1),
            0xFF4A => self.ppu.wy,
            0xFF4B => self.ppu.wx,
            0xFF4F => {
                if self.cgb_enabled {
                    0xFEu8 | self.ppu.vram_bank
                } else {
                    0xFFu8
                }
            }
            0xFF51..=0xFF54 => 0xFFu8,
            0xFF55 => {
                if self.cgb_native {
                    (self.ppu.hdma5 & 0x7F) | (if self.ppu.hdma_active { 0x00u8 } else { 0x80u8 })
                } else {
                    0xFFu8
                }
            }
            0xFF68 => {
                if self.cgb_enabled {
                    0x40u8 | (if self.ppu.auto_increment { 0x80u8 } else { 0u8 }) | self.ppu.palette_index
                } else {
                    0xFFu8
                }
            }
            0xFF69 => {
                if self.cgb_native && self.cpu_cram_open(false) {
                    self.ppu.pram[self.ppu.palette_index as usize]
                } else {
                    0xFFu8
                }
            }
            0xFF6A => {
                if self.cgb_enabled {
                    0x40u8 | (if self.ppu.obj_auto_increment { 0x80u8 } else { 0u8 }) | self.ppu.obj_palette_index
                } else {
                    0xFFu8
                }
            }
            0xFF6B => {
                if self.cgb_native && self.cpu_cram_open(false) {
                    self.ppu.obj_pram[self.ppu.obj_palette_index as usize]
                } else {
                    0xFFu8
                }
            }
            _ => 0xFFu8,
        }
    }

    pub fn ppu_write(&mut self, idx: isize, val: u8) {
        self.fifo_sync();
        match idx {
            0x8000..=0x9FFF => {
                let bank = self.ppu.vram_bank as usize;
                self.ppu.vram[bank][(idx - 0x8000) as usize] = val;
            }
            0xFE00..=0xFE9F => {
                self.ppu.sprite_table[(idx - 0xFE00) as usize] = val;
            }
            0xFF40 => {
                if (val & 0x80) != 0 && !self.ppu.lcd_enabled() {
                    if LCD_ON_FRAME_DOTS != 0 && self.ppu.dots_since_frame > LCD_ON_FRAME_DOTS as i32 {
                        #[cfg(feature = "gb_dot_counter")]
                        gb_frame_lcd_on.set(gb_frame_lcd_on.get() + 1);
                        if self.sgb.is_some() {
                            self.ppu.frame = true;
                            self.ppu.dots_since_frame = 0;
                        } else {
                            self.ppu_blank_frame();
                        }
                    }
                    self.ppu.ly = 0;
                    self.ppu.cycle_counter =
                        (LCD_ON_HEAD_START as isize - (4isize >> self.memory.current_speed)) as i32;
                    if STAT_IRQ_SPLIT {
                        self.ppu.irq_ly = 0;
                    }
                    self.ppu.stat_chg_dot = STAT_NO_HOLD;
                    self.set_mode_flag(2u8);
                    self.ppu.first_line = true;
                    if self.sgb.is_none() {
                        self.ppu.lcd_on_first_frame = true;
                    }
                    if LCD_ON_TRIM_ANY {
                        self.ppu.lcdon_lines = 2;
                    }
                }
                // PORT: dropped when defined(gb_m3_trace), defined(gb_win_trace)
                // PORT: declared under `when HDMA_LCD_OFF_BLOCK != 0` in Nim.
                let mut hdma_lcd_off_block = false;
                if HDMA_LCD_OFF_BLOCK != 0 {
                    hdma_lcd_off_block = self.ppu.lcd_enabled()
                        && (val & 0x80u8) == 0u8
                        && self.ppu.hdma_active
                        && (HDMA_LCD_OFF_EDGE == 0 || self.ppu.hdma_block_due || !self.ppu_hdma_hblank_level());
                }
                if CGB_LCDC_LATENCY_ANY {
                    if self.cgb_enabled && ((self.ppu.lcd_control ^ val) & 0x80u8) == 0 {
                        self.ppu_park_pipeline_write(idx, val);
                    } else {
                        self.ppu_store_lcdc(val);
                    }
                } else {
                    self.ppu_store_lcdc(val);
                }
                if HDMA_LCD_OFF_BLOCK != 0 {
                    if hdma_lcd_off_block {
                        self.hdma_start_req = false;
                        self.ppu_step_hdma(false, true);
                    }
                }
                let latency = self.gb_lcdc_mixer_latency();
                self.mixer_write_repaint(MIXER_PRIORITY_BACK as i32, latency, 0i32);
                if OBJ_ABORT != 0 {
                    if (val & 0x02u8) == 0 && (CGB_OBJ_ABORT != 0 || !self.cgb_enabled) {
                        if self.ppu.fetching_sprite && self.ppu.obj_penalty > 0 {
                            self.fifo_obj_abort();
                        } else {
                            if OBJ_ABORT_LATE {
                                let last = self.ppu.obj_abort_last;
                                if self.ppu.cycle_counter > last
                                    && self.ppu.cycle_counter <= last + OBJ_ABORT_LEAD as i32
                                {
                                    self.fifo_obj_abort_late();
                                }
                            }
                        }
                    }
                }
                self.ppu.stat_write_pending = true;
                self.memory.write_deferred = true;
            }
            0xFF41 => {
                // PORT: dropped when defined(gb_stat_read_trace)
                if M2_PULSE_END_EDGE != 0 {
                    self.stat_m2_pulse_settle();
                }
                if !self.cgb_enabled {
                    self.ppu_stat_write_glitch();
                }
                if STAT_WRITE_LCD_OFF != 0 {
                    if !self.ppu.lcd_enabled() {
                        self.ppu_stat_write_lcd_off(val);
                    }
                }
                if STAT_ENABLE_EARLY {
                    self.ppu.stat_wr_dot = self.ppu.cycle_counter as i16;
                }
                self.ppu_defer_machinery_write(idx, val);
                let en = self.ppu.stat_write_drop_enables(val);
                let lyc = self.ppu.lyc;
                let lat = (if self.cgb_enabled { CGB_STAT_ENABLE_LATENCY } else { STAT_ENABLE_LATENCY }) as i32;
                self.stat_drop_arm(en, lyc, lat);
            }
            0xFF42 => {
                // PORT: dropped when defined(gb_m3_trace)
                if CGB_SCY_LATENCY != 0 {
                    if self.cgb_enabled {
                        self.ppu_park_pipeline_write(idx, val);
                    } else {
                        self.ppu_store_scy(val);
                    }
                } else {
                    self.ppu_store_scy(val);
                }
            }
            0xFF43 => {
                // PORT: dropped when defined(gb_m3_trace)
                if CGB_SCX_LATENCY != 0 {
                    if self.cgb_enabled {
                        self.ppu_park_pipeline_write(idx, val);
                    } else {
                        self.ppu_store_scx(val);
                    }
                } else {
                    self.ppu_store_scx(val);
                }
            }
            0xFF44 => {}
            0xFF45 => {
                // PORT: dropped when defined(gb_stat_read_trace)
                if M2_PULSE_END_EDGE != 0 {
                    self.stat_m2_pulse_settle();
                }
                let old_lyc = self.ppu.lyc;
                let mut edge_here = true;
                let latched = CGB_LYC_CMP_LATCH && self.cgb_enabled;
                if CGB_LYC_CMP_LATCH {
                    if latched {
                        self.lyc_sample_write(val);
                    }
                }
                let mut parked = false;
                if CGB_LYC_WRITE_DEFER {
                    if self.cgb_enabled && (CGB_LYC_WRITE_DEFER_DS || self.memory.current_speed == 0) {
                        self.ppu_defer_machinery_write(idx, val);
                        parked = true;
                        if CGB_LYC_EDGE_DEFER {
                            edge_here = false;
                        }
                    } else {
                        self.ppu.lyc = val;
                    }
                } else {
                    self.ppu.lyc = val;
                }
                if CGB_LYC_CMP_LATCH {
                    if !self.cgb_enabled {
                        self.lyc_sampled = val;
                    }
                }
                if latched && !parked {
                    self.ppu_handle_stat_interrupt();
                } else if edge_here {
                    self.ppu.stat_write_pending = true;
                    if LYC_PARK_OPEN_DMG != 0 {
                        self.lyc_park_open = !self.cgb_enabled && old_lyc != self.ppu.ly;
                    }
                }
                self.memory.write_deferred = true;
                if !latched
                    && (LYC_DROP_BOUNDARY_SKIP == 0
                        || self.ppu.cycle_counter + (4i32 >> self.memory.current_speed) < self.ppu.gb_line_end())
                {
                    let en = self.ppu.lcd_status;
                    self.stat_drop_arm(en, val, LYC_DROP_LATENCY_DMG as i32);
                }
            }
            0xFF46 => {}
            0xFF47 | 0xFF48 | 0xFF49 => {
                // PORT: dropped when defined(gb_px_trace)
                let mut or_pixel = false;
                if MIXER_PALETTE_OR != 0 {
                    or_pixel = MIXER_DOT_LAG != 0 && !self.cgb_enabled && MIXER_PALETTE_BACK > 0;
                    if or_pixel {
                        // PORT: Nim's `addr ppu.bgp` etc. is a `&mut` here.
                        let cur: &mut [u8; 4] = match idx {
                            0xFF47 => &mut self.ppu.bgp,
                            0xFF48 => &mut self.ppu.obp0,
                            _ => &mut self.ppu.obp1,
                        };
                        let v = ppu_palette_from_array(*cur) | val;
                        ppu_update_palette(cur, v);
                        or_pixel = self.fifo_recompose_at(MIXER_PALETTE_BACK as i32);
                    }
                }
                match idx {
                    0xFF47 => ppu_update_palette(&mut self.ppu.bgp, val),
                    0xFF48 => ppu_update_palette(&mut self.ppu.obp0, val),
                    _ => ppu_update_palette(&mut self.ppu.obp1, val),
                }
                let latency = self.gb_mixer_latency();
                self.mixer_write_repaint(MIXER_PALETTE_BACK as i32, latency, if or_pixel { 1i32 } else { 0i32 });
                #[cfg(feature = "test_harness")]
                {
                    if or_pixel {
                        self.fifo_race_close();
                    }
                }
            }
            0xFF4A => {
                // PORT: dropped when defined(gb_win_trace)
                if WIN_CHECK_DEFER_ANY {
                    if self.win_check_defer() != 0 {
                        let dots = self.win_check_defer();
                        self.win_check_schedule(dots, true);
                    }
                }
                if CGB_WY_LATENCY_ANY {
                    if self.cgb_enabled {
                        self.ppu_park_pipeline_write(idx, val);
                    } else {
                        self.ppu_store_wy(val);
                        self.ppu_latch_wy(val);
                    }
                } else {
                    self.ppu_store_wy(val);
                    self.ppu_latch_wy(val);
                }
            }
            0xFF4B => {
                // PORT: dropped when defined(gb_win_trace)
                if CGB_WX_LATENCY != 0 {
                    if self.cgb_enabled
                        && (self.quirks.wx_write_late || (CGB_WX_LATE_SS != 0 && self.memory.current_speed == 0u8))
                    {
                        self.ppu_park_pipeline_write(idx, val);
                    } else {
                        self.ppu_store_wx(val);
                    }
                } else {
                    self.ppu_store_wx(val);
                }
            }
            0xFF4F => {
                if self.cgb_ext_io {
                    self.ppu.vram_bank = val & 0x1;
                }
            }
            0xFF51 => {
                if self.cgb_native {
                    self.ppu.hdma_src = ((val as u16) << 8) | (self.ppu.hdma_src & 0x00F0u16);
                }
            }
            0xFF52 => {
                if self.cgb_native {
                    self.ppu.hdma_src = (self.ppu.hdma_src & 0xFF00u16) | ((val & 0xF0) as u16);
                }
            }
            0xFF53 => {
                if self.cgb_native {
                    self.ppu.hdma_dst = ((val as u16) << 8) | (self.ppu.hdma_dst & 0x00F0u16);
                }
            }
            0xFF54 => {
                if self.cgb_native {
                    self.ppu.hdma_dst = (self.ppu.hdma_dst & 0xFF00u16) | ((val & 0xF0) as u16);
                }
            }
            0xFF55 => {
                if self.cgb_native {
                    self.ppu_defer_machinery_write(idx, val);
                }
            }
            0xFF68 => {
                if self.cgb_enabled {
                    self.ppu.palette_index = val & 0x3F;
                    self.ppu.auto_increment = (val & 0x80) != 0;
                }
            }
            0xFF69 => {
                if self.cgb_native {
                    if self.cpu_cram_open(true) {
                        let i = self.ppu.palette_index as usize;
                        self.ppu.pram[i] = val;
                    }
                    if self.ppu.auto_increment {
                        self.ppu.palette_index = (self.ppu.palette_index + 1) & 0x3F;
                    }
                }
            }
            0xFF6A => {
                if self.cgb_enabled {
                    self.ppu.obj_palette_index = val & 0x3F;
                    self.ppu.obj_auto_increment = (val & 0x80) != 0;
                }
            }
            0xFF6B => {
                if self.cgb_native {
                    if self.cpu_cram_open(true) {
                        let i = self.ppu.obj_palette_index as usize;
                        self.ppu.obj_pram[i] = val;
                    }
                    if self.ppu.obj_auto_increment {
                        self.ppu.obj_palette_index = (self.ppu.obj_palette_index + 1) & 0x3F;
                    }
                }
            }
            _ => {}
        }
    }
}
