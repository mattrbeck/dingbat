use super::*;

// THUMB instruction handlers (thumb.nim minus its LUT, lines 377-407, which
// is thumb/thumb_lut.rs). The `static` generic parameters are const generics
// in the Nim order (`static uint32` -> `u32`).

pub fn thumb_long_branch_link<const second_instr: bool>(gba: &mut Gba, instr: u32) {
    let offset = bits_range(instr, 0, 10);
    if second_instr {
        let temp = gba.cpu.r[15] - 2;
        let v = gba.cpu.r[14] + (offset << 1);
        set_reg(gba, 15, v);
        set_reg(gba, 14, temp | 1u32);
    } else {
        let off_signed = ((offset << 5) as u16 as i16 as i32) >> 5;
        let v = (gba.cpu.r[15] as isize + (off_signed << 12) as isize) as u32;
        set_reg(gba, 14, v);
        step_thumb(gba);
    }
}

pub fn thumb_unconditional_branch(gba: &mut Gba, instr: u32) {
    let offset = bits_range(instr, 0, 10);
    let off_signed = ((offset << 5) as u16 as i16 as i32) >> 4;
    if off_signed < 0 && off_signed as isize >= -(DYN_BODY_MAX + 4) {
        // A loop closed by an unconditional branch (waitloop.nim)
        let dest = (gba.cpu.r[15] as isize + off_signed as isize) as u32;
        let end = gba.cpu.r[15] - 4;
        if loop_worth::<false>(gba, dest, end) {
            let end = gba.cpu.r[15] - 4;
            analyze_loop::<false>(gba, dest, end);
        }
    }
    let dest = (gba.cpu.r[15] as isize + off_signed as isize) as u32;
    set_reg(gba, 15, dest);
}

pub fn thumb_software_interrupt(gba: &mut Gba, instr: u32) {
    gba.cpu.swi_count += 1;
    let use_hle = gba.use_hle || (gba.hle_after_bios && gba.cpu.r[15] >= 0x08000000u32);
    let swi_num = bits_range(instr, 0, 7);
    // PORT: dropped when defined(switrace)
    #[cfg(feature = "biosdrvtrace")]
    {
        if let Some(h) = bdSwiHook.with(|c| c.get()) {
            h(gba, swi_num);
        }
    }
    if use_hle && hle_takes(gba, swi_num) {
        hle_swi(gba, swi_num);
        step_thumb(gba);
    } else {
        let lr = gba.cpu.r[15] - 2;
        let old_cpsr = gba.cpu.cpsr;
        switch_mode(gba, modeSVC);
        gba.cpu.spsr = old_cpsr;
        set_reg(gba, 14, lr);
        gba.cpu.cpsr.set_irq_disable(true);
        gba.cpu.cpsr.set_thumb(false);
        set_reg(gba, 15, 0x08u32);
    }
}

pub fn thumb_conditional_branch<const cond: u32>(gba: &mut Gba, instr: u32) {
    let offset = bits_range(instr, 0, 7) as u8 as i8 as i32;
    let branch_dest = (gba.cpu.r[15] as isize + (offset * 2) as isize) as u32;
    if check_cond(gba, cond) {
        // Only a taken branch goes round the loop again.
        // PORT: `a and loop_worth(..)` as nested ifs (the same short circuit).
        if branch_dest < gba.cpu.r[15] - 4 {
            let end = gba.cpu.r[15] - 4;
            if loop_worth::<false>(gba, branch_dest, end) {
                let end = gba.cpu.r[15] - 4;
                analyze_loop::<false>(gba, branch_dest, end);
            }
        }
        set_reg(gba, 15, branch_dest);
    } else {
        step_thumb(gba);
    }
}

