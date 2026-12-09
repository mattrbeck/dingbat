//! Port of `src/dingbat/gb/savestate.nim`: GB/GBC save-state serialization.
//! The payload must stay byte-identical to the Nim core's.

use super::*;

pub const GB_SEC_CPU: u8 = 0xB1u8;
pub const GB_SEC_IRQ: u8 = 0xB2u8;
pub const GB_SEC_TIMER: u8 = 0xB3u8;
pub const GB_SEC_JOY: u8 = 0xB4u8;
pub const GB_SEC_MEM: u8 = 0xB5u8;
pub const GB_SEC_SCHED: u8 = 0xB6u8;
pub const GB_SEC_PPU: u8 = 0xB7u8;
pub const GB_SEC_APU: u8 = 0xB8u8;
pub const GB_SEC_MBC: u8 = 0xB9u8;
pub const GB_SEC_SER: u8 = 0xBAu8;
pub const GB_SEC_SGB: u8 = 0xBBu8;
pub const GB_SEC_MACH: u8 = 0xBCu8; // rev 6: fields of the GB object itself
pub const GB_SEC_END: u8 = 0xBFu8;

/// Nim `newException(StateError, msg)`: unlike `state_error`, it leaves
/// `last_state_reject_kind` alone.
// PORT: the error value needs a kind; srkNone, as serialize.rs does for the
// errors Nim raises without `state_error`.
fn new_state_error(msg: &str) -> StateError {
    StateError { msg: msg.to_string(), kind: srkNone }
}

// ---- CPU ----

pub fn save_cpu_state(cpu: &GbCpu, w: &mut Writer) {
    w.write_tag(GB_SEC_CPU);
    w.write_u16(cpu.af);
    w.write_u16(cpu.bc);
    w.write_u16(cpu.de);
    w.write_u16(cpu.hl);
    w.write_u16(cpu.pc);
    w.write_u16(cpu.sp);
    w.write_bool(cpu.ime);
    w.write_bool(cpu.halted);
    w.write_bool(cpu.halt_bug);
    w.write_bool(cpu.locked);
    // rev 6: STOP mode.
    w.write_bool(cpu.stopped);
}

pub fn load_cpu_state(cpu: &mut GbCpu, r: &mut Reader, rev: u32) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_CPU)?;
    cpu.af = r.read_u16()?;
    cpu.bc = r.read_u16()?;
    cpu.de = r.read_u16()?;
    cpu.hl = r.read_u16()?;
    cpu.pc = r.read_u16()?;
    cpu.sp = r.read_u16()?;
    cpu.ime = r.read_bool()?;
    cpu.halted = r.read_bool()?;
    cpu.halt_bug = r.read_bool()?;
    cpu.locked = if rev >= 4 { r.read_bool()? } else { false };
    cpu.stopped = if rev >= 6 { r.read_bool()? } else { false };
    if cpu.stopped && !(cpu.halted && cpu.locked) {
        return Err(state_error(
            "save state has the CPU in STOP mode without the halt that goes with it",
        ));
    }
    cpu.cached_hl = -1; // per-instruction scratch
    cpu.ime_set_cycle = 0; // ditto
    Ok(())
}

// ---- Interrupts / Timer / Joypad ----

pub fn save_irq_state(irq: &GbInterrupts, w: &mut Writer) {
    w.write_tag(GB_SEC_IRQ);
    w.write_u8(irq_packed(irq));
    w.write_u8(irq_read(irq, 0xFFFF));
}

pub fn load_irq_state(irq: &mut GbInterrupts, r: &mut Reader) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_IRQ)?;
    irq_write(irq, 0xFF0F, r.read_u8()?);
    irq_write(irq, 0xFFFF, r.read_u8()?);
    if IF_READ_SAMPLE_T < 4 {
        irq.if_prev = irq_packed(irq);
    }
    Ok(())
}

pub fn save_timer_state(t: &GbTimer, w: &mut Writer) {
    w.write_tag(GB_SEC_TIMER);
    w.write_u16(t.tdiv);
    w.write_u8(t.tima);
    w.write_u8(t.tma);
    w.write_bool(t.enabled);
    w.write_u8(t.clock_select);
    w.write_i32(t.bit_for_tima as i32);
    w.write_bool(t.previous_bit);
    w.write_i32(t.countdown as i32);
    // rev 10
    w.write_i32(t.hold_t as i32);
}

pub fn load_timer_state(t: &mut GbTimer, r: &mut Reader, rev: u32) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_TIMER)?;
    t.tdiv = r.read_u16()?;
    t.tima = r.read_u8()?;
    t.tma = r.read_u8()?;
    t.enabled = r.read_bool()?;
    t.clock_select = r.read_u8()?;
    t.bit_for_tima = r.read_i32()? as isize;
    t.previous_bit = r.read_bool()?;
    t.countdown = r.read_i32()? as isize;
    t.hold_t = if rev >= 10 { r.read_i32()? as isize } else { 0 };
    check_range(t.hold_t, -1, 64, "timer.hold_t")?;
    Ok(())
}

pub fn save_serial_state(s: &GbSerial, w: &mut Writer) {
    // The driver (link cable binding) is not serialized; see set_serial_driver
    w.write_tag(GB_SEC_SER);
    w.write_u8(s.sb);
    w.write_u8(s.sc);
    w.write_u8(s.out_latch);
    w.write_u8(s.bits_remaining as u8);
    w.write_u8((s.clock_history & 1u8) | (if s.master_clock { 2u8 } else { 0u8 }));
    w.write_bool(s.shifting);
}

pub fn load_serial_state(s: &mut GbSerial, r: &mut Reader, rev: u32) -> Result<(), StateError> {
    if rev < 2 {
        // rev 1 has no serial section.
        s.sb = 0;
        s.sc = 0;
        s.out_latch = 0;
        s.bits_remaining = 0;
        s.clock_history = 0;
        s.master_clock = false;
        s.shifting = false;
        return Ok(());
    }
    r.expect_tag(GB_SEC_SER)?;
    s.sb = r.read_u8()?;
    s.sc = r.read_u8()?;
    s.out_latch = r.read_u8()?;
    s.bits_remaining = r.read_u8()? as isize;
    let clk = r.read_u8()?;
    s.clock_history = clk & 1u8;
    s.master_clock = (clk & 2u8) != 0;
    s.shifting = r.read_bool()?;
    Ok(())
}

pub fn save_joypad_state(j: &GbJoypad, w: &mut Writer) {
    // Only the select lines; pressed keys are live host input.
    w.write_tag(GB_SEC_JOY);
    w.write_bool(j.button_keys);
    w.write_bool(j.direction_keys);
}

pub fn load_joypad_state(j: &mut GbJoypad, r: &mut Reader) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_JOY)?;
    j.button_keys = r.read_bool()?;
    j.direction_keys = r.read_bool()?;
    joypad_sync(j);
    Ok(())
}

// ---- The machine object (rev 6) ----

pub fn save_machine_state(gb: &mut Gb, w: &mut Writer) {
    w.write_tag(GB_SEC_MACH);
    w.write_u8(gb.revision as u8);
    w.write_i16(if gb.hdma_halt_taken { gb.hdma_latch as i16 + 1 } else { 0i16 });
    w.write_i16(gb.ppu.hdma_seen_mode as i16 + 1);
    w.write_u64(0);
    w.write_i32(gb.ppu.hdma_halt_dot);
}

pub fn load_machine_state(gb: &mut Gb, r: &mut Reader, rev: u32) -> Result<(), StateError> {
    if rev < 6 {
        return Ok(());
    }
    r.expect_tag(GB_SEC_MACH)?;
    let revb = r.read_u8()? as isize;
    check_range(revb, 0, GbRevision::COUNT as isize - 1, "gb.revision")?;
    let loaded = GbRevision::from_ord(revb).unwrap();
    if loaded != gb.revision {
        gb_set_revision(gb, loaded);
    }
    let req = r.read_i16()?;
    gb.hdma_halt_taken = req >= 1 && req <= 0x100;
    gb.hdma_latch = if gb.hdma_halt_taken { (req - 1) as u8 } else { 0u8 };
    let seen = r.read_i16()?;
    let _ = r.read_u64()?;
    let halt_dot = r.read_i32()?;
    gb.ppu.hdma_seen_mode = if seen >= 1 && seen <= 4 { (seen - 1) as u8 } else { 0xFFu8 };
    gb.ppu.hdma_halt_dot = if halt_dot >= 0 && halt_dot < 1024 { halt_dot } else { 0i32 };
    Ok(())
}

