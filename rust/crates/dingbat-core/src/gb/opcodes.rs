use super::*;

// Helper procs

#[inline]
pub fn cpu_add_a(cpu: &mut GbCpu, val: u8, with_carry: bool) {
    let carry = if with_carry && fc(cpu) { 1u8 } else { 0u8 };
    let result16 = a(cpu) as u16 + val as u16 + carry as u16;
    set_fh(cpu, (a(cpu) & 0x0F) + (val & 0x0F) + carry > 0x0F);
    set_fc(cpu, result16 > 0xFF);
    set_a(cpu, (result16 & 0xFF) as u8);
    set_fz(cpu, a(cpu) == 0);
    set_fn(cpu, false);
}

#[inline]
pub fn cpu_sub_a(cpu: &mut GbCpu, val: u8, with_carry: bool) {
    let carry = if with_carry && fc(cpu) { 1u8 } else { 0u8 };
    let result_i = a(cpu) as isize - val as isize - carry as isize;
    set_fh(cpu, (a(cpu) & 0x0F) < (val & 0x0F) + carry);
    set_fc(cpu, result_i < 0);
    set_a(cpu, (result_i & 0xFF) as u8);
    set_fz(cpu, a(cpu) == 0);
    set_fn(cpu, true);
}

#[inline]
pub fn cpu_and_a(cpu: &mut GbCpu, val: u8) {
    let v = a(cpu) & val;
    set_a(cpu, v);
    set_fz(cpu, a(cpu) == 0);
    set_fn(cpu, false);
    set_fh(cpu, true);
    set_fc(cpu, false);
}

#[inline]
pub fn cpu_xor_a(cpu: &mut GbCpu, val: u8) {
    let v = a(cpu) ^ val;
    set_a(cpu, v);
    set_fz(cpu, a(cpu) == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    set_fc(cpu, false);
}

#[inline]
pub fn cpu_or_a(cpu: &mut GbCpu, val: u8) {
    let v = a(cpu) | val;
    set_a(cpu, v);
    set_fz(cpu, a(cpu) == 0);
    set_fn(cpu, false);
    set_fh(cpu, false);
    set_fc(cpu, false);
}

#[inline]
pub fn cpu_cp_a(cpu: &mut GbCpu, val: u8) {
    set_fz(cpu, a(cpu) == val);
    set_fh(cpu, (a(cpu) & 0x0F) < (val & 0x0F));
    set_fc(cpu, a(cpu) < val);
    set_fn(cpu, true);
}

#[inline]
pub fn cpu_inc8(cpu: &mut GbCpu, val: u8) -> u8 {
    set_fh(cpu, (val & 0x0F) == 0x0F);
    let result = val + 1;
    set_fz(cpu, result == 0);
    set_fn(cpu, false);
    result
}

#[inline]
pub fn cpu_dec8(cpu: &mut GbCpu, val: u8) -> u8 {
    let result = val - 1;
    set_fz(cpu, result == 0);
    set_fh(cpu, (result & 0x0F) == 0x0F);
    set_fn(cpu, true);
    result
}

#[inline]
pub fn cpu_add_hl(cpu: &mut GbCpu, val: u16) {
    set_fh(cpu, ((cpu.hl & 0x0FFF) as u32 + (val & 0x0FFF) as u32) > 0x0FFF);
    let old = cpu.hl;
    cpu.hl = cpu.hl + val;
    set_fc(cpu, cpu.hl < old);
    set_fn(cpu, false);
}

#[inline]
pub fn cpu_push16(gb: &mut Gb, val: u16) {
    // SP steps one at a time so each OAM-bug check sees that M-cycle's value.
    oam_bug_if(gb, gb.cpu.sp, obIdu);
    mem_tick_components(gb, 4, true, false);
    gb.cpu.sp = gb.cpu.sp - 1;
    mem_write(gb, gb.cpu.sp as isize, (val >> 8) as u8);
    gb.cpu.sp = gb.cpu.sp - 1;
    mem_write(gb, gb.cpu.sp as isize, (val & 0xFF) as u8);
}

#[inline]
pub fn cpu_pop16(gb: &mut Gb) -> u16 {
    let lo = mem_read_data(gb, gb.cpu.sp as isize);
    let hi_addr = gb.cpu.sp + 1u16;
    let hi = mem_read_data(gb, hi_addr as isize);
    gb.cpu.sp = gb.cpu.sp + 2;
    (lo as u16) | ((hi as u16) << 8)
}

// Little-endian u16 at PC; PC advances by two.
#[inline]
pub fn cpu_read_u16(gb: &mut Gb) -> u16 {
    let lo = mem_read(gb, gb.cpu.pc as isize) as u16;
    cpu_inc_pc(&mut gb.cpu);
    let hi = mem_read(gb, gb.cpu.pc as isize) as u16;
    cpu_inc_pc(&mut gb.cpu);
    (hi << 8) | lo
}

// A taken backward branch marks a candidate idle-loop head for the next
// fetch (GB_IDLE_SKIP, cpu.rs). `cpu.pc` is past the branch here.
#[inline(always)]
pub fn wl_jr_back(cpu: &mut GbCpu, offset: i8) {
    if GB_IDLE_SKIP != 0 {
        if offset <= -2i8 {
            cpu.wl_edge = true;
            cpu.wl_from = cpu.pc - 2;
        }
    }
}

#[inline(always)]
pub fn wl_jp_back(cpu: &mut GbCpu, target: u16) {
    if GB_IDLE_SKIP != 0 {
        if target <= cpu.pc - 3 {
            cpu.wl_edge = true;
            cpu.wl_from = cpu.pc - 3;
        }
    }
}

// Dispatch table: Nim's `var UNPREFIXED` of 256 anonymous procs, as named
// fns `op_00`..`op_ff`. Nim never reassigns an entry, so it is a `static`.

// 0x00 NOP
pub fn op_00(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    4
}

// 0x01 LD BC,u16
pub fn op_01(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.bc = cpu_read_u16(gb);
    12
}

// 0x02 LD (BC),A
pub fn op_02(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    mem_write(gb, gb.cpu.bc as isize, a(&gb.cpu));
    8
}

// 0x03 INC BC
pub fn op_03(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    oam_bug_if(gb, gb.cpu.bc, obIdu);
    gb.cpu.bc = gb.cpu.bc + 1;
    8
}

// 0x04 INC B
pub fn op_04(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    let nv = cpu_inc8(&mut gb.cpu, v);
    set_b(&mut gb.cpu, nv);
    4
}

// 0x05 DEC B
pub fn op_05(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    let nv = cpu_dec8(&mut gb.cpu, v);
    set_b(&mut gb.cpu, nv);
    4
}

// 0x06 LD B,u8
pub fn op_06(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    set_b(&mut gb.cpu, v);
    cpu_inc_pc(&mut gb.cpu);
    8
}

// 0x07 RLCA
pub fn op_07(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = (a(&gb.cpu) << 1) | (a(&gb.cpu) >> 7);
    set_a(&mut gb.cpu, v);
    let fl = (a(&gb.cpu) & 0x01) != 0;
    set_fc(&mut gb.cpu, fl);
    set_fz(&mut gb.cpu, false);
    set_fn(&mut gb.cpu, false);
    set_fh(&mut gb.cpu, false);
    4
}

// 0x08 LD (u16),SP
pub fn op_08(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    mem_write_word(gb, u16 as isize, gb.cpu.sp);
    20
}

// 0x09 ADD HL,BC
pub fn op_09(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = gb.cpu.bc;
    cpu_add_hl(&mut gb.cpu, v);
    8
}

// 0x0A LD A,(BC)
pub fn op_0a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read_data(gb, gb.cpu.bc as isize);
    set_a(&mut gb.cpu, v);
    8
}

