//! Port of `src/dingbat/gba/mp2k.nim` lines 1179-2181 (from `on_frame`).
//! Parameter conventions: see the head of mp2k.rs.

use super::*;

impl Gba {
    pub fn on_frame(&mut self, m: &mut Mp2kHle, sound_info: u32) {
        let mut done = false;
        if m.predict {
            if m.pend_valid {
                check_predictions(self, m, sound_info);
            }
            if m.predict {
                self.snapshot_pass(m, sound_info);
                self.learn_slot_offset(m);
                let hw = self.hw_latency(m);
                if hw > 0 && m.lat_hw_ref > 0 && (hw - m.lat_hw_ref).abs() > 96 {
                    m.lat_count = 0;
                    m.lat_avg = 0.0;
                    m.lat_n = 0;
                }
                if hw > 0 {
                    m.lat_hw_ref = hw;
                }
                self.measure_latency(m);
                m.fifo_target = (if m.lat_count >= 4 { m.lat_avg as isize } else { hw }).max(MP2K_FIFO_GUARD);
                self.apply_pending(m, sound_info);
                m.resync_pending = false;
                done = true;
            } else {
                m.pend_valid = false;
            }
        }
        if !done {
            if m.pend_valid {
                m.fifo_target = MP2K_FIFO_GUARD;
                self.apply_pending(m, sound_info);
                m.resync_pending = false;
            } else {
                for i in 0..MP2K_MAX_CHANNELS {
                    m.samplers[i].active = false;
                }
            }
            self.snapshot_pass(m, sound_info);
        }
        // --- Foreign FIFO feeder detection ---
        {
            if m.fifo_foreign {
                let mut any_active = false;
                for i in 0..MP2K_MAX_CHANNELS {
                    if m.samplers[i].active {
                        any_active = true;
                    }
                }
                m.unlatch_watch = any_active;
                if m.ab_n > 0 {
                    let agree_l = m.hle_abs_l * 2 >= m.real_abs_a && m.real_abs_a * 2 >= m.hle_abs_l;
                    let agree_r = m.hle_abs_r * 2 >= m.real_abs_b && m.real_abs_b * 2 >= m.hle_abs_r;
                    let audible = m.real_abs_a + m.real_abs_b >= (m.ab_n as i64) * 2;
                    if any_active && audible && agree_l && agree_r {
                        m.unlatch_agree += 1;
                        if m.unlatch_agree >= 60 {
                            m.fifo_foreign = false;
                            m.foreign_streak = 0;
                            m.unlatch_agree = 0;
                            m.shadow_quiet_age = 0;
                            m.dbg_unlatches += 1;
                        }
                    } else {
                        m.unlatch_agree = 0;
                    }
                    m.real_abs_a = 0;
                    m.real_abs_b = 0;
                    m.hle_abs_l = 0;
                    m.hle_abs_r = 0;
                    m.ab_n = 0;
                } else {
                    m.unlatch_agree = 0;
                }
            }
            if !m.fifo_foreign {
                let mut provenance = m.fifo_cpu_bytes - m.fifo_cpu_last >= 64;
                m.fifo_cpu_last = m.fifo_cpu_bytes;
                for c in 1..=2usize {
                    if self.dma.dmacnt_h[c].enable()
                        && self.dma.dmacnt_h[c].start_timing() == 3
                        && (self.dma.dmadad[c] == 0x040000A0u32 || self.dma.dmadad[c] == 0x040000A4u32)
                    {
                        let sad = self.dma.dmasad[c];
                        if sad < sound_info || sad >= sound_info + 0x4000u32 {
                            provenance = true;
                        }
                    }
                }
                let mut real_loud = false;
                let mut shadow_loud = false;
                if m.ab_n > 0 {
                    let real_sum = m.real_abs_a + m.real_abs_b;
                    let hle_sum = m.hle_abs_l + m.hle_abs_r;
                    #[cfg(feature = "mp2kwav")]
                    {
                        m.dbg_real_avg = (real_sum as f32) / (m.ab_n as f32);
                        m.dbg_hle_avg = (hle_sum as f32) / (m.ab_n as f32);
                    }
                    real_loud = real_sum >= (m.ab_n as i64) * 4;
                    shadow_loud = hle_sum >= (m.ab_n as i64) / 4;
                    // --- Transient foreign-overlay passthrough ---
                    let over_l = m.real_abs_a >= m.hle_abs_l * 3 + (m.ab_n as i64) * 4;
                    let over_r = m.real_abs_b >= m.hle_abs_r * 3 + (m.ab_n as i64) * 4;
                    if over_l || over_r {
                        if m.overlay_hold == 0 {
                            m.dbg_overlay_triggers += 1;
                        }
                        m.overlay_hold = 30;
                    } else if m.overlay_hold > 0 {
                        m.overlay_hold -= 1;
                    }
                    if m.overlay_hold > 0 {
                        m.dbg_overlay_passes += 1;
                    }
                    m.real_abs_a = 0;
                    m.real_abs_b = 0;
                    m.hle_abs_l = 0;
                    m.hle_abs_r = 0;
                    m.ab_n = 0;
                }
                if shadow_loud {
                    m.shadow_quiet_age = 0;
                } else if m.shadow_quiet_age < 1000 {
                    m.shadow_quiet_age += 1;
                }
                let mut any_active = false;
                for i in 0..MP2K_MAX_CHANNELS {
                    if m.samplers[i].active {
                        any_active = true;
                    }
                }
                if provenance || (real_loud && !any_active && m.shadow_quiet_age > 16) {
                    m.foreign_streak += 1;
                    if m.foreign_streak >= 3 {
                        m.fifo_foreign = true;
                    }
                } else if shadow_loud {
                    m.foreign_streak = 0;
                }
            }
        }
        #[cfg(feature = "mp2kwav")]
        {
            {
                if let Some(c) = self.fifo_dma(m) {
                    let base = self.dma.dmasad[c];
                    let mut ring: Vec<u8> = Vec::new();
                    for i in 0..1584u32 {
                        ring.push(self.rd8(base + i));
                    }
                    dbgHookRing.with(|r| *r.borrow_mut() = ring);
                }
            }
            dbgHookDmaSrc.with(|v| v.borrow_mut().push(self.dma.src[1]));
            dbgHookDmaSrc2.with(|v| v.borrow_mut().push(self.dma.src[2]));
            dbgHookSad.with(|v| v.borrow_mut().push(self.dma.dmasad[1]));
            dbgHookSad2.with(|v| v.borrow_mut().push(self.dma.dmasad[2]));
            let cnt = self.rd8(sound_info + SI_DMA_COUNTER) as isize;
            dbgHookCnt.with(|v| v.borrow_mut().push(cnt));
        }
        m.frame_seen = true;
        m.engaged = true;
        m.hook_stale = 0;
    }