// ---- Memory ----

pub fn save_mem_state(mem: &GbMemory, w: &mut Writer) {
    w.write_tag(GB_SEC_MEM);
    for i in 0..8 {
        w.write_bytes(&mem.wram[i]);
    }
    w.write_u8(mem.wram_bank);
    w.write_bytes(&mem.hram);
    w.write_seq_u8(&mem.bootrom);
    w.write_u8(mem.ff72);
    w.write_u8(mem.ff73);
    w.write_u8(mem.ff74);
    w.write_u8(mem.ff75);
    w.write_u8(mem.dma);
    w.write_u16(mem.current_dma_source);
    w.write_i32(mem.internal_dma_timer as i32);
    w.write_i32(mem.dma_position as i32);
    w.write_bool(mem.requested_oam_dma);
    w.write_u8(mem.next_dma_counter);
    w.write_bool(mem.requested_speed_switch);
    w.write_u8(mem.current_speed);
    // rev 6
    w.write_bytes(&mem.unusable);
    w.write_u8(mem.rp);
    w.write_u8(0xF8u8 | mem.svbk);
    // rev 9
    w.write_u8(mem.opri);
    // rev 10
    w.write_bool(mem.ppu_mdot_shift == PPU_SIT_OUT as isize);
}

pub fn load_mem_state(mem: &mut GbMemory, r: &mut Reader, rev: u32) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_MEM)?;
    for i in 0..8 {
        r.read_bytes(&mut mem.wram[i])?;
    }
    mem.wram_bank = r.read_u8()? & 0x7u8;
    if mem.wram_bank == 0 {
        mem.wram_bank = 1;
    }
    mem.svbk = mem.wram_bank;
    r.read_bytes(&mut mem.hram)?;
    mem.bootrom = r.read_seq_u8()?;
    mem.ff72 = r.read_u8()?;
    mem.ff73 = r.read_u8()?;
    mem.ff74 = r.read_u8()?;
    mem.ff75 = r.read_u8()?;
    mem.dma = r.read_u8()?;
    mem.current_dma_source = r.read_u16()?;
    mem.internal_dma_timer = r.read_i32()? as isize;
    mem.dma_position = r.read_i32()? as isize;
    check_range(mem.dma_position, 0, 0xA1, "mem.dma_position")?;
    mem.requested_oam_dma = r.read_bool()?;
    mem.next_dma_counter = r.read_u8()?;
    mem.requested_speed_switch = r.read_bool()?;
    mem.current_speed = r.read_u8()?;
    check_range(mem.current_speed as isize, 0, 1, "mem.current_speed")?;
    if rev >= 6 {
        r.read_bytes(&mut mem.unusable)?;
        mem.rp = r.read_u8()? & 0xC1u8;
        let stored = r.read_u8()? & 0x7u8;
        if stored == 0 && mem.wram_bank == 1 {
            mem.svbk = 0;
        }
    }
    mem.opri = if rev >= 9 { r.read_u8()? & 0x01u8 } else { 0u8 };
    let sits_out = rev >= 10 && r.read_bool()?;
    mem.ppu_mdot_shift = if sits_out { PPU_SIT_OUT as isize } else { mem.current_speed as isize };
    mem.cycle_tick_count = 0; // per-instruction scratch, zero between frames
    // Derived. dma_bus / dma_drive / dma_latch are re-derived in gb_apply_state.
    mem.dma_busy = mem.dma_position > 0 && mem.dma_position <= 0xA0;
    Ok(())
}

// ---- PPU (renderer-agnostic base state only) ----

// PORT: Nim takes the base `GbPpu` and converts it to `GbFifoPpu` for the
// last fields; here it takes the `GbFifoPpu` (deref to `GbPpu`).
pub fn save_ppu_state(ppu: &GbFifoPpu, w: &mut Writer) {
    w.write_tag(GB_SEC_PPU);
    w.write_u8(ppu.lcd_control);
    w.write_u8(ppu.lcd_status);
    w.write_u8(ppu.scy);
    w.write_u8(ppu.scx);
    w.write_u8(ppu.ly);
    w.write_u8(ppu.lyc);
    w.write_bytes(&ppu.bgp);
    w.write_bytes(&ppu.obp0);
    w.write_bytes(&ppu.obp1);
    w.write_u8(ppu.wy);
    w.write_u8(ppu.wx);
    w.write_u8(ppu.vram_bank);
    w.write_bytes(&ppu.pram);
    w.write_u8(ppu.palette_index);
    w.write_bool(ppu.auto_increment);
    w.write_bytes(&ppu.obj_pram);
    w.write_u8(ppu.obj_palette_index);
    w.write_bool(ppu.obj_auto_increment);
    w.write_bytes(&ppu.vram[0]);
    w.write_bytes(&ppu.vram[1]);
    w.write_bytes(&ppu.sprite_table);
    // HDMA1-4 in the section's original byte order.
    w.write_u8((ppu.hdma_src >> 8) as u8);
    w.write_u8((ppu.hdma_src & 0xF0) as u8);
    w.write_u8((ppu.hdma_dst >> 8) as u8);
    w.write_u8((ppu.hdma_dst & 0xF0) as u8);
    w.write_u8(ppu.hdma5);
    w.write_u16(ppu.hdma_src);
    w.write_u16(ppu.hdma_dst);
    w.write_u16(0); // was hdma_pos
    w.write_bool(ppu.hdma_active);
    w.write_i32(ppu.dots_since_frame);
    w.write_bool(ppu.window_trigger);
    w.write_i32(ppu.current_window_line as i32);
    w.write_bool(ppu.old_stat_flag);
    w.write_bool(ppu.first_line);
    w.write_i32(ppu.cycle_counter);
    w.write_bool(ppu.ran_bios);
    w.write_seq_u16(&ppu.framebuffer);
    // rev 6.
    w.write_bool(ppu.lcd_on_first_frame);
    w.write_bool(ppu.stat_drop_pending);
    w.write_bool(ppu.stat_drop_level);
    w.write_i32(ppu.stat_drop_dot);
    let fp = ppu;
    w.write_bool(fp.win_carry);
    w.write_bool(fp.win_carry_gap);
    w.write_u8(fp.scan_y_latch);
    w.write_u8(fp.scan_x_latch);
    w.write_i32(fp.tdsel_addr);
}

