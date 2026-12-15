//! Port of `src/dingbat/gba/hle_sound.nim`: HLE of the BIOS-resident MP2K
//! sound driver.
//!
//! Provenance: every law here was established by running the real BIOS image
//! inside dingbat and observing what it does (register writes, RAM stores and
//! reads, cycle stamps), with probe ROMs that drive the driver through its SWIs
//! (tools/biosdrv: the *.c probes and compare.py; the biosdrv_probe harness).
//! No BIOS code was read or transcribed. Structure names follow GBATEK "BIOS
//! Sound Functions" (SoundArea, SoundDriverMode's bit fields).
//!
//! Costs are charged as measured with the SoundArea in IWRAM; every SoundArea
//! access adds its region's wait over IWRAM's one cycle (sd_x: an EWRAM area
//! pays +5 a word, +2 a byte or halfword; checked on Init, Mode, VSync,
//! VSyncOff and ChannelClear).
//!
//! Routines that wait for VCOUNT (Init, Mode with a rate) or run long with the
//! driver locked (Mode's and VSyncOff's buffer clear) run as stub-BIOS code, so
//! IRQs land at their true cycle and handlers see the lock: the HLE applies the
//! effects, parks the CPU in System mode (where the BIOS runs its routines, IRQ
//! mask from the caller) in the stub's delay loop or VCOUNT poll, and a `swi 0`
//! there traps back for the next phase (hle_swi 0x00). The caller's return
//! state is a frame on the System stack and the phase is r9, so a save state
//! taken mid-routine resumes it.

use super::*;

pub const SD_IDENT: u32 = 0x68736D53u32; // SoundArea ident when idle ('Smsh')
pub const SD_INFO_PTR: u32 = 0x03007FF0u32; // BIOS variable: the SoundArea pointer
pub const SD_BUF: u32 = 0x350u32; // pcmBuffer offset in the SoundArea
pub const SD_BUF_BYTES: u32 = 0xC60u32; // two 0x630-byte halves (FIFO A, FIFO B)
pub const SD_AREA_BYTES: u32 = 0xFB0u32;
// Stub-BIOS continuation code (hle_bios.s), ARM:
//   0x3900 subs r8, r8, #1 / bne 0x3900 / swi 0      delay loop
//   0x3910 ldrh r1, [r0, #6] / cmp r1, #159 / beq 0x3928   VCOUNT check,
//   0x391C ldrh r1, [r0, #6] / cmp r1, #159 / bne 0x391C   then the poll
//   0x3928 swi 0
// The real routine reads VCOUNT once, then polls every 7 cycles from 5 later
// (BD_IOREAD stamps); the stub's check-then-loop has that phase.
pub const SD_STUB_DELAY: u32 = 0x3900u32;
pub const SD_STUB_POLL: u32 = 0x3910u32;
pub const SD_TRAP_DELAY: u32 = 0x3910u32; // r15 while the delay loop's swi traps
pub const SD_TRAP_POLL: u32 = 0x3930u32; // r15 while the poll loop's swi traps
// Phases (r9) of a routine parked in the stub
pub const SD_PH_INIT: u32 = 1u32; // Init: setup done, rate registers next
pub const SD_PH_MODE_A: u32 = 2u32; // Mode: buffer clear done, rate fields next
pub const SD_PH_POLL: u32 = 3u32; // delay done, poll VCOUNT next
pub const SD_PH_VSOFF: u32 = 4u32; // VSyncOff: buffer clear done, unlock and return
pub const SD_PH_SM_DONE: u32 = 5u32; // SoundDriverMain: mixing time spent, unlock and return
pub const SD_PH_SFS_A: u32 = 6u32; // jump-list SampleFreqSet: rate fields next
pub const SD_PH_SFS_POLL: u32 = 7u32; // ... poll VCOUNT next, then return to lr
pub const SD_PH_SFS_B: u32 = 8u32; // ... Timer 0 stopped next
// The rate registers, one stage each at its real time (Init, Mode and
// SampleFreqSet alike): the routine in bits 8+ (1 Init, 2 Mode, 3 SFS)
pub const SD_PH_RR: u32 = 0x11u32; // Timer 0's reload next
pub const SD_PH_RD: u32 = 0x12u32; // the two sound DMAs, then the VCOUNT poll
// SoundDriverMain's callback returns (the real routine's lr values, 0x1DF1 and
// 0x1DF9, hold Thumb `swi 0` traps in the stub): r15 while they trap
pub const SD_TRAP_SM_FUNC: u32 = 0x1DF4u32;
pub const SD_TRAP_SM_CGB: u32 = 0x1DFCu32;
pub const SD_FRAME_WORDS: isize = 9; // r4-r9, r12, return address, caller CPSR
pub const SD_MAIN_FRAME_WORDS: isize = 15; // SoundDriverMain's depth below the dispatcher

// Samples per V-blank by rate index. 1-12 are GBATEK's table; 13 and 14 read
// 0xFFFF and 15 reads 31 on the real BIOS (tools/biosdrv/mode.c, init.c). Index
// 0 (only SampleFreqSet takes it: Mode keeps the rate) gives 61857, the entry
// before the table (jlist_iw.c).
pub const SD_SPV: [u32; 16] = [61857u32, 96, 132, 176, 224, 264, 304, 352, 448, 528, 608, 672, 704, 0xFFFF, 0xFFFF, 31];

impl Gba {
    /// Past the SWI's placed writes: pays what the dispatch still owes if they
    /// did not run that far; returns how far past the old timeline they ran.
    pub fn sd_settle(&mut self, over: isize) -> isize {
        self.sd_owed = 0;
        if over < 0 {
            self.idle(-over);
            return 0;
        }
        over
    }

    pub fn sd_pay(&mut self) {
        if self.sd_owed > 0 {
            self.idle(self.sd_owed);
        }
        self.sd_owed = 0;
    }

    #[inline]
    pub fn sd_elapsed(&self) -> isize {
        (self.scheduler.cycles as i64 + self.bus.cycles as i64 - self.sd_swi_t0) as isize
    }

    /// Runs on to just before `stamp` (the write's own cycle makes it). A write
    /// lands `stamp` cycles after the SWI's start, plus the caller region's N16
    /// wait (the dispatcher's read of the SWI number) and the SoundArea accesses
    /// before it, as the real routine's do (mode.c, init.c, romcall.c); one the
    /// HLE reaches later lands late.
    pub fn sd_at(&mut self, stamp: isize) {
        let e = self.sd_elapsed() + 1;
        if stamp > e {
            self.idle(stamp - e);
        }
    }

    #[inline]
    pub fn sd_n16x(&self) -> isize {
        self.bus.wait16_n[bits_range(self.cpu.r[15], 24, 27) as usize] as isize - 1
    }

    #[inline]
    pub fn sd_area(&mut self) -> u32 {
        self.read_word_internal(SD_INFO_PTR)
    }

    /// A null (BIOS-region) pointer reads the BIOS itself, which never matches.
    #[inline]
    pub fn sd_ident(&mut self, area: u32) -> u32 {
        if area < 0x02000000u32 {
            let o = (area & 0x3FFCu32) as usize;
            let b = &self.bus.bios;
            return b[o] as u32 | ((b[o + 1] as u32) << 8) | ((b[o + 2] as u32) << 16) | ((b[o + 3] as u32) << 24);
        }
        self.read_word_internal(area)
    }
}

// Every routine leaves r3 = 0x170 unless noted; a refusal leaves the ident word
// it read in r0, r1 or r3 (guard.c: all seven idents, null and valid pointers).
pub const SD_R3: u32 = 0x170u32;

impl Gba {
    #[inline]
    pub fn sd_x(&self, area: u32, word: bool) -> isize {
        let page = bits_range(area, 24, 27) as usize;
        if word { self.bus.wait32_n[page] as isize - 1 } else { self.bus.wait16_n[page] as isize - 1 }
    }
}

