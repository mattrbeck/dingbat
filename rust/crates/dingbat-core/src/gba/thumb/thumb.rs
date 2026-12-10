use super::*;

// THUMB instruction handlers (thumb.nim minus its LUT, lines 377-407, which
// is thumb/thumb_lut.rs). The `static` generic parameters are const generics
// in the Nim order (`static uint32` -> `u32`).

impl Gba {
    pub fn thumb_long_branch_link<const second_instr: bool>(&mut self, instr: u32) {
        let offset = bits_range(instr, 0, 10);
        if second_instr {
            let temp = self.cpu.r[15] - 2;
            let v = self.cpu.r[14] + (offset << 1);
            self.set_reg(15, v);
            self.set_reg(14, temp | 1u32);
        } else {
            let off_signed = ((offset << 5) as u16 as i16 as i32) >> 5;
            let v = (self.cpu.r[15] as isize + (off_signed << 12) as isize) as u32;
            self.set_reg(14, v);
            self.step_thumb();
        }
    }

    pub fn thumb_unconditional_branch(&mut self, instr: u32) {
        let offset = bits_range(instr, 0, 10);
        let off_signed = ((offset << 5) as u16 as i16 as i32) >> 4;
        if off_signed < 0 && off_signed as isize >= -(DYN_BODY_MAX + 4) {
            // A loop closed by an unconditional branch (waitloop.nim)
            let dest = (self.cpu.r[15] as isize + off_signed as isize) as u32;
            let end = self.cpu.r[15] - 4;
            if self.loop_worth::<false>(dest, end) {
                let end = self.cpu.r[15] - 4;
                self.analyze_loop::<false>(dest, end);
            }
        }
        let dest = (self.cpu.r[15] as isize + off_signed as isize) as u32;
        self.set_reg(15, dest);
    }

    pub fn thumb_software_interrupt(&mut self, instr: u32) {
        self.cpu.swi_count += 1;
        let use_hle = self.use_hle || (self.hle_after_bios && self.cpu.r[15] >= 0x08000000u32);
        let swi_num = bits_range(instr, 0, 7);
        // PORT: dropped when defined(switrace)
        #[cfg(feature = "biosdrvtrace")]
        {
            if let Some(h) = bdSwiHook.with(|c| c.get()) {
                h(self, swi_num);
            }
        }
        if use_hle && self.hle_takes(swi_num) {
            self.hle_swi(swi_num);
            self.step_thumb();
        } else {
            let lr = self.cpu.r[15] - 2;
            let old_cpsr = self.cpu.cpsr;
            self.switch_mode(modeSVC);
            self.cpu.spsr = old_cpsr;
            self.set_reg(14, lr);
            self.cpu.cpsr.set_irq_disable(true);
            self.cpu.cpsr.set_thumb(false);
            self.set_reg(15, 0x08u32);
        }
    }

    pub fn thumb_conditional_branch<const cond: u32>(&mut self, instr: u32) {
        let offset = bits_range(instr, 0, 7) as u8 as i8 as i32;
        let branch_dest = (self.cpu.r[15] as isize + (offset * 2) as isize) as u32;
        if self.check_cond(cond) {
            // Only a taken branch goes round the loop again.
            // PORT: `a and loop_worth(..)` as nested ifs (the same short circuit).
            if branch_dest < self.cpu.r[15] - 4 {
                let end = self.cpu.r[15] - 4;
                if self.loop_worth::<false>(branch_dest, end) {
                    let end = self.cpu.r[15] - 4;
                    self.analyze_loop::<false>(branch_dest, end);
                }
            }
            self.set_reg(15, branch_dest);
        } else {
            self.step_thumb();
        }
    }