pub fn thumb_multiple_load_store<const load: bool>(gba: &mut Gba, instr: u32) {
    let rb = bits_range(instr, 8, 10) as isize;
    let list = bits_range(instr, 0, 7);
    let mut address = gba.cpu.r[rb as usize];
    if list != 0 {
        let final_addr = 4u32 * count_set_bits(list) as u32 + address;
        if load {
            // ldmia
            gba.cpu.r[rb as usize] = final_addr; // writeback immediately
            for idx in 0..=7isize {
                if bit(list, idx) {
                    let v = read_word(gba, address);
                    set_reg(gba, idx, v);
                    address += 4;
                }
            }
            idle(gba, 1); // I cycle after the last transfer
        } else {
            // stmia
            let mut first_transfer = false;
            for idx in 0..=7isize {
                if bit(list, idx) {
                    let v = gba.cpu.r[idx as usize];
                    write_word(gba, address, v);
                    address += 4;
                    if !first_transfer {
                        gba.cpu.r[rb as usize] = final_addr; // writeback after first transfer
                    }
                    first_transfer = true;
                }
            }
        }
    } else {
        // empty list edge case
        if load {
            let value = read_word(gba, address);
            idle(gba, 1);
            set_reg(gba, 15, value);
        } else {
            let v = gba.cpu.r[15] + 2;
            write_word(gba, address, v);
        }
        set_reg(gba, rb, address + 0x40u32);
    }
    if !(list == 0 && load) {
        step_thumb(gba);
    }
}

pub fn thumb_push_pop_registers<const pop: bool, const pclr: bool>(gba: &mut Gba, instr: u32) {
    let list = bits_range(instr, 0, 7);
    let mut address = gba.cpu.r[13];
    if !pclr {
        if list == 0 {
            // Empty list: r15 alone is transferred and sp moves by 0x40.
            if pop {
                let value = read_word(gba, address);
                idle(gba, 1);
                set_reg(gba, 13, address + 0x40u32);
                set_reg(gba, 15, value);
            } else {
                address -= 0x40u32;
                let v = gba.cpu.r[15] + 2;
                write_word(gba, address, v);
                set_reg(gba, 13, address);
                step_thumb(gba);
            }
            return;
        }
    }
    if pop {
        for idx in 0..=7isize {
            if bit(list, idx) {
                let v = read_word(gba, address);
                set_reg(gba, idx, v);
                address += 4;
            }
        }
        if pclr {
            let value = read_word(gba, address);
            address += 4;
            idle(gba, 1); // I cycle after the last transfer, before pipeline refill
            set_reg(gba, 15, value);
        } else {
            idle(gba, 1); // I cycle after the last transfer
        }
    } else {
        // PUSH is STMDB: the stores run upward from the lowest address, lr last.
        address -= 4u32 * (count_set_bits(list) + (if pclr { 1 } else { 0 })) as u32;
        let mut a = address;
        for idx in 0..=7isize {
            if bit(list, idx) {
                let v = gba.cpu.r[idx as usize];
                write_word(gba, a, v);
                a += 4;
            }
        }
        if pclr {
            let v = gba.cpu.r[14];
            write_word(gba, a, v);
        }
    }
    set_reg(gba, 13, address);
    if !(pop && pclr) {
        step_thumb(gba);
    }
}

pub fn thumb_add_offset_to_stack_pointer<const sign: bool>(gba: &mut Gba, instr: u32) {
    let offset = bits_range(instr, 0, 6);
    if sign {
        let v = gba.cpu.r[13] - (offset << 2);
        set_reg(gba, 13, v);
    } else {
        let v = gba.cpu.r[13] + (offset << 2);
        set_reg(gba, 13, v);
    }
    step_thumb(gba);
}

pub fn thumb_load_address<const source: bool>(gba: &mut Gba, instr: u32) {
    let rd = bits_range(instr, 8, 10) as isize;
    let imm = bits_range(instr, 0, 7) << 2;
    gba.cpu.r[rd as usize] = (if source { gba.cpu.r[13] } else { gba.cpu.r[15] & !2u32 }) + imm;
    step_thumb(gba);
}

pub fn thumb_sp_relative_load_store<const load: bool>(gba: &mut Gba, instr: u32) {
    let rd = bits_range(instr, 8, 10) as isize;
    let address = gba.cpu.r[13] + (bits_range(instr, 0, 7) << 2);
    if load {
        let value = read_word_rotate(gba, address);
        idle(gba, 1);
        set_reg(gba, rd, value);
    } else {
        let v = gba.cpu.r[rd as usize];
        write_word(gba, address, v);
    }
    step_thumb(gba);
}