pub fn load_ppu_state(gb: &mut Gb, r: &mut Reader, rev: u32) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_PPU)?;
    gb.ppu.lcd_control = r.read_u8()?;
    gb.ppu.lcd_status = r.read_u8()?;
    gb.ppu.scy = r.read_u8()?;
    gb.ppu.scx = r.read_u8()?;
    gb.ppu.ly = r.read_u8()?;
    check_range(gb.ppu.ly as isize, 0, 153, "ppu.ly")?;
    let ppu_mode = (gb.ppu.lcd_status as isize) & 3;
    if ppu_mode == 3 {
        return Err(state_error(&format!(
            "save state has PPU mode 3 on line {}: no state is written mid-scanline",
            gb.ppu.ly as isize
        )));
    }
    if gb.ppu.ly as isize >= GB_HEIGHT && ppu_mode != 1 {
        return Err(state_error(&format!(
            "save state has PPU mode {} on line {}, which is a vblank line: only mode 1 exists there",
            ppu_mode, gb.ppu.ly as isize
        )));
    }
    gb.ppu.lyc = r.read_u8()?;
    if CGB_LYC_CMP_LATCH {
        gb.lyc_sampled = gb.ppu.lyc;
        gb.lyc_land_left = -1;
        gb.lyc_bridge = false;
        if gb.lyc_stop_lent {
            gb.lyc_stop_lent = false;
            gb.ppu.win_check_dot = gb.lyc_stop_saved;
        }
    }
    r.read_bytes(&mut gb.ppu.bgp)?;
    r.read_bytes(&mut gb.ppu.obp0)?;
    r.read_bytes(&mut gb.ppu.obp1)?;
    gb.ppu.wy = r.read_u8()?;
    win_check_clear(&mut gb.ppu);
    gb.ppu.wx = r.read_u8()?;
    gb.ppu.vram_bank = r.read_u8()?;
    check_range(gb.ppu.vram_bank as isize, 0, 1, "ppu.vram_bank")?;
    r.read_bytes(&mut gb.ppu.pram)?;
    gb.ppu.palette_index = r.read_u8()?;
    gb.ppu.auto_increment = r.read_bool()?;
    r.read_bytes(&mut gb.ppu.obj_pram)?;
    gb.ppu.obj_palette_index = r.read_u8()?;
    gb.ppu.obj_auto_increment = r.read_bool()?;
    r.read_bytes(&mut gb.ppu.vram[0])?;
    r.read_bytes(&mut gb.ppu.vram[1])?;
    r.read_bytes(&mut gb.ppu.sprite_table)?;
    let hdma1 = r.read_u8()?;
    let hdma2 = r.read_u8()?;
    let hdma3 = r.read_u8()?;
    let hdma4 = r.read_u8()?;
    gb.ppu.hdma5 = r.read_u8()?;
    gb.ppu.hdma_src = r.read_u16()?;
    gb.ppu.hdma_dst = r.read_u16()?;
    let hdma_pos = r.read_u16()?;
    gb.ppu.hdma_active = r.read_bool()?;
    if gb.ppu.hdma_active {
        gb.ppu.hdma_src = gb.ppu.hdma_src + hdma_pos * 0x10;
        gb.ppu.hdma_dst = gb.ppu.hdma_dst + hdma_pos * 0x10;
    } else {
        gb.ppu.hdma_src = ((hdma1 as u16) << 8) | ((hdma2 & 0xF0) as u16);
        gb.ppu.hdma_dst = ((hdma3 as u16) << 8) | ((hdma4 & 0xF0) as u16);
    }
    if rev >= 3 {
        gb.ppu.dots_since_frame = r.read_i32()?;
        check_range(gb.ppu.dots_since_frame as isize, 0, 70224, "ppu.dots_since_frame")?;
    } else {
        gb.ppu.dots_since_frame = 0;
    }
    gb.ppu.window_trigger = r.read_bool()?;
    gb.ppu.current_window_line = r.read_i32()? as isize;
    gb.ppu.old_stat_flag = r.read_bool()?;
    gb.ppu.first_line = r.read_bool()?;
    gb.ppu.cycle_counter = r.read_i32()?;
    check_range(gb.ppu.cycle_counter as isize, 0, 456, "ppu.cycle_counter")?;
    if ppu_mode == 2 && gb.ppu.cycle_counter > m3_start_dot(gb) {
        return Err(state_error(&format!(
            "save state has PPU mode 2 at dot {} of line {}, past the end of mode 2",
            gb.ppu.cycle_counter, gb.ppu.ly as isize
        )));
    }
    gb.ppu.ran_bios = r.read_bool()?;
    r.read_seq_u16_into(&mut gb.ppu.framebuffer)?;
    gb.ppu.frame = false;
    let mut carry = false;
    let mut carry_gap = false;
    let mut scan_y: u8 = 0;
    let mut scan_x: u8 = 0;
    let mut tdsel = TDSEL_ADDR_OFF;
    if rev >= 6 {
        gb.ppu.lcd_on_first_frame = r.read_bool()?;
        gb.ppu.stat_drop_pending = r.read_bool()?;
        gb.ppu.stat_drop_level = r.read_bool()?;
        gb.ppu.stat_drop_dot = r.read_i32()?;
        check_range(gb.ppu.stat_drop_dot as isize, -1024, 1024, "ppu.stat_drop_dot")?;
        carry = r.read_bool()?;
        carry_gap = r.read_bool()?;
        scan_y = r.read_u8()?;
        scan_x = r.read_u8()?;
        tdsel = r.read_i32()?;
        check_range(tdsel as isize, TDSEL_ADDR_OFF as isize, 1 << 26, "ppu.tdsel_addr")?;
    } else {
        gb.ppu.lcd_on_first_frame = false;
        gb.ppu.stat_drop_pending = false;
    }
    // Presentation only (GbPpu.panel_blank): a loaded picture counts as drawn.
    gb.ppu.panel_blank = false;
    if STAT_IRQ_SPLIT {
        gb.ppu.irq_mode = gb.ppu.lcd_status & 3u8;
        gb.ppu.irq_ly = gb.ppu.ly;
        gb.ppu.irq_chg_dot = gb.ppu.cycle_counter as i16;
    }
    gb.ppu.stat_chg_dot = STAT_NO_HOLD;
    reset_render_scratch(&mut gb.ppu);
    if rev < 6 {
        scan_y = gb.ppu.sprite_table[0x9C];
        scan_x = gb.ppu.sprite_table[0x9D];
    }
    gb.ppu.win_carry = carry;
    gb.ppu.win_carry_gap = carry_gap;
    gb.ppu.scan_y_latch = scan_y;
    gb.ppu.scan_x_latch = scan_x;
    gb.ppu.tdsel_addr = tdsel;
    Ok(())
}

// ---- APU ----

pub fn save_channel_base(ch: &GbSoundChannel, w: &mut Writer) {
    w.write_bool(ch.enabled);
    w.write_bool(ch.dac_enabled);
    w.write_i32(ch.length_counter as i32);
    w.write_bool(ch.length_enable);
}

pub fn load_channel_base(ch: &mut GbSoundChannel, r: &mut Reader) -> Result<(), StateError> {
    ch.enabled = r.read_bool()?;
    ch.dac_enabled = r.read_bool()?;
    ch.length_counter = r.read_i32()? as isize;
    ch.length_enable = r.read_bool()?;
    Ok(())
}

pub fn save_channel_env(ch: &GbVolumeEnvChannel, w: &mut Writer) {
    save_channel_base(ch, w);
    w.write_u8(ch.starting_volume);
    w.write_bool(ch.envelope_add_mode);
    w.write_u8(ch.period);
    w.write_u8(ch.volume_envelope_timer);
    w.write_u8(ch.current_volume);
    w.write_bool(ch.vol_env_is_updating);
}

pub fn load_channel_env(ch: &mut GbVolumeEnvChannel, r: &mut Reader) -> Result<(), StateError> {
    load_channel_base(ch, r)?;
    ch.starting_volume = r.read_u8()?;
    ch.envelope_add_mode = r.read_bool()?;
    ch.period = r.read_u8()?;
    ch.volume_envelope_timer = r.read_u8()?;
    ch.current_volume = r.read_u8()?;
    ch.vol_env_is_updating = r.read_bool()?;
    Ok(())
}

/// An absolute scheduler deadline, as its distance from the payload's own
/// `scheduler.cycles`; GB_NO_STEP as a flag.
pub fn write_deadline(w: &mut Writer, at: CycleCount, now: CycleCount) {
    w.write_bool(at != GB_NO_STEP);
    w.write_i32(if at == GB_NO_STEP { 0i32 } else { (at as i64 - now as i64) as i32 });
}

pub fn read_deadline(r: &mut Reader, now: CycleCount, field: &str) -> Result<CycleCount, StateError> {
    let pending = r.read_bool()?;
    let d = r.read_i32()? as isize;
    if !pending {
        return Ok(GB_NO_STEP);
    }
    check_range(d, -(1 << 20), 1 << 20, field)?;
    if now as i64 + (d as i64) < 0 {
        return Err(state_error(&format!("save state field '{field}' is before the clock's start")));
    }
    Ok((now as i64 + d as i64) as CycleCount)
}

