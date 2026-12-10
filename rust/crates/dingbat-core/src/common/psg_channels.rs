//! Port of `src/dingbat/common/psg_channels.nim`: the PSG's four channels,
//! which the Nim `include`s into both cores after each defines its hooks.
//!
//! PORT: the hooks are the `PsgHost` trait (one method per Nim template, same
//! names); `when PSG_AGB` is `if H::PSG_AGB`. A proc that took a channel AND
//! the host takes the host first and reaches the channel through it each
//! time: `which: PsgChSel` where one proc serves several channels, nothing
//! where it serves one. `h.apu` is `h.psg_apu()` (`PsgApu`).

use crate::common::psg::*;
use crate::common::scheduler::CycleCount;

/// Which channel a proc that serves several works on (Nim passed the object).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PsgChSel {
    Ch1,
    Ch2,
    Ch3,
    Ch4,
}
pub use PsgChSel::*;

/// The core's APU object as psg_channels.nim reads it (`h.apu`).
pub trait PsgApu {
    fn psg_ch1(&mut self) -> &mut PsgSweepSquare;
    fn psg_ch2(&mut self) -> &mut PsgSquare;
    fn psg_ch3(&mut self) -> &mut PsgWave;
    fn psg_ch4(&mut self) -> &mut PsgNoise;
    /// `apu.frame_sequencer_stage`
    fn psg_frame_sequencer_stage(&mut self) -> &mut isize;
    /// `apu.first_half_of_length_period`
    fn psg_first_half_of_length_period(&mut self) -> &mut bool;
    /// GB only: `apu.env_late_pending`.
    fn psg_env_late_pending(&mut self) -> &mut bool {
        unreachable!()
    }

    #[inline(always)]
    fn psg_square(&mut self, which: PsgChSel) -> &mut PsgSquare {
        match which {
            Ch1 => &mut self.psg_ch1().base,
            Ch2 => self.psg_ch2(),
            _ => unreachable!(),
        }
    }
    #[inline(always)]
    fn psg_env(&mut self, which: PsgChSel) -> &mut PsgEnvChannel {
        match which {
            Ch1 => &mut self.psg_ch1().base.base,
            Ch2 => &mut self.psg_ch2().base,
            Ch4 => &mut self.psg_ch4().base,
            Ch3 => unreachable!(),
        }
    }
    #[inline(always)]
    fn psg_chan(&mut self, which: PsgChSel) -> &mut PsgChannel {
        match which {
            Ch1 => &mut self.psg_ch1().base.base.base,
            Ch2 => &mut self.psg_ch2().base.base,
            Ch3 => &mut self.psg_ch3().base,
            Ch4 => &mut self.psg_ch4().base.base,
        }
    }
}

/// The hooks a core defines before including psg_channels.nim.
pub trait PsgHost {
    const PSG_AGB: bool;
    type Apu: PsgApu;
    fn psg_apu(&mut self) -> &mut Self::Apu;

    fn psg_now(&mut self) -> CycleCount;
    fn psg_shl(&mut self) -> u8;
    fn psg_length_half(&mut self) -> bool;
    fn psg_cgb(&mut self) -> bool;
    fn psg_q_length_any(&mut self) -> bool;
    fn psg_q_length_defer(&mut self) -> bool;
    fn psg_q_reload_halftick(&mut self) -> bool;
    fn psg_tick(&mut self) -> CycleCount;
    fn psg_edge(&mut self) -> CycleCount;
    fn psg_trigger_deadline(&mut self, period: CycleCount, extra_ticks: isize) -> CycleCount;
    fn psg_noise_phase(&mut self) -> CycleCount;
    fn psg_fs_next_edge_in(&mut self) -> isize;
    fn psg_fs_next_stage(&mut self) -> isize;

    // GB only (used under `when not PSG_AGB`).
    fn psg_env_late(&mut self) -> bool {
        unreachable!()
    }
    fn psg_cpu_bus_addr(&mut self) -> isize {
        unreachable!()
    }
    fn psg_trigger_pickup(&mut self) -> CycleCount {
        unreachable!()
    }
    fn psg_edge_at(&mut self, t: CycleCount) -> CycleCount {
        unreachable!()
    }
    fn gb_apu_edge_before(&mut self) -> CycleCount {
        unreachable!()
    }

    // GBA only (used under `when PSG_AGB`).
    fn ch1_s0_kill_at(&mut self, t: CycleCount, slow: bool, anchor: u8, after: u8) -> CycleCount {
        unreachable!()
    }

    // Shortcuts: `h.apu.channelN`.
    #[inline(always)]
    fn psg_ch1(&mut self) -> &mut PsgSweepSquare {
        self.psg_apu().psg_ch1()
    }
    #[inline(always)]
    fn psg_ch2(&mut self) -> &mut PsgSquare {
        self.psg_apu().psg_ch2()
    }
    #[inline(always)]
    fn psg_ch3(&mut self) -> &mut PsgWave {
        self.psg_apu().psg_ch3()
    }
    #[inline(always)]
    fn psg_ch4(&mut self) -> &mut PsgNoise {
        self.psg_apu().psg_ch4()
    }
    #[inline(always)]
    fn psg_square(&mut self, which: PsgChSel) -> &mut PsgSquare {
        self.psg_apu().psg_square(which)
    }
    #[inline(always)]
    fn psg_env(&mut self, which: PsgChSel) -> &mut PsgEnvChannel {
        self.psg_apu().psg_env(which)
    }
    #[inline(always)]
    fn psg_chan(&mut self, which: PsgChSel) -> &mut PsgChannel {
        self.psg_apu().psg_chan(which)
    }
}

// ---- Timing ----

impl PsgChannel {
    // PORT: template over the channel; reads only `arm_delay`.
    #[inline(always)]
    pub fn psg_steps_due<H: PsgHost>(
        &self,
        d: CycleCount,
        period: CycleCount,
        ticks: u32,
        observer_period: u32,
    ) -> CycleCount {
        if H::PSG_AGB {
            let m = d / period;
            let mut s = m + 1;
            if (d % period) == 0 {
                let arm = if m == 0 { self.arm_delay } else { period as u32 };
                if arm > observer_period {
                    s -= 1;
                }
            }
            s
        } else {
            let mut s = d / period + 1;
            if ticks > observer_period && (d % period) == 0 {
                s -= 1;
            }
            s
        }
    }
}

#[inline(always)]
pub fn psg_period<H: PsgHost>(h: &mut H, ticks: u32) -> CycleCount {
    (ticks as CycleCount) << h.psg_shl()
}

// ---- NRx4: the length enable edge and a trigger's reload ----

#[inline]
pub fn psg_nrx4_length<H: PsgHost>(h: &mut H, which: PsgChSel, val: u8, defer_off: bool) {
    let len_enable = (val & 0x40) != 0;
    if h.psg_length_half()
        && !h.psg_chan(which).length_enable
        && (len_enable || h.psg_q_length_any())
        && (h.psg_chan(which).length_counter > 0 || (defer_off && h.psg_chan(which).enabled))
    {
        let ch = h.psg_chan(which);
        if ch.length_counter == 0 {
            ch.enabled = false;
        } else {
            ch.length_counter -= 1;
            if ch.length_counter == 0 && !defer_off {
                ch.enabled = false;
            }
        }
    }
    h.psg_chan(which).length_enable = len_enable;
}

#[inline]
pub fn psg_trigger_length<H: PsgHost>(h: &mut H, which: PsgChSel, max_len: isize) {
    if h.psg_chan(which).dac_enabled {
        h.psg_chan(which).enabled = true;
    }
    if h.psg_chan(which).length_counter == 0 {
        h.psg_chan(which).length_counter = max_len;
        if h.psg_chan(which).length_enable && h.psg_length_half() {
            h.psg_chan(which).length_counter -= 1;
        }
    }
}