pub fn thumb_load_store_halfword<const load: bool>(gba: &mut Gba, instr: u32) {
    let rb = bits_range(instr, 3, 5) as isize;
    let rd = bits_range(instr, 0, 2) as isize;
    let address = gba.cpu.r[rb as usize] + (bits_range(instr, 6, 10) << 1);
    if load {
        let value = read_half_rotate(gba, address);
        idle(gba, 1);
        set_reg(gba, rd, value);
    } else {
        let v = gba.cpu.r[rd as usize] as u16;
        write_half(gba, address, v);
    }
    step_thumb(gba);
}

pub fn thumb_load_store_immediate_offset<const bq_and_load: u32>(gba: &mut Gba, instr: u32) {
    let offset = bits_range(instr, 6, 10);
    let rb = bits_range(instr, 3, 5) as isize;
    let rd = bits_range(instr, 0, 2) as isize;
    let base_addr = gba.cpu.r[rb as usize];
    if bq_and_load == 0b00 {
        // str
        let v = gba.cpu.r[rd as usize];
        write_word(gba, base_addr + (offset << 2), v);
    } else if bq_and_load == 0b01 {
        // ldr
        let value = read_word_rotate(gba, base_addr + (offset << 2));
        idle(gba, 1);
        set_reg(gba, rd, value);
    } else if bq_and_load == 0b10 {
        // strb
        let v = gba.cpu.r[rd as usize] as u8;
        write_byte(gba, base_addr + offset, v);
    } else {
        // ldrb
        let value = read_byte(gba, base_addr + offset) as u32;
        idle(gba, 1);
        set_reg(gba, rd, value);
    }
    step_thumb(gba);
}

pub fn thumb_load_store_sign_extended<const hs: u32>(gba: &mut Gba, instr: u32) {
    let ro = bits_range(instr, 6, 8) as isize;
    let rb = bits_range(instr, 3, 5) as isize;
    let rd = bits_range(instr, 0, 2) as isize;
    let address = gba.cpu.r[rb as usize] + gba.cpu.r[ro as usize];
    if hs == 0b00 {
        // strh
        let v = gba.cpu.r[rd as usize] as u16;
        write_half(gba, address, v);
    } else if hs == 0b01 {
        // ldsb
        let value = read_byte(gba, address) as i8 as i32 as u32;
        idle(gba, 1);
        set_reg(gba, rd, value);
    } else if hs == 0b10 {
        // ldrh
        let value = read_half_rotate(gba, address);
        idle(gba, 1);
        set_reg(gba, rd, value);
    } else {
        // ldsh
        let value = read_half_signed(gba, address);
        idle(gba, 1);
        set_reg(gba, rd, value);
    }
    step_thumb(gba);
}

pub fn thumb_load_store_register_offset<const lb_and_bq: u32>(gba: &mut Gba, instr: u32) {
    let ro = bits_range(instr, 6, 8) as isize;
    let rb = bits_range(instr, 3, 5) as isize;
    let rd = bits_range(instr, 0, 2) as isize;
    let address = gba.cpu.r[rb as usize] + gba.cpu.r[ro as usize];
    if lb_and_bq == 0b00 {
        // str
        let v = gba.cpu.r[rd as usize];
        write_word(gba, address, v);
    } else if lb_and_bq == 0b01 {
        // strb
        let v = gba.cpu.r[rd as usize] as u8;
        write_byte(gba, address, v);
    } else if lb_and_bq == 0b10 {
        // ldr
        let value = read_word_rotate(gba, address);
        idle(gba, 1);
        set_reg(gba, rd, value);
    } else {
        // ldrb
        let value = read_byte(gba, address) as u32;
        idle(gba, 1);
        set_reg(gba, rd, value);
    }
    step_thumb(gba);
}