    pub fn thumb_multiple_load_store<const load: bool>(&mut self, instr: u32) {
        let rb = bits_range(instr, 8, 10) as isize;
        let list = bits_range(instr, 0, 7);
        let mut address = self.cpu.r[rb as usize];
        if list != 0 {
            let final_addr = 4u32 * count_set_bits(list) as u32 + address;
            if load {
                // ldmia
                self.cpu.r[rb as usize] = final_addr; // writeback immediately
                for idx in 0..=7isize {
                    if bit(list, idx) {
                        let v = self.read_word(address);
                        self.set_reg(idx, v);
                        address += 4;
                    }
                }
                self.idle(1); // I cycle after the last transfer
            } else {
                // stmia
                let mut first_transfer = false;
                for idx in 0..=7isize {
                    if bit(list, idx) {
                        let v = self.cpu.r[idx as usize];
                        self.write_word(address, v);
                        address += 4;
                        if !first_transfer {
                            self.cpu.r[rb as usize] = final_addr; // writeback after first transfer
                        }
                        first_transfer = true;
                    }
                }
            }
        } else {
            // empty list edge case
            if load {
                let value = self.read_word(address);
                self.idle(1);
                self.set_reg(15, value);
            } else {
                let v = self.cpu.r[15] + 2;
                self.write_word(address, v);
            }
            self.set_reg(rb, address + 0x40u32);
        }
        if !(list == 0 && load) {
            self.step_thumb();
        }
    }

    pub fn thumb_push_pop_registers<const pop: bool, const pclr: bool>(&mut self, instr: u32) {
        let list = bits_range(instr, 0, 7);
        let mut address = self.cpu.r[13];
        if !pclr {
            if list == 0 {
                // Empty list: r15 alone is transferred and sp moves by 0x40.
                if pop {
                    let value = self.read_word(address);
                    self.idle(1);
                    self.set_reg(13, address + 0x40u32);
                    self.set_reg(15, value);
                } else {
                    address -= 0x40u32;
                    let v = self.cpu.r[15] + 2;
                    self.write_word(address, v);
                    self.set_reg(13, address);
                    self.step_thumb();
                }
                return;
            }
        }
        if pop {
            for idx in 0..=7isize {
                if bit(list, idx) {
                    let v = self.read_word(address);
                    self.set_reg(idx, v);
                    address += 4;
                }
            }
            if pclr {
                let value = self.read_word(address);
                address += 4;
                self.idle(1); // I cycle after the last transfer, before pipeline refill
                self.set_reg(15, value);
            } else {
                self.idle(1); // I cycle after the last transfer
            }
        } else {
            // PUSH is STMDB: the stores run upward from the lowest address, lr last.
            address -= 4u32 * (count_set_bits(list) + (if pclr { 1 } else { 0 })) as u32;
            let mut a = address;
            for idx in 0..=7isize {
                if bit(list, idx) {
                    let v = self.cpu.r[idx as usize];
                    self.write_word(a, v);
                    a += 4;
                }
            }
            if pclr {
                let v = self.cpu.r[14];
                self.write_word(a, v);
            }
        }
        self.set_reg(13, address);
        if !(pop && pclr) {
            self.step_thumb();
        }
    }

    pub fn thumb_add_offset_to_stack_pointer<const sign: bool>(&mut self, instr: u32) {
        let offset = bits_range(instr, 0, 6);
        if sign {
            let v = self.cpu.r[13] - (offset << 2);
            self.set_reg(13, v);
        } else {
            let v = self.cpu.r[13] + (offset << 2);
            self.set_reg(13, v);
        }
        self.step_thumb();
    }

    pub fn thumb_load_address<const source: bool>(&mut self, instr: u32) {
        let rd = bits_range(instr, 8, 10) as isize;
        let imm = bits_range(instr, 0, 7) << 2;
        self.cpu.r[rd as usize] = (if source { self.cpu.r[13] } else { self.cpu.r[15] & !2u32 }) + imm;
        self.step_thumb();
    }