// ---- Envelope ----

impl PsgEnvChannel {
    // PORT: host-free in Nim but for its `when PSG_AGB`: generic over H for that.
    pub fn write_nrx2<H: PsgHost>(&mut self, value: u8) {
        let new_add_mode = (value & 0x08) != 0;
        let new_period = value & 0x07;
        if self.enabled {
            let still_updating = if H::PSG_AGB { false } else { self.vol_env_is_updating };
            let mut d: isize = 0;
            if new_add_mode {
                d = if self.period == 0 && still_updating {
                    1
                } else if !self.envelope_add_mode {
                    2
                } else {
                    0
                };
            } else if new_period != 0 && self.period == 0 {
                d = if self.envelope_add_mode { 1 } else { -1 };
            }
            self.current_volume = ((self.current_volume as isize + d) & 0x0F) as u8;
            if new_add_mode != self.envelope_add_mode {
                self.current_volume = 0x10u8 - self.current_volume;
            }
            self.current_volume = self.current_volume & 0x0F;
        }
        if self.enabled && self.period == 0 && new_period != 0 {
            self.env_extra_tick = 1;
        } else if new_period == 0 {
            self.env_extra_tick = 0;
        }
        self.starting_volume = value >> 4;
        self.envelope_add_mode = new_add_mode;
        self.period = new_period;
        self.dac_enabled = (value & 0xF8) != 0;
        if !self.dac_enabled {
            self.enabled = false;
        }
    }
}

pub fn psg_env_trigger_extra<H: PsgHost>(h: &mut H) -> isize {
    let stage = h.psg_fs_next_stage();
    if stage == 7 {
        return 1;
    }
    if !H::PSG_AGB {
        if ENV_TRIGGER_LEAD_T != 0 && stage == 6 && h.psg_fs_next_edge_in() <= ENV_TRIGGER_LEAD_T {
            return 1;
        }
    }
    0
}

// GB only.
pub fn psg_sweep_trigger_extra<H: PsgHost>(h: &mut H) -> u8 {
    let lead_t = if h.psg_cgb() { SWEEP_TRIGGER_LEAD_T_CGB } else { SWEEP_TRIGGER_LEAD_T_DMG };
    if lead_t == 0 {
        return 0;
    }
    let d = h.psg_fs_next_edge_in();
    let stage = h.psg_fs_next_stage();
    if (stage == 2 || stage == 6) && d <= lead_t { 1 } else { 0 }
}

impl PsgEnvChannel {
    // GB only: the envelope timer counts whatever the period.
    pub fn gb_env_expire(&mut self, extra: isize) {
        self.volume_envelope_timer = (if self.period != 0 { self.period } else { 8u8 }) + extra as u8;
        if self.period != 0 {
            if (self.current_volume < 0xF && self.envelope_add_mode)
                || (self.current_volume > 0 && !self.envelope_add_mode)
            {
                if self.envelope_add_mode {
                    self.current_volume += 1;
                } else {
                    self.current_volume -= 1;
                }
            } else {
                self.vol_env_is_updating = false;
            }
        }
    }

    // PORT: the GB proc. The GBA's template of the same name is `volume_step`,
    // called by name at its one use (psg_seq_step).
    pub fn psg_volume_step(&mut self) {
        if self.volume_envelope_timer > 0 {
            self.volume_envelope_timer -= 1;
        }
        if self.volume_envelope_timer == 0 {
            self.gb_env_expire(0);
        }
    }
}

pub fn psg_trigger_envelope<H: PsgHost>(h: &mut H, which: PsgChSel) {
    if H::PSG_AGB {
        let e = psg_env_trigger_extra(h);
        h.psg_env(which).init_volume_envelope(e);
    } else {
        let extra = psg_env_trigger_extra(h);
        let ch = h.psg_env(which);
        ch.volume_envelope_timer = (if ch.period != 0 { ch.period } else { 8u8 }) + extra as u8;
        ch.current_volume = ch.starting_volume;
        ch.vol_env_is_updating = true;
    }
}

pub fn psg_write_nrx2<H: PsgHost>(h: &mut H, which: PsgChSel, value: u8) {
    if H::PSG_AGB {
        h.psg_env(which).write_nrx2::<H>(value);
    } else {
        h.psg_env(which).write_nrx2::<H>(value);
        if h.psg_env(which).env_extra_tick != 0 {
            let d = h.psg_fs_next_edge_in();
            let half = (2isize << (12 + h.psg_shl() as isize)) / 2;
            h.psg_env(which).env_extra_tick = if d > half { 1u8 } else { 2u8 };
        }
    }
}

// ---- Square channels (1 and 2) ----

impl PsgSquare {
    #[inline]
    pub fn sq_timer(&self) -> u32 {
        (0x800u32 - self.frequency as u32) * 4
    }
}

#[inline(always)]
pub fn sq_period<H: PsgHost>(h: &mut H, which: PsgChSel) -> CycleCount {
    let t = h.psg_square(which).sq_timer();
    psg_period(h, t)
}

pub fn sq_catchup_slow<H: PsgHost>(h: &mut H, which: PsgChSel, observer_period: u32) {
    let now = h.psg_now();
    let ticks = h.psg_square(which).sq_timer();
    let period = psg_period(h, ticks);
    let d = now - h.psg_square(which).next_step;
    let steps = h.psg_square(which).psg_steps_due::<H>(d, period, ticks, observer_period);
    if steps == 0 {
        return;
    }
    // PORT: dropped when defined(psgverify)
    let ch = h.psg_square(which);
    ch.wave_duty_position = (ch.wave_duty_position + (steps & 7) as isize) & 7;
    ch.sample_bit = PSG_DUTY[ch.duty as usize][ch.wave_duty_position as usize];
    ch.next_step += steps * period;
    ch.last_step_at = ch.next_step - period;
    if H::PSG_AGB {
        ch.arm_delay = period as u32;
    }
}

#[inline]
pub fn sq_catchup_at<H: PsgHost>(h: &mut H, which: PsgChSel, observer_period: u32) {
    if !h.psg_square(which).enabled {
        h.psg_square(which).next_step = PSG_NO_STEP;
        return;
    }
    let ns = h.psg_square(which).next_step;
    if ns > h.psg_now() {
        return;
    }
    sq_catchup_slow(h, which, observer_period);
}

#[inline]
pub fn sq_reload_step<H: PsgHost>(h: &mut H, which: PsgChSel) -> CycleCount {
    let now = h.psg_now();
    if !h.psg_square(which).enabled || h.psg_square(which).last_step_at == PSG_NO_STEP {
        return PSG_NO_STEP;
    }
    if h.psg_square(which).last_step_at == now {
        return now;
    }
    if h.psg_q_reload_halftick()
        && now > h.psg_square(which).last_step_at
        && now - h.psg_square(which).last_step_at == h.psg_tick() / 2
    {
        return h.psg_square(which).last_step_at;
    }
    PSG_NO_STEP
}

#[inline]
pub fn sq_reload_is_now<H: PsgHost>(h: &mut H, which: PsgChSel) -> bool {
    h.psg_square(which).enabled && {
        let l = h.psg_square(which).last_step_at;
        l == h.psg_now()
    }
}

#[inline(always)]
pub fn sq_reload<H: PsgHost>(h: &mut H, which: PsgChSel, at: CycleCount) {
    let p = sq_period(h, which);
    h.psg_square(which).next_step = at + p;
    if H::PSG_AGB {
        let p = sq_period(h, which);
        h.psg_square(which).arm_delay = p as u32;
    }
}