/// The driver divides with SWI 6's loop: each of its four divisions costs
/// div_body_cycles plus a fixed call overhead (mode.c, init.c: exact on all 15
/// rates).
#[inline]
pub fn sd_div_cost(n: u32, d: u32) -> isize {
    div_body_cycles(n, d)
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct SdRate {
    pub spv: u32,
    pub period: u32,
    pub freq: u32,
    pub divfreq: u32,
    pub reload: u32,
    pub cost: isize, // the four divisions' input-dependent part
}

/// SoundDriverMode's rate fields: period = 1584 / spv (pcmBuffer half / spv),
/// freq = (spv * 597275 + 5000) / 10000 in 32 bits (index 13's 48771 is the
/// wrapped product), divfreq = (2^24 / freq + 1) >> 1, and Timer 0 reloads
/// 0x10000 - 280896 / spv (a frame's cycles per sample). The real BIOS's stores
/// for all 15 indices. The divisions are signed: SampleFreqSet's index 0 makes
/// the product negative, freq -170906, divfreq -49 (jlist_iw.c).
pub fn sd_rate(index: u32) -> SdRate {
    let mut result = SdRate::default();
    let spv = SD_SPV[(index & 15) as usize];
    result.spv = spv;
    result.period = (1584u32 / spv) & 0xFF;
    let prod = (spv * 597275u32 + 5000u32) as i32;
    let freq = prod / 10000i32;
    result.freq = freq as u32;
    let q = if freq == 0 { 0i32 } else { 16777216i32 / freq };
    result.divfreq = ((q + 1) >> 1) as u32;
    result.reload = (0x10000u32 - 280896u32 / spv) & 0xFFFF;
    result.cost = sd_div_cost(1584, spv)
        + sd_div_cost((prod as i64).unsigned_abs() as u32, 10000)
        + sd_div_cost(16777216, (freq as i64).unsigned_abs() as u32)
        + sd_div_cost(280896, spv);
    result
}

impl Gba {
    pub fn sd_write_rate_fields(&mut self, area: u32, index: u32) -> SdRate {
        let result = sd_rate(index);
        self.write_byte_internal(area + 0x08, index as u8);
        self.write_word_internal(area + 0x10, result.spv);
        self.write_byte_internal(area + 0x0B, result.period as u8);
        self.write_word_internal(area + 0x14, result.freq);
        self.write_word_internal(area + 0x18, result.divfreq);
        result
    }

    #[inline]
    pub fn sd_rate_index(&self, routine: u32) -> u32 {
        match routine {
            1 => 4,
            2 => self.cpu.r[5],
            _ => self.cpu.r[7],
        }
    }

    pub fn sd_clear_buffer(&mut self, area: u32) {
        for o in (0u32..=SD_BUF_BYTES - 4).step_by(4) {
            self.write_word_internal(area + SD_BUF + o, 0);
        }
    }
}

// --- Stub continuation ---

// Net cost of a trap's own swi: hle_swi charged the dispatch and a refill the
// real routine does not run. Fitted with SD_ENTRY_SKEW to the first VCOUNT poll
// (Init reaches it through one trap, Mode through two); a cycle either way
// moves both polls.
knob!(SD_TRAP_COST: isize = 46);

impl Gba {
    #[inline]
    pub fn sd_stub_goto(&mut self, target: u32, step: u32) {
        let _ = self.set_reg(15, target - step);
    }

    /// `cycles` in the stub's delay loop (4 a pass, 2 for the last), then the
    /// trap; what the loop cannot express is charged up front.
    pub fn sd_delay(&mut self, cycles: isize, step: u32) {
        let mut n = (cycles + 2) / 4;
        if n < 1 {
            n = 1;
        }
        let mut rem = cycles - (4 * n - 2);
        if rem == 3 {
            // Three cycles ahead of the loop come out as four in some trap
            // contexts (BD_SWEEP: a Thumb trap, every fourth delay one long);
            // a pass more and one back is exact in every trap context
            n += 1;
            rem = -1;
        }
        if rem != 0 {
            self.add_cycles(rem);
        }
        self.cpu.r[8] = n as u32;
        self.sd_stub_goto(SD_STUB_DELAY, step);
    }
}

nim_enum! {
    /// What a routine leaves on the System stack below the dispatcher's words
    pub enum SdResid {
        None, Init, Mode, VsOff, Main,
    }
}

impl Gba {
    /// The real routine's pushes below the caller's sp as it leaves them (the
    /// 16 words below sp after each SWI): 0x170 at sp-12 for all, then the saved
    /// registers and the locals it stored. SoundDriverMain's mixing locals below
    /// sp-48 are not modelled.
    pub fn sd_resid(&mut self, usp: u32, kind: SdResid, area: u32, index: u32) {
        macro_rules! put {
            ($off:expr, $v:expr) => {{
                let a: u32 = usp - $off;
                let v: u32 = $v;
                self.write_word_internal(a, v);
            }};
        }
        if kind == SdResid::None {
            return;
        }
        put!(12, SD_R3);
        put!(16, self.cpu.r[7]);
        match kind {
            SdResid::Init => {
                put!(20, 0);
                put!(24, 0x16D3);
                put!(28, area);
                put!(32, self.cpu.r[4]);
            }
            SdResid::Mode => {
                put!(20, self.cpu.r[5]);
                put!(24, self.cpu.r[4]);
                if index != 0 {
                    put!(28, 0x1811);
                    put!(32, area);
                    put!(36, index << 16);
                    put!(40, 0x18AB);
                    put!(44, SD_IDENT);
                    put!(48, index << 16);
                }
            }
            SdResid::VsOff => {
                put!(20, 0);
                put!(24, 0x18AB);
                put!(28, self.cpu.r[5]);
                put!(32, self.cpu.r[4]);
            }
            SdResid::Main => {
                put!(20, self.cpu.r[6]);
                put!(24, self.cpu.r[5]);
                put!(28, self.cpu.r[4]);
                put!(32, 0x1F);
                put!(36, self.cpu.r[10]);
                put!(40, self.cpu.r[9]);
                put!(44, self.cpu.r[8]);
                put!(48, area);
            }
            SdResid::None => {}
        }
    }

    /// Parks the SWI's caller: its return state goes in a frame on the System
    /// stack below the dispatcher's {r2, lr}, and the CPU switches to System mode
    /// with the caller's IRQ mask. The nine-word frame sits at the bottom of
    /// `words`: SoundDriverMain's callbacks run 15 words below the dispatcher's,
    /// as on the real BIOS (swistk.c: the callbacks store their sp).
    /// Nim default `words = SD_FRAME_WORDS`.
    pub fn sd_park(&mut self, words: isize) {
        let step = if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
        let ret = self.cpu.r[15] - step;
        let caller = self.cpu.cpsr.0;
        // hle_swi charged the return's refill up front; a parked routine pays its
        // refill on the way out instead. What stays is the read of the SWI number
        // from the caller's code, N16 there.
        {
            let page = bits_range(ret, 24, 27) as usize;
            let bus = &self.bus;
            let refill = if self.cpu.cpsr.thumb() {
                bus.wait16_n[page] as isize + 2 * bus.wait16_s[page] as isize - 1
            } else {
                bus.wait32_n[page] as isize + bus.wait32_s[page] as isize + bus.wait16_s[page] as isize - 1
            };
            let n = -(refill - 2) + (bus.wait16_n[page] as isize - 1);
            self.add_cycles(n);
        }
        let fb = self.sys_sp() - 8 - (words * 4) as u32;
        let vals = [
            self.cpu.r[4],
            self.cpu.r[5],
            self.cpu.r[6],
            self.cpu.r[7],
            self.cpu.r[8],
            self.cpu.r[9],
            self.cpu.r[12],
            ret,
            caller,
        ];
        for (i, v) in vals.into_iter().enumerate() {
            self.write_word_internal(fb + (i * 4) as u32, v);
        }
        self.switch_mode(CpuMode::SYS);
        self.cpu.cpsr = PSR(0x1Fu32 | (caller & 0x80u32));
        self.cpu.r[13] = fb;
    }

    /// Nim defaults `r4 = 0'u32; r5 = 0'u32`.
    pub fn sd_enter(&mut self, phase: u32, delay: isize, r4: u32, r5: u32) {
        let step = if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
        self.sd_park(SD_FRAME_WORDS);
        self.cpu.r[4] = r4;
        self.cpu.r[5] = r5;
        self.cpu.r[9] = phase;
        self.sd_delay(delay, step);
    }

    /// Nim defaults `resid = SdResid::None; words = SD_FRAME_WORDS`.
    pub fn sd_leave(&mut self, exit_cost: isize, resid: SdResid, words: isize) {
        let step = if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
        let fb = self.cpu.r[13];
        let area = self.cpu.r[4];
        let index = self.cpu.r[5];
        let mut v = [0u32; SD_FRAME_WORDS as usize];
        for i in 0..SD_FRAME_WORDS as usize {
            v[i] = self.read_word_internal(fb + (i * 4) as u32);
        }
        self.cpu.r[4] = v[0];
        self.cpu.r[5] = v[1];
        self.cpu.r[6] = v[2];
        self.cpu.r[7] = v[3];
        self.cpu.r[8] = v[4];
        self.cpu.r[9] = v[5];
        self.cpu.r[12] = v[6];
        let usp = fb + (words * 4) as u32 + 8;
        let a = if resid == SdResid::Init { self.read_word_internal(SD_INFO_PTR) } else { area };
        self.sd_resid(usp, resid, a, index);
        self.cpu.r[2] = self.read_word_internal(usp - 8); // the dispatcher's pop
        self.cpu.r[14] = self.read_word_internal(usp - 4); // ... of the System lr too
        self.cpu.r[13] = usp;
        let caller = v[8];
        self.switch_mode(CpuMode((caller & 0x1Fu32) as u8));
        self.cpu.cpsr = PSR(caller);
        // Into the cartridge the real return's refill costs N - S less than the
        // pipeline's refill charges (romcall.c, ARM and Thumb, four WAITCNT
        // settings).
        let page = bits_range(v[7], 24, 27) as isize;
        let mut adj = 0isize;
        if (0x8..=0xD).contains(&page) {
            adj = self.bus.wait16_n[page as usize] as isize - self.bus.wait16_s[page as usize] as isize;
        }
        self.add_cycles(exit_cost - adj);
        self.bus.bios_latch = 0xE3A02004u32;
        self.sd_stub_goto(v[7], step);
    }

    /// Calls guest code at `target` (bit 0 = Thumb) with r0 = arg, returning to
    /// the stub trap at ret_lr. The real call reaches the callee later than this
    /// jump's refill, by its region and ISA (callee.c, callee2.c): 8 in the
    /// cartridge, 20 for ARM in EWRAM, 10 otherwise. Not modelled: an ARM callee
    /// at exactly 0x03000000 is reached 10 cycles sooner by the real call.
    pub fn sd_call(&mut self, target: u32, arg: u32, ret_lr: u32, step: u32) {
        let thumb = (target & 1u32) != 0;
        let page = bits_range(target, 24, 27);
        let late: isize = if (0x8..=0xD).contains(&page) {
            8
        } else if page == 0x2 && !thumb {
            20
        } else {
            10
        };
        self.idle(late);
        self.cpu.r[0] = arg;
        self.cpu.r[14] = ret_lr;
        self.cpu.cpsr.set_thumb(thumb);
        self.sd_stub_goto(target & !1u32, step);
    }
}

// --- The routines ---

// Cycle model, measured on the real BIOS with an IWRAM SoundArea and an IWRAM
// ARM caller (romcall.c covers other caller regions, sd_x other SoundArea
// regions), from the wrapper's pre-SWI marker (BD_MEMTRACE/BD_IOREAD stamps):
// - the first VCOUNT poll: Init 7893, Mode with a rate and no other field 6427,
//   both including the four rate divisions (sd_rate's cost; 531 at rate 4).
//   Exact for all 15 rate indices and all 16 field subsets (init.c, mode.c).
// - the lock stores: Mode's ident drops from +2 back to +1 at 5739, VSyncOff
//   unlocks at 5672 (both only split a delay; the totals do not move).
// The HLE-side constants are fitted to those, each exact (a cycle either way
// moves its stamp): SD_ENTRY_SKEW every parked routine's first poll;
// SD_POLL_TIMER the Timer 0 start (6 cycles after the poll that sees line 159);
// SD_POLL_EXIT and SD_VSOFF_EXIT the caller's next instruction (Mode 72, Init
// 74 cycles after the timer start; VSyncOff 5734 in all).
knob!(SD_MAIN_TO_FUNC: isize = 18);
knob!(SD_MAIN_TO_CGB: isize = 20);
knob!(SD_FUNC_TO_CGB: isize = 6);
knob!(SD_MIX_BASE: isize = 435);
// A pass's writes, from the trap that runs sd_mix: the model's running cost at
// each write, plus this.
knob!(SD_TW_OFF: isize = -316);
knob!(SD_TW_FIRST: isize = 26);
// SampleFreqSet (jlist.c, BD_MEMTRACE/BD_IOREAD stamps from the call at rate
// 1): the rate fields from +19, Timer 0 stopped at +518 after three of the four
// divisions, the first VCOUNT read at +727 after the fourth, the return 41
// after the timer start.
knob!(SD_SFS_FIELDS: isize = 19);
knob!(SD_SFS_STOP: isize = 77);
knob!(SD_SFS_POLL0: isize = 33);
knob!(SD_SFS_EXIT: isize = 8);
// The rate registers, the same law in SampleFreqSet, Mode and Init (jlist.c,
// mode.c, init.c): Timer 0's reload lands the fourth division + SD_RS_RELOAD
// (+ an EWRAM SoundArea word's wait) after the stop, the DMAs SD_RS_DMA after
// the reload, and the first VCOUNT read follows them.
knob!(SD_RS_RELOAD: isize = 19);
knob!(SD_RS_DMA: isize = 3);
knob!(SD_RS_POLL: isize = 3);
knob!(SD_RS_TAIL: isize = 18);
knob!(SD_RS_INIT: isize = 0);
// The routines' first register writes, from the SWI's start (sd_at)
knob!(SD_IN_DMA: isize = 40); // Init: the DMA stops, SOUNDCNT, the DMA addresses
knob!(SD_MO_BIAS: isize = 87); // Mode: the D/A bits after the other fields
knob!(SD_MO_DMA: isize = 26); // ... the DMA stop after them
knob!(SD_MO_DMA_B: isize = 39); // ... after the D/A write
knob!(SD_VS_DMA: isize = 66); // VSync's DMA restart
knob!(SD_VO_DMA: isize = 60); // VSyncOff's DMA stop
knob!(SD_MAIN_EXIT: isize = 60);
knob!(SD_TRAP_COST_T: isize = 56);
knob!(SD_INIT_POLL0: isize = 7893 - 531);
knob!(SD_MODE_POLL0: isize = 6427 - 531);
knob!(SD_MODE_CLEAR_END: isize = 5739);
knob!(SD_VSOFF_UNLOCK: isize = 5672);
knob!(SD_POLL_EXIT: isize = 39);
knob!(SD_VSOFF_EXIT: isize = 44);
knob!(SD_ENTRY_SKEW: isize = 75);
knob!(SD_POLL_TIMER: isize = -3);

impl Gba {
    pub fn sd_rate_tail(&self, r: SdRate, area: u32) -> isize {
        sd_div_cost(280896, r.spv) + SD_RS_RELOAD + SD_RS_DMA + SD_RS_TAIL + self.sd_x(area, true)
    }

    pub fn sd_rate_stop(&mut self, routine: u32, r: SdRate, area: u32) {
        self.write_half(0x04000102u32, 0);
        self.cpu.r[9] = SD_PH_RR | (routine << 8);
        let d = sd_div_cost(280896, r.spv) + SD_RS_RELOAD + self.sd_x(area, true);
        self.sd_delay(d, 4);
    }

    pub fn sd_init(&mut self) {
        let area = self.cpu.r[0];
        let e0 = self.sd_elapsed() + self.sd_owed;
        let p = SD_IN_DMA + self.sd_n16x();
        self.sd_at(p);
        self.write_half(0x040000C6u32, 0);
        self.sd_at(p + 2);
        self.write_half(0x040000D2u32, 0);
        self.sd_at(p + 8);
        self.write_half(0x04000084u32, 0x008Fu16);
        self.sd_at(p + 13);
        self.write_half(0x04000082u32, 0xA90Eu16);
        self.sd_at(p + 24);
        let v = (self.read_byte_internal(0x04000089u32) & 0x3Fu8) | 0x40u8;
        self.write_byte(0x04000089u32, v);
        self.sd_at(p + 27);
        self.write_word(0x040000BCu32, area + SD_BUF);
        self.sd_at(p + 34);
        self.write_word(0x040000C0u32, 0x040000A0u32);
        self.sd_at(p + 37);
        self.write_word(0x040000C8u32, area + SD_BUF + 0x630);
        self.sd_at(p + 45);
        self.write_word(0x040000CCu32, 0x040000A4u32);
        let el = self.sd_elapsed() - (e0 + 9);
        let over = self.sd_settle(el);
        self.write_word_internal(SD_INFO_PTR, area);
        for o in (0u32..=SD_AREA_BYTES - 4).step_by(4) {
            self.write_word_internal(area + o, 0);
        }
        self.write_byte_internal(area + 6, 8);
        self.write_byte_internal(area + 7, 15);
        self.write_word_internal(area + 0x38, 0x2425);
        for o in [0x28u32, 0x2C, 0x30, 0x3C] {
            self.write_word_internal(area + o, 0x1709);
        }
        self.write_word_internal(area + 0x34, 0x3738);
        // Area accesses: the clear (1004 words), six pointer words, the rate
        // fields (three words, two bytes) and the spv read back; two byte fields
        let x = 1014 * self.sd_x(area, true) + 4 * self.sd_x(area, false);
        let r = sd_rate(4);
        let d = SD_INIT_POLL0 + r.cost + x - SD_ENTRY_SKEW - self.sd_rate_tail(r, area) - SD_RS_INIT - over;
        self.sd_enter(SD_PH_INIT, d, 0, 0);
    }

    pub fn sd_mode(&mut self) {
        let area = self.sd_area();
        let mode = self.cpu.r[0];
        let ident = self.sd_ident(area);
        self.cpu.r[3] = SD_R3;
        if area < 0x02000000u32 || ident != SD_IDENT {
            self.cpu.r[1] = ident;
            self.sd_pay();
            self.idle(29);
            return;
        }
        self.cpu.r[1] = 0;
        self.write_word_internal(area, SD_IDENT + 1);
        // 143 cycles with no field set; per field, measured over all 16 subsets
        let mut cost = 143 - 82 + 2 * self.sd_x(area, true);
        let e0 = self.sd_elapsed() + self.sd_owed;
        let mut w = 0isize; // the register writes' own cycles
        // (the D/A write lands after the other fields, the DMA stop after it)
        let mut p = SD_MO_BIAS + self.sd_n16x() + 2 * self.sd_x(area, true);
        if (mode & 0xFFu32) != 0 {
            self.write_byte_internal(area + 5, (mode & 0x7F) as u8);
            cost += 2 + self.sd_x(area, false);
            p += 2 + self.sd_x(area, false);
        }
        if (mode & 0xF00u32) != 0 {
            self.write_byte_internal(area + 6, ((mode >> 8) & 0xF) as u8);
            for i in 0u32..12u32 {
                self.write_byte_internal(area + 0x50 + i * 0x40, 0);
            }
            cost += 87 + 13 * self.sd_x(area, false);
            p += 87 + 13 * self.sd_x(area, false);
        }
        if (mode & 0xF000u32) != 0 {
            self.write_byte_internal(area + 7, ((mode >> 12) & 0xF) as u8);
            cost += 1 + self.sd_x(area, false);
            p += 1 + self.sd_x(area, false);
        }
        if (mode & 0xF00000u32) != 0 {
            let hi = self.read_byte_internal(0x04000089u32);
            let nhi = (hi & 0x3Fu8) | ((((mode >> 20) & 3) << 6) as u8);
            self.sd_at(p);
            self.write_byte(0x04000089u32, nhi);
            w += 1;
            self.cpu.r[1] = nhi as u32;
            cost += 12; // + the register write's own cycle
            p += SD_MO_DMA_B - SD_MO_DMA;
        }
        let index = (mode >> 16) & 0xF;
        if index == 0 {
            let sp = self.sys_sp();
            self.sd_resid(sp, SdResid::Mode, area, 0);
            self.write_word_internal(area, SD_IDENT);
            self.cpu.r[0] = mode;
            let el = self.sd_elapsed() - (e0 + w);
            let over = self.sd_settle(el);
            let n = 0.max(cost + self.sd_x(area, true) - over);
            self.idle(n);
            return;
        }
        // Rate change: the VSyncOff body (nested lock, DMA off, counter 0, buffer
        // clear), then the rate fields and registers, then line 159
        self.write_word_internal(area, SD_IDENT + 2);
        p += SD_MO_DMA + 2 * self.sd_x(area, true);
        self.sd_at(p);
        self.write_half(0x040000C6u32, 0);
        self.sd_at(p + 2);
        self.write_half(0x040000D2u32, 0);
        let el = self.sd_elapsed() - (e0 + w + 2);
        let over = self.sd_settle(el);
        self.write_byte_internal(area + 4, 0);
        self.sd_clear_buffer(area);
        let x_clear = 792 * self.sd_x(area, true) + 4 * self.sd_x(area, true) + self.sd_x(area, false);
        let d = SD_MODE_CLEAR_END + (cost - (143 - 82)) + x_clear - SD_ENTRY_SKEW - over;
        self.sd_enter(SD_PH_MODE_A, d, area, index);
    }

    pub fn sd_vsync(&mut self) {
        let area = self.sd_area();
        let ident = self.sd_ident(area);
        if area < 0x02000000u32 || ident != SD_IDENT {
            self.cpu.r[0] = area; // (r1 is left as it was: regs.c)
            self.cpu.r[3] = ident;
            self.sd_pay();
            self.idle(16);
            return;
        }
        let old = self.read_byte_internal(area + 4);
        let cnt = old - 1u8;
        self.write_byte_internal(area + 4, cnt);
        if old <= 1 {
            // 125 cycles: the counter restarts at pcmDmaPeriod and both sound DMAs
            // are restarted (disable, re-enable: the source reloads)
            let period = self.read_byte_internal(area + 0x0B);
            self.write_byte_internal(area + 4, period);
            let e0 = self.sd_elapsed() + self.sd_owed;
            let p = SD_VS_DMA + self.sd_n16x() + self.sd_x(area, true) + 4 * self.sd_x(area, false);
            for (i, (a, v)) in
                [(0x040000C6u32, 0u16), (0x040000D2u32, 0u16), (0x040000C6u32, 0xB600u16), (0x040000D2u32, 0xB600u16)]
                    .into_iter()
                    .enumerate()
            {
                self.sd_at(p + 2 * i as isize);
                self.write_half(a, v);
            }
            self.cpu.r[0] = 0;
            self.cpu.r[1] = 0xB600;
            self.cpu.r[3] = 0x040000D2u32;
            let el = self.sd_elapsed() - (e0 + 4);
            let over = self.sd_settle(el);
            let n = 0.max(125 - 82 - 4 + self.sd_x(area, true) + 4 * self.sd_x(area, false) - over);
            self.idle(n);
        } else {
            self.cpu.r[0] = area;
            self.cpu.r[1] = cnt as u32;
            self.cpu.r[3] = SD_IDENT;
            self.sd_pay();
            let n = 105 - 82 + self.sd_x(area, true) + 2 * self.sd_x(area, false);
            self.idle(n);
        }
    }

    pub fn sd_vsync_off(&mut self) {
        let area = self.sd_area();
        let ident = self.sd_ident(area);
        if area < 0x02000000u32 || (ident != SD_IDENT && ident != SD_IDENT + 1) {
            self.cpu.r[0] = ident;
            self.cpu.r[3] = SD_R3;
            // An ident below 'Smsh' is refused three cycles sooner (two compares)
            self.sd_pay();
            self.idle(if area >= 0x02000000u32 && ident < SD_IDENT { 27 } else { 30 });
            return;
        }
        self.write_word_internal(area, ident + 1);
        let e0 = self.sd_elapsed() + self.sd_owed;
        let p = SD_VO_DMA + self.sd_n16x() + 2 * self.sd_x(area, true);
        self.sd_at(p);
        self.write_half(0x040000C6u32, 0);
        self.sd_at(p + 2);
        self.write_half(0x040000D2u32, 0);
        let el = self.sd_elapsed() - (e0 + 2);
        let over = self.sd_settle(el);
        self.write_byte_internal(area + 4, 0);
        self.sd_clear_buffer(area);
        let x = 792 * self.sd_x(area, true) + 3 * self.sd_x(area, true) + self.sd_x(area, false);
        self.sd_enter(SD_PH_VSOFF, SD_VSOFF_UNLOCK + x - SD_ENTRY_SKEW - over, area, 0);
    }

    pub fn sd_vsync_on(&mut self) {
        // No SoundArea check: both sound DMAs are armed as they stand
        self.write_half(0x040000C6u32, 0xB600u16);
        self.write_half(0x040000D2u32, 0xB600u16);
        self.cpu.r[0] = 0x040000C0u32;
        self.cpu.r[1] = 0xB600;
        self.idle(9 - 2); // 91 cycles around the swi; the two writes charged 2
    }

    pub fn sd_channel_clear(&mut self) {
        let area = self.sd_area();
        let ident = self.sd_ident(area);
        self.cpu.r[3] = SD_R3;
        if area < 0x02000000u32 || ident != SD_IDENT {
            self.cpu.r[0] = ident;
            self.idle(31);
            return;
        }
        self.cpu.r[1] = 0;
        for i in 0u32..12u32 {
            self.write_byte_internal(area + 0x50 + i * 0x40, 0);
        }
        self.cpu.r[0] = area + 0x350;
        // pushes r4-r7 (swistk.c)
        let usp = self.sys_sp();
        let vals = [self.cpu.r[4], self.cpu.r[5], self.cpu.r[6], self.cpu.r[7], SD_R3];
        for (i, v) in vals.into_iter().enumerate() {
            self.write_word_internal(usp - 28 + (i * 4) as u32, v);
        }
        let n = 232 - 82 + 4 * self.sd_x(area, true) + 12 * self.sd_x(area, false);
        self.idle(n);
    }

    // --- SoundDriverMain: the PCM mixer ---
    //
    // Laws (tools/biosdrv/mix.c with mixgen.py's scenarios, the driver's own
    // pcmBuffer after each pass):
    //  - the pass fills slot period - (counter - 1) of both halves, or slot 0
    //    when the counter is 0 or 1; signed and unchecked (a counter above
    //    period + 1 lands below the ring, smain.c).
    //  - reverb 0 clears the slot; otherwise each byte pair becomes
    //    (A + B + A' + B') * reverb >> 9 of this slot and the next (slot 0 after
    //    the ring's last), and a negative result gets one added (revfit,
    //    revfit2: a plain floor misses 40%, truncation toward zero 1%).
    //  - channels 0 .. maxChans-1 (SoundInfo +6) are visited; one with none of
    //    START/STOP/IEC/ENV (0xC7) set is skipped.
    //  - envelope per pass: START sets attack (phase 3) and ev 0 and falls into
    //    attack; attack adds the rate, reaching 255 moves to decay (2); decay is
    //    ev * rate >> 8, at or below sustain clamps there and moves to sustain
    //    (1); gain v = ev * (master + 1) >> 4, right = v * vr >> 8, left =
    //    v * vl >> 8.
    //  - each output byte adds sample * gain >> 8 (floor), wrapping at 8 bits;
    //    FIFO A (first half) takes the right gain, B the left.
    //  - fixed-rate channels (type & 8) take one source sample per output;
    //    others step a phase accumulator (+0x1C): before each output, while
    //    acc >= pcmFreq take the next sample and subtract; after it add the
    //    channel's frequency (+0x20). Their output is s0 + ((s1 - s0) *
    //    (acc * divFreq) >> 23), s1 the byte after s0 in memory (interp
    //    scenarios, exact at rates 1-12; truncating acc * divFreq by 4+ bits
    //    first, or a true division, misses).
    //  - a sample's end: count (+0x18) reaches 0 after the last byte is taken;
    //    a looping sample (WaveData +2 bit 14, status bit 0x10 from START)
    //    restarts at loopStart with count = size - loopStart; a one-shot stops
    //    the channel (status 0), mixing nothing more of it, with +0x18/+0x1C/
    //    +0x28 left as before the pass.
    //  - release (STOP): ev = ev * rate >> 8; at or below the echo volume
    //    (+0x0C) the channel stops when that is 0, else holds it with IEC set
    //    for echo-length (+0x0D) more passes, stopping at 0. START with STOP
    //    just stops. A stopped channel mixes nothing that pass and keeps its
    //    ev/er/el.

    #[inline]
    pub fn sd_s8(&mut self, a: u32) -> isize {
        self.read_byte_internal(a) as i8 as isize
    }
}

/// The resampler's cost for taking n source samples before an output, beyond
/// one that takes none: 9 per four, 3 for a pair, 6 for a single, 9 to enter, 4
/// more below four (tres, tfast, tfast2 scenarios, exact).
#[inline]
pub fn sd_adv_cost(n: isize) -> isize {
    if n == 0 {
        return 0;
    }
    let mut result = 9 + 9 * (n >> 2) + 3 * ((n >> 1) & 1) + 6 * (n & 1);
    if n < 4 {
        result += 4;
    }
    result
}

/// Extra cost of a loop wrap on the k-th (1-based) of n advances. Advances go
/// in fours, then a pair, then a single; a wrap costs by its group, and every
/// later group costs more (twrap, twrap2): single 7, pair 20, four 34; each
/// later four +31, a later pair +17, a later single +4.
#[inline]
pub fn sd_wrap_cost(n: isize, k: isize) -> isize {
    let fours = n >> 2;
    let pair = (n >> 1) & 1;
    let single = n & 1;
    let result;
    if k <= fours * 4 {
        let later = fours - 1 - (k - 1) / 4;
        result = 34 + 31 * later + (if pair != 0 { 17 } else { 0 }) + (if single != 0 { 4 } else { 0 });
    } else if k <= fours * 4 + 2 * pair {
        result = 20 + (if single != 0 { 4 } else { 0 });
    } else {
        result = 7;
    }
    result
}

// The mixer's cost model (the real BIOS's store and read stamps,
// tools/biosdrv/mixfit.py): the mixer's own cycles (base, measured with the
// SoundArea in IWRAM) and its accesses at their regions' waits: aw/ab a
// SoundArea word/byte, sw a WaveData header word, sb a sample byte (or the
// flags halfword). A channel's span runs from its status read to the next
// channel's; its first output is inside its setup.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct SdPath {
    pub base: isize,
    pub aw: isize,
    pub ab: isize,
    pub sw: isize,
    pub sb: isize,
}

