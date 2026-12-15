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

/// A refusal of no particular kind (`state_error`'s is Corrupt).
fn new_state_error(msg: &str) -> StateError {
    StateError { msg: msg.to_string(), kind: StateRejectKind::None }
}

// ---- CPU ----

impl GbCpu {
    pub fn save_cpu_state(&self, w: &mut Writer) {
        w.write_tag(GB_SEC_CPU);
        w.write_u16(self.af);
        w.write_u16(self.bc);
        w.write_u16(self.de);
        w.write_u16(self.hl);
        w.write_u16(self.pc);
        w.write_u16(self.sp);
        w.write_bool(self.ime);
        w.write_bool(self.halted);
        w.write_bool(self.halt_bug);
        w.write_bool(self.locked);
        // rev 6: STOP mode.
        w.write_bool(self.stopped);
    }

    pub fn load_cpu_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_CPU)?;
        self.af = r.read_u16()?;
        self.bc = r.read_u16()?;
        self.de = r.read_u16()?;
        self.hl = r.read_u16()?;
        self.pc = r.read_u16()?;
        self.sp = r.read_u16()?;
        self.ime = r.read_bool()?;
        self.halted = r.read_bool()?;
        self.halt_bug = r.read_bool()?;
        self.locked = if rev >= 4 { r.read_bool()? } else { false };
        self.stopped = if rev >= 6 { r.read_bool()? } else { false };
        if self.stopped && !(self.halted && self.locked) {
            return Err(state_error("save state has the CPU in STOP mode without the halt that goes with it"));
        }
        self.cached_hl = -1; // per-instruction scratch
        self.ime_set_cycle = 0; // ditto
        Ok(())
    }
}

// ---- Interrupts / Timer / Joypad ----

impl GbInterrupts {
    pub fn save_irq_state(&self, w: &mut Writer) {
        w.write_tag(GB_SEC_IRQ);
        w.write_u8(self.irq_packed());
        w.write_u8(self.irq_read(0xFFFF));
    }

    pub fn load_irq_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_IRQ)?;
        self.irq_write(0xFF0F, r.read_u8()?);
        self.irq_write(0xFFFF, r.read_u8()?);
        if IF_READ_SAMPLE_T < 4 {
            self.if_prev = self.irq_packed();
        }
        Ok(())
    }
}

impl GbTimer {
    pub fn save_timer_state(&self, w: &mut Writer) {
        w.write_tag(GB_SEC_TIMER);
        w.write_u16(self.tdiv);
        w.write_u8(self.tima);
        w.write_u8(self.tma);
        w.write_bool(self.enabled);
        w.write_u8(self.clock_select);
        w.write_i32(self.bit_for_tima as i32);
        w.write_bool(self.previous_bit);
        w.write_i32(self.countdown as i32);
        // rev 10
        w.write_i32(self.hold_t as i32);
    }

    pub fn load_timer_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_TIMER)?;
        self.tdiv = r.read_u16()?;
        self.tima = r.read_u8()?;
        self.tma = r.read_u8()?;
        self.enabled = r.read_bool()?;
        self.clock_select = r.read_u8()?;
        self.bit_for_tima = r.read_i32()? as u32;
        self.previous_bit = r.read_bool()?;
        self.countdown = r.read_i32()? as isize;
        // Not carried before rev 10; none is right for any state not written
        // within 2 M-cycles of a leaf switch.
        self.hold_t = if rev >= 10 { r.read_i32()? as isize } else { 0 };
        check_range(self.hold_t, -1, 64, "timer.hold_t")?;
        Ok(())
    }
}

impl GbSerial {
    pub fn save_serial_state(&self, w: &mut Writer) {
        // The driver (link cable binding) is not serialized; see set_serial_driver
        w.write_tag(GB_SEC_SER);
        w.write_u8(self.sb);
        w.write_u8(self.sc);
        w.write_u8(self.out_latch);
        w.write_u8(self.bits_remaining as u8);
        w.write_u8((self.clock_history & 1u8) | (if self.master_clock { 2u8 } else { 0u8 }));
        w.write_bool(self.shifting);
    }

    pub fn load_serial_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        if rev < 2 {
            // rev 1 has no serial section.
            self.sb = 0;
            self.sc = 0;
            self.out_latch = 0;
            self.bits_remaining = 0;
            self.clock_history = 0;
            self.master_clock = false;
            self.shifting = false;
            return Ok(());
        }
        r.expect_tag(GB_SEC_SER)?;
        self.sb = r.read_u8()?;
        self.sc = r.read_u8()?;
        self.out_latch = r.read_u8()?;
        self.bits_remaining = r.read_u8()? as isize;
        let clk = r.read_u8()?;
        self.clock_history = clk & 1u8;
        self.master_clock = (clk & 2u8) != 0;
        self.shifting = r.read_bool()?;
        Ok(())
    }
}

impl GbJoypad {
    pub fn save_joypad_state(&self, w: &mut Writer) {
        // Only the select lines; pressed keys are live host input.
        w.write_tag(GB_SEC_JOY);
        w.write_bool(self.button_keys);
        w.write_bool(self.direction_keys);
    }

    pub fn load_joypad_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_JOY)?;
        self.button_keys = r.read_bool()?;
        self.direction_keys = r.read_bool()?;
        self.joypad_sync();
        Ok(())
    }
}

// ---- The machine object (rev 6) ----

impl Gb {
    pub fn save_machine_state(&mut self, w: &mut Writer) {
        w.write_tag(GB_SEC_MACH);
        w.write_u8(self.revision as u8);
        w.write_i16(if self.hdma_halt_taken { self.hdma_latch as i16 + 1 } else { 0i16 });
        w.write_i16(self.ppu.hdma_seen_mode as i16 + 1);
        w.write_u64(0);
        w.write_i32(self.ppu.hdma_halt_dot);
    }