// 0x0B DEC BC
pub fn op_0b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    oam_bug_if(gb, gb.cpu.bc, obIdu);
    gb.cpu.bc = gb.cpu.bc - 1;
    8
}

// 0x0C INC C
pub fn op_0c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    let nv = cpu_inc8(&mut gb.cpu, v);
    set_c(&mut gb.cpu, nv);
    4
}

// 0x0D DEC C
pub fn op_0d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    let nv = cpu_dec8(&mut gb.cpu, v);
    set_c(&mut gb.cpu, nv);
    4
}

// 0x0E LD C,u8
pub fn op_0e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    set_c(&mut gb.cpu, v);
    cpu_inc_pc(&mut gb.cpu);
    8
}

// 0x0F RRCA
pub fn op_0f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let fl = (a(&gb.cpu) & 0x01) != 0;
    set_fc(&mut gb.cpu, fl);
    let v = (a(&gb.cpu) >> 1) | (a(&gb.cpu) << 7);
    set_a(&mut gb.cpu, v);
    set_fz(&mut gb.cpu, false);
    set_fn(&mut gb.cpu, false);
    set_fh(&mut gb.cpu, false);
    4
}

// 0x10 STOP
pub fn op_10(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    if stop_instr(gb) {
        cpu_inc_pc(&mut gb.cpu);
    }
    if HDMA_HALT_REQ != 0 {
        if gb.hdma_latch_run {
            return cpu_latched_op(gb);
        }
    }
    4
}

// 0x11 LD DE,u16
pub fn op_11(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.de = cpu_read_u16(gb);
    12
}

// 0x12 LD (DE),A
pub fn op_12(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    mem_write(gb, gb.cpu.de as isize, a(&gb.cpu));
    8
}

// 0x13 INC DE
pub fn op_13(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    oam_bug_if(gb, gb.cpu.de, obIdu);
    gb.cpu.de = gb.cpu.de + 1;
    8
}

// 0x14 INC D
pub fn op_14(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    let nv = cpu_inc8(&mut gb.cpu, v);
    set_d(&mut gb.cpu, nv);
    4
}

// 0x15 DEC D
pub fn op_15(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    let nv = cpu_dec8(&mut gb.cpu, v);
    set_d(&mut gb.cpu, nv);
    4
}

// 0x16 LD D,u8
pub fn op_16(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    set_d(&mut gb.cpu, v);
    cpu_inc_pc(&mut gb.cpu);
    8
}

// 0x17 RLA
pub fn op_17(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let old_carry = fc(&gb.cpu);
    let fl = (a(&gb.cpu) & 0x80) != 0;
    set_fc(&mut gb.cpu, fl);
    let v = (a(&gb.cpu) << 1) | (if old_carry { 0x01u8 } else { 0x00u8 });
    set_a(&mut gb.cpu, v);
    set_fz(&mut gb.cpu, false);
    set_fn(&mut gb.cpu, false);
    set_fh(&mut gb.cpu, false);
    4
}

// 0x18 JR i8
pub fn op_18(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let offset = mem_read(gb, gb.cpu.pc as isize) as i8;
    cpu_inc_pc(&mut gb.cpu);
    wl_jr_back(&mut gb.cpu, offset);
    gb.cpu.pc = (gb.cpu.pc as isize + offset as isize) as u16;
    12
}

// 0x19 ADD HL,DE
pub fn op_19(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = gb.cpu.de;
    cpu_add_hl(&mut gb.cpu, v);
    8
}

// 0x1A LD A,(DE)
pub fn op_1a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read_data(gb, gb.cpu.de as isize);
    set_a(&mut gb.cpu, v);
    8
}

// 0x1B DEC DE
pub fn op_1b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    oam_bug_if(gb, gb.cpu.de, obIdu);
    gb.cpu.de = gb.cpu.de - 1;
    8
}

// 0x1C INC E
pub fn op_1c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    let nv = cpu_inc8(&mut gb.cpu, v);
    set_e(&mut gb.cpu, nv);
    4
}

// 0x1D DEC E
pub fn op_1d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    let nv = cpu_dec8(&mut gb.cpu, v);
    set_e(&mut gb.cpu, nv);
    4
}

// 0x1E LD E,u8
pub fn op_1e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    set_e(&mut gb.cpu, v);
    cpu_inc_pc(&mut gb.cpu);
    8
}

// 0x1F RRA
pub fn op_1f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let old_carry = fc(&gb.cpu);
    let fl = (a(&gb.cpu) & 0x01) != 0;
    set_fc(&mut gb.cpu, fl);
    let v = (a(&gb.cpu) >> 1) | (if old_carry { 0x80u8 } else { 0x00u8 });
    set_a(&mut gb.cpu, v);
    set_fz(&mut gb.cpu, false);
    set_fn(&mut gb.cpu, false);
    set_fh(&mut gb.cpu, false);
    4
}