    pub fn thumb_sp_relative_load_store<const load: bool>(&mut self, instr: u32) {
        let rd = bits_range(instr, 8, 10) as isize;
        let address = self.cpu.r[13] + (bits_range(instr, 0, 7) << 2);
        if load {
            let value = self.read_word_rotate(address);
            self.idle(1);
            self.set_reg(rd, value);
        } else {
            let v = self.cpu.r[rd as usize];
            self.write_word(address, v);
        }
        self.step_thumb();
    }

    pub fn thumb_load_store_halfword<const load: bool>(&mut self, instr: u32) {
        let rb = bits_range(instr, 3, 5) as isize;
        let rd = bits_range(instr, 0, 2) as isize;
        let address = self.cpu.r[rb as usize] + (bits_range(instr, 6, 10) << 1);
        if load {
            let value = self.read_half_rotate(address);
            self.idle(1);
            self.set_reg(rd, value);
        } else {
            let v = self.cpu.r[rd as usize] as u16;
            self.write_half(address, v);
        }
        self.step_thumb();
    }

    pub fn thumb_load_store_immediate_offset<const bq_and_load: u32>(&mut self, instr: u32) {
        let offset = bits_range(instr, 6, 10);
        let rb = bits_range(instr, 3, 5) as isize;
        let rd = bits_range(instr, 0, 2) as isize;
        let base_addr = self.cpu.r[rb as usize];
        if bq_and_load == 0b00 {
            // str
            let v = self.cpu.r[rd as usize];
            self.write_word(base_addr + (offset << 2), v);
        } else if bq_and_load == 0b01 {
            // ldr
            let value = self.read_word_rotate(base_addr + (offset << 2));
            self.idle(1);
            self.set_reg(rd, value);
        } else if bq_and_load == 0b10 {
            // strb
            let v = self.cpu.r[rd as usize] as u8;
            self.write_byte(base_addr + offset, v);
        } else {
            // ldrb
            let value = self.read_byte(base_addr + offset) as u32;
            self.idle(1);
            self.set_reg(rd, value);
        }
        self.step_thumb();
    }

    pub fn thumb_load_store_sign_extended<const hs: u32>(&mut self, instr: u32) {
        let ro = bits_range(instr, 6, 8) as isize;
        let rb = bits_range(instr, 3, 5) as isize;
        let rd = bits_range(instr, 0, 2) as isize;
        let address = self.cpu.r[rb as usize] + self.cpu.r[ro as usize];
        if hs == 0b00 {
            // strh
            let v = self.cpu.r[rd as usize] as u16;
            self.write_half(address, v);
        } else if hs == 0b01 {
            // ldsb
            let value = self.read_byte(address) as i8 as i32 as u32;
            self.idle(1);
            self.set_reg(rd, value);
        } else if hs == 0b10 {
            // ldrh
            let value = self.read_half_rotate(address);
            self.idle(1);
            self.set_reg(rd, value);
        } else {
            // ldsh
            let value = self.read_half_signed(address);
            self.idle(1);
            self.set_reg(rd, value);
        }
        self.step_thumb();
    }

    pub fn thumb_load_store_register_offset<const lb_and_bq: u32>(&mut self, instr: u32) {
        let ro = bits_range(instr, 6, 8) as isize;
        let rb = bits_range(instr, 3, 5) as isize;
        let rd = bits_range(instr, 0, 2) as isize;
        let address = self.cpu.r[rb as usize] + self.cpu.r[ro as usize];
        if lb_and_bq == 0b00 {
            // str
            let v = self.cpu.r[rd as usize];
            self.write_word(address, v);
        } else if lb_and_bq == 0b01 {
            // strb
            let v = self.cpu.r[rd as usize] as u8;
            self.write_byte(address, v);
        } else if lb_and_bq == 0b10 {
            // ldr
            let value = self.read_word_rotate(address);
            self.idle(1);
            self.set_reg(rd, value);
        } else {
            // ldrb
            let value = self.read_byte(address) as u32;
            self.idle(1);
            self.set_reg(rd, value);
        }
        self.step_thumb();
    }