    pub fn load_machine_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        if rev < 6 {
            return Ok(());
        }
        r.expect_tag(GB_SEC_MACH)?;
        let revb = r.read_u8()? as isize;
        check_range(revb, 0, GbRevision::COUNT as isize - 1, "gb.revision")?;
        let loaded = GbRevision::from_ord(revb).unwrap();
        if loaded != self.revision {
            self.gb_set_revision(loaded);
        }
        let req = r.read_i16()?;
        self.hdma_halt_taken = (1..=0x100).contains(&req);
        self.hdma_latch = if self.hdma_halt_taken { (req - 1) as u8 } else { 0u8 };
        let seen = r.read_i16()?;
        let _ = r.read_u64()?;
        let halt_dot = r.read_i32()?;
        self.ppu.hdma_seen_mode = if (1..=4).contains(&seen) { (seen - 1) as u8 } else { 0xFFu8 };
        self.ppu.hdma_halt_dot = if (0..1024).contains(&halt_dot) { halt_dot } else { 0i32 };
        Ok(())
    }
}

// ---- Memory ----

impl GbMemory {
    pub fn save_mem_state(&self, w: &mut Writer) {
        w.write_tag(GB_SEC_MEM);
        for i in 0..8 {
            w.write_bytes(&self.wram[i]);
        }
        w.write_u8(self.wram_bank);
        w.write_bytes(&self.hram);
        w.write_seq_u8(&self.bootrom);
        w.write_u8(self.ff72);
        w.write_u8(self.ff73);
        w.write_u8(self.ff74);
        w.write_u8(self.ff75);
        w.write_u8(self.dma);
        w.write_u16(self.current_dma_source);
        w.write_i32(self.internal_dma_timer as i32);
        w.write_i32(self.dma_position as i32);
        w.write_bool(self.requested_oam_dma);
        w.write_u8(self.next_dma_counter);
        w.write_bool(self.requested_speed_switch);
        w.write_u8(self.current_speed);
        // rev 6
        w.write_bytes(&self.unusable);
        w.write_u8(self.rp);
        w.write_u8(0xF8u8 | self.svbk);
        // rev 9
        w.write_u8(self.opri);
        // rev 10
        w.write_bool(self.ppu_mdot_shift == PPU_SIT_OUT);
    }

    pub fn load_mem_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_MEM)?;
        for i in 0..8 {
            r.read_bytes(&mut self.wram[i])?;
        }
        self.wram_bank = r.read_u8()? & 0x7u8;
        if self.wram_bank == 0 {
            self.wram_bank = 1;
        }
        self.svbk = self.wram_bank;
        r.read_bytes(&mut self.hram)?;
        self.bootrom = r.read_seq_u8()?;
        self.ff72 = r.read_u8()?;
        self.ff73 = r.read_u8()?;
        self.ff74 = r.read_u8()?;
        self.ff75 = r.read_u8()?;
        self.dma = r.read_u8()?;
        self.current_dma_source = r.read_u16()?;
        self.internal_dma_timer = r.read_i32()? as isize;
        self.dma_position = r.read_i32()? as isize;
        check_range(self.dma_position, 0, 0xA1, "mem.dma_position")?;
        self.requested_oam_dma = r.read_bool()?;
        self.next_dma_counter = r.read_u8()?;
        self.requested_speed_switch = r.read_bool()?;
        self.current_speed = r.read_u8()?;
        check_range(self.current_speed as isize, 0, 1, "mem.current_speed")?;
        if rev >= 6 {
            r.read_bytes(&mut self.unusable)?;
            self.rp = r.read_u8()? & 0xC1u8;
            let stored = r.read_u8()? & 0x7u8;
            if stored == 0 && self.wram_bank == 1 {
                self.svbk = 0;
            }
        }
        self.opri = if rev >= 9 { r.read_u8()? & 0x01u8 } else { 0u8 };
        let sits_out = rev >= 10 && r.read_bool()?;
        self.ppu_mdot_shift = if sits_out { PPU_SIT_OUT } else { self.current_speed as isize };
        self.cycle_tick_count = 0; // per-instruction scratch, zero between frames
        // Derived. dma_bus / dma_drive / dma_latch are re-derived in gb_apply_state.
        self.dma_busy = self.dma_position > 0 && self.dma_position <= 0xA0;
        Ok(())
    }
}

// ---- PPU (renderer-agnostic base state only) ----

impl GbFifoPpu {
    // Nim takes the base `GbPpu` and converts it to `GbFifoPpu` for the
    // last fields; here it takes the `GbFifoPpu` (deref to `GbPpu`).
    pub fn save_ppu_state(&self, w: &mut Writer) {
        w.write_tag(GB_SEC_PPU);
        w.write_u8(self.lcd_control);
        w.write_u8(self.lcd_status);
        w.write_u8(self.scy);
        w.write_u8(self.scx);
        w.write_u8(self.ly);
        w.write_u8(self.lyc);
        w.write_bytes(&self.bgp);
        w.write_bytes(&self.obp0);
        w.write_bytes(&self.obp1);
        w.write_u8(self.wy);
        w.write_u8(self.wx);
        w.write_u8(self.vram_bank);
        w.write_bytes(&self.pram);
        w.write_u8(self.palette_index);
        w.write_bool(self.auto_increment);
        w.write_bytes(&self.obj_pram);
        w.write_u8(self.obj_palette_index);
        w.write_bool(self.obj_auto_increment);
        w.write_bytes(&self.vram[0]);
        w.write_bytes(&self.vram[1]);
        w.write_bytes(&self.sprite_table);
        // HDMA1-4 in the section's original byte order.
        w.write_u8((self.hdma_src >> 8) as u8);
        w.write_u8((self.hdma_src & 0xF0) as u8);
        w.write_u8((self.hdma_dst >> 8) as u8);
        w.write_u8((self.hdma_dst & 0xF0) as u8);
        w.write_u8(self.hdma5);
        w.write_u16(self.hdma_src);
        w.write_u16(self.hdma_dst);
        w.write_u16(0); // was hdma_pos
        w.write_bool(self.hdma_active);
        w.write_i32(self.dots_since_frame);
        w.write_bool(self.window_trigger);
        w.write_i32(self.current_window_line as i32);
        w.write_bool(self.old_stat_flag);
        w.write_bool(self.first_line);
        w.write_i32(self.cycle_counter);
        w.write_bool(self.ran_bios);
        w.write_seq_u16(&self.framebuffer);
        // rev 6.
        w.write_bool(self.lcd_on_first_frame);
        w.write_bool(self.stat_drop_pending);
        w.write_bool(self.stat_drop_level);
        w.write_i32(self.stat_drop_dot);
        let fp = self;
        w.write_bool(fp.win_carry);
        w.write_bool(fp.win_carry_gap);
        w.write_u8(fp.scan_y_latch);
        w.write_u8(fp.scan_x_latch);
        w.write_i32(fp.tdsel_addr);
    }
}