    pub fn sound_rings(&mut self, m: &mut Mp2kHle, sip: u32) -> bool {
        let lo = sip + SI_PCM_BUFFER;
        let hi = lo + 2u32 * MP2K_PCM_HALF;
        let mut result = false;
        for k in 0..=1usize {
            let c = k + 1;
            m.ring_len[k] = 0;
            if self.dma.dmacnt_h[c].enable()
                && self.dma.dmacnt_h[c].start_timing() == 3
                && (self.dma.dmadad[c] == 0x040000A0u32 || self.dma.dmadad[c] == 0x040000A4u32)
            {
                let sad = self.dma.dmasad[c];
                if sad >= lo && sad + MP2K_PCM_HALF <= hi {
                    m.ring_base[k] = sad;
                    m.ring_len[k] = MP2K_PCM_HALF;
                    result = true;
                }
            }
        }
        result
    }

    // PORT: dropped when defined(mp2kwcensus) (the write census: wcSip,
    // wc_close, mp2k_wc_write and its globals)

    pub fn mixer_pass(&mut self, m: &mut Mp2kHle, sip: u32) {
        if m.pass_streak < 1000 {
            m.pass_streak += 1;
        }
        if !m.engaged && m.pass_streak < 2 {
            return;
        }
        m.dbg_hook_fires += 1;
        let cnt = self.rd8(sip + SI_DMA_COUNTER) as isize;
        let nominal = ((m.rev_spv as f32) * (APU_SAMPLE_RATE as f32) / (m.pcm_sample_rate.max(1) as f32)) as i64;
        let same = m.engaged
            && m.fifo_primed
            && cnt == m.last_pass_cnt
            && (m.apu_clock as i64) - m.last_pass_clock < nominal.max(1i64);
        m.last_pass_cnt = cnt;
        m.last_pass_clock = m.apu_clock as i64;
        if same {
            m.dbg_replaced += 1;
            m.replace_pass = true;
        }
        self.on_frame(m, sip);
        m.replace_pass = false;
    }

    /// Nim `mp2k_sound_write(m, a, w, v)`. PORT: takes `gba.mp2k` out for the
    /// body (`mp2k_sound_write_m`) and puts it back.
    #[inline(never)]
    pub fn mp2k_sound_write(&mut self, a: u32, w: u32, v: u32) {
        let mut mb = self.mp2k.take().expect("gba.mp2k is nil");
        self.mp2k_sound_write_m(&mut mb, a, w, v);
        self.mp2k = Some(mb);
    }