const fn sd_path(base: isize, aw: isize, ab: isize, sw: isize, sb: isize) -> SdPath {
    SdPath { base, aw, ab, sw, sb }
}

// fixed-rate, looping sample; by envelope path (status before > after)
pub const SD_P_SUS: SdPath = sd_path(107, 2, 14, 2, 1); // 11>11: 144 at WAITCNT 0
pub const SD_P_DEC_REACH: SdPath = sd_path(117, 2, 17, 2, 1); // 12>11: 157
pub const SD_P_ENV_STEP: SdPath = sd_path(112, 2, 15, 2, 1); // 13>13, 12>12: 150-151
pub const SD_P_ATK_REACH: SdPath = sd_path(114, 2, 15, 2, 1); // 13>12: 152
pub const SD_P_REL: SdPath = sd_path(106, 2, 16, 2, 1); // x>5x: 145
pub const SD_P_REL_IEC: SdPath = sd_path(114, 2, 18, 2, 1); // 13>57: 155
pub const SD_P_IEC: SdPath = sd_path(97, 2, 16, 2, 1); // 57>57: 136
pub const SD_P_START: SdPath = sd_path(116, 5, 18, 3, 2); // 80>12: 173
pub const SD_P_START_ATK: SdPath = sd_path(115, 5, 17, 3, 2); // 80>13: 171
// A one-shot sample skips the loop bookkeeping: 10 fewer cycles and two header
// words (14 and two when starting); resampled channels add 28 (27 when
// starting), two SoundArea words and the second sample byte.
pub const SD_OUT_FIX: isize = 22; // per output beyond the first, + 4 ab + 1 sb
pub const SD_OUT_RES: isize = 31; // the same resampled, + 4 ab + 2 sb + advances
pub const SD_WRAP_FIX: isize = 8;
pub const SD_TAIL_FIX: isize = 32; // last output to the next status read, + 3 aw + 1 ab
pub const SD_TAIL_RES: isize = 29; // + 4 aw + 1 ab
pub const SD_TAIL_END: isize = 33; // a one-shot end mid-pass (+18 resampled), + aw + 2 ab
pub const SD_VISIT: isize = 21; // an idle channel, + aw + ab
// A channel that stops without mixing (mix_rel, each once, exact): note-on and
// note-off in one pass, the release reaching an echo volume of 0, the
// pseudo-echo running out.
pub const SD_OFF_START: isize = 33;
pub const SD_OFF_REL: isize = 58;
pub const SD_OFF_IEC: isize = 42;
knob!(SD_MIX_PRE: isize = 400);
knob!(SD_MIX_POST: isize = 70);

