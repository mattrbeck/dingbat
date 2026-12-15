//! ARM7 sound (GBATEK "DS Sound"): 16 channels at 0x4000400 + 16n, SOUNDCNT
//! 0x4000500, SOUNDBIAS 0x4000504, two capture units 0x4000508-0x400051F.
//!
//! Channel timers count at half the bus clock (16.756991 MHz). The mixer is
//! evaluated once per 1024 bus cycles: every channel and capture timer
//! advances 512 counts, then each channel's current sample goes through
//! GBATEK's integer pipeline ("Channel/Mixer Bit-Widths") to the 10-bit PWM
//! word per side. Not modelled: the 1.05 MHz internal mixer rate (a channel
//! faster than the output rate aliases at full level: Assumed), sub-tick start
//! timing (a start takes effect at the next mixer tick).
//!
//! Channels read sample words ahead of playback through a FIFO (GBATEK's block
//! diagram; depth `FIFO_WORDS`, Assumed): a write to sample memory is heard
//! only once the read-ahead reaches it, so capture-based reverb hears what was
//! captured one loop earlier (snd_suite `echo`, docs/dev/oracles.md). Capture
//! stores each word when complete (its FIFO not modelled). Repeat mode 3
//! ("Prohibited") loops like 1; 0 ("Manual") plays on past PNT+LEN through the
//! following memory, busy until stopped; GBATEK names both only, so both are
//! Assumed (the reference emulators disagree, snd_suite `repeat`).
//!
//! Channel fetches and capture stores go through the ARM7 bus
//! (`Arm7Bus::spu_read32` / `spu_write32`); a capture store can write SPU
//! registers.

use crate::nds::*;

pub const SPU_TICK_CYCLES: i64 = 2048;
// 32728.5 Hz, GBATEK's nominal "32.768 kHz". Output samples are the 10-bit word
// minus 0x200, over 512: the default bias is silence.
pub const SAMPLE_RATE: f64 = 33_513_982.0 / 1024.0;
pub const TIMER_STEP: u32 = 512u32;
pub const MAX_FRAMES: usize = 32768;

pub const FMT_PCM8: u32 = 0u32;
pub const FMT_PCM16: u32 = 1u32;
pub const FMT_ADPCM: u32 = 2u32;
pub const FMT_PSG: u32 = 3u32;

pub const ADPCM_TABLE: [i32; 89] = [
    0x0007i32, 0x0008, 0x0009, 0x000A, 0x000B, 0x000C, 0x000D, 0x000E, 0x0010, 0x0011, 0x0013, 0x0015, 0x0017, 0x0019,
    0x001C, 0x001F, 0x0022, 0x0025, 0x0029, 0x002D, 0x0032, 0x0037, 0x003C, 0x0042, 0x0049, 0x0050, 0x0058, 0x0061,
    0x006B, 0x0076, 0x0082, 0x008F, 0x009D, 0x00AD, 0x00BE, 0x00D1, 0x00E6, 0x00FD, 0x0117, 0x0133, 0x0151, 0x0173,
    0x0198, 0x01C1, 0x01EE, 0x0220, 0x0256, 0x0292, 0x02D4, 0x031C, 0x036C, 0x03C3, 0x0424, 0x048E, 0x0502, 0x0583,
    0x0610, 0x06AB, 0x0756, 0x0812, 0x08E0, 0x09C3, 0x0ABD, 0x0BD0, 0x0CFF, 0x0E4C, 0x0FBA, 0x114C, 0x1307, 0x14EE,
    0x1706, 0x1954, 0x1BDC, 0x1EA5, 0x21B6, 0x2515, 0x28CA, 0x2CDF, 0x315B, 0x364B, 0x3BB9, 0x41B2, 0x4844, 0x4F7E,
    0x5771, 0x602F, 0x69CE, 0x7462, 0x7FFF,
];
pub const ADPCM_INDEX: [i32; 8] = [-1i32, -1, -1, -1, 2, 4, 6, 8];

pub const CNT_MASK: u32 = 0xFF7F_837Fu32;
pub const DIV_SHIFT: [u32; 4] = [0, 1, 2, 4];