// 0x20 JR NZ,i8
pub fn op_20(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let offset = mem_read(gb, gb.cpu.pc as isize) as i8;
    cpu_inc_pc(&mut gb.cpu);
    if !fz(&gb.cpu) {
        wl_jr_back(&mut gb.cpu, offset);
        gb.cpu.pc = (gb.cpu.pc as isize + offset as isize) as u16;
        return 12;
    }
    8
}

// 0x21 LD HL,u16
pub fn op_21(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.hl = cpu_read_u16(gb);
    12
}

// 0x22 LD (HL+),A
pub fn op_22(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    mem_write(gb, gb.cpu.hl as isize, a(&gb.cpu));
    gb.cpu.hl = gb.cpu.hl + 1;
    8
}

// 0x23 INC HL
pub fn op_23(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    oam_bug_if(gb, gb.cpu.hl, obIdu);
    gb.cpu.hl = gb.cpu.hl + 1;
    8
}

// 0x24 INC H
pub fn op_24(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    let nv = cpu_inc8(&mut gb.cpu, v);
    set_h(&mut gb.cpu, nv);
    4
}

// 0x25 DEC H
pub fn op_25(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    let nv = cpu_dec8(&mut gb.cpu, v);
    set_h(&mut gb.cpu, nv);
    4
}

// 0x26 LD H,u8
pub fn op_26(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    set_h(&mut gb.cpu, v);
    cpu_inc_pc(&mut gb.cpu);
    8
}

// 0x27 DAA
pub fn op_27(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    if !fn_(&gb.cpu) {
        if fc(&gb.cpu) || a(&gb.cpu) > 0x99 {
            let v = a(&gb.cpu) + 0x60;
            set_a(&mut gb.cpu, v);
            set_fc(&mut gb.cpu, true);
        }
        if fh(&gb.cpu) || (a(&gb.cpu) & 0x0F) > 0x09 {
            let v = a(&gb.cpu) + 0x06;
            set_a(&mut gb.cpu, v);
        }
    } else {
        if fc(&gb.cpu) {
            let v = a(&gb.cpu) - 0x60;
            set_a(&mut gb.cpu, v);
        }
        if fh(&gb.cpu) {
            let v = a(&gb.cpu) - 0x06;
            set_a(&mut gb.cpu, v);
        }
    }
    let fl = a(&gb.cpu) == 0;
    set_fz(&mut gb.cpu, fl);
    set_fh(&mut gb.cpu, false);
    4
}

// 0x28 JR Z,i8
pub fn op_28(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let offset = mem_read(gb, gb.cpu.pc as isize) as i8;
    cpu_inc_pc(&mut gb.cpu);
    if fz(&gb.cpu) {
        wl_jr_back(&mut gb.cpu, offset);
        gb.cpu.pc = (gb.cpu.pc as isize + offset as isize) as u16;
        return 12;
    }
    8
}

// 0x29 ADD HL,HL
pub fn op_29(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let fl = ((gb.cpu.hl & 0x0FFF) as u32 + (gb.cpu.hl & 0x0FFF) as u32) > 0x0FFF;
    set_fh(&mut gb.cpu, fl);
    let fl = gb.cpu.hl > 0x7FFF;
    set_fc(&mut gb.cpu, fl);
    gb.cpu.hl = gb.cpu.hl + gb.cpu.hl;
    set_fn(&mut gb.cpu, false);
    8
}

// 0x2A LD A,(HL+)
pub fn op_2a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read_data(gb, gb.cpu.hl as isize);
    set_a(&mut gb.cpu, v);
    gb.cpu.hl = gb.cpu.hl + 1;
    8
}

// 0x2B DEC HL
pub fn op_2b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    oam_bug_if(gb, gb.cpu.hl, obIdu);
    gb.cpu.hl = gb.cpu.hl - 1;
    8
}

// 0x2C INC L
pub fn op_2c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    let nv = cpu_inc8(&mut gb.cpu, v);
    set_l(&mut gb.cpu, nv);
    4
}

// 0x2D DEC L
pub fn op_2d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    let nv = cpu_dec8(&mut gb.cpu, v);
    set_l(&mut gb.cpu, nv);
    4
}

// 0x2E LD L,u8
pub fn op_2e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    set_l(&mut gb.cpu, v);
    cpu_inc_pc(&mut gb.cpu);
    8
}

// 0x2F CPL
pub fn op_2f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = !a(&gb.cpu);
    set_a(&mut gb.cpu, v);
    set_fn(&mut gb.cpu, true);
    set_fh(&mut gb.cpu, true);
    4
}

// 0x30 JR NC,i8
pub fn op_30(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let offset = mem_read(gb, gb.cpu.pc as isize) as i8;
    cpu_inc_pc(&mut gb.cpu);
    if !fc(&gb.cpu) {
        wl_jr_back(&mut gb.cpu, offset);
        gb.cpu.pc = (gb.cpu.pc as isize + offset as isize) as u16;
        return 12;
    }
    8
}

// 0x31 LD SP,u16
pub fn op_31(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.sp = cpu_read_u16(gb);
    12
}

// 0x32 LD (HL-),A
pub fn op_32(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    mem_write(gb, gb.cpu.hl as isize, a(&gb.cpu));
    gb.cpu.hl = gb.cpu.hl - 1;
    8
}

// 0x33 INC SP
pub fn op_33(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    oam_bug_if(gb, gb.cpu.sp, obIdu);
    gb.cpu.sp = gb.cpu.sp + 1;
    8
}

// 0x34 INC (HL)
pub fn op_34(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    let nv = cpu_inc8(&mut gb.cpu, v);
    set_cpu_memory_at_hl(gb, nv);
    12
}

// 0x35 DEC (HL)
pub fn op_35(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    let nv = cpu_dec8(&mut gb.cpu, v);
    set_cpu_memory_at_hl(gb, nv);
    12
}

// 0x36 LD (HL),u8
pub fn op_36(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    set_cpu_memory_at_hl(gb, v);
    12
}

