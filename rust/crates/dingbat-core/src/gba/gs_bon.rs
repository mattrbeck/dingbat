//! Port of `src/dingbat/gba/gs_bon.nim`: Camelot "Bon" sound-driver HLE for
//! Golden Sun. Only built under -d:gsbon in Nim (`gba.gs_bon` stays None in
//! every default build).
//!
//! PORT: every proc that took `g: GsBonHle` takes the machine and reaches the
//! HLE through `gba.gs_bon()`. `ptr GsBonSampler` (`addr g.samplers[i]`) is a
//! copy of the (Copy) sampler, written back at the end of the loop body.

use super::*;

pub const GS_SOUNDINFO_PTR_ADDR: u32 = 0x03007FF0u32;
pub const GS_IDENT: u32 = 0x68736D53u32;
pub const GS_MAX_CHANNELS: isize = 12;
pub const GS_REV_SLOT_LEN: isize = 1024;

#[derive(Clone, Copy)]
pub struct GsBonBuild {
    pub name: &'static str,
    pub fp_len: isize,
    pub fp_first: u32,
    pub fp_crc: u32,
    pub entry_off: u32,
    pub max_chans: isize,
    pub rev_model: GsRevModel,
    pub rev_insn_off: u32,
    pub db_delay_frames: f32,
    pub makeup: f32,
}

pub const GS_BUILDS: [GsBonBuild; 1] = [GsBonBuild {
    name: "GS1",
    fp_len: 0x4A8,
    fp_first: 0xE020C001u32,
    fp_crc: 0x7CB231ADu32,
    entry_off: 0x2D9u32,
    max_chans: 8,
    rev_model: grmParsedShift,
    rev_insn_off: 0x858u32,
    db_delay_frames: 1.0f32,
    makeup: 1.0f32,
}];

pub const GSC_STATUS: u32 = 0x00;
pub const GSC_TYPE: u32 = 0x01;
pub const GSC_VOL_A: u32 = 0x02;
pub const GSC_VOL_B: u32 = 0x03;
pub const GSC_ATTACK: u32 = 0x04;
pub const GSC_DECAY: u32 = 0x05;
pub const GSC_SUSTAIN: u32 = 0x06;
pub const GSC_RELEASE: u32 = 0x07;
pub const GSC_ENV_VOL: u32 = 0x09;
pub const GSC_ECHO_VOL: u32 = 0x0C;
pub const GSC_ECHO_LEN: u32 = 0x0D;
pub const GSC_CT: u32 = 0x18;
pub const GSC_FREQ: u32 = 0x20;
pub const GSC_WAVE: u32 = 0x24;
pub const GSC_CUR: u32 = 0x28;
pub const GSC_SIZE: isize = 64;

pub const GSI_REVERB: u32 = 0x05;
pub const GSI_MAX_CHANS: u32 = 0x06;
pub const GSI_MASTER_VOL: u32 = 0x07;
pub const GSI_DMA_PERIOD: u32 = 0x0B;
pub const GSI_SPV: u32 = 0x10;
pub const GSI_PCM_RATE: u32 = 0x14;
pub const GSI_DIV_FREQ: u32 = 0x18;

pub const GS_START: u8 = 0x80u8;
pub const GS_STOP: u8 = 0x40u8;
pub const GS_LOOP: u8 = 0x10u8;
pub const GS_IEC: u8 = 0x04u8;
pub const GS_ON: u8 = 0xC7u8;

impl Gba {
    pub fn new_gs_bon(&mut self) -> GsBonHle {
        let _ = self;
        GsBonHle { hook_addr: 0xFFFFFFFFu32, ..Default::default() }
    }

    #[inline]
    pub fn grd8(&mut self, a: u32) -> u8 {
        self.read_byte_internal(a)
    }
    #[inline]
    pub fn grd16(&mut self, a: u32) -> u16 {
        self.read_half_internal(a)
    }
    #[inline]
    pub fn grd32(&mut self, a: u32) -> u32 {
        self.read_word_internal(a)
    }

    pub fn gs_state_loaded(&mut self) {
        let g = self.gs_bon();
        for i in 0..GS_MAX_CHANNELS as usize {
            g.samplers[i] = GsBonSampler::default();
        }
        for v in g.out_delay.iter_mut() {
            *v = 0;
        }
        g.out_delay_w = 0;
        for v in g.rev_ring.iter_mut() {
            *v = 0.0;
        }
        g.rev_slot = 0;
        g.rev_pos = 0;
        g.frame_pos = 0;
        g.resync_pending = true;
    }