pub fn new_spu() -> Spu {
    let mut result = Spu { bias: 0x200, ..Default::default() };
    result.next_tick = SPU_TICK_CYCLES;
    result
}

// ---------------------------------------------------------------------------
// Output buffer

impl Spu {
    pub fn sample_count(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn clear_samples(&mut self) {
        self.samples.clear();
    }

    pub fn take_samples(&mut self) -> Vec<f32> {
        core::mem::replace(&mut self.samples, Vec::with_capacity(2048))
    }
}

pub fn wav_bytes(samples: &[f32]) -> Vec<u8> {
    fn le(d: &mut Vec<u8>, x: u32, n: u32) {
        for k in 0..n {
            d.push(((x >> (8 * k)) & 0xFF) as u8);
        }
    }
    let rate = SAMPLE_RATE as u32;
    let mut result: Vec<u8> = b"RIFF".to_vec();
    le(&mut result, (36 + samples.len() * 2) as u32, 4);
    result.extend_from_slice(b"WAVEfmt ");
    le(&mut result, 16, 4);
    le(&mut result, 1, 2);
    le(&mut result, 2, 2);
    le(&mut result, rate, 4);
    le(&mut result, rate * 4, 4);
    le(&mut result, 4, 2);
    le(&mut result, 16, 2);
    result.extend_from_slice(b"data");
    le(&mut result, (samples.len() * 2) as u32, 4);
    for &f in samples {
        le(&mut result, ((f.clamp(-1f32, 1f32) * 32767f32) as i16 as u16) as u32, 2);
    }
    result
}

// ---------------------------------------------------------------------------
// Helpers

impl SpuChannel {
    #[inline]
    pub fn fmt(&self) -> u32 {
        (self.cnt >> 29) & 3
    }
    #[inline]
    pub fn repeat_mode(&self) -> u32 {
        (self.cnt >> 27) & 3
    }
    #[inline]
    pub fn hold(&self) -> bool {
        (self.cnt & 0x8000) != 0
    }
}

#[inline]
pub fn vol7(v: u32) -> i32 {
    if v == 127 { 128 } else { v as i32 }
}

impl SpuChannel {
    #[inline]
    pub fn total_samples(&self) -> i32 {
        let words = self.pnt as i32 + self.len as i32;
        match self.fmt() {
            FMT_PCM8 => words * 4,
            FMT_PCM16 => words * 2,
            _ => (words - 1) * 8,
        }
    }

    #[inline]
    pub fn loop_start(&self) -> i32 {
        match self.fmt() {
            FMT_PCM8 => self.pnt as i32 * 4,
            FMT_PCM16 => self.pnt as i32 * 2,
            _ => core::cmp::max(self.pnt as i32 - 1, 0) * 8,
        }
    }

    #[inline]
    /// GBATEK's decode, with the hardware's rounding and clipping.
    pub fn adpcm_step(&mut self, nibble: u32) {
        let t = ADPCM_TABLE[self.adpcm_index as usize];
        let mut diff = t >> 3;
        if (nibble & 1) != 0 {
            diff += t >> 2;
        }
        if (nibble & 2) != 0 {
            diff += t >> 1;
        }
        if (nibble & 4) != 0 {
            diff += t;
        }
        if (nibble & 8) == 0 {
            self.adpcm_pcm = core::cmp::min(self.adpcm_pcm + diff, 0x7FFF);
        } else {
            self.adpcm_pcm = core::cmp::max(self.adpcm_pcm - diff, -0x7FFF);
        }
        self.adpcm_index = (self.adpcm_index + ADPCM_INDEX[(nibble & 7) as usize]).clamp(0, 88);
    }