// 0x37 SCF
pub fn op_37(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    set_fc(&mut gb.cpu, true);
    set_fn(&mut gb.cpu, false);
    set_fh(&mut gb.cpu, false);
    4
}

// 0x38 JR C,i8
pub fn op_38(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let offset = mem_read(gb, gb.cpu.pc as isize) as i8;
    cpu_inc_pc(&mut gb.cpu);
    if fc(&gb.cpu) {
        wl_jr_back(&mut gb.cpu, offset);
        gb.cpu.pc = (gb.cpu.pc as isize + offset as isize) as u16;
        return 12;
    }
    8
}

// 0x39 ADD HL,SP
pub fn op_39(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = gb.cpu.sp;
    cpu_add_hl(&mut gb.cpu, v);
    8
}

// 0x3A LD A,(HL-)
pub fn op_3a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read_data(gb, gb.cpu.hl as isize);
    set_a(&mut gb.cpu, v);
    gb.cpu.hl = gb.cpu.hl - 1;
    8
}

// 0x3B DEC SP
pub fn op_3b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    oam_bug_if(gb, gb.cpu.sp, obIdu);
    gb.cpu.sp = gb.cpu.sp - 1;
    8
}

// 0x3C INC A
pub fn op_3c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    let nv = cpu_inc8(&mut gb.cpu, v);
    set_a(&mut gb.cpu, nv);
    4
}

// 0x3D DEC A
pub fn op_3d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    let nv = cpu_dec8(&mut gb.cpu, v);
    set_a(&mut gb.cpu, nv);
    4
}

// 0x3E LD A,u8
pub fn op_3e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    set_a(&mut gb.cpu, v);
    cpu_inc_pc(&mut gb.cpu);
    8
}

// 0x3F CCF
pub fn op_3f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = !fc(&gb.cpu);
    set_fc(&mut gb.cpu, v);
    set_fn(&mut gb.cpu, false);
    set_fh(&mut gb.cpu, false);
    4
}

// 0x40 LD B,B
pub fn op_40(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    set_b(&mut gb.cpu, v);
    #[cfg(feature = "test_harness")]
    {
        if gb.test_output.is_some() {
            if b(&gb.cpu) == 3
                && c(&gb.cpu) == 5
                && d(&gb.cpu) == 8
                && e(&gb.cpu) == 13
                && h(&gb.cpu) == 21
                && l(&gb.cpu) == 34
            {
                gb.test_output.as_mut().unwrap().mooneye_result = 0;
                gb.test_output.as_mut().unwrap().finished = true;
            } else if b(&gb.cpu) == 0x42
                && c(&gb.cpu) == 0x42
                && d(&gb.cpu) == 0x42
                && e(&gb.cpu) == 0x42
                && h(&gb.cpu) == 0x42
                && l(&gb.cpu) == 0x42
            {
                gb.test_output.as_mut().unwrap().mooneye_result = 1;
                gb.test_output.as_mut().unwrap().finished = true;
            } else if gb.test_output.as_ref().unwrap().bb_breakpoint {
                gb.test_output.as_mut().unwrap().mooneye_result = 1;
                gb.test_output.as_mut().unwrap().finished = true;
            }
        }
    }
    4
}

// 0x41 LD B,C
pub fn op_41(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    set_b(&mut gb.cpu, v);
    4
}

// 0x42 LD B,D
pub fn op_42(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    set_b(&mut gb.cpu, v);
    4
}

// 0x43 LD B,E
pub fn op_43(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    set_b(&mut gb.cpu, v);
    4
}

// 0x44 LD B,H
pub fn op_44(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    set_b(&mut gb.cpu, v);
    4
}

// 0x45 LD B,L
pub fn op_45(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    set_b(&mut gb.cpu, v);
    4
}

// 0x46 LD B,(HL)
pub fn op_46(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    set_b(&mut gb.cpu, v);
    8
}

// 0x47 LD B,A
pub fn op_47(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    set_b(&mut gb.cpu, v);
    4
}

// 0x48 LD C,B
pub fn op_48(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    set_c(&mut gb.cpu, v);
    4
}

// 0x49 LD C,C
pub fn op_49(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    set_c(&mut gb.cpu, v);
    4
}

// 0x4A LD C,D
pub fn op_4a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    set_c(&mut gb.cpu, v);
    4
}

// 0x4B LD C,E
pub fn op_4b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    set_c(&mut gb.cpu, v);
    4
}

// 0x4C LD C,H
pub fn op_4c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    set_c(&mut gb.cpu, v);
    4
}

// 0x4D LD C,L
pub fn op_4d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    set_c(&mut gb.cpu, v);
    4
}

// 0x4E LD C,(HL)
pub fn op_4e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    set_c(&mut gb.cpu, v);
    8
}

// 0x4F LD C,A
pub fn op_4f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    set_c(&mut gb.cpu, v);
    4
}

// 0x50 LD D,B
pub fn op_50(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    set_d(&mut gb.cpu, v);
    4
}

// 0x51 LD D,C
pub fn op_51(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    set_d(&mut gb.cpu, v);
    4
}

// 0x52 LD D,D
pub fn op_52(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    set_d(&mut gb.cpu, v);
    4
}

// 0x53 LD D,E
pub fn op_53(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    set_d(&mut gb.cpu, v);
    4
}

// 0x54 LD D,H
pub fn op_54(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    set_d(&mut gb.cpu, v);
    4
}

// 0x55 LD D,L
pub fn op_55(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    set_d(&mut gb.cpu, v);
    4
}

// 0x56 LD D,(HL)
pub fn op_56(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    set_d(&mut gb.cpu, v);
    8
}

// 0x57 LD D,A
pub fn op_57(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    set_d(&mut gb.cpu, v);
    4
}

// 0x58 LD E,B
pub fn op_58(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    set_e(&mut gb.cpu, v);
    4
}

// 0x59 LD E,C
pub fn op_59(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    set_e(&mut gb.cpu, v);
    4
}

// 0x5A LD E,D
pub fn op_5a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    set_e(&mut gb.cpu, v);
    4
}

// 0x5B LD E,E
pub fn op_5b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    set_e(&mut gb.cpu, v);
    4
}

// 0x5C LD E,H
pub fn op_5c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    set_e(&mut gb.cpu, v);
    4
}