pub fn thumb_pc_relative_load(gba: &mut Gba, instr: u32) {
    let imm = bits_range(instr, 0, 7);
    let rd = bits_range(instr, 8, 10) as isize;
    let a = (gba.cpu.r[15] & !2u32) + (imm << 2);
    let value = read_word(gba, a);
    idle(gba, 1);
    set_reg(gba, rd, value);
    step_thumb(gba);
}

// PORT: the forward declaration of thumb_restore_runs_next is not needed.

pub fn thumb_high_reg_branch_exchange<const op: u32, const h1: bool, const h2: bool>(gba: &mut Gba, instr: u32) {
    let mut rs = bits_range(instr, 3, 5) as isize;
    let mut rd = bits_range(instr, 0, 2) as isize;
    if h1 {
        rd += 8;
    }
    if h2 {
        rs += 8;
    }
    if op == 0b00 {
        let (a, b) = (gba.cpu.r[rd as usize], gba.cpu.r[rs as usize]);
        let v = add(gba, a, b, false);
        set_reg(gba, rd, v);
    } else if op == 0b01 {
        if h1 {
            if rd == 15 {
                // Thumb hi-reg CMP with Rd=pc is a full SPSR->CPSR restore
                // (mode bits included), no compare, no branch; in user/system
                // mode it is a no-op.
                let mode = CpuMode(gba.cpu.cpsr.mode() as u8);
                if mode != modeUSR && mode != modeSYS {
                    let new_spsr = gba.cpu.spsr.0;
                    let was_irq_disabled = gba.cpu.cpsr.irq_disable();
                    switch_mode(gba, CpuMode((new_spsr & 0x1Fu32) as u8));
                    gba.cpu.cpsr = PSR(new_spsr);
                    // switch_mode loaded the destination bank's SPSR; only
                    // unbanked modes need the CPSR mirror.
                    if mode_bank(CpuMode((new_spsr & 0x1Fu32) as u8)) == 0 {
                        gba.cpu.spsr = gba.cpu.cpsr;
                    }
                    if was_irq_disabled && !gba.cpu.cpsr.irq_disable() {
                        // SPSR-restore path: no gate delay (see exception_return_restore).
                        schedule_interrupt_check(gba, 0);
                    }
                    if !gba.cpu.cpsr.thumb() {
                        // T cleared: the halfword behind the compare runs as
                        // Thumb; ARM execution starts at the word holding the
                        // halfword after that.
                        if THUMB_RESTORE_RUNS_NEXT {
                            thumb_restore_runs_next(gba);
                            return;
                        } else {
                            let v = gba.cpu.r[15] & !3u32;
                            set_reg(gba, 15, v);
                            return;
                        }
                    }
                }
            } else {
                let (a, b) = (gba.cpu.r[rd as usize], gba.cpu.r[rs as usize]);
                sub(gba, a, b, true);
            }
        } else {
            let (a, b) = (gba.cpu.r[rd as usize], gba.cpu.r[rs as usize]);
            sub(gba, a, b, true);
        }
    } else if op == 0b10 {
        let v = gba.cpu.r[rs as usize];
        set_reg(gba, rd, v);
    } else {
        // 0b11: BX
        if bit(gba.cpu.r[rs as usize], 0) {
            let v = gba.cpu.r[rs as usize];
            set_reg(gba, 15, v);
        } else {
            gba.cpu.cpsr.set_thumb(false);
            let v = gba.cpu.r[rs as usize];
            set_reg(gba, 15, v);
        }
    }
    // CMP never writes rd, so rd==15 is not a branch there.
    if op == 0b01 || (rd != 15 && op != 0b11) {
        step_thumb(gba);
    }
}