pub fn save_apu_state(gb: &mut Gb, w: &mut Writer) {
    w.write_tag(GB_SEC_APU);
    w.write_bool(gb.apu.sound_enabled);
    w.write_u8(gb.apu.frame_sequencer_stage as u8);
    w.write_bool(gb.apu.first_half_of_length_period);
    w.write_bool(gb.apu.left_enable);
    w.write_u8(gb.apu.left_volume);
    w.write_bool(gb.apu.right_enable);
    w.write_u8(gb.apu.right_volume);
    w.write_u8(gb.apu.nr51);
    {
        let ch = &gb.apu.channel1;
        save_channel_env(ch, w);
        w.write_i32(ch.wave_duty_position as i32);
        w.write_u8(ch.sweep_period);
        w.write_bool(ch.negate);
        w.write_u8(ch.shift);
        w.write_u8(ch.sweep_timer);
        w.write_u16(ch.frequency_shadow);
        w.write_bool(ch.sweep_enabled);
        w.write_bool(ch.negate_used);
        w.write_u8(ch.duty);
        w.write_u8(ch.length_load);
        w.write_u16(ch.frequency);
    }
    {
        let ch = &gb.apu.channel2;
        save_channel_env(ch, w);
        w.write_i32(ch.wave_duty_position as i32);
        w.write_u8(ch.duty);
        w.write_u8(ch.length_load);
        w.write_u16(ch.frequency);
    }
    {
        let ch = &gb.apu.channel3;
        save_channel_base(ch, w);
        w.write_bytes(&ch.wave_ram[0..PSG_WAVE_BANK as usize]);
        w.write_u8(ch.wave_ram_position);
        w.write_u8(ch.wave_ram_sample_buffer);
        w.write_u8(ch.length_load);
        w.write_u8(ch.volume_code);
        w.write_u8(ch.volume_code_shift);
        w.write_u16(ch.frequency);
    }
    {
        let ch = &gb.apu.channel4;
        save_channel_env(ch, w);
        w.write_u16(ch.lfsr);
        w.write_u8(ch.length_load);
        w.write_u8(ch.clock_shift);
        w.write_u8(ch.width_mode);
        w.write_u8(ch.divisor_code);
    }
    // rev 6
    let now = gb.scheduler.cycles;
    w.write_u8(gb.apu.tick_phase as u8);
    w.write_u8(gb.apu.noise_phase as u8);
    w.write_bool(gb.apu.div_skip);
    w.write_bool(gb.apu.spsw_fs_lag);
    {
        let ch = &gb.apu.channel1;
        w.write_u8(ch.sample_bit);
        w.write_u8(ch.env_extra_tick);
        write_deadline(w, ch.sweep_check_at, now);
        write_deadline(w, ch.sweep_stop_at, now);
        write_deadline(w, ch.sweep_load_at, now);
        w.write_u16(ch.sweep_load_value);
    }
    w.write_u8(gb.apu.channel2.sample_bit);
    w.write_u8(gb.apu.channel2.env_extra_tick);
    w.write_bool(gb.apu.channel3.wave_fetched);
    w.write_u8(gb.apu.channel4.env_extra_tick);
    w.write_u16(gb.apu.channel4.div_counter);
    write_deadline(w, gb.apu.channel4.div_next, now);
    // rev 7
    w.write_bool(gb.apu.spsw_rephase_pending);
    // rev 8
    w.write_bool(gb.apu.env_late_pending);
    // rev 9
    {
        let ch = &gb.apu.channel1;
        w.write_u16(ch.sweep_operand);
        w.write_u8(ch.sweep_calc_n);
        w.write_u8(ch.sweep_load_kind);
        w.write_bool(ch.sweep_operand_valid);
        w.write_u8(ch.sweep_frozen);
        w.write_bool(ch.sweep_arrival_after);
    }
    // rev 10
    for ch in [&gb.apu.channel1.base, &gb.apu.channel2] {
        write_deadline(
            w,
            if ch.start_at != GB_NO_STEP && ch.start_at >= now { ch.start_at } else { GB_NO_STEP },
            now,
        );
    }
    // rev 11
    let edge = gb.apu.channel4.restart_edge;
    let tick = gb_apu_tick(gb);
    write_deadline(w, if edge != GB_NO_STEP && edge + 4 * tick >= now { edge } else { GB_NO_STEP }, now);
    // rev 12
    let arrived = gb.apu.channel1.sweep_arrived_at;
    let tick = gb_apu_tick(gb);
    write_deadline(
        w,
        if arrived != GB_NO_STEP && arrived + 2 * tick >= now { arrived } else { GB_NO_STEP },
        now,
    );
}

/// A rev <= 8 state's sweep unit.
pub fn ch1_sweep_from_rev8(ch: &mut GbChannel1) {
    ch.sweep_check_at = GB_NO_STEP;
    ch.sweep_stop_at = GB_NO_STEP;
    ch.sweep_load_at = GB_NO_STEP;
    ch.sweep_load_kind = 0;
    ch.sweep_load_value = ch.frequency_shadow;
    ch.sweep_calc_n = ch.shift;
    ch.sweep_operand = ch.frequency_shadow >> ch.shift;
    ch.sweep_operand_valid = true;
    ch.sweep_frozen = 0;
    ch.sweep_arrival_after = false;
}

pub fn load_apu_state(gb: &mut Gb, r: &mut Reader, rev: u32) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_APU)?;
    gb.apu.sound_enabled = r.read_bool()?;
    gb.apu.frame_sequencer_stage = r.read_u8()? as isize;
    gb.apu.first_half_of_length_period = r.read_bool()?;
    gb.apu.left_enable = r.read_bool()?;
    gb.apu.left_volume = r.read_u8()? & 0x07;
    gb.apu.right_enable = r.read_bool()?;
    gb.apu.right_volume = r.read_u8()? & 0x07;
    gb.apu.nr51 = r.read_u8()?;
    {
        let ch = &mut gb.apu.channel1;
        load_channel_env(ch, r)?;
        ch.wave_duty_position = (r.read_i32()? as isize) & 7;
        ch.sweep_period = r.read_u8()?;
        ch.negate = r.read_bool()?;
        ch.shift = r.read_u8()?;
        ch.sweep_timer = r.read_u8()?;
        ch.frequency_shadow = r.read_u16()?;
        ch.sweep_enabled = r.read_bool()?;
        ch.negate_used = r.read_bool()?;
        ch.duty = r.read_u8()? & 3;
        ch.length_load = r.read_u8()?;
        ch.frequency = r.read_u16()?;
        ch.last_step_at = GB_NO_STEP;
    }
    {
        let ch = &mut gb.apu.channel2;
        load_channel_env(ch, r)?;
        ch.wave_duty_position = (r.read_i32()? as isize) & 7;
        ch.duty = r.read_u8()? & 3;
        ch.length_load = r.read_u8()?;
        ch.frequency = r.read_u16()?;
        ch.last_step_at = GB_NO_STEP; // see channel1 above
    }
    {
        let ch = &mut gb.apu.channel3;
        load_channel_base(ch, r)?;
        r.read_bytes(&mut ch.wave_ram[0..PSG_WAVE_BANK as usize])?;
        ch.wave_ram_position = r.read_u8()? & 31;
        ch.wave_ram_sample_buffer = r.read_u8()?;
        ch.length_load = r.read_u8()?;
        ch.volume_code = r.read_u8()? & 3;
        ch.volume_code_shift = r.read_u8()? & 7;
        ch.frequency = r.read_u16()?;
    }
    {
        let ch = &mut gb.apu.channel4;
        load_channel_env(ch, r)?;
        ch.lfsr = r.read_u16()?;
        ch.length_load = r.read_u8()?;
        ch.clock_shift = r.read_u8()? & 0x0F;
        ch.width_mode = r.read_u8()? & 1;
        ch.divisor_code = r.read_u8()? & 7;
    }
    if rev >= 6 {
        let tick = gb_apu_tick(gb) as isize;
        gb.apu.tick_phase = r.read_u8()? as CycleCount;
        check_range(gb.apu.tick_phase as isize, 0, tick - 1, "apu.tick_phase")?;
        gb.apu.noise_phase = r.read_u8()? as CycleCount;
        check_range(gb.apu.noise_phase as isize, 0, 2 * tick - 1, "apu.noise_phase")?;
        gb.apu.div_skip = r.read_bool()?;
        gb.apu.spsw_fs_lag = r.read_bool()?;
        let now = gb.scheduler.cycles;
        {
            let ch = &mut gb.apu.channel1;
            ch.sample_bit = r.read_u8()? & 1;
            ch.env_extra_tick = core::cmp::min(r.read_u8()?, 2u8);
            ch.sweep_check_at = read_deadline(r, now, "ch1.sweep_check_at")?;
            ch.sweep_stop_at = read_deadline(r, now, "ch1.sweep_stop_at")?;
            ch.sweep_load_at = read_deadline(r, now, "ch1.sweep_load_at")?;
            ch.sweep_load_value = r.read_u16()?;
        }
        gb.apu.channel2.sample_bit = r.read_u8()? & 1;
        gb.apu.channel2.env_extra_tick = core::cmp::min(r.read_u8()?, 2u8);
        gb.apu.channel3.wave_fetched = r.read_bool()?;
        gb.apu.channel4.env_extra_tick = core::cmp::min(r.read_u8()?, 2u8);
        gb.apu.channel4.div_counter = r.read_u16()?;
        gb.apu.channel4.div_next = read_deadline(r, now, "ch4.div_next")?;
        gb.apu.spsw_rephase_pending = if rev >= 7 { r.read_bool()? } else { false };
        gb.apu.env_late_pending = if rev >= 8 { r.read_bool()? } else { false };
        if rev < 8 {
            let odd_next = (gb.apu.frame_sequencer_stage & 1) == 1;
            for ch in [
                &mut gb.apu.channel1.base.base,
                &mut gb.apu.channel2.base,
                &mut gb.apu.channel4.base,
            ] {
                if ch.env_extra_tick != 0 {
                    ch.env_extra_tick = if odd_next { 1u8 } else { 2u8 };
                }
            }
        }
        let ch1 = &mut gb.apu.channel1;
        if rev >= 9 {
            ch1.sweep_operand = r.read_u16()? & 0x7FF;
            ch1.sweep_calc_n = r.read_u8()? & 7;
            ch1.sweep_load_kind = r.read_u8()?;
            check_range(ch1.sweep_load_kind as isize, 0, 5, "ch1.sweep_load_kind")?;
            ch1.sweep_operand_valid = r.read_bool()?;
            ch1.sweep_frozen = core::cmp::min(r.read_u8()?, 8u8);
            ch1.sweep_arrival_after = r.read_bool()?;
        } else {
            ch1_sweep_from_rev8(ch1);
        }
        for ch in [&mut gb.apu.channel1.base, &mut gb.apu.channel2] {
            ch.start_at = if rev >= 10 { read_deadline(r, now, "start_at")? } else { GB_NO_STEP };
        }
        gb.apu.channel4.restart_edge =
            if rev >= 11 { read_deadline(r, now, "ch4.restart_edge")? } else { GB_NO_STEP };
        gb.apu.channel1.sweep_arrived_at =
            if rev >= 12 { read_deadline(r, now, "ch1.sweep_arrived_at")? } else { GB_NO_STEP };
    } else {
        gb.apu.div_skip = false;
        for ch in [
            &mut gb.apu.channel1.base.base,
            &mut gb.apu.channel2.base,
            &mut gb.apu.channel4.base,
        ] {
            ch.env_extra_tick = 0;
        }
        ch1_sweep_from_rev8(&mut gb.apu.channel1);
        gb.apu.spsw_rephase_pending = false;
        gb.apu.env_late_pending = false;
        gb.apu.channel1.start_at = GB_NO_STEP;
        gb.apu.channel2.start_at = GB_NO_STEP;
        gb.apu.channel4.restart_edge = GB_NO_STEP;
        gb.apu.channel1.sweep_arrived_at = GB_NO_STEP;
    }
    // Restart audio pacing cleanly (see GBA load_apu_state)
    gb.apu.buffer_pos = 0;
    #[cfg(not(any(feature = "test_harness", target_arch = "wasm32")))]
    {
        if gb.apu.owns_audio {
            audio_clear();
        }
    }
    Ok(())
}

