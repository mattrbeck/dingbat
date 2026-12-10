use super::*;

// Helper procs

impl GbCpu {
    #[inline]
    pub fn cpu_add_a(&mut self, val: u8, with_carry: bool) {
        let carry = if with_carry && self.fc() { 1u8 } else { 0u8 };
        let result16 = self.a() as u16 + val as u16 + carry as u16;
        self.set_fh((self.a() & 0x0F) + (val & 0x0F) + carry > 0x0F);
        self.set_fc(result16 > 0xFF);
        self.set_a((result16 & 0xFF) as u8);
        self.set_fz(self.a() == 0);
        self.set_fn(false);
    }

    #[inline]
    pub fn cpu_sub_a(&mut self, val: u8, with_carry: bool) {
        let carry = if with_carry && self.fc() { 1u8 } else { 0u8 };
        let result_i = self.a() as isize - val as isize - carry as isize;
        self.set_fh((self.a() & 0x0F) < (val & 0x0F) + carry);
        self.set_fc(result_i < 0);
        self.set_a((result_i & 0xFF) as u8);
        self.set_fz(self.a() == 0);
        self.set_fn(true);
    }

    #[inline]
    pub fn cpu_and_a(&mut self, val: u8) {
        let v = self.a() & val;
        self.set_a(v);
        self.set_fz(self.a() == 0);
        self.set_fn(false);
        self.set_fh(true);
        self.set_fc(false);
    }

    #[inline]
    pub fn cpu_xor_a(&mut self, val: u8) {
        let v = self.a() ^ val;
        self.set_a(v);
        self.set_fz(self.a() == 0);
        self.set_fn(false);
        self.set_fh(false);
        self.set_fc(false);
    }

    #[inline]
    pub fn cpu_or_a(&mut self, val: u8) {
        let v = self.a() | val;
        self.set_a(v);
        self.set_fz(self.a() == 0);
        self.set_fn(false);
        self.set_fh(false);
        self.set_fc(false);
    }

    #[inline]
    pub fn cpu_cp_a(&mut self, val: u8) {
        self.set_fz(self.a() == val);
        self.set_fh((self.a() & 0x0F) < (val & 0x0F));
        self.set_fc(self.a() < val);
        self.set_fn(true);
    }

    #[inline]
    pub fn cpu_inc8(&mut self, val: u8) -> u8 {
        self.set_fh((val & 0x0F) == 0x0F);
        let result = val + 1;
        self.set_fz(result == 0);
        self.set_fn(false);
        result
    }

    #[inline]
    pub fn cpu_dec8(&mut self, val: u8) -> u8 {
        let result = val - 1;
        self.set_fz(result == 0);
        self.set_fh((result & 0x0F) == 0x0F);
        self.set_fn(true);
        result
    }

    #[inline]
    pub fn cpu_add_hl(&mut self, val: u16) {
        self.set_fh(((self.hl & 0x0FFF) as u32 + (val & 0x0FFF) as u32) > 0x0FFF);
        let old = self.hl;
        self.hl = self.hl + val;
        self.set_fc(self.hl < old);
        self.set_fn(false);
    }
}

impl Gb {
    #[inline]
    pub fn cpu_push16(&mut self, val: u16) {
        // SP steps one at a time so each OAM-bug check sees that M-cycle's value.
        self.oam_bug_if(self.cpu.sp, obIdu);
        self.mem_tick_components(4, true, false);
        self.cpu.sp = self.cpu.sp - 1;
        self.mem_write(self.cpu.sp as isize, (val >> 8) as u8);
        self.cpu.sp = self.cpu.sp - 1;
        self.mem_write(self.cpu.sp as isize, (val & 0xFF) as u8);
    }

    #[inline]
    pub fn cpu_pop16(&mut self) -> u16 {
        let lo = self.mem_read_data(self.cpu.sp as isize);
        let hi_addr = self.cpu.sp + 1u16;
        let hi = self.mem_read_data(hi_addr as isize);
        self.cpu.sp = self.cpu.sp + 2;
        (lo as u16) | ((hi as u16) << 8)
    }

    // Little-endian u16 at PC; PC advances by two.
    #[inline]
    pub fn cpu_read_u16(&mut self) -> u16 {
        let lo = self.mem_read(self.cpu.pc as isize) as u16;
        self.cpu.cpu_inc_pc();
        let hi = self.mem_read(self.cpu.pc as isize) as u16;
        self.cpu.cpu_inc_pc();
        (hi << 8) | lo
    }
}

impl GbCpu {
    // A taken backward branch marks a candidate idle-loop head for the next
    // fetch (GB_IDLE_SKIP, cpu.rs). `cpu.pc` is past the branch here.
    #[inline(always)]
    pub fn wl_jr_back(&mut self, offset: i8) {
        if GB_IDLE_SKIP != 0 {
            if offset <= -2i8 {
                self.wl_edge = true;
                self.wl_from = self.pc - 2;
            }
        }
    }

    #[inline(always)]
    pub fn wl_jp_back(&mut self, target: u16) {
        if GB_IDLE_SKIP != 0 {
            if target <= self.pc - 3 {
                self.wl_edge = true;
                self.wl_from = self.pc - 3;
            }
        }
    }
}

// Dispatch table: Nim's `var UNPREFIXED` of 256 anonymous procs, as named
// fns `op_00`..`op_ff`. Nim never reassigns an entry, so it is a `static`.

impl Gb {
    // 0x00 NOP
    pub fn op_00(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        4
    }

    // 0x01 LD BC,u16
    pub fn op_01(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.bc = self.cpu_read_u16();
        12
    }

    // 0x02 LD (BC),A
    pub fn op_02(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.mem_write(self.cpu.bc as isize, self.cpu.a());
        8
    }

    // 0x03 INC BC
    pub fn op_03(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.oam_bug_if(self.cpu.bc, obIdu);
        self.cpu.bc = self.cpu.bc + 1;
        8
    }

    // 0x04 INC B
    pub fn op_04(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        let nv = self.cpu.cpu_inc8(v);
        self.cpu.set_b(nv);
        4
    }

    // 0x05 DEC B
    pub fn op_05(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        let nv = self.cpu.cpu_dec8(v);
        self.cpu.set_b(nv);
        4
    }

    // 0x06 LD B,u8
    pub fn op_06(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.set_b(v);
        self.cpu.cpu_inc_pc();
        8
    }

