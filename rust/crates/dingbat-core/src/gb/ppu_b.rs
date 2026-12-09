//! ppu.nim, second half: from `ppu_handle_stat_interrupt` to the end of the
//! file (the STAT line, the CGB LYC comparator, VRAM DMA, `mode_flag=`, the
//! pipeline-register stores and the register read/write switch).

use super::*;

pub fn ppu_handle_stat_interrupt(gb: &mut Gb) {
    if !lcd_enabled(&gb.ppu) {
        return;
    }
    if gb.ppu.stat_drop_pending {
        stat_drop_settle(gb);
    }
    let settling = gb.ppu.ly == 0u8 && lyc_settling(&gb.ppu) && !lyc_settle_halt_skip(gb);
    let v = gb.ppu.ly == gb.ppu.lyc && !settling;
    set_coincidence_flag(&mut gb.ppu, v);
    if settling
        && gb.ppu.lyc == 153u8
        && (gb.quirks.lyc_compare_hold
            || (LYC153_HOLD_DS != 0 && gb.memory.current_speed != 0u8 && gb.cgb_enabled))
    {
        set_coincidence_flag(&mut gb.ppu, true);
    }
    // Nim's `src_settled()` template, captured locals and all.
    macro_rules! src_settled {
        () => {
            if LYC_SRC_RELATCH_LEAD == 0 {
                !settling
            } else {
                !settling || gb.ppu.cycle_counter >= lyc_src_relatch_dot(gb)
            }
        };
    }
    let en = stat_enables_now(gb);
    let stat_flag = (irq_ly_of(&gb.ppu) == lyc_sampled_of(gb)
        && (en & 0x40u8) != 0
        && src_settled!())
        || (CGB_LYC153_SRC_HOLD
            && settling
            && gb.ppu.lyc == 153u8
            && (en & 0x40u8) != 0
            && lyc153_src_held(gb))
        || (m2_source(gb) && (en & 0x20u8) != 0)
        || ((en & 0x20u8) != 0 && m2_line144(gb))
        || (m0_source(gb) && (en & 0x08u8) != 0)
        || (irq_m1_of(gb) == 1 && (en & 0x10u8) != 0);
    if !gb.ppu.old_stat_flag && stat_flag {
        // PORT: dropped when defined(gb_stat_read_trace), defined(gb_phase_trace),
        // defined(gb_stat_src_trace)
        gb.interrupts.lcd_stat_interrupt = true;
        // PORT: `or defined(gb_dispatch_trace)` dropped from the condition
        if STAT_DISPATCH_MIN_AGE_DS != 0 {
            gb.ppu.stat_if_dot = gb.ppu.cycle_counter;
            gb.ppu.stat_if_ly = gb.ppu.ly;
            gb.ppu.stat_if_m0 = gb.ppu.stat_if_m0_rise;
        }
    }
    gb.ppu.old_stat_flag = stat_flag;
}

// ---- The CGB comparator samples LYC ----

#[inline]
pub fn lyc_sample_step_dot(gb: &mut Gb) -> i32 {
    gb_line_end(&gb.ppu)
        - (if gb.memory.current_speed == 0u8 {
            STAT_LYC_LY_LEAD_DOTS as i32
        } else {
            STAT_LYC_LY_LEAD_DS as i32
        })
}

#[inline(never)]
pub fn lyc_sample_land(gb: &mut Gb) {
    gb.lyc_land_left = -1;
    let old = gb.lyc_sampled;
    gb.lyc_sampled = gb.lyc_land_val;
    // PORT: dropped when defined(gb_stat_read_trace)
    gb.lyc_bridge = gb.ppu.cycle_counter == lyc_sample_step_dot(gb)
        && (CGB_LYC_BRIDGE == 2 || old == irq_ly_of(&gb.ppu))
        && !(gb.ppu.ly == 0u8 && mode_flag(&gb.ppu) == 1u8);
}

#[inline(never)]
pub fn lyc_sample_settle(gb: &mut Gb) {
    if !lcd_enabled(&gb.ppu) {
        return;
    }
    let bit = gb.ppu.lcd_status & 0x04u8;
    ppu_handle_stat_interrupt(gb);
    gb.ppu.lcd_status = (gb.ppu.lcd_status & !0x04u8) | bit;
}

pub fn lyc_sample_write(gb: &mut Gb, val: u8) {
    if gb.lyc_land_left >= 0 {
        lyc_sample_land(gb);
        gb.lyc_bridge = false;
        lyc_sample_settle(gb);
    }
    if !lcd_enabled(&gb.ppu) {
        gb.lyc_sampled = val;
        return;
    }
    let at = gb.ppu.cycle_counter + ((CGB_LYC_LAND_T as i32) >> gb.memory.current_speed);
    let grid = lyc_sample_step_dot(gb) + CGB_LYC_LATCH_PHASE as i32;
    let wait = ((grid - at) % 4 + 4) % 4;
    gb.lyc_land_val = val;
    gb.lyc_land_left = (at + wait - gb.ppu.cycle_counter) as i8;
}

// ---- An ordinary LY advance is an edge the STAT line has to see too ----

#[inline]
pub fn ly_advance_open(gb: &mut Gb) -> u8 {
    if gb.ppu.stat_write_pending && !(LYC_PARK_OPEN_DMG != 0 && gb.lyc_park_open) {
        return 0u8;
    }
    if CGB_LYC_CMP_LATCH && CGB_LYC_BRIDGE != 0 {
        if gb.lyc_bridge {
            return 0u8;
        }
    }
    let result = gb.ppu.lcd_status & 0x40u8;
    gb.ppu.lcd_status = gb.ppu.lcd_status & 0b1011_1111u8;
    result
}

#[inline]
pub fn ly_advance_close(gb: &mut Gb, lyc_en: u8) {
    gb.ppu.lcd_status = gb.ppu.lcd_status | lyc_en;
    ppu_handle_stat_interrupt(gb);
}

pub fn ppu_stat_write_glitch(gb: &mut Gb) {
    if !lcd_enabled(&gb.ppu) {
        return;
    }
    if gb.ppu.old_stat_flag {
        return;
    }
    let mut m0 = mode_flag(&gb.ppu) == 0;
    if STAT_GLITCH_M0_LEAD != 0 && STAT_IRQ_SPLIT {
        if !m0
            && mode_flag(&gb.ppu) == 3
            && gb.ppu.irq_mode == 0u8
            && gb.ppu.cycle_counter >= (gb.ppu.irq_chg_dot as i32) + STAT_GLITCH_M0_LEAD as i32
        {
            m0 = true;
        }
    }
    if gb.ppu.ly == gb.ppu.lyc || m0 || mode_flag(&gb.ppu) == 1 {
        // PORT: dropped when defined(gb_stat_read_trace)
        gb.interrupts.lcd_stat_interrupt = true;
        gb.ppu.old_stat_flag = true;
    }
}

#[inline(never)]
pub fn ppu_stat_write_lcd_off(gb: &mut Gb, val: u8) {
    let matched = coincidence_flag(&gb.ppu);
    let level = matched && (val & 0x40u8) != 0;
    if !gb.ppu.old_stat_flag && (level || (matched && !gb.cgb_enabled)) {
        gb.interrupts.lcd_stat_interrupt = true;
    }
    gb.ppu.old_stat_flag = level;
}

pub fn ppu_flush_stat_write(gb: &mut Gb) {
    if gb.ppu.stat_write_pending {
        gb.ppu.stat_write_pending = false;
        if LYC_PARK_OPEN_DMG != 0 {
            gb.lyc_park_open = false;
        }
        ppu_handle_stat_interrupt(gb);
    }
}