// 0x5D LD E,L
pub fn op_5d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    set_e(&mut gb.cpu, v);
    4
}

// 0x5E LD E,(HL)
pub fn op_5e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    set_e(&mut gb.cpu, v);
    8
}

// 0x5F LD E,A
pub fn op_5f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    set_e(&mut gb.cpu, v);
    4
}

// 0x60 LD H,B
pub fn op_60(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    set_h(&mut gb.cpu, v);
    4
}

// 0x61 LD H,C
pub fn op_61(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    set_h(&mut gb.cpu, v);
    4
}

// 0x62 LD H,D
pub fn op_62(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    set_h(&mut gb.cpu, v);
    4
}

// 0x63 LD H,E
pub fn op_63(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    set_h(&mut gb.cpu, v);
    4
}

// 0x64 LD H,H
pub fn op_64(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    set_h(&mut gb.cpu, v);
    4
}

// 0x65 LD H,L
pub fn op_65(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    set_h(&mut gb.cpu, v);
    4
}

// 0x66 LD H,(HL)
pub fn op_66(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    set_h(&mut gb.cpu, v);
    8
}

// 0x67 LD H,A
pub fn op_67(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    set_h(&mut gb.cpu, v);
    4
}

// 0x68 LD L,B
pub fn op_68(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    set_l(&mut gb.cpu, v);
    4
}

// 0x69 LD L,C
pub fn op_69(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    set_l(&mut gb.cpu, v);
    4
}

// 0x6A LD L,D
pub fn op_6a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    set_l(&mut gb.cpu, v);
    4
}

// 0x6B LD L,E
pub fn op_6b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    set_l(&mut gb.cpu, v);
    4
}

// 0x6C LD L,H
pub fn op_6c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    set_l(&mut gb.cpu, v);
    4
}

// 0x6D LD L,L
pub fn op_6d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    set_l(&mut gb.cpu, v);
    4
}

// 0x6E LD L,(HL)
pub fn op_6e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    set_l(&mut gb.cpu, v);
    8
}

// 0x6F LD L,A
pub fn op_6f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    set_l(&mut gb.cpu, v);
    4
}

// 0x70 LD (HL),B
pub fn op_70(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    set_cpu_memory_at_hl(gb, b(&gb.cpu));
    8
}

// 0x71 LD (HL),C
pub fn op_71(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    set_cpu_memory_at_hl(gb, c(&gb.cpu));
    8
}

// 0x72 LD (HL),D
pub fn op_72(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    set_cpu_memory_at_hl(gb, d(&gb.cpu));
    8
}

// 0x73 LD (HL),E
pub fn op_73(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    set_cpu_memory_at_hl(gb, e(&gb.cpu));
    8
}

// 0x74 LD (HL),H
pub fn op_74(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    set_cpu_memory_at_hl(gb, h(&gb.cpu));
    8
}

// 0x75 LD (HL),L
pub fn op_75(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    set_cpu_memory_at_hl(gb, l(&gb.cpu));
    8
}

// 0x76 HALT
pub fn op_76(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_halt(gb);
    4
}

// 0x77 LD (HL),A
pub fn op_77(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    set_cpu_memory_at_hl(gb, a(&gb.cpu));
    8
}

// 0x78 LD A,B
pub fn op_78(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    set_a(&mut gb.cpu, v);
    4
}

// 0x79 LD A,C
pub fn op_79(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    set_a(&mut gb.cpu, v);
    4
}

// 0x7A LD A,D
pub fn op_7a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    set_a(&mut gb.cpu, v);
    4
}

// 0x7B LD A,E
pub fn op_7b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    set_a(&mut gb.cpu, v);
    4
}

// 0x7C LD A,H
pub fn op_7c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    set_a(&mut gb.cpu, v);
    4
}

// 0x7D LD A,L
pub fn op_7d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    set_a(&mut gb.cpu, v);
    4
}

// 0x7E LD A,(HL)
pub fn op_7e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    set_a(&mut gb.cpu, v);
    8
}

// 0x7F LD A,A
pub fn op_7f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    set_a(&mut gb.cpu, v);
    4
}

// 0x80 ADD A,B
pub fn op_80(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, false);
    4
}

// 0x81 ADD A,C
pub fn op_81(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, false);
    4
}

// 0x82 ADD A,D
pub fn op_82(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, false);
    4
}

// 0x83 ADD A,E
pub fn op_83(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, false);
    4
}

// 0x84 ADD A,H
pub fn op_84(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, false);
    4
}

// 0x85 ADD A,L
pub fn op_85(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, false);
    4
}

// 0x86 ADD A,(HL)
pub fn op_86(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    cpu_add_a(&mut gb.cpu, v, false);
    8
}

// 0x87 ADD A,A
pub fn op_87(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, false);
    4
}

// 0x88 ADC A,B
pub fn op_88(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, true);
    4
}

// 0x89 ADC A,C
pub fn op_89(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, true);
    4
}

// 0x8A ADC A,D
pub fn op_8a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, true);
    4
}

// 0x8B ADC A,E
pub fn op_8b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, true);
    4
}

// 0x8C ADC A,H
pub fn op_8c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, true);
    4
}

// 0x8D ADC A,L
pub fn op_8d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, true);
    4
}

// 0x8E ADC A,(HL)
pub fn op_8e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    cpu_add_a(&mut gb.cpu, v, true);
    8
}

// 0x8F ADC A,A
pub fn op_8f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    cpu_add_a(&mut gb.cpu, v, true);
    4
}

// 0x90 SUB A,B
pub fn op_90(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, false);
    4
}

// 0x91 SUB A,C
pub fn op_91(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, false);
    4
}

// 0x92 SUB A,D
pub fn op_92(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, false);
    4
}

// 0x93 SUB A,E
pub fn op_93(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, false);
    4
}

// 0x94 SUB A,H
pub fn op_94(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, false);
    4
}

// 0x95 SUB A,L
pub fn op_95(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, false);
    4
}

// 0x96 SUB A,(HL)
pub fn op_96(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    cpu_sub_a(&mut gb.cpu, v, false);
    8
}

// 0x97 SUB A,A
pub fn op_97(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, false);
    4
}

// 0x98 SBC A,B
pub fn op_98(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, true);
    4
}

// 0x99 SBC A,C
pub fn op_99(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, true);
    4
}