    // 0x07 RLCA
    pub fn op_07(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = (self.cpu.a() << 1) | (self.cpu.a() >> 7);
        self.cpu.set_a(v);
        let fl = (self.cpu.a() & 0x01) != 0;
        self.cpu.set_fc(fl);
        self.cpu.set_fz(false);
        self.cpu.set_fn(false);
        self.cpu.set_fh(false);
        4
    }

    // 0x08 LD (u16),SP
    pub fn op_08(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        self.mem_write_word(u16 as isize, self.cpu.sp);
        20
    }

    // 0x09 ADD HL,BC
    pub fn op_09(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.bc;
        self.cpu.cpu_add_hl(v);
        8
    }

    // 0x0A LD A,(BC)
    pub fn op_0a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read_data(self.cpu.bc as isize);
        self.cpu.set_a(v);
        8
    }

    // 0x0B DEC BC
    pub fn op_0b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.oam_bug_if(self.cpu.bc, obIdu);
        self.cpu.bc = self.cpu.bc - 1;
        8
    }

    // 0x0C INC C
    pub fn op_0c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        let nv = self.cpu.cpu_inc8(v);
        self.cpu.set_c(nv);
        4
    }

    // 0x0D DEC C
    pub fn op_0d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        let nv = self.cpu.cpu_dec8(v);
        self.cpu.set_c(nv);
        4
    }

    // 0x0E LD C,u8
    pub fn op_0e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.set_c(v);
        self.cpu.cpu_inc_pc();
        8
    }

    // 0x0F RRCA
    pub fn op_0f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let fl = (self.cpu.a() & 0x01) != 0;
        self.cpu.set_fc(fl);
        let v = (self.cpu.a() >> 1) | (self.cpu.a() << 7);
        self.cpu.set_a(v);
        self.cpu.set_fz(false);
        self.cpu.set_fn(false);
        self.cpu.set_fh(false);
        4
    }

    // 0x10 STOP
    pub fn op_10(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        if self.stop_instr() {
            self.cpu.cpu_inc_pc();
        }
        if HDMA_HALT_REQ != 0 {
            if self.hdma_latch_run {
                return self.cpu_latched_op();
            }
        }
        4
    }

    // 0x11 LD DE,u16
    pub fn op_11(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.de = self.cpu_read_u16();
        12
    }

    // 0x12 LD (DE),A
    pub fn op_12(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.mem_write(self.cpu.de as isize, self.cpu.a());
        8
    }

    // 0x13 INC DE
    pub fn op_13(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.oam_bug_if(self.cpu.de, obIdu);
        self.cpu.de = self.cpu.de + 1;
        8
    }

    // 0x14 INC D
    pub fn op_14(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        let nv = self.cpu.cpu_inc8(v);
        self.cpu.set_d(nv);
        4
    }

    // 0x15 DEC D
    pub fn op_15(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        let nv = self.cpu.cpu_dec8(v);
        self.cpu.set_d(nv);
        4
    }

    // 0x16 LD D,u8
    pub fn op_16(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.set_d(v);
        self.cpu.cpu_inc_pc();
        8
    }

    // 0x17 RLA
    pub fn op_17(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let old_carry = self.cpu.fc();
        let fl = (self.cpu.a() & 0x80) != 0;
        self.cpu.set_fc(fl);
        let v = (self.cpu.a() << 1) | (if old_carry { 0x01u8 } else { 0x00u8 });
        self.cpu.set_a(v);
        self.cpu.set_fz(false);
        self.cpu.set_fn(false);
        self.cpu.set_fh(false);
        4
    }

    // 0x18 JR i8
    pub fn op_18(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let offset = self.mem_read(self.cpu.pc as isize) as i8;
        self.cpu.cpu_inc_pc();
        self.cpu.wl_jr_back(offset);
        self.cpu.pc = (self.cpu.pc as isize + offset as isize) as u16;
        12
    }

    // 0x19 ADD HL,DE
    pub fn op_19(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.de;
        self.cpu.cpu_add_hl(v);
        8
    }

    // 0x1A LD A,(DE)
    pub fn op_1a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read_data(self.cpu.de as isize);
        self.cpu.set_a(v);
        8
    }

    // 0x1B DEC DE
    pub fn op_1b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.oam_bug_if(self.cpu.de, obIdu);
        self.cpu.de = self.cpu.de - 1;
        8
    }

    // 0x1C INC E
    pub fn op_1c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        let nv = self.cpu.cpu_inc8(v);
        self.cpu.set_e(nv);
        4
    }

    // 0x1D DEC E
    pub fn op_1d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        let nv = self.cpu.cpu_dec8(v);
        self.cpu.set_e(nv);
        4
    }

    // 0x1E LD E,u8
    pub fn op_1e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.set_e(v);
        self.cpu.cpu_inc_pc();
        8
    }

    // 0x1F RRA
    pub fn op_1f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let old_carry = self.cpu.fc();
        let fl = (self.cpu.a() & 0x01) != 0;
        self.cpu.set_fc(fl);
        let v = (self.cpu.a() >> 1) | (if old_carry { 0x80u8 } else { 0x00u8 });
        self.cpu.set_a(v);
        self.cpu.set_fz(false);
        self.cpu.set_fn(false);
        self.cpu.set_fh(false);
        4
    }

    // 0x20 JR NZ,i8
    pub fn op_20(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let offset = self.mem_read(self.cpu.pc as isize) as i8;
        self.cpu.cpu_inc_pc();
        if !self.cpu.fz() {
            self.cpu.wl_jr_back(offset);
            self.cpu.pc = (self.cpu.pc as isize + offset as isize) as u16;
            return 12;
        }
        8
    }

    // 0x21 LD HL,u16
    pub fn op_21(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.hl = self.cpu_read_u16();
        12
    }

    // 0x22 LD (HL+),A
    pub fn op_22(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.mem_write(self.cpu.hl as isize, self.cpu.a());
        self.cpu.hl = self.cpu.hl + 1;
        8
    }

    // 0x23 INC HL
    pub fn op_23(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.oam_bug_if(self.cpu.hl, obIdu);
        self.cpu.hl = self.cpu.hl + 1;
        8
    }

    // 0x24 INC H
    pub fn op_24(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        let nv = self.cpu.cpu_inc8(v);
        self.cpu.set_h(nv);
        4
    }

    // 0x25 DEC H
    pub fn op_25(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        let nv = self.cpu.cpu_dec8(v);
        self.cpu.set_h(nv);
        4
    }

    // 0x26 LD H,u8
    pub fn op_26(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.set_h(v);
        self.cpu.cpu_inc_pc();
        8
    }

    // 0x27 DAA
    pub fn op_27(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        if !self.cpu.fn_() {
            if self.cpu.fc() || self.cpu.a() > 0x99 {
                let v = self.cpu.a() + 0x60;
                self.cpu.set_a(v);
                self.cpu.set_fc(true);
            }
            if self.cpu.fh() || (self.cpu.a() & 0x0F) > 0x09 {
                let v = self.cpu.a() + 0x06;
                self.cpu.set_a(v);
            }
        } else {
            if self.cpu.fc() {
                let v = self.cpu.a() - 0x60;
                self.cpu.set_a(v);
            }
            if self.cpu.fh() {
                let v = self.cpu.a() - 0x06;
                self.cpu.set_a(v);
            }
        }
        let fl = self.cpu.a() == 0;
        self.cpu.set_fz(fl);
        self.cpu.set_fh(false);
        4
    }

    // 0x28 JR Z,i8
    pub fn op_28(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let offset = self.mem_read(self.cpu.pc as isize) as i8;
        self.cpu.cpu_inc_pc();
        if self.cpu.fz() {
            self.cpu.wl_jr_back(offset);
            self.cpu.pc = (self.cpu.pc as isize + offset as isize) as u16;
            return 12;
        }
        8
    }

    // 0x29 ADD HL,HL
    pub fn op_29(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let fl = ((self.cpu.hl & 0x0FFF) as u32 + (self.cpu.hl & 0x0FFF) as u32) > 0x0FFF;
        self.cpu.set_fh(fl);
        let fl = self.cpu.hl > 0x7FFF;
        self.cpu.set_fc(fl);
        self.cpu.hl = self.cpu.hl + self.cpu.hl;
        self.cpu.set_fn(false);
        8
    }

    // 0x2A LD A,(HL+)
    pub fn op_2a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read_data(self.cpu.hl as isize);
        self.cpu.set_a(v);
        self.cpu.hl = self.cpu.hl + 1;
        8
    }

    // 0x2B DEC HL
    pub fn op_2b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.oam_bug_if(self.cpu.hl, obIdu);
        self.cpu.hl = self.cpu.hl - 1;
        8
    }

    // 0x2C INC L
    pub fn op_2c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        let nv = self.cpu.cpu_inc8(v);
        self.cpu.set_l(nv);
        4
    }

    // 0x2D DEC L
    pub fn op_2d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        let nv = self.cpu.cpu_dec8(v);
        self.cpu.set_l(nv);
        4
    }

    // 0x2E LD L,u8
    pub fn op_2e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.set_l(v);
        self.cpu.cpu_inc_pc();
        8
    }

    // 0x2F CPL
    pub fn op_2f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = !self.cpu.a();
        self.cpu.set_a(v);
        self.cpu.set_fn(true);
        self.cpu.set_fh(true);
        4
    }

    // 0x30 JR NC,i8
    pub fn op_30(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let offset = self.mem_read(self.cpu.pc as isize) as i8;
        self.cpu.cpu_inc_pc();
        if !self.cpu.fc() {
            self.cpu.wl_jr_back(offset);
            self.cpu.pc = (self.cpu.pc as isize + offset as isize) as u16;
            return 12;
        }
        8
    }

    // 0x31 LD SP,u16
    pub fn op_31(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.sp = self.cpu_read_u16();
        12
    }

    // 0x32 LD (HL-),A
    pub fn op_32(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.mem_write(self.cpu.hl as isize, self.cpu.a());
        self.cpu.hl = self.cpu.hl - 1;
        8
    }

    // 0x33 INC SP
    pub fn op_33(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.oam_bug_if(self.cpu.sp, obIdu);
        self.cpu.sp = self.cpu.sp + 1;
        8
    }

    // 0x34 INC (HL)
    pub fn op_34(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        let nv = self.cpu.cpu_inc8(v);
        self.set_cpu_memory_at_hl(nv);
        12
    }

    // 0x35 DEC (HL)
    pub fn op_35(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        let nv = self.cpu.cpu_dec8(v);
        self.set_cpu_memory_at_hl(nv);
        12
    }

    // 0x36 LD (HL),u8
    pub fn op_36(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.set_cpu_memory_at_hl(v);
        12
    }

    // 0x37 SCF
    pub fn op_37(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.set_fc(true);
        self.cpu.set_fn(false);
        self.cpu.set_fh(false);
        4
    }

    // 0x38 JR C,i8
    pub fn op_38(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let offset = self.mem_read(self.cpu.pc as isize) as i8;
        self.cpu.cpu_inc_pc();
        if self.cpu.fc() {
            self.cpu.wl_jr_back(offset);
            self.cpu.pc = (self.cpu.pc as isize + offset as isize) as u16;
            return 12;
        }
        8
    }

    // 0x39 ADD HL,SP
    pub fn op_39(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.sp;
        self.cpu.cpu_add_hl(v);
        8
    }

    // 0x3A LD A,(HL-)
    pub fn op_3a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read_data(self.cpu.hl as isize);
        self.cpu.set_a(v);
        self.cpu.hl = self.cpu.hl - 1;
        8
    }

    // 0x3B DEC SP
    pub fn op_3b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.oam_bug_if(self.cpu.sp, obIdu);
        self.cpu.sp = self.cpu.sp - 1;
        8
    }

    // 0x3C INC A
    pub fn op_3c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        let nv = self.cpu.cpu_inc8(v);
        self.cpu.set_a(nv);
        4
    }

    // 0x3D DEC A
    pub fn op_3d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        let nv = self.cpu.cpu_dec8(v);
        self.cpu.set_a(nv);
        4
    }

    // 0x3E LD A,u8
    pub fn op_3e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.set_a(v);
        self.cpu.cpu_inc_pc();
        8
    }

    // 0x3F CCF
    pub fn op_3f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = !self.cpu.fc();
        self.cpu.set_fc(v);
        self.cpu.set_fn(false);
        self.cpu.set_fh(false);
        4
    }

    // 0x40 LD B,B
    pub fn op_40(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.set_b(v);
        #[cfg(feature = "test_harness")]
        {
            if self.test_output.is_some() {
                if self.cpu.b() == 3
                    && self.cpu.c() == 5
                    && self.cpu.d() == 8
                    && self.cpu.e() == 13
                    && self.cpu.h() == 21
                    && self.cpu.l() == 34
                {
                    self.test_output.as_mut().unwrap().mooneye_result = 0;
                    self.test_output.as_mut().unwrap().finished = true;
                } else if self.cpu.b() == 0x42
                    && self.cpu.c() == 0x42
                    && self.cpu.d() == 0x42
                    && self.cpu.e() == 0x42
                    && self.cpu.h() == 0x42
                    && self.cpu.l() == 0x42
                {
                    self.test_output.as_mut().unwrap().mooneye_result = 1;
                    self.test_output.as_mut().unwrap().finished = true;
                } else if self.test_output.as_ref().unwrap().bb_breakpoint {
                    self.test_output.as_mut().unwrap().mooneye_result = 1;
                    self.test_output.as_mut().unwrap().finished = true;
                }
            }
        }
        4
    }

    // 0x41 LD B,C
    pub fn op_41(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.set_b(v);
        4
    }

    // 0x42 LD B,D
    pub fn op_42(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.set_b(v);
        4
    }

    // 0x43 LD B,E
    pub fn op_43(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.set_b(v);
        4
    }

    // 0x44 LD B,H
    pub fn op_44(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.set_b(v);
        4
    }

    // 0x45 LD B,L
    pub fn op_45(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.set_b(v);
        4
    }

    // 0x46 LD B,(HL)
    pub fn op_46(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.set_b(v);
        8
    }

    // 0x47 LD B,A
    pub fn op_47(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.set_b(v);
        4
    }

    // 0x48 LD C,B
    pub fn op_48(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.set_c(v);
        4
    }

    // 0x49 LD C,C
    pub fn op_49(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.set_c(v);
        4
    }

    // 0x4A LD C,D
    pub fn op_4a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.set_c(v);
        4
    }

    // 0x4B LD C,E
    pub fn op_4b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.set_c(v);
        4
    }

    // 0x4C LD C,H
    pub fn op_4c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.set_c(v);
        4
    }

    // 0x4D LD C,L
    pub fn op_4d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.set_c(v);
        4
    }

    // 0x4E LD C,(HL)
    pub fn op_4e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.set_c(v);
        8
    }

    // 0x4F LD C,A
    pub fn op_4f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.set_c(v);
        4
    }

    // 0x50 LD D,B
    pub fn op_50(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.set_d(v);
        4
    }

    // 0x51 LD D,C
    pub fn op_51(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.set_d(v);
        4
    }

    // 0x52 LD D,D
    pub fn op_52(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.set_d(v);
        4
    }

    // 0x53 LD D,E
    pub fn op_53(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.set_d(v);
        4
    }

    // 0x54 LD D,H
    pub fn op_54(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.set_d(v);
        4
    }

    // 0x55 LD D,L
    pub fn op_55(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.set_d(v);
        4
    }

    // 0x56 LD D,(HL)
    pub fn op_56(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.set_d(v);
        8
    }

    // 0x57 LD D,A
    pub fn op_57(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.set_d(v);
        4
    }

    // 0x58 LD E,B
    pub fn op_58(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.set_e(v);
        4
    }

    // 0x59 LD E,C
    pub fn op_59(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.set_e(v);
        4
    }

    // 0x5A LD E,D
    pub fn op_5a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.set_e(v);
        4
    }

    // 0x5B LD E,E
    pub fn op_5b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.set_e(v);
        4
    }

    // 0x5C LD E,H
    pub fn op_5c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.set_e(v);
        4
    }

    // 0x5D LD E,L
    pub fn op_5d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.set_e(v);
        4
    }

    // 0x5E LD E,(HL)
    pub fn op_5e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.set_e(v);
        8
    }

    // 0x5F LD E,A
    pub fn op_5f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.set_e(v);
        4
    }

    // 0x60 LD H,B
    pub fn op_60(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.set_h(v);
        4
    }

    // 0x61 LD H,C
    pub fn op_61(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.set_h(v);
        4
    }

    // 0x62 LD H,D
    pub fn op_62(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.set_h(v);
        4
    }

    // 0x63 LD H,E
    pub fn op_63(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.set_h(v);
        4
    }

    // 0x64 LD H,H
    pub fn op_64(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.set_h(v);
        4
    }

    // 0x65 LD H,L
    pub fn op_65(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.set_h(v);
        4
    }

    // 0x66 LD H,(HL)
    pub fn op_66(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.set_h(v);
        8
    }

    // 0x67 LD H,A
    pub fn op_67(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.set_h(v);
        4
    }

    // 0x68 LD L,B
    pub fn op_68(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.set_l(v);
        4
    }

    // 0x69 LD L,C
    pub fn op_69(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.set_l(v);
        4
    }

    // 0x6A LD L,D
    pub fn op_6a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.set_l(v);
        4
    }

    // 0x6B LD L,E
    pub fn op_6b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.set_l(v);
        4
    }

    // 0x6C LD L,H
    pub fn op_6c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.set_l(v);
        4
    }

    // 0x6D LD L,L
    pub fn op_6d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.set_l(v);
        4
    }

    // 0x6E LD L,(HL)
    pub fn op_6e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.set_l(v);
        8
    }

    // 0x6F LD L,A
    pub fn op_6f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.set_l(v);
        4
    }

    // 0x70 LD (HL),B
    pub fn op_70(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.set_cpu_memory_at_hl(self.cpu.b());
        8
    }

    // 0x71 LD (HL),C
    pub fn op_71(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.set_cpu_memory_at_hl(self.cpu.c());
        8
    }

    // 0x72 LD (HL),D
    pub fn op_72(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.set_cpu_memory_at_hl(self.cpu.d());
        8
    }

    // 0x73 LD (HL),E
    pub fn op_73(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.set_cpu_memory_at_hl(self.cpu.e());
        8
    }

    // 0x74 LD (HL),H
    pub fn op_74(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.set_cpu_memory_at_hl(self.cpu.h());
        8
    }

    // 0x75 LD (HL),L
    pub fn op_75(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.set_cpu_memory_at_hl(self.cpu.l());
        8
    }

    // 0x76 HALT
    pub fn op_76(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_halt();
        4
    }

    // 0x77 LD (HL),A
    pub fn op_77(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.set_cpu_memory_at_hl(self.cpu.a());
        8
    }

    // 0x78 LD A,B
    pub fn op_78(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.set_a(v);
        4
    }

    // 0x79 LD A,C
    pub fn op_79(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.set_a(v);
        4
    }

    // 0x7A LD A,D
    pub fn op_7a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.set_a(v);
        4
    }

    // 0x7B LD A,E
    pub fn op_7b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.set_a(v);
        4
    }

    // 0x7C LD A,H
    pub fn op_7c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.set_a(v);
        4
    }

    // 0x7D LD A,L
    pub fn op_7d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.set_a(v);
        4
    }

    // 0x7E LD A,(HL)
    pub fn op_7e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.set_a(v);
        8
    }

    // 0x7F LD A,A
    pub fn op_7f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.set_a(v);
        4
    }

    // 0x80 ADD A,B
    pub fn op_80(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.cpu_add_a(v, false);
        4
    }

    // 0x81 ADD A,C
    pub fn op_81(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.cpu_add_a(v, false);
        4
    }

    // 0x82 ADD A,D
    pub fn op_82(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.cpu_add_a(v, false);
        4
    }

    // 0x83 ADD A,E
    pub fn op_83(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.cpu_add_a(v, false);
        4
    }

    // 0x84 ADD A,H
    pub fn op_84(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.cpu_add_a(v, false);
        4
    }

    // 0x85 ADD A,L
    pub fn op_85(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.cpu_add_a(v, false);
        4
    }

    // 0x86 ADD A,(HL)
    pub fn op_86(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.cpu_add_a(v, false);
        8
    }

    // 0x87 ADD A,A
    pub fn op_87(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.cpu_add_a(v, false);
        4
    }

    // 0x88 ADC A,B
    pub fn op_88(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.cpu_add_a(v, true);
        4
    }

    // 0x89 ADC A,C
    pub fn op_89(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.cpu_add_a(v, true);
        4
    }

    // 0x8A ADC A,D
    pub fn op_8a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.cpu_add_a(v, true);
        4
    }

    // 0x8B ADC A,E
    pub fn op_8b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.cpu_add_a(v, true);
        4
    }

    // 0x8C ADC A,H
    pub fn op_8c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.cpu_add_a(v, true);
        4
    }

    // 0x8D ADC A,L
    pub fn op_8d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.cpu_add_a(v, true);
        4
    }

    // 0x8E ADC A,(HL)
    pub fn op_8e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.cpu_add_a(v, true);
        8
    }

    // 0x8F ADC A,A
    pub fn op_8f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.cpu_add_a(v, true);
        4
    }

    // 0x90 SUB A,B
    pub fn op_90(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.cpu_sub_a(v, false);
        4
    }

    // 0x91 SUB A,C
    pub fn op_91(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.cpu_sub_a(v, false);
        4
    }

    // 0x92 SUB A,D
    pub fn op_92(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.cpu_sub_a(v, false);
        4
    }

    // 0x93 SUB A,E
    pub fn op_93(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.cpu_sub_a(v, false);
        4
    }

    // 0x94 SUB A,H
    pub fn op_94(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.cpu_sub_a(v, false);
        4
    }

    // 0x95 SUB A,L
    pub fn op_95(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.cpu_sub_a(v, false);
        4
    }

    // 0x96 SUB A,(HL)
    pub fn op_96(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.cpu_sub_a(v, false);
        8
    }

    // 0x97 SUB A,A
    pub fn op_97(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.cpu_sub_a(v, false);
        4
    }

    // 0x98 SBC A,B
    pub fn op_98(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.cpu_sub_a(v, true);
        4
    }

    // 0x99 SBC A,C
    pub fn op_99(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.cpu_sub_a(v, true);
        4
    }

    // 0x9A SBC A,D
    pub fn op_9a(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.cpu_sub_a(v, true);
        4
    }

    // 0x9B SBC A,E
    pub fn op_9b(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.cpu_sub_a(v, true);
        4
    }

    // 0x9C SBC A,H
    pub fn op_9c(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.cpu_sub_a(v, true);
        4
    }

    // 0x9D SBC A,L
    pub fn op_9d(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.cpu_sub_a(v, true);
        4
    }

    // 0x9E SBC A,(HL)
    pub fn op_9e(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.cpu_sub_a(v, true);
        8
    }

    // 0x9F SBC A,A
    pub fn op_9f(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.cpu_sub_a(v, true);
        4
    }

    // 0xA0 AND A,B
    pub fn op_a0(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.cpu_and_a(v);
        4
    }

    // 0xA1 AND A,C
    pub fn op_a1(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.cpu_and_a(v);
        4
    }

    // 0xA2 AND A,D
    pub fn op_a2(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.cpu_and_a(v);
        4
    }

    // 0xA3 AND A,E
    pub fn op_a3(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.cpu_and_a(v);
        4
    }

    // 0xA4 AND A,H
    pub fn op_a4(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.cpu_and_a(v);
        4
    }

    // 0xA5 AND A,L
    pub fn op_a5(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.cpu_and_a(v);
        4
    }

    // 0xA6 AND A,(HL)
    pub fn op_a6(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.cpu_and_a(v);
        8
    }

    // 0xA7 AND A,A
    pub fn op_a7(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.cpu_and_a(v);
        4
    }

    // 0xA8 XOR A,B
    pub fn op_a8(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.cpu_xor_a(v);
        4
    }

    // 0xA9 XOR A,C
    pub fn op_a9(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.cpu_xor_a(v);
        4
    }

    // 0xAA XOR A,D
    pub fn op_aa(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.cpu_xor_a(v);
        4
    }

    // 0xAB XOR A,E
    pub fn op_ab(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.cpu_xor_a(v);
        4
    }

    // 0xAC XOR A,H
    pub fn op_ac(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.cpu_xor_a(v);
        4
    }

    // 0xAD XOR A,L
    pub fn op_ad(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.cpu_xor_a(v);
        4
    }

    // 0xAE XOR A,(HL)
    pub fn op_ae(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.cpu_xor_a(v);
        8
    }

    // 0xAF XOR A,A
    pub fn op_af(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.cpu_xor_a(v);
        4
    }

    // 0xB0 OR A,B
    pub fn op_b0(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.cpu_or_a(v);
        4
    }

    // 0xB1 OR A,C
    pub fn op_b1(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.cpu_or_a(v);
        4
    }

    // 0xB2 OR A,D
    pub fn op_b2(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.cpu_or_a(v);
        4
    }

    // 0xB3 OR A,E
    pub fn op_b3(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.cpu_or_a(v);
        4
    }

    // 0xB4 OR A,H
    pub fn op_b4(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.cpu_or_a(v);
        4
    }

    // 0xB5 OR A,L
    pub fn op_b5(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.cpu_or_a(v);
        4
    }

    // 0xB6 OR A,(HL)
    pub fn op_b6(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.cpu_or_a(v);
        8
    }

    // 0xB7 OR A,A
    pub fn op_b7(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.cpu_or_a(v);
        4
    }

    // 0xB8 CP A,B
    pub fn op_b8(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.b();
        self.cpu.cpu_cp_a(v);
        4
    }

    // 0xB9 CP A,C
    pub fn op_b9(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.c();
        self.cpu.cpu_cp_a(v);
        4
    }

    // 0xBA CP A,D
    pub fn op_ba(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.d();
        self.cpu.cpu_cp_a(v);
        4
    }

    // 0xBB CP A,E
    pub fn op_bb(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.e();
        self.cpu.cpu_cp_a(v);
        4
    }

    // 0xBC CP A,H
    pub fn op_bc(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.h();
        self.cpu.cpu_cp_a(v);
        4
    }

    // 0xBD CP A,L
    pub fn op_bd(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.l();
        self.cpu.cpu_cp_a(v);
        4
    }

    // 0xBE CP A,(HL)
    pub fn op_be(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu_memory_at_hl();
        self.cpu.cpu_cp_a(v);
        8
    }

    // 0xBF CP A,A
    pub fn op_bf(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.cpu.a();
        self.cpu.cpu_cp_a(v);
        4
    }

    // 0xC0 RET NZ
    pub fn op_c0(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        if !self.cpu.fz() {
            self.mem_tick_components(4, true, false);
            self.cpu.pc = self.cpu_pop16();
            return 20;
        }
        8
    }

    // 0xC1 POP BC
    pub fn op_c1(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.bc = self.cpu_pop16();
        12
    }

    // 0xC2 JP NZ,u16
    pub fn op_c2(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        if !self.cpu.fz() {
            self.cpu.wl_jp_back(u16);
            self.cpu.pc = u16;
            return 16;
        }
        12
    }

    // 0xC3 JP u16
    pub fn op_c3(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        self.cpu.wl_jp_back(u16);
        self.cpu.pc = u16;
        16
    }

    // 0xC4 CALL NZ,u16
    pub fn op_c4(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        if !self.cpu.fz() {
            self.cpu_push16(self.cpu.pc);
            self.cpu.pc = u16;
            return 24;
        }
        12
    }

    // 0xC5 PUSH BC
    pub fn op_c5(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.bc);
        16
    }

    // 0xC6 ADD A,u8
    pub fn op_c6(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.cpu.cpu_add_a(v, false);
        8
    }

    // 0xC7 RST 0x00
    pub fn op_c7(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = 0x0000u16;
        16
    }

    // 0xC8 RET Z
    pub fn op_c8(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        if self.cpu.fz() {
            self.mem_tick_components(4, true, false);
            self.cpu.pc = self.cpu_pop16();
            return 20;
        }
        8
    }

    // 0xC9 RET
    pub fn op_c9(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.pc = self.cpu_pop16();
        16
    }

    // 0xCA JP Z,u16
    pub fn op_ca(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        if self.cpu.fz() {
            self.cpu.wl_jp_back(u16);
            self.cpu.pc = u16;
            return 16;
        }
        12
    }

    // 0xCB PREFIX CB
    pub fn op_cb(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let cb_op = self.mem_read(self.cpu.pc as isize);
        CB_PREFIXED[cb_op as usize](self)
    }

    // 0xCC CALL Z,u16
    pub fn op_cc(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        if self.cpu.fz() {
            self.cpu_push16(self.cpu.pc);
            self.cpu.pc = u16;
            return 24;
        }
        12
    }

    // 0xCD CALL u16
    pub fn op_cd(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = u16;
        24
    }

    // 0xCE ADC A,u8
    pub fn op_ce(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.cpu.cpu_add_a(v, true);
        8
    }

    // 0xCF RST 0x08
    pub fn op_cf(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = 0x0008u16;
        16
    }

    // 0xD0 RET NC
    pub fn op_d0(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        if !self.cpu.fc() {
            self.mem_tick_components(4, true, false);
            self.cpu.pc = self.cpu_pop16();
            return 20;
        }
        8
    }

    // 0xD1 POP DE
    pub fn op_d1(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.de = self.cpu_pop16();
        12
    }

    // 0xD2 JP NC,u16
    pub fn op_d2(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        if !self.cpu.fc() {
            self.cpu.wl_jp_back(u16);
            self.cpu.pc = u16;
            return 16;
        }
        12
    }

    // 0xD3 UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_d3(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xD4 CALL NC,u16
    pub fn op_d4(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        if !self.cpu.fc() {
            self.cpu_push16(self.cpu.pc);
            self.cpu.pc = u16;
            return 24;
        }
        12
    }

    // 0xD5 PUSH DE
    pub fn op_d5(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.de);
        16
    }

    // 0xD6 SUB A,u8
    pub fn op_d6(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.cpu.cpu_sub_a(v, false);
        8
    }

    // 0xD7 RST 0x10
    pub fn op_d7(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = 0x0010u16;
        16
    }

    // 0xD8 RET C
    pub fn op_d8(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        if self.cpu.fc() {
            self.mem_tick_components(4, true, false);
            self.cpu.pc = self.cpu_pop16();
            return 20;
        }
        8
    }

    // 0xD9 RETI
    pub fn op_d9(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.ime = true;
        self.cpu.pc = self.cpu_pop16();
        16
    }

    // 0xDA JP C,u16
    pub fn op_da(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        if self.cpu.fc() {
            self.cpu.wl_jp_back(u16);
            self.cpu.pc = u16;
            return 16;
        }
        12
    }

    // 0xDB UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_db(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xDC CALL C,u16
    pub fn op_dc(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        if self.cpu.fc() {
            self.cpu_push16(self.cpu.pc);
            self.cpu.pc = u16;
            return 24;
        }
        12
    }

    // 0xDD UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_dd(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xDE SBC A,u8
    pub fn op_de(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.cpu.cpu_sub_a(v, true);
        8
    }

    // 0xDF RST 0x18
    pub fn op_df(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = 0x0018u16;
        16
    }

    // 0xE0 LD (0xFF00+u8),A
    pub fn op_e0(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let offset = self.mem_read(self.cpu.pc as isize) as u16;
        self.cpu.cpu_inc_pc();
        self.mem_write((0xFF00u16 + offset) as isize, self.cpu.a());
        12
    }

    // 0xE1 POP HL
    pub fn op_e1(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.hl = self.cpu_pop16();
        12
    }

    // 0xE2 LD (0xFF00+C),A
    pub fn op_e2(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.mem_write((0xFF00u16 + self.cpu.c() as u16) as isize, self.cpu.a());
        8
    }

    // 0xE3 UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_e3(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xE4 UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_e4(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xE5 PUSH HL
    pub fn op_e5(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.hl);
        16
    }

    // 0xE6 AND A,u8
    pub fn op_e6(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.cpu.cpu_and_a(v);
        8
    }

    // 0xE7 RST 0x20
    pub fn op_e7(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = 0x0020u16;
        16
    }

    // 0xE8 ADD SP,i8
    pub fn op_e8(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let raw = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        let offset = raw as i8;
        let r = (self.cpu.sp as isize + offset as isize) as u16;
        let fl = ((self.cpu.sp & 0x000Fu16) + (raw as u16 & 0x000Fu16)) > 0x000Fu16;
        self.cpu.set_fh(fl);
        let fl = ((self.cpu.sp & 0x00FFu16) + (raw as u16 & 0x00FFu16)) > 0x00FFu16;
        self.cpu.set_fc(fl);
        self.cpu.sp = r;
        self.cpu.set_fz(false);
        self.cpu.set_fn(false);
        16
    }

    // 0xE9 JP HL
    pub fn op_e9(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.pc = self.cpu.hl;
        4
    }

    // 0xEA LD (u16),A
    pub fn op_ea(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        self.mem_write(u16 as isize, self.cpu.a());
        16
    }

    // 0xEB UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_eb(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xEC UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_ec(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xED UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_ed(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        #[cfg(feature = "test_harness")]
        {
            if self.test_output.is_some() && self.test_output.as_ref().unwrap().ed_breakpoint {
                if self.cpu.b() == 3
                    && self.cpu.c() == 5
                    && self.cpu.d() == 8
                    && self.cpu.e() == 13
                    && self.cpu.h() == 21
                    && self.cpu.l() == 34
                {
                    self.test_output.as_mut().unwrap().mooneye_result = 0;
                } else {
                    self.test_output.as_mut().unwrap().mooneye_result = 1;
                }
                self.test_output.as_mut().unwrap().finished = true;
            }
        }
        self.cpu.cpu_lock();
        4
    }

    // 0xEE XOR A,u8
    pub fn op_ee(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.cpu.cpu_xor_a(v);
        8
    }

    // 0xEF RST 0x28
    pub fn op_ef(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = 0x0028u16;
        16
    }

    // 0xF0 LD A,(0xFF00+u8)
    pub fn op_f0(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let offset = self.mem_read(self.cpu.pc as isize) as u16;
        self.cpu.cpu_inc_pc();
        let v = self.mem_read((0xFF00u16 + offset) as isize);
        self.cpu.set_a(v);
        12
    }

    // 0xF1 POP AF
    pub fn op_f1(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.af = self.cpu_pop16() & 0xFFF0u16;
        12
    }

    // 0xF2 LD A,(0xFF00+C)
    pub fn op_f2(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read((0xFF00u16 + self.cpu.c() as u16) as isize);
        self.cpu.set_a(v);
        8
    }

    // 0xF3 DI
    pub fn op_f3(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.ime = false;
        4
    }

    // 0xF4 UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_f4(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xF5 PUSH AF
    pub fn op_f5(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.af);
        16
    }

    // 0xF6 OR A,u8
    pub fn op_f6(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.cpu.cpu_or_a(v);
        8
    }

    // 0xF7 RST 0x30
    pub fn op_f7(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = 0x0030u16;
        16
    }

    // 0xF8 LD HL,SP+i8
    pub fn op_f8(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let raw = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        let offset = raw as i8;
        let r = (self.cpu.sp as isize + offset as isize) as u16;
        let fl = ((self.cpu.sp & 0x000Fu16) + (raw as u16 & 0x000Fu16)) > 0x000Fu16;
        self.cpu.set_fh(fl);
        let fl = ((self.cpu.sp & 0x00FFu16) + (raw as u16 & 0x00FFu16)) > 0x00FFu16;
        self.cpu.set_fc(fl);
        self.cpu.hl = r;
        self.cpu.set_fz(false);
        self.cpu.set_fn(false);
        12
    }

    // 0xF9 LD SP,HL
    pub fn op_f9(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu.sp = self.cpu.hl;
        8
    }

    // 0xFA LD A,(u16)
    pub fn op_fa(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let u16 = self.cpu_read_u16();
        let v = self.mem_read_data(u16 as isize);
        self.cpu.set_a(v);
        16
    }

    // 0xFB EI (enable interrupts, delayed by one instruction via scheduler)
    pub fn op_fb(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.scheduler.schedule_gb(4, etIME);
        4
    }

    // 0xFC UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_fc(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xFD UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
    pub fn op_fd(&mut self) -> isize {
        self.cpu.cpu_lock();
        4
    }

    // 0xFE CP A,u8
    pub fn op_fe(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        let v = self.mem_read(self.cpu.pc as isize);
        self.cpu.cpu_inc_pc();
        self.cpu.cpu_cp_a(v);
        8
    }

    // 0xFF RST 0x38
    pub fn op_ff(&mut self) -> isize {
        self.cpu.cpu_inc_pc();
        self.cpu_push16(self.cpu.pc);
        self.cpu.pc = 0x0038u16;
        16
    }
}