    #[inline]
    pub fn stream_addr(&self, n: i32) -> u32 {
        let total = self.pnt as i32 + self.len as i32;
        let mut w = n;
        if n >= total && self.repeat_mode() != 0 {
            let lw = if self.fmt() == FMT_ADPCM { core::cmp::max(self.pnt as i32, 1) } else { self.pnt as i32 };
            w = lw + (n - total) % core::cmp::max(total - lw, 1);
        }
        (self.sad + (w as u32) * 4) & 0x07FF_FFFCu32
    }
}

impl Nds {
    pub fn fill(&mut self, i: usize) {
        let iu = i;
        while self.spu.ch[iu].fetched < self.spu.ch[iu].sw + FIFO_WORDS as i32 {
            let a = self.spu.ch[iu].stream_addr(self.spu.ch[iu].fetched);
            let w = Arm7Bus::spu_read32(self, a);
            let c = &mut self.spu.ch[iu];
            c.fifo[(c.fetched & (FIFO_WORDS as i32 - 1)) as usize] = w;
            c.fetched += 1;
        }
    }

    #[inline]
    pub fn fetch_word(&mut self, i: usize, wi: i32, looped: bool) -> u32 {
        let iu = i;
        if wi != self.spu.ch[iu].cur_word || looped {
            self.spu.ch[iu].sw += 1;
            self.spu.ch[iu].cur_word = wi;
            self.fill(i);
        }
        let c = &self.spu.ch[iu];
        c.fifo[(c.sw & (FIFO_WORDS as i32 - 1)) as usize]
    }
}

// ---------------------------------------------------------------------------
// Channels

impl Spu {
    pub fn start(&mut self, i: usize) {
        let c = &mut self.ch[i];
        c.active = true;
        c.ctr = c.tmr as u32;
        c.sw = 0;
        c.fetched = 0;
        c.cur_word = 0;
        c.lfsr = 0x7FFF;
        c.pos = match c.fmt() {
            FMT_PSG => -1,
            FMT_ADPCM => -11,
            _ => -3,
        };
        // Hold (GBATEK "Hold Flag"): a held level survives the first delay
        // sample.
        if !c.hold() {
            c.output = 0;
        }
    }
}

impl SpuChannel {
    pub fn stop(&mut self) {
        self.active = false;
        self.output = 0;
    }

    pub fn finish(&mut self) {
        self.active = false;
        self.cnt &= !0x8000_0000u32;
        if !self.hold() {
            self.output = 0;
        }
    }
}

impl Nds {
    pub fn spu_step(&mut self, i: usize) {
        let iu = i;
        self.spu.ch[iu].pos += 1;
        if self.spu.ch[iu].pos < 0 {
            self.spu.ch[iu].output = 0;
            if self.spu.ch[iu].fetched == 0 && self.spu.ch[iu].fmt() != FMT_PSG {
                self.fill(i);
            }
            return;
        }
        let f = self.spu.ch[iu].fmt();
        if f == FMT_PSG {
            let c = &mut self.spu.ch[iu];
            if (8..=13).contains(&i) {
                let duty = ((c.cnt >> 24) & 7) as i32;
                let phase = c.pos & 7;
                c.output = if duty != 7 && phase >= 7 - duty { 0x7FFFi32 } else { -0x7FFFi32 };
            } else if i >= 14 {
                let carry = (c.lfsr & 1) != 0;
                c.lfsr >>= 1;
                if carry {
                    c.lfsr ^= 0x6000;
                    c.output = -0x7FFF;
                } else {
                    c.output = 0x7FFF;
                }
            } else {
                c.output = 0;
            }
            if c.pos >= 0x4000_0000 {
                c.pos &= 7;
            }
            return;
        }
        let total = self.spu.ch[iu].total_samples();
        {
            let c = &mut self.spu.ch[iu];
            // GBATEK: PNT+LEN under 4 words hangs the channel, busy and silent.
            if (c.pnt as i32 + c.len as i32) < 4 {
                c.output = 0;
                c.pos = 0;
                return;
            }
        }
        let mut looped = false;
        {
            let c = &mut self.spu.ch[iu];
            // Mode 0 reads on past the end, mode 3 loops like 1 (both Assumed).
            if c.pos >= total && c.repeat_mode() != 0 {
                if c.repeat_mode() == 2 {
                    c.finish();
                    return;
                }
                c.pos = c.loop_start();
                looped = true;
                if f == FMT_ADPCM {
                    c.adpcm_pcm = c.loop_pcm;
                    c.adpcm_index = c.loop_index;
                }
            }
        }
        match f {
            FMT_PCM8 => {
                let wi = self.spu.ch[iu].pos >> 2;
                let wd = self.fetch_word(i, wi, looped);
                let c = &mut self.spu.ch[iu];
                let b = (wd >> ((c.pos & 3) as u32 * 8)) & 0xFF;
                c.output = ((b as u8 as i8) as i32) << 8;
            }
            FMT_PCM16 => {
                let wi = self.spu.ch[iu].pos >> 1;
                let wd = self.fetch_word(i, wi, looped);
                let c = &mut self.spu.ch[iu];
                let h = (wd >> ((c.pos & 1) as u32 * 16)) & 0xFFFF;
                c.output = (h as u16 as i16) as i32;
            }
            _ => {
                {
                    let c = &mut self.spu.ch[iu];
                    if c.pos == 0 && !looped {
                        let hdr = c.fifo[0];
                        c.adpcm_pcm = ((hdr & 0xFFFF) as u16 as i16) as i32;
                        c.adpcm_index = core::cmp::min(((hdr >> 16) & 0x7F) as i32, 88);
                    }
                    if c.pos == c.loop_start() && !looped {
                        c.loop_pcm = c.adpcm_pcm;
                        c.loop_index = c.adpcm_index;
                    }
                }
                let wi = 1 + (self.spu.ch[iu].pos >> 3);
                let wd = self.fetch_word(i, wi, looped);
                let c = &mut self.spu.ch[iu];
                let byte = (wd >> (((c.pos >> 1) & 3) as u32 * 8)) & 0xFF;
                let nib = if (c.pos & 1) == 0 { byte & 0xF } else { byte >> 4 };
                c.adpcm_step(nib);
                c.output = c.adpcm_pcm;
            }
        }
        let c = &mut self.spu.ch[iu];
        if c.repeat_mode() == 2 && c.pos == total - 1 {
            c.cnt &= !0x8000_0000u32;
        }
    }