pub fn sq_write_freq_lo<H: PsgHost>(h: &mut H, which: PsgChSel, val: u8) {
    let reload_at = sq_reload_step(h, which);
    let ch = h.psg_square(which);
    ch.frequency = (ch.frequency & 0x0700u16) | val as u16;
    if reload_at != PSG_NO_STEP {
        sq_reload(h, which, reload_at);
    }
}

pub fn sq_write_freq_hi<H: PsgHost>(h: &mut H, which: PsgChSel, val: u8) {
    let reload_at = sq_reload_step(h, which);
    let ch = h.psg_square(which);
    ch.frequency = (ch.frequency & 0x00FFu16) | ((val as u16 & 0x07u16) << 8);
    if reload_at != PSG_NO_STEP {
        sq_reload(h, which, reload_at);
    }
    psg_nrx4_length(h, which, val, false);
}

knob!(SQ_RETRIGGER_STARTUP: isize = 1);

pub fn sq_starting<H: PsgHost>(h: &mut H, which: PsgChSel) -> bool {
    if H::PSG_AGB || SQ_RETRIGGER_STARTUP == 0 {
        false
    } else {
        let e = h.psg_trigger_pickup();
        let ch = h.psg_square(which);
        ch.enabled && e != PSG_NO_STEP && ch.start_at != PSG_NO_STEP && e <= ch.start_at
    }
}

pub fn sq_trigger<H: PsgHost>(h: &mut H, which: PsgChSel, starting: bool) {
    let was_enabled = h.psg_square(which).enabled;
    // PORT: `pickup` is declared inside `when not PSG_AGB`; hoisted so the
    // later GB-only use type-checks in both instantiations.
    let mut pickup: CycleCount = PSG_NO_STEP;
    if !H::PSG_AGB {
        pickup = h.psg_trigger_pickup();
        if was_enabled
            && pickup != PSG_NO_STEP
            && h.psg_square(which).next_step == pickup
            && pickup > h.psg_now()
            && h.psg_shl() != 0
        {
            let ch = h.psg_square(which);
            ch.wave_duty_position = (ch.wave_duty_position + 1) & 7;
            ch.sample_bit = PSG_DUTY[ch.duty as usize][ch.wave_duty_position as usize];
        }
    }
    psg_trigger_length(h, which, 0x40);
    if !was_enabled {
        h.psg_square(which).sample_bit = 0;
    }
    let extra: isize = if was_enabled && !starting { 1 } else { 2 };
    let p = sq_period(h, which);
    let nd = h.psg_trigger_deadline(p, extra);
    h.psg_square(which).next_step = nd;
    if !H::PSG_AGB {
        let sa = if pickup == PSG_NO_STEP { PSG_NO_STEP } else { pickup + extra as CycleCount * h.psg_tick() };
        h.psg_square(which).start_at = sa;
    }
    if H::PSG_AGB {
        let now = h.psg_now();
        let ch = h.psg_square(which);
        ch.arm_delay = (ch.next_step - now) as u32;
    }
    psg_trigger_envelope(h, which);
}

impl PsgSquare {
    pub fn sq_write_duty(&mut self, val: u8) {
        self.duty = (val & 0xC0) >> 6;
        self.length_load = val & 0x3F;
        self.length_counter = 0x40 - self.length_load as isize;
    }
}

// ---- Channel 1's sweep unit ----

// GB only.
pub const SWEEP_LOAD_ARRIVAL: u8 = 1u8;
pub const SWEEP_LOAD_LATCH: u8 = 2u8;
pub const SWEEP_LOAD_REASSERT: u8 = 3u8;
pub const SWEEP_LOAD_REASSERT_ONLY: u8 = 4u8;
pub const SWEEP_LOAD_LATCH_STEP0: u8 = 5u8;

#[inline(always)]
pub fn sweep_tick_len<H: PsgHost>(h: &mut H) -> CycleCount {
    h.psg_tick()
}

impl PsgSweepSquare {
    #[inline]
    pub fn ch1_sweep_sum(&self) -> isize {
        self.frequency_shadow as isize
            + (if self.negate { -(self.sweep_operand as isize) } else { self.sweep_operand as isize })
    }
}

pub fn ch1_sweep_start<H: PsgHost>(h: &mut H, t0: CycleCount) {
    let ch = h.psg_ch1();
    ch.sweep_calc_n = ch.shift;
    ch.sweep_load_value = ch.frequency_shadow;
    let shift = h.psg_ch1().shift;
    let v = t0 + shift as CycleCount * sweep_tick_len(h) + sweep_tick_len(h) / 2;
    h.psg_ch1().sweep_check_at = v;
}

pub fn ch1_sweep_latch<H: PsgHost>(h: &mut H, t0: CycleCount) {
    let ch = h.psg_ch1();
    ch.frequency_shadow = ch.frequency;
    ch1_sweep_start(h, t0);
}

#[inline(always)]
pub fn ch1_sweep_t0<H: PsgHost>(h: &mut H) -> CycleCount {
    let check_at = h.psg_ch1().sweep_check_at;
    let a = check_at - sweep_tick_len(h) / 2;
    let calc_n = h.psg_ch1().sweep_calc_n;
    a - calc_n as CycleCount * sweep_tick_len(h)
}

pub fn ch1_sweep_arrive<H: PsgHost>(h: &mut H, at: CycleCount) {
    let tick = sweep_tick_len(h);
    let ch = h.psg_ch1();
    if ch.sweep_check_at != PSG_NO_STEP && ch.sweep_arrived_at != PSG_NO_STEP && at == ch.sweep_arrived_at + 2 * tick {
        ch.sweep_load_at = at + tick + 1;
        ch.sweep_load_kind = SWEEP_LOAD_ARRIVAL;
        ch.sweep_arrived_at = PSG_NO_STEP;
        return;
    }
    ch.sweep_arrived_at = at;
    ch.frequency_shadow = ch.frequency;
    ch.sweep_operand = 0;
    ch.sweep_operand_valid = false;
    ch.sweep_frozen = 0;
    ch.sweep_stop_at = PSG_NO_STEP;
    if ch.shift == 0 {
        ch.sweep_check_at = PSG_NO_STEP;
    } else if ch.sweep_check_at != PSG_NO_STEP {
        ch1_sweep_start(h, at);
    } else {
        ch1_sweep_start(h, at + tick);
    }
}

impl PsgSweepSquare {
    #[inline(always)]
    pub fn ch1_sweep_trigger_pending(&self) -> bool {
        self.sweep_load_at != PSG_NO_STEP && self.sweep_load_kind == SWEEP_LOAD_ARRIVAL
    }

    pub fn ch1_sweep_complete(&mut self) {
        self.sweep_check_at = PSG_NO_STEP;
        self.sweep_operand = self.sweep_load_value >> self.sweep_calc_n;
        self.sweep_operand_valid = true;
        if self.ch1_sweep_trigger_pending() || (self.shift == 0 && self.sweep_calc_n == 0) {
            return;
        }
        if self.negate {
            self.negate_used = true;
        }
        if self.ch1_sweep_sum() > 0x7FF {
            self.enabled = false;
        }
    }
}