pub static UNPREFIXED: [fn(&mut Gb) -> isize; 256] = [
    Gb::op_00,
    Gb::op_01,
    Gb::op_02,
    Gb::op_03,
    Gb::op_04,
    Gb::op_05,
    Gb::op_06,
    Gb::op_07,
    Gb::op_08,
    Gb::op_09,
    Gb::op_0a,
    Gb::op_0b,
    Gb::op_0c,
    Gb::op_0d,
    Gb::op_0e,
    Gb::op_0f,
    Gb::op_10,
    Gb::op_11,
    Gb::op_12,
    Gb::op_13,
    Gb::op_14,
    Gb::op_15,
    Gb::op_16,
    Gb::op_17,
    Gb::op_18,
    Gb::op_19,
    Gb::op_1a,
    Gb::op_1b,
    Gb::op_1c,
    Gb::op_1d,
    Gb::op_1e,
    Gb::op_1f,
    Gb::op_20,
    Gb::op_21,
    Gb::op_22,
    Gb::op_23,
    Gb::op_24,
    Gb::op_25,
    Gb::op_26,
    Gb::op_27,
    Gb::op_28,
    Gb::op_29,
    Gb::op_2a,
    Gb::op_2b,
    Gb::op_2c,
    Gb::op_2d,
    Gb::op_2e,
    Gb::op_2f,
    Gb::op_30,
    Gb::op_31,
    Gb::op_32,
    Gb::op_33,
    Gb::op_34,
    Gb::op_35,
    Gb::op_36,
    Gb::op_37,
    Gb::op_38,
    Gb::op_39,
    Gb::op_3a,
    Gb::op_3b,
    Gb::op_3c,
    Gb::op_3d,
    Gb::op_3e,
    Gb::op_3f,
    Gb::op_40,
    Gb::op_41,
    Gb::op_42,
    Gb::op_43,
    Gb::op_44,
    Gb::op_45,
    Gb::op_46,
    Gb::op_47,
    Gb::op_48,
    Gb::op_49,
    Gb::op_4a,
    Gb::op_4b,
    Gb::op_4c,
    Gb::op_4d,
    Gb::op_4e,
    Gb::op_4f,
    Gb::op_50,
    Gb::op_51,
    Gb::op_52,
    Gb::op_53,
    Gb::op_54,
    Gb::op_55,
    Gb::op_56,
    Gb::op_57,
    Gb::op_58,
    Gb::op_59,
    Gb::op_5a,
    Gb::op_5b,
    Gb::op_5c,
    Gb::op_5d,
    Gb::op_5e,
    Gb::op_5f,
    Gb::op_60,
    Gb::op_61,
    Gb::op_62,
    Gb::op_63,
    Gb::op_64,
    Gb::op_65,
    Gb::op_66,
    Gb::op_67,
    Gb::op_68,
    Gb::op_69,
    Gb::op_6a,
    Gb::op_6b,
    Gb::op_6c,
    Gb::op_6d,
    Gb::op_6e,
    Gb::op_6f,
    Gb::op_70,
    Gb::op_71,
    Gb::op_72,
    Gb::op_73,
    Gb::op_74,
    Gb::op_75,
    Gb::op_76,
    Gb::op_77,
    Gb::op_78,
    Gb::op_79,
    Gb::op_7a,
    Gb::op_7b,
    Gb::op_7c,
    Gb::op_7d,
    Gb::op_7e,
    Gb::op_7f,
    Gb::op_80,
    Gb::op_81,
    Gb::op_82,
    Gb::op_83,
    Gb::op_84,
    Gb::op_85,
    Gb::op_86,
    Gb::op_87,
    Gb::op_88,
    Gb::op_89,
    Gb::op_8a,
    Gb::op_8b,
    Gb::op_8c,
    Gb::op_8d,
    Gb::op_8e,
    Gb::op_8f,
    Gb::op_90,
    Gb::op_91,
    Gb::op_92,
    Gb::op_93,
    Gb::op_94,
    Gb::op_95,
    Gb::op_96,
    Gb::op_97,
    Gb::op_98,
    Gb::op_99,
    Gb::op_9a,
    Gb::op_9b,
    Gb::op_9c,
    Gb::op_9d,
    Gb::op_9e,
    Gb::op_9f,
    Gb::op_a0,
    Gb::op_a1,
    Gb::op_a2,
    Gb::op_a3,
    Gb::op_a4,
    Gb::op_a5,
    Gb::op_a6,
    Gb::op_a7,
    Gb::op_a8,
    Gb::op_a9,
    Gb::op_aa,
    Gb::op_ab,
    Gb::op_ac,
    Gb::op_ad,
    Gb::op_ae,
    Gb::op_af,
    Gb::op_b0,
    Gb::op_b1,
    Gb::op_b2,
    Gb::op_b3,
    Gb::op_b4,
    Gb::op_b5,
    Gb::op_b6,
    Gb::op_b7,
    Gb::op_b8,
    Gb::op_b9,
    Gb::op_ba,
    Gb::op_bb,
    Gb::op_bc,
    Gb::op_bd,
    Gb::op_be,
    Gb::op_bf,
    Gb::op_c0,
    Gb::op_c1,
    Gb::op_c2,
    Gb::op_c3,
    Gb::op_c4,
    Gb::op_c5,
    Gb::op_c6,
    Gb::op_c7,
    Gb::op_c8,
    Gb::op_c9,
    Gb::op_ca,
    Gb::op_cb,
    Gb::op_cc,
    Gb::op_cd,
    Gb::op_ce,
    Gb::op_cf,
    Gb::op_d0,
    Gb::op_d1,
    Gb::op_d2,
    Gb::op_d3,
    Gb::op_d4,
    Gb::op_d5,
    Gb::op_d6,
    Gb::op_d7,
    Gb::op_d8,
    Gb::op_d9,
    Gb::op_da,
    Gb::op_db,
    Gb::op_dc,
    Gb::op_dd,
    Gb::op_de,
    Gb::op_df,
    Gb::op_e0,
    Gb::op_e1,
    Gb::op_e2,
    Gb::op_e3,
    Gb::op_e4,
    Gb::op_e5,
    Gb::op_e6,
    Gb::op_e7,
    Gb::op_e8,
    Gb::op_e9,
    Gb::op_ea,
    Gb::op_eb,
    Gb::op_ec,
    Gb::op_ed,
    Gb::op_ee,
    Gb::op_ef,
    Gb::op_f0,
    Gb::op_f1,
    Gb::op_f2,
    Gb::op_f3,
    Gb::op_f4,
    Gb::op_f5,
    Gb::op_f6,
    Gb::op_f7,
    Gb::op_f8,
    Gb::op_f9,
    Gb::op_fa,
    Gb::op_fb,
    Gb::op_fc,
    Gb::op_fd,
    Gb::op_fe,
    Gb::op_ff,
];