impl Gb {
    pub fn load_ppu_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_PPU)?;
        self.ppu.lcd_control = r.read_u8()?;
        self.ppu.lcd_status = r.read_u8()?;
        self.ppu.scy = r.read_u8()?;
        self.ppu.scx = r.read_u8()?;
        self.ppu.ly = r.read_u8()?;
        check_range(self.ppu.ly as isize, 0, 153, "ppu.ly")?;
        let ppu_mode = (self.ppu.lcd_status as isize) & 3;
        if ppu_mode == 3 {
            return Err(state_error(&format!(
                "save state has PPU mode 3 on line {}: no state is written mid-scanline",
                self.ppu.ly as isize
            )));
        }
        if self.ppu.ly as usize >= GB_HEIGHT && ppu_mode != 1 {
            return Err(state_error(&format!(
                "save state has PPU mode {} on line {}, which is a vblank line: only mode 1 exists there",
                ppu_mode, self.ppu.ly as isize
            )));
        }
        self.ppu.lyc = r.read_u8()?;
        if CGB_LYC_CMP_LATCH {
            self.lyc_sampled = self.ppu.lyc;
            self.lyc_land_left = -1;
            self.lyc_bridge = false;
            if self.lyc_stop_lent {
                self.lyc_stop_lent = false;
                self.ppu.win_check_dot = self.lyc_stop_saved;
            }
        }
        r.read_bytes(&mut self.ppu.bgp)?;
        r.read_bytes(&mut self.ppu.obp0)?;
        r.read_bytes(&mut self.ppu.obp1)?;
        // Shades index palette RAM and the SGB palettes (fifo_ppu's mixers).
        for i in 0..=3 {
            check_range(self.ppu.bgp[i] as isize, 0, 3, "ppu.bgp")?;
            check_range(self.ppu.obp0[i] as isize, 0, 3, "ppu.obp0")?;
            check_range(self.ppu.obp1[i] as isize, 0, 3, "ppu.obp1")?;
        }
        self.ppu.wy = r.read_u8()?;
        self.ppu.win_check_clear();
        self.ppu.wx = r.read_u8()?;
        self.ppu.vram_bank = r.read_u8()?;
        check_range(self.ppu.vram_bank as isize, 0, 1, "ppu.vram_bank")?;
        r.read_bytes(&mut self.ppu.pram)?;
        self.ppu.palette_index = r.read_u8()?;
        self.ppu.auto_increment = r.read_bool()?;
        r.read_bytes(&mut self.ppu.obj_pram)?;
        self.ppu.obj_palette_index = r.read_u8()?;
        self.ppu.obj_auto_increment = r.read_bool()?;
        r.read_bytes(&mut self.ppu.vram[0])?;
        r.read_bytes(&mut self.ppu.vram[1])?;
        r.read_bytes(&mut self.ppu.sprite_table)?;
        let hdma1 = r.read_u8()?;
        let hdma2 = r.read_u8()?;
        let hdma3 = r.read_u8()?;
        let hdma4 = r.read_u8()?;
        self.ppu.hdma5 = r.read_u8()?;
        self.ppu.hdma_src = r.read_u16()?;
        self.ppu.hdma_dst = r.read_u16()?;
        let hdma_pos = r.read_u16()?;
        self.ppu.hdma_active = r.read_bool()?;
        if self.ppu.hdma_active {
            self.ppu.hdma_src += hdma_pos * 0x10;
            self.ppu.hdma_dst += hdma_pos * 0x10;
        } else {
            self.ppu.hdma_src = ((hdma1 as u16) << 8) | ((hdma2 & 0xF0) as u16);
            self.ppu.hdma_dst = ((hdma3 as u16) << 8) | ((hdma4 & 0xF0) as u16);
        }
        if rev >= 3 {
            self.ppu.dots_since_frame = r.read_i32()?;
            check_range(self.ppu.dots_since_frame as isize, 0, 70224, "ppu.dots_since_frame")?;
        } else {
            self.ppu.dots_since_frame = 0;
        }
        self.ppu.window_trigger = r.read_bool()?;
        self.ppu.current_window_line = r.read_i32()? as isize;
        self.ppu.old_stat_flag = r.read_bool()?;
        self.ppu.first_line = r.read_bool()?;
        self.ppu.cycle_counter = r.read_i32()?;
        check_range(self.ppu.cycle_counter as isize, 0, 456, "ppu.cycle_counter")?;
        if ppu_mode == 2 && self.ppu.cycle_counter > self.m3_start_dot() {
            return Err(state_error(&format!(
                "save state has PPU mode 2 at dot {} of line {}, past the end of mode 2",
                self.ppu.cycle_counter, self.ppu.ly as isize
            )));
        }
        self.ppu.ran_bios = r.read_bool()?;
        r.read_seq_u16_into(&mut self.ppu.framebuffer)?;
        self.ppu.frame = false;
        let mut carry = false;
        let mut carry_gap = false;
        let mut scan_y: u8 = 0;
        let mut scan_x: u8 = 0;
        let mut tdsel = TDSEL_ADDR_OFF;
        if rev >= 6 {
            self.ppu.lcd_on_first_frame = r.read_bool()?;
            self.ppu.stat_drop_pending = r.read_bool()?;
            self.ppu.stat_drop_level = r.read_bool()?;
            self.ppu.stat_drop_dot = r.read_i32()?;
            check_range(self.ppu.stat_drop_dot as isize, -1024, 1024, "ppu.stat_drop_dot")?;
            carry = r.read_bool()?;
            carry_gap = r.read_bool()?;
            scan_y = r.read_u8()?;
            scan_x = r.read_u8()?;
            tdsel = r.read_i32()?;
            check_range(tdsel as isize, TDSEL_ADDR_OFF as isize, 1 << 26, "ppu.tdsel_addr")?;
        } else {
            self.ppu.lcd_on_first_frame = false;
            self.ppu.stat_drop_pending = false;
        }
        // Presentation only (GbPpu.panel_blank): a loaded picture counts as drawn.
        self.ppu.panel_blank = false;
        if STAT_IRQ_SPLIT {
            self.ppu.irq_mode = self.ppu.lcd_status & 3u8;
            self.ppu.irq_ly = self.ppu.ly;
            self.ppu.irq_chg_dot = self.ppu.cycle_counter as i16;
        }
        self.ppu.stat_chg_dot = STAT_NO_HOLD;
        self.ppu.reset_render_scratch();
        if rev < 6 {
            scan_y = self.ppu.sprite_table[0x9C];
            scan_x = self.ppu.sprite_table[0x9D];
        }
        self.ppu.win_carry = carry;
        self.ppu.win_carry_gap = carry_gap;
        self.ppu.scan_y_latch = scan_y;
        self.ppu.scan_x_latch = scan_x;
        self.ppu.tdsel_addr = tdsel;
        Ok(())
    }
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