// ---- Cartridge / MBC ----

pub fn mbc_kind_tag(cart: &Mbc) -> u8 {
    match cart.kind {
        MbcKind::Mbc1(_) => 1u8,
        MbcKind::Mbc2(_) => 2u8,
        MbcKind::Mbc3(_) => 3u8,
        MbcKind::Mbc5(_) | MbcKind::Mbc5Rumble(_) => 5u8,
        MbcKind::Mbc6(_) => 6u8,
        MbcKind::Mbc7(_) => 7u8,
        // Mappers with no MBC number use their cartridge-type bytes
        MbcKind::Mmm01(_) => 0x0Bu8,
        MbcKind::PocketCamera(_) => 0xFCu8,
        MbcKind::Tama5(_) => 0xFDu8,
        MbcKind::Huc1(_) => 0xFFu8,
        MbcKind::Huc3(_) => 0xFEu8,
        MbcKind::Rom => 0u8,
    }
}

pub fn save_mbc_state(cart: &Mbc, w: &mut Writer) {
    w.write_tag(GB_SEC_MBC);
    w.write_u8(mbc_kind_tag(cart));
    w.write_seq_u8(&cart.ram);
    match cart.kind {
        MbcKind::Mbc1(ref c) => {
            w.write_bool(c.ram_enabled);
            w.write_u8(c.mode);
            w.write_u8(c.reg1);
            w.write_u8(c.reg2);
        }
        MbcKind::Mbc2(ref c) => {
            w.write_bool(c.ram_enabled);
            w.write_u8(c.rom_bank);
        }
        MbcKind::Mbc3(ref c) => {
            w.write_bool(c.ram_enabled);
            w.write_u8(c.rom_bank_num);
            w.write_u8(c.ram_bank_num);
            for i in 0..=4 {
                w.write_u8(c.rtc_live[i]);
            }
            for i in 0..=4 {
                w.write_u8(c.rtc_latched[i]);
            }
            w.write_u8(c.rtc_latch_prev);
            w.write_int(c.rtc_halt_remaining);
        }
        MbcKind::Mbc5(_) | MbcKind::Mbc5Rumble(_) => {
            let c = mbc5_of_ref(cart);
            w.write_bool(c.ram_enabled);
            w.write_u16(c.rom_bank_num);
            w.write_u8(c.ram_bank_num);
        }
        MbcKind::Mbc7(ref c) => {
            w.write_bool(c.ram_enabled);
            w.write_bool(c.ram_enable2);
            w.write_u8(c.rom_bank_num);
            w.write_u16(c.x_sample);
            w.write_u16(c.y_sample);
            w.write_bool(c.latch_armed);
            w.write_bool(c.pin_do);
            w.write_bool(c.pin_di);
            w.write_bool(c.pin_clk);
            w.write_bool(c.pin_cs);
            w.write_u16(c.instr_shift);
            w.write_u16(c.data_reg);
            w.write_u8(c.bits_to_shift as u8);
            w.write_bool(c.write_enabled);
        }
        MbcKind::Mmm01(ref c) => {
            // rom_rotate is derived from the ROM file and rebuilt at load.
            w.write_bool(c.ram_enabled);
            w.write_bool(c.mapped);
            w.write_u8(c.rom_bank_low);
            w.write_u8(c.rom_bank_mid);
            w.write_u8(c.rom_bank_high);
            w.write_u8(c.ram_bank_low);
            w.write_u8(c.ram_bank_high);
            w.write_u8(c.rom_bank_mask);
            w.write_u8(c.ram_bank_mask);
            w.write_bool(c.mbc1_mode);
            w.write_bool(c.mode_locked);
            w.write_bool(c.multiplex);
        }
        MbcKind::Mbc6(ref c) => {
            w.write_bool(c.ram_enabled);
            w.write_u8(c.ram_bank_a);
            w.write_u8(c.ram_bank_b);
            w.write_u8(c.rom_bank_a);
            w.write_u8(c.rom_bank_b);
            w.write_bool(c.flash_select_a);
            w.write_bool(c.flash_select_b);
            w.write_bool(c.flash_enabled);
            w.write_bool(c.flash_write_enabled);
            w.write_seq_u8(&c.flash);
            w.write_seq_u8(&c.flash_hidden);
            w.write_bool(c.flash_sector0_protected);
            w.write_u8(c.flash_read_mode);
            w.write_u8(c.flash_status);
            w.write_int(c.flash_cmd_step);
            w.write_u8(c.flash_setup);
            w.write_int(c.flash_program_addr);
            w.write_bool(c.flash_program_hidden);
        }
        MbcKind::PocketCamera(ref c) => {
            w.write_bool(c.ram_enabled);
            w.write_u8(c.rom_bank_num);
            w.write_u8(c.ram_bank_num);
            w.write_bool(c.regs_mapped);
            for &v in c.regs.iter() {
                w.write_u8(v);
            }
            w.write_int(c.capture_cycles_left);
        }
        MbcKind::Tama5(ref c) => {
            w.write_u8(c.reg_index);
            for &v in c.regs.iter() {
                w.write_u8(v);
            }
            for p in 0..=3 {
                for i in 0..=12 {
                    w.write_u8(c.rtc_pages[p][i]);
                }
            }
            w.write_u8(c.page_reg);
            w.write_u64(c.last_second as u64);
        }
        MbcKind::Huc1(ref c) => {
            w.write_u8(c.bank_low);
            w.write_u8(c.bank_high);
            w.write_bool(c.ir_mode);
        }
        MbcKind::Huc3(ref c) => {
            w.write_u8(c.rom_bank_num);
            w.write_u8(c.ram_bank_num);
            w.write_u8(c.mode);
            for &v in c.regs.iter() {
                w.write_u8(v);
            }
            w.write_u8(c.access_addr);
            w.write_u8(c.mailbox);
            w.write_u8(c.response);
            w.write_u64(c.last_second as u64);
        }
        MbcKind::Rom => {}
    }
}