    pub fn thumb_pc_relative_load(&mut self, instr: u32) {
        let imm = bits_range(instr, 0, 7);
        let rd = bits_range(instr, 8, 10) as isize;
        let a = (self.cpu.r[15] & !2u32) + (imm << 2);
        let value = self.read_word(a);
        self.idle(1);
        self.set_reg(rd, value);
        self.step_thumb();
    }

    // PORT: the forward declaration of thumb_restore_runs_next is not needed.

    pub fn thumb_high_reg_branch_exchange<const op: u32, const h1: bool, const h2: bool>(&mut self, instr: u32) {
        let mut rs = bits_range(instr, 3, 5) as isize;
        let mut rd = bits_range(instr, 0, 2) as isize;
        if h1 {
            rd += 8;
        }
        if h2 {
            rs += 8;
        }
        if op == 0b00 {
            let (a, b) = (self.cpu.r[rd as usize], self.cpu.r[rs as usize]);
            let v = self.add(a, b, false);
            self.set_reg(rd, v);
        } else if op == 0b01 {
            if h1 {
                if rd == 15 {
                    // Thumb hi-reg CMP with Rd=pc is a full SPSR->CPSR restore
                    // (mode bits included), no compare, no branch; in user/system
                    // mode it is a no-op.
                    let mode = CpuMode(self.cpu.cpsr.mode() as u8);
                    if mode != modeUSR && mode != modeSYS {
                        let new_spsr = self.cpu.spsr.0;
                        let was_irq_disabled = self.cpu.cpsr.irq_disable();
                        self.switch_mode(CpuMode((new_spsr & 0x1Fu32) as u8));
                        self.cpu.cpsr = PSR(new_spsr);
                        // switch_mode loaded the destination bank's SPSR; only
                        // unbanked modes need the CPSR mirror.
                        if mode_bank(CpuMode((new_spsr & 0x1Fu32) as u8)) == 0 {
                            self.cpu.spsr = self.cpu.cpsr;
                        }
                        if was_irq_disabled && !self.cpu.cpsr.irq_disable() {
                            // SPSR-restore path: no gate delay (see exception_return_restore).
                            self.schedule_interrupt_check(0);
                        }
                        if !self.cpu.cpsr.thumb() {
                            // T cleared: the halfword behind the compare runs as
                            // Thumb; ARM execution starts at the word holding the
                            // halfword after that.
                            if THUMB_RESTORE_RUNS_NEXT {
                                self.thumb_restore_runs_next();
                                return;
                            } else {
                                let v = self.cpu.r[15] & !3u32;
                                self.set_reg(15, v);
                                return;
                            }
                        }
                    }
                } else {
                    let (a, b) = (self.cpu.r[rd as usize], self.cpu.r[rs as usize]);
                    self.sub(a, b, true);
                }
            } else {
                let (a, b) = (self.cpu.r[rd as usize], self.cpu.r[rs as usize]);
                self.sub(a, b, true);
            }
        } else if op == 0b10 {
            let v = self.cpu.r[rs as usize];
            self.set_reg(rd, v);
        } else {
            // 0b11: BX
            if bit(self.cpu.r[rs as usize], 0) {
                let v = self.cpu.r[rs as usize];
                self.set_reg(15, v);
            } else {
                self.cpu.cpsr.set_thumb(false);
                let v = self.cpu.r[rs as usize];
                self.set_reg(15, v);
            }
        }
        // CMP never writes rd, so rd==15 is not a branch there.
        if op == 0b01 || (rd != 15 && op != 0b11) {
            self.step_thumb();
        }
    }