// 0x9A SBC A,D
pub fn op_9a(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, true);
    4
}

// 0x9B SBC A,E
pub fn op_9b(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, true);
    4
}

// 0x9C SBC A,H
pub fn op_9c(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, true);
    4
}

// 0x9D SBC A,L
pub fn op_9d(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, true);
    4
}

// 0x9E SBC A,(HL)
pub fn op_9e(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    cpu_sub_a(&mut gb.cpu, v, true);
    8
}

// 0x9F SBC A,A
pub fn op_9f(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, true);
    4
}

// 0xA0 AND A,B
pub fn op_a0(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    cpu_and_a(&mut gb.cpu, v);
    4
}

// 0xA1 AND A,C
pub fn op_a1(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    cpu_and_a(&mut gb.cpu, v);
    4
}

// 0xA2 AND A,D
pub fn op_a2(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    cpu_and_a(&mut gb.cpu, v);
    4
}

// 0xA3 AND A,E
pub fn op_a3(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    cpu_and_a(&mut gb.cpu, v);
    4
}

// 0xA4 AND A,H
pub fn op_a4(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    cpu_and_a(&mut gb.cpu, v);
    4
}

// 0xA5 AND A,L
pub fn op_a5(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    cpu_and_a(&mut gb.cpu, v);
    4
}

// 0xA6 AND A,(HL)
pub fn op_a6(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    cpu_and_a(&mut gb.cpu, v);
    8
}

// 0xA7 AND A,A
pub fn op_a7(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    cpu_and_a(&mut gb.cpu, v);
    4
}

// 0xA8 XOR A,B
pub fn op_a8(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    cpu_xor_a(&mut gb.cpu, v);
    4
}

// 0xA9 XOR A,C
pub fn op_a9(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    cpu_xor_a(&mut gb.cpu, v);
    4
}

// 0xAA XOR A,D
pub fn op_aa(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    cpu_xor_a(&mut gb.cpu, v);
    4
}

// 0xAB XOR A,E
pub fn op_ab(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    cpu_xor_a(&mut gb.cpu, v);
    4
}

// 0xAC XOR A,H
pub fn op_ac(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    cpu_xor_a(&mut gb.cpu, v);
    4
}

// 0xAD XOR A,L
pub fn op_ad(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    cpu_xor_a(&mut gb.cpu, v);
    4
}

// 0xAE XOR A,(HL)
pub fn op_ae(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    cpu_xor_a(&mut gb.cpu, v);
    8
}

// 0xAF XOR A,A
pub fn op_af(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    cpu_xor_a(&mut gb.cpu, v);
    4
}

// 0xB0 OR A,B
pub fn op_b0(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    cpu_or_a(&mut gb.cpu, v);
    4
}

// 0xB1 OR A,C
pub fn op_b1(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    cpu_or_a(&mut gb.cpu, v);
    4
}

// 0xB2 OR A,D
pub fn op_b2(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    cpu_or_a(&mut gb.cpu, v);
    4
}

// 0xB3 OR A,E
pub fn op_b3(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    cpu_or_a(&mut gb.cpu, v);
    4
}

// 0xB4 OR A,H
pub fn op_b4(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    cpu_or_a(&mut gb.cpu, v);
    4
}

// 0xB5 OR A,L
pub fn op_b5(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    cpu_or_a(&mut gb.cpu, v);
    4
}

// 0xB6 OR A,(HL)
pub fn op_b6(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    cpu_or_a(&mut gb.cpu, v);
    8
}

// 0xB7 OR A,A
pub fn op_b7(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    cpu_or_a(&mut gb.cpu, v);
    4
}

// 0xB8 CP A,B
pub fn op_b8(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = b(&gb.cpu);
    cpu_cp_a(&mut gb.cpu, v);
    4
}

// 0xB9 CP A,C
pub fn op_b9(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = c(&gb.cpu);
    cpu_cp_a(&mut gb.cpu, v);
    4
}

// 0xBA CP A,D
pub fn op_ba(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = d(&gb.cpu);
    cpu_cp_a(&mut gb.cpu, v);
    4
}

// 0xBB CP A,E
pub fn op_bb(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = e(&gb.cpu);
    cpu_cp_a(&mut gb.cpu, v);
    4
}

// 0xBC CP A,H
pub fn op_bc(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = h(&gb.cpu);
    cpu_cp_a(&mut gb.cpu, v);
    4
}

// 0xBD CP A,L
pub fn op_bd(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = l(&gb.cpu);
    cpu_cp_a(&mut gb.cpu, v);
    4
}

// 0xBE CP A,(HL)
pub fn op_be(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = cpu_memory_at_hl(gb);
    cpu_cp_a(&mut gb.cpu, v);
    8
}

// 0xBF CP A,A
pub fn op_bf(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = a(&gb.cpu);
    cpu_cp_a(&mut gb.cpu, v);
    4
}

// 0xC0 RET NZ
pub fn op_c0(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    if !fz(&gb.cpu) {
        mem_tick_components(gb, 4, true, false);
        gb.cpu.pc = cpu_pop16(gb);
        return 20;
    }
    8
}

// 0xC1 POP BC
pub fn op_c1(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.bc = cpu_pop16(gb);
    12
}

// 0xC2 JP NZ,u16
pub fn op_c2(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    if !fz(&gb.cpu) {
        wl_jp_back(&mut gb.cpu, u16);
        gb.cpu.pc = u16;
        return 16;
    }
    12
}

// 0xC3 JP u16
pub fn op_c3(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    wl_jp_back(&mut gb.cpu, u16);
    gb.cpu.pc = u16;
    16
}

// 0xC4 CALL NZ,u16
pub fn op_c4(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    if !fz(&gb.cpu) {
        cpu_push16(gb, gb.cpu.pc);
        gb.cpu.pc = u16;
        return 24;
    }
    12
}

// 0xC5 PUSH BC
pub fn op_c5(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.bc);
    16
}

// 0xC6 ADD A,u8
pub fn op_c6(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    cpu_add_a(&mut gb.cpu, v, false);
    8
}

// 0xC7 RST 0x00
pub fn op_c7(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = 0x0000u16;
    16
}