impl Gba {
    #[allow(unused_assignments, unused_variables)]
    pub fn sd_mix(&mut self, area: u32) -> isize {
        macro_rules! n16 {
            ($a:expr) => {
                (self.bus.wait16_n[bits_range($a, 24, 27) as usize] as isize)
            };
        }
        macro_rules! n32 {
            ($a:expr) => {
                (self.bus.wait32_n[bits_range($a, 24, 27) as usize] as isize)
            };
        }
        let aw = n32!(area);
        let ab = n16!(area);
        let spv = self.read_word_internal(area + 0x10);
        let cnt = self.read_byte_internal(area + 4) as isize;
        let period = self.read_byte_internal(area + 0x0B) as isize;
        let reverb = self.read_byte_internal(area + 5) as isize;
        let slot = if cnt >= 2 { period - cnt + 1 } else { 0 };
        let a0 = area + SD_BUF + ((slot as i32) * (spv as i32)) as u32;
        let b0 = a0 + 0x630;
        // the slot's writes, timed, for a sound DMA that drains it meanwhile
        let n = spv as usize;
        self.sd_tw_begin(a0, n);
        // (the slot multiply takes a cycle more for 256 samples or more)
        // (the SoundInfo reads before the mix: three words, four bytes)
        let mut result = SD_MIX_PRE + 3 * (aw - 1) + 4 * (ab - 1);
        if cnt >= 2 {
            result += 6;
            if spv >= 256 {
                result += 1;
            }
        }
        if reverb == 0 {
            for i in 0u32..spv {
                self.write_byte_internal(b0 + i, 0);
                self.write_byte_internal(a0 + i, 0);
                let t = SD_TW_OFF + result + (i / 16) as isize * (12 + 8 * aw);
                self.sd_tw_rec(n + i as usize, t, 0);
                self.sd_tw_rec(i as usize, t, 0);
            }
            // word stores, 16 bytes of each half per 20 cycles (smain.c: rates 1,
            // 4, 12), the 4 or 8 bytes over a multiple of 16 for 2 or 6 more
            // (rates 2 and 5: mix_interp4/5)
            result += (spv / 16) as isize * (12 + 8 * aw);
            let rest = (spv & 15) as isize;
            if rest != 0 {
                result += (rest / 4) * (2 + 2 * aw) - 2;
            }
        } else {
            // The other tap is the next slot, the ring's first after its last
            let nxt = if slot + 1 < period { spv } else { (-(slot as i32) * (spv as i32)) as u32 };
            for i in 0u32..spv {
                let x = self.sd_s8(b0 + i) + self.sd_s8(a0 + i) + self.sd_s8(b0 + nxt + i) + self.sd_s8(a0 + nxt + i);
                let mut y = (((x * reverb) >> 9) & 0xFF) as u8;
                if y >= 0x80u8 {
                    y += 1; // a negative byte moves one step toward zero
                }
                self.write_byte_internal(b0 + i, y);
                self.write_byte_internal(a0 + i, y);
                let t = SD_TW_OFF + result + i as isize * (22 + 6 * ab);
                self.sd_tw_rec(n + i as usize, t, y);
                self.sd_tw_rec(i as usize, t, y);
            }
            // four byte reads and two stores a sample: 28 each (smain.c)
            result += spv as isize * (22 + 6 * ab) - 1;
        }
        let pcmfreq = self.read_word_internal(area + 0x14);
        let divfreq = self.read_word_internal(area + 0x18);
        let master = self.read_byte_internal(area + 7) as isize;
        // maxChans above 12 visits 12; 0 counts down from 256 (mixgen.py misc;
        // Cyberdrive Zoids keeps 50 there and the real BIOS visits 12)
        let mut nch = self.read_byte_internal(area + 6) as isize;
        if nch > 12 {
            nch = 12;
        }
        if nch == 0 {
            nch = 256;
        }
        for c in 0..nch {
            let ch = area + 0x50 + (c as u32) * 0x40;
            let mut st = self.read_byte_internal(ch);
            if (st & 0xC7u8) == 0 {
                result += SD_VISIT + aw + ab;
                continue;
            }
            let wav = self.read_word_internal(ch + 0x24);
            let mut ev = self.read_byte_internal(ch + 9) as isize;
            let mut off = false;
            let mut off_cost = 0isize;
            let started = (st & 0x80u8) != 0;
            let mut path: SdPath;
            if started {
                if (st & 0x40u8) != 0 {
                    self.write_byte_internal(ch, 0); // note-on and note-off together
                    result += SD_OFF_START + aw + 2 * ab;
                    continue;
                }
                st = 0x03u8;
                if (self.read_half_internal(wav + 2) & 0x4000u16) != 0 {
                    st |= 0x10u8;
                }
                ev = 0;
                let v = self.read_word_internal(wav + 12);
                self.write_word_internal(ch + 0x18, v);
                self.write_word_internal(ch + 0x28, wav + 16);
                self.write_word_internal(ch + 0x1C, 0);
            }
            if (st & 0x04u8) != 0 {
                // Pseudo-echo hold: the level stays at the echo volume for
                // echo-length more passes
                let n = self.read_byte_internal(ch + 0x0D) - 1;
                self.write_byte_internal(ch + 0x0D, n);
                if n == 0 {
                    off = true;
                    off_cost = SD_OFF_IEC;
                }
                path = SD_P_IEC;
            } else if (st & 0x40u8) != 0 {
                ev = (ev * self.read_byte_internal(ch + 7) as isize) >> 8;
                let evol = self.read_byte_internal(ch + 0x0C) as isize;
                path = SD_P_REL;
                if ev <= evol {
                    if evol == 0 {
                        off = true;
                        off_cost = SD_OFF_REL;
                    } else {
                        st |= 0x04u8;
                        ev = evol;
                        path = SD_P_REL_IEC;
                    }
                }
            } else {
                match st & 3 {
                    3 => {
                        ev += self.read_byte_internal(ch + 4) as isize;
                        path = if started { SD_P_START_ATK } else { SD_P_ENV_STEP };
                        if ev >= 255 {
                            ev = 255;
                            st = (st & !3u8) | 2;
                            path = if started { SD_P_START } else { SD_P_ATK_REACH };
                        }
                    }
                    2 => {
                        ev = (ev * self.read_byte_internal(ch + 5) as isize) >> 8;
                        let sus = self.read_byte_internal(ch + 6) as isize;
                        path = SD_P_ENV_STEP;
                        if ev <= sus {
                            ev = sus;
                            st = (st & !3u8) | 1;
                            path = SD_P_DEC_REACH;
                        }
                    }
                    _ => {
                        path = SD_P_SUS;
                    }
                }
            }
            if off {
                self.write_byte_internal(ch, 0);
                result += off_cost + aw + 3 * ab;
                continue;
            }
            self.write_byte_internal(ch, st);
            self.write_byte_internal(ch + 9, ev as u8);
            let v = (ev * (master + 1)) >> 4;
            let er = (v * self.read_byte_internal(ch + 2) as isize) >> 8;
            let el = (v * self.read_byte_internal(ch + 3) as isize) >> 8;
            self.write_byte_internal(ch + 0x0A, er as u8);
            self.write_byte_internal(ch + 0x0B, el as u8);
            // Mix
            let mut count = self.read_word_internal(ch + 0x18);
            let mut cur = self.read_word_internal(ch + 0x28);
            let fixed = (self.read_byte_internal(ch + 1) & 0x08u8) != 0;
            let freq = self.read_word_internal(ch + 0x20);
            let mut acc = self.read_word_internal(ch + 0x1C);
            let loops = (st & 0x10u8) != 0;
            let lstart = self.read_word_internal(wav + 8);
            let size = self.read_word_internal(wav + 12);
            // The channel's setup (with its first output)
            let mut sw = path.sw;
            let mut cc = path.base;
            if !loops {
                if started {
                    cc -= 14;
                } else {
                    cc -= 10;
                }
                sw -= 2;
            }
            let mut caw = path.aw;
            let mut csb = path.sb;
            if !fixed {
                cc += if started { 27 } else { 28 };
                caw += 2;
                csb += 1;
            }
            let sw_c = n32!(wav);
            result += cc + caw * aw + path.ab * ab + sw * sw_c;
            let mut alive = true;
            let mut wrap_extra = 0isize;
            let mut k = 0isize;
            macro_rules! advance {
                ($nadv:expr) => {{
                    cur += 1;
                    count -= 1;
                    k += 1;
                    if count == 0 {
                        if loops {
                            cur = wav + 16 + lstart;
                            count = size - lstart;
                            wrap_extra += if fixed { SD_WRAP_FIX } else { sd_wrap_cost($nadv, k) };
                        } else {
                            alive = false;
                        }
                    }
                }};
            }
            let mut src_b = n16!(cur);
            for i in 0u32..spv {
                let mut nadv = 0isize;
                if !fixed {
                    // count this output's advances first (the cost depends on the count)
                    let mut t = acc;
                    while t >= pcmfreq {
                        t -= pcmfreq;
                        nadv += 1;
                    }
                    k = 0;
                    while acc >= pcmfreq && alive {
                        acc -= pcmfreq;
                        advance!(nadv);
                    }
                }
                if !alive {
                    break;
                }
                src_b = n16!(cur);
                if i > 0 {
                    // the output's own cost (its first is part of the setup)
                    if fixed {
                        result += SD_OUT_FIX + 4 * ab + src_b;
                    } else {
                        result += SD_OUT_RES + 4 * ab + 2 * src_b + sd_adv_cost(nadv);
                    }
                } else if !fixed && nadv > 0 {
                    result += sd_adv_cost(nadv) - 13;
                }
                if !fixed {
                    // the weight's multiplies end early: acc below 256, divFreq below 256
                    // (rates 10-12; interp3/6)
                    if acc < 256 {
                        result -= 1;
                    }
                    if divfreq < 256 {
                        result -= 1;
                    }
                }
                result += wrap_extra;
                wrap_extra = 0;
                if i == 0 {
                    result += csb * src_b;
                }
                let mut smp = self.sd_s8(cur);
                if !fixed {
                    // Linear interpolation toward the next byte in memory (past a loop
                    // end too: it reads beyond the sample, it does not wrap), weighted
                    // by acc * divFreq (SoundInfo +0x18, ~2^23 / pcmFreq) >> 23
                    let x = (acc * divfreq) as i32;
                    smp += ((((self.sd_s8(cur + 1) - smp) as i32) * x) >> 23) as isize;
                }
                let ya = (self.sd_s8(a0 + i) + ((smp * er) >> 8)) & 0xFF;
                let yb = (self.sd_s8(b0 + i) + ((smp * el) >> 8)) & 0xFF;
                self.write_byte_internal(b0 + i, yb as u8);
                self.write_byte_internal(a0 + i, ya as u8);
                // (the channel's first store comes SD_TW_FIRST before the end of its
                // setup's cost)
                let tw = SD_TW_OFF + result - (if i == 0 { SD_TW_FIRST } else { 0 });
                self.sd_tw_rec(n + i as usize, tw, yb as u8);
                self.sd_tw_rec(i as usize, tw, ya as u8);
                if fixed {
                    k = 0;
                    advance!(1);
                    if !alive {
                        break;
                    }
                } else {
                    acc += freq;
                }
            }
            if !alive {
                // A one-shot sample ran out: the channel stops; its position fields
                // keep their values from before the pass
                self.write_byte_internal(ch, 0);
                result += SD_TAIL_END + (if fixed { 0 } else { 18 }) + aw + 2 * ab;
                // resampled, in the pass that started it: 10 more (mix_rel)
                if started && !fixed {
                    result += 10;
                }
                continue;
            }
            result += wrap_extra;
            if fixed {
                result += SD_TAIL_FIX + 3 * aw + ab;
            } else {
                result += SD_TAIL_RES + 4 * aw + ab;
            }
            self.write_word_internal(ch + 0x18, count);
            self.write_word_internal(ch + 0x28, cur);
            if !fixed {
                self.write_word_internal(ch + 0x1C, acc);
            }
        }
        result += SD_MIX_POST;
        result
    }