    // ---- Detection: SoundInfo ident + code fingerprint of the IWRAM mixer ----

    pub fn gs_crc32(&mut self, base: u32, len: isize) -> u32 {
        let mut crc = 0xFFFFFFFFu32;
        for i in 0..len {
            crc = crc ^ (self.grd8(base + i as u32) as u32);
            for _ in 0..8 {
                if (crc & 1u32) != 0 {
                    crc = (crc >> 1) ^ 0xEDB88320u32;
                } else {
                    crc = crc >> 1;
                }
            }
        }
        !crc
    }

    pub fn gs_frame_poll(&mut self) {
        let sip = self.grd32(GS_SOUNDINFO_PTR_ADDR);
        let plausible = (sip >> 24) == 0x02u32 || (sip >> 24) == 0x03u32;
        let mut ident = 0u32;
        if plausible {
            ident = self.grd32(sip);
        }
        if self.gs_bon().engaged {
            let g = self.gs_bon();
            if ident != GS_IDENT {
                g.engaged = false;
                for i in 0..GS_MAX_CHANNELS as usize {
                    g.samplers[i].active = false;
                }
            } else {
                g.sound_info = sip;
            }
            return;
        }
        if ident != GS_IDENT {
            return;
        }
        if self.mp2k.is_some() && self.mp2k_ref().engaged {
            return;
        }
        if self.gs_bon().fp_give_up {
            return;
        }
        let mut any_prefilter = false;
        let mut off = 0u32;
        while off < 0x8000u32 {
            let w = self.grd32(0x03000000u32 + off);
            for bi in 0..GS_BUILDS.len() {
                let b = GS_BUILDS[bi];
                if w != b.fp_first || off as isize + b.fp_len > 0x8000 {
                    continue;
                }
                any_prefilter = true;
                let base = 0x03000000u32 + off;
                if self.gs_crc32(base, b.fp_len) == b.fp_crc {
                    let g = self.gs_bon();
                    g.sound_info = sip;
                    g.build = bi as isize;
                    g.fp_addr = base;
                    g.hook_addr = base + b.entry_off;
                    g.rev_insn_addr = if b.rev_insn_off != 0 { base + b.rev_insn_off } else { 0u32 };
                    g.rev_model = b.rev_model;
                    g.engaged = true;
                    g.resync_pending = true;
                    g.frame_pos = 0;
                    let want = (b.db_delay_frames * (g.frame_len as f32)) as isize;
                    if !g.db_delay_ovr && want != g.db_delay {
                        g.db_delay = want;
                        g.out_delay = vec![0i16; core::cmp::max(2, want * 2) as usize];
                        g.out_delay_w = 0;
                    }
                    return;
                }
            }
            off += 4;
        }
        if any_prefilter {
            let g = self.gs_bon();
            g.fp_fails += 1;
            if g.fp_fails > 32 {
                g.fp_give_up = true;
            }
        }
    }

    // ---- Per-frame channel refresh at the mixer-entry hook ----

    // PORT: Nim returns `tuple[env: uint8, alive: bool, started: bool]`.
    pub fn gs_env_step(&mut self, base: u32, status: u8) -> (u8, bool, bool) {
        let env = self.grd8(base + GSC_ENV_VOL);
        let started = (status & GS_START) != 0;
        if started {
            if (status & GS_STOP) != 0 {
                return (0u8, false, false);
            }
            let mut e = self.grd8(base + GSC_ATTACK) as isize;
            if e > 255 {
                e = 255;
            }
            return (e as u8, true, true);
        }
        if (status & GS_IEC) != 0 {
            let el = self.grd8(base + GSC_ECHO_LEN);
            if el <= 1u8 {
                return (0u8, false, false);
            }
            return (env, true, false);
        }
        if (status & GS_STOP) != 0 {
            let rel = self.grd8(base + GSC_RELEASE) as u32;
            let echo = self.grd8(base + GSC_ECHO_VOL);
            let e = ((env as u32) * rel) >> 8;
            if e > echo as u32 {
                return (e as u8, true, false);
            }
            if echo == 0 {
                return (0u8, false, false);
            }
            return (echo, true, false);
        }
        match status & 3u8 {
            2u8 => {
                let dec = self.grd8(base + GSC_DECAY) as u32;
                let e = ((env as u32) * dec) >> 8;
                let sus = self.grd8(base + GSC_SUSTAIN);
                if e > sus as u32 {
                    return (e as u8, true, false);
                }
                if sus == 0u8 {
                    let echo = self.grd8(base + GSC_ECHO_VOL);
                    if echo == 0 {
                        return (0u8, false, false);
                    }
                    return (echo, true, false);
                }
                (sus, true, false)
            }
            3u8 => {
                let mut e = env as isize + self.grd8(base + GSC_ATTACK) as isize;
                if e > 255 {
                    e = 255;
                }
                (e as u8, true, false)
            }
            _ => (env, true, false),
        }
    }