// 0xC8 RET Z
pub fn op_c8(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    if fz(&gb.cpu) {
        mem_tick_components(gb, 4, true, false);
        gb.cpu.pc = cpu_pop16(gb);
        return 20;
    }
    8
}

// 0xC9 RET
pub fn op_c9(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.pc = cpu_pop16(gb);
    16
}

// 0xCA JP Z,u16
pub fn op_ca(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    if fz(&gb.cpu) {
        wl_jp_back(&mut gb.cpu, u16);
        gb.cpu.pc = u16;
        return 16;
    }
    12
}

// 0xCB PREFIX CB
pub fn op_cb(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let cb_op = mem_read(gb, gb.cpu.pc as isize);
    CB_PREFIXED[cb_op as usize](gb)
}

// 0xCC CALL Z,u16
pub fn op_cc(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    if fz(&gb.cpu) {
        cpu_push16(gb, gb.cpu.pc);
        gb.cpu.pc = u16;
        return 24;
    }
    12
}

// 0xCD CALL u16
pub fn op_cd(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = u16;
    24
}

// 0xCE ADC A,u8
pub fn op_ce(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    cpu_add_a(&mut gb.cpu, v, true);
    8
}

// 0xCF RST 0x08
pub fn op_cf(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = 0x0008u16;
    16
}

// 0xD0 RET NC
pub fn op_d0(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    if !fc(&gb.cpu) {
        mem_tick_components(gb, 4, true, false);
        gb.cpu.pc = cpu_pop16(gb);
        return 20;
    }
    8
}

// 0xD1 POP DE
pub fn op_d1(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.de = cpu_pop16(gb);
    12
}

// 0xD2 JP NC,u16
pub fn op_d2(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    if !fc(&gb.cpu) {
        wl_jp_back(&mut gb.cpu, u16);
        gb.cpu.pc = u16;
        return 16;
    }
    12
}

// 0xD3 UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_d3(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xD4 CALL NC,u16
pub fn op_d4(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    if !fc(&gb.cpu) {
        cpu_push16(gb, gb.cpu.pc);
        gb.cpu.pc = u16;
        return 24;
    }
    12
}

// 0xD5 PUSH DE
pub fn op_d5(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.de);
    16
}

// 0xD6 SUB A,u8
pub fn op_d6(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, false);
    8
}

// 0xD7 RST 0x10
pub fn op_d7(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = 0x0010u16;
    16
}

// 0xD8 RET C
pub fn op_d8(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    if fc(&gb.cpu) {
        mem_tick_components(gb, 4, true, false);
        gb.cpu.pc = cpu_pop16(gb);
        return 20;
    }
    8
}

// 0xD9 RETI
pub fn op_d9(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.ime = true;
    gb.cpu.pc = cpu_pop16(gb);
    16
}

// 0xDA JP C,u16
pub fn op_da(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    if fc(&gb.cpu) {
        wl_jp_back(&mut gb.cpu, u16);
        gb.cpu.pc = u16;
        return 16;
    }
    12
}

// 0xDB UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_db(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xDC CALL C,u16
pub fn op_dc(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    if fc(&gb.cpu) {
        cpu_push16(gb, gb.cpu.pc);
        gb.cpu.pc = u16;
        return 24;
    }
    12
}

// 0xDD UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_dd(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xDE SBC A,u8
pub fn op_de(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    cpu_sub_a(&mut gb.cpu, v, true);
    8
}

// 0xDF RST 0x18
pub fn op_df(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = 0x0018u16;
    16
}

// 0xE0 LD (0xFF00+u8),A
pub fn op_e0(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let offset = mem_read(gb, gb.cpu.pc as isize) as u16;
    cpu_inc_pc(&mut gb.cpu);
    mem_write(gb, (0xFF00u16 + offset) as isize, a(&gb.cpu));
    12
}

// 0xE1 POP HL
pub fn op_e1(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.hl = cpu_pop16(gb);
    12
}

// 0xE2 LD (0xFF00+C),A
pub fn op_e2(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    mem_write(gb, (0xFF00u16 + c(&gb.cpu) as u16) as isize, a(&gb.cpu));
    8
}

// 0xE3 UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_e3(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xE4 UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_e4(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xE5 PUSH HL
pub fn op_e5(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.hl);
    16
}

// 0xE6 AND A,u8
pub fn op_e6(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    cpu_and_a(&mut gb.cpu, v);
    8
}

// 0xE7 RST 0x20
pub fn op_e7(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = 0x0020u16;
    16
}

// 0xE8 ADD SP,i8
pub fn op_e8(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let raw = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    let offset = raw as i8;
    let r = (gb.cpu.sp as isize + offset as isize) as u16;
    let fl = ((gb.cpu.sp & 0x000Fu16) + (raw as u16 & 0x000Fu16)) > 0x000Fu16;
    set_fh(&mut gb.cpu, fl);
    let fl = ((gb.cpu.sp & 0x00FFu16) + (raw as u16 & 0x00FFu16)) > 0x00FFu16;
    set_fc(&mut gb.cpu, fl);
    gb.cpu.sp = r;
    set_fz(&mut gb.cpu, false);
    set_fn(&mut gb.cpu, false);
    16
}

// 0xE9 JP HL
pub fn op_e9(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.pc = gb.cpu.hl;
    4
}

// 0xEA LD (u16),A
pub fn op_ea(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    mem_write(gb, u16 as isize, a(&gb.cpu));
    16
}

// 0xEB UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_eb(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xEC UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_ec(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xED UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_ed(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    #[cfg(feature = "test_harness")]
    {
        if gb.test_output.is_some() && gb.test_output.as_ref().unwrap().ed_breakpoint {
            if b(&gb.cpu) == 3
                && c(&gb.cpu) == 5
                && d(&gb.cpu) == 8
                && e(&gb.cpu) == 13
                && h(&gb.cpu) == 21
                && l(&gb.cpu) == 34
            {
                gb.test_output.as_mut().unwrap().mooneye_result = 0;
            } else {
                gb.test_output.as_mut().unwrap().mooneye_result = 1;
            }
            gb.test_output.as_mut().unwrap().finished = true;
        }
    }
    cpu_lock(&mut gb.cpu);
    4
}

// 0xEE XOR A,u8
pub fn op_ee(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    cpu_xor_a(&mut gb.cpu, v);
    8
}