pub fn thumb_alu_operations<const op: u32>(gba: &mut Gba, instr: u32) {
    let rs = bits_range(instr, 3, 5) as isize;
    let rd = bits_range(instr, 0, 2) as isize;
    let mut barrel_carry = gba.cpu.cpsr.carry(); // read/written only by the shift ops
    // The shifts take Rs's bottom byte, as ARM's register-specified shift does.
    let (rsu, rdu) = (rs as usize, rd as usize);
    let res: u32;
    if op == 0b0000 {
        let v = gba.cpu.r[rdu] & gba.cpu.r[rsu];
        res = set_reg(gba, rd, v);
    } else if op == 0b0001 {
        let v = gba.cpu.r[rdu] ^ gba.cpu.r[rsu];
        res = set_reg(gba, rd, v);
    } else if op == 0b0010 {
        idle(gba, 1); // register-specified shift
        let (w, b) = (gba.cpu.r[rdu], gba.cpu.r[rsu] & 0xFFu32);
        let v = lsl(gba, w, b, &mut barrel_carry);
        res = set_reg(gba, rd, v);
        gba.cpu.cpsr.set_carry(barrel_carry);
    } else if op == 0b0011 {
        idle(gba, 1); // register-specified shift
        let (w, b) = (gba.cpu.r[rdu], gba.cpu.r[rsu] & 0xFFu32);
        let v = lsr(gba, w, b, false, &mut barrel_carry);
        res = set_reg(gba, rd, v);
        gba.cpu.cpsr.set_carry(barrel_carry);
    } else if op == 0b0100 {
        idle(gba, 1); // register-specified shift
        let (w, b) = (gba.cpu.r[rdu], gba.cpu.r[rsu] & 0xFFu32);
        let v = asr(gba, w, b, false, &mut barrel_carry);
        res = set_reg(gba, rd, v);
        gba.cpu.cpsr.set_carry(barrel_carry);
    } else if op == 0b0101 {
        let (a, b) = (gba.cpu.r[rdu], gba.cpu.r[rsu]);
        let v = adc(gba, a, b, true);
        res = set_reg(gba, rd, v);
    } else if op == 0b0110 {
        let (a, b) = (gba.cpu.r[rdu], gba.cpu.r[rsu]);
        let v = sbc(gba, a, b, true);
        res = set_reg(gba, rd, v);
    } else if op == 0b0111 {
        idle(gba, 1); // register-specified shift
        let (w, b) = (gba.cpu.r[rdu], gba.cpu.r[rsu] & 0xFFu32);
        let v = ror(gba, w, b, false, &mut barrel_carry);
        res = set_reg(gba, rd, v);
        gba.cpu.cpsr.set_carry(barrel_carry);
    } else if op == 0b1000 {
        res = gba.cpu.r[rdu] & gba.cpu.r[rsu];
    } else if op == 0b1001 {
        let b = gba.cpu.r[rsu];
        let v = sub(gba, 0u32, b, true);
        res = set_reg(gba, rd, v);
    } else if op == 0b1010 {
        let (a, b) = (gba.cpu.r[rdu], gba.cpu.r[rsu]);
        res = sub(gba, a, b, true);
    } else if op == 0b1011 {
        let (a, b) = (gba.cpu.r[rdu], gba.cpu.r[rsu]);
        res = add(gba, a, b, true);
    } else if op == 0b1100 {
        let v = gba.cpu.r[rdu] | gba.cpu.r[rsu];
        res = set_reg(gba, rd, v);
    } else if op == 0b1101 {
        let n = mul_i_cycles(gba.cpu.r[rdu], true);
        idle(gba, n); // thumb mul: Rd is the multiplier
        // Thumb MUL is MULS: C is the Booth remainder carry (arm.nim).
        let c = mul_booth_carry(mfShort, gba.cpu.r[rsu], gba.cpu.r[rdu], 0u64);
        gba.cpu.cpsr.set_carry(c);
        let v = gba.cpu.r[rsu] * gba.cpu.r[rdu];
        res = set_reg(gba, rd, v);
    } else if op == 0b1110 {
        let v = gba.cpu.r[rdu] & !gba.cpu.r[rsu];
        res = set_reg(gba, rd, v);
    } else {
        let v = !gba.cpu.r[rsu];
        res = set_reg(gba, rd, v);
    }
    set_neg_and_zero_flags(gba, res);
    step_thumb(gba);
}