    pub fn mp2k_sound_write_m(&mut self, m: &mut Mp2kHle, a: u32, w: u32, v: u32) {
        let sip = m.wsip;
        if a < sip + 4u32 {
            let sh = ((a - sip) as u64) * 8;
            let wmask = if w >= 4 { 0xFFFFFFFFu64 } else { (1u64 << (w * 8)) - 1 };
            let mask = (wmask << sh) & 0xFFFFFFFFu64;
            let id = (((self.rd32(sip) as u64) & !mask) | (((v as u64) << sh) & mask)) as u32;
            if id == MP2K_IDENT_LOCK || id == MP2K_IDENT_LOCK_VOFF {
                if m.armed {
                    m.pass_streak = 0;
                }
                if self.sound_rings(m, sip) {
                    m.armed = true;
                    let mut hi = sip + 4u32;
                    for k in 0..=1usize {
                        if m.ring_len[k] > 0u32 {
                            hi = hi.max(m.ring_base[k] + m.ring_len[k]);
                        }
                    }
                    self.bus.snd_wlen = hi - sip;
                } else {
                    m.armed = false;
                    m.pass_streak = 0;
                }
            } else {
                if m.armed {
                    m.pass_streak = 0;
                }
                m.armed = false;
                self.bus.snd_wlen = 4;
            }
            return;
        }
        if !m.armed {
            return;
        }
        for k in 0..=1usize {
            if m.ring_len[k] > 0u32 && a + w > m.ring_base[k] && a < m.ring_base[k] + m.ring_len[k] {
                m.armed = false;
                self.bus.snd_wlen = 4;
                #[cfg(feature = "mp2kwav")]
                dbgPassStore.set(a);
                m.pass_store = a;
                self.mixer_pass(m, sip);
                return;
            }
        }
    }

    pub fn mp2k_frame_poll(&mut self) {
        let sip = self.rd32(MP2K_SOUNDINFO_PTR_ADDR);
        let mut ident = 0u32;
        if (sip >> 24) == 0x02u32 || (sip >> 24) == 0x03u32 {
            ident = self.rd32(sip + SI_MAGIC);
        }
        let live = ident == MP2K_IDENT_IDLE
            || ident == MP2K_IDENT_LOCK
            || ident == MP2K_IDENT_IDLE_VOFF
            || ident == MP2K_IDENT_LOCK_VOFF;
        // PORT: dropped when defined(mp2kwcensus)
        let m = self.mp2k.as_deref_mut().expect("gba.mp2k is nil");
        let bus = &mut self.bus;
        if !live {
            if m.engaged {
                m.engaged = false;
                for i in 0..MP2K_MAX_CHANNELS {
                    m.samplers[i].active = false;
                }
            }
            m.wsip = 0;
            m.armed = false;
            m.pass_streak = 0;
            bus.snd_wlen = 0;
        } else if sip != m.wsip || bus.snd_wlen == 0 {
            m.wsip = sip;
            m.armed = false;
            m.pass_streak = 0;
            bus.snd_wbase = sip;
            bus.snd_wlen = 4;
        }
        if m.engaged && m.hook_stale < 1000i32 {
            m.hook_stale += 1;
        }
    }
}

#[inline]
pub fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, mu: f32) -> f32 {
    let mu2 = mu * mu;
    0.5f32
        * (2.0f32 * p1
            + (p2 - p0) * mu
            + (2.0f32 * p0 - 5.0f32 * p1 + 4.0f32 * p2 - p3) * mu2
            + (3.0f32 * p1 - p0 - 3.0f32 * p2 + p3) * mu2 * mu)
}

impl Gba {
    #[inline]
    pub fn src_at(&mut self, s: &mut Mp2kSampler, rmask: u32, pos: i64) -> f32 {
        if pos < 0 {
            return 0.0;
        }
        if pos >= s.sample_count as i64 {
            if s.looping && s.loop_start < s.sample_count {
                let span = (s.sample_count - s.loop_start) as i64;
                return self.decode_at(s, rmask, ((s.loop_start as i64) + (pos - s.sample_count as i64) % span) as u32);
            }
            return 0.0;
        }
        self.decode_at(s, rmask, pos as u32)
    }

    #[inline]
    pub fn fetch_taps(&mut self, s: &mut Mp2kSampler, rmask: u32) {
        let i = s.src_index;
        if s.tap_i != 0xFFFFFFFFu32 && i > s.tap_i && i - s.tap_i < MP2K_TAPS as u32 {
            let d = (i - s.tap_i) as usize;
            let mut tb = s.tap_base + d;
            if tb + MP2K_TAPS > MP2K_TAP_BUF {
                for t in 0..MP2K_TAPS - d {
                    s.taps[t] = s.taps[tb + t];
                }
                tb = 0;
            }
            s.tap_base = tb;
            for t in MP2K_TAPS - d..MP2K_TAPS {
                let v = self.src_at(s, rmask, (i as i64) + (t as i64) - (MP2K_TAP_OFF as i64));
                s.taps[tb + t] = v;
            }
        } else {
            s.tap_base = 0;
            for t in 0..MP2K_TAPS {
                let v = self.src_at(s, rmask, (i as i64) + (t as i64) - (MP2K_TAP_OFF as i64));
                s.taps[t] = v;
            }
        }
        s.tap_i = i;
    }
}