#[inline(never)]
pub fn ch1_sweep_run<H: PsgHost>(h: &mut H) {
    let now = h.psg_now();
    loop {
        let l = h.psg_ch1().sweep_load_at;
        let c = h.psg_ch1().sweep_check_at;
        let s = h.psg_ch1().sweep_stop_at;
        let m = core::cmp::min(l, core::cmp::min(c, s));
        if m > now {
            break;
        }
        if l == m {
            h.psg_ch1().sweep_load_at = PSG_NO_STEP;
            let kind = h.psg_ch1().sweep_load_kind;
            match kind {
                SWEEP_LOAD_ARRIVAL => {
                    ch1_sweep_arrive(h, l - 1);
                }
                SWEEP_LOAD_REASSERT | SWEEP_LOAD_REASSERT_ONLY => {
                    let ch = h.psg_ch1();
                    ch.frequency = ch.frequency_shadow;
                    if ch.sweep_arrival_after {
                        ch.sweep_arrival_after = false;
                        let v = l + sweep_tick_len(h) + 1;
                        let ch = h.psg_ch1();
                        ch.sweep_load_at = v;
                        ch.sweep_load_kind = SWEEP_LOAD_ARRIVAL;
                    } else if ch.sweep_load_kind == SWEEP_LOAD_REASSERT {
                        ch.sweep_load_at = l + 1;
                        ch.sweep_load_kind = SWEEP_LOAD_LATCH;
                    }
                }
                SWEEP_LOAD_LATCH_STEP0 => {
                    let ch = h.psg_ch1();
                    if ch.shift != 0 && !ch.sweep_operand_valid {
                        ch.frequency = 0;
                        ch.frequency_shadow = 0;
                    } else {
                        if ch.shift != 0 && ch.ch1_sweep_sum() <= 0x7FF {
                            ch.frequency = ch.ch1_sweep_sum() as u16;
                            ch.frequency_shadow = ch.frequency;
                            ch.sweep_operand = 0;
                            ch.sweep_operand_valid = false;
                        }
                        let e = h.psg_edge_at(l - 1);
                        ch1_sweep_latch(h, e);
                    }
                }
                _ => {
                    let e = h.psg_edge_at(l - 1);
                    ch1_sweep_latch(h, e);
                }
            }
        } else if c == m {
            h.psg_ch1().ch1_sweep_complete();
        } else {
            let ch = h.psg_ch1();
            ch.sweep_stop_at = PSG_NO_STEP;
            if ch.ch1_sweep_sum() > 0x7FF && !ch.ch1_sweep_trigger_pending() {
                ch.enabled = false;
            }
        }
    }
}

#[inline(always)]
pub fn ch1_sweep_due<H: PsgHost>(h: &mut H) {
    if H::PSG_AGB {
        // GBA: nothing in flight but a shift-0 kill (ch1_settle).
    } else {
        let la = h.psg_ch1().sweep_load_at;
        let ca = h.psg_ch1().sweep_check_at;
        let sa = h.psg_ch1().sweep_stop_at;
        if la <= h.psg_now() || ca <= h.psg_now() || sa <= h.psg_now() {
            ch1_sweep_run(h);
        }
    }
}

impl PsgSweepSquare {
    // GBA only.
    pub fn ch1_sweep_calc(&mut self) -> u16 {
        let shifted = self.frequency_shadow >> self.shift;
        let calculated =
            self.frequency_shadow as u32 + (if self.negate { -(shifted as isize) } else { shifted as isize }) as u32;
        if self.negate {
            self.negate_used = true;
        }
        if calculated > 0x07FF {
            self.enabled = false;
        }
        calculated as u16
    }
}

// GB only.
pub fn ch1_sweep_clock<H: PsgHost>(h: &mut H) {
    if h.psg_ch1().negate {
        h.psg_ch1().negate_used = true;
    }
    let edge = h.psg_edge();
    h.psg_ch1().sweep_frozen = 0;
    if h.psg_ch1().sweep_check_at != PSG_NO_STEP && ch1_sweep_t0(h) <= edge {
        h.psg_ch1().sweep_check_at = PSG_NO_STEP;
    }
    if h.psg_ch1().shift > 0 && !h.psg_ch1().sweep_operand_valid {
        let reload_now = sq_reload_is_now(h, Ch1);
        h.psg_ch1().frequency = 0;
        h.psg_ch1().frequency_shadow = 0;
        if reload_now {
            let now = h.psg_now();
            sq_reload(h, Ch1, now);
        }
        if edge > h.psg_now() && !h.psg_ch1().ch1_sweep_trigger_pending() {
            let ch = h.psg_ch1();
            ch.sweep_load_at = edge;
            ch.sweep_load_kind = SWEEP_LOAD_REASSERT_ONLY;
        }
        return;
    }
    let sum = h.psg_ch1().ch1_sweep_sum();
    let mut latch_at = edge + 1;
    let wrote_back = sum <= 0x07FF && h.psg_ch1().shift > 0;
    if wrote_back {
        let reload_now = sq_reload_is_now(h, Ch1);
        h.psg_ch1().frequency_shadow = sum as u16;
        h.psg_ch1().frequency = sum as u16;
        if reload_now {
            let now = h.psg_now();
            sq_reload(h, Ch1, now);
        }
        h.psg_ch1().sweep_operand = 0;
        h.psg_ch1().sweep_operand_valid = false;
        if edge > h.psg_now() {
            latch_at = edge;
        }
    }
    if !h.psg_ch1().ch1_sweep_trigger_pending() {
        let ch = h.psg_ch1();
        ch.sweep_load_at = latch_at;
        ch.sweep_load_kind = if latch_at == edge {
            SWEEP_LOAD_REASSERT
        } else if wrote_back {
            SWEEP_LOAD_LATCH
        } else {
            SWEEP_LOAD_LATCH_STEP0
        };
    }
    let v = h.psg_now() + sweep_tick_len(h) + (sweep_tick_len(h) / 2) * h.psg_shl() as CycleCount;
    h.psg_ch1().sweep_stop_at = v;
}

pub fn sweep_step<H: PsgHost>(h: &mut H) {
    if h.psg_ch1().sweep_timer > 0 {
        h.psg_ch1().sweep_timer -= 1;
    }
    if h.psg_ch1().sweep_timer == 0 {
        let ch = h.psg_ch1();
        ch.sweep_timer = if ch.sweep_period > 0 { ch.sweep_period } else { 8u8 };
        if (ch.sweep_enabled || !H::PSG_AGB) && ch.sweep_period > 0 {
            if H::PSG_AGB {
                h.psg_ch1().s0_slow = false;
                let calc = h.psg_ch1().ch1_sweep_calc();
                if calc <= 0x07FF && h.psg_ch1().shift > 0 {
                    let reload_now = sq_reload_is_now(h, Ch1);
                    h.psg_ch1().frequency_shadow = calc;
                    h.psg_ch1().frequency = calc;
                    if reload_now {
                        let now = h.psg_now();
                        sq_reload(h, Ch1, now);
                    }
                    let _ = h.psg_ch1().ch1_sweep_calc();
                }
            } else {
                ch1_sweep_clock(h);
            }
        }
    }
}