    /// SoundDriverMain (SWI 0x1C): lock, call SoundInfo +0x20 with +0x24 when
    /// set, call +0x28 with the SoundInfo (always: a zero there jumps to the
    /// reset vector on the real BIOS too), mix, unlock (smain.c).
    pub fn sd_main(&mut self) {
        let area = self.sd_area();
        let ident = self.sd_ident(area);
        if area < 0x02000000u32 || ident != SD_IDENT {
            self.cpu.r[0] = area;
            self.cpu.r[3] = ident;
            self.idle(14);
            return;
        }
        let step = if self.cpu.cpsr.thumb() { 2u32 } else { 4u32 };
        self.write_word_internal(area, SD_IDENT + 1);
        self.sd_park(SD_MAIN_FRAME_WORDS);
        self.cpu.r[4] = area;
        let fn_ = self.read_word_internal(area + 0x20);
        // The callbacks see the flags of the routine's last compare: C for the
        // first, C and Z for +0x28 when +0x20 was skipped (smain.c)
        if fn_ != 0 {
            self.cpu.cpsr = PSR((self.cpu.cpsr.0 & 0x0FFFFFFFu32) | 0x20000000u32);
            let n = SD_MAIN_TO_FUNC + 4 * self.sd_x(area, true);
            self.idle(n);
            let arg = self.read_word_internal(area + 0x24);
            self.sd_call(fn_, arg, 0x1DF1, step);
        } else {
            self.cpu.cpsr = PSR((self.cpu.cpsr.0 & 0x0FFFFFFFu32) | 0x60000000u32);
            let n = SD_MAIN_TO_CGB + 4 * self.sd_x(area, true);
            self.idle(n);
            let target = self.read_word_internal(area + 0x28);
            self.sd_call(target, area, 0x1DF9, step);
        }
    }
}

// --- The jump list's functions (SoundGetJumpList, SWI 0x2A) ---
//
// Games whose own MP2K sequencer runs on the BIOS driver (Cyberdrive Zoids,
// Saibara Rieko no Dendou Mahjong) call these through the table SWI 0x2A copies
// out: score-command handlers taking (MusicPlayerInfo r0, track r1) with the
// track's command pointer (+0x40) at the command's parameters, and a few
// helpers. Each entry in the stub BIOS is a Thumb `swi 0` answered here,
// returning to lr. Behaviour from tools/biosdrv/jlist.c (patterned states),
// jlist2.c (random states) and jlrom.c (score and tone table in the
// cartridge); jlcmp.py runs any of them on both BIOSes, and every store and
// every call's time match. Track fields are named as in loveemu's MP2K summary.

pub const TR_FLAGS: u32 = 0x00u32;
pub const TR_LEVEL: u32 = 0x02u32;
pub const TR_REPN: u32 = 0x03u32;
pub const TR_KEY: u32 = 0x05u32;
pub const TR_KEYSH: u32 = 0x0Au32;
pub const TR_TUNE: u32 = 0x0Cu32;
pub const TR_BEND: u32 = 0x0Eu32;
pub const TR_BENDR: u32 = 0x0Fu32;
pub const TR_VOL: u32 = 0x12u32;
pub const TR_PAN: u32 = 0x14u32;
pub const TR_MODM: u32 = 0x16u32;
pub const TR_MOD: u32 = 0x17u32;
pub const TR_MODT: u32 = 0x18u32;
pub const TR_LFOS: u32 = 0x19u32;
pub const TR_LFODL: u32 = 0x1Bu32;
pub const TR_PRIO: u32 = 0x1Du32;
pub const TR_CHAN: u32 = 0x20u32;
pub const TR_TONE: u32 = 0x24u32;
pub const TR_CMD: u32 = 0x40u32;
pub const TR_STACK: u32 = 0x44u32;
pub const CH_TRACK: u32 = 0x2Cu32;
pub const CH_PREV: u32 = 0x30u32;
pub const CH_NEXT: u32 = 0x34u32;
pub const CH_KEY: u32 = 0x11u32;

nim_enum! {
    pub enum SdJl {
        Fine, Goto, Patt, Pend, Rept, Prio, Tempo, Keysh, Voice,
        Vol, Pan, Bend, Bendr, Lfos, Lfodl, Mod, Modt, Tune,
        Port, Endtie, RealClearChain, TrkVolPitSet, ChannelClear,
    }
}

/// The SoundDriver jump-list routine whose trap sits at `trap_pc`.
pub fn sd_jl_kind(trap_pc: u32) -> Option<SdJl> {
    Some(match trap_pc {
        0x2668 => SdJl::Fine,
        0x26D2 => SdJl::Goto,
        0x26F2 => SdJl::Patt,
        0x270C => SdJl::Pend,
        0x2720 => SdJl::Rept,
        0x274E => SdJl::Prio,
        0x2758 => SdJl::Tempo,
        0x276C => SdJl::Keysh,
        0x277E => SdJl::Voice,
        0x27AC => SdJl::Vol,
        0x27BE => SdJl::Pan,
        0x27D2 => SdJl::Bend,
        0x27E6 => SdJl::Bendr,
        0x27F8 => SdJl::Lfos,
        0x2808 => SdJl::Lfodl,
        0x2812 => SdJl::Mod,
        0x2822 => SdJl::Modt,
        0x283A => SdJl::Tune,
        0x284E => SdJl::Port,
        0x262C => SdJl::Endtie,
        0x23CA => SdJl::RealClearChain,
        0x15A0 => SdJl::TrkVolPitSet,
        0x23B4 => SdJl::ChannelClear,
        _ => return None,
    })
}

// Each function timed with its structures in EWRAM (jlist.c, jlist2.c) and in
// IWRAM (jlist_iw.c, jlist2_iw.c): these are the IWRAM times beyond the 32
// cycles an empty HLE call takes (the bd_callfn wrapper and the trap's return),
// and every access adds its region's wait (sd_xh/sd_xw), so a track in EWRAM or
// a score in the cartridge costs what it does on the real BIOS. The HLE makes
// the real routine's accesses, same count, widths and addresses
// (BD_MEMREAD/BD_MEMTRACE logs; a few re-reads exist only for that). Indexed
// by SdJl's ordinal.
pub const SD_JL_COST: [isize; 23] = [
    28,  // fine (empty chain)
    50,  // goto
    72,  // patt
    21,  // pend
    100, // rept
    37,  // prio
    46,  // tempo (47 for a tempo byte of 0x80 up: a longer multiply)
    44,  // keysh
    86,  // voice
    44,  // vol
    45,  // pan
    45,  // bend
    44,  // bendr
    41,  // lfos
    37,  // lfodl
    41,  // mod
    49,  // modt (a new value)
    45,  // tune
    44,  // port (+1 for the I/O write)
    35,  // endtie (no key byte, empty chain)
    31,  // RealClearChain
    58,  // TrkVolPitSet (no update)
    32,  // ChannelClear (sixteen word stores)
];
pub const SD_FINE_CH_ON: isize = 45; // a channel released by fine, 43 with nothing to
pub const SD_FINE_CH_OFF: isize = 43; // release, 4 more for each after the first
pub const SD_FINE_CH_NEXT: isize = 4;
pub const SD_PATT_END: isize = 10; // patt past level 3, then fine's costs
pub const SD_PEND_NONE: isize = 13; // pend at level 0
pub const SD_REPT_FOREVER: isize = 64; // rept with count 0
pub const SD_MODT_SAME: isize = 42; // modt with the value the track has
// RealClearChain on a channel with no track (jlist2.c; Cyberdrive Zoids' calls
// agree)
pub const SD_RCC_NONE: isize = 13;
pub const SD_ET_KEY: isize = 3; // endtie with a key byte
pub const SD_ET_ON: isize = 16; // a sounding channel endtie looks at, 11 for
pub const SD_ET_OFF: isize = 11; // another, 3 more for each after the first
pub const SD_ET_NEXT: isize = 3;
// TrkVolPitSet by path (jlist2.c, exact): the volume 63, 66 with the modulation
// on volume or pan, a cycle less when the pan clamps at 127 and two less at
// -128; the pitch 42, 46 with the modulation on pitch.
pub const SD_TVPS_VOL: isize = 63;
pub const SD_TVPS_VOL_MOD: isize = 66;
pub const SD_TVPS_PIT: isize = 42;
pub const SD_TVPS_PIT_MOD: isize = 46;

impl Gba {
    /// A byte/halfword access's wait over IWRAM's one cycle at `a`; none above
    /// the address space (jlist.c's store through a garbage pointer).
    #[inline]
    pub fn sd_xh(&self, a: u32) -> isize {
        if a >= 0x10000000u32 { 0 } else { self.bus.wait16_n[bits_range(a, 24, 27) as usize] as isize - 1 }
    }

    #[inline]
    pub fn sd_xw(&self, a: u32) -> isize {
        if a >= 0x10000000u32 { 0 } else { self.bus.wait32_n[bits_range(a, 24, 27) as usize] as isize - 1 }
    }
}