impl Mp2kSampler {
    pub fn advance_cursor(&mut self, step: f32) {
        let p = self.phase_frac + step;
        let whole = p as u32;
        self.phase_frac = p - (whole as f32);
        if whole == 0u32 {
            return;
        }
        self.src_index += whole;
        if self.src_index < self.sample_count {
            return;
        }
        if self.looping && !self.reversed && self.loop_start < self.sample_count {
            let span = self.sample_count - self.loop_start;
            self.src_index = self.loop_start + (self.src_index - self.sample_count) % span;
            self.tap_i = 0xFFFFFFFFu32;
        } else {
            self.ended = true;
        }
    }
}

impl Gba {
    pub fn render_voices(&mut self, m: &mut Mp2kHle, n: isize) {
        // PORT: `rom` (addr gba.cartridge.rom) is read inside wave_u8; the
        // ml/mr/rt pointers are m.mix_l / m.mix_r / m.mix_ramp.
        let rmask = self.cartridge.rom_mask;
        let cubic = m.use_cubic;
        for k in 0..n {
            m.mix_l[k as usize] = 0.0f32;
            m.mix_r[k as usize] = 0.0f32;
        }
        let ramped = m.quality && m.frame_n > 0;
        if ramped {
            for k in 0..n {
                m.mix_ramp[k as usize] = (k as f32) / (m.frame_n as f32);
            }
        }
        const STEP_PER_HZ: f32 = 1.0f32 / (APU_SAMPLE_RATE as f32);
        let mode = if m.resample_mode == 2 {
            Mp2kInterp::Hold
        } else if m.resample_mode == 1 || !cubic {
            Mp2kInterp::Linear
        } else if m.quality {
            Mp2kInterp::Sinc
        } else {
            Mp2kInterp::Cubic
        };
        for i in 0..MP2K_MAX_CHANNELS {
            let s = &mut m.samplers[i];
            if !s.active || s.ended {
                continue;
            }
            let rate = if s.use_pcm_rate { m.pcm_sample_rate as f32 } else { s.freq as f32 };
            let raw_step = rate * STEP_PER_HZ * m.play_rate / (m.pcm_sample_rate.max(1) as f32);
            let step = if raw_step >= 0.0 && raw_step <= 16777216.0f32 { raw_step } else { 0.0f32 };
            let vl = s.vol_l;
            let vr = s.vol_r;
            let dl = s.vol_l_to - s.vol_l;
            let dr = s.vol_r_to - s.vol_r;
            for k in 0..n {
                if s.tap_i != s.src_index {
                    self.fetch_taps(s, rmask);
                }
                let T = s.tap_base + MP2K_TAP_OFF;
                let sample: f32;
                match mode {
                    Mp2kInterp::Hold => sample = s.taps[T],
                    Mp2kInterp::Linear => sample = s.taps[T] + (s.taps[T + 1] - s.taps[T]) * s.phase_frac,
                    Mp2kInterp::Sinc => {
                        sample = s.sinc_sample(step);
                    }
                    Mp2kInterp::Cubic => {
                        sample = catmull_rom(s.taps[T - 1], s.taps[T], s.taps[T + 1], s.taps[T + 2], s.phase_frac);
                    }
                }
                let mut gl = vl;
                let mut gr = vr;
                if ramped && k > 0 {
                    gl = vl + dl * m.mix_ramp[k as usize];
                    gr = vr + dr * m.mix_ramp[k as usize];
                }
                let cl = sample * gl;
                let cr = sample * gr;
                m.mix_l[k as usize] += cl;
                m.mix_r[k as usize] += cr;
                #[cfg(feature = "mp2kwav")]
                {
                    let iu = i as usize;
                    let sn = sample / 128.0f32;
                    let mut a = dbgVoiceRawSq.get();
                    a[iu] += (sn as f64) * (sn as f64);
                    dbgVoiceRawSq.set(a);
                    let mut a = dbgVoiceRawPk.get();
                    a[iu] = a[iu].max(sn.abs());
                    dbgVoiceRawPk.set(a);
                    let mut a = dbgVoiceOutSq.get();
                    a[iu] += (cl as f64) * (cl as f64) + (cr as f64) * (cr as f64);
                    dbgVoiceOutSq.set(a);
                    let mut a = dbgVoiceOutPk.get();
                    a[iu] = a[iu].max(cl.abs().max(cr.abs()));
                    dbgVoiceOutPk.set(a);
                    let mut a = dbgVoiceN.get();
                    a[iu] += 1;
                    dbgVoiceN.set(a);
                    let mut a = dbgVoiceComp.get();
                    a[iu] = s.compressed;
                    dbgVoiceComp.set(a);
                    let kind = if s.compressed { 1 } else { 0 };
                    let mut a = dbgKindRawSq.get();
                    a[kind] += (sn as f64) * (sn as f64);
                    dbgKindRawSq.set(a);
                    let mut a = dbgKindRawPk.get();
                    a[kind] = a[kind].max(sn.abs());
                    dbgKindRawPk.set(a);
                    let mut a = dbgKindN.get();
                    a[kind] += 1;
                    dbgKindN.set(a);
                    if s.age == 0 {
                        // attack frame (first frame after note-on)
                        dbgAttackSq.set(dbgAttackSq.get() + (cl as f64) * (cl as f64) + (cr as f64) * (cr as f64));
                        dbgAttackPk.set(dbgAttackPk.get().max(cl.abs().max(cr.abs())));
                        dbgAttackN.set(dbgAttackN.get() + 1);
                    }
                }
                s.advance_cursor(step);
                if s.ended {
                    break;
                }
            }
        }
    }