pub fn load_mbc_state(cart: &mut Mbc, r: &mut Reader) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_MBC)?;
    if r.read_u8()? != mbc_kind_tag(cart) {
        return Err(new_state_error("save state MBC type mismatch"));
    }
    // Into the live buffer, and noted only if it changes.
    let n = r.read_seq_u8_len()?;
    if n != cart.ram.len() as isize {
        return Err(new_state_error("save state cart RAM size mismatch"));
    }
    let ram_changed = n > 0 && cart.ram[0..n as usize] != r.buf[r.pos as usize..(r.pos + n) as usize];
    r.read_bytes(&mut cart.ram)?;
    match cart.kind {
        MbcKind::Mbc1(ref mut c) => {
            c.ram_enabled = r.read_bool()?;
            c.mode = r.read_u8()?;
            c.reg1 = r.read_u8()?;
            c.reg2 = r.read_u8()?;
        }
        MbcKind::Mbc2(ref mut c) => {
            c.ram_enabled = r.read_bool()?;
            c.rom_bank = r.read_u8()?;
        }
        MbcKind::Mbc3(ref mut c) => {
            c.ram_enabled = r.read_bool()?;
            c.rom_bank_num = r.read_u8()?;
            c.ram_bank_num = r.read_u8()?;
            for i in 0..=4 {
                c.rtc_live[i] = r.read_u8()?;
            }
            for i in 0..=4 {
                c.rtc_latched[i] = r.read_u8()?;
            }
            c.rtc_latch_prev = r.read_u8()?;
            c.rtc_halt_remaining = r.read_int()?;
            check_range(c.rtc_halt_remaining, 0, RTC_SECOND_CYCLES, "mbc3.rtc_halt_remaining")?;
        }
        MbcKind::Mbc5(_) | MbcKind::Mbc5Rumble(_) => {
            let c = mbc5_of(cart);
            c.ram_enabled = r.read_bool()?;
            c.rom_bank_num = r.read_u16()?;
            c.ram_bank_num = r.read_u8()?;
        }
        MbcKind::Mbc7(ref mut c) => {
            c.ram_enabled = r.read_bool()?;
            c.ram_enable2 = r.read_bool()?;
            c.rom_bank_num = r.read_u8()?;
            c.x_sample = r.read_u16()?;
            c.y_sample = r.read_u16()?;
            c.latch_armed = r.read_bool()?;
            c.pin_do = r.read_bool()?;
            c.pin_di = r.read_bool()?;
            c.pin_clk = r.read_bool()?;
            c.pin_cs = r.read_bool()?;
            c.instr_shift = r.read_u16()?;
            c.data_reg = r.read_u16()?;
            c.bits_to_shift = r.read_u8()? as isize;
            c.write_enabled = r.read_bool()?;
        }
        MbcKind::Mmm01(ref mut c) => {
            c.ram_enabled = r.read_bool()?;
            c.mapped = r.read_bool()?;
            c.rom_bank_low = r.read_u8()?;
            c.rom_bank_mid = r.read_u8()?;
            c.rom_bank_high = r.read_u8()?;
            c.ram_bank_low = r.read_u8()?;
            c.ram_bank_high = r.read_u8()?;
            c.rom_bank_mask = r.read_u8()?;
            c.ram_bank_mask = r.read_u8()?;
            c.mbc1_mode = r.read_bool()?;
            c.mode_locked = r.read_bool()?;
            c.multiplex = r.read_bool()?;
        }
        MbcKind::Mbc6(ref mut c) => {
            c.ram_enabled = r.read_bool()?;
            c.ram_bank_a = r.read_u8()?;
            c.ram_bank_b = r.read_u8()?;
            check_range(c.ram_bank_a as isize, 0, 7, "mbc6.ram_bank_a")?;
            check_range(c.ram_bank_b as isize, 0, 7, "mbc6.ram_bank_b")?;
            c.rom_bank_a = r.read_u8()?;
            c.rom_bank_b = r.read_u8()?;
            c.flash_select_a = r.read_bool()?;
            c.flash_select_b = r.read_bool()?;
            c.flash_enabled = r.read_bool()?;
            c.flash_write_enabled = r.read_bool()?;
            let fl = r.read_seq_u8()?;
            if fl.len() != c.flash.len() {
                return Err(new_state_error("save state MBC6 flash size mismatch"));
            }
            c.flash = fl;
            let hid = r.read_seq_u8()?;
            if hid.len() != c.flash_hidden.len() {
                return Err(new_state_error("save state MBC6 hidden region size mismatch"));
            }
            c.flash_hidden = hid;
            c.flash_sector0_protected = r.read_bool()?;
            c.flash_read_mode = r.read_u8()?;
            c.flash_status = r.read_u8()?;
            c.flash_cmd_step = r.read_int()?;
            check_range(c.flash_cmd_step, 0, 5, "mbc6.flash_cmd_step")?;
            c.flash_setup = r.read_u8()?;
            c.flash_program_addr = r.read_int()?;
            check_range(c.flash_program_addr, -1, 0xFFFF, "mbc6.flash_program_addr")?;
            c.flash_program_hidden = r.read_bool()?;
        }
        MbcKind::PocketCamera(ref mut c) => {
            c.ram_enabled = r.read_bool()?;
            c.rom_bank_num = r.read_u8()?;
            c.ram_bank_num = r.read_u8()?;
            c.regs_mapped = r.read_bool()?;
            for i in 0..c.regs.len() {
                c.regs[i] = r.read_u8()?;
            }
            c.capture_cycles_left = r.read_int()?;
            check_range(c.capture_cycles_left, 0, 1 << 24, "camera.capture_cycles_left")?;
        }
        MbcKind::Tama5(ref mut c) => {
            c.reg_index = r.read_u8()?;
            check_range(c.reg_index as isize, 0, 15, "tama5.reg_index")?;
            for i in 0..c.regs.len() {
                c.regs[i] = r.read_u8()?;
            }
            for p in 0..=3 {
                for i in 0..=12 {
                    c.rtc_pages[p][i] = r.read_u8()?;
                }
            }
            c.page_reg = r.read_u8()?;
            c.last_second = r.read_u64()? as i64;
        }
        MbcKind::Huc1(ref mut c) => {
            c.bank_low = r.read_u8()?;
            c.bank_high = r.read_u8()?;
            c.ir_mode = r.read_bool()?;
        }
        MbcKind::Huc3(ref mut c) => {
            c.rom_bank_num = r.read_u8()?;
            c.ram_bank_num = r.read_u8()?;
            c.mode = r.read_u8()?;
            for i in 0..c.regs.len() {
                c.regs[i] = r.read_u8()?;
            }
            c.access_addr = r.read_u8()?;
            c.mailbox = r.read_u8()?;
            c.response = r.read_u8()?;
            c.last_second = r.read_u64()? as i64;
        }
        MbcKind::Rom => {}
    }
    // The banking registers were written directly, not through mbc_write.
    mbc_sync_rom_map(cart);
    if cart.has_battery && ram_changed {
        cart.ram_dirty = true;
    }
    Ok(())
}

// ---- APU waveform deadlines <-> scheduler events ----

pub fn check_sched_state(s: &Scheduler) -> Result<(), StateError> {
    if s.cycles > MAX_EVENT_HORIZON {
        return Err(state_error("save state field 'scheduler.cycles' is out of range"));
    }
    for ev in s.events() {
        if ev.cycles - s.cycles > MAX_EVENT_HORIZON {
            return Err(state_error(&format!(
                "save state scheduler event {:?} is behind the clock",
                ev.kind
            )));
        }
    }
    Ok(())
}

pub fn apu_arm_state_events(gb: &mut Gb) {
    // The catch-up guarantees each deadline is in the future.
    apu_catchup_all(gb);
    macro_rules! arm {
        ($ch:ident, $et:expr) => {
            if gb.apu.$ch.next_step != GB_NO_STEP {
                let c = (gb.apu.$ch.next_step - gb.scheduler.cycles) as isize;
                gb.scheduler.schedule(c, $et);
            }
        };
    }
    arm!(channel1, etAPUChannel1);
    arm!(channel2, etAPUChannel2);
    arm!(channel3, etAPUChannel3);
    arm!(channel4, etAPUChannel4);
}

pub fn apu_disarm_state_events(gb: &mut Gb) {
    gb.scheduler.clear(etAPUChannel1);
    gb.scheduler.clear(etAPUChannel2);
    gb.scheduler.clear(etAPUChannel3);
    gb.scheduler.clear(etAPUChannel4);
}

pub fn apu_extract_state_events(gb: &mut Gb) {
    macro_rules! take {
        ($ch:ident, $et:expr) => {
            gb.apu.$ch.next_step = GB_NO_STEP;
            for ev in gb.scheduler.events() {
                if ev.kind == $et {
                    gb.apu.$ch.next_step = ev.cycles;
                }
            }
            gb.scheduler.clear($et);
        };
    }
    take!(channel1, etAPUChannel1);
    take!(channel2, etAPUChannel2);
    take!(channel3, etAPUChannel3);
    take!(channel4, etAPUChannel4);
}