    pub fn thumb_alu_operations<const op: u32>(&mut self, instr: u32) {
        let rs = bits_range(instr, 3, 5) as isize;
        let rd = bits_range(instr, 0, 2) as isize;
        let mut barrel_carry = self.cpu.cpsr.carry(); // read/written only by the shift ops
        // The shifts take Rs's bottom byte, as ARM's register-specified shift does.
        let (rsu, rdu) = (rs as usize, rd as usize);
        let res: u32;
        if op == 0b0000 {
            let v = self.cpu.r[rdu] & self.cpu.r[rsu];
            res = self.set_reg(rd, v);
        } else if op == 0b0001 {
            let v = self.cpu.r[rdu] ^ self.cpu.r[rsu];
            res = self.set_reg(rd, v);
        } else if op == 0b0010 {
            self.idle(1); // register-specified shift
            let (w, b) = (self.cpu.r[rdu], self.cpu.r[rsu] & 0xFFu32);
            let v = self.lsl(w, b, &mut barrel_carry);
            res = self.set_reg(rd, v);
            self.cpu.cpsr.set_carry(barrel_carry);
        } else if op == 0b0011 {
            self.idle(1); // register-specified shift
            let (w, b) = (self.cpu.r[rdu], self.cpu.r[rsu] & 0xFFu32);
            let v = self.lsr(w, b, false, &mut barrel_carry);
            res = self.set_reg(rd, v);
            self.cpu.cpsr.set_carry(barrel_carry);
        } else if op == 0b0100 {
            self.idle(1); // register-specified shift
            let (w, b) = (self.cpu.r[rdu], self.cpu.r[rsu] & 0xFFu32);
            let v = self.asr(w, b, false, &mut barrel_carry);
            res = self.set_reg(rd, v);
            self.cpu.cpsr.set_carry(barrel_carry);
        } else if op == 0b0101 {
            let (a, b) = (self.cpu.r[rdu], self.cpu.r[rsu]);
            let v = self.adc(a, b, true);
            res = self.set_reg(rd, v);
        } else if op == 0b0110 {
            let (a, b) = (self.cpu.r[rdu], self.cpu.r[rsu]);
            let v = self.sbc(a, b, true);
            res = self.set_reg(rd, v);
        } else if op == 0b0111 {
            self.idle(1); // register-specified shift
            let (w, b) = (self.cpu.r[rdu], self.cpu.r[rsu] & 0xFFu32);
            let v = self.ror(w, b, false, &mut barrel_carry);
            res = self.set_reg(rd, v);
            self.cpu.cpsr.set_carry(barrel_carry);
        } else if op == 0b1000 {
            res = self.cpu.r[rdu] & self.cpu.r[rsu];
        } else if op == 0b1001 {
            let b = self.cpu.r[rsu];
            let v = self.sub(0u32, b, true);
            res = self.set_reg(rd, v);
        } else if op == 0b1010 {
            let (a, b) = (self.cpu.r[rdu], self.cpu.r[rsu]);
            res = self.sub(a, b, true);
        } else if op == 0b1011 {
            let (a, b) = (self.cpu.r[rdu], self.cpu.r[rsu]);
            res = self.add(a, b, true);
        } else if op == 0b1100 {
            let v = self.cpu.r[rdu] | self.cpu.r[rsu];
            res = self.set_reg(rd, v);
        } else if op == 0b1101 {
            let n = mul_i_cycles(self.cpu.r[rdu], true);
            self.idle(n); // thumb mul: Rd is the multiplier
            // Thumb MUL is MULS: C is the Booth remainder carry (arm.nim).
            let c = mul_booth_carry(mfShort, self.cpu.r[rsu], self.cpu.r[rdu], 0u64);
            self.cpu.cpsr.set_carry(c);
            let v = self.cpu.r[rsu] * self.cpu.r[rdu];
            res = self.set_reg(rd, v);
        } else if op == 0b1110 {
            let v = self.cpu.r[rdu] & !self.cpu.r[rsu];
            res = self.set_reg(rd, v);
        } else {
            let v = !self.cpu.r[rsu];
            res = self.set_reg(rd, v);
        }
        self.set_neg_and_zero_flags(res);
        self.step_thumb();
    }