pub fn ch1_trigger_sweep<H: PsgHost>(h: &mut H) {
    if H::PSG_AGB {
        let ch = h.psg_ch1();
        let stale = ch.frequency_shadow;
        let slow = ch.s0_slow;
        ch.frequency_shadow = ch.frequency;
        ch.sweep_timer = if ch.sweep_period > 0 { ch.sweep_period } else { 8 };
        ch.sweep_enabled = ch.sweep_period > 0 || ch.shift > 0;
        ch.negate_used = false;
        ch.kill_at = PSG_NO_STEP;
        if ch.shift > 0 {
            let offset = (ch.frequency_shadow >> ch.shift) as isize;
            let stale_offset = (stale >> ch.shift) as isize;
            if ch.negate {
                ch.negate_used = true;
            }
            let fresh = ch.frequency_shadow as isize + (if ch.negate { -offset } else { offset });
            let old = stale as isize + (if ch.negate { -stale_offset } else { stale_offset });
            if fresh > 0x7FF || old > 0x7FF {
                ch.enabled = false;
            }
            ch.sweep_armed = true;
            ch.s0_slow = false;
            let anchor = ch.s0_anchor;
            let u = ((h.psg_now() - anchor as CycleCount) as u32) & 15;
            h.psg_ch1().s0_after_shift = if u >= 2 && u <= 5 { 2 } else { 1 };
        } else if ch.sweep_armed {
            let anchor = ch.s0_anchor;
            let after = ch.s0_after_shift;
            let now = h.psg_now();
            let at = h.ch1_s0_kill_at(now, slow, anchor, after);
            if at != PSG_NO_STEP {
                let ch = h.psg_ch1();
                let offset = ch.frequency_shadow as isize;
                if ch.negate {
                    ch.negate_used = true;
                }
                let calc = ch.frequency_shadow as isize + (if ch.negate { -offset } else { offset });
                if calc > 0x7FF && ch.enabled {
                    ch.kill_at = at;
                }
                ch.sweep_armed = false;
                ch.s0_slow = false;
            }
        }
    } else {
        let riding = h.psg_ch1().ch1_sweep_trigger_pending()
            || (h.psg_ch1().sweep_check_at != PSG_NO_STEP && {
                let t0 = ch1_sweep_t0(h);
                t0 >= h.psg_now()
            });
        if !riding {
            let p = h.psg_ch1().sweep_period;
            let base = if p > 0 { p } else { 8u8 };
            let v = base + psg_sweep_trigger_extra(h);
            h.psg_ch1().sweep_timer = v;
        }
        let ch = h.psg_ch1();
        ch.sweep_enabled = ch.sweep_period > 0 || ch.shift > 0;
        ch.negate_used = false;
        ch.sweep_stop_at = PSG_NO_STEP;
        if ch.sweep_load_at != PSG_NO_STEP
            && (ch.sweep_load_kind == SWEEP_LOAD_REASSERT || ch.sweep_load_kind == SWEEP_LOAD_REASSERT_ONLY)
        {
            ch.sweep_arrival_after = true;
        } else if !ch.ch1_sweep_trigger_pending() {
            let v = h.psg_edge() + h.psg_tick() + 1;
            let ch = h.psg_ch1();
            ch.sweep_load_at = v;
            ch.sweep_load_kind = SWEEP_LOAD_ARRIVAL;
        }
    }
}

// GB only.
pub fn ch1_sweep_freq_written<H: PsgHost>(h: &mut H) {
    let ch = h.psg_ch1();
    if ch.sweep_load_at != PSG_NO_STEP && ch.sweep_load_kind != SWEEP_LOAD_ARRIVAL {
        return;
    }
    if ch.sweep_check_at != PSG_NO_STEP || ch.sweep_stop_at != PSG_NO_STEP {
        ch.frequency_shadow = ch.frequency;
    }
}

#[inline]
pub fn ch1_catchup_at<H: PsgHost>(h: &mut H, observer_period: u32) {
    ch1_sweep_due(h);
    sq_catchup_at(h, Ch1, observer_period);
}

#[inline(always)]
pub fn ch1_catchup<H: PsgHost>(h: &mut H) {
    ch1_catchup_at(h, PSG_OBS_CPU);
}

#[inline(always)]
pub fn ch2_catchup_at<H: PsgHost>(h: &mut H, observer_period: u32) {
    sq_catchup_at(h, Ch2, observer_period);
}

#[inline(always)]
pub fn ch2_catchup<H: PsgHost>(h: &mut H) {
    sq_catchup_at(h, Ch2, PSG_OBS_CPU);
}

pub fn ch1_write<H: PsgHost>(h: &mut H, nr: isize, val: u8) {
    match nr {
        NR10 => {
            // PORT: read unconditionally; Nim declares these under `when not PSG_AGB`.
            let old_pace = h.psg_ch1().sweep_period;
            let old_negate = h.psg_ch1().negate;
            let old_shift = h.psg_ch1().shift;
            let ch = h.psg_ch1();
            ch.sweep_period = (val & 0x70) >> 4;
            ch.negate = (val & 0x08) != 0;
            ch.shift = val & 0x07;
            if !ch.negate && ch.negate_used {
                ch.enabled = false;
            }
            if !H::PSG_AGB {
                let ch = h.psg_ch1();
                if ch.sweep_load_at != PSG_NO_STEP && ch.sweep_load_kind != SWEEP_LOAD_ARRIVAL {
                    ch.sweep_timer = if ch.sweep_period > 0 { ch.sweep_period } else { 8u8 };
                }
                if !h.psg_ch1().negate
                    && (old_negate || (!h.psg_cgb() && old_shift != 0))
                    && h.psg_ch1().ch1_sweep_sum() + 1 > 0x7FF
                {
                    h.psg_ch1().enabled = false;
                }
                if old_pace == 0 && h.psg_ch1().sweep_period != 0 && h.psg_ch1().sweep_timer == 8 {
                    let ch = h.psg_ch1();
                    ch.sweep_timer = ch.sweep_period;
                    ch1_sweep_clock(h);
                } else if old_shift != 0 && h.psg_ch1().shift == 0 && h.psg_ch1().sweep_check_at != PSG_NO_STEP {
                    let tick = sweep_tick_len(h);
                    let t0 = ch1_sweep_t0(h);
                    let e = h.psg_edge();
                    let d: isize = if e > t0 { ((e - t0) / tick) as isize } else { 0 };
                    let ch = h.psg_ch1();
                    if d < ch.sweep_calc_n as isize {
                        let done = core::cmp::max(1, d);
                        ch.sweep_frozen = (ch.sweep_calc_n as isize - done + 1) as u8;
                        ch.sweep_check_at = PSG_NO_STEP;
                    }
                } else if old_shift == 0 && h.psg_ch1().shift != 0 && h.psg_ch1().sweep_frozen != 0 {
                    let tick = sweep_tick_len(h);
                    let left = h.psg_ch1().sweep_frozen as CycleCount - 1;
                    let wait =
                        if h.psg_cgb() { left * tick + tick / 2 } else { core::cmp::max(left * tick, tick) - tick / 2 };
                    let v = h.gb_apu_edge_before() + wait;
                    let ch = h.psg_ch1();
                    ch.sweep_check_at = v;
                    ch.sweep_frozen = 0;
                }
            }
        }
        NR11 => h.psg_ch1().sq_write_duty(val),
        NR12 => psg_write_nrx2(h, Ch1, val),
        NR13 => {
            sq_write_freq_lo(h, Ch1, val);
            if !H::PSG_AGB {
                ch1_sweep_freq_written(h);
            }
        }
        NR14 => {
            let starting = (val & 0x80) != 0 && sq_starting(h, Ch1);
            sq_write_freq_hi(h, Ch1, val);
            if (val & 0x80) != 0 {
                sq_trigger(h, Ch1, starting);
                ch1_trigger_sweep(h);
            } else {
                if !H::PSG_AGB {
                    ch1_sweep_freq_written(h);
                }
            }
        }
        _ => {}
    }
}

pub fn ch2_write<H: PsgHost>(h: &mut H, nr: isize, val: u8) {
    match nr {
        NR21 => h.psg_ch2().sq_write_duty(val),
        NR22 => psg_write_nrx2(h, Ch2, val),
        NR23 => sq_write_freq_lo(h, Ch2, val),
        NR24 => {
            let starting = (val & 0x80) != 0 && sq_starting(h, Ch2);
            sq_write_freq_hi(h, Ch2, val);
            if (val & 0x80) != 0 {
                sq_trigger(h, Ch2, starting);
            }
        }
        _ => {}
    }
}

// ---- Channel 3 (wave) ----

impl PsgWave {
    #[inline]
    pub fn ch3_timer(&self) -> u32 {
        (0x800u32 - self.frequency as u32) * 2
    }

    #[inline(always)]
    pub fn ch3_bank_base<H: PsgHost>(&self) -> isize {
        if H::PSG_AGB { self.wave_play_bank as isize * PSG_WAVE_BANK } else { 0 }
    }
}