    pub fn gs_parse_reverb(&mut self) {
        self.gs_bon().rev_coef_new = 0.0;
        self.gs_bon().rev_coef_old = 0.0;
        let rev_insn_addr = self.gs_bon().rev_insn_addr;
        if rev_insn_addr == 0 {
            return;
        }
        let i0 = self.grd32(rev_insn_addr);
        let i1 = self.grd32(rev_insn_addr + 4);
        if (i0 & 0xFFFFF07Fu32) == 0xE1B06044u32 && (i1 & 0xFFFFF07Fu32) == 0xE096604Bu32 {
            let a = ((i0 >> 7) & 31) as isize;
            let b = ((i1 >> 7) & 31) as isize;
            if (17..=30).contains(&a) && (17..=30).contains(&b) {
                let g = self.gs_bon();
                g.rev_coef_new = 1.0f32 / ((1isize << (a - 16)) as f32);
                g.rev_coef_old = 1.0f32 / ((1isize << (b - 17)) as f32);
            }
        }
    }

    pub fn gs_on_frame(&mut self) {
        let sound_info = self.gs_bon().sound_info;
        let mut maxc = self.grd8(sound_info + GSI_MAX_CHANS) as isize;
        let build = self.gs_bon().build as usize;
        if maxc > GS_BUILDS[build].max_chans {
            maxc = GS_BUILDS[build].max_chans;
        }
        let v = self.grd8(sound_info + GSI_REVERB);
        self.gs_bon().reverb_strength = v;
        let v = self.grd8(sound_info + GSI_DMA_PERIOD) as isize;
        self.gs_bon().rev_period = v;
        {
            let g = self.gs_bon();
            if g.rev_period < 1 {
                g.rev_period = 1;
            } else if g.rev_period > 16 {
                g.rev_period = 16;
            }
        }
        let v = self.grd32(sound_info + GSI_PCM_RATE) as isize;
        self.gs_bon().src_rate = v;
        {
            let g = self.gs_bon();
            if g.src_rate < 1024 || g.src_rate > 65536 {
                g.src_rate = 21024;
            }
        }
        let v = self.grd32(sound_info + GSI_DIV_FREQ);
        self.gs_bon().div_freq = v;
        {
            let g = self.gs_bon();
            if g.div_freq == 0 || g.div_freq > 0xFFFFu32 {
                g.div_freq = (8388608 / g.src_rate) as u32;
            }
        }
        match self.gs_bon().rev_model {
            grmParsedShift => {
                self.gs_parse_reverb();
                let g = self.gs_bon();
                let want = (g.rev_period + 1) * GS_REV_SLOT_LEN * 2;
                if g.rev_ring.len() as isize != want {
                    g.rev_ring = vec![0.0f32; want as usize];
                    g.rev_slot = 0;
                }
                g.rev_slot = if g.rev_slot + 1 >= g.rev_period + 1 { 0 } else { g.rev_slot + 1 };
                g.rev_pos = 0;
            }
        }
        self.gs_bon().frame_pos = 0;
        for i in 0..GS_MAX_CHANNELS {
            let mut s = self.gs_bon().samplers[i as usize];
            'body: {
                if i >= maxc {
                    s.active = false;
                    break 'body;
                }
                let base = sound_info + (0x50 + i * GSC_SIZE) as u32;
                let status = self.grd8(base + GSC_STATUS);
                if (status & GS_ON) == 0 {
                    s.active = false;
                    break 'body;
                }
                let ctype = self.grd8(base + GSC_TYPE);
                if (ctype & 0x07u8) != 0 {
                    s.active = false;
                    break 'body;
                }
                let wave = self.grd32(base + GSC_WAVE);
                if wave == 0 || (wave >> 24) == 0 {
                    s.active = false;
                    break 'body;
                }
                let (env, alive, started) = self.gs_env_step(base, status);
                if !alive {
                    s.active = false;
                    break 'body;
                }
                let size = self.grd32(wave + 12);
                let loop_start = self.grd32(wave + 8);
                if (size & 0x80000000u32) != 0 {
                    s.active = false;
                    break 'body;
                }
                let synth = size == 0 && loop_start == 0;
                if synth {
                    self.gs_bon().dbg_synth_chframes += 1;
                }
                #[cfg(feature = "mp2kwav")]
                {
                    let g = self.gs_bon();
                    let mut seen = false;
                    for &w in g.dbg_waves.iter() {
                        if w == wave {
                            seen = true;
                            break;
                        }
                    }
                    if !seen && g.dbg_waves.len() < 512 {
                        g.dbg_waves.push(wave);
                    }
                }
                let data = wave + 16;
                let looping = (self.grd8(wave + 3) >> 6) != 0;
                let retrig = started || !s.active || s.wave_data != data || s.synth != synth;
                if retrig {
                    if self.gs_bon().resync_pending && !started && !synth {
                        let remaining = self.grd32(base + GSC_CT);
                        s.src_index = if remaining >= 1u32 && remaining <= size { size - remaining } else { 0u32 };
                        s.age = 1;
                    } else {
                        s.src_index = 0;
                        s.age = 0;
                    }
                    s.phase_frac = 0.0;
                    s.need_fetch = true;
                    s.tap0 = 0.0;
                    s.tap1 = 0.0;
                    s.tap2 = 0.0;
                    s.tap3 = 0.0;
                    s.phase_u = 0;
                    s.saw_iir = 0;
                    s.src_carry = 0.0;
                    s.active = true;
                    if synth {
                        s.synth_kind = self.grd8(data + 1);
                        s.duty_base = self.grd8(data + 2);
                        s.duty_step = self.grd8(data + 3);
                        s.duty_depth = self.grd8(data + 4);
                        s.duty_phase0 = self.grd8(data + 5);
                        s.duty_acc = 0;
                    }
                } else {
                    s.age += 1;
                }
                s.wave_data = data;
                s.synth = synth;
                s.freq = self.grd32(base + GSC_FREQ);
                s.loop_start = loop_start;
                s.sample_count = size;
                s.looping = looping && !synth;
                let div_freq = self.gs_bon().div_freq;
                let src_rate = self.gs_bon().src_rate;
                let eff_hz = (s.freq as f64) * (div_freq as f64) * (src_rate as f64) / 8388608.0;
                s.freq_step = (eff_hz / (APU_SAMPLE_RATE as f64)) as f32;
                if synth {
                    s.synth_step = (eff_hz * 4294967296.0 / (64.0 * (APU_SAMPLE_RATE as f64))) as u32;
                    s.saw_step = (eff_hz * 4294967296.0 / (64.0 * (src_rate as f64))) as u32;
                    s.duty_acc = s.duty_acc + s.duty_step;
                    let u = s.duty_acc + s.duty_phase0;
                    let f24 = if u >= 128u8 { ((255u8 - u) as u32) << 16 | 0xFFFFu32 } else { (u as u32) << 16 };
                    s.duty_thresh = f24 * (s.duty_depth as u32) + ((s.duty_base as u32) << 24);
                }
                let wave_region = data >> 24;
                s.in_rom = wave_region >= 0x08u32 && wave_region <= 0x0Du32;
                if s.in_rom {
                    s.rom_off = data & 0x01FFFFFFu32;
                }
                let enveff = env as u32;
                let gl = (((self.grd8(base + GSC_VOL_A) as u32) * enveff) >> 9) as f32 / 64.0f32;
                let gr = (((self.grd8(base + GSC_VOL_B) as u32) * enveff) >> 9) as f32 / 64.0f32;
                if retrig && !self.gs_bon().resync_pending {
                    s.vol_l0 = gl;
                    s.vol_r0 = gr;
                } else {
                    s.vol_l0 = s.vol_l1;
                    s.vol_r0 = s.vol_r1;
                }
                s.vol_l1 = gl;
                s.vol_r1 = gr;
            }
            self.gs_bon().samplers[i as usize] = s;
        }
        self.gs_bon().engaged_frames += 1;
        self.gs_bon().resync_pending = false;
    }

    pub fn gs_mixer_hook(&mut self) {
        let sip = self.grd32(GS_SOUNDINFO_PTR_ADDR);
        if ((sip >> 24) == 0x02u32 || (sip >> 24) == 0x03u32) && self.grd32(sip) == GS_IDENT {
            self.gs_bon().sound_info = sip;
            self.gs_bon().dbg_hook_fires += 1;
            self.gs_on_frame();
        }
    }
}