// Nim's dirty template `sd_acc_templates(bus, acc)`: defines, in the caller's
// scope, the accessors rb/sb/wb/rh/wh/rw/ww that add their region's wait to
// `acc`. Invoke as `sd_acc_templates!($ self acc);` (the `$` lets it define
// macros). Each evaluates in the Nim order: the address, the wait, then the
// value, then the access. The score and tone table in the cartridge pay their
// waits too (jlrom.c, exact at WAITCNT 0x4014, 0x4317 and 0).
macro_rules! sd_acc_templates {
    ($d:tt $gba:ident $acc:ident) => {
        #[allow(unused_macros)]
        macro_rules! rb {
                                                                                    ($d a:expr) => {{
                                                                                        let aa: u32 = $d a;
                                                                                        $acc += $gba.sd_xh(aa);
                                                                                        $gba.read_byte_internal(aa)
                                                                                    }};
                                                                                }
        #[allow(unused_macros)]
        macro_rules! sb {
                                                                                    ($d a:expr) => {{
                                                                                        let v: u8 = rb!($d a);
                                                                                        (v as i8) as isize
                                                                                    }};
                                                                                }
        #[allow(unused_macros)]
        macro_rules! wb {
                                                                                    ($d a:expr, $d v:expr) => {{
                                                                                        let aa: u32 = $d a;
                                                                                        $acc += $gba.sd_xh(aa);
                                                                                        let vv: u8 = $d v;
                                                                                        $gba.write_byte_internal(aa, vv)
                                                                                    }};
                                                                                }
        #[allow(unused_macros)]
        macro_rules! rh {
                                                                                    ($d a:expr) => {{
                                                                                        let aa: u32 = $d a;
                                                                                        $acc += $gba.sd_xh(aa);
                                                                                        $gba.read_half_internal(aa)
                                                                                    }};
                                                                                }
        #[allow(unused_macros)]
        macro_rules! wh {
                                                                                    ($d a:expr, $d v:expr) => {{
                                                                                        let aa: u32 = $d a;
                                                                                        $acc += $gba.sd_xh(aa);
                                                                                        let vv: u16 = $d v;
                                                                                        $gba.write_half_internal(aa, vv)
                                                                                    }};
                                                                                }
        #[allow(unused_macros)]
        macro_rules! rw {
                                                                                    ($d a:expr) => {{
                                                                                        let aa: u32 = $d a;
                                                                                        $acc += $gba.sd_xw(aa);
                                                                                        $gba.read_word_internal(aa)
                                                                                    }};
                                                                                }
        #[allow(unused_macros)]
        macro_rules! ww {
                                                                                    ($d a:expr, $d v:expr) => {{
                                                                                        let aa: u32 = $d a;
                                                                                        $acc += $gba.sd_xw(aa);
                                                                                        let vv: u32 = $d v;
                                                                                        $gba.write_word_internal(aa, vv)
                                                                                    }};
                                                                                }
    };
}

impl Gba {
    pub fn sd_jl_run(&mut self, kind: SdJl) -> isize {
        let mp = self.cpu.r[0];
        let tr = self.cpu.r[1];
        let mut acc = 0isize;
        sd_acc_templates!($ self acc);
        let mut result = SD_JL_COST[kind as usize];
        let mut partial = 0u32;
        let mut port_addr = 0u32;
        let mut ended_fine = false;
        macro_rules! ptr_at {
            // four byte reads, last byte first: the pointer need not be aligned
            ($a:expr) => {{
                let pa: u32 = $a;
                let b3 = rb!(pa + 3) as u32;
                let b2 = rb!(pa + 2) as u32;
                let b1 = rb!(pa + 1) as u32;
                let b0 = rb!(pa) as u32;
                partial = (b3 << 24) | (b2 << 16) | (b1 << 8);
                b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
            }};
        }
        macro_rules! cmd_byte {
            () => {{
                let p = rw!(tr + TR_CMD);
                ww!(tr + TR_CMD, p + 1);
                rb!(p)
            }};
        }
        macro_rules! flags_or {
            ($m:expr) => {
                wb!(tr + TR_FLAGS, rb!(tr + TR_FLAGS) | $m)
            };
        }
        macro_rules! fine {
            // Every channel on the track: an active one is released (STOP), each is
            // unlinked from the chain as RealClearChain does; then the track stops
            () => {{
                let mut c = rw!(tr + TR_CHAN);
                let mut first = true;
                while c != 0 {
                    let st = rb!(c);
                    if (st & 0xC7u8) != 0 {
                        wb!(c, st | 0x40u8);
                        result += SD_FINE_CH_ON;
                    } else {
                        result += SD_FINE_CH_OFF;
                    }
                    if !first {
                        result += SD_FINE_CH_NEXT;
                    }
                    first = false;
                    let t = rw!(c + CH_TRACK);
                    if t != 0 {
                        let next = rw!(c + CH_NEXT);
                        let prev = rw!(c + CH_PREV);
                        if prev != 0 {
                            ww!(prev + CH_NEXT, next);
                        } else {
                            ww!(t + TR_CHAN, next);
                        }
                        if next != 0 {
                            ww!(next + CH_PREV, prev);
                        }
                        ww!(c + CH_TRACK, 0);
                    }
                    c = rw!(c + CH_NEXT);
                }
                wb!(tr + TR_FLAGS, 0);
            }};
        }
        macro_rules! goto_at {
            ($p:expr) => {
                ww!(tr + TR_CMD, ptr_at!($p))
            };
        }
        match kind {
            SdJl::Fine => fine!(),
            SdJl::Goto => {
                goto_at!(rw!(tr + TR_CMD));
            }
            SdJl::Patt => {
                let lvl = rb!(tr + TR_LEVEL);
                if lvl < 3 {
                    let p = rw!(tr + TR_CMD);
                    ww!(tr + TR_STACK + (lvl as u32) * 4, p + 4);
                    wb!(tr + TR_LEVEL, rb!(tr + TR_LEVEL) + 1);
                    goto_at!(rw!(tr + TR_CMD));
                } else {
                    result = SD_PATT_END + SD_JL_COST[SdJl::Fine as usize];
                    ended_fine = true;
                    fine!(); // nesting past three levels ends the track
                }
            }
            SdJl::Pend => {
                let lvl = rb!(tr + TR_LEVEL);
                if lvl != 0 {
                    wb!(tr + TR_LEVEL, lvl - 1);
                    ww!(tr + TR_CMD, rw!(tr + TR_STACK + ((lvl - 1) as u32) * 4));
                } else {
                    result = SD_PEND_NONE;
                }
            }
            SdJl::Rept => {
                let p = rw!(tr + TR_CMD);
                let cnt = rb!(p);
                if cnt == 0 {
                    // 0 repeats for ever: past the count, then the pointer
                    result = SD_REPT_FOREVER;
                    ww!(tr + TR_CMD, p + 1);
                    goto_at!(rw!(tr + TR_CMD));
                } else {
                    let n = rb!(tr + TR_REPN) + 1;
                    if n < cnt {
                        wb!(tr + TR_REPN, n);
                        let _ = cmd_byte!();
                        goto_at!(rw!(tr + TR_CMD));
                    } else {
                        // the last pass: the same accesses, the pointer skipped
                        wb!(tr + TR_REPN, 0);
                        let _ = cmd_byte!();
                        let _ = rw!(tr + TR_CMD);
                        let _ = ptr_at!(p + 1);
                        ww!(tr + TR_CMD, p + 5);
                    }
                }
            }
            SdJl::Prio => wb!(tr + TR_PRIO, cmd_byte!()),
            SdJl::Tempo => {
                let d = (cmd_byte!() as u32) * 2;
                if d > 255 {
                    result += 1;
                }
                wh!(mp + 0x1C, d as u16);
                let u = rh!(mp + 0x1E) as u32;
                wh!(mp + 0x20, ((d * u) >> 8) as u16);
            }
            SdJl::Keysh => {
                wb!(tr + TR_KEYSH, cmd_byte!());
                flags_or!(0x0Cu8);
            }
            SdJl::Voice => {
                let b = cmd_byte!();
                let src = rw!(mp + 0x30) + (b as u32) * 12;
                for i in 0u32..3u32 {
                    ww!(tr + TR_TONE + i * 4, rw!(src + i * 4));
                }
            }
            SdJl::Vol => {
                wb!(tr + TR_VOL, cmd_byte!());
                flags_or!(0x03u8);
            }
            SdJl::Pan => {
                wb!(tr + TR_PAN, cmd_byte!() - 0x40);
                flags_or!(0x03u8);
            }
            SdJl::Bend => {
                wb!(tr + TR_BEND, cmd_byte!() - 0x40);
                flags_or!(0x0Cu8);
            }
            SdJl::Bendr => {
                wb!(tr + TR_BENDR, cmd_byte!());
                flags_or!(0x0Cu8);
            }
            SdJl::Lfos => {
                let b = cmd_byte!();
                wb!(tr + TR_LFOS, b);
                if b == 0 {
                    wb!(tr + TR_MODM, 0);
                }
            }
            SdJl::Lfodl => wb!(tr + TR_LFODL, cmd_byte!()),
            SdJl::Mod => {
                let b = cmd_byte!();
                wb!(tr + TR_MOD, b);
                if b == 0 {
                    wb!(tr + TR_MODM, 0);
                }
            }
            SdJl::Modt => {
                // a new target sets the update flags; the same one changes nothing
                let b = cmd_byte!();
                if rb!(tr + TR_MODT) != b {
                    wb!(tr + TR_MODT, b);
                    flags_or!(0x0Fu8);
                } else {
                    result = SD_MODT_SAME;
                }
            }
            SdJl::Tune => {
                wb!(tr + TR_TUNE, cmd_byte!() - 0x40);
                flags_or!(0x0Cu8);
            }
            SdJl::Port => {
                // two bytes read, the pointer written once
                let p = rw!(tr + TR_CMD);
                let off = rb!(p);
                let v = rb!(p + 1);
                ww!(tr + TR_CMD, p + 2);
                port_addr = 0x04000060u32 + off as u32;
                // `bus[port_addr] = v` with v: uint8
                self.write_byte(port_addr, v);
            }
            SdJl::Endtie => {
                let p = rw!(tr + TR_CMD);
                let b = rb!(p);
                let key: u8;
                if b < 0x80 {
                    key = b;
                    wb!(tr + TR_KEY, b);
                    ww!(tr + TR_CMD, p + 1);
                    result += SD_ET_KEY;
                } else {
                    key = rb!(tr + TR_KEY);
                }
                let mut c = rw!(tr + TR_CHAN);
                let mut first = true;
                while c != 0 {
                    let st = rb!(c);
                    if !first {
                        result += SD_ET_NEXT;
                    }
                    first = false;
                    // the first sounding channel (status & 0x83) on the key stops,
                    // unless it is stopping already; either way the search ends there
                    if (st & 0x83u8) != 0 {
                        result += SD_ET_ON;
                        if rb!(c + CH_KEY) == key {
                            if (st & 0x40u8) == 0 {
                                wb!(c, st | 0x40u8);
                            }
                            break;
                        }
                    } else {
                        result += SD_ET_OFF;
                    }
                    c = rw!(c + CH_NEXT);
                }
            }
            SdJl::TrkVolPitSet => {
                // The track's volume/pan (flags bit 0) and pitch (bit 2) updates,
                // both flags then cleared (jlist2.c, every result byte matched):
                //   x = vol * volX >> 5, + modM when modT = 1 (added, not scaled);
                //   y = 2 * pan + panX, + modM when modT = 2, clamped to -128..127;
                //   volMR = (y + 128) * x >> 8, volML = (127 - y) * x >> 8;
                //   p = 4 * (tune + bend * bendRange) + 256 * (keyShift + keyShiftX)
                //       + pitX, + 16 * modM when modT = 0; keyM = p >> 8, pitM = p & 0xFF.
                // It also reads the SoundInfo pointer and SoundInfo +0x3C each time.
                let fl = rb!(tr + TR_FLAGS);
                if (fl & 1u8) != 0 {
                    let mut x = ((rb!(tr + TR_VOL) as isize) * (rb!(tr + 0x13) as isize)) >> 5;
                    let modt = rb!(tr + TR_MODT);
                    if modt == 1 {
                        x += sb!(tr + TR_MODM);
                    }
                    let mut y = 2 * sb!(tr + TR_PAN) + sb!(tr + 0x15);
                    if modt == 2 {
                        y += sb!(tr + TR_MODM);
                    }
                    if y > 127 {
                        y = 127;
                        result -= 1;
                    } else if y < -128 {
                        y = -128;
                        result -= 2;
                    }
                    wb!(tr + 0x10, ((((y + 128) * x) >> 8) & 0xFF) as u8);
                    wb!(tr + 0x11, ((((127 - y) * x) >> 8) & 0xFF) as u8);
                    result += if modt == 1 || modt == 2 { SD_TVPS_VOL_MOD } else { SD_TVPS_VOL };
                }
                if (fl & 4u8) != 0 {
                    let mut p = 4 * (sb!(tr + TR_TUNE) + sb!(tr + TR_BEND) * (rb!(tr + TR_BENDR) as isize))
                        + 256 * (sb!(tr + TR_KEYSH) + sb!(tr + 0x0B))
                        + (rb!(tr + 0x0D) as isize);
                    let modt = rb!(tr + TR_MODT);
                    if modt == 0 {
                        p += 16 * sb!(tr + TR_MODM);
                    }
                    wb!(tr + 0x08, ((p >> 8) & 0xFF) as u8);
                    wb!(tr + 0x09, (p & 0xFF) as u8);
                    result += if modt == 0 { SD_TVPS_PIT_MOD } else { SD_TVPS_PIT };
                }
                let _ = rw!(rw!(SD_INFO_PTR) + 0x3C);
                wb!(tr + TR_FLAGS, rb!(tr + TR_FLAGS) & !5u8);
            }
            SdJl::RealClearChain => {
                let c = self.cpu.r[0];
                let t = rw!(c + CH_TRACK);
                if t != 0 {
                    let next = rw!(c + CH_NEXT);
                    let prev = rw!(c + CH_PREV);
                    if prev != 0 {
                        ww!(prev + CH_NEXT, next);
                    } else {
                        ww!(t + TR_CHAN, next);
                        result -= 1; // the head: a cycle less
                    }
                    if next != 0 {
                        ww!(next + CH_PREV, prev);
                    }
                    ww!(c + CH_TRACK, 0);
                } else {
                    result = SD_RCC_NONE;
                }
            }
            SdJl::ChannelClear => {
                // Entry 35: zero the 64-byte channel at r0 as four 16-byte bursts, r0
                // left past it, r1-r3 cleared, r12 holding the caller's r4, the flags
                // of a zero result (jlist.c / jlist_iw.c: 144 cycles with the channel
                // in EWRAM, 64 in IWRAM)
                let c = self.cpu.r[0];
                for i in 0u32..16u32 {
                    ww!(c + i * 4, 0);
                }
                self.cpu.r[0] = c + 64;
                self.cpu.r[1] = 0;
                self.cpu.r[2] = 0;
                self.cpu.r[3] = 0;
                self.cpu.r[12] = self.cpu.r[4];
                self.cpu.cpsr.set_negative(false);
                self.cpu.cpsr.set_zero(true);
            }
        }
        result += acc;
        // What the real routine leaves below sp (jlist_stk.c): fine pushes r4, r5
        // and lr (so does patt past level 3, which ends in it); goto, patt and
        // rept lr and, below it, the pointer's top three bytes (<< 8) as their
        // byte reader held them; the one-byte commands r0 (port the register's
        // address); endtie r4 and lr; TrkVolPitSet r4, r5, r7 and lr; pend and
        // RealClearChain nothing.
        let sp = self.cpu.r[13];
        macro_rules! put {
            ($off:expr, $v:expr) => {{
                let a: u32 = sp - $off;
                let v: u32 = $v;
                self.write_word_internal(a, v);
            }};
        }
        macro_rules! put_fine {
            () => {{
                put!(12, self.cpu.r[4]);
                put!(8, self.cpu.r[5]);
                put!(4, self.cpu.r[14]);
            }};
        }
        match kind {
            SdJl::Fine => put_fine!(),
            SdJl::Goto | SdJl::Rept => {
                put!(8, partial);
                put!(4, self.cpu.r[14]);
            }
            SdJl::Patt => {
                if ended_fine {
                    put_fine!();
                } else {
                    put!(8, partial);
                    put!(4, self.cpu.r[14]);
                }
            }
            SdJl::Prio
            | SdJl::Tempo
            | SdJl::Keysh
            | SdJl::Voice
            | SdJl::Vol
            | SdJl::Pan
            | SdJl::Bend
            | SdJl::Bendr
            | SdJl::Lfos
            | SdJl::Lfodl
            | SdJl::Mod
            | SdJl::Modt
            | SdJl::Tune => put!(4, self.cpu.r[0]),
            SdJl::Port => put!(4, port_addr),
            SdJl::Endtie => {
                put!(8, self.cpu.r[4]);
                put!(4, self.cpu.r[14]);
            }
            SdJl::TrkVolPitSet => {
                put!(16, self.cpu.r[4]);
                put!(12, self.cpu.r[5]);
                put!(8, self.cpu.r[7]);
                put!(4, self.cpu.r[14]);
            }
            SdJl::Pend | SdJl::RealClearChain | SdJl::ChannelClear => {}
        }
        result
    }
}