pub fn ppu_flush_hdma_bytes(gb: &mut Gb) {
    if !gb.ppu.hdma_bytes_held {
        return;
    }
    gb.ppu.hdma_bytes_held = false;
    let lost: u16 = if VDMA_M3_PORT != 0 { gb.ppu.vdma_held_lost } else { 0u16 };
    for byte in 0..0x10isize {
        if ((lost >> byte) & 1u16) == 0u16 {
            let idx = gb.ppu.hdma_held_dst as isize + byte;
            let v = gb.ppu.hdma_held[byte as usize];
            write_byte(gb, idx, v);
        }
    }
}

#[inline(never)]
pub fn ppu_land_hdma_if_due(gb: &mut Gb) {
    let cc = gb.ppu.cycle_counter;
    if cc >= gb.ppu.hdma_hold_until || cc < gb.ppu.hdma_hold_from {
        ppu_flush_hdma_bytes(gb);
    }
}

#[inline]
pub fn ppu_charge_hdma_overhead(gb: &mut Gb) {
    if HDMA_BLOCK_OVERHEAD_BUS != 0 {
        mem_tick_components(gb, HDMA_BLOCK_OVERHEAD_BUS, false, false);
    }
}

#[inline(never)]
pub fn ppu_charge_hdma_overhead_cold(gb: &mut Gb) {
    ppu_charge_hdma_overhead(gb);
}

pub fn ppu_copy_hdma_block(gb: &mut Gb, in_cpu_cycle: bool, charge_overhead: bool) -> bool {
    let src_base = gb.ppu.hdma_src as isize;
    let dst_base = 0x8000isize | ((gb.ppu.hdma_dst & 0x1FF0u16) as isize);
    let src_legal = src_base < 0x8000 || (src_base >= 0xA000 && src_base < 0xE000);
    let hold = HDMA_VISIBLE_DOTS != 0 && in_cpu_cycle;
    if hold {
        ppu_flush_hdma_bytes(gb);
    }
    // PORT: Nim's `fp = gb.fifo_ppu` alias is `gb.ppu` here.
    let port = VDMA_M3_PORT != 0
        && lcd_enabled(&gb.ppu)
        && (mode_flag(&gb.ppu) >= 2u8 || gb.ppu.first_line);
    if VDMA_M3_PORT != 0 {
        if hold {
            gb.ppu.vdma_held_lost = 0u16;
        }
        gb.ppu.vdma_copying = port;
    }
    let lead = HDMA_OVERHEAD_LEADS != 0 || (HDMA_BOUNDARY_ACQUIRE != 0 && gb.hdma_boundary_grant);
    if VDMA_OVERHEAD_FREES_BUS != 0 {
        if lead && charge_overhead {
            ppu_charge_hdma_overhead_cold(gb);
        }
    }
    // PORT: declared under `when VDMA_OAM_BUS_CAPTURE != 0` in Nim.
    let mut vdma_bus_was = false;
    if VDMA_OAM_BUS_CAPTURE != 0 {
        vdma_bus_was = gb.memory.vdma_bus_hold;
        gb.memory.vdma_bus_hold = true;
    }
    if VDMA_OVERHEAD_FREES_BUS == 0 {
        if lead && charge_overhead {
            ppu_charge_hdma_overhead_cold(gb);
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
                        && (if gb.ppu.vdma_lost_dot == gb.ppu.cycle_counter {
                            gb.ppu.vdma_lost
                        } else {
                            vdma_port_busy(gb)
                        });
                    if hold {
                        gb.ppu.hdma_held[$byte as usize] = val;
                        if lost {
                            gb.ppu.vdma_held_lost = gb.ppu.vdma_held_lost | (1u16 << $byte);
                        }
                    } else if !lost {
                        write_byte(gb, dst_base + $byte, val);
                    }
                } else {
                    if hold {
                        gb.ppu.hdma_held[$byte as usize] = val;
                    } else {
                        write_byte(gb, dst_base + $byte, val);
                    }
                }
                let n = 2isize << (gb.memory.current_speed as isize);
                mem_tick_bus(gb, n, false, false);
                if VDMA_M3_PORT != 0 {
                    if port {
                        mem_tick_ppu(gb, 1, true);
                        gb.ppu.vdma_lost = vdma_port_busy(gb);
                        gb.ppu.vdma_lost_dot = gb.ppu.cycle_counter + 1;
                        mem_tick_ppu(gb, 1, true);
                    } else {
                        mem_tick_ppu(gb, 2, true);
                    }
                } else {
                    mem_tick_ppu(gb, 2, true);
                }
                if VDMA_OAM_BUS_CAPTURE != 0 {
                    if (gb.scheduler.cycles & 3) == 0 {
                        mem_vdma_bus_capture(gb, ((src_base + $byte) & 0xFF) as u8, val);
                    }
                }
            }
        };
    }
    if src_legal {
        if VDMA_BUS_RESIDUE != 0 {
            gb.vdma_residue = 0;
        }
        copy_bytes!(byte, read_byte(gb, src_base + byte));
    } else {
        let mut residue = 0i16;
        if VDMA_BUS_RESIDUE != 0 {
            residue = gb.vdma_residue;
            gb.vdma_residue = 0;
            // PORT: dropped when defined(gb_dma_trace)
        }
        copy_bytes!(byte, if byte == 0 && residue != 0 { (residue - 1) as u8 } else { 0xFFu8 });
    }
    if VDMA_M3_PORT != 0 {
        gb.ppu.vdma_copying = false;
        if charge_overhead {
            gb.ppu.vdma_lost_dot = -1;
        }
    }
    if VDMA_OVERHEAD_FREES_BUS == 0 {
        if !lead && charge_overhead {
            ppu_charge_hdma_overhead(gb);
        }
    }
    if VDMA_OAM_BUS_CAPTURE != 0 {
        gb.memory.vdma_bus_hold = vdma_bus_was;
    }
    if VDMA_OVERHEAD_FREES_BUS != 0 {
        if !lead && charge_overhead {
            ppu_charge_hdma_overhead(gb);
        }
    }
    if hold {
        gb.ppu.hdma_held_dst = dst_base as i32;
        gb.ppu.hdma_hold_from = gb.ppu.cycle_counter;
        gb.ppu.hdma_hold_until = gb.ppu.cycle_counter + HDMA_VISIBLE_DOTS as i32;
        gb.ppu.hdma_bytes_held = true;
    }
    gb.ppu.hdma_src = gb.ppu.hdma_src + 0x10;
    let dst_overflow = gb.ppu.hdma_dst == 0xFFF0u16;
    gb.ppu.hdma_dst = gb.ppu.hdma_dst + 0x10;
    gb.ppu.hdma5 = gb.ppu.hdma5 - 1;
    !dst_overflow
}

pub fn ppu_step_hdma(gb: &mut Gb, in_cpu_cycle: bool, charge_overhead: bool) {
    if gb.ppu.hdma_copying {
        return;
    }
    // PORT: dropped when defined(gb_dma_trace)
    gb.ppu.hdma_copying = true;
    gb.ppu.hdma_block_due = false;
    let may_continue = ppu_copy_hdma_block(gb, in_cpu_cycle, charge_overhead);
    if gb.ppu.hdma5 == 0xFF || !may_continue {
        gb.ppu.hdma_active = false;
    }
    gb.ppu.hdma_copying = false;
}

#[inline]
pub fn ppu_set_irq_mode(gb: &mut Gb, mode: u8) {
    if gb.ppu.irq_mode != mode {
        gb.ppu.irq_mode = mode;
        gb.ppu.irq_chg_dot = gb.ppu.cycle_counter as i16;
        if STAT_DISPATCH_MIN_AGE_DS != 0 {
            gb.ppu.stat_if_m0_rise = mode == 0u8;
            ppu_handle_stat_interrupt(gb);
            gb.ppu.stat_if_m0_rise = false;
        } else {
            ppu_handle_stat_interrupt(gb);
        }
    }
}