pub fn ch3_catchup_slow<H: PsgHost>(h: &mut H, observer_period: u32) {
    let now = h.psg_now();
    let ticks = h.psg_ch3().ch3_timer();
    let period = psg_period(h, ticks);
    let d = now - h.psg_ch3().next_step;
    let steps = h.psg_ch3().psg_steps_due::<H>(d, period, ticks, observer_period);
    if steps == 0 {
        return;
    }
    // PORT: dropped when defined(psgverify)
    let ch = h.psg_ch3();
    let total = ch.wave_ram_position as CycleCount + steps;
    ch.wave_ram_position = (total & 31) as u8;
    if H::PSG_AGB {
        if ch.wave_ram_dimension && ((total >> 5) & 1) != 0 {
            ch.wave_play_bank = ch.wave_play_bank ^ 1;
        }
    }
    ch.wave_fetched = true;
    ch.wave_ram_sample_buffer = ch.wave_ram[(ch.ch3_bank_base::<H>() + (ch.wave_ram_position / 2) as isize) as usize];
    ch.next_step += steps * period;
    if H::PSG_AGB {
        ch.arm_delay = period as u32;
    }
}

#[inline]
pub fn ch3_catchup_at<H: PsgHost>(h: &mut H, observer_period: u32) {
    if !H::PSG_AGB {
        if !h.psg_ch3().enabled {
            h.psg_ch3().next_step = PSG_NO_STEP;
            return;
        }
    }
    let ns = h.psg_ch3().next_step;
    if ns > h.psg_now() {
        return;
    }
    ch3_catchup_slow(h, observer_period);
}

#[inline(always)]
pub fn ch3_catchup<H: PsgHost>(h: &mut H) {
    ch3_catchup_at(h, PSG_OBS_CPU);
}

pub const GB_WAVE_ACCESS_WINDOW: isize = 2;

// GB only.
#[inline]
pub fn ch3_wave_open<H: PsgHost>(h: &mut H) -> bool {
    if !h.psg_ch3().enabled {
        return true;
    }
    if h.psg_cgb() {
        return true;
    }
    if !h.psg_ch3().wave_fetched {
        return false;
    }
    if h.psg_ch3().next_step == PSG_NO_STEP {
        return true;
    }
    let t = h.psg_ch3().ch3_timer();
    let period = psg_period(h, t);
    let window = (GB_WAVE_ACCESS_WINDOW as CycleCount) << h.psg_shl();
    let ns = h.psg_ch3().next_step;
    period - (ns - h.psg_now()) < window
}

#[inline]
pub fn ch3_wave_fetching<H: PsgHost>(h: &mut H) -> bool {
    if h.psg_ch3().next_step == PSG_NO_STEP {
        return false;
    }
    let window = (GB_WAVE_ACCESS_WINDOW as CycleCount) << h.psg_shl();
    let ns = h.psg_ch3().next_step;
    ns - h.psg_now() <= window
}

pub fn ch3_wave_read<H: PsgHost>(h: &mut H, i: isize) -> u8 {
    if H::PSG_AGB {
        let ch = h.psg_ch3();
        ch.wave_ram[(((ch.wave_ram_bank as isize) ^ 1) * PSG_WAVE_BANK + i) as usize]
    } else {
        if !ch3_wave_open(h) {
            0xFFu8
        } else if h.psg_ch3().enabled {
            let ch = h.psg_ch3();
            ch.wave_ram[(ch.ch3_bank_base::<H>() + (ch.wave_ram_position / 2) as isize) as usize]
        } else {
            let ch = h.psg_ch3();
            ch.wave_ram[(ch.ch3_bank_base::<H>() + i) as usize]
        }
    }
}

pub fn ch3_wave_write<H: PsgHost>(h: &mut H, i: isize, val: u8) {
    if H::PSG_AGB {
        let ch = h.psg_ch3();
        ch.wave_ram[(((ch.wave_ram_bank as isize) ^ 1) * PSG_WAVE_BANK + i) as usize] = val;
    } else {
        if !ch3_wave_open(h) {
        } else if h.psg_ch3().enabled {
            let ch = h.psg_ch3();
            let idx = (ch.ch3_bank_base::<H>() + (ch.wave_ram_position / 2) as isize) as usize;
            ch.wave_ram[idx] = val;
        } else {
            let ch = h.psg_ch3();
            let idx = (ch.ch3_bank_base::<H>() + i) as usize;
            ch.wave_ram[idx] = val;
        }
    }
}

pub fn ch3_write<H: PsgHost>(h: &mut H, nr: isize, val: u8) {
    match nr {
        NR30 => {
            let dac_on = (val & 0x80) != 0;
            if !H::PSG_AGB {
                if !dac_on && h.psg_ch3().enabled && h.psg_cgb() && ch3_wave_fetching(h) {
                    let ch = h.psg_ch3();
                    ch.wave_ram_position = (ch.wave_ram_position + 1) & 31;
                    let addr = h.psg_cpu_bus_addr();
                    let ch = h.psg_ch3();
                    ch.wave_ram_sample_buffer = ch.wave_ram[(addr & 0x0F) as usize];
                }
            }
            let ch = h.psg_ch3();
            ch.dac_enabled = dac_on;
            if !ch.dac_enabled {
                ch.enabled = false;
                if H::PSG_AGB {
                    ch.wave_ram_sample_buffer = 0;
                } else {
                    ch.next_step = PSG_NO_STEP;
                }
            }
            if H::PSG_AGB {
                ch.wave_ram_dimension = (val & 0x20) != 0;
                ch.wave_ram_bank = (val >> 6) & 1;
                ch.wave_play_bank = ch.wave_ram_bank;
            }
        }
        NR31 => {
            let ch = h.psg_ch3();
            ch.length_load = val;
            ch.length_counter = 0x100 - ch.length_load as isize;
        }
        NR32 => {
            let ch = h.psg_ch3();
            ch.volume_code = (val & 0x60) >> 5;
            ch.volume_code_shift = match ch.volume_code {
                0b00 => 4u8,
                0b01 => 0u8,
                0b10 => 1u8,
                _ => 2u8,
            };
            if H::PSG_AGB {
                ch.volume_force = (val & 0x80) != 0;
            }
        }
        NR33 => {
            let ch = h.psg_ch3();
            ch.frequency = (ch.frequency & 0x0700u16) | val as u16;
        }
        NR34 => {
            let ch = h.psg_ch3();
            ch.frequency = (ch.frequency & 0x00FFu16) | ((val as u16 & 0x07u16) << 8);
            let defer_off = h.psg_q_length_defer();
            psg_nrx4_length(h, Ch3, val, defer_off);
            if (val & 0x80) != 0 {
                let in_flight = h.psg_ch3().enabled && ch3_wave_fetching(h);
                if in_flight && !h.psg_cgb() {
                    let ch = h.psg_ch3();
                    let byte_idx = ((ch.wave_ram_position as isize + 1) % 32) / 2;
                    if byte_idx < 4 {
                        ch.wave_ram[0] = ch.wave_ram[byte_idx as usize];
                    } else {
                        let base = byte_idx & !3;
                        for i in 0..4isize {
                            ch.wave_ram[i as usize] = ch.wave_ram[(base + i) as usize];
                        }
                    }
                }
                if !H::PSG_AGB {
                    if in_flight && h.psg_cgb() {
                        let ch = h.psg_ch3();
                        ch.wave_ram_sample_buffer = ch.wave_ram[0];
                    }
                }
                psg_trigger_length(h, Ch3, 0x100);
                let now = h.psg_now();
                let t = h.psg_ch3().ch3_timer() + 6;
                let p = psg_period(h, t);
                h.psg_ch3().next_step = now + p;
                if H::PSG_AGB {
                    let now = h.psg_now();
                    let ch = h.psg_ch3();
                    ch.arm_delay = (ch.next_step - now) as u32;
                    ch.wave_play_bank = ch.wave_ram_bank;
                }
                let ch = h.psg_ch3();
                ch.wave_ram_position = 0;
                ch.wave_fetched = false;
            }
        }
        _ => {}
    }
}