// --- TrackStop and FadeOutBody: loops that call the game ---
//
// TrackStop (entry 31, r1 = track) on an active track (flags bit 7) walks its
// channel chain: every channel with a nonzero status gets status 0 and track
// pointer 0, after a call to SoundInfo +0x2C (CgbOscOff) with the channel's
// type & 7 when that is nonzero (a CGB channel); the call comes before the
// status store (jlist2.c, a logging game function at +0x2C). The track's channel
// pointer becomes 0, its flags stay; an inactive track is untouched.
// FadeOutBody (entry 32, r0 = MusicPlayerInfo): nothing when fadeOI (+0x24) is
// 0; else fadeOC (+0x26) counts down, and at 0 fadeOV (+0x28) drops by 16. If
// that leaves it 0 or negative (s16) every track (count +0x08, from +0x2C, 0x50
// apart) is stopped as above and its flags cleared, fadeOC staying 0; else
// fadeOC reloads from fadeOI and each active track gets volX (+0x13) =
// fadeOV >> 2 and flags | 3. No fade-in bit, no status change (jlist2.c).
// Stacks as the real routines leave them (jlist_stk.c, jlist2_stk.c):
// TrackStop pushes r4, r5, r6 and lr; FadeOutBody r4-r7 and lr and calls
// TrackStop per track (lr 0x1569) with the track in r4, the tracks left in r5,
// 0 in r6; CgbOscOff is called with lr 0x2413 and the channel in r4. The loop
// state lives in r4-r7 (callee-saved) while the game's function runs: r4 the
// channel, r5 the track, r6 0 for a lone TrackStop or the MusicPlayerInfo, r7
// the tracks left (FadeOutBody).
// Costs as the jump list's (jlist2.c, jlist2_iw.c): TrackStop 28 on an inactive
// track, 35 on an active one, then per channel 11 (status 0) or 21, 3 more for
// each after the first, 7 before a CGB channel's call (the BIOS's dummy then
// totals 17 with sd_call's entry and the trap); FadeOutBody 29 with fadeOI 0,
// 38 counting down, 64 + 13 per inactive track + 21 per active one setting
// volumes, 58 + 39 per inactive + 46 per active (+ its chain) stopping.

pub const SD_TS_RET: u32 = 0x2412u32; // CgbOscOff's return (Thumb `swi 0`)
pub const SD_TS_RET_TRAP: u32 = SD_TS_RET + 4; // r15 while it traps
pub const SD_FO_TS_LR: u32 = 0x1569u32; // FadeOutBody's calls of TrackStop
pub const SD_TS_OFF: isize = 28;
pub const SD_TS_ON: isize = 35;
pub const SD_TS_CH0: isize = 11;
pub const SD_TS_CH: isize = 21;
pub const SD_TS_NEXT: isize = 3;
pub const SD_TS_CGB: isize = 7;
pub const SD_FO_OFF: isize = 29;
pub const SD_FO_COUNT: isize = 38;
pub const SD_FO_VOL: isize = 64;
pub const SD_FO_VOL_OFF: isize = 13;
pub const SD_FO_VOL_ON: isize = 21;
pub const SD_FO_STOP: isize = 58;
pub const SD_FO_STOP_OFF: isize = 39;
pub const SD_FO_STOP_ON: isize = 46;

impl Gba {
    pub fn sd_jl_return(&mut self) {
        let lr = self.cpu.r[14];
        self.cpu.cpsr.set_thumb((lr & 1u32) != 0);
        self.sd_stub_goto(lr & !1u32, 2);
    }

    pub fn sd_push(&mut self, regs: &[u32]) {
        let sp = self.cpu.r[13] - (regs.len() * 4) as u32;
        for (i, &v) in regs.iter().enumerate() {
            self.write_word_internal(sp + (i * 4) as u32, v);
        }
        self.cpu.r[13] = sp;
    }

    /// FadeOutBody: TrackStop's frame for the track at r5 (sp at FadeOutBody's
    /// frame - 16 while it runs).
    pub fn sd_ts_track(&mut self) {
        let fb = self.cpu.r[13];
        let r5 = self.cpu.r[5];
        self.write_word_internal(fb - 16, r5);
        let r7 = self.cpu.r[7];
        self.write_word_internal(fb - 12, r7);
        self.write_word_internal(fb - 8, 0);
        self.write_word_internal(fb - 4, SD_FO_TS_LR);
    }

    /// Runs the stop loop from channel r4 of track r5 until a CGB channel needs
    /// the game's CgbOscOff (called; SD_TS_RET resumes) or the work is done.
    pub fn sd_ts_loop(&mut self, cost0: isize) {
        let mut cost = cost0;
        sd_acc_templates!($ self cost);
        let fade = self.cpu.r[6] != 0;
        loop {
            while self.cpu.r[4] != 0 {
                let c = self.cpu.r[4];
                if rb!(c) != 0 {
                    let t = rb!(c + 1) & 7u8;
                    if t != 0 {
                        let fn_ = rw!(rw!(SD_INFO_PTR) + 0x2C);
                        self.idle(cost + SD_TS_CGB);
                        // the game's function runs below TrackStop's frame
                        if fade {
                            self.cpu.r[13] -= 16;
                        }
                        self.sd_call(fn_, t as u32, SD_TS_RET | 1u32, 2);
                        return;
                    }
                    wb!(c, 0);
                    ww!(c + CH_TRACK, 0);
                    cost += SD_TS_CH;
                } else {
                    cost += SD_TS_CH0;
                }
                self.cpu.r[4] = rw!(c + CH_NEXT);
                if self.cpu.r[4] != 0 {
                    cost += SD_TS_NEXT;
                }
            }
            // the track's chain is done
            ww!(self.cpu.r[5] + TR_CHAN, 0);
            if !fade {
                break;
            }
            // FadeOutBody: the track's flags cleared, on to the next one
            let mut found = false;
            loop {
                wb!(self.cpu.r[5], 0);
                self.cpu.r[7] -= 1;
                if self.cpu.r[7] == 0 {
                    break;
                }
                self.cpu.r[5] += 0x50;
                self.sd_ts_track();
                if (rb!(self.cpu.r[5]) & 0x80u8) != 0 {
                    cost += SD_FO_STOP_ON;
                    self.cpu.r[4] = rw!(self.cpu.r[5] + TR_CHAN);
                    found = true;
                    break;
                }
                cost += SD_FO_STOP_OFF;
            }
            if !found {
                break;
            }
        }
        self.idle(cost);
        // pop the frame: TrackStop's r4-r6, FadeOutBody's r4-r7, and lr
        let sp = self.cpu.r[13];
        let n: usize = if fade { 4 } else { 3 };
        for i in 0..n {
            self.cpu.r[4 + i] = self.read_word_internal(sp + (i * 4) as u32);
        }
        self.cpu.r[14] = self.read_word_internal(sp + (n * 4) as u32);
        self.cpu.r[13] = sp + (n * 4 + 4) as u32;
        self.sd_jl_return();
    }

    pub fn sd_ts_resume(&mut self) {
        if self.cpu.r[6] != 0 {
            self.cpu.r[13] += 16;
        }
        let mut cost = SD_TS_CH;
        sd_acc_templates!($ self cost);
        let c = self.cpu.r[4];
        wb!(c, 0);
        ww!(c + CH_TRACK, 0);
        self.cpu.r[4] = rw!(c + CH_NEXT);
        if self.cpu.r[4] != 0 {
            cost += SD_TS_NEXT;
        }
        self.sd_ts_loop(cost);
    }

    pub fn sd_track_stop(&mut self) {
        let mut cost = 0isize;
        sd_acc_templates!($ self cost);
        let tr = self.cpu.r[1];
        if (rb!(tr + TR_FLAGS) & 0x80u8) == 0 {
            let sp = self.cpu.r[13];
            let regs = [self.cpu.r[4], self.cpu.r[5], self.cpu.r[6], self.cpu.r[14]];
            self.sd_push(&regs);
            self.cpu.r[13] = sp;
            self.idle(cost + SD_TS_OFF);
            self.sd_jl_return();
            return;
        }
        let regs = [self.cpu.r[4], self.cpu.r[5], self.cpu.r[6], self.cpu.r[14]];
        self.sd_push(&regs);
        self.cpu.r[4] = rw!(tr + TR_CHAN);
        self.cpu.r[5] = tr;
        self.cpu.r[6] = 0;
        self.sd_ts_loop(cost + SD_TS_ON);
    }