    pub fn thumb_move_compare_add_subtract<const op: u32>(&mut self, instr: u32) {
        let rd = bits_range(instr, 8, 10) as isize;
        let offset = bits_range(instr, 0, 7);
        if op == 0b00 {
            self.set_reg(rd, offset);
            let v = self.cpu.r[rd as usize];
            self.set_neg_and_zero_flags(v);
        } else if op == 0b01 {
            let a = self.cpu.r[rd as usize];
            self.sub(a, offset, true);
        } else if op == 0b10 {
            let a = self.cpu.r[rd as usize];
            let v = self.add(a, offset, true);
            self.set_reg(rd, v);
        } else {
            let a = self.cpu.r[rd as usize];
            let v = self.sub(a, offset, true);
            self.set_reg(rd, v);
        }
        self.step_thumb();
    }

    // PORT: the const parameter `sub` shadows the fn `sub`, which is called by
    // its path (`cpu::sub`) here.
    pub fn thumb_add_subtract<const imm_flag: bool, const sub: bool>(&mut self, instr: u32) {
        let imm = bits_range(instr, 6, 8);
        let rs = bits_range(instr, 3, 5) as isize;
        let rd = bits_range(instr, 0, 2) as isize;
        let operand = if imm_flag { imm } else { self.cpu.r[imm as usize] };
        if sub {
            let a = self.cpu.r[rs as usize];
            let v = self.sub(a, operand, true);
            self.set_reg(rd, v);
        } else {
            let a = self.cpu.r[rs as usize];
            let v = self.add(a, operand, true);
            self.set_reg(rd, v);
        }
        self.step_thumb();
    }

    pub fn thumb_move_shifted_register<const op: u32>(&mut self, instr: u32) {
        let offset = bits_range(instr, 6, 10);
        let rs = bits_range(instr, 3, 5) as isize;
        let rd = bits_range(instr, 0, 2) as isize;
        let mut carry_out = self.cpu.cpsr.carry();
        if op == 0b00 {
            let w = self.cpu.r[rs as usize];
            let v = self.lsl(w, offset, &mut carry_out);
            self.set_reg(rd, v);
        } else if op == 0b01 {
            let w = self.cpu.r[rs as usize];
            let v = self.lsr(w, offset, true, &mut carry_out);
            self.set_reg(rd, v);
        } else if op == 0b10 {
            let w = self.cpu.r[rs as usize];
            let v = self.asr(w, offset, true, &mut carry_out);
            self.set_reg(rd, v);
        } else {
            // encodes thumb add/subtract
        }
        let v = self.cpu.r[rd as usize];
        self.set_neg_and_zero_flags(v);
        self.cpu.cpsr.set_carry(carry_out);
        self.step_thumb();
    }

    pub fn thumb_undefined(&mut self, instr: u32) {
        // 0xE800-0xEFFF (ARMv5 BLX suffix), Bcc cond=0b1110, BX with H1 set and
        // the unassigned misc slots take the Undefined Instruction trap.
        self.und();
    }

    // thumb.nim 377-407 (thumbLutBuilder, thumbLut) are thumb/thumb_lut.rs.

    pub fn thumb_execute(&mut self, instr: u32) {
        thumbLut[(instr >> 6) as usize](self, instr);
    }

    #[inline(never)]
    pub fn thumb_restore_runs_next(&mut self) {
        // THUMB_RESTORE_RUNS_NEXT: the Thumb `cmp pc` has restored a T-clear
        // SPSR; run the halfword behind it as Thumb, then resume ARM at the word
        // holding the one after that.
        let next_word = self.cpu.r[15] & !3u32; // (A+4) & ~3
        self.cpu.cpsr.set_thumb(true);
        self.step_thumb();
        // Fetched and dispatched here, not through read_instr and thumb_execute.
        let a = self.cpu.r[15] - 4;
        let next = self.fetch_half(a) as u32;
        thumbLut[(next >> 6) as usize](self, next);
        if self.cpu.cpsr.thumb() && !self.cpu.refill_pending {
            self.cpu.cpsr.set_thumb(false);
            self.set_reg(15, next_word);
        }
    }
}