// ---- Rendering: one stereo sample per APU tick at 32768 Hz ----

impl GsBonSampler {
    #[inline]
    pub fn gs_push_tap(&mut self, v: f32) {
        (self.tap3, self.tap2, self.tap1, self.tap0) = (self.tap2, self.tap1, self.tap0, v);
    }

    pub fn gs_advance(&mut self) {
        let p = self.phase_frac + self.freq_step;
        let whole = p as u32;
        self.phase_frac = p - whole as f32;
        if whole == 0u32 {
            return;
        }
        self.src_index += whole;
        self.need_fetch = true;
        if self.src_index < self.sample_count {
            return;
        }
        if self.looping && self.loop_start < self.sample_count {
            let span = self.sample_count - self.loop_start;
            self.src_index = self.loop_start + (self.src_index - self.sample_count) % span;
        } else {
            self.src_index = self.sample_count;
            self.need_fetch = false;
        }
    }
}

#[inline]
pub fn gs_ramp(last: f32, now: f32, t: f32) -> f32 {
    last + (now - last) * t
}

impl Gba {
    // PORT: Nim also takes `rom: ptr seq[byte]` (`addr g.gba.cartridge.rom`);
    // reached through the machine here.
    #[inline]
    pub fn gs_wave_s8(&mut self, s: &GsBonSampler, rmask: u32, idx: u32) -> f32 {
        if s.in_rom {
            (self.cartridge.rom[((s.rom_off + idx) & rmask) as usize] as i8) as f32
        } else {
            (self.grd8(s.wave_data + idx) as i8) as f32
        }
    }
}

