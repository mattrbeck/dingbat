//! Port of `src/dingbat/gba/mp2k.nim` from `on_frame` on.
//! Parameter conventions: see the head of mp2k.rs.

use super::*;

impl Gba {
    /// Once per mixer pass, at its first ring store before it lands. Predictive:
    /// snapshot the pass, predict its envelope, render its frame now and let the
    /// FIFO hold it until the hardware plays it; the prediction is checked at
    /// the next pass. Otherwise (a vintage whose envelope rule the prediction
    /// misses) the PREVIOUS pass's frame is rendered from its snapshot and the
    /// bytes it left, one pass late, which on Emerald is also the hardware's
    /// latency.
    pub fn on_frame(&mut self, m: &mut Mp2kHle, sound_info: u32) {
        let mut done = false;
        if m.predict {
            if m.pend_valid {
                self.check_predictions(m, sound_info);
            }
            if m.predict {
                self.snapshot_pass(m, sound_info);
                self.learn_slot_offset(m);
                // A DMA the game re-times moves the estimate by more than a
                // refill's jitter: drop the old latencies and take the estimate
                // until four crossings are in (Tarzan: Return to the Jungle
                // re-times at its ninth pass; averaging down from the old
                // latency, or keeping it, left its start late for seconds).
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
        // Some games ship m4a for SFX but stream their MUSIC around the
        // engine's channels (Batman Vengeance fills pcmBuffer just in time
        // mid-frame and erases it after the DMA drains, so no channel is ever
        // active); substituting the shadow would silence that music. Three
        // engine/bus signals latch substitution off for the session, never
        // keyed on game ID: FIFO bytes written by anything but special-timing
        // DMA1/2 (the driver feeds the FIFOs only through those); a FIFO DMA
        // sourcing outside the SoundInfo work area (pcmBuffer is at +0x350);
        // and the real stream persistently audible while the shadow is
        // persistently silent (an engine stream cannot sound with every
        // channel idle, and if the shadow were wrongly silent the game's own
        // audio is the right fallback anyway). Foreign audio is BURSTY, so
        // evidence accumulates rather than needing a consecutive streak: a
        // feeder hit or real-audible-while-shadow-silent counts, the shadow
        // sounding with no feeder hit resets, both silent holds.
        {
            if m.fifo_foreign {
                // Latched: earn the way back. Often the latch was ONE boot-time
                // voice clip streamed while an ordinary m4a engine idled
                // (Rockman EXE 3 at its title). With any channel active the
                // shadow renders un-emitted (unlatch_watch, apu.rs); agreement
                // with the real stream (each side within 2x, audible) for 60
                // CONSECUTIVE passes re-arms substitution. A true-foreign game
                // never keys an m4a channel; a hybrid mid-clip has real >>
                // shadow on a side and resets the count; a wrong unlatch is
                // covered by the overlay passthrough and re-latched.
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
                for c in 1..3usize {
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
                // Real vs shadow energy since the last pass (summed in
                // apu.rs), FIFO latch units (s8*2): real avg(|L|+|R|) >= 4 is
                // clearly audible, shadow avg < 0.25 genuinely silent.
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
                    // Hybrids overlay their OWN stream on the engine's output
                    // (Kinniku Banzuke 2 streams announcer speech into the B
                    // half while m4a music plays). A real side carrying three
                    // times the shadow's same side plus an audibility floor
                    // cannot be the engine's mix (both halves come from one
                    // channel loop). While held, apu.rs emits the REAL stream
                    // with the shadow still rendering underneath; reversible
                    // per pass, and the 30-pass hold spans gaps between
                    // sentences.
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
                // Energy evidence needs every channel idle (with one active the
                // engine owns what sounds) and the shadow silent longer than the
                // real ring can still be draining engine audio (pcmDmaPeriod <=
                // 16 frames): a song-stop tail is not foreign.
                let mut any_active = false;
                for i in 0..MP2K_MAX_CHANNELS {
                    if m.samplers[i].active {
                        any_active = true;
                    }
                }
                if provenance || (real_loud && !any_active && m.shadow_quiet_age > 16) {
                    // Three evidence passes suffice, so sparse stingers still
                    // latch within seconds.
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
                if let Some(c) = self.fifo_dma() {
                    let base = self.dma.dmasad[c];
                    let mut ring: Vec<u8> = Vec::new();
                    for i in 0..1584u32 {
                        ring.push(self.rd8(base + i));
                    }
                    DBG_HOOK_RING.with(|r| *r.borrow_mut() = ring);
                }
            }
            DBG_HOOK_DMA_SRC.with(|v| v.borrow_mut().push(self.dma.src[1]));
            DBG_HOOK_DMA_SRC2.with(|v| v.borrow_mut().push(self.dma.src[2]));
            DBG_HOOK_SAD.with(|v| v.borrow_mut().push(self.dma.dmasad[1]));
            DBG_HOOK_SAD2.with(|v| v.borrow_mut().push(self.dma.dmasad[2]));
            let cnt = self.rd8(sound_info + SI_DMA_COUNTER) as isize;
            DBG_HOOK_CNT.with(|v| v.borrow_mut().push(cnt));
        }
        m.frame_seen = true;
        m.engaged = true;
        m.hook_stale = 0;
    }

    /// The ring each enabled special-timing DMA feeding FIFO A or B replays:
    /// MP2K_PCM_HALF bytes from its source, counted only inside this
    /// SoundInfo's pcmBuffer. False when no sound DMA plays from it (a game
    /// streaming around the engine).
    pub fn sound_rings(&self, m: &mut Mp2kHle, sip: u32) -> bool {
        let lo = sip + SI_PCM_BUFFER;
        let hi = lo + 2u32 * MP2K_PCM_HALF;
        let mut result = false;
        for k in 0..2usize {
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

    /// The mixer is about to store its first ring byte of the pass. A driver
    /// not yet engaged needs two such passes in a row: initialisation takes the
    /// lock and clears the buffer once without mixing (Golden Sun, Mother 3:
    /// one ring store in a dozen locks at boot).
    pub fn mixer_pass(&mut self, m: &mut Mp2kHle, sip: u32) {
        if m.pass_streak < 1000 {
            m.pass_streak += 1;
        }
        if !m.engaged && m.pass_streak < 2 {
            return;
        }
        m.dbg_hook_fires += 1;
        // A second pass within a frame's worth of samples that finds
        // pcmDmaCounter unmoved rewrites the same slot, and the hardware plays
        // the later mix: its frame replaces the unplayed part of the previous
        // one (GT Championship, every twenty frames or so).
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

    /// Takes `gba.mp2k` out for the body (`mp2k_sound_write_m`) and puts it back.
    #[inline(never)]
    pub fn mp2k_sound_write(&mut self, a: u32, w: u32, v: u32) {
        let mut mb = self.mp2k.take().expect("gba.mp2k is nil");
        self.mp2k_sound_write_m(&mut mb, a, w, v);
        self.mp2k = Some(mb);
    }

    /// A work-RAM store of `w` bytes of `v` at `a` inside the bus's sound window,
    /// before it lands. A store to ident arms or disarms the pass by the value
    /// ident will hold; the first ring store of an armed pass runs it.
    ///
    /// Runtime detection, nothing learned about the game's code: a pass is the
    /// lock write followed by the mixer's first store into a ring a sound DMA
    /// plays (sound_rings; the ring, not all of pcmBuffer, since Beast
    /// Shooter's sequencer keeps scratch words in the half it does not play).
    /// The mixer seeds the slot it is about to fill before it touches any
    /// channel, so that store is the last moment the table holds this pass's
    /// note-ons and the previous pass's envelopes. An archive-wide write census
    /// found no envelope byte (+0x09..+0x0B) stored before it on any locked
    /// pass, and Camelot's mixer (Golden Sun) never mixing under the lock:
    /// tools/mp2kprobe/README.md "Pass detection". The bus offers only stores
    /// in one window (snd_wbase / snd_wlen): ident between passes, SoundInfo to
    /// the end of its rings from the lock to the first ring store.
    pub fn mp2k_sound_write_m(&mut self, m: &mut Mp2kHle, a: u32, w: u32, v: u32) {
        let sip = m.wsip;
        if a < sip + 4u32 {
            let sh = ((a - sip) as u64) * 8;
            let wmask = if w >= 4 { 0xFFFFFFFFu64 } else { (1u64 << (w * 8)) - 1 };
            let mask = (wmask << sh) & 0xFFFFFFFFu64;
            let id = (((self.rd32(sip) as u64) & !mask) | (((v as u64) << sh) & mask)) as u32;
            if id == MP2K_IDENT_LOCK || id == MP2K_IDENT_LOCK_VOFF {
                // the previous lock ended with no ring store: the streak breaks
                if m.armed {
                    m.pass_streak = 0;
                }
                if self.sound_rings(m, sip) {
                    m.armed = true;
                    let mut hi = sip + 4u32;
                    for k in 0..2usize {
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
        for k in 0..2usize {
            if m.ring_len[k] > 0u32 && a + w > m.ring_base[k] && a < m.ring_base[k] + m.ring_len[k] {
                m.armed = false;
                self.bus.snd_wlen = 4;
                #[cfg(feature = "mp2kwav")]
                DBG_PASS_STORE.set(a);
                m.pass_store = a;
                self.mixer_pass(m, sip);
                return;
            }
        }
    }

    /// Once a frame while mp2k_hle is on (2 IWRAM reads): keeps the sound
    /// window on the published SoundInfo, and disengages if ident disappears
    /// (engine torn down) so stale samplers cannot loop on.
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

/// Catmull-Rom spline between p1 and p2 (mu in 0..1), Paul Bourke's closed form.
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
    /// Source sample at a play position that may lie outside the data: silence
    /// before the note; past the end a looping sample wraps and a one-shot reads
    /// silence, as the driver's linear interpolation runs toward the loop
    /// target at the wrap (P7: 127 -> 96) and toward zero at the end.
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

    /// taps = play positions cursor-MP2K_TAP_OFF onward, the kernel centred on
    /// the cursor: the output at phase mu lies between taps[MP2K_TAP_OFF] and
    /// the next, so a voice lands where the driver's does (P2: the driver's
    /// impulse at source index 200 answers at the same index). A short advance
    /// slides the window through the double-length buffer, copying back only
    /// at its end; anything else refetches.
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
    /// Move the cursor `step` source samples. A looping sample wraps modulo its
    /// loop; a one-shot or reversed one (the driver's reverse path never reads
    /// the loop fields) goes silent at its end, as the driver's does (P7: the
    /// frame's remaining bytes are 0, then the channel is dropped).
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
    /// The frame's voices summed per side into mix_l / mix_r, one voice at a
    /// time across the frame (sums in channel order, as a sample-at-a-time loop
    /// would take them). The driver itself interpolates linearly (P2);
    /// `resample_mode` 1/2 select linear / hold for parity checks.
    ///
    /// Quality tier (m.quality, the default; off for parity checks): the
    /// driver's envelopes, gains and timing, not its arithmetic where that is a
    /// hardware limit (tools/mp2kprobe/README.md "What the HLE deliberately does
    /// differently"). Here: gains ramp across the frame to the next pass's
    /// predicted value (the driver mixes each pass flat; a decaying note's
    /// staircase is a 60 Hz buzz on hardware) and are the exact product, not
    /// the twice-truncated byte.
    pub fn render_voices(&mut self, m: &mut Mp2kHle, n: isize) {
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
            // The driver steps a voice by rate / pcmFreq a byte (a TYPE_FIX
            // voice's rate is pcmFreq) and the timer plays the bytes at
            // play_rate.
            let rate = if s.use_pcm_rate { m.pcm_sample_rate as f32 } else { s.freq as f32 };
            let raw_step = rate * STEP_PER_HZ * m.play_rate / (m.pcm_sample_rate.max(1) as f32);
            // The phase indexes the sinc tables, and advance_cursor keeps it in
            // 0..1 only for a step it can split exactly: any other (negative,
            // NaN, past 2^24) holds the voice still.
            let step =if (0.0..=16777216.0f32).contains(&raw_step) { raw_step } else { 0.0f32 };
            let vl = s.vol_l;
            let vr = s.vol_r;
            let dl = s.vol_l_to - s.vol_l;
            let dr = s.vol_r_to - s.vol_r;
            for k in 0..n {
                if s.tap_i != s.src_index {
                    self.fetch_taps(s, rmask);
                }
                let t = s.tap_base + MP2K_TAP_OFF;
                let sample = match mode {
                    Mp2kInterp::Hold => s.taps[t],
                    Mp2kInterp::Linear => s.taps[t] + (s.taps[t + 1] - s.taps[t]) * s.phase_frac,
                    Mp2kInterp::Sinc => s.sinc_sample(step),
                    Mp2kInterp::Cubic => {
                        catmull_rom(s.taps[t - 1], s.taps[t], s.taps[t + 1], s.taps[t + 2], s.phase_frac)
                    }
                };
                // s8 units in, the driver's per-channel byte out: sample *
                // side / 256.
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
                s.advance_cursor(step);
                if s.ended {
                    break;
                }
            }
        }
    }

    /// One (FIFO A, FIFO B) sample from the frame's voice sums: reverb seed,
    /// latch scale, FIFO assignment.
    ///
    /// Reverb, the driver's buffer-seed echo (tools/mp2kprobe/README.md "What
    /// the driver does"): before mixing any voice the driver seeds the slot it
    /// overwrites with (both halves of that slot + both halves of the next) *
    /// reverb/512, stored mono to both halves; voices add on top. A two-tap (P,
    /// P-1 frames) feedback comb, stable for reverb <= 127. P6, reverb 64,
    /// period 7: an impulse of 50 echoes as 12 at 6 and 7 frames, then 3 / 6 / 3
    /// at 12 / 13 / 14, this model to the byte.
    ///
    /// The seed pairs sample i of this pass with sample i of the passes P and
    /// P-1 ago at the ENGINE's pcmFreq, so reverb_ring runs at that rate: on
    /// cell entry the seed is computed and this pass's wet output point-sampled
    /// in, then the seed held (the DMA/DAC's zero-order hold). A 32768 Hz ring
    /// under-echoes, since the seed sums two consecutive frames and the
    /// buffer's band-limited self-correlation is the loop gain (FireRed A/B
    /// against the real FIFO). Omitted as sub-LSB: the driver's one-LSB nudge of
    /// negative seeds and the s8 store's quantization and wrap. MONO: both
    /// sides equal, the sum is 2*(cur + next), same /512.
    pub fn render_one(&self, m: &mut Mp2kHle, accl: f32, accr: f32) -> (f32, f32) {
        let mut outl_f = accl;
        let mut outr_f = accr;
        if !m.reverb_ring.is_empty() {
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
            // Quality tier: interpolate the echo between cells; the hold is the
            // DMA/DAC's replay, not the music.
            if m.quality {
                let frac = mp2k_fclamp(m.rev_phase - (i as f32), 0.0f32, 1.0f32);
                seed = m.rev_seed_prev + (m.rev_seed - m.rev_seed_prev) * frac;
            }
            outl_f = accl + seed;
            outr_f = accr + seed;
            m.rev_phase += m.play_rate * (1.0f32 / (APU_SAMPLE_RATE as f32));
            m.rev_pos += 1;
        }
        // The FIFO latch is the driver's s8 byte doubled. The driver's buffer
        // wraps past s8 (P10: three full-scale voices sum to 150 and come out
        // -106), which no game relies on: clamp instead. Still fractional here.
        let li = mp2k_fclamp(outl_f * 2.0f32, -256.0f32, 254.0f32);
        let ri = mp2k_fclamp(outr_f * 2.0f32, -256.0f32, 254.0f32);
        m.dbg_out_energy += (outl_f.abs() + outr_f.abs()) as f64;
        m.dbg_out_count += 1;
        // The first pcmBuffer half (DMA1 -> FIFO A) carries the RIGHT-volume
        // mix and the second the left (P5: a hard-left pan lands in the second
        // half only; the game's SOUNDCNT_H routes A right, B left). A mono
        // driver's other FIFO gets no data on hardware: silence, though the
        // game may still route it to a speaker.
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
    pub fn dbg_pass_note(&self, m: &mut Mp2kHle, level: isize, kind: &str, step: isize) {
        if std::env::var("DINGBAT_PASSDUMP").unwrap_or_default().len() == 0 {
            return;
        }
        let pass = DBG_PASS_PLACED.with(|v| v.borrow().len()) as isize;
        let cap_n = MP2K_WAV_CAPTURE.with(|c| c.borrow().len()) as isize;
        DBG_PASS_PLACED.with(|v| v.borrow_mut().push(cap_n / 2 + level));
        DBG_PASS_REAL.with(|v| v.borrow_mut().push([-1, -1]));
        DBG_WATCH.with(|w| {
            let mut w = w.borrow_mut();
            let mut k = 0usize;
            while k < w.len() {
                if w[k].1 < pass - 16 {
                    w.swap_remove(k); // Nim `del`
                } else {
                    k += 1;
                }
            }
            w.push((DBG_PASS_STORE.get(), pass, 0));
        });
        let fifo = self.fifo_dma();
        let sb = self.ring_slot_bytes(m);
        if let Some(c) = fifo
            && sb > 0
            && m.pend_period > 0
        {
            let cnt = m.pend_cnt;
            let slot = ((if cnt <= 1 { 0 } else { m.pend_period - (cnt - 1) }) + m.slot_off) % m.pend_period;
            let a = self.dma.dmasad[c] + (slot * sb) as u32;
            DBG_WATCH.with(|w| w.borrow_mut().push((a, pass, 1)));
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
            DBG_PASS_STORE.get(),
            m.pend_cnt
        );
        DBG_PASS_INFO.with(|v| v.borrow_mut().push(info));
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

    /// Where this pass's frame lands against where the hardware plays its slot.
    /// Every sound-DMA byte reaching the FIFO carries its source address
    /// (DMAChannels.tags), so when a pass's slot first sounds is observed: the
    /// byte its first ring store wrote leaving the FIFO, plus the cubic FIFO
    /// reconstruction's two-period delay, less half an output sample for
    /// stamping at the next one. Against 22 titles from 5.7 to 21 kHz the real
    /// stream sits within 0.3 samples of that. A later pass's slot sounds a
    /// whole number of frames after the last one heard (the DMA plays one a
    /// frame on its own clock): the ring-slot difference, with the frames
    /// elapsed choosing among its multiples of the period. No pass lateness
    /// enters the result.
    pub fn slot_timing(&mut self, m: &mut Mp2kHle, level: isize, nominal: f32) -> (bool, f32) {
        let sb = self.ring_slot_bytes(m);
        let period = m.pend_period;
        let rate = if sb > 0 { dma_rate(sb) } else { 0.0f32 };
        // `dc` is bound once the calls that take the whole `gba` are done.
        let dc = &mut self.apu.dma_channels;
        let cnt = m.pend_cnt;
        let slot = if period > 0 { ((if cnt <= 1 { 0 } else { period - (cnt - 1) }) + m.slot_off) % period } else { 0 };
        let now = m.apu_clock;
        let now_cyc = self.scheduler.cycles as i64;
        let f = mp2k_fmax(nominal, 1.0f32);
        let frames8 = ((8.0f32 * f) as i64) * (APU_SAMPLE_PERIOD as i64);
        // Take the newest slot heard. The output clock runs only while the HLE
        // substitutes, so a watch whose clock and scheduler spans disagree was
        // heard across a pause and is dropped, as is one that never played.
        let mut best: Option<usize> = None;
        for k in 0..4usize {
            if dc.watch_addr[k] == 0u32 {
                continue;
            }
            if dc.watch_clock[k] >= 0 {
                let span = ((dc.watch_cyc[k] - m.watch_pass_cyc[k]) as f32) / (APU_SAMPLE_PERIOD as f32);
                if (span - ((dc.watch_clock[k] - m.watch_pass[k]) as f32)).abs() > 2.0f32 {
                    dc.watch_addr[k] = 0;
                } else if best.is_none_or(|b| m.watch_pass_cyc[k] > m.watch_pass_cyc[b]) {
                    best = Some(k);
                }
            } else if now_cyc - m.watch_pass_cyc[k] > frames8 {
                dc.watch_addr[k] = 0;
            }
        }
        if let Some(b) = best
            && rate > 0.0
        {
            let per = (APU_SAMPLE_RATE as f32) / rate;
            let delay = (if dc.fifo_interp { 2.0f32 * per } else { 0.5f32 * per }) - 0.5f32;
            m.meas_valid = true;
            m.meas_play = (dc.watch_clock[b] as f32) + delay;
            m.meas_pass = m.watch_pass[b];
            m.meas_slot = m.watch_slot[b];
            m.meas_cyc = m.watch_pass_cyc[b];
            for k in 0..4usize {
                if dc.watch_addr[k] != 0u32 && m.watch_pass_cyc[k] <= m.meas_cyc {
                    dc.watch_addr[k] = 0;
                }
            }
        }
        if m.pass_store != 0u32 && period > 0 {
            // a free watch slot, else the oldest
            let wu = (0..4usize).find(|&k| dc.watch_addr[k] == 0u32).unwrap_or_else(|| {
                let mut w = 0;
                for k in 1..4usize {
                    if m.watch_pass_cyc[k] < m.watch_pass_cyc[w] {
                        w = k;
                    }
                }
                w
            });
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

    /// The pending pass's whole frame into the output FIFO, the double buffer
    /// the driver keeps. The frame is exactly the pass's spv source-rate samples
    /// (remainder carried), so every cursor advances exactly as the driver's
    /// did however early or late the V-blank handler ran the mixer: that jitter
    /// (±20 samples on Emerald, more elsewhere) lands in the FIFO level, as in
    /// the hardware's DMA latency, not in the voices' phase.
    pub fn render_frame(&mut self, m: &mut Mp2kHle) {
        let mut level = m.fifo_w - m.fifo_r;
        if level < 0 {
            level = 0;
        }
        let cap = m.fifo.len() as isize / 2;
        if !m.fifo_primed {
            // First frame after engaging or a load: start at the target level
            // with silence, so the frame lands where the hardware plays it.
            m.fifo_primed = true;
            m.fifo_settle = MP2K_FIFO_SETTLE;
            m.fifo_settle_ref = m.fifo_target;
            let mut pre = m.fifo_target;
            if pre > cap / 2 {
                pre = cap / 2;
            }
            for _ in 0..pre {
                let wi = ((m.fifo_w % cap) * 2) as usize;
                m.fifo[wi] = 0.0;
                m.fifo[wi + 1] = 0.0;
                m.fifo_w += 1;
            }
            level = m.fifo_w - m.fifo_r;
        }
        let nominal = (m.rev_spv as f32) * (APU_SAMPLE_RATE as f32) / mp2k_fmax(m.play_rate, 1.0f32);
        if m.replace_pass {
            // The pass rewrote the previous pass's slot (mixer_pass): its frame
            // replaces what of that one is unplayed, and the level control,
            // which already placed it, stays out.
            m.fifo_w =m.last_frame_w.max(m.fifo_r);
            level = m.fifo_w - m.fifo_r;
            #[cfg(feature = "mp2kwav")]
            self.dbg_pass_note(m, level, "R", 0);
            self.render_frame_samples(m, level);
            return;
        }
        if level > m.fifo_target + (nominal as isize) * 2 {
            // Nobody is draining (substitution stepped aside, or the game's
            // audio passes through): drop the stale audio so the next frame
            // heard is current.
            m.fifo_r = m.fifo_w - m.fifo_target;
            level = m.fifo_target;
        }
        let (known, place_err) = if m.predict { self.slot_timing(m, level, nominal) } else { (false, 0.0f32) };
        if known {
            // Move the frame to the slot's known play time. More than 8 samples
            // off is a discontinuity the hardware made too (a DMA restart, a
            // song start, a V-blank without a pass): step at once. Half a frame
            // or more steps only when the previous pass saw it too, so a pass
            // whose frame count came out wrong cannot move the stream by a
            // frame. Smaller errors are averaged (1/8 a pass: a stamp carries
            // half a sample of noise) and trimmed a sample past 0.6; trimming
            // every reading dithers (tools/mp2kprobe/README.md "Known
            // limitations").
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
                for _ in 0..-go {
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
                let cap_n = MP2K_WAV_CAPTURE.with(|c| c.borrow().len()) as isize;
                DBG_HOOK_CAP_IDX.with(|v| v.borrow_mut().push(cap_n / 2 + level));
                self.dbg_pass_note(m, level, "S", go);
            }
            self.render_frame_samples(m, level);
            return;
        }
        // Level control. The frame length is never trimmed: it advances every
        // cursor by exactly the driver's spv, and shortening frames when the
        // level runs high would walk the cursors behind the engine a sample per
        // late hook. A slow average of the level error (1/32 EMA; the V-blank
        // jitter is ±20 samples) drops or duplicates one OUTPUT sample a frame
        // when the offset persists: past MP2K_FIFO_BAND, then until within half
        // a sample (hysteresis, fifo_trimming). A wide band parks a title
        // wherever it settled, so for MP2K_FIFO_SETTLE frames after priming or
        // a target move of two samples or more the trim converges from any
        // error.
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
        // A target that moved by more than a frame's jitter (measured latency
        // replacing the estimate, or a vintage re-timing its DMA) is taken in
        // one step. A level that jumped under a steady target is a missing pass
        // (a V-blank with no SoundMain: the hardware replays whole stale slots)
        // or a burst of passes, so it is corrected in whole frames once half a
        // frame or more: this pass's own lateness within its V-blank stays, as
        // on hardware, and the next on-time pass lands on target (filling to
        // the target left Santa Claus Saves the Earth late for seconds after a
        // skipped V-blank). A smaller jump is taken exactly.
        #[cfg(feature = "mp2kwav")]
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
            for _ in 0..-step_err {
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
            let cap_n = MP2K_WAV_CAPTURE.with(|c| c.borrow().len()) as isize;
            DBG_HOOK_CAP_IDX.with(|v| v.borrow_mut().push(cap_n / 2 + level));
            self.dbg_pass_note(m, level, "N", level_in - level);
        }
        self.render_frame_samples(m, level);
    }

    /// One (FIFO A, FIFO B) sample at 32768 Hz, replacing the DirectSound FIFO
    /// contribution while engaged. An empty FIFO (a late V-blank handler, or a
    /// pass that never came: the driver's DMA replays its stale slot then)
    /// holds the last sample. The latch is truncated toward zero as the
    /// driver's byte store does; the quality tier keeps the remainder in
    /// fine_a/fine_b for apu.rs to add past the DAC stage.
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
        if m.fifo_w > m.fifo_r && !m.fifo.is_empty() {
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
        MP2K_WAV_CAPTURE.with(|c| {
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