    pub fn advance(&mut self, i: usize) {
        let iu = i;
        self.spu.ch[iu].ctr += TIMER_STEP;
        while self.spu.ch[iu].ctr >= 0x10000u32 && self.spu.ch[iu].active {
            let c = &mut self.spu.ch[iu];
            c.ctr = c.ctr - 0x10000u32 + c.tmr as u32;
            self.spu_step(i);
        }
    }

    // ---------------------------------------------------------------------------
    // Capture

    pub fn capture_store(&mut self, x: usize, value: i32) {
        let xu = x;
        let k = &mut self.spu.cap[xu];
        let pcm8 = (k.cnt & 8) != 0;
        let frac_bits: u32 = if pcm8 { 16 } else { 8 };
        // GBATEK "Capture Clipping/Rounding": the fraction is dropped, negative
        // values rounding towards zero when its MSB is set.
        let mut v = value >> frac_bits;
        if value < 0 && (value & (1i32 << (frac_bits - 1))) != 0 {
            v += 1;
        }
        if pcm8 {
            k.acc |= ((v as u32) & 0xFF) << (k.acc_bytes * 8);
            k.acc_bytes += 1;
        } else {
            k.acc |= ((v as u32) & 0xFFFF) << (k.acc_bytes * 8);
            k.acc_bytes += 2;
        }
        if k.acc_bytes < 4 {
            return;
        }
        let (addr_cur, acc) = (k.addr_cur, k.acc);
        Arm7Bus::spu_write32(self, addr_cur, acc);
        let k = &mut self.spu.cap[xu];
        k.acc = 0;
        k.acc_bytes = 0;
        k.addr_cur += 4;
        k.words_left -= 1;
        if k.words_left == 0 {
            if (k.cnt & 4) != 0 {
                k.cnt &= !0x80u8;
            } else {
                k.addr_cur = k.dad;
                k.words_left = core::cmp::max(k.len as u32, 1);
            }
        }
    }
}

impl Spu {
    pub fn start_capture(&mut self, x: usize) {
        let xu = x;
        let tmr = self.ch[1 + 2 * xu].tmr;
        let k = &mut self.cap[xu];
        k.addr_cur = k.dad;
        k.words_left = core::cmp::max(k.len as u32, 1);
        k.acc = 0;
        k.acc_bytes = 0;
        k.ctr = tmr as u32;
    }
}

// ---------------------------------------------------------------------------
// Mixer tick

#[inline]
pub fn pick(sel: u16, mix: i64, c1: i64, c3: i64) -> i64 {
    match sel {
        0 => mix,
        1 => c1,
        2 => c3,
        _ => c1 + c3,
    }
}

#[inline]
pub fn clip16_8(v: i64) -> i32 {
    v.clamp(-0x80_0000i64, 0x7F_FFFFi64) as i32
}

impl Nds {
    pub fn tick(&mut self) {
        let enabled = (self.spu.soundcnt & 0x8000) != 0;
        let mut vol_out = [0i64; 16];
        if enabled {
            for i in 0..16usize {
                if self.spu.ch[i].active {
                    self.advance(i);
                }
            }
            for i in 0..16usize {
                let c = &mut self.spu.ch[i];
                if !c.active && !c.hold() {
                    c.output = 0;
                }
                let d = ((c.output as i64) << 4) >> DIV_SHIFT[((c.cnt >> 8) & 3) as usize];
                vol_out[i] = d * vol7(c.cnt & 0x7F) as i64;
            }
        }
        let ch1_mix = (self.spu.soundcnt & 0x1000) == 0;
        let ch3_mix = (self.spu.soundcnt & 0x2000) == 0;
        let mut add = [false; 2];
        let mut cap_chan = [0i64; 2];
        for x in 0..2usize {
            let a = 2 * x;
            let b = a + 1;
            add[x] = (self.spu.cap[x].cnt & 0x81) == 0x81;
            // Always added (an idle ch(a) gives 0), wrapping at 16 bits instead
            // of clipping (GBATEK "Overflow Bug"); else GBATEK's "Both Negative
            // Bug".
            if add[x] {
                let w = (vol_out[a] + vol_out[b]) & 0x7FF_FFFFi64;
                cap_chan[x] = if w >= 0x400_0000i64 { w - 0x800_0000i64 } else { w };
            } else {
                cap_chan[x] = if vol_out[a] < 0 && vol_out[b] < 0 { -0x8000i64 << 11 } else { vol_out[a] };
            }
        }
        let mut mix_l: i64 = 0;
        let mut mix_r: i64 = 0;
        let mut c1_l: i64 = 0;
        let mut c1_r: i64 = 0;
        let mut c3_l: i64 = 0;
        let mut c3_r: i64 = 0;
        for i in 0..16usize {
            let mut v = vol_out[i];
            if (i == 1 && add[0]) || (i == 3 && add[1]) {
                continue;
            }
            if (i == 0 && add[0]) || (i == 2 && add[1]) {
                let b = i + 1;
                let b_mix = if b == 1 { ch1_mix } else { ch3_mix };
                v = if self.spu.ch[i].active { v + (if b_mix { vol_out[b] } else { 0i64 }) } else { 0i64 };
            }
            let pan = vol7((self.spu.ch[i].cnt >> 16) & 0x7F);
            let l = (v * (128 - pan) as i64) >> 10;
            let r = (v * pan as i64) >> 10;
            if i == 1 {
                c1_l = l;
                c1_r = r;
            }
            if i == 3 {
                c3_l = l;
                c3_r = r;
            }
            if (i == 1 && !ch1_mix) || (i == 3 && !ch3_mix) {
                continue;
            }
            mix_l += l;
            mix_r += r;
        }
        if enabled {
            for x in 0..2usize {
                if (self.spu.cap[x].cnt & 0x80) == 0 {
                    continue;
                }
                let src = if (self.spu.cap[x].cnt & 2) != 0 {
                    (cap_chan[x] >> 3) as i32
                } else if x == 0 {
                    clip16_8(mix_l)
                } else {
                    clip16_8(mix_r)
                };
                self.spu.cap[x].ctr += TIMER_STEP;
                while self.spu.cap[x].ctr >= 0x10000u32 && (self.spu.cap[x].cnt & 0x80) != 0 {
                    self.spu.cap[x].ctr = self.spu.cap[x].ctr - 0x10000u32 + self.spu.ch[1 + 2 * x].tmr as u32;
                    self.capture_store(x, src);
                }
            }
        }
        let master = vol7((self.spu.soundcnt & 0x7F) as u32) as i64;
        let mut out_l: i64 = 0;
        let mut out_r: i64 = 0;
        if enabled {
            out_l = (pick((self.spu.soundcnt >> 8) & 3, mix_l, c1_l, c3_l) * master) >> 21;
            out_r = (pick((self.spu.soundcnt >> 10) & 3, mix_r, c1_r, c3_r) * master) >> 21;
        }
        let s = &mut self.spu;
        s.last_l = (out_l + s.bias as i64).clamp(0, 0x3FF) as u16;
        s.last_r = (out_r + s.bias as i64).clamp(0, 0x3FF) as u16;
        if s.samples.len() >= MAX_FRAMES * 2 {
            s.samples.clear();
        }
        s.samples.push((s.last_l as f32 - 512f32) / 512f32);
        s.samples.push((s.last_r as f32 - 512f32) / 512f32);
    }
}

// ---------------------------------------------------------------------------
// Registers (word offsets 0x400..0x51C, byte mask)

impl Spu {
    pub fn read_reg(&self, offset: u32) -> u32 {
        match offset {
            0x400..=0x4FC => {
                let c = &self.ch[((offset - 0x400) >> 4) as usize];
                // SAD, TMR/PNT and LEN are write-only (GBATEK).
                if (offset & 0xF) == 0 { c.cnt } else { 0u32 }
            }
            0x500 => self.soundcnt as u32,
            0x504 => self.bias as u32,
            0x508 => (self.cap[0].cnt as u32) | ((self.cap[1].cnt as u32) << 8),
            0x510 => self.cap[0].dad,
            0x518 => self.cap[1].dad,
            _ => 0u32,
        }
    }