pub fn ppu_hdma_wake(gb: &mut Gb, lead_paid: i32) {
    if !gb.ppu.hdma_block_due {
        return;
    }
    let margin = core::cmp::max(
        0i32,
        ((HDMA_WAKE_M0_MARGIN >> (gb.memory.current_speed as isize)) as i32) - lead_paid,
    );
    if gb.ppu.hdma_active
        && (gb.ppu.lcd_status & 3u8) == 0u8
        && (HDMA_WAKE_M0_MARGIN == 0 || gb.ppu.cycle_counter + margin < gb_line_end(&gb.ppu))
    {
        ppu_step_hdma(gb, false, true);
    } else {
        gb.ppu.hdma_block_due = false;
    }
}

#[inline(always)]
pub fn hdma_halt_mdots(gb: &mut Gb) -> i32 {
    (4isize
        >> ((gb.memory.current_speed ^ (if gb.hdma_switch_stall { 1u8 } else { 0u8 })) as isize))
        as i32
}

pub fn ppu_hdma_block_untimed(gb: &mut Gb) {
    let src_base = gb.ppu.hdma_src as isize;
    let dst_base = 0x8000isize | ((gb.ppu.hdma_dst & 0x1FF0u16) as isize);
    let src_legal = src_base < 0x8000 || (src_base >= 0xA000 && src_base < 0xE000);
    for byte in 0..0x10isize {
        let v = if src_legal { read_byte(gb, src_base + byte) } else { 0xFFu8 };
        write_byte(gb, dst_base + byte, v);
    }
    gb.ppu.hdma_src = gb.ppu.hdma_src + 0x10;
    gb.ppu.hdma_dst = gb.ppu.hdma_dst + 0x10;
}

#[inline(never)]
pub fn ppu_hdma_halt_takenuest(gb: &mut Gb) {
    // PORT: dropped when defined(gb_dma_trace)
    gb.ppu.hdma_block_due = false;
    gb.hdma_halt_open = false;
    let pc = gb.cpu.pc as isize;
    gb.hdma_latch = read_byte(gb, pc);
    if gb.hdma_switch_stall && gb.memory.current_speed == 1u8 {
        ppu_hdma_block_untimed(gb);
        gb.ppu.hdma_active = false;
        gb.hdma_latch_run = true;
    } else {
        gb.hdma_halt_taken = true;
    }
}

#[inline(never)]
pub fn ppu_hdma_pay_halt_request(gb: &mut Gb) {
    gb.hdma_halt_taken = false;
    gb.hdma_absorb = true;
    gb.ppu.hdma_block_due = false;
    if gb.ppu.hdma_active {
        ppu_step_hdma(gb, false, false);
        if VDMA_M3_PORT != 0 {
            gb.ppu.vdma_lost_dot = -1;
        }
    }
}

pub fn win_check_push(ppu: &mut GbPpu, dot: i32, wr: bool) {
    let w = if wr { 1u8 } else { 0u8 };
    if ppu.win_check_dot < 0 {
        ppu.win_check_dot = dot;
        ppu.win_check_wr = w;
        return;
    }
    if ppu.win_check_dot2 >= 0 {
        if (ppu.win_check_wr & 1u8) != 0 {
            ppu.wy_cmp = ppu.wy;
        }
        ppu.win_check_dot = ppu.win_check_dot2;
        ppu.win_check_wr = ppu.win_check_wr >> 1;
        ppu.win_check_dot2 = -1;
    }
    if dot >= ppu.win_check_dot {
        ppu.win_check_dot2 = dot;
        ppu.win_check_wr = (ppu.win_check_wr & 1u8) | (w << 1);
    } else {
        ppu.win_check_dot2 = ppu.win_check_dot;
        ppu.win_check_dot = dot;
        ppu.win_check_wr = ((ppu.win_check_wr & 1u8) << 1) | w;
    }
}

#[inline(always)]
pub fn win_check_rebase(ppu: &mut GbPpu, n: i32) {
    if ppu.win_check_dot >= 0 {
        ppu.win_check_dot -= n;
    }
    if ppu.win_check_dot2 >= 0 {
        ppu.win_check_dot2 -= n;
    }
}

#[inline(always)]
pub fn win_check_clear(ppu: &mut GbPpu) {
    ppu.win_check_dot = -1;
    ppu.win_check_dot2 = -1;
    ppu.win_check_wr = 0;
    ppu.wy_cmp = ppu.wy;
}

#[inline]
pub fn win_line_wy(gb: &mut Gb) -> u8 {
    let mut result = gb.ppu.wy_cmp;
    if WIN_LINE_CHECK_DOT_SS != 0 && WIN_CHECK_DEFER_ANY {
        if gb.ppu.win_check_dot >= 0 && gb.memory.current_speed == 0u8 {
            if ((gb.ppu.win_check_wr & 1u8) != 0
                && gb.ppu.win_check_dot <= WIN_LINE_CHECK_DOT_SS as i32)
                || ((gb.ppu.win_check_wr & 2u8) != 0
                    && gb.ppu.win_check_dot2 >= 0
                    && gb.ppu.win_check_dot2 <= WIN_LINE_CHECK_DOT_SS as i32)
            {
                result = gb.ppu.wy;
            }
        }
    }
    result
}