// ---- Channel 4 (noise) ----

impl PsgNoise {
    #[inline]
    pub fn ch4_timer(&self) -> u32 {
        (if self.divisor_code == 0 { 8u32 } else { (self.divisor_code as u32) << 4 }) << self.clock_shift
    }

    #[inline]
    pub fn ch4_lfsr_frozen(&self) -> bool {
        self.clock_shift >= 14u8
    }
}

#[inline]
pub fn ch4_inc_period<H: PsgHost>(h: &mut H) -> CycleCount {
    let dc = h.psg_ch4().divisor_code;
    psg_period(h, if dc == 0 { 4u32 } else { (dc as u32) << 3 })
}

#[inline]
pub fn ch4_next_shift<H: PsgHost>(h: &mut H) -> CycleCount {
    let ch = h.psg_ch4();
    let dn = ch.div_next;
    let rise = ch4_steps_to_rise(ch.div_counter, ch.clock_shift);
    dn + (rise - 1) as CycleCount * ch4_inc_period(h)
}

pub fn ch4_advance_divisor<H: PsgHost>(h: &mut H) {
    if h.psg_ch4().div_next == PSG_NO_STEP {
        return;
    }
    let now = h.psg_now();
    if h.psg_ch4().div_next > now {
        return;
    }
    let inc = ch4_inc_period(h);
    let ch = h.psg_ch4();
    let n = (now - ch.div_next) / inc + 1;
    ch.div_counter += (n & (0xFFFF as CycleCount)) as u16;
    ch.div_next += n * inc;
}

#[inline]
pub fn psg_noise_grid_up<H: PsgHost>(h: &mut H, t: CycleCount, divisor_code: u8) -> CycleCount {
    if divisor_code == 0 {
        return t;
    }
    let tick = h.psg_tick();
    let half = 2 * tick;
    t + ((tick + h.psg_noise_phase() + half - (t % half)) % half)
}

#[inline]
pub fn psg_noise_on_grid<H: PsgHost>(h: &mut H, t: CycleCount) -> bool {
    let tick = h.psg_tick();
    ((t + 2 * tick - h.psg_noise_phase()) % (2 * tick)) == tick
}

pub fn psg_noise_first_inc<H: PsgHost>(
    h: &mut H,
    edge: CycleCount,
    inc: CycleCount,
    divisor_code: u8,
    held: bool,
) -> CycleCount {
    let tick = h.psg_tick();
    let mut extra = 2 * tick;
    if divisor_code != 0 && !psg_noise_on_grid(h, edge) {
        extra -= tick;
        if held && divisor_code == 1 {
            extra += 2 * tick;
        }
    }
    edge + inc + extra
}

pub fn ch4_held_start_pulse<H: PsgHost>(h: &mut H, prev_edge: CycleCount, edge: CycleCount) -> bool {
    let tick = h.psg_tick();
    h.psg_ch4().divisor_code == 1
        && h.psg_ch4().div_counter == 0
        && prev_edge != PSG_NO_STEP
        && {
            let dn = h.psg_ch4().div_next;
            dn == prev_edge + ch4_inc_period(h) + 3 * tick
        }
        && edge == h.psg_ch4().div_next - tick
}

pub fn psg_noise_slow_restart<H: PsgHost>(h: &mut H, edge: CycleCount) -> bool {
    let tick = h.psg_tick();
    let dn = h.psg_ch4().div_next;
    let p = if dn <= edge { edge } else { dn };
    if p > edge + tick || psg_noise_on_grid(h, p) {
        return false;
    }
    let ch = h.psg_ch4();
    ch.div_counter += (((p - ch.div_next) / tick + 1) & (0xFFFF as CycleCount)) as u16;
    ch.div_next = p + 17 * tick;
    true
}

pub fn ch4_restart_edge<H: PsgHost>(h: &mut H, running: bool) -> CycleCount {
    let mut result = h.psg_edge();
    if !H::PSG_AGB {
        if running && h.psg_ch4().restart_edge != PSG_NO_STEP {
            let tick = h.psg_tick();
            let ch = h.psg_ch4();
            if result == ch.restart_edge + tick {
                return PSG_NO_STEP;
            }
            if result == ch.restart_edge + 2 * tick && ch.divisor_code != 0 {
                result += tick;
            }
        }
        h.psg_ch4().restart_edge = result;
    }
    result
}

impl PsgNoise {
    #[inline]
    pub fn ch4_tap(&self) -> u16 {
        if self.ch4_lfsr_frozen() { 0u16 } else { (self.div_counter >> (self.clock_shift as isize)) & 1u16 }
    }
}

#[inline]
pub fn ch4_catchup_slow<H: PsgHost>(h: &mut H, observer_period: u32) {
    let now = h.psg_now();
    let ticks = h.psg_ch4().ch4_timer();
    let period = psg_period(h, ticks);
    let d = now - h.psg_ch4().next_step;
    let steps = h.psg_ch4().psg_steps_due::<H>(d, period, ticks, observer_period);
    if steps == 0 {
        return;
    }
    let ch = h.psg_ch4();
    let running = ch.enabled;
    for _ in 0..(if running { steps } else { 1 }) {
        ch.psg_lfsr_shift();
    }
    if !running {
        ch.next_step = PSG_NO_STEP;
        ch.div_next = PSG_NO_STEP;
        return;
    }
    ch.next_step += steps * period;
    if H::PSG_AGB {
        ch.arm_delay = period as u32;
    }
}

#[inline]
pub fn ch4_catchup_at<H: PsgHost>(h: &mut H, observer_period: u32) {
    let ns = h.psg_ch4().next_step;
    if ns > h.psg_now() {
        return;
    }
    ch4_catchup_slow(h, observer_period);
}

#[inline(always)]
pub fn ch4_catchup<H: PsgHost>(h: &mut H) {
    ch4_catchup_at(h, PSG_OBS_CPU);
}