    pub fn render_one(&mut self, m: &mut Mp2kHle, accl: f32, accr: f32) -> (f32, f32) {
        let mut outl_f = accl;
        let mut outr_f = accr;
        if m.reverb_ring.len() > 0 {
            let cap = MP2K_REV_SLOT_LEN;
            let mut i = m.rev_phase as isize;
            if i >= m.rev_spv {
                i = m.rev_spv - 1;
            }
            let cur = ((m.rev_slot * cap + i) * 2) as usize;
            if i != m.rev_cell {
                let nxts = if m.rev_slot + 1 >= m.rev_period { 0 } else { m.rev_slot + 1 };
                let nxt = ((nxts * cap + i) * 2) as usize;
                m.rev_seed_prev = m.rev_seed;
                if m.reverb_strength > 0u8 {
                    let sum = m.reverb_ring[cur] + m.reverb_ring[cur + 1] + m.reverb_ring[nxt] + m.reverb_ring[nxt + 1];
                    m.rev_seed = sum * (m.reverb_strength as f32) * (1.0f32 / 512.0f32);
                } else {
                    m.rev_seed = 0.0;
                }
                m.reverb_ring[cur] = accl + m.rev_seed;
                m.reverb_ring[cur + 1] = accr + m.rev_seed;
                m.rev_cell = i;
            }
            let mut seed = m.rev_seed;
            if m.quality {
                let frac = mp2k_fclamp(m.rev_phase - (i as f32), 0.0f32, 1.0f32);
                seed = m.rev_seed_prev + (m.rev_seed - m.rev_seed_prev) * frac;
            }
            outl_f = accl + seed;
            outr_f = accr + seed;
            m.rev_phase += m.play_rate * (1.0f32 / (APU_SAMPLE_RATE as f32));
            m.rev_pos += 1;
        }
        let li = mp2k_fclamp(outl_f * 2.0f32, -256.0f32, 254.0f32);
        let ri = mp2k_fclamp(outr_f * 2.0f32, -256.0f32, 254.0f32);
        m.dbg_out_energy += (outl_f.abs() + outr_f.abs()) as f64;
        m.dbg_out_count += 1;
        let mut fa = ri;
        let mut fb = li;
        match m.mono_mode {
            Mp2kMono::FifoA => fb = 0.0,
            Mp2kMono::FifoB => fa = 0.0,
            Mp2kMono::Stereo => {}
        }
        (fa, fb)
    }

    #[cfg(feature = "mp2kwav")]
    pub fn dbg_pass_note(&mut self, m: &mut Mp2kHle, level: isize, kind: &str, step: isize) {
        if std::env::var("DINGBAT_PASSDUMP").unwrap_or_default().len() == 0 {
            return;
        }
        let pass = dbgPassPlaced.with(|v| v.borrow().len()) as isize;
        let cap_n = mp2kWavCapture.with(|c| c.borrow().len()) as isize;
        dbgPassPlaced.with(|v| v.borrow_mut().push(cap_n / 2 + level));
        dbgPassReal.with(|v| v.borrow_mut().push([-1, -1]));
        dbgWatch.with(|w| {
            let mut w = w.borrow_mut();
            let mut k = 0usize;
            while k < w.len() {
                if w[k].1 < pass - 16 {
                    w.swap_remove(k); // Nim `del`
                } else {
                    k += 1;
                }
            }
            w.push((dbgPassStore.get(), pass, 0));
        });
        let fifo = self.fifo_dma(m);
        let sb = self.ring_slot_bytes(m);
        if let Some(c) = fifo
            && sb > 0
            && m.pend_period > 0
        {
            let cnt = m.pend_cnt;
            let slot = ((if cnt <= 1 { 0 } else { m.pend_period - (cnt - 1) }) + m.slot_off) % m.pend_period;
            let a = self.dma.dmasad[c] + (slot * sb) as u32;
            dbgWatch.with(|w| w.borrow_mut().push((a, pass, 1)));
        }
        let tgt = m.fifo_target;
        let hw = self.hw_latency(m);
        let info = format!(
            "{} tgt={} hw={} lat={}/{} lvl={} step={} err={:.1} settle={} pred={} store={:08X} cnt={}",
            kind,
            tgt,
            hw,
            m.lat_avg as isize,
            m.lat_count,
            level,
            step,
            m.fifo_err_avg,
            m.fifo_settle,
            m.predict,
            dbgPassStore.get(),
            m.pend_cnt
        );
        dbgPassInfo.with(|v| v.borrow_mut().push(info));
    }