impl Writer {
    /// An absolute scheduler deadline, as its distance from the payload's own
    /// `scheduler.cycles`; GB_NO_STEP as a flag.
    pub fn gb_savestate_write_deadline(&mut self, at: CycleCount, now: CycleCount) {
        self.write_bool(at != GB_NO_STEP);
        self.write_i32(if at == GB_NO_STEP { 0i32 } else { (at as i64 - now as i64) as i32 });
    }
}

impl Reader {
    pub fn gb_savestate_read_deadline(&mut self, now: CycleCount, field: &str) -> Result<CycleCount, StateError> {
        let pending = self.read_bool()?;
        let d = self.read_i32()? as isize;
        if !pending {
            return Ok(GB_NO_STEP);
        }
        check_range(d, -(1 << 20), 1 << 20, field)?;
        if now as i64 + (d as i64) < 0 {
            return Err(state_error(&format!("save state field '{field}' is before the clock's start")));
        }
        Ok((now as i64 + d as i64) as CycleCount)
    }
}

impl Gb {
    pub fn save_apu_state(&mut self, w: &mut Writer) {
        w.write_tag(GB_SEC_APU);
        w.write_bool(self.apu.sound_enabled);
        w.write_u8(self.apu.frame_sequencer_stage as u8);
        w.write_bool(self.apu.first_half_of_length_period);
        w.write_bool(self.apu.left_enable);
        w.write_u8(self.apu.left_volume);
        w.write_bool(self.apu.right_enable);
        w.write_u8(self.apu.right_volume);
        w.write_u8(self.apu.nr51);
        {
            let ch = &self.apu.channel1;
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
            w.write_u8(ch.wave_ram_position);
            w.write_u8(ch.wave_ram_sample_buffer);
            w.write_u8(ch.length_load);
            w.write_u8(ch.volume_code);
            w.write_u8(ch.volume_code_shift);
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
        // rev 6
        let now = self.scheduler.cycles;
        w.write_u8(self.apu.tick_phase as u8);
        w.write_u8(self.apu.noise_phase as u8);
        w.write_bool(self.apu.div_skip);
        w.write_bool(self.apu.spsw_fs_lag);
        {
            let ch = &self.apu.channel1;
            w.write_u8(ch.sample_bit);
            w.write_u8(ch.env_extra_tick);
            w.gb_savestate_write_deadline(ch.sweep_check_at, now);
            w.gb_savestate_write_deadline(ch.sweep_stop_at, now);
            w.gb_savestate_write_deadline(ch.sweep_load_at, now);
            w.write_u16(ch.sweep_load_value);
        }
        w.write_u8(self.apu.channel2.sample_bit);
        w.write_u8(self.apu.channel2.env_extra_tick);
        w.write_bool(self.apu.channel3.wave_fetched);
        w.write_u8(self.apu.channel4.env_extra_tick);
        w.write_u16(self.apu.channel4.div_counter);
        w.gb_savestate_write_deadline(self.apu.channel4.div_next, now);
        // rev 7
        w.write_bool(self.apu.spsw_rephase_pending);
        // rev 8
        w.write_bool(self.apu.env_late_pending);
        // rev 9
        {
            let ch = &self.apu.channel1;
            w.write_u16(ch.sweep_operand);
            w.write_u8(ch.sweep_calc_n);
            w.write_u8(ch.sweep_load_kind);
            w.write_bool(ch.sweep_operand_valid);
            w.write_u8(ch.sweep_frozen);
            w.write_bool(ch.sweep_arrival_after);
        }
        // rev 10
        for ch in [&self.apu.channel1.base, &self.apu.channel2] {
            w.gb_savestate_write_deadline(
                if ch.start_at != GB_NO_STEP && ch.start_at >= now { ch.start_at } else { GB_NO_STEP },
                now,
            );
        }
        // rev 11
        let edge = self.apu.channel4.restart_edge;
        let tick = self.gb_apu_tick();
        w.gb_savestate_write_deadline(
            if edge != GB_NO_STEP && edge + 4 * tick >= now { edge } else { GB_NO_STEP },
            now,
        );
        // rev 12
        let arrived = self.apu.channel1.sweep_arrived_at;
        let tick = self.gb_apu_tick();
        w.gb_savestate_write_deadline(
            if arrived != GB_NO_STEP && arrived + 2 * tick >= now { arrived } else { GB_NO_STEP },
            now,
        );
    }
}

/// A rev <= 8 state's sweep unit. Those revisions computed each clock's value
/// on the spot (Pan Docs), so the operand the next clock adds is the shadow
/// shifted by NR10's step, a result. Their deadlines meant other things;
/// anything in flight lasts a few M-cycles past the frame boundary a state is
/// written on, and is dropped.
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

impl Gb {
    pub fn load_apu_state(&mut self, r: &mut Reader, rev: u32) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_APU)?;
        self.apu.sound_enabled = r.read_bool()?;
        self.apu.frame_sequencer_stage = r.read_u8()? as isize;
        self.apu.first_half_of_length_period = r.read_bool()?;
        self.apu.left_enable = r.read_bool()?;
        self.apu.left_volume = r.read_u8()? & 0x07;
        self.apu.right_enable = r.read_bool()?;
        self.apu.right_volume = r.read_u8()? & 0x07;
        self.apu.nr51 = r.read_u8()?;
        {
            let ch = &mut self.apu.channel1;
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
            let ch = &mut self.apu.channel2;
            load_channel_env(ch, r)?;
            ch.wave_duty_position = (r.read_i32()? as isize) & 7;
            ch.duty = r.read_u8()? & 3;
            ch.length_load = r.read_u8()?;
            ch.frequency = r.read_u16()?;
            ch.last_step_at = GB_NO_STEP; // see channel1 above
        }
        {
            let ch = &mut self.apu.channel3;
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
            let ch = &mut self.apu.channel4;
            load_channel_env(ch, r)?;
            ch.lfsr = r.read_u16()?;
            ch.length_load = r.read_u8()?;
            ch.clock_shift = r.read_u8()? & 0x0F;
            ch.width_mode = r.read_u8()? & 1;
            ch.divisor_code = r.read_u8()? & 7;
        }
        if rev >= 6 {
            let tick = self.gb_apu_tick() as isize;
            self.apu.tick_phase = r.read_u8()? as CycleCount;
            check_range(self.apu.tick_phase as isize, 0, tick - 1, "apu.tick_phase")?;
            self.apu.noise_phase = r.read_u8()? as CycleCount;
            check_range(self.apu.noise_phase as isize, 0, 2 * tick - 1, "apu.noise_phase")?;
            self.apu.div_skip = r.read_bool()?;
            self.apu.spsw_fs_lag = r.read_bool()?;
            let now = self.scheduler.cycles;
            {
                let ch = &mut self.apu.channel1;
                ch.sample_bit = r.read_u8()? & 1;
                ch.env_extra_tick = core::cmp::min(r.read_u8()?, 2u8);
                ch.sweep_check_at = r.gb_savestate_read_deadline(now, "ch1.sweep_check_at")?;
                ch.sweep_stop_at = r.gb_savestate_read_deadline(now, "ch1.sweep_stop_at")?;
                ch.sweep_load_at = r.gb_savestate_read_deadline(now, "ch1.sweep_load_at")?;
                ch.sweep_load_value = r.read_u16()?;
            }
            self.apu.channel2.sample_bit = r.read_u8()? & 1;
            self.apu.channel2.env_extra_tick = core::cmp::min(r.read_u8()?, 2u8);
            self.apu.channel3.wave_fetched = r.read_bool()?;
            self.apu.channel4.env_extra_tick = core::cmp::min(r.read_u8()?, 2u8);
            self.apu.channel4.div_counter = r.read_u16()?;
            self.apu.channel4.div_next = r.gb_savestate_read_deadline(now, "ch4.div_next")?;
            self.apu.spsw_rephase_pending = if rev >= 7 { r.read_bool()? } else { false };
            self.apu.env_late_pending = if rev >= 8 { r.read_bool()? } else { false };
            if rev < 8 {
                let odd_next = (self.apu.frame_sequencer_stage & 1) == 1;
                for ch in [&mut self.apu.channel1.base.base, &mut self.apu.channel2.base, &mut self.apu.channel4.base] {
                    if ch.env_extra_tick != 0 {
                        ch.env_extra_tick = if odd_next { 1u8 } else { 2u8 };
                    }
                }
            }
            let ch1 = &mut self.apu.channel1;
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
            for ch in [&mut self.apu.channel1.base, &mut self.apu.channel2] {
                ch.start_at = if rev >= 10 { r.gb_savestate_read_deadline(now, "start_at")? } else { GB_NO_STEP };
            }
            self.apu.channel4.restart_edge =
                if rev >= 11 { r.gb_savestate_read_deadline(now, "ch4.restart_edge")? } else { GB_NO_STEP };
            self.apu.channel1.sweep_arrived_at =
                if rev >= 12 { r.gb_savestate_read_deadline(now, "ch1.sweep_arrived_at")? } else { GB_NO_STEP };
        } else {
            self.apu.div_skip = false;
            for ch in [&mut self.apu.channel1.base.base, &mut self.apu.channel2.base, &mut self.apu.channel4.base] {
                ch.env_extra_tick = 0;
            }
            ch1_sweep_from_rev8(&mut self.apu.channel1);
            self.apu.spsw_rephase_pending = false;
            self.apu.env_late_pending = false;
            self.apu.channel1.start_at = GB_NO_STEP;
            self.apu.channel2.start_at = GB_NO_STEP;
            self.apu.channel4.restart_edge = GB_NO_STEP;
            self.apu.channel1.sweep_arrived_at = GB_NO_STEP;
        }
        // Restart audio pacing cleanly (see GBA load_apu_state)
        self.apu.buffer_pos = 0;
        #[cfg(not(any(feature = "test_harness", target_arch = "wasm32")))]
        {
            if self.apu.owns_audio {
                audio_clear();
            }
        }
        Ok(())
    }
}