// ---- Super Game Boy (payload revision 5) ----

pub fn save_sgb_state(s: &SgbState, w: &mut Writer) {
    w.write_tag(GB_SEC_SGB);
    w.write_u8(s.prev_lines);
    w.write_bool(s.receiving);
    w.write_u16(s.bit_count as u16);
    w.write_bytes(&s.packet);
    w.write_bytes(&s.group);
    w.write_u8(s.pkt_index as u8);
    w.write_u8(s.pkt_total as u8);
    for &v in s.pal.iter() {
        w.write_u16(v);
    }
    w.write_bytes(&s.attr);
    for &v in s.syspal.iter() {
        w.write_u16(v);
    }
    w.write_bytes(&s.atf);
    w.write_bytes(&s.chr);
    for &v in s.map.iter() {
        w.write_u16(v);
    }
    for &v in s.border_pal.iter() {
        w.write_u16(v);
    }
    w.write_u8(s.mask);
    w.write_seq_u16(&s.frozen);
    w.write_u8(s.players);
    w.write_u8(s.cur_player);
}

pub fn load_sgb_state(s: &mut SgbState, r: &mut Reader) -> Result<(), StateError> {
    r.expect_tag(GB_SEC_SGB)?;
    s.prev_lines = r.read_u8()?;
    s.receiving = r.read_bool()?;
    // `pending` is derived: exactly one select line low means a pulse is in flight.
    s.pending = s.prev_lines == 1 || s.prev_lines == 2;
    s.bit_count = r.read_u16()? as isize;
    r.read_bytes(&mut s.packet)?;
    r.read_bytes(&mut s.group)?;
    s.pkt_index = r.read_u8()? as isize;
    s.pkt_total = r.read_u8()? as isize;
    for i in 0..s.pal.len() {
        s.pal[i] = r.read_u16()?;
    }
    r.read_bytes(&mut s.attr)?;
    for i in 0..s.syspal.len() {
        s.syspal[i] = r.read_u16()?;
    }
    r.read_bytes(&mut s.atf)?;
    r.read_bytes(&mut s.chr)?;
    for i in 0..s.map.len() {
        s.map[i] = r.read_u16()?;
    }
    for i in 0..s.border_pal.len() {
        s.border_pal[i] = r.read_u16()?;
    }
    s.mask = r.read_u8()?;
    r.read_seq_u16_into(&mut s.frozen)?;
    s.players = r.read_u8()?.clamp(1u8, 4u8);
    s.cur_player = r.read_u8()? & (s.players - 1);
    // Re-render now (a deferred render would blink the window size).
    s.border_dirty = false;
    sgb_render_border(s);
    Ok(())
}

// ---- The in-process / file boundary ----
// `in_process` = true pads the scheduler section to a fixed length (rewind
// ring, rollback snapshots); false for anything that can reach a file.

pub fn gb_state_payload(gb: &mut Gb, in_process: bool) -> Vec<u8> {
    // A deferred mode 3 is run first (fifo_lazy_sync).
    fifo_sync(gb);
    let mut w = Writer::default();
    save_cpu_state(&gb.cpu, &mut w);
    save_irq_state(&gb.interrupts, &mut w);
    save_timer_state(&gb.timer, &mut w);
    save_serial_state(&gb.serial, &mut w);
    save_joypad_state(&gb.joypad, &mut w);
    save_mem_state(&gb.memory, &mut w);
    w.write_bool(gb.cgb_enabled);
    save_machine_state(gb, &mut w);
    w.write_tag(GB_SEC_SCHED);
    apu_arm_state_events(gb);
    gb.scheduler.save_to(&mut w, in_process);
    apu_disarm_state_events(gb);
    save_ppu_state(&gb.ppu, &mut w);
    save_apu_state(gb, &mut w);
    save_mbc_state(&gb.cartridge, &mut w);
    if let Some(s) = gb.sgb.as_ref() {
        save_sgb_state(s, &mut w);
    }
    w.write_tag(GB_SEC_END);
    w.buf
}

/// A state from before the greys: swap the old four DMG shades for the greys
/// (palette RAM, an untouched SGB palette, the screen). For this build's
/// states, a no-op.
pub fn regrey_dmg_shades(gb: &mut Gb) {
    if gb.cgb_enabled {
        return;
    }
    fn regrey(v: &mut u16) {
        for (i, &o) in OLD_DMG_COLORS.iter().enumerate() {
            if *v == o {
                *v = DMG_COLORS[i];
                return;
            }
        }
    }
    // PORT: Nim views the byte array as native-endian u16 words; every target
    // is little-endian, so the words are read and written back as LE.
    for bank in [&mut gb.ppu.base.pram, &mut gb.ppu.base.obj_pram] {
        for i in 0..bank.len() / 2 {
            let mut word = u16::from_le_bytes([bank[i * 2], bank[i * 2 + 1]]);
            regrey(&mut word);
            let b = word.to_le_bytes();
            bank[i * 2] = b[0];
            bank[i * 2 + 1] = b[1];
        }
    }
    let mut untouched = true;
    if let Some(s) = gb.sgb.as_mut() {
        for p in 0..4 {
            for c in 0..4 {
                if s.pal[p * 4 + c] == OLD_DMG_COLORS[c] {
                    s.pal[p * 4 + c] = DMG_COLORS[c];
                } else if s.pal[p * 4 + c] != DMG_COLORS[c] {
                    untouched = false;
                }
            }
        }
        if untouched {
            for v in s.frozen.iter_mut() {
                regrey(v);
            }
        }
    }
    if untouched {
        for v in gb.ppu.framebuffer.iter_mut() {
            regrey(v);
        }
    }
}

pub fn gb_apply_state(gb: &mut Gb, payload: &[u8], rev: u32, in_process: bool) -> Result<(), StateError> {
    let mut r = Reader::new(payload.to_vec());
    load_cpu_state(&mut gb.cpu, &mut r, rev)?;
    load_irq_state(&mut gb.interrupts, &mut r)?;
    load_timer_state(&mut gb.timer, &mut r, rev)?;
    load_serial_state(&mut gb.serial, &mut r, rev)?;
    load_joypad_state(&mut gb.joypad, &mut r)?;
    load_mem_state(&mut gb.memory, &mut r, rev)?;
    gb.cgb_enabled = r.read_bool()?;
    load_machine_state(gb, &mut r, rev)?;
    // Derived: console, cart header, boot ROM mapped.
    gb_sync_cgb_native(gb);
    // Derived: `halt_ppu_debt` is constant for the whole of a halt.
    if CGB_HALT_PPU_LEAD_ANY {
        gb.cpu.halt_ppu_debt = if gb.cpu.halted && !gb.cpu.locked && gb.cgb_enabled {
            (CGB_HALT_PPU_LEAD_DOTS >> gb.memory.current_speed) as i32
        } else {
            0i32
        };
    }
    r.expect_tag(GB_SEC_SCHED)?;
    gb.scheduler.load_from(&mut r, in_process)?;
    check_sched_state(&gb.scheduler)?;
    load_ppu_state(gb, &mut r, rev)?;
    // A taken HBlank request is live only across a HALT under an armed transfer.
    if !(gb.cpu.halted && !gb.cpu.locked && gb.ppu.hdma_active) {
        gb.hdma_halt_taken = false;
    }
    gb.hdma_halt_open = false;
    gb.hdma_latch_run = false;
    gb.hdma_absorb = false;
    gb.hdma_switch_stall = false;
    gb.gdma_req = false;
    gb.hdma_start_req = false;
    if gb.ppu.hdma_seen_mode == 0xFFu8 {
        gb.ppu.hdma_seen_mode = gb.ppu.lcd_status & 3u8;
    }
    gb.interrupts.clear_line = 0;
    gb.interrupts.clear_until = 0;
    if SERIAL_CPU_SAMPLE_T < 4 {
        gb.serial.edge_cycle = CycleCount::MAX;
    }
    // Per-line window records, reset at every mode-3 entry
    gb.we_off_dot = i32::MIN;
    gb.ppu.win_idx_residue = -1;
    gb.wd_ds_push = false;
    gb.cpu.wl_head = -1;
    gb.cpu.wl_edge = false;
    if DMG_HALT_MIN_MCYCLES > 1 {
        gb.halt_start = gb.scheduler.cycles - (4 * DMG_HALT_MIN_MCYCLES) as CycleCount;
    }
    load_apu_state(gb, &mut r, rev)?;
    apu_extract_state_events(gb);
    if rev < 6 {
        ch4_resync_divisor(&mut gb.apu.channel4);
    }
    load_mbc_state(&mut gb.cartridge, &mut r)?;
    // Decide from the payload, not `gb.sgb != nil`; without an adapter the
    // section is read and dropped.
    if rev >= 5 && r.peek_tag() == GB_SEC_SGB {
        if gb.sgb.is_some() {
            load_sgb_state(gb.sgb.as_mut().unwrap(), &mut r)?;
        } else {
            load_sgb_state(&mut new_sgb_state(), &mut r)?;
        }
    }
    r.expect_tag(GB_SEC_END)?;
    // Rewind and rollback payloads are this build's own: nothing to swap.
    if !in_process {
        regrey_dmg_shades(gb);
    }
    // Derived OAM-DMA bus state; must run after the MBC/PPU sections.
    if gb.memory.dma_busy {
        let mut src = gb.memory.current_dma_source as isize;
        if src >= 0xE000 {
            src = src & !0x2000;
        }
        if gb.memory.current_dma_source as isize >= 0xE000 && console_is_cgb(gb) {
            gb.memory.dma_bus = dbExternal as u8;
            gb.memory.dma_drive = DriveTristate;
            gb.memory.dma_openbus = true;
            gb.memory.dma_latch = 0xFFu8;
        } else {
            gb.memory.dma_bus = dma_bus_of(gb, src);
            gb.memory.dma_drive = dma_drive_of(gb, src);
            gb.memory.dma_openbus = false;
            let mut latch_src = gb.memory.current_dma_source as isize + gb.memory.dma_position - 1;
            if latch_src >= 0xE000 {
                latch_src = latch_src & !0x2000;
            }
            gb.memory.dma_latch = read_byte(gb, latch_src);
        }
    } else {
        gb.memory.dma_bus = dbNone as u8;
        gb.memory.dma_drive = DriveTristate;
        gb.memory.dma_openbus = false;
        gb.memory.dma_latch = 0;
    }
    Ok(())
}