/// Nim `mode_flag=`.
pub fn set_mode_flag(gb: &mut Gb, mode: u8) {
    let prev_mode = mode_flag(&gb.ppu);
    if HDMA_VISIBLE_DOTS != 0 {
        if gb.ppu.hdma_bytes_held {
            ppu_flush_hdma_bytes(gb);
        }
    }
    // PORT: dropped when defined(gb_dma_trace)
    if gb.ppu.first_line && mode_flag(&gb.ppu) == 0 && mode == 2 {
        gb.ppu.first_line = false;
    }
    if mode == 1 {
        gb.ppu.window_trigger = false;
    } else if mode == 2 && WIN_LINE0_CHECK_DOT_CGB != 0 && gb.ppu.ly == 0u8 && gb.cgb_enabled {
        let d = if gb.memory.current_speed != 0u8 {
            WIN_LINE0_CHECK_DOT_CGB_DS as i32
        } else {
            WIN_LINE0_CHECK_DOT_CGB as i32
        };
        win_check_push(&mut gb.ppu, d, false);
    } else if mode == 2 && win_line_wy(gb) == gb.ppu.ly && window_enabled(&gb.ppu) {
        // PORT: dropped when defined(gb_win_trace)
        gb.ppu.window_trigger = true;
        fifo_arm_window(&mut gb.ppu);
    }
    if mode != prev_mode {
        gb.ppu.stat_prev_mode = prev_mode;
        if STAT_MODE3_LAG != 0 || STAT_MODE3_LAG_CGB != 0 {
            gb.ppu.stat_chg_dot = gb.ppu.cycle_counter
                + (if mode == 3 {
                    STAT_MODE3_LAG as i32
                        + (if gb.cgb_enabled { STAT_MODE3_LAG_CGB as i32 } else { 0i32 })
                } else {
                    0i32
                });
        } else {
            gb.ppu.stat_chg_dot = gb.ppu.cycle_counter;
        }
    }
    gb.ppu.lcd_status = (gb.ppu.lcd_status & 0b1111_1100u8) | mode;
    if STAT_IRQ_SPLIT {
        if gb.ppu.irq_mode != mode {
            if LCDON_M0_LAG_DS != 0 {
                if mode == 0u8 && gb.ppu.first_line && gb.memory.current_speed != 0u8 {
                    gb.m0_late_fire = true;
                    gb.scheduler.schedule(LCDON_M0_LAG_DS, etGbLycEdge);
                } else {
                    gb.ppu.irq_mode = mode;
                    gb.ppu.irq_chg_dot = gb.ppu.cycle_counter as i16;
                }
            } else {
                gb.ppu.irq_mode = mode;
                gb.ppu.irq_chg_dot = gb.ppu.cycle_counter as i16;
            }
        }
    }
    ppu_handle_stat_interrupt(gb);
    let hdma_cpu_stopped = gb.cpu.halted || gb.hdma_switch_stall;
    // PORT: declared under `when HDMA_HALT_REQ != 0` in Nim.
    let mut hdma_halt_first = false;
    if HDMA_HALT_REQ != 0 {
        hdma_halt_first = gb.hdma_halt_open;
        gb.hdma_halt_open = false;
    }
    // PORT: declared under `when HDMA_HALT_M0_BLIND != 0` in Nim.
    let mut hdma_seen_was = 0u8;
    if HDMA_HALT_M0_BLIND != 0 {
        hdma_seen_was = gb.ppu.hdma_seen_mode;
        let mut hdma_since_halt = gb.ppu.cycle_counter - gb.ppu.hdma_halt_dot;
        if hdma_since_halt < 0 {
            hdma_since_halt += gb_line_end(&gb.ppu);
        }
        let hdma_blind_lag = (if gb.memory.current_speed != 0u8 {
            HDMA_HALT_BLIND_LAG_DS
        } else {
            HDMA_HALT_BLIND_LAG
        }) as i32;
        if (!hdma_cpu_stopped) || hdma_since_halt <= hdma_blind_lag {
            gb.ppu.hdma_seen_mode = mode;
        }
    }
    if mode == 0 && prev_mode != 0 && gb.ppu.hdma_active && lcd_enabled(&gb.ppu) {
        if HDMA_HALT_REQ != 0 {
            if gb.hdma_absorb || gb.ppu.hdma_copying {
                return;
            }
            if hdma_cpu_stopped
                && hdma_halt_first
                && gb.ppu.cycle_counter >= gb.ppu.hdma_halt_dot
                && gb.ppu.cycle_counter + HDMA_GRANT_FETCH_DOTS as i32
                    <= gb.ppu.hdma_halt_dot + hdma_halt_mdots(gb)
            {
                ppu_hdma_halt_takenuest(gb);
                return;
            }
        }
        if HDMA_SPEEDSWITCH_KILL_W != 0 && HDMA_HALT_REQ == 0 {
            if gb.ppu.hdma_kill_from >= 0 {
                let d = gb.ppu.cycle_counter - gb.ppu.hdma_kill_from;
                // PORT: dropped when defined(gb_dma_trace)
                gb.ppu.hdma_kill_from = -1;
                if d >= 0 && d < HDMA_SPEEDSWITCH_KILL_W as i32 {
                    gb.ppu.hdma_active = false;
                    gb.ppu.hdma_block_due = false;
                    return;
                }
            }
        }
        if HDMA_DISABLE_GRACE_DOTS != 0 {
            gb.ppu.hdma_due_dot = gb.ppu.cycle_counter;
        }
        // PORT: dropped when defined(gb_dma_trace)
        if HDMA_HALT_M0_BLIND != 0 && HDMA_WAKE_BLIND_DOTS > 0 {
            if !hdma_cpu_stopped && hdma_seen_was == 0u8 {
                let mut since_wake = gb.ppu.cycle_counter - gb.hdma_wake_dot;
                if since_wake < 0 {
                    since_wake += gb_line_end(&gb.ppu);
                }
                if since_wake
                    <= (HDMA_WAKE_BLIND_DOTS >> (gb.memory.current_speed as isize)) as i32
                {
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
            gb.ppu.hdma_block_due = true;
            gb.ppu.hdma_due_delay = 0;
            if HDMA_GRANT_FETCH_DOTS >= 0 {
                gb.ppu.hdma_due_deadline = i32::MAX;
            }
            if HDMA_STEAL_LEAD_DOTS >= 0 {
                gb.ppu.hdma_due_deadline = i32::MAX;
            }
        } else {
            if HDMA_GRANT_FETCH_DOTS >= 0 {
                gb.ppu.hdma_block_due = true;
                gb.ppu.hdma_due_delay = 0;
                let mut dl = gb.ppu.cycle_counter + HDMA_GRANT_FETCH_DOTS as i32;
                if HDMA_LCDON_LINE0_LAG != 0 && LCD_ON_STAT_READ_LAG != 0 {
                    if gb.ppu.first_line {
                        dl += LCD_ON_STAT_READ_LAG as i32;
                    }
                }
                let le = gb_line_end(&gb.ppu);
                if dl >= le {
                    dl = le - 1;
                }
                gb.ppu.hdma_due_deadline = dl;
            } else if HDMA_STEAL_LEAD_DOTS >= 0 {
                gb.ppu.hdma_block_due = true;
                gb.ppu.hdma_due_delay = 0;
                gb.ppu.hdma_due_deadline = gb.ppu.cycle_counter
                    + HDMA_STEAL_LEAD_DOTS as i32
                    + (4isize >> gb.memory.current_speed) as i32;
            } else if HDMA_STEAL_DELAY_M != 0 {
                gb.ppu.hdma_block_due = true;
                gb.ppu.hdma_due_delay = (HDMA_STEAL_DELAY_M - 1) as i8;
            } else {
                ppu_step_hdma(gb, true, true);
            }
        }
    }
}

#[inline(never)]
pub fn ly_advance_line(gb: &mut Gb) {
    let lyc_en = ly_advance_open(gb);
    set_mode_flag(gb, 2u8);
    ly_advance_close(gb, lyc_en);
}

#[inline(never)]
pub fn ly_advance_vblank(gb: &mut Gb) {
    if STAT_LYC_LY_LEAD_ANY && LYC_STEPPED_VBLANK_SHUT != 0 {
        if (if gb.memory.current_speed == 0u8 {
            STAT_LYC_LY_LEAD_DOTS
        } else {
            STAT_LYC_LY_LEAD_DS
        }) != 0
        {
            ppu_handle_stat_interrupt(gb);
            return;
        }
    }
    let lyc_en = ly_advance_open(gb);
    ppu_handle_stat_interrupt(gb);
    ly_advance_close(gb, lyc_en);
}

knob!(VBLANK_ENTRY_MODE_AFTER: isize = 1);

#[inline(never)]
pub fn ly_advance_vblank_entry(gb: &mut Gb) {
    if CGB_LINE_END_ACTIVE {
        if gb.cgb_enabled && gb.memory.current_speed == 0u8 {
            ppu_handle_stat_interrupt(gb);
            set_mode_flag(gb, 1u8);
            return;
        }
    }
    let lyc_en = ly_advance_open(gb);
    ppu_handle_stat_interrupt(gb);
    if VBLANK_ENTRY_MODE_AFTER != 0 {
        ly_advance_close(gb, lyc_en);
        set_mode_flag(gb, 1u8);
    } else {
        set_mode_flag(gb, 1u8);
        ly_advance_close(gb, lyc_en);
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

pub fn ppu_run_gdma(gb: &mut Gb) {
    if HDMA_OVERHEAD_LEADS != 0 {
        ppu_charge_hdma_overhead(gb);
    }
    for _ in 0..=(gb.ppu.hdma5 as isize) {
        if !ppu_copy_hdma_block(gb, false, false) {
            break;
        }
    }
    if VDMA_M3_PORT != 0 {
        gb.ppu.vdma_lost_dot = -1;
    }
    if HDMA_OVERHEAD_LEADS == 0 {
        ppu_charge_hdma_overhead(gb);
    }
    if GDMA_SETUP_MCYCLES != 0 {
        mem_tick_components(gb, 4 * GDMA_SETUP_MCYCLES, false, false);
    }
}

knob!(HDMA_START_REQ_LAG: isize = 1);
knob!(HDMA_M2_DMA_HBLANK: isize = 1);

#[inline(always)]
pub fn ppu_hdma_hblank_level(gb: &mut Gb) -> bool {
    mode_flag(&gb.ppu) == 0
        || (HDMA_LCDON_LINE0_M0 != 0 && gb.ppu.first_line && mode_flag(&gb.ppu) == 2)
        || (HDMA_M2_DMA_HBLANK != 0 && mode_flag(&gb.ppu) == 2 && gb.memory.dma_busy)
}

pub fn ppu_start_hdma(gb: &mut Gb, val: u8) {
    // PORT: dropped when defined(gb_dma_trace)
    gb.ppu.hdma5 = val & 0x7F;
    if HDMA_SPEEDSWITCH_KILL_W != 0 {
        gb.ppu.hdma_kill_from = -1;
    }
    if (val & 0x80) != 0 {
        gb.ppu.hdma_active = true;
        let in_m0 = ppu_hdma_hblank_level(gb);
        if HDMA_START_GRANT_FETCH != 0 && HDMA_GRANT_FETCH_DOTS >= 0 {
            if in_m0 && lcd_enabled(&gb.ppu) && !gb.cpu.halted {
                gb.ppu.hdma_block_due = true;
                gb.ppu.hdma_due_delay = 0;
                gb.ppu.hdma_due_deadline = gb.ppu.cycle_counter + HDMA_START_GRANT_FETCH as i32;
                gb.hdma_start_req = true;
                if HDMA_DISABLE_GRACE_DOTS != 0 {
                    gb.ppu.hdma_due_dot = gb.ppu.cycle_counter;
                }
            } else if in_m0 || !lcd_enabled(&gb.ppu) {
                ppu_step_hdma(gb, false, true);
            }
        } else {
            if in_m0 || !lcd_enabled(&gb.ppu) {
                ppu_step_hdma(gb, false, true);
            }
        }
    } else {
        if !gb.ppu.hdma_active {
            if GDMA_GRANT_FETCH != 0 && HDMA_GRANT_FETCH_DOTS >= 0 {
                if gb.cpu.halted {
                    ppu_run_gdma(gb);
                } else {
                    gb.gdma_req = true;
                    gb.ppu.hdma_block_due = true;
                    return;
                }
            } else {
                ppu_run_gdma(gb);
            }
        } else {
            if HDMA_DISABLE_GRACE_DOTS != 0 {
                if gb.ppu.hdma_block_due
                    && gb.ppu.hdma_active
                    && gb.ppu.cycle_counter - gb.ppu.hdma_due_dot >= HDMA_DISABLE_GRACE_DOTS as i32
                {
                    ppu_step_hdma(gb, true, true);
                }
            }
            gb.ppu.hdma_block_due = false;
        }
        gb.ppu.hdma_active = false;
    }
}

// ---- Which half of a CPU write moves, and which does not ----

pub fn ppu_write_machinery(gb: &mut Gb, idx: isize, val: u8) {
    fifo_sync(gb);
    match idx {
        0xFF41 => {
            if M2_PULSE_END_EDGE != 0 {
                stat_m2_pulse_settle(gb);
            }
            gb.ppu.lcd_status = (gb.ppu.lcd_status & 0b1000_0111u8) | (val & 0b0111_1000u8);
            ppu_handle_stat_interrupt(gb);
        }
        0xFF55 => {
            ppu_start_hdma(gb, val);
        }
        0xFF45 => {
            if CGB_LYC_WRITE_DEFER {
                gb.ppu.lyc = val;
                if CGB_LYC_EDGE_DEFER {
                    if CGB_LYC_EDGE_POLL {
                        gb.memory.lyc_edge_owed = true;
                    } else {
                        gb.scheduler.schedule(CGB_LYC_EDGE_SCHED_T, etGbLycEdge);
                    }
                }
            }
        }
        _ => {}
    }
}

pub fn ppu_defer_machinery_write(gb: &mut Gb, idx: isize, val: u8) {
    if gb.memory.deferred_reg != 0 {
        let reg = gb.memory.deferred_reg as isize;
        let v = gb.memory.deferred_val;
        ppu_write_machinery(gb, reg, v);
    }
    gb.memory.deferred_reg = idx as u16;
    gb.memory.deferred_val = val;
    gb.memory.write_deferred = true;
}

#[inline]
pub fn ppu_store_scy(gb: &mut Gb, val: u8) {
    fifo_sync(gb);
    gb.ppu.scy = val;
}

#[inline]
pub fn ppu_store_scx(gb: &mut Gb, val: u8) {
    fifo_sync(gb);
    // PORT: declared under `when SCX_STORE_STALL_DOTS != 0` in Nim.
    let old_scx = gb.ppu.scx;
    gb.ppu.scx = val;
    fifo_arm_scx(&mut gb.ppu);
    if SCX_STORE_STALL_DOTS != 0 {
        fifo_scx_store_stall(&mut gb.ppu, old_scx);
    }
}

#[inline]
pub fn ppu_store_wx(gb: &mut Gb, val: u8) {
    fifo_sync(gb);
    let old = gb.ppu.wx;
    gb.ppu.wx = val;
    fifo_arm_window(&mut gb.ppu);
    if WIN_HEAD_WX_SCAN != 0 {
        if old != val && (gb.ppu.lcd_status & 3u8) == 3u8 {
            fifo_wx_store_head(&mut gb.ppu, old);
        }
    }
}

#[inline(always)]
pub fn win_check_defer(gb: &mut Gb) -> i32 {
    if WIN_CHECK_DEFER_CGB_DS >= 0 && gb.memory.current_speed != 0u8 {
        WIN_CHECK_DEFER_CGB_DS as i32
    } else {
        (if gb.cgb_enabled { WIN_CHECK_DEFER_CGB as i32 } else { WIN_CHECK_DEFER_DMG as i32 })
            >> gb.memory.current_speed
    }
}

pub fn win_check_now(gb: &mut Gb) {
    let wr = (gb.ppu.win_check_wr & 1u8) != 0;
    gb.ppu.win_check_dot = gb.ppu.win_check_dot2;
    gb.ppu.win_check_dot2 = -1;
    gb.ppu.win_check_wr = gb.ppu.win_check_wr >> 1;
    if wr {
        gb.ppu.wy_cmp = gb.ppu.wy;
    }
    if WIN_CHECK_CUT_DOTS != 0 || WIN_CHECK_CUT_DOTS_DS != 0 {
        if (gb.ppu.lcd_status & 3u8) == 0u8
            && gb.ppu.cycle_counter
                >= gb_line_end(&gb.ppu)
                    - (if gb.memory.current_speed != 0u8 {
                        WIN_CHECK_CUT_DOTS_DS as i32
                    } else {
                        WIN_CHECK_CUT_DOTS as i32
                    })
        {
            return;
        }
    }
    if lcd_enabled(&gb.ppu)
        && window_enabled(&gb.ppu)
        && (gb.ppu.lcd_status & 3u8) != 1u8
        && gb.ppu.ly == gb.ppu.wy_cmp
    {
        // PORT: dropped when defined(gb_win_trace)
        // PORT: declared under `when WIN_HEAD_LATE_DOT != 0` in Nim.
        let was = gb.ppu.window_trigger;
        gb.ppu.window_trigger = true;
        fifo_arm_window(&mut gb.ppu);
        if WIN_HEAD_LATE_DOT != 0 {
            if !was
                && (gb.ppu.lcd_status & 3u8) == 3u8
                && gb.ppu.cycle_counter <= WIN_HEAD_LATE_DOT as i32 + (gb.ppu.scx & 7) as i32
            {
                fifo_head_window_late(&mut gb.ppu);
            }
        }
    }
}

#[inline(never)]
pub fn win_check_due(gb: &mut Gb) {
    while gb.ppu.win_check_dot == gb.ppu.cycle_counter {
        win_check_now(gb);
    }
}

#[inline]
pub fn win_check_schedule(gb: &mut Gb, dots: i32, wr: bool) {
    let dot = gb.ppu.cycle_counter + dots;
    win_check_push(&mut gb.ppu, dot, wr);
}

#[inline]
pub fn ppu_store_wy(gb: &mut Gb, val: u8) {
    fifo_sync(gb);
    gb.ppu.wy = val;
}

#[inline]
pub fn ppu_latch_wy(gb: &mut Gb, val: u8) {
    fifo_sync(gb);
    if WIN_CHECK_DEFER_ANY {
        if win_check_defer(gb) != 0 {
            return;
        }
    }
    gb.ppu.wy_cmp = val;
    if gb.ppu.ly == val
        && (gb.ppu.lcd_status & 3u8) != 1u8
        && lcd_enabled(&gb.ppu)
        && window_enabled(&gb.ppu)
    {
        gb.ppu.window_trigger = true;
        fifo_arm_window(&mut gb.ppu);
    }
}

#[inline]
pub fn ppu_store_lcdc(gb: &mut Gb, val: u8) {
    fifo_sync(gb);
    let moved = gb.ppu.lcd_control ^ val;
    let flip2 = (moved & 0x04u8) != 0;
    if WIN_CHECK_DEFER_ANY {
        if (moved & 0xA0u8) != 0 && (val & 0xA0u8) == 0xA0u8 && win_check_defer(gb) != 0 {
            let dots = win_check_defer(gb);
            win_check_schedule(gb, dots, false);
        }
    }
    // PORT: dropped when defined(gb_lcdc2_trace)
    gb.ppu.lcd_control = val;
    if (moved & 0xA0u8) != 0 && (val & 0xA0u8) == 0xA0u8 {
        let mut imm = true;
        if WIN_CHECK_DEFER_ANY {
            imm = win_check_defer(gb) == 0;
        }
        if imm && gb.ppu.ly == gb.ppu.wy_cmp && (gb.ppu.lcd_status & 3u8) != 1u8 {
            // PORT: dropped when defined(gb_win_trace)
            gb.ppu.window_trigger = true;
        }
    }
    if CGB_WE_DISABLE_LATE != 0 {
        if (moved & 0x20u8) != 0 && (val & 0x20u8) == 0u8 {
            gb.we_off_dot = gb.ppu.cycle_counter + CGB_WE_DISABLE_LATE as i32;
        }
    }
    if CGB_WE_ENABLE_FETCH_LATE != 0 {
        if (moved & val & 0x20u8) != 0 && gb.ppu.cgb {
            gb.we_on_dot = gb.ppu.cycle_counter + CGB_WE_ENABLE_FETCH_LATE as i32;
        }
    }
    fifo_arm_window(&mut gb.ppu);
    if WIN_REVOKE_DS_PUSH != 0 {
        if (moved & 0x20u8) != 0 && (val & 0x20u8) == 0u8 && gb.wd_ds_push {
            win_revoke_ds_push(gb);
        }
    }
    if CGB_WE_ENABLE_LATE != 0 {
        if (moved & val & 0x20u8) != 0
            && gb.ppu.cgb
            && gb.memory.current_speed == 0u8
            && (gb.ppu.lcd_status & 3u8) == 3u8
            && !gb.ppu.fetching_window
            && gb.ppu.lx == gb.ppu.win_lx
            && gb.ppu.fifo.size > 0
        {
            gb.ppu.win_lx = WIN_LX_OFF_V;
        }
    }
    if CGB_TDSEL_ANY {
        if (moved & 0x10u8) != 0 && gb.ppu.cgb {
            gb.ppu.tdsel_dot = gb.ppu.cycle_counter
                + core::cmp::max(0isize, CGB_TDSEL_LATENCY - gb.memory.current_speed as isize)
                    as i32;
        }
    }
    if CGB_MAP_ANY {
        if (moved & 0x48u8) != 0 && gb.ppu.cgb {
            gb.ppu.map_old = (val ^ moved) & 0x48u8;
            gb.ppu.map_dot = gb.ppu.cycle_counter
                + core::cmp::max(0isize, CGB_MAP_LATENCY - gb.memory.current_speed as isize)
                    as i32;
        }
    }
    if flip2 {
        gb.ppu.lcdc2_flip[1] = gb.ppu.lcdc2_flip[0];
        gb.ppu.lcdc2_flip[0] = gb.ppu.cycle_counter;
        if gb.ppu.obj_fix_from <= gb.ppu.cycle_counter {
            fifo_obj_size_write(gb);
        }
    }
}

pub fn ppu_apply_pipeline_write(gb: &mut Gb, idx: isize, val: u8) {
    match idx {
        0xFF40 => ppu_store_lcdc(gb, val),
        0xFF42 => ppu_store_scy(gb, val),
        0xFF43 => ppu_store_scx(gb, val),
        0xFF4A => {
            ppu_store_wy(gb, val);
            ppu_latch_wy(gb, val);
        }
        0xFF4B => ppu_store_wx(gb, val),
        _ => {}
    }
}

pub fn ppu_park_pipeline_write(gb: &mut Gb, idx: isize, val: u8) {
    if gb.memory.pipe_reg != 0 {
        let reg = gb.memory.pipe_reg as isize;
        let v = gb.memory.pipe_val;
        ppu_apply_pipeline_write(gb, reg, v);
    }
    gb.memory.pipe_reg = idx as u16;
    gb.memory.pipe_val = val;
    gb.memory.write_deferred = true;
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
        (
            tile_ptr + ((7 - sprite_row) as u16) * 2,
            tile_ptr + ((7 - sprite_row) as u16) * 2 + 1,
        )
    } else {
        (tile_ptr + (sprite_row as u16) * 2, tile_ptr + (sprite_row as u16) * 2 + 1)
    }
}

// PPU register read/write

pub fn ppu_read(gb: &mut Gb, idx: isize) -> u8 {
    match idx {
        0x8000..=0x9FFF => {
            let bank = gb.ppu.vram_bank as usize;
            gb.ppu.vram[bank][(idx - 0x8000) as usize]
        }
        0xFE00..=0xFE9F => {
            let open = cpu_oam_open(
                &gb.ppu,
                false,
                0i32,
                gb.quirks.oam_read_open_late,
                gb.memory.current_speed != 0,
                true,
            );
            // PORT: dropped when defined(gb_oamr_trace)
            if open { gb.ppu.sprite_table[(idx - 0xFE00) as usize] } else { 0xFFu8 }
        }
        0xFF40 => gb.ppu.lcd_control,
        0xFF41 => {
            let mut rm = stat_read_mode(gb);
            if STAT_M2_DMA_READS_0 != 0 {
                if rm == 2u8 && gb.memory.dma_busy {
                    rm = 0u8;
                }
            }
            // PORT: dropped when defined(gb_stat_read_trace)
            let mut live = (gb.ppu.lcd_status & 0b1111_1100u8) | rm;
            if (gb.ppu.read_mode & LY_JUST_CHANGED) != 0 {
                live = live & !0b0000_0100u8;
                if (gb.quirks.lyc_compare_hold
                    || (LYC_JUST_CHANGED_HOLD_DS != 0
                        && gb.memory.current_speed != 0u8
                        && gb.ppu.cycle_counter < LYC_JUST_CHANGED_HOLD_DS as i32))
                    && gb.ppu.lyc == (if gb.ppu.ly == 0u8 { 153u8 } else { gb.ppu.ly - 1u8 })
                {
                    live = live | 0b0000_0100u8;
                }
            }
            if (gb.ppu.first_line && rm == 2)
                || (rm == 1
                    && (gb.ppu.lcd_status & 3u8) == 2
                    && !(gb.quirks.m1_end_no_mode0 || gb.memory.current_speed == 1u8))
            {
                live & 0b1111_1100u8
            } else {
                live
            }
        }
        0xFF42 => gb.ppu.scy,
        0xFF43 => gb.ppu.scx,
        0xFF44 => {
            // PORT: dropped when defined(gb_ly153_probe), defined(gb_lyread_probe)
            if LY153_READ_SPLIT {
                if gb.ppu.ly == 153u8
                    && gb.ppu.cycle_counter
                        >= (if gb.cgb_enabled
                            && (gb.quirks.ly_read_edge_late || gb.memory.current_speed == 1u8)
                        {
                            LY153_READ_SNAP_CGB as i32
                        } else {
                            LY153_READ_SNAP as i32
                        })
                {
                    0u8
                } else if ly_edge_rippling(gb) {
                    gb.ppu.ly & (gb.ppu.ly + 1u8)
                } else {
                    gb.ppu.ly
                }
            } else if ly_edge_rippling(gb) {
                gb.ppu.ly & (gb.ppu.ly + 1u8)
            } else {
                gb.ppu.ly
            }
        }
        0xFF45 => gb.ppu.lyc,
        0xFF46 => 0xFFu8,
        0xFF47 => ppu_palette_from_array(gb.ppu.bgp),
        0xFF48 => ppu_palette_from_array(gb.ppu.obp0),
        0xFF49 => ppu_palette_from_array(gb.ppu.obp1),
        0xFF4A => gb.ppu.wy,
        0xFF4B => gb.ppu.wx,
        0xFF4F => {
            if gb.cgb_enabled { 0xFEu8 | gb.ppu.vram_bank } else { 0xFFu8 }
        }
        0xFF51..=0xFF54 => 0xFFu8,
        0xFF55 => {
            if gb.cgb_native {
                (gb.ppu.hdma5 & 0x7F) | (if gb.ppu.hdma_active { 0x00u8 } else { 0x80u8 })
            } else {
                0xFFu8
            }
        }
        0xFF68 => {
            if gb.cgb_enabled {
                0x40u8 | (if gb.ppu.auto_increment { 0x80u8 } else { 0u8 }) | gb.ppu.palette_index
            } else {
                0xFFu8
            }
        }
        0xFF69 => {
            if gb.cgb_native && cpu_cram_open(gb, false) {
                gb.ppu.pram[gb.ppu.palette_index as usize]
            } else {
                0xFFu8
            }
        }
        0xFF6A => {
            if gb.cgb_enabled {
                0x40u8
                    | (if gb.ppu.obj_auto_increment { 0x80u8 } else { 0u8 })
                    | gb.ppu.obj_palette_index
            } else {
                0xFFu8
            }
        }
        0xFF6B => {
            if gb.cgb_native && cpu_cram_open(gb, false) {
                gb.ppu.obj_pram[gb.ppu.obj_palette_index as usize]
            } else {
                0xFFu8
            }
        }
        _ => 0xFFu8,
    }
}

pub fn ppu_write(gb: &mut Gb, idx: isize, val: u8) {
    fifo_sync(gb);
    match idx {
        0x8000..=0x9FFF => {
            let bank = gb.ppu.vram_bank as usize;
            gb.ppu.vram[bank][(idx - 0x8000) as usize] = val;
        }
        0xFE00..=0xFE9F => {
            gb.ppu.sprite_table[(idx - 0xFE00) as usize] = val;
        }
        0xFF40 => {
            if (val & 0x80) != 0 && !lcd_enabled(&gb.ppu) {
                if LCD_ON_FRAME_DOTS != 0 && gb.ppu.dots_since_frame > LCD_ON_FRAME_DOTS as i32 {
                    #[cfg(feature = "gb_dot_counter")]
                    gb_frame_lcd_on.set(gb_frame_lcd_on.get() + 1);
                    if gb.sgb.is_some() {
                        gb.ppu.frame = true;
                        gb.ppu.dots_since_frame = 0;
                    } else {
                        ppu_blank_frame(gb);
                    }
                }
                gb.ppu.ly = 0;
                gb.ppu.cycle_counter = (LCD_ON_HEAD_START as isize
                    - (4isize >> gb.memory.current_speed))
                    as i32;
                if STAT_IRQ_SPLIT {
                    gb.ppu.irq_ly = 0;
                }
                gb.ppu.stat_chg_dot = STAT_NO_HOLD;
                set_mode_flag(gb, 2u8);
                gb.ppu.first_line = true;
                if gb.sgb.is_none() {
                    gb.ppu.lcd_on_first_frame = true;
                }
                if LCD_ON_TRIM_ANY {
                    gb.ppu.lcdon_lines = 2;
                }
            }
            // PORT: dropped when defined(gb_m3_trace), defined(gb_win_trace)
            // PORT: declared under `when HDMA_LCD_OFF_BLOCK != 0` in Nim.
            let mut hdma_lcd_off_block = false;
            if HDMA_LCD_OFF_BLOCK != 0 {
                hdma_lcd_off_block = lcd_enabled(&gb.ppu)
                    && (val & 0x80u8) == 0u8
                    && gb.ppu.hdma_active
                    && (HDMA_LCD_OFF_EDGE == 0
                        || gb.ppu.hdma_block_due
                        || !ppu_hdma_hblank_level(gb));
            }
            if CGB_LCDC_LATENCY_ANY {
                if gb.cgb_enabled && ((gb.ppu.lcd_control ^ val) & 0x80u8) == 0 {
                    ppu_park_pipeline_write(gb, idx, val);
                } else {
                    ppu_store_lcdc(gb, val);
                }
            } else {
                ppu_store_lcdc(gb, val);
            }
            if HDMA_LCD_OFF_BLOCK != 0 {
                if hdma_lcd_off_block {
                    gb.hdma_start_req = false;
                    ppu_step_hdma(gb, false, true);
                }
            }
            let latency = gb_lcdc_mixer_latency(gb);
            mixer_write_repaint(gb, MIXER_PRIORITY_BACK as i32, latency, 0i32);
            if OBJ_ABORT != 0 {
                if (val & 0x02u8) == 0 && (CGB_OBJ_ABORT != 0 || !gb.cgb_enabled) {
                    if gb.ppu.fetching_sprite && gb.ppu.obj_penalty > 0 {
                        fifo_obj_abort(gb);
                    } else {
                        if OBJ_ABORT_LATE {
                            let last = gb.ppu.obj_abort_last;
                            if gb.ppu.cycle_counter > last
                                && gb.ppu.cycle_counter <= last + OBJ_ABORT_LEAD as i32
                            {
                                fifo_obj_abort_late(gb);
                            }
                        }
                    }
                }
            }
            gb.ppu.stat_write_pending = true;
            gb.memory.write_deferred = true;
        }
        0xFF41 => {
            // PORT: dropped when defined(gb_stat_read_trace)
            if M2_PULSE_END_EDGE != 0 {
                stat_m2_pulse_settle(gb);
            }
            if !gb.cgb_enabled {
                ppu_stat_write_glitch(gb);
            }
            if STAT_WRITE_LCD_OFF != 0 {
                if !lcd_enabled(&gb.ppu) {
                    ppu_stat_write_lcd_off(gb, val);
                }
            }
            if STAT_ENABLE_EARLY {
                gb.ppu.stat_wr_dot = gb.ppu.cycle_counter as i16;
            }
            ppu_defer_machinery_write(gb, idx, val);
            let en = stat_write_drop_enables(&gb.ppu, val);
            let lyc = gb.ppu.lyc;
            let lat = (if gb.cgb_enabled { CGB_STAT_ENABLE_LATENCY } else { STAT_ENABLE_LATENCY })
                as i32;
            stat_drop_arm(gb, en, lyc, lat);
        }
        0xFF42 => {
            // PORT: dropped when defined(gb_m3_trace)
            if CGB_SCY_LATENCY != 0 {
                if gb.cgb_enabled {
                    ppu_park_pipeline_write(gb, idx, val);
                } else {
                    ppu_store_scy(gb, val);
                }
            } else {
                ppu_store_scy(gb, val);
            }
        }
        0xFF43 => {
            // PORT: dropped when defined(gb_m3_trace)
            if CGB_SCX_LATENCY != 0 {
                if gb.cgb_enabled {
                    ppu_park_pipeline_write(gb, idx, val);
                } else {
                    ppu_store_scx(gb, val);
                }
            } else {
                ppu_store_scx(gb, val);
            }
        }
        0xFF44 => {}
        0xFF45 => {
            // PORT: dropped when defined(gb_stat_read_trace)
            if M2_PULSE_END_EDGE != 0 {
                stat_m2_pulse_settle(gb);
            }
            let old_lyc = gb.ppu.lyc;
            let mut edge_here = true;
            let latched = CGB_LYC_CMP_LATCH && gb.cgb_enabled;
            if CGB_LYC_CMP_LATCH {
                if latched {
                    lyc_sample_write(gb, val);
                }
            }
            let mut parked = false;
            if CGB_LYC_WRITE_DEFER {
                if gb.cgb_enabled && (CGB_LYC_WRITE_DEFER_DS || gb.memory.current_speed == 0) {
                    ppu_defer_machinery_write(gb, idx, val);
                    parked = true;
                    if CGB_LYC_EDGE_DEFER {
                        edge_here = false;
                    }
                } else {
                    gb.ppu.lyc = val;
                }
            } else {
                gb.ppu.lyc = val;
            }
            if CGB_LYC_CMP_LATCH {
                if !gb.cgb_enabled {
                    gb.lyc_sampled = val;
                }
            }
            if latched && !parked {
                ppu_handle_stat_interrupt(gb);
            } else if edge_here {
                gb.ppu.stat_write_pending = true;
                if LYC_PARK_OPEN_DMG != 0 {
                    gb.lyc_park_open = !gb.cgb_enabled && old_lyc != gb.ppu.ly;
                }
            }
            gb.memory.write_deferred = true;
            if !latched
                && (LYC_DROP_BOUNDARY_SKIP == 0
                    || gb.ppu.cycle_counter + (4i32 >> gb.memory.current_speed)
                        < gb_line_end(&gb.ppu))
            {
                let en = gb.ppu.lcd_status;
                stat_drop_arm(gb, en, val, LYC_DROP_LATENCY_DMG as i32);
            }
        }
        0xFF46 => {}
        0xFF47 | 0xFF48 | 0xFF49 => {
            // PORT: dropped when defined(gb_px_trace)
            let mut or_pixel = false;
            if MIXER_PALETTE_OR != 0 {
                or_pixel = MIXER_DOT_LAG != 0 && !gb.cgb_enabled && MIXER_PALETTE_BACK > 0;
                if or_pixel {
                    // PORT: Nim's `addr ppu.bgp` etc. is a `&mut` here.
                    let cur: &mut [u8; 4] = match idx {
                        0xFF47 => &mut gb.ppu.bgp,
                        0xFF48 => &mut gb.ppu.obp0,
                        _ => &mut gb.ppu.obp1,
                    };
                    let v = ppu_palette_from_array(*cur) | val;
                    ppu_update_palette(cur, v);
                    or_pixel = fifo_recompose_at(gb, MIXER_PALETTE_BACK as i32);
                }
            }
            match idx {
                0xFF47 => ppu_update_palette(&mut gb.ppu.bgp, val),
                0xFF48 => ppu_update_palette(&mut gb.ppu.obp0, val),
                _ => ppu_update_palette(&mut gb.ppu.obp1, val),
            }
            let latency = gb_mixer_latency(gb);
            mixer_write_repaint(
                gb,
                MIXER_PALETTE_BACK as i32,
                latency,
                if or_pixel { 1i32 } else { 0i32 },
            );
            #[cfg(feature = "test_harness")]
            {
                if or_pixel {
                    fifo_race_close(gb);
                }
            }
        }
        0xFF4A => {
            // PORT: dropped when defined(gb_win_trace)
            if WIN_CHECK_DEFER_ANY {
                if win_check_defer(gb) != 0 {
                    let dots = win_check_defer(gb);
                    win_check_schedule(gb, dots, true);
                }
            }
            if CGB_WY_LATENCY_ANY {
                if gb.cgb_enabled {
                    ppu_park_pipeline_write(gb, idx, val);
                } else {
                    ppu_store_wy(gb, val);
                    ppu_latch_wy(gb, val);
                }
            } else {
                ppu_store_wy(gb, val);
                ppu_latch_wy(gb, val);
            }
        }
        0xFF4B => {
            // PORT: dropped when defined(gb_win_trace)
            if CGB_WX_LATENCY != 0 {
                if gb.cgb_enabled
                    && (gb.quirks.wx_write_late
                        || (CGB_WX_LATE_SS != 0 && gb.memory.current_speed == 0u8))
                {
                    ppu_park_pipeline_write(gb, idx, val);
                } else {
                    ppu_store_wx(gb, val);
                }
            } else {
                ppu_store_wx(gb, val);
            }
        }
        0xFF4F => {
            if gb.cgb_ext_io {
                gb.ppu.vram_bank = val & 0x1;
            }
        }
        0xFF51 => {
            if gb.cgb_native {
                gb.ppu.hdma_src = ((val as u16) << 8) | (gb.ppu.hdma_src & 0x00F0u16);
            }
        }
        0xFF52 => {
            if gb.cgb_native {
                gb.ppu.hdma_src = (gb.ppu.hdma_src & 0xFF00u16) | ((val & 0xF0) as u16);
            }
        }
        0xFF53 => {
            if gb.cgb_native {
                gb.ppu.hdma_dst = ((val as u16) << 8) | (gb.ppu.hdma_dst & 0x00F0u16);
            }
        }
        0xFF54 => {
            if gb.cgb_native {
                gb.ppu.hdma_dst = (gb.ppu.hdma_dst & 0xFF00u16) | ((val & 0xF0) as u16);
            }
        }
        0xFF55 => {
            if gb.cgb_native {
                ppu_defer_machinery_write(gb, idx, val);
            }
        }
        0xFF68 => {
            if gb.cgb_enabled {
                gb.ppu.palette_index = val & 0x3F;
                gb.ppu.auto_increment = (val & 0x80) != 0;
            }
        }
        0xFF69 => {
            if gb.cgb_native {
                if cpu_cram_open(gb, true) {
                    let i = gb.ppu.palette_index as usize;
                    gb.ppu.pram[i] = val;
                }
                if gb.ppu.auto_increment {
                    gb.ppu.palette_index = (gb.ppu.palette_index + 1) & 0x3F;
                }
            }
        }
        0xFF6A => {
            if gb.cgb_enabled {
                gb.ppu.obj_palette_index = val & 0x3F;
                gb.ppu.obj_auto_increment = (val & 0x80) != 0;
            }
        }
        0xFF6B => {
            if gb.cgb_native {
                if cpu_cram_open(gb, true) {
                    let i = gb.ppu.obj_palette_index as usize;
                    gb.ppu.obj_pram[i] = val;
                }
                if gb.ppu.obj_auto_increment {
                    gb.ppu.obj_palette_index = (gb.ppu.obj_palette_index + 1) & 0x3F;
                }
            }
        }
        _ => {}
    }
}