// 0xEF RST 0x28
pub fn op_ef(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = 0x0028u16;
    16
}

// 0xF0 LD A,(0xFF00+u8)
pub fn op_f0(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let offset = mem_read(gb, gb.cpu.pc as isize) as u16;
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, (0xFF00u16 + offset) as isize);
    set_a(&mut gb.cpu, v);
    12
}

// 0xF1 POP AF
pub fn op_f1(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.af = cpu_pop16(gb) & 0xFFF0u16;
    12
}

// 0xF2 LD A,(0xFF00+C)
pub fn op_f2(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, (0xFF00u16 + c(&gb.cpu) as u16) as isize);
    set_a(&mut gb.cpu, v);
    8
}

// 0xF3 DI
pub fn op_f3(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.ime = false;
    4
}

// 0xF4 UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_f4(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xF5 PUSH AF
pub fn op_f5(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.af);
    16
}

// 0xF6 OR A,u8
pub fn op_f6(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    cpu_or_a(&mut gb.cpu, v);
    8
}

// 0xF7 RST 0x30
pub fn op_f7(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = 0x0030u16;
    16
}

// 0xF8 LD HL,SP+i8
pub fn op_f8(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let raw = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    let offset = raw as i8;
    let r = (gb.cpu.sp as isize + offset as isize) as u16;
    let fl = ((gb.cpu.sp & 0x000Fu16) + (raw as u16 & 0x000Fu16)) > 0x000Fu16;
    set_fh(&mut gb.cpu, fl);
    let fl = ((gb.cpu.sp & 0x00FFu16) + (raw as u16 & 0x00FFu16)) > 0x00FFu16;
    set_fc(&mut gb.cpu, fl);
    gb.cpu.hl = r;
    set_fz(&mut gb.cpu, false);
    set_fn(&mut gb.cpu, false);
    12
}

// 0xF9 LD SP,HL
pub fn op_f9(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.cpu.sp = gb.cpu.hl;
    8
}

// 0xFA LD A,(u16)
pub fn op_fa(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let u16 = cpu_read_u16(gb);
    let v = mem_read_data(gb, u16 as isize);
    set_a(&mut gb.cpu, v);
    16
}

// 0xFB EI (enable interrupts, delayed by one instruction via scheduler)
pub fn op_fb(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    gb.scheduler.schedule_gb(4, etIME);
    4
}

// 0xFC UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_fc(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xFD UNDEFINED — locks the CPU up (Pan Docs); see cpu_lock
pub fn op_fd(gb: &mut Gb) -> isize {
    cpu_lock(&mut gb.cpu);
    4
}

// 0xFE CP A,u8
pub fn op_fe(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    let v = mem_read(gb, gb.cpu.pc as isize);
    cpu_inc_pc(&mut gb.cpu);
    cpu_cp_a(&mut gb.cpu, v);
    8
}

// 0xFF RST 0x38
pub fn op_ff(gb: &mut Gb) -> isize {
    cpu_inc_pc(&mut gb.cpu);
    cpu_push16(gb, gb.cpu.pc);
    gb.cpu.pc = 0x0038u16;
    16
}

pub static UNPREFIXED: [fn(&mut Gb) -> isize; 256] = [
    op_00, op_01, op_02, op_03, op_04, op_05, op_06, op_07, op_08, op_09, op_0a, op_0b, op_0c, op_0d, op_0e, op_0f,
    op_10, op_11, op_12, op_13, op_14, op_15, op_16, op_17, op_18, op_19, op_1a, op_1b, op_1c, op_1d, op_1e, op_1f,
    op_20, op_21, op_22, op_23, op_24, op_25, op_26, op_27, op_28, op_29, op_2a, op_2b, op_2c, op_2d, op_2e, op_2f,
    op_30, op_31, op_32, op_33, op_34, op_35, op_36, op_37, op_38, op_39, op_3a, op_3b, op_3c, op_3d, op_3e, op_3f,
    op_40, op_41, op_42, op_43, op_44, op_45, op_46, op_47, op_48, op_49, op_4a, op_4b, op_4c, op_4d, op_4e, op_4f,
    op_50, op_51, op_52, op_53, op_54, op_55, op_56, op_57, op_58, op_59, op_5a, op_5b, op_5c, op_5d, op_5e, op_5f,
    op_60, op_61, op_62, op_63, op_64, op_65, op_66, op_67, op_68, op_69, op_6a, op_6b, op_6c, op_6d, op_6e, op_6f,
    op_70, op_71, op_72, op_73, op_74, op_75, op_76, op_77, op_78, op_79, op_7a, op_7b, op_7c, op_7d, op_7e, op_7f,
    op_80, op_81, op_82, op_83, op_84, op_85, op_86, op_87, op_88, op_89, op_8a, op_8b, op_8c, op_8d, op_8e, op_8f,
    op_90, op_91, op_92, op_93, op_94, op_95, op_96, op_97, op_98, op_99, op_9a, op_9b, op_9c, op_9d, op_9e, op_9f,
    op_a0, op_a1, op_a2, op_a3, op_a4, op_a5, op_a6, op_a7, op_a8, op_a9, op_aa, op_ab, op_ac, op_ad, op_ae, op_af,
    op_b0, op_b1, op_b2, op_b3, op_b4, op_b5, op_b6, op_b7, op_b8, op_b9, op_ba, op_bb, op_bc, op_bd, op_be, op_bf,
    op_c0, op_c1, op_c2, op_c3, op_c4, op_c5, op_c6, op_c7, op_c8, op_c9, op_ca, op_cb, op_cc, op_cd, op_ce, op_cf,
    op_d0, op_d1, op_d2, op_d3, op_d4, op_d5, op_d6, op_d7, op_d8, op_d9, op_da, op_db, op_dc, op_dd, op_de, op_df,
    op_e0, op_e1, op_e2, op_e3, op_e4, op_e5, op_e6, op_e7, op_e8, op_e9, op_ea, op_eb, op_ec, op_ed, op_ee, op_ef,
    op_f0, op_f1, op_f2, op_f3, op_f4, op_f5, op_f6, op_f7, op_f8, op_f9, op_fa, op_fb, op_fc, op_fd, op_fe, op_ff,
];