impl GsBonSampler {
    #[inline]
    pub fn gs_synth_sample(&mut self, src_ratio: f32) -> f32 {
        let result: f32;
        match self.synth_kind {
            0u8 => {
                result = if self.phase_u < self.duty_thresh { 64.0f32 } else { -64.0f32 };
                self.phase_u += self.synth_step;
            }
            1u8 => {
                self.src_carry += src_ratio;
                while self.src_carry >= 1.0f32 {
                    self.src_carry -= 1.0f32;
                    self.phase_u += self.saw_step;
                    let p = self.phase_u;
                    let ramp = ((p >> 24) as i32) - 112i32 - (((p >> 26) & 31) as i32);
                    self.saw_iir = ramp + (self.saw_iir >> 1);
                }
                result = (self.saw_iir as f32) * 0.5f32;
            }
            _ => {
                self.phase_u += self.synth_step;
                let p = self.phase_u;
                result = if p < 0x80000000u32 {
                    (((p >> 23) as i32) as f32) - 128.0f32
                } else {
                    384.0f32 - (((p >> 23) as i32) as f32)
                };
            }
        }
        result
    }
}

impl Gba {
    // PORT: Nim returns `tuple[l: int16, r: int16]`.
    pub fn gs_render_sample(&mut self) -> (i16, i16) {
        if !self.gs_bon().engaged {
            return (0i16, 0i16);
        }
        let mut outl = 0i16;
        let mut outr = 0i16;
        {
            let mut accl = 0.0f32;
            let mut accr = 0.0f32;
            let (frame_len, frame_pos, src_rate) = {
                let g = self.gs_bon();
                (g.frame_len, g.frame_pos, g.src_rate)
            };
            let t = if frame_len > 0 { (frame_pos as f32) / (frame_len as f32) } else { 0.0f32 };
            let src_ratio = if src_rate > 0 {
                (src_rate as f32) / (APU_SAMPLE_RATE as f32)
            } else {
                21024.0f32 / (APU_SAMPLE_RATE as f32)
            };
            let rmask = self.cartridge.rom_mask;
            for i in 0..GS_MAX_CHANNELS as usize {
                let mut s = self.gs_bon().samplers[i];
                if !s.active {
                    continue;
                }
                let mut sample: f32;
                if s.synth {
                    sample = s.gs_synth_sample(src_ratio);
                } else {
                    if s.need_fetch && s.src_index < s.sample_count {
                        let v = self.gs_wave_s8(&s, rmask, s.src_index);
                        s.gs_push_tap(v);
                        s.need_fetch = false;
                    }
                    // PORT: dropped when defined(gslinear)
                    sample = catmull_rom(s.tap3, s.tap2, s.tap1, s.tap0, s.phase_frac);
                    s.gs_advance();
                }
                sample = sample / 128.0f32;
                // PORT: dropped when defined(gsstepvol)
                let vl = gs_ramp(s.vol_l0, s.vol_l1, t);
                let vr = gs_ramp(s.vol_r0, s.vol_r1, t);
                accl += sample * vl;
                accr += sample * vr;
                self.gs_bon().samplers[i] = s;
            }
            let g = self.gs_bon();
            g.frame_pos += 1;
            if g.frame_len > 0 && g.frame_pos >= g.frame_len {
                g.frame_pos = g.frame_len;
            }
            let mut outl_f = accl;
            let mut outr_f = accr;
            if g.rev_ring.len() > 0 {
                let cap = GS_REV_SLOT_LEN;
                let i = if g.rev_pos < cap { g.rev_pos } else { cap - 1 };
                let nslots = g.rev_ring.len() as isize / (cap * 2);
                let cur = ((g.rev_slot * cap + i) * 2) as usize;
                let prevs = if g.rev_slot == 0 { nslots - 1 } else { g.rev_slot - 1 };
                let prev = ((prevs * cap + i) * 2) as usize;
                if g.rev_coef_new > 0.0f32 || g.rev_coef_old > 0.0f32 {
                    let oldl = ((g.rev_ring[cur] * 64.0f32).floor() as isize).clamp(-128, 127) as f32 / 64.0f32;
                    let oldr = ((g.rev_ring[cur + 1] * 64.0f32).floor() as isize).clamp(-128, 127) as f32 / 64.0f32;
                    outl_f = accl + g.rev_coef_new * g.rev_ring[prev] + g.rev_coef_old * oldr;
                    outr_f = accr + g.rev_coef_new * g.rev_ring[prev + 1] + g.rev_coef_old * oldl;
                }
                outl_f = outl_f.clamp(-2.0f32, 2.0f32);
                outr_f = outr_f.clamp(-2.0f32, 2.0f32);
                g.rev_ring[cur] = outl_f;
                g.rev_ring[cur + 1] = outr_f;
                g.rev_pos += 1;
            }
            let mk = if g.makeup > 0.0f32 { g.makeup } else { GS_BUILDS[g.build as usize].makeup };
            let li = (outl_f * 128.0f32 * mk) as i32;
            let ri = (outr_f * 128.0f32 * mk) as i32;
            outl = li.clamp(-256, 254) as i16;
            outr = ri.clamp(-256, 254) as i16;
        }
        let g = self.gs_bon();
        let mut eoutl = outl;
        let mut eoutr = outr;
        if g.db_delay > 0 && g.out_delay.len() >= 2 {
            let slots = (g.out_delay.len() >> 1) as isize;
            if g.out_delay_w >= slots {
                g.out_delay_w = 0;
            }
            let wi = (g.out_delay_w << 1) as usize;
            eoutl = g.out_delay[wi];
            eoutr = g.out_delay[wi + 1];
            g.out_delay[wi] = outl;
            g.out_delay[wi + 1] = outr;
            g.out_delay_w = g.out_delay_w + 1;
        }
        #[cfg(feature = "mp2kwav")]
        mp2kWavCapture.with(|c| {
            let mut c = c.borrow_mut();
            c.push(eoutl);
            c.push(eoutr);
        });
        (eoutl, eoutr)
    }

    pub fn init_gs_bon(&mut self) {
        let g = self.gs_bon();
        g.frame_len = APU_SAMPLE_RATE / 60;
        g.db_delay = g.frame_len;
        g.out_delay = vec![0i16; (g.db_delay * 2) as usize];
        g.out_delay_w = 0;
    }
}