pub fn ch4_write<H: PsgHost>(h: &mut H, nr: isize, val: u8) {
    match nr {
        NR41 => {
            let ch = h.psg_ch4();
            ch.length_load = val & 0x3F;
            ch.length_counter = 0x40 - ch.length_load as isize;
        }
        NR42 => {
            psg_write_nrx2(h, Ch4, val);
        }
        NR43 => {
            let old_inc = ch4_inc_period(h);
            let now = h.psg_now();
            let ch = h.psg_ch4();
            let landed = ch.div_next != PSG_NO_STEP && ch.div_next <= now && (now - ch.div_next) % old_inc == 0;
            ch4_advance_divisor(h);
            let ch = h.psg_ch4();
            let running = ch.div_next != PSG_NO_STEP;
            let old_tap = ch.ch4_tap();
            ch.clock_shift = val >> 4;
            ch.width_mode = (val & 0x08) >> 3;
            ch.divisor_code = val & 0x07;
            if running {
                if landed {
                    let t = now + ch4_inc_period(h);
                    let dc = h.psg_ch4().divisor_code;
                    h.psg_ch4().div_next = psg_noise_grid_up(h, t, dc);
                } else {
                    let dn = h.psg_ch4().div_next;
                    let dc = h.psg_ch4().divisor_code;
                    h.psg_ch4().div_next = psg_noise_grid_up(h, dn, dc);
                }
                let ch = h.psg_ch4();
                if ch.enabled && old_tap == 0 && ch.ch4_tap() == 1 {
                    ch.psg_lfsr_shift();
                }
                let ns = if h.psg_ch4().ch4_lfsr_frozen() { PSG_NO_STEP } else { ch4_next_shift(h) };
                h.psg_ch4().next_step = ns;
                if H::PSG_AGB {
                    let v = (h.psg_ch4().ch4_timer() as u32) << h.psg_shl();
                    h.psg_ch4().arm_delay = v;
                }
            }
        }
        NR44 => {
            psg_nrx4_length(h, Ch4, val, false);
            if (val & 0x80) != 0 {
                let ch = h.psg_ch4();
                let was_running = ch.enabled && ch.div_next != PSG_NO_STEP;
                psg_trigger_length(h, Ch4, 0x40);
                let inc = ch4_inc_period(h);
                let prev_edge = h.psg_ch4().restart_edge;
                let edge = ch4_restart_edge(h, was_running);
                if edge == PSG_NO_STEP {
                } else if was_running && h.psg_ch4().divisor_code == 0 && psg_noise_slow_restart(h, edge) {
                } else if was_running && !H::PSG_AGB && ch4_held_start_pulse(h, prev_edge, edge) {
                } else if was_running {
                    ch4_advance_divisor(h);
                    let held = if H::PSG_AGB { h.psg_ch4().div_counter == 0 } else { false };
                    let dc = h.psg_ch4().divisor_code;
                    let first = psg_noise_first_inc(h, edge, inc, dc, held);
                    let lead = inc + 2 * h.psg_tick();
                    let ch = h.psg_ch4();
                    if ch.div_next + lead <= first {
                        let n = (first - lead - ch.div_next) / inc + 1;
                        ch.div_counter += (n & (0xFFFF as CycleCount)) as u16;
                    }
                    ch.div_next = first;
                } else {
                    h.psg_ch4().div_counter = 0;
                    let dc = h.psg_ch4().divisor_code;
                    h.psg_ch4().div_next = psg_noise_first_inc(h, edge, inc, dc, true);
                }
                let deadline = ch4_next_shift(h);
                let ch = h.psg_ch4();
                ch.next_step = if ch.ch4_lfsr_frozen() { PSG_NO_STEP } else { deadline };
                if H::PSG_AGB {
                    let now = h.psg_now();
                    h.psg_ch4().arm_delay = (deadline - now) as u32;
                }
                psg_trigger_envelope(h, Ch4);
                h.psg_ch4().lfsr = 0x7FFFu16;
            }
        }
        _ => {}
    }
}

// ---- The register block ----

pub fn psg_read_bits<H: PsgHost>(h: &mut H, nr: isize) -> u8 {
    match nr {
        NR10 => {
            let ch = h.psg_ch1();
            (ch.sweep_period << 4) | (if ch.negate { 0x08u8 } else { 0u8 }) | ch.shift
        }
        NR11 => h.psg_ch1().duty << 6,
        NR12 => h.psg_ch1().read_nrx2(),
        NR14 => {
            if h.psg_ch1().length_enable {
                0x40u8
            } else {
                0u8
            }
        }
        NR21 => h.psg_ch2().duty << 6,
        NR22 => h.psg_ch2().read_nrx2(),
        NR24 => {
            if h.psg_ch2().length_enable {
                0x40u8
            } else {
                0u8
            }
        }
        NR30 => {
            if h.psg_ch3().dac_enabled {
                0x80u8
            } else {
                0u8
            }
        }
        NR32 => h.psg_ch3().volume_code << 5,
        NR34 => {
            if h.psg_ch3().length_enable {
                0x40u8
            } else {
                0u8
            }
        }
        NR42 => h.psg_ch4().read_nrx2(),
        NR43 => {
            let ch = h.psg_ch4();
            (ch.clock_shift << 4) | (ch.width_mode << 3) | ch.divisor_code
        }
        NR44 => {
            if h.psg_ch4().length_enable {
                0x40u8
            } else {
                0u8
            }
        }
        _ => 0u8,
    }
}

pub fn psg_write_reg<H: PsgHost>(h: &mut H, nr: isize, val: u8) {
    match nr {
        NR10..=NR14 => ch1_write(h, nr, val),
        NR21..=NR24 => ch2_write(h, nr, val),
        NR30..=NR34 => ch3_write(h, nr, val),
        NR41..=NR44 => ch4_write(h, nr, val),
        _ => {}
    }
}

// ---- The frame sequencer's step ----

// GB only. PORT: `apu: typeof(PsgHost().apu)` -> any `PsgApu`.
pub fn psg_env_glitch<A: PsgApu>(apu: &mut A, stage: isize) {
    // PORT: the template `extra`, applied to channels 1, 2 and 4 in order.
    fn extra(ch: &mut PsgEnvChannel, stage: isize) {
        if ch.env_extra_tick != 0 {
            ch.env_extra_tick -= 1;
            if ch.env_extra_tick == 0
                && ch.period != 0
                && (ch.volume_envelope_timer == 0 || ch.volume_envelope_timer >= 8)
            {
                ch.gb_env_expire(if stage == 6 { 1 } else { 0 });
            }
        }
    }
    extra(apu.psg_env(Ch1), stage);
    extra(apu.psg_env(Ch2), stage);
    extra(apu.psg_env(Ch4), stage);
}

// GB only.
pub fn psg_env_step7<A: PsgApu>(apu: &mut A) {
    apu.psg_env(Ch1).psg_volume_step();
    apu.psg_env(Ch2).psg_volume_step();
    apu.psg_env(Ch4).psg_volume_step();
    psg_env_glitch(apu, 7);
}

// PORT: Nim takes `apu` beside `h` because the GBA's first step runs inside
// new_apu, before h.apu is set. Here the APU is always `h.psg_apu()`; the
// GBA port must run that first step once the APU is in place.
pub fn psg_seq_step<H: PsgHost>(h: &mut H) {
    let stage = *h.psg_apu().psg_frame_sequencer_stage();
    *h.psg_apu().psg_first_half_of_length_period() = (stage & 1) == 0;
    match *h.psg_apu().psg_frame_sequencer_stage() {
        0 | 4 => {
            h.psg_chan(Ch1).length_step();
            h.psg_chan(Ch2).length_step();
            h.psg_chan(Ch3).length_step();
            h.psg_chan(Ch4).length_step();
        }
        2 | 6 => {
            h.psg_chan(Ch1).length_step();
            h.psg_chan(Ch2).length_step();
            h.psg_chan(Ch3).length_step();
            h.psg_chan(Ch4).length_step();
            sweep_step(h);
        }
        7 => {
            if H::PSG_AGB {
                h.psg_env(Ch1).volume_step();
                h.psg_env(Ch2).volume_step();
                h.psg_env(Ch4).volume_step();
            }
        }
        _ => {}
    }
    if H::PSG_AGB {
        if (*h.psg_apu().psg_frame_sequencer_stage() & 1) == 1 {
            // PORT: the template `extra`, applied to channels 1, 2 and 4 in order.
            fn extra(ch: &mut PsgEnvChannel) {
                if ch.env_extra_tick != 0 {
                    ch.env_extra_tick = 0;
                    ch.volume_step();
                }
            }
            extra(h.psg_env(Ch1));
            extra(h.psg_env(Ch2));
            extra(h.psg_env(Ch4));
        }
    } else {
        let stage = *h.psg_apu().psg_frame_sequencer_stage();
        if stage != 7 {
            psg_env_glitch(h.psg_apu(), stage);
        } else if h.psg_env_late() {
            *h.psg_apu().psg_env_late_pending() = true;
        } else {
            psg_env_step7(h.psg_apu());
        }
    }
    *h.psg_apu().psg_frame_sequencer_stage() += 1;
    if *h.psg_apu().psg_frame_sequencer_stage() > 7 {
        *h.psg_apu().psg_frame_sequencer_stage() = 0;
    }
}