    pub fn render_frame_samples(&mut self, m: &mut Mp2kHle, level: isize) {
        let cap = m.fifo.len() as isize / 2;
        let nominal = (m.rev_spv as f32) * (APU_SAMPLE_RATE as f32) / mp2k_fmax(m.play_rate, 1.0f32);
        m.last_frame_w = m.fifo_w;
        m.fifo_acc += nominal;
        let mut n = m.fifo_acc as isize;
        m.fifo_acc -= n as f32;
        if n > cap - level - 1 {
            n = cap - level - 1;
        }
        m.frame_n = n;
        self.render_voices(m, n);
        for i in 0..n {
            let (a, b) = {
                let accl = m.mix_l[i as usize];
                let accr = m.mix_r[i as usize];
                self.render_one(m, accl, accr)
            };
            let wi = ((m.fifo_w % cap) * 2) as usize;
            m.fifo[wi] = a;
            m.fifo[wi + 1] = b;
            m.fifo_w += 1;
        }
        if m.fifo_r >= cap {
            m.fifo_r -= cap;
            m.fifo_w -= cap;
            m.last_frame_w -= cap;
        }
    }

    pub fn slot_timing(&mut self, m: &mut Mp2kHle, level: isize, nominal: f32) -> (bool, f32) {
        let sb = self.ring_slot_bytes(m);
        let period = m.pend_period;
        let rate = if sb > 0 { self.dma_rate(m, sb) } else { 0.0f32 };
        // PORT: `dc` (Nim's first binding) is bound once the calls that take the
        // whole `gba` are done.
        let dc = &mut self.apu.dma_channels;
        let cnt = m.pend_cnt;
        let slot = if period > 0 { ((if cnt <= 1 { 0 } else { period - (cnt - 1) }) + m.slot_off) % period } else { 0 };
        let now = m.apu_clock;
        let now_cyc = self.scheduler.cycles as i64;
        let f = mp2k_fmax(nominal, 1.0f32);
        let frames8 = ((8.0f32 * f) as i64) * (APU_SAMPLE_PERIOD as i64);
        let mut best: isize = -1;
        for k in 0..=3usize {
            if dc.watch_addr[k] == 0u32 {
                continue;
            }
            if dc.watch_clock[k] >= 0 {
                let span = ((dc.watch_cyc[k] - m.watch_pass_cyc[k]) as f32) / (APU_SAMPLE_PERIOD as f32);
                if (span - ((dc.watch_clock[k] - m.watch_pass[k]) as f32)).abs() > 2.0f32 {
                    dc.watch_addr[k] = 0;
                } else if best < 0 || m.watch_pass_cyc[k] > m.watch_pass_cyc[best as usize] {
                    best = k as isize;
                }
            } else if now_cyc - m.watch_pass_cyc[k] > frames8 {
                dc.watch_addr[k] = 0;
            }
        }
        if best >= 0 && rate > 0.0 {
            let b = best as usize;
            let per = (APU_SAMPLE_RATE as f32) / rate;
            let delay = (if dc.fifo_interp { 2.0f32 * per } else { 0.5f32 * per }) - 0.5f32;
            m.meas_valid = true;
            m.meas_play = (dc.watch_clock[b] as f32) + delay;
            m.meas_pass = m.watch_pass[b];
            m.meas_slot = m.watch_slot[b];
            m.meas_cyc = m.watch_pass_cyc[b];
            for k in 0..=3usize {
                if dc.watch_addr[k] != 0u32 && m.watch_pass_cyc[k] <= m.meas_cyc {
                    dc.watch_addr[k] = 0;
                }
            }
        }
        if m.pass_store != 0u32 && period > 0 {
            let mut w: isize = -1;
            for k in 0..=3usize {
                if dc.watch_addr[k] == 0u32 {
                    w = k as isize;
                    break;
                }
            }
            if w < 0 {
                w = 0;
                for k in 1..=3usize {
                    if m.watch_pass_cyc[k] < m.watch_pass_cyc[w as usize] {
                        w = k as isize;
                    }
                }
            }
            let wu = w as usize;
            dc.watch_addr[wu] = m.pass_store;
            dc.watch_clock[wu] = -1;
            m.watch_pass[wu] = now;
            m.watch_pass_cyc[wu] = now_cyc;
            m.watch_slot[wu] = slot;
        }
        if !m.meas_valid
            || period <= 0
            || now_cyc - m.meas_cyc > frames8
            || (((now_cyc - m.meas_cyc) as f32) / (APU_SAMPLE_PERIOD as f32) - ((now - m.meas_pass) as f32)).abs()
                > 2.0f32
        {
            return (false, 0.0f32);
        }
        let kc = ((slot - m.meas_slot) % period + period) % period;
        let kt = ((now - m.meas_pass) as f32) / f;
        let k = kc + period * (((kt - (kc as f32)) / (period as f32)).round() as isize);
        (true, ((now + level) as f32) - (m.meas_play + (k as f32) * f))
    }