pub fn thumb_move_compare_add_subtract<const op: u32>(gba: &mut Gba, instr: u32) {
    let rd = bits_range(instr, 8, 10) as isize;
    let offset = bits_range(instr, 0, 7);
    if op == 0b00 {
        set_reg(gba, rd, offset);
        let v = gba.cpu.r[rd as usize];
        set_neg_and_zero_flags(gba, v);
    } else if op == 0b01 {
        let a = gba.cpu.r[rd as usize];
        sub(gba, a, offset, true);
    } else if op == 0b10 {
        let a = gba.cpu.r[rd as usize];
        let v = add(gba, a, offset, true);
        set_reg(gba, rd, v);
    } else {
        let a = gba.cpu.r[rd as usize];
        let v = sub(gba, a, offset, true);
        set_reg(gba, rd, v);
    }
    step_thumb(gba);
}

// PORT: the const parameter `sub` shadows the fn `sub`, which is called by
// its path (`cpu::sub`) here.
pub fn thumb_add_subtract<const imm_flag: bool, const sub: bool>(gba: &mut Gba, instr: u32) {
    let imm = bits_range(instr, 6, 8);
    let rs = bits_range(instr, 3, 5) as isize;
    let rd = bits_range(instr, 0, 2) as isize;
    let operand = if imm_flag { imm } else { gba.cpu.r[imm as usize] };
    if sub {
        let a = gba.cpu.r[rs as usize];
        let v = cpu::sub(gba, a, operand, true);
        set_reg(gba, rd, v);
    } else {
        let a = gba.cpu.r[rs as usize];
        let v = add(gba, a, operand, true);
        set_reg(gba, rd, v);
    }
    step_thumb(gba);
}

pub fn thumb_move_shifted_register<const op: u32>(gba: &mut Gba, instr: u32) {
    let offset = bits_range(instr, 6, 10);
    let rs = bits_range(instr, 3, 5) as isize;
    let rd = bits_range(instr, 0, 2) as isize;
    let mut carry_out = gba.cpu.cpsr.carry();
    if op == 0b00 {
        let w = gba.cpu.r[rs as usize];
        let v = lsl(gba, w, offset, &mut carry_out);
        set_reg(gba, rd, v);
    } else if op == 0b01 {
        let w = gba.cpu.r[rs as usize];
        let v = lsr(gba, w, offset, true, &mut carry_out);
        set_reg(gba, rd, v);
    } else if op == 0b10 {
        let w = gba.cpu.r[rs as usize];
        let v = asr(gba, w, offset, true, &mut carry_out);
        set_reg(gba, rd, v);
    } else {
        // encodes thumb add/subtract
    }
    let v = gba.cpu.r[rd as usize];
    set_neg_and_zero_flags(gba, v);
    gba.cpu.cpsr.set_carry(carry_out);
    step_thumb(gba);
}

pub fn thumb_undefined(gba: &mut Gba, instr: u32) {
    // 0xE800-0xEFFF (ARMv5 BLX suffix), Bcc cond=0b1110, BX with H1 set and
    // the unassigned misc slots take the Undefined Instruction trap.
    und(gba);
}

// thumb.nim 377-407 (thumbLutBuilder, thumbLut) are thumb/thumb_lut.rs.

pub fn thumb_execute(gba: &mut Gba, instr: u32) {
    thumbLut[(instr >> 6) as usize](gba, instr);
}

#[inline(never)]
pub fn thumb_restore_runs_next(gba: &mut Gba) {
    // THUMB_RESTORE_RUNS_NEXT: the Thumb `cmp pc` has restored a T-clear
    // SPSR; run the halfword behind it as Thumb, then resume ARM at the word
    // holding the one after that.
    let next_word = gba.cpu.r[15] & !3u32; // (A+4) & ~3
    gba.cpu.cpsr.set_thumb(true);
    step_thumb(gba);
    // Fetched and dispatched here, not through read_instr and thumb_execute.
    let a = gba.cpu.r[15] - 4;
    let next = fetch_half(gba, a) as u32;
    thumbLut[(next >> 6) as usize](gba, next);
    if gba.cpu.cpsr.thumb() && !gba.cpu.refill_pending {
        gba.cpu.cpsr.set_thumb(false);
        set_reg(gba, 15, next_word);
    }
}