// ---- Cartridge / MBC ----

impl Mbc {
    pub fn mbc_kind_tag(&self) -> u8 {
        match self.kind {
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

    pub fn save_mbc_state(&self, w: &mut Writer) {
        w.write_tag(GB_SEC_MBC);
        w.write_u8(self.mbc_kind_tag());
        w.write_seq_u8(&self.ram);
        match self.kind {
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
                for i in 0..5 {
                    w.write_u8(c.rtc_live[i]);
                }
                for i in 0..5 {
                    w.write_u8(c.rtc_latched[i]);
                }
                w.write_u8(c.rtc_latch_prev);
                w.write_int(c.rtc_halt_remaining);
            }
            MbcKind::Mbc5(_) | MbcKind::Mbc5Rumble(_) => {
                let c = self.mbc5_of_ref();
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
                for p in 0..4 {
                    for i in 0..13 {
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

    pub fn load_mbc_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_MBC)?;
        if r.read_u8()? != self.mbc_kind_tag() {
            return Err(new_state_error("save state MBC type mismatch"));
        }
        // Into the live buffer, and noted only if it changes.
        let n = r.read_seq_u8_len()?;
        if n != self.ram.len() as isize {
            return Err(new_state_error("save state cart RAM size mismatch"));
        }
        let ram_changed = n > 0 && self.ram[0..n as usize] != r.buf[r.pos as usize..(r.pos + n) as usize];
        r.read_bytes(&mut self.ram)?;
        match self.kind {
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
                for i in 0..5 {
                    c.rtc_live[i] = r.read_u8()?;
                }
                for i in 0..5 {
                    c.rtc_latched[i] = r.read_u8()?;
                }
                c.rtc_latch_prev = r.read_u8()?;
                c.rtc_halt_remaining = r.read_int()?;
                check_range(c.rtc_halt_remaining, 0, RTC_SECOND_CYCLES, "mbc3.rtc_halt_remaining")?;
            }
            MbcKind::Mbc5(_) | MbcKind::Mbc5Rumble(_) => {
                let c = self.mbc5_of();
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
                // -1 is the 'no address latched' sentinel; else any of the 1 MiB flash.
                check_range(c.flash_program_addr, -1, MBC6_FLASH_LEN as isize - 1, "mbc6.flash_program_addr")?;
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
                for p in 0..4 {
                    for i in 0..13 {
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
        self.mbc_sync_rom_map();
        if self.has_battery && ram_changed {
            self.ram_dirty = true;
        }
        Ok(())
    }
}

// ---- APU waveform deadlines <-> scheduler events ----

impl Scheduler {
    pub fn check_sched_state(&self) -> Result<(), StateError> {
        if self.cycles > MAX_EVENT_HORIZON {
            return Err(state_error("save state field 'scheduler.cycles' is out of range"));
        }
        for ev in self.events() {
            if ev.cycles - self.cycles > MAX_EVENT_HORIZON {
                return Err(state_error(&format!("save state scheduler event {:?} is behind the clock", ev.kind)));
            }
        }
        Ok(())
    }
}

impl Gb {
    pub fn apu_arm_state_events(&mut self) {
        // The catch-up guarantees each deadline is in the future.
        self.apu_catchup_all();
        macro_rules! arm {
            ($ch:ident, $et:expr) => {
                if self.apu.$ch.next_step != GB_NO_STEP {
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
        macro_rules! take {
            ($ch:ident, $et:expr) => {
                self.apu.$ch.next_step = GB_NO_STEP;
                for ev in self.scheduler.events() {
                    if ev.kind == $et {
                        self.apu.$ch.next_step = ev.cycles;
                    }
                }
                self.scheduler.clear($et);
            };
        }
        take!(channel1, EventType::ApuChannel1);
        take!(channel2, EventType::ApuChannel2);
        take!(channel3, EventType::ApuChannel3);
        take!(channel4, EventType::ApuChannel4);
    }
}

// ---- Super Game Boy (payload revision 5) ----

impl SgbState {
    pub fn save_sgb_state(&self, w: &mut Writer) {
        w.write_tag(GB_SEC_SGB);
        w.write_u8(self.prev_lines);
        w.write_bool(self.receiving);
        w.write_u16(self.bit_count as u16);
        w.write_bytes(&self.packet);
        w.write_bytes(&self.group);
        w.write_u8(self.pkt_index as u8);
        w.write_u8(self.pkt_total as u8);
        for &v in self.pal.iter() {
            w.write_u16(v);
        }
        w.write_bytes(&self.attr);
        for &v in self.syspal.iter() {
            w.write_u16(v);
        }
        w.write_bytes(&self.atf);
        w.write_bytes(&self.chr);
        for &v in self.map.iter() {
            w.write_u16(v);
        }
        for &v in self.border_pal.iter() {
            w.write_u16(v);
        }
        w.write_u8(self.mask);
        w.write_seq_u16(&self.frozen);
        w.write_u8(self.players);
        w.write_u8(self.cur_player);
    }

    pub fn load_sgb_state(&mut self, r: &mut Reader) -> Result<(), StateError> {
        r.expect_tag(GB_SEC_SGB)?;
        self.prev_lines = r.read_u8()?;
        self.receiving = r.read_bool()?;
        // `pending` is derived: exactly one select line low means a pulse is in flight.
        self.pending = self.prev_lines == 1 || self.prev_lines == 2;
        self.bit_count = r.read_u16()? as usize;
        r.read_bytes(&mut self.packet)?;
        r.read_bytes(&mut self.group)?;
        self.pkt_index = r.read_u8()? as usize;
        self.pkt_total = r.read_u8()? as usize;
        for i in 0..self.pal.len() {
            self.pal[i] = r.read_u16()?;
        }
        r.read_bytes(&mut self.attr)?;
        // A cell's palette number indexes `pal` unchecked (ppu.sgb_pal).
        for &a in self.attr.iter() {
            check_range(a as isize, 0, 3, "sgb.attr")?;
        }
        for i in 0..self.syspal.len() {
            self.syspal[i] = r.read_u16()?;
        }
        r.read_bytes(&mut self.atf)?;
        r.read_bytes(&mut self.chr)?;
        for i in 0..self.map.len() {
            self.map[i] = r.read_u16()?;
        }
        for i in 0..self.border_pal.len() {
            self.border_pal[i] = r.read_u16()?;
        }
        self.mask = r.read_u8()?;
        r.read_seq_u16_into(&mut self.frozen)?;
        self.players = r.read_u8()?.clamp(1u8, 4u8);
        self.cur_player = r.read_u8()? & (self.players - 1);
        // Re-render now (a deferred render would blink the window size).
        self.border_dirty = false;
        self.sgb_render_border();
        Ok(())
    }
}

// ---- The in-process / file boundary ----
// `in_process` = true pads the scheduler section to a fixed length (rewind
// ring, rollback snapshots); false for anything that can reach a file.

impl Gb {
    pub fn gb_state_payload(&mut self, in_process: bool) -> Vec<u8> {
        // A deferred mode 3 is run first (fifo_lazy_sync).
        self.fifo_sync();
        let mut w = Writer::default();
        self.cpu.save_cpu_state(&mut w);
        self.interrupts.save_irq_state(&mut w);
        self.timer.save_timer_state(&mut w);
        self.serial.save_serial_state(&mut w);
        self.joypad.save_joypad_state(&mut w);
        self.memory.save_mem_state(&mut w);
        w.write_bool(self.cgb_enabled);
        self.save_machine_state(&mut w);
        w.write_tag(GB_SEC_SCHED);
        self.apu_arm_state_events();
        self.scheduler.save_to(&mut w, in_process);
        self.apu_disarm_state_events();
        self.ppu.save_ppu_state(&mut w);
        self.save_apu_state(&mut w);
        self.cartridge.save_mbc_state(&mut w);
        if let Some(s) = self.sgb.as_ref() {
            s.save_sgb_state(&mut w);
        }
        w.write_tag(GB_SEC_END);
        w.buf
    }

    /// A state from before the greys: swap the old four DMG shades for the greys
    /// (palette RAM, an untouched SGB palette, the screen). For this build's
    /// states, a no-op.
    pub fn regrey_dmg_shades(&mut self) {
        if self.cgb_enabled {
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
        // Nim views the byte array as native-endian u16 words; every target
        // is little-endian, so the words are read and written back as LE.
        for bank in [&mut self.ppu.base.pram, &mut self.ppu.base.obj_pram] {
            for i in 0..bank.len() / 2 {
                let mut word = u16::from_le_bytes([bank[i * 2], bank[i * 2 + 1]]);
                regrey(&mut word);
                let b = word.to_le_bytes();
                bank[i * 2] = b[0];
                bank[i * 2 + 1] = b[1];
            }
        }
        let mut untouched = true;
        if let Some(s) = self.sgb.as_mut() {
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
            for v in self.ppu.framebuffer.iter_mut() {
                regrey(v);
            }
        }
    }

    pub fn gb_apply_state(&mut self, payload: &[u8], rev: u32, in_process: bool) -> Result<(), StateError> {
        let mut r = Reader::new(payload.to_vec());
        self.cpu.load_cpu_state(&mut r, rev)?;
        self.interrupts.load_irq_state(&mut r)?;
        self.timer.load_timer_state(&mut r, rev)?;
        self.serial.load_serial_state(&mut r, rev)?;
        self.joypad.load_joypad_state(&mut r)?;
        self.memory.load_mem_state(&mut r, rev)?;
        self.cgb_enabled = r.read_bool()?;
        self.load_machine_state(&mut r, rev)?;
        // Derived: console, cart header, boot ROM mapped.
        self.gb_sync_cgb_native();
        // Derived: `halt_ppu_debt` is constant for the whole of a halt.
        if CGB_HALT_PPU_LEAD_ANY {
            self.cpu.halt_ppu_debt = if self.cpu.halted && !self.cpu.locked && self.cgb_enabled {
                (CGB_HALT_PPU_LEAD_DOTS >> self.memory.current_speed) as i32
            } else {
                0i32
            };
        }
        r.expect_tag(GB_SEC_SCHED)?;
        self.scheduler.load_from(&mut r, in_process)?;
        self.scheduler.check_sched_state()?;
        self.load_ppu_state(&mut r, rev)?;
        // A taken HBlank request is live only across a HALT under an armed transfer.
        if !(self.cpu.halted && !self.cpu.locked && self.ppu.hdma_active) {
            self.hdma_halt_taken = false;
        }
        self.hdma_halt_open = false;
        self.hdma_latch_run = false;
        self.hdma_absorb = false;
        self.hdma_switch_stall = false;
        self.gdma_req = false;
        self.hdma_start_req = false;
        if self.ppu.hdma_seen_mode == 0xFFu8 {
            self.ppu.hdma_seen_mode = self.ppu.lcd_status & 3u8;
        }
        self.interrupts.clear_line = 0;
        self.interrupts.clear_until = 0;
        if SERIAL_CPU_SAMPLE_T < 4 {
            self.serial.edge_cycle = CycleCount::MAX;
        }
        // Per-line window records, reset at every mode-3 entry
        self.we_off_dot = i32::MIN;
        self.ppu.win_idx_residue = -1;
        self.wd_ds_push = false;
        self.cpu.wl_head = -1;
        self.cpu.wl_edge = false;
        if DMG_HALT_MIN_MCYCLES > 1 {
            self.halt_start = self.scheduler.cycles - (4 * DMG_HALT_MIN_MCYCLES) as CycleCount;
        }
        self.load_apu_state(&mut r, rev)?;
        self.apu_extract_state_events();
        if rev < 6 {
            self.apu.channel4.ch4_resync_divisor();
        }
        self.cartridge.load_mbc_state(&mut r)?;
        // Decide from the payload, not `gb.sgb != nil`; without an adapter the
        // section is read and dropped.
        if rev >= 5 && r.peek_tag() == GB_SEC_SGB {
            if let Some(sgb) = self.sgb.as_mut() {
                sgb.load_sgb_state(&mut r)?;
            } else {
                new_sgb_state().load_sgb_state(&mut r)?;
            }
        }
        r.expect_tag(GB_SEC_END)?;
        // Rewind and rollback payloads are this build's own: nothing to swap.
        if !in_process {
            self.regrey_dmg_shades();
        }
        // Derived OAM-DMA bus state; must run after the MBC/PPU sections.
        if self.memory.dma_busy {
            let mut src = self.memory.current_dma_source;
            if src >= 0xE000 {
                src &= !0x2000;
            }
            if self.memory.current_dma_source >= 0xE000 && self.console_is_cgb() {
                self.memory.dma_bus = GbDmaBus::External;
                self.memory.dma_drive = DmaDrive::Tristate;
                self.memory.dma_openbus = true;
                self.memory.dma_latch = 0xFFu8;
            } else {
                self.memory.dma_bus = self.dma_bus_of(src);
                self.memory.dma_drive = self.dma_drive_of(src);
                self.memory.dma_openbus = false;
                let mut latch_src = self.memory.current_dma_source as isize + self.memory.dma_position - 1;
                if latch_src >= 0xE000 {
                    latch_src &= !0x2000;
                }
                self.memory.dma_latch = self.read_byte(latch_src as u16);
            }
        } else {
            self.memory.dma_bus = GbDmaBus::None;
            self.memory.dma_drive = DmaDrive::Tristate;
            self.memory.dma_openbus = false;
            self.memory.dma_latch = 0;
        }
        Ok(())
    }

    /// The whole ROM file, from the cache taken at load (Mbc.rom_identity).
    pub fn gb_rom_checksum(&mut self) -> u32 {
        self.cartridge.rom_identity
    }

    /// The ROM file's length, as state headers have always carried it.
    pub fn gb_rom_size(&mut self) -> u32 {
        self.cartridge.rom_file_size as u32
    }

    /// Raw serialized state, no header/validation, padded (in-process only: the
    /// rewind ring). Frame boundaries only.
    pub fn state_payload(&mut self) -> Vec<u8> {
        self.gb_state_payload(true)
    }

    /// Apply a raw payload produced by state_payload. No rollback: trusted
    /// callers only.
    pub fn apply_state_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        self.gb_apply_state(payload, GB_PAYLOAD_VERSION, true)
    }

    /// As above, for a payload known to be in an OLDER revision (format tests).
    pub fn apply_state_payload_rev(&mut self, payload: &[u8], rev: u32) -> Result<(), StateError> {
        self.gb_apply_state(payload, rev, true)
    }
}

pub const GB_THUMB_W: isize = 120;
pub const GB_THUMB_H: isize = GB_THUMB_W * 144 / 160; // preserve 10:9 -> 120x108

impl Gb {
    pub fn gb_thumbnail(&mut self) -> Vec<u8> {
        downscale_bgr555(&self.ppu.framebuffer, 160, 144, GB_THUMB_W, GB_THUMB_H)
    }

    /// Full validated state image (header + payload) for in-memory transports.
    pub fn state_bytes(&mut self, thumbnail: bool) -> Vec<u8> {
        self.state_image(thumbnail, true)
    }

    /// state_bytes, its payload hash left 0 unless `hashed` (seal_state).
    pub fn state_image(&mut self, thumbnail: bool, hashed: bool) -> Vec<u8> {
        let payload = self.gb_state_payload(false);
        let cs = self.gb_rom_checksum();
        let sz = self.gb_rom_size();
        let thumb = if thumbnail { self.gb_thumbnail() } else { Vec::new() };
        let (w, h) = if thumbnail { (GB_THUMB_W as u16, GB_THUMB_H as u16) } else { (0, 0) };
        make_state_image(CoreKind::Gb, cs, sz, &payload, (&thumb, w, h), WholeRom::default(), hashed)
    }

    /// Apply a validated payload, restoring the live machine if it fails midway.
    pub fn gb_apply_checked(&mut self, payload: &[u8], rev: u32) -> bool {
        // A copy, not the machine's own state: putting that back would pass
        // the checks a load applies, which a long-running machine may not.
        let rom = std::mem::take(&mut self.cartridge.rom);
        let backup = Box::new(self.clone());
        self.cartridge.rom = rom;
        match self.gb_apply_state(payload, rev, false) {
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

    /// Header validation for a full state image against THIS cart.
    /// (Nim default: origin = "state data".)
    pub fn parse_state_image(&mut self, data: &[u8], origin: &str) -> Result<StatePayload, StateError> {
        let cs = self.gb_rom_checksum();
        let sz = self.gb_rom_size();
        parse_state_payload(data, CoreKind::Gb, cs, sz, origin, &[], WholeRom::default())
    }

    /// The ROM identity a state header carries; the desktop names slot files by it.
    pub fn state_rom_identity(&mut self) -> u32 {
        self.gb_rom_checksum()
    }

    /// GB's slot names were always a whole-ROM identity.
    pub fn state_prior_rom_identity(&mut self) -> u32 {
        self.gb_rom_checksum()
    }

    /// Whether a state image's header names this cart.
    // Result because serialize.rs's state_names_rom can fail (see there).
    pub fn state_is_for(&mut self, data: &[u8]) -> Result<bool, StateError> {
        let cs = self.gb_rom_checksum();
        let sz = self.gb_rom_size();
        state_names_rom(data, CoreKind::Gb, cs, sz, &[], WholeRom::default())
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
        self.gb_apply_checked(&image.payload, image.rev)
    }

    /// Serialize the full emulator state to path. Frame boundaries only.
    pub fn save_state(&mut self, path: &str, thumbnail: bool) -> bool {
        let res = if thumbnail {
            let cs = self.gb_rom_checksum();
            let sz = self.gb_rom_size();
            let payload = self.gb_state_payload(false);
            let thumb = self.gb_thumbnail();
            write_state_file(
                path,
                CoreKind::Gb,
                cs,
                sz,
                &payload,
                (&thumb, GB_THUMB_W as u16, GB_THUMB_H as u16),
                WholeRom::default(),
            )
        } else {
            let cs = self.gb_rom_checksum();
            let sz = self.gb_rom_size();
            let payload = self.gb_state_payload(false);
            write_state_file_plain(path, CoreKind::Gb, cs, sz, &payload, WholeRom::default())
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

    /// Restore emulator state from path. Frame boundaries only.
    pub fn load_state(&mut self, path: &str) -> bool {
        self.state_refusal.start();
        let cs = self.gb_rom_checksum();
        let sz = self.gb_rom_size();
        let image = match read_state_payload(path, CoreKind::Gb, cs, sz, &[], WholeRom::default()) {
            Ok(i) => i,
            Err(e) => {
                self.refuse_state(&e);
                return false;
            }
        };
        self.gb_apply_checked(&image.payload, image.rev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_load_leaves_a_runaway_clock_as_it_was() {
        let rom = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tests/roms/gblinktest.gb")).unwrap();
        let mut g = new_gb_from_bytes(rom, None, true, false, false, false).unwrap();
        g.post_init();
        for _ in 0..3 {
            g.step_frame();
        }
        let good = g.gb_state_payload(false);
        let c0 = g.scheduler.cycles;
        let d = MAX_EVENT_HORIZON + 1;
        g.scheduler.cycles += d;
        for i in 0..g.scheduler.nevents {
            g.scheduler.evbuf[i].cycles += d;
        }
        g.scheduler.next_event += d;
        let own = g.gb_state_payload(false);
        assert!(g.clone().gb_apply_state(&own, GB_PAYLOAD_VERSION, false).is_err(), "its own state is refused");
        // Refused at its last byte, after every section was applied.
        let (cs, sz) = (g.gb_rom_checksum(), g.gb_rom_size());
        let bad = make_state_bytes_plain(CoreKind::Gb, cs, sz, &good[..good.len() - 1], WholeRom::default());
        assert!(!g.load_state_bytes(&bad));
        assert_eq!(g.scheduler.cycles, c0 + d);
        assert!(g.gb_state_payload(false) == own);
    }
}