    pub fn render_frame(&mut self, m: &mut Mp2kHle) {
        let mut level = m.fifo_w - m.fifo_r;
        if level < 0 {
            level = 0;
        }
        let cap = m.fifo.len() as isize / 2;
        if !m.fifo_primed {
            m.fifo_primed = true;
            m.fifo_settle = MP2K_FIFO_SETTLE;
            m.fifo_settle_ref = m.fifo_target;
            let mut pre = m.fifo_target;
            if pre > cap / 2 {
                pre = cap / 2;
            }
            for i in 0..pre {
                let wi = ((m.fifo_w % cap) * 2) as usize;
                m.fifo[wi] = 0.0;
                m.fifo[wi + 1] = 0.0;
                m.fifo_w += 1;
            }
            level = m.fifo_w - m.fifo_r;
        }
        let nominal = (m.rev_spv as f32) * (APU_SAMPLE_RATE as f32) / mp2k_fmax(m.play_rate, 1.0f32);
        if m.replace_pass {
            m.fifo_w = m.last_frame_w.max(m.fifo_r);
            level = m.fifo_w - m.fifo_r;
            #[cfg(feature = "mp2kwav")]
            self.dbg_pass_note(m, level, "R", 0);
            self.render_frame_samples(m, level);
            return;
        }
        if level > m.fifo_target + (nominal as isize) * 2 {
            m.fifo_r = m.fifo_w - m.fifo_target;
            level = m.fifo_target;
        }
        let (known, place_err) = if m.predict { self.slot_timing(m, level, nominal) } else { (false, 0.0f32) };
        if known {
            let e = place_err.round() as isize;
            let half = ((nominal as isize) / 2).max(1);
            let mut go = e;
            if e.abs() >= half {
                if m.place_big == 0 || (e - m.place_big).abs() > 16 {
                    m.place_big = e;
                    go = 0;
                }
            } else {
                m.place_big = 0;
            }
            if go.abs() > 8 {
                m.fifo_err_avg = 0.0;
                m.fifo_trimming = false;
            } else {
                m.fifo_err_avg += (place_err - m.fifo_err_avg) * 0.125f32;
                go = if m.fifo_err_avg > 0.6f32 {
                    1
                } else if m.fifo_err_avg < -0.6f32 {
                    -1
                } else {
                    0
                };
            }
            if go > 8 && level > go {
                m.fifo_r += go;
                level -= go;
                m.dbg_steps += 1;
                m.place_big = 0;
            } else if go < -8 && level > 0 && level - go < cap - 2 {
                let li = (((m.fifo_w - 1) % cap) * 2) as usize;
                for i in 0..-go {
                    let wi = ((m.fifo_w % cap) * 2) as usize;
                    m.fifo[wi] = m.fifo[li];
                    m.fifo[wi + 1] = m.fifo[li + 1];
                    m.fifo_w += 1;
                }
                level -= go;
                m.dbg_steps += 1;
                m.place_big = 0;
            } else if go == 1 && level > 1 {
                m.fifo_r += 1;
                level -= 1;
                m.fifo_err_avg -= 1.0;
            } else if go == -1 && level > 0 && level < cap - 2 {
                let li = (((m.fifo_w - 1) % cap) * 2) as usize;
                let wi = ((m.fifo_w % cap) * 2) as usize;
                m.fifo[wi] = m.fifo[li];
                m.fifo[wi + 1] = m.fifo[li + 1];
                m.fifo_w += 1;
                level += 1;
                m.fifo_err_avg += 1.0;
            }
            m.fifo_step_ref = m.fifo_target;
            #[cfg(feature = "mp2kwav")]
            {
                let cap_n = mp2kWavCapture.with(|c| c.borrow().len()) as isize;
                dbgHookCapIdx.with(|v| v.borrow_mut().push(cap_n / 2 + level));
                self.dbg_pass_note(m, level, "S", go);
            }
            self.render_frame_samples(m, level);
            return;
        }
        // Level control.
        if (m.fifo_target - m.fifo_settle_ref).abs() >= 2 {
            m.fifo_settle = MP2K_FIFO_SETTLE;
            m.fifo_settle_ref = m.fifo_target;
        }
        #[allow(unused_mut)]
        let mut wide = MP2K_FIFO_BAND;
        #[cfg(feature = "mp2kwav")]
        {
            let bandenv = std::env::var("DINGBAT_MP2K_BAND").unwrap_or_default();
            if bandenv.len() > 0 {
                wide = bandenv.trim().parse::<f64>().expect("parseFloat") as f32;
            }
        }
        let band = if m.fifo_settle > 0 || m.fifo_trimming { 0.5f32 } else { wide };
        if m.fifo_settle > 0 {
            m.fifo_settle -= 1;
        }
        m.fifo_err_avg += (((level - m.fifo_target) as f32) - m.fifo_err_avg) * (1.0f32 / 32.0f32);
        let level_in = level;
        let mut step_err = level - m.fifo_target;
        let target_moved = (m.fifo_target - m.fifo_step_ref).abs() > 96;
        m.fifo_step_ref = m.fifo_target;
        let nomi = (nominal as isize).max(1);
        if !target_moved && step_err.abs() * 2 >= nomi {
            let frames = (step_err.abs() + nomi / 2) / nomi;
            step_err = if step_err > 0 { frames * nomi } else { -frames * nomi };
        }
        if step_err > 96 && level > step_err {
            m.fifo_r += step_err;
            level -= step_err;
            m.fifo_err_avg = 0.0;
        } else if step_err < -96 && level > 0 && level - step_err < cap - 2 {
            let li = (((m.fifo_w - 1) % cap) * 2) as usize;
            for i in 0..-step_err {
                let wi = ((m.fifo_w % cap) * 2) as usize;
                m.fifo[wi] = m.fifo[li];
                m.fifo[wi + 1] = m.fifo[li + 1];
                m.fifo_w += 1;
            }
            level -= step_err;
            m.fifo_err_avg = 0.0;
        } else if m.fifo_err_avg > band && level > 1 {
            m.fifo_trimming = true;
            m.fifo_r += 1;
            level -= 1;
            m.fifo_err_avg -= 1.0;
        } else if m.fifo_err_avg < -band && level > 0 && level < cap - 2 {
            m.fifo_trimming = true;
            let li = (((m.fifo_w - 1) % cap) * 2) as usize;
            let wi = ((m.fifo_w % cap) * 2) as usize;
            m.fifo[wi] = m.fifo[li];
            m.fifo[wi + 1] = m.fifo[li + 1];
            m.fifo_w += 1;
            level += 1;
            m.fifo_err_avg += 1.0;
        } else {
            m.fifo_trimming = false;
        }
        #[cfg(feature = "mp2kwav")]
        {
            // capture index at which this frame's first sample will be emitted
            let cap_n = mp2kWavCapture.with(|c| c.borrow().len()) as isize;
            dbgHookCapIdx.with(|v| v.borrow_mut().push(cap_n / 2 + level));
            self.dbg_pass_note(m, level, "N", level_in - level);
        }
        self.render_frame_samples(m, level);
    }