/// The whole ROM file, from the cache taken at load (Mbc.rom_identity).
pub fn gb_rom_checksum(gb: &mut Gb) -> u32 {
    gb.cartridge.rom_identity
}

/// The ROM file's length, as state headers have always carried it.
pub fn gb_rom_size(gb: &mut Gb) -> u32 {
    gb.cartridge.rom_file_size as u32
}

/// Raw serialized state, no header/validation, padded (in-process only: the
/// rewind ring). Frame boundaries only.
pub fn state_payload(gb: &mut Gb) -> Vec<u8> {
    gb_state_payload(gb, true)
}

/// Apply a raw payload produced by state_payload. No rollback: trusted
/// callers only.
pub fn apply_state_payload(gb: &mut Gb, payload: &[u8]) -> Result<(), StateError> {
    gb_apply_state(gb, payload, GB_PAYLOAD_VERSION, true)
}

/// As above, for a payload known to be in an OLDER revision (format tests).
pub fn apply_state_payload_rev(gb: &mut Gb, payload: &[u8], rev: u32) -> Result<(), StateError> {
    gb_apply_state(gb, payload, rev, true)
}

pub const GB_THUMB_W: isize = 120;
pub const GB_THUMB_H: isize = GB_THUMB_W * 144 / 160; // preserve 10:9 -> 120x108

pub fn gb_thumbnail(gb: &mut Gb) -> Vec<u8> {
    downscale_bgr555(&gb.ppu.framebuffer, 160, 144, GB_THUMB_W, GB_THUMB_H)
}

/// Full validated state image (header + payload) for in-memory transports.
pub fn state_bytes(gb: &mut Gb, thumbnail: bool) -> Vec<u8> {
    let payload = gb_state_payload(gb, false);
    if thumbnail {
        let cs = gb_rom_checksum(gb);
        let sz = gb_rom_size(gb);
        let thumb = gb_thumbnail(gb);
        make_state_bytes(
            ckGB,
            cs,
            sz,
            &payload,
            &thumb,
            GB_THUMB_W as u16,
            GB_THUMB_H as u16,
            WholeRom::default(),
        )
    } else {
        let cs = gb_rom_checksum(gb);
        let sz = gb_rom_size(gb);
        make_state_bytes_plain(ckGB, cs, sz, &payload, WholeRom::default())
    }
}

/// Apply a validated payload, restoring the live machine if it fails midway.
pub fn gb_apply_checked(gb: &mut Gb, payload: &[u8], rev: u32) -> bool {
    let backup = gb_state_payload(gb, false);
    match gb_apply_state(gb, payload, rev, false) {
        Ok(()) => {
            set_last_state_reject_kind(srkNone);
            return true;
        }
        Err(e) => {
            set_last_state_error(&e.msg);
            eprintln!("Load state failed: {}", last_state_error());
        }
    }
    // PORT: Nim's `except Defect` arm is gone: a Rust panic aborts.
    restore_backup(|| gb_apply_state(gb, &backup, GB_PAYLOAD_VERSION, false));
    false
}

/// Header validation for a full state image against THIS cart.
/// (Nim default: origin = "state data".)
pub fn parse_state_image(gb: &mut Gb, data: &[u8], origin: &str) -> Result<StatePayload, StateError> {
    let cs = gb_rom_checksum(gb);
    let sz = gb_rom_size(gb);
    parse_state_payload(data, ckGB, cs, sz, origin, &[], WholeRom::default())
}

/// The ROM identity a state header carries; the desktop names slot files by it.
pub fn state_rom_identity(gb: &mut Gb) -> u32 {
    gb_rom_checksum(gb)
}

/// GB's slot names were always a whole-ROM identity.
pub fn state_prior_rom_identity(gb: &mut Gb) -> u32 {
    gb_rom_checksum(gb)
}

/// Whether a state image's header names this cart.
// PORT: Result because serialize.rs's state_names_rom can fail (see there).
pub fn state_is_for(gb: &mut Gb, data: &[u8]) -> Result<bool, StateError> {
    let cs = gb_rom_checksum(gb);
    let sz = gb_rom_size(gb);
    state_names_rom(data, ckGB, cs, sz, &[], WholeRom::default())
}

/// Validate and apply a full state image. Mirrors load_state's rollback.
pub fn load_state_bytes(gb: &mut Gb, data: &[u8]) -> bool {
    set_last_state_reject_kind(srkNone);
    let image = match parse_state_image(gb, data, "state data") {
        Ok(i) => i,
        Err(e) => {
            set_last_state_error(&e.msg);
            eprintln!("Load state failed: {}", last_state_error());
            return false;
        }
    };
    gb_apply_checked(gb, &image.payload, image.rev)
}

/// Serialize the full emulator state to path. Frame boundaries only.
pub fn save_state(gb: &mut Gb, path: &str, thumbnail: bool) -> bool {
    let res = if thumbnail {
        let cs = gb_rom_checksum(gb);
        let sz = gb_rom_size(gb);
        let payload = gb_state_payload(gb, false);
        let thumb = gb_thumbnail(gb);
        write_state_file(
            path,
            ckGB,
            cs,
            sz,
            &payload,
            &thumb,
            GB_THUMB_W as u16,
            GB_THUMB_H as u16,
            WholeRom::default(),
        )
    } else {
        let cs = gb_rom_checksum(gb);
        let sz = gb_rom_size(gb);
        let payload = gb_state_payload(gb, false);
        write_state_file_plain(path, ckGB, cs, sz, &payload, WholeRom::default())
    };
    match res {
        Ok(()) => true,
        Err(e) => {
            // PORT: the message is std::io::Error's, not Nim's IOError text.
            set_last_state_error(&e.to_string());
            eprintln!("Save state failed: {}", last_state_error());
            false
        }
    }
}

/// Restore emulator state from path. Frame boundaries only.
pub fn load_state(gb: &mut Gb, path: &str) -> bool {
    set_last_state_reject_kind(srkNone); // see load_state_bytes
    let cs = gb_rom_checksum(gb);
    let sz = gb_rom_size(gb);
    let image = match read_state_payload(path, ckGB, cs, sz, &[], WholeRom::default()) {
        Ok(i) => i,
        Err(e) => {
            set_last_state_error(&e.msg);
            eprintln!("Load state failed: {}", last_state_error());
            return false;
        }
    };
    gb_apply_checked(gb, &image.payload, image.rev)
}