    pub fn sd_fade_out(&mut self) {
        let mut cost = 0isize;
        sd_acc_templates!($ self cost);
        let mp = self.cpu.r[0];
        let sp0 = self.cpu.r[13];
        let regs = [self.cpu.r[4], self.cpu.r[5], self.cpu.r[6], self.cpu.r[7], self.cpu.r[14]];
        self.sd_push(&regs);
        macro_rules! leave {
            ($c:expr) => {{
                self.cpu.r[13] = sp0;
                self.idle($c);
                self.sd_jl_return();
            }};
        }
        let oi = rh!(mp + 0x24);
        if oi == 0 {
            leave!(cost + SD_FO_OFF);
            return;
        }
        let oc = rh!(mp + 0x26) - 1;
        wh!(mp + 0x26, oc);
        if oc != 0 {
            leave!(cost + SD_FO_COUNT);
            return;
        }
        let ov = rh!(mp + 0x28) - 16;
        wh!(mp + 0x28, ov);
        if (ov as i16) > 0 {
            wh!(mp + 0x26, oi);
            cost += SD_FO_VOL;
            let n = rb!(mp + 0x08) as u32;
            let mut tr = rw!(mp + 0x2C);
            for _i in 0u32..n {
                let fl = rb!(tr);
                if (fl & 0x80u8) != 0 {
                    wb!(tr + 0x13, ((rh!(mp + 0x28) >> 2) & 0xFF) as u8);
                    wb!(tr, fl | 3u8);
                    cost += SD_FO_VOL_ON;
                } else {
                    cost += SD_FO_VOL_OFF;
                }
                tr += 0x50;
            }
            leave!(cost);
            return;
        }
        // Stop every track: TrackStop on each (its frame below this one), the
        // loop from the first active one, the inactive ones before it here
        cost += SD_FO_STOP;
        self.cpu.r[6] = mp;
        self.cpu.r[7] = rb!(mp + 0x08) as u32;
        self.cpu.r[5] = rw!(mp + 0x2C);
        while self.cpu.r[7] != 0 {
            self.sd_ts_track();
            if (rb!(self.cpu.r[5]) & 0x80u8) != 0 {
                break;
            }
            wb!(self.cpu.r[5], 0);
            cost += SD_FO_STOP_OFF;
            self.cpu.r[7] -= 1;
            self.cpu.r[5] += 0x50;
        }
        if self.cpu.r[7] == 0 {
            for i in 0..4usize {
                let a = self.cpu.r[13] + (i * 4) as u32;
                self.cpu.r[4 + i] = self.read_word_internal(a);
            }
            leave!(cost);
            return;
        }
        self.cpu.r[4] = rw!(self.cpu.r[5] + TR_CHAN);
        self.sd_ts_loop(cost + SD_FO_STOP_ON);
    }

    pub fn sd_jl_trap(&mut self) -> bool {
        if self.cpu.r[15] == 0x170Eu32 {
            // SampleFreqSet(r0): the rate change of SoundDriverMode alone, for the
            // rate index in r0 bits 16-19 (the rate fields, Timer 0 and the DMAs,
            // the line-159 start) in the caller's mode, no lock, no buffer clear
            // (jlist.c), as stub code like Mode's. It pushes r4, r7 and lr as the
            // real routine does (jlist_stk.c). r4 holds the SoundArea, r7 the rate
            // index, r9 the phase and r8 the stub's delay count, the caller's r8
            // and r9 waiting in r2 and r3 (scratch for the caller; IRQ handlers
            // preserve them).
            self.add_cycles(-SD_TRAP_COST_T);
            let regs = [self.cpu.r[4], self.cpu.r[7], self.cpu.r[14]];
            self.sd_push(&regs);
            self.cpu.r[2] = self.cpu.r[8];
            self.cpu.r[3] = self.cpu.r[9];
            self.cpu.r[4] = self.sd_area();
            self.cpu.r[7] = (self.cpu.r[0] >> 16) & 0xF;
            self.cpu.r[9] = SD_PH_SFS_A;
            self.cpu.cpsr.set_thumb(false);
            self.sd_delay(SD_SFS_FIELDS, 2);
            return true;
        }
        match self.cpu.r[15] {
            0x23EAu32 | 0x1538u32 | SD_TS_RET_TRAP => {
                self.add_cycles(-SD_TRAP_COST_T);
                if self.cpu.r[15] == 0x23EAu32 {
                    self.sd_track_stop();
                } else if self.cpu.r[15] == 0x1538u32 {
                    self.sd_fade_out();
                } else {
                    self.sd_ts_resume();
                }
                return true;
            }
            _ => {}
        }
        let Some(kind) = sd_jl_kind(self.cpu.r[15]) else {
            return false;
        };
        self.add_cycles(-SD_TRAP_COST_T);
        let n = self.sd_jl_run(kind);
        self.idle(n);
        let lr = self.cpu.r[14];
        self.cpu.cpsr.set_thumb((lr & 1u32) != 0);
        self.sd_stub_goto(lr & !1u32, 2);
        true
    }

    /// A stub-continuation trap (hle_swi 0x00 at SD_TRAP_DELAY/SD_TRAP_POLL) or a
    /// jump-list function's; false: not ours.
    pub fn sd_trap(&mut self) -> bool {
        // The phase values Nim's `case` lists as expressions
        const SFS_B_MODE: u32 = SD_PH_SFS_B | (2u32 << 8);
        const RR_1: u32 = SD_PH_RR | (1u32 << 8);
        const RR_2: u32 = SD_PH_RR | (2u32 << 8);
        const RR_3: u32 = SD_PH_RR | (3u32 << 8);
        const RD_1: u32 = SD_PH_RD | (1u32 << 8);
        const RD_2: u32 = SD_PH_RD | (2u32 << 8);
        const RD_3: u32 = SD_PH_RD | (3u32 << 8);
        if self.cpu.cpsr.thumb() && self.sd_jl_trap() {
            return true;
        }
        if self.cpu.r[15] == SD_TRAP_DELAY {
            self.add_cycles(-SD_TRAP_COST);
            match self.cpu.r[9] {
                SD_PH_INIT => {
                    let area = self.read_word_internal(SD_INFO_PTR);
                    let r = self.sd_write_rate_fields(area, 4);
                    self.sd_rate_stop(1, r, area);
                }
                SD_PH_MODE_A => {
                    let area = self.cpu.r[4];
                    self.write_word_internal(area, SD_IDENT + 1);
                    let index = self.cpu.r[5];
                    let r = self.sd_write_rate_fields(area, index);
                    self.cpu.r[9] = SD_PH_SFS_B | (2u32 << 8);
                    let x = 4 * self.sd_x(area, true) + 2 * self.sd_x(area, false);
                    let d = SD_MODE_POLL0 - SD_MODE_CLEAR_END + r.cost + x - self.sd_rate_tail(r, area);
                    self.sd_delay(d, 4);
                }
                SD_PH_POLL => {
                    self.cpu.r[0] = 0x04000000u32;
                    self.sd_stub_goto(SD_STUB_POLL, 4);
                }
                SD_PH_SFS_A => {
                    let area = self.cpu.r[4];
                    let index = self.cpu.r[7];
                    let r = self.sd_write_rate_fields(area, index);
                    let d4 = sd_div_cost(280896, r.spv);
                    self.cpu.r[9] = SD_PH_SFS_B;
                    let a4 = self.cpu.r[4];
                    let x = 3 * self.sd_x(a4, true) + 2 * self.sd_x(a4, false);
                    self.sd_delay(SD_SFS_STOP + r.cost - d4 + x, 4);
                }
                SD_PH_SFS_B => {
                    let r = sd_rate(self.cpu.r[7]);
                    let area = self.cpu.r[4];
                    self.sd_rate_stop(3, r, area);
                }
                SFS_B_MODE => {
                    let r = sd_rate(self.cpu.r[5]);
                    let area = self.cpu.r[4];
                    self.sd_rate_stop(2, r, area);
                }
                RR_1 | RR_2 | RR_3 => {
                    let routine = self.cpu.r[9] >> 8;
                    let index = self.sd_rate_index(routine);
                    self.write_half(0x04000100u32, sd_rate(index).reload as u16);
                    self.cpu.r[9] = SD_PH_RD | (routine << 8);
                    self.sd_delay(SD_RS_DMA, 4);
                }
                RD_1 | RD_2 | RD_3 => {
                    let routine = self.cpu.r[9] >> 8;
                    self.write_half(0x040000C6u32, 0xB600u16);
                    self.idle(1);
                    self.write_half(0x040000D2u32, 0xB600u16);
                    self.cpu.r[9] = match routine {
                        1 => SD_PH_INIT,
                        2 => SD_PH_POLL,
                        _ => SD_PH_SFS_POLL,
                    };
                    self.cpu.r[0] = 0x04000000u32;
                    self.idle(SD_RS_POLL);
                    self.sd_stub_goto(SD_STUB_POLL, 4);
                }
                SD_PH_SFS_POLL => {
                    self.cpu.r[0] = 0x04000000u32;
                    self.sd_stub_goto(SD_STUB_POLL, 4);
                }
                SD_PH_SM_DONE => {
                    let area = self.cpu.r[4];
                    self.bus.sd_tw_active = false;
                    self.write_word_internal(area, SD_IDENT);
                    // r0 = &pcmDmaCounter; the real routine's r1 is its last mixing
                    // scratch (0, the reverb, a SoundInfo field address), not modelled
                    self.cpu.r[0] = area + 4;
                    self.cpu.r[1] = 0;
                    self.cpu.r[3] = SD_R3;
                    let exit_cost = SD_MAIN_EXIT + self.sd_x(area, true);
                    self.sd_leave(exit_cost, SdResid::Main, SD_MAIN_FRAME_WORDS);
                }
                SD_PH_VSOFF => {
                    let area = self.cpu.r[4];
                    let v = self.read_word_internal(area) - 1;
                    self.write_word_internal(area, v);
                    self.cpu.r[0] = self.read_word_internal(area);
                    self.cpu.r[1] = area + SD_AREA_BYTES;
                    self.cpu.r[3] = SD_R3;
                    let exit_cost = SD_VSOFF_EXIT + self.sd_x(area, true);
                    self.sd_leave(exit_cost, SdResid::VsOff, SD_FRAME_WORDS);
                }
                _ => {
                    return false;
                }
            }
            return true;
        }
        if self.cpu.r[15] == SD_TRAP_SM_FUNC {
            self.add_cycles(-SD_TRAP_COST_T);
            let area = self.cpu.r[4];
            self.cpu.cpsr = PSR((self.cpu.cpsr.0 & 0x0FFFFFFFu32) | 0x20000000u32);
            let n = SD_FUNC_TO_CGB + self.sd_x(area, true);
            self.idle(n);
            let target = self.read_word_internal(area + 0x28);
            self.sd_call(target, area, 0x1DF9, 2);
            return true;
        }
        if self.cpu.r[15] == SD_TRAP_SM_CGB {
            self.add_cycles(-SD_TRAP_COST_T);
            let area = self.cpu.r[4];
            let cost = self.sd_mix(area);
            self.cpu.r[9] = SD_PH_SM_DONE;
            self.cpu.cpsr.set_thumb(false);
            self.sd_delay(cost - SD_MIX_BASE, 2);
            return true;
        }
        if self.cpu.r[15] == SD_TRAP_POLL {
            self.add_cycles(-SD_TRAP_COST + SD_POLL_TIMER);
            self.write_half(0x04000102u32, 0x0080u16);
            if self.cpu.r[9] == SD_PH_SFS_POLL {
                // SampleFreqSet returns to its caller: r4, r7 and lr from the stack,
                // r8 and r9 from r2 and r3
                let sp = self.cpu.r[13];
                self.cpu.r[8] = self.cpu.r[2];
                self.cpu.r[9] = self.cpu.r[3];
                self.cpu.r[4] = self.read_word_internal(sp);
                self.cpu.r[7] = self.read_word_internal(sp + 4);
                let lr = self.read_word_internal(sp + 8);
                self.cpu.r[13] = sp + 12;
                self.cpu.r[14] = lr;
                self.cpu.r[0] = 0x80;
                self.cpu.r[1] = 0x9F;
                self.idle(SD_SFS_EXIT);
                self.cpu.cpsr.set_thumb((lr & 1u32) != 0);
                self.sd_stub_goto(lr & !1u32, 4);
                return true;
            }
            let area = self.read_word_internal(SD_INFO_PTR);
            self.write_word_internal(area, SD_IDENT);
            self.cpu.r[0] = if self.cpu.r[9] == SD_PH_INIT { SD_IDENT } else { 0x80u32 };
            self.cpu.r[1] = 0x9F;
            self.cpu.r[3] = SD_R3;
            // Init's exit runs two cycles longer than Mode's
            let tail = if self.cpu.r[9] == SD_PH_INIT { 2 } else { 0 };
            let exit_cost = SD_POLL_EXIT + tail + self.sd_x(area, true);
            let resid = if self.cpu.r[9] == SD_PH_INIT { SdResid::Init } else { SdResid::Mode };
            self.sd_leave(exit_cost, resid, SD_FRAME_WORDS);
            return true;
        }
        false
    }
}