    pub fn render_sample(&mut self) -> (i16, i16) {
        let m = self.mp2k();
        if !m.engaged {
            m.fine_a = 0.0;
            m.fine_b = 0.0;
            return (0i16, 0i16);
        }
        m.apu_clock += 1;
        let mut fa = m.fifo_last_a;
        let mut fb = m.fifo_last_b;
        if m.fifo_w > m.fifo_r && m.fifo.len() > 0 {
            let cap = m.fifo.len() as isize / 2;
            let ri = ((m.fifo_r % cap) * 2) as usize;
            fa = m.fifo[ri];
            fb = m.fifo[ri + 1];
            m.fifo_r += 1;
            m.fifo_last_a = fa;
            m.fifo_last_b = fb;
        }
        let ia = (fa as i32) as i16;
        let ib = (fb as i32) as i16;
        if m.quality {
            m.fine_a = fa;
            m.fine_b = fb;
        } else {
            m.fine_a = ia as f32;
            m.fine_b = ib as f32;
        }
        #[cfg(feature = "mp2kwav")]
        mp2kWavCapture.with(|c| {
            let mut c = c.borrow_mut();
            c.push(ia);
            c.push(ib);
        });
        (ia, ib)
    }

    pub fn init_mp2k(&mut self) {
        let m = self.mp2k();
        m.use_cubic = true;
        m.quality = true;
        build_sinc_table();
        m.fifo = vec![0.0f32; (MP2K_FIFO_CAP * 2) as usize];
        m.mix_l = vec![0.0f32; MP2K_FIFO_CAP as usize];
        m.mix_r = vec![0.0f32; MP2K_FIFO_CAP as usize];
        m.mix_ramp = vec![0.0f32; MP2K_FIFO_CAP as usize];
        m.ring_copy = vec![0u8; 8192];
        m.ring_prev_slot = -1;
        m.predict = std::env::var("DINGBAT_MP2K_LATE").unwrap_or_default() != "1";
    }
}