    pub fn write_reg(&mut self, offset: u32, v: u32, mask: u32) {
        let merge = |old: u32| -> u32 { (old & !mask) | (v & mask) };
        match offset {
            0x400..=0x4FC => {
                let i = ((offset - 0x400) >> 4) as usize;
                match offset & 0xF {
                    0x0 => {
                        let c = &mut self.ch[i];
                        let was = (c.cnt & 0x8000_0000u32) != 0;
                        c.cnt = merge(c.cnt) & CNT_MASK;
                        let now = (c.cnt & 0x8000_0000u32) != 0;
                        if now && !was {
                            self.start(i);
                        } else if was && !now {
                            self.ch[i].stop();
                        }
                    }
                    0x4 => {
                        let c = &mut self.ch[i];
                        c.sad = merge(c.sad) & 0x07FF_FFFCu32;
                    }
                    0x8 => {
                        let c = &mut self.ch[i];
                        let w = merge((c.tmr as u32) | ((c.pnt as u32) << 16));
                        c.tmr = (w & 0xFFFF) as u16;
                        c.pnt = (w >> 16) as u16;
                    }
                    _ => {
                        let c = &mut self.ch[i];
                        c.len = merge(c.len) & 0x3F_FFFFu32;
                    }
                }
            }
            0x500 => self.soundcnt = (merge(self.soundcnt as u32) & 0xBF7F) as u16,
            0x504 => self.bias = (merge(self.bias as u32) & 0x3FF) as u16,
            0x508 => {
                let w = merge((self.cap[0].cnt as u32) | ((self.cap[1].cnt as u32) << 8));
                for x in 0..2usize {
                    let was = (self.cap[x].cnt & 0x80) != 0;
                    self.cap[x].cnt = ((w >> (8 * x)) & 0x8F) as u8;
                    if (self.cap[x].cnt & 0x80) != 0 && !was {
                        self.start_capture(x);
                    }
                }
            }
            0x510 => self.cap[0].dad = merge(self.cap[0].dad) & 0x07FF_FFFCu32,
            0x514 => self.cap[0].len = (merge(self.cap[0].len as u32) & 0xFFFF) as u16,
            0x518 => self.cap[1].dad = merge(self.cap[1].dad) & 0x07FF_FFFCu32,
            0x51C => self.cap[1].len = (merge(self.cap[1].len as u32) & 0xFFFF) as u16,
            _ => {}
        }
    }
}
