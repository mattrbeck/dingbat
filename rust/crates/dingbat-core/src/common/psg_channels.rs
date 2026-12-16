//! The PSG's four channels, shared by both cores.
//!
//! Each core supplies its hooks as the `PsgHost` trait. A function on a
//! channel takes the host first and reaches the channel through it each
//! time: `which: PsgChSel` where one function serves several channels,
//! nothing where it serves one. The core's APU is `h.psg_apu()` (`PsgApu`).
//!
//! `H::PSG_AGB` gates where the GBA runs its own model: the sweep unit's checks
//! (the AGB SP measured them to differ in GBA mode from the GB's, and from the
//! same console running a GB cartridge), the scheduler tie-break
//! (`psg_steps_due`), and GBA-only hardware (the second wave bank, the forced
//! 75% level). Everything else is the GB model; each gate says what differs.
//! The SameSuite rows behind the GB model: docs/dev/samesuite-apu.md.

use crate::common::psg::*;
use crate::common::scheduler::{CycleCount, EventType, Scheduler};
use crate::common::serialize::{Reader, StateError, Writer};

/// Which channel a function that serves several works on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PsgChSel {
    Ch1,
    Ch2,
    Ch3,
    Ch4,
}
pub use PsgChSel::*;

/// The core's APU object (`h.psg_apu()`).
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

/// The hooks each core defines.
pub trait PsgHost {
    const PSG_AGB: bool;
    type Apu: PsgApu;
    fn psg_apu(&mut self) -> &mut Self::Apu;

    fn psg_now(&mut self) -> CycleCount;
    fn psg_sched(&mut self) -> &mut Scheduler;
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

    // GB only (used when `!PSG_AGB`).
    fn psg_env_late(&mut self) -> bool {
        unreachable!()
    }
    fn psg_cpu_bus_addr(&mut self) -> isize {
        unreachable!()
    }
    fn psg_trigger_pickup(&mut self) -> CycleCount {
        unreachable!()
    }
    fn psg_edge_at(&mut self, _t: CycleCount) -> CycleCount {
        unreachable!()
    }
    fn gb_apu_edge_before(&mut self) -> CycleCount {
        unreachable!()
    }

    // GBA only (used when `PSG_AGB`).
    fn ch1_s0_kill_at(&mut self, _t: CycleCount, _slow: bool, _anchor: u8, _after: u8) -> CycleCount {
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
    // Reads only `arm_delay` of the channel.
    /// Waveform steps due, given d = now - next_step >= 0. A step landing on the
    /// observer's own cycle is included when the channel's period is the shorter
    /// and deferred when it is the longer (the more recently scheduled event
    /// fires first). GB: compared in T-cycles, equal periods include. GBA: the
    /// pending step's delay is the one it was armed with (a trigger arms it with
    /// the frequency timer at trigger time, +6 on the wave channel).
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
            if d.is_multiple_of(period) {
                let arm = if m == 0 { self.arm_delay } else { period as u32 };
                if arm > observer_period {
                    s -= 1;
                }
            }
            s
        } else {
            let mut s = d / period + 1;
            if ticks > observer_period && d.is_multiple_of(period) {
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

/// Enabling the length counter in the first half of a length period clocks it
/// once, and can switch the channel off (Pan Docs). `defer_off`: CGB A/B defer
/// that stop by one such clock on the wave channel (ch3_write).
#[inline]
pub fn psg_nrx4_length<H: PsgHost>(h: &mut H, which: PsgChSel, val: u8, defer_off: bool) {
    let len_enable = (val & 0x40) != 0;
    // psg_q_length_any: CGB 0 / A-B clock length on any NRx4 write, not only
    // one turning it on (SameSuite channel_1_extra_length_clocking-cgb0B).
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

/// A trigger reloads a zero counter, less the extra clock in the first half.
/// Runs after psg_nrx4_length; that order is measured (AGB SP,
/// tests/roms/payloads/fsfirst.s).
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
    // Generic over H only for H::PSG_AGB.
    pub fn write_nrx2<H: PsgHost>(&mut self, value: u8) {
        let new_add_mode = (value & 0x08) != 0;
        let new_period = value & 0x07;
        if self.enabled {
            // "Zombie mode": an NRx2 write to a running channel perturbs the live
            // volume. Pan Docs covers only the new-increase case; the increment
            // `d`, applied before the direction flip, is solved from SameSuite
            // channel_1_volume and channel_1_nrx2_glitch. The AGB differs where
            // the old period is 0 and the new mode increases (a period-0 envelope
            // is never "still updating" there): +2 from decrease, 0 from increase.
            // AGB SP, by ear: tests/roms/payloads/nrx2table.s,
            // tools/hwlink/nrx2table_listen.py.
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
            self.current_volume &= 0x0F;
        }
        // Enable glitch: taking the period from zero to non-zero costs one extra
        // envelope tick at a later frame-sequencer step (SameSuite
        // channel_1_nrx2_speed_change). Armed one step away; the GB's
        // psg_write_nrx2 moves it to the step it lands on.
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

/// Extra envelope clocks for a trigger now: one when the sequencer's next step
/// is the envelope clock, step 7 (Pan Docs, "Obscure Behavior": the timer is
/// "reloaded with one greater"). On the GB step 6 counts too from
/// ENV_TRIGGER_LEAD_T before its edge; the GBA takes Pan Docs' rule as it
/// stands, no lead has been measured there.
pub fn psg_env_trigger_extra<H: PsgHost>(h: &mut H) -> isize {
    let stage = h.psg_fs_next_stage();
    if stage == 7 {
        return 1;
    }
    if !H::PSG_AGB && ENV_TRIGGER_LEAD_T != 0 && stage == 6 && h.psg_fs_next_edge_in() <= ENV_TRIGGER_LEAD_T {
        return 1;
    }
    0
}

// GB only: the AGB has no such lead (ch1_trigger_sweep).
/// Extra sweep clocks for a trigger within the lead before a sweep clock
/// (steps 2 and 6).
pub fn psg_sweep_trigger_extra<H: PsgHost>(h: &mut H) -> u8 {
    let lead_t = if h.psg_cgb() { SWEEP_TRIGGER_LEAD_T_CGB } else { SWEEP_TRIGGER_LEAD_T_DMG };
    if lead_t == 0 {
        return 0;
    }
    let d = h.psg_fs_next_edge_in();
    let stage = h.psg_fs_next_stage();
    // The lead is CPU cycles, not real time (DocBoy double_speed
    // change_period_nr14_during_recalc_* sit on it at double speed).
    if (stage == 2 || stage == 6) && d <= lead_t { 1 } else { 0 }
}

impl PsgEnvChannel {
    // GB only: the envelope timer counts whatever the period.
    // A period of 0 counts as 8 (Pan Docs, "Audio Details"); 0 only stops the
    // volume moving. So a channel triggered at period 0 and given a period
    // later steps when the 8 clocks run out, and the new period loads only then
    // (SameSuite channel_1_nrx2_speed_change, DocBoy
    // ch1_change_volume_sweep_pace_*).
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

    // The GB step; the GBA's is `volume_step`, called at its one use (psg_seq_step).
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
            // The glitch's tick lands on the first DIV-APU step after the tap bit
            // next rises: the next step if the bit is low now, else the one after
            // (docs/dev/samesuite-apu.md, channel_1_nrx2_speed_change).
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
    let ch = h.psg_square(which);
    ch.wave_duty_position = (ch.wave_duty_position + (steps & 7) as isize) & 7;
    // Latching here, not in the DAC input, makes a duty change take effect from
    // the next step and holds the pre-trigger sample through the startup delay.
    ch.sample_bit = PSG_DUTY[ch.duty as usize][ch.wave_duty_position as usize];
    ch.next_step += steps * period;
    ch.last_step_at = ch.next_step - period;
    if H::PSG_AGB {
        // The step now pending was armed one CURRENT period ago.
        ch.arm_delay = period as u32;
    }
}

#[inline]
pub fn sq_catchup_at<H: PsgHost>(h: &mut H, which: PsgChSel, observer_period: u32) {
    if !h.psg_square(which).enabled {
        // Switching off freezes the phase: the frequency timer is only clocked
        // while the channel runs, and only an APU power-off resets the position
        // (SameSuite channel_1_stop_restart). Parking the deadline keeps it from
        // going stale enough to underflow apu_rebase.
        h.psg_square(which).next_step = PSG_NO_STEP;
        return;
    }
    let ns = h.psg_square(which).next_step;
    if ns > h.psg_now() {
        return;
    }
    sq_catchup_slow(h, which, observer_period);
}

/// The duty step whose timer reload an NR13/NR14 write lands in, or
/// PSG_NO_STEP: a write on the step's own cycle wins the reload
/// (docs/dev/samesuite-apu.md, "the write wins"). CPU CGB D/E
/// (psg_q_reload_halftick) reload on the 2 MHz half of the tick after the
/// step, so a write half a tick after it still counts the new period from the
/// step (channel_1_freq_change_timing-cgbDE, DocBoy
/// double_speed_apu_ch1_change_period_*); only reachable at double speed.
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

/// Whether a trigger written now finds the channel still in a trigger's
/// start-up: its timer not yet loaded on the edge the trigger is picked up on.
/// A trigger loads the timer 1 tick after its edge on a restart and 2 from
/// off, and an edge's work is decided on the state before it, so such a
/// channel is not yet counting and the new trigger starts it as from off
/// (DocBoy double_speed_apu_ch1_retrigger_same_period_75_*). Single speed never
/// reaches the window: `ldh` stores are 3 ticks apart.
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
    // GB only; declared for both so the later GB-only use type-checks.
    let mut pickup: CycleCount = PSG_NO_STEP;
    if !H::PSG_AGB {
        pickup = h.psg_trigger_pickup();
        // A duty step due on the edge the trigger is picked up on still happens
        // before the restart (DocBoy double_speed_apu_ch1_retrigger_*). Double
        // speed only: the KEY1 re-phase offsets (APU_SPSW_REPHASE_*) were fitted
        // to gambatte's CGB C tests with the step dropped, and
        // speedchange{,4}_ch1_duty0_pos6_to_pos7_timing_nop_* fail if it is kept.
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
    // The duty position and latched sample carry across a trigger (Pan Docs:
    // only an APU power-off resets the position).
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

// The GB's sweep unit computes shadow +/- (shadow >> step) one shift per 1 MHz
// APU tick, so a calculation takes `step` ticks and its overflow check lands
// half a tick after the last. The shifted operand is held between calculations
// (`sweep_operand`) and the adder works on it live, in NR10's current
// direction: a sweep clock writes back what the adder shows, checks its
// overflow, then starts the next calculation on the value it wrote. Pan Docs
// gives no timing; DocBoy ch1_period_sweep_* (docs/dev/gb-failure-triage.md
// I2) and SameSuite channel_1_sweep* pin it (docs/dev/samesuite-apu.md).

// GB only.
/// sweep_load_at is a trigger reaching the sweep unit: one APU tick after the
/// tick the NR14 write lands on.
pub const SWEEP_LOAD_ARRIVAL: u8 = 1u8;
/// A sweep clock's calculation latching its inputs just after the clock's
/// 1 MHz edge: a CPU write on that edge's M-cycle (NR10's step, NR13/NR14) is
/// in the calculation (DocBoy change_*_during_recalc_*).
pub const SWEEP_LOAD_LATCH: u8 = 2u8;
/// A sweep clock's write-back reaching NR13/NR14 on the 1 MHz edge after the
/// clock (at double speed half a tick past it): a CPU write in between is
/// lost. The latch follows.
pub const SWEEP_LOAD_REASSERT: u8 = 3u8;
/// As SWEEP_LOAD_REASSERT, for a clock that writes 0 and starts nothing.
pub const SWEEP_LOAD_REASSERT_ONLY: u8 = 4u8;
/// As SWEEP_LOAD_LATCH after a clock that wrote nothing back (step 0): a step
/// written on the clock's own M-cycle, with no calculation ended since the
/// trigger, makes it the clock that writes 0 (only DocBoy
/// change_step_during_recalc_0_to_{4,6}_round1 pin it).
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

/// A calculation starting at tick t0 with NR10's step. It ends `step` ticks
/// later, half a tick past that edge: its stop is clocked on the 1 MHz clock's
/// other edge, which double speed's two reads per tick tell from the next tick
/// (DocBoy double_speed disable_on_trigger_step4_a1), and a CPU write on the
/// edge's own M-cycle lands before it.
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

/// A trigger reaching the sweep unit at tick `at`: the shadow takes NR13/NR14,
/// the operand clears, and the trigger's calculation (Pan Docs: the overflow
/// check, which stops the channel only at a non-zero step) starts. From idle
/// it starts a tick later (the stop is step + 3 M-cycles after the write); one
/// still running restarts on this tick (step + 2). DocBoy
/// disable_on_{,double_}trigger_*, SameSuite channel_1_sweep_restart.
pub fn ch1_sweep_arrive<H: PsgHost>(h: &mut H, at: CycleCount) {
    let tick = sweep_tick_len(h);
    let ch = h.psg_ch1();
    // Channel 4's restart window (ch4_restart_edge): a trigger one tick after
    // the last rides on it (ch1_trigger_sweep); one two ticks after waits a
    // tick, the edge the next is measured from (DocBoy double speed
    // disable_on_double_trigger_step{1,6}_delay0*, after a restart
    // disable_on_triple_trigger_step4_delay4_{2,3}).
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
        // Step 0: no calculation (Pan Docs), and one in flight is dropped.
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

    /// A calculation's end: the operand shifts into place and the overflow
    /// check runs on the adder in NR10's direction as it is now, skipped only
    /// when the calculation and NR10 both have step 0 (a step of 0 written on
    /// its last tick does not save the note). A check in subtraction mode arms
    /// the direction-clear stop (Pan Docs, "Obscure Behavior"). A trigger still
    /// on its way to the unit holds the channel on (only DocBoy
    /// disable_on_double_trigger_* pin it).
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

/// Everything due runs in time order; on a tie a trigger's arrival goes first
/// (it restarts the calculation ending on that tick), then a calculation's
/// end, then a sweep clock's stop.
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
                        // A trigger written between the clock and this edge: its
                        // NR14 write is undone, and it reaches the unit a tick
                        // later on the value written back.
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
                    // A step written on a step-0 clock's own M-cycle makes it a
                    // clock that writes back: 0 if the adder holds nothing, else
                    // the adder's output, which the next calculation starts from
                    // (DocBoy change_step_during_recalc_0_to_4_alt_round1_*).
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
                    // Counts from the 1 MHz edge at or after the clock (at double
                    // speed the DIV-APU event sits half a tick off it).
                    let e = h.psg_edge_at(l - 1);
                    ch1_sweep_latch(h, e);
                }
            }
        } else if c == m {
            h.psg_ch1().ch1_sweep_complete();
        } else {
            // A sweep clock's check on the adder it wrote back: at any step (Pan
            // Docs), in NR10's direction now.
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
/// A sweep iteration: the sequencer's clock, or an NR10 write giving the pace
/// a value while the timer stands at 0 (ch1_write).
pub fn ch1_sweep_clock<H: PsgHost>(h: &mut H) {
    if h.psg_ch1().negate {
        h.psg_ch1().negate_used = true;
    }
    let edge = h.psg_edge();
    h.psg_ch1().sweep_frozen = 0;
    // A clock cuts a running calculation short, as of the 1 MHz edge at or
    // after it (one a trigger set up to start later runs on).
    if h.psg_ch1().sweep_check_at != PSG_NO_STEP && ch1_sweep_t0(h) <= edge {
        h.psg_ch1().sweep_check_at = PSG_NO_STEP;
    }
    // No calculation has ended since the trigger (it had step 0, or a clock cut
    // it short), so the adder holds nothing: the clock writes 0 to the
    // frequency and checks and starts nothing, and so does every clock after
    // it until a trigger or a step-0 clock (DocBoy change_step_0_to_1_*,
    // change_step_during_recalc_0_to_*). At double speed the 0 reaches
    // NR13/NR14 on the edge after the clock: a trigger on the clock's own
    // M-cycle then sweeps from 0.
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
    // The adder's output is the new value; its operand was shifted by the step
    // of its own calculation (DocBoy change_step_6_to_5_period154).
    let sum = h.psg_ch1().ch1_sweep_sum();
    let mut latch_at = edge + 1;
    let wrote_back = sum <= 0x07FF && h.psg_ch1().shift > 0;
    // The write-back races the timer reload like an NR13/NR14 write; at $7ff a
    // step lands every M-cycle, so the sweep tick always coincides (SameSuite
    // channel_1_sweep_restart round 1).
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
    // The next calculation starts on the 1 MHz edge, on NR13/NR14 as they stand
    // just after it: after a write-back the value written; at step 0 the
    // frequency as it is (a frequency written without a trigger just before a
    // step-0 clock counts). A trigger on its way supersedes it.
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
    // The clock's own check stops the channel one tick after the clock, at
    // double speed one and a half (3 M-cycles, whichever 1 MHz phase the APU
    // was powered on in: DocBoy double_speed period_sweep_step0*), on the adder
    // as it stands then.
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
        // GB: no enabled flag latched at the trigger; a pace given later runs
        // the clocks (DocBoy change_pace_0_to_2_step0_delayed_more).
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
                    // AGB-native, measured: the second calculation, for its
                    // overflow check, runs at once on the new shadow (AGB SP,
                    // page 1F SWEEP2). A GB cartridge on the same console
                    // runs the GB's pipeline (docs/dev/hwprobe-questions.md row 16).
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
        // No trigger lead before a sweep clock, unlike the CGB's 8 T-cycles (AGB
        // SP, tests/roms/payloads/swplead.s: a note triggered closer and closer
        // to a clock still takes it).
        ch.sweep_timer = if ch.sweep_period > 0 { ch.sweep_period } else { 8 };
        ch.sweep_enabled = ch.sweep_period > 0 || ch.shift > 0;
        ch.negate_used = false;
        ch.kill_at = PSG_NO_STEP;
        // The trigger's overflow check (Pan Docs: with a non-zero shift) runs on
        // the new frequency AND on the one the shadow still held (AGB SP,
        // tests/roms/dbsuite/payloads/sweeptrig.s, hwverified/sweep): sweep 0x21
        // at 1300 dies at the trigger straight after a 1400 note that
        // overflowed. The hardware's stale view is phase-dependent; this takes
        // it always.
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
            h.psg_ch1().s0_after_shift = if (2..=5).contains(&u) { 2 } else { 1 };
        } else if ch.sweep_armed {
            // Shift 0. Pan Docs has no check here, and games retrigger shift-0
            // notes above 0x400 all the time; but the AGB runs it (f + f,
            // overflowing from 0x400) while the unit is ARMED: from a master-on,
            // or a trigger with a non-zero shift, until a trigger's check has run
            // at shift 0. AGB SP (tests/roms/payloads/s0trig.s, gbaedge SWEEPQ):
            // f = 0x400 dies as the first trigger after a master-on, and lives
            // after an f = 0x100 trigger (playing or DAC-stopped), at 0x3FF and
            // with negate. The stop is not at once: the channel reads as on for
            // a few cycles (kill_at).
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
        // A trigger written while an earlier one's calculation has not started
        // rides on it: the timer keeps the earlier reload, lead and all (DocBoy
        // double_speed change_period_nr14_during_recalc_double_trigger_*). The
        // write reaches the unit on the APU tick after the one it lands on.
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
/// An NR13/NR14 write without a trigger. Pan Docs: the shadow keeps its value
/// and the next clock's write-back overwrites the write. But from a
/// calculation's start until its check (or a clock's) the adder's base follows
/// the frequency, while the shifter keeps the value it latched (DocBoy
/// double_speed change_period_nr14_during_recalc_no_retrigger_*).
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
            // Used on the GB only; read for both.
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
                // A clock takes NR10 as it stands after its own M-cycle: until its
                // calculation latches, a new pace is also the one its timer
                // reloads with (DocBoy change_pace_4_to_6_during_recalc_round1_*).
                let ch = h.psg_ch1();
                if ch.sweep_load_at != PSG_NO_STEP && ch.sweep_load_kind != SWEEP_LOAD_ARRIVAL {
                    ch.sweep_timer = if ch.sweep_period > 0 { ch.sweep_period } else { 8u8 };
                }
                // An add-mode NR10 write lets the adder's carry in for a moment
                // where the direction changes from subtraction (both machines),
                // or on any write over a non-zero step (DMG): an adder at $7FF
                // overflows (DocBoy change_direction_twice_period_overflow_*,
                // DMG write_nr10_overflow_*).
                if !h.psg_ch1().negate
                    && (old_negate || (!h.psg_cgb() && old_shift != 0))
                    && h.psg_ch1().ch1_sweep_sum() + 1 > 0x7FF
                {
                    h.psg_ch1().enabled = false;
                }
                // The pace timer stands at 0 from a trigger at pace 0 until the
                // first clock (pace 0 counts as 8): giving the pace a value then
                // runs an iteration at once, but not once a clock has passed
                // (DocBoy change_pace_0_to_2_*).
                //
                // The calculation's tick counter runs only while NR10's step is
                // non-zero: a step of 0 written mid-calculation holds it (and its
                // check), a step written later lets it count out the ticks it had
                // left, whatever the new step; one M-cycle later on the CGB
                // (DocBoy change_step_7_to_0_during_recalc_then_7*). The tick on
                // the write's own 1 MHz edge runs on the old step (double speed
                // change_step_7_to_0_during_recalc_delay{15,16}_after_trigger: 17
                // M-cycles after the trigger holds it, 18 does not).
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
    let ch = h.psg_ch3();
    let total = ch.wave_ram_position as CycleCount + steps;
    ch.wave_ram_position = (total & 31) as u8;
    // GBA: the CGB wave channel with a second 32-nibble bank; in 64-step mode
    // the bank flips each time the pointer wraps to 0 (GBATEK SOUND3CNT_L bit
    // 5), so only the parity of (pos + N) / 32 matters.
    if H::PSG_AGB && ch.wave_ram_dimension && ((total >> 5) & 1) != 0 {
        ch.wave_play_bank ^= 1;
    }
    // Only the last fetch matters: every wave RAM access and NR30 write catches
    // this channel up first. The byte is held; the DAC picks its nibble.
    ch.wave_fetched = true;
    ch.wave_ram_sample_buffer = ch.wave_ram[(ch.ch3_bank_base::<H>() + (ch.wave_ram_position / 2) as isize) as usize];
    ch.next_step += steps * period;
    if H::PSG_AGB {
        ch.arm_delay = period as u32;
    }
}

#[inline]
pub fn ch3_catchup_at<H: PsgHost>(h: &mut H, observer_period: u32) {
    // GB: a channel that is off reads no samples, so the buffer keeps the last
    // one read (Pan Docs, NR34: it is output after a retrigger) and the phase
    // freezes, as on the pulse channels (DocBoy
    // ch3_disable_channel_while_sampling_*). The GBA keeps its free-running
    // pointer (unmeasured).
    if !H::PSG_AGB && !h.psg_ch3().enabled {
        h.psg_ch3().next_step = PSG_NO_STEP;
        return;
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

/// Half of CH3's 1 MHz sample cycle in T-cycles: the pointer is clocked at
/// 2 MHz, so each sample cycle has a fetch half and a hold half.
pub const GB_WAVE_ACCESS_WINDOW: isize = 2;

// GB only.
/// Whether a CPU access to wave RAM resolves. While CH3 is off wave RAM is
/// plain memory; while on, the CGB resolves the access against the byte being
/// played and the DMG only in the half-cycle after a completed fetch (blargg
/// cgb_sound vs dmg_sound 09/10/12).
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

/// CH3's own fetch in flight on this cycle (the two T-cycles ending at
/// next_step), adjacent to ch3_wave_open's CPU slot (blargg dmg_sound
/// 09/10/12).
#[inline]
pub fn ch3_wave_fetching<H: PsgHost>(h: &mut H) -> bool {
    if h.psg_ch3().next_step == PSG_NO_STEP {
        return false;
    }
    let window = (GB_WAVE_ACCESS_WINDOW as CycleCount) << h.psg_shl();
    let ns = h.psg_ch3().next_step;
    ns - h.psg_now() <= window
}

/// GBA: the access addresses the bank NOT selected in SOUND3CNT_L, playing or
/// not, and never meets the byte being played (GBATEK; AGB SP,
/// tests/roms/payloads/wavebank.s: a read while bank 0 plays returns all of
/// bank 1).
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
            // CGB: a stop in the half-cycle before a sample read does not cancel
            // the read, but the CPU now drives wave RAM's address (Pan Docs,
            // "Wave RAM": one address path), so the byte latched is at the low
            // four bits of the CPU's next bus address, its opcode fetch (DocBoy
            // ch3_disable_channel_while_sampling_*). DMG unmeasured; the AGB is
            // assumed to share the CGB's port.
            if !H::PSG_AGB && !dac_on && h.psg_ch3().enabled && h.psg_cgb() && ch3_wave_fetching(h) {
                let ch = h.psg_ch3();
                ch.wave_ram_position = (ch.wave_ram_position + 1) & 31;
                let addr = h.psg_cpu_bus_addr();
                let ch = h.psg_ch3();
                ch.wave_ram_sample_buffer = ch.wave_ram[(addr & 0x0F) as usize];
            }
            let ch = h.psg_ch3();
            ch.dac_enabled = dac_on;
            if !ch.dac_enabled {
                ch.enabled = false;
                // GBA: the buffer clears with the DAC (not visible to a ROM). GB:
                // it survives (Pan Docs, NR34: only an APU power-off resets it);
                // SameSuite channel_3_restart_stop_delay only looks like a stop
                // clearing it (docs/dev/samesuite-apu.md).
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
            // CGB A/B defer the length switch-off by one clock, on the wave
            // channel only (SameSuite channel_3_extra_length_clocking-cgb0 vs
            // -cgbB). `enabled && length_counter == 0` is reachable by no other
            // path, so the pending switch-off needs no state of its own.
            let defer_off = h.psg_q_length_defer();
            psg_nrx4_length(h, Ch3, val, defer_off);
            if (val & 0x80) != 0 {
                // Pan Docs, "Wave RAM": a DMG restart while CH3 reads wave RAM
                // corrupts the first four bytes (byte 0 from the byte being read
                // if it is in the first four, else the aligned group of four).
                // The byte being read is the one the fetch is about to latch
                // (blargg dmg_sound 10).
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
                // CGB: no corruption, but the read in flight finishes after the
                // restart cleared the pointer, so it latches byte 0 (DocBoy
                // double_speed_apu_ch3_retrigger_*); the DMG's corruption is the
                // same race.
                if !H::PSG_AGB && in_flight && h.psg_cgb() {
                    let ch = h.psg_ch3();
                    ch.wave_ram_sample_buffer = ch.wave_ram[0];
                }
                psg_trigger_length(h, Ch3, 0x100);
                let now = h.psg_now();
                // Period plus a 6 T-cycle start-up (SameSuite
                // channel_3_restart_delay): 24 GBA cycles. The GBA cannot show it,
                // its CPU never reads the playing byte (tests/roms/payloads/
                // wavebank.s, wavedly.s). The sample buffer is not reset: the last
                // byte read plays on until the next fetch (Pan Docs).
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

// Two-stage frequency timer (docs/dev/samesuite-apu.md, "The noise timer is
// two counters"). Consequences pinned by DocBoy cgb/double_speed/apu/ch4:
// * A trigger restarts the divisor stage but not the counter: on a running
//   channel the LFSR next clocks when the tap bit next rises (shift 0: half a
//   period from an even count, a full one from an odd). Only a start from off
//   begins from a zero counter.
// * The count in progress finishes on the divisor it was loaded with; an NR43
//   write changes the next one. A code-0 count left off the 512 kHz grid by a
//   write selecting code >= 1 finishes on the next grid edge.
// * The LFSR clock is the tap's rising edge, so an NR43 write moving the tap
//   from a 0 bit of the counter to a 1 bit clocks the LFSR at once
//   (change_shift1_to_3_divider0_*: a clock up to 1 us after the write also
//   passes, 2 us fails).

impl PsgNoise {
    #[inline]
    pub fn ch4_timer(&self) -> u32 {
        (if self.divisor_code == 0 { 8u32 } else { (self.divisor_code as u32) << 4 }) << self.clock_shift
    }

    /// Shifts 14 and 15 tap a bit the counter does not have, so the LFSR is
    /// never clocked (Pan Docs, NR43). next_step parks while the divisor stage
    /// keeps counting, so a later NR43 write lowering the shift resumes from the
    /// held count. A state saved while frozen loses that count
    /// (ch4_resync_divisor).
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

/// Runs the divisor stage to now without touching the LFSR; `div_next` is exact
/// wherever the increment period could have changed. Callers ran ch4_catchup
/// first. The frame rebase calls it once a frame, bounding `now - div_next`.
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

/// The divisor stage's first increment after a trigger: one increment period
/// plus two ticks from the restart point, the 1 MHz edge at or after the write
/// moved down onto the 512 kHz grid, which a trigger cannot reset; code 0
/// starts on the 1 MHz tick (SameSuite channel_4_delay,
/// channel_4_frequency_alignment; DocBoy double-speed ch4). `held`: a start
/// from off holds the counter's input for four ticks, and a stage pulse inside
/// the hold waits in a latch for the next grid edge. Only code 1 off the grid
/// pulses that early (three ticks), so it alone counts a grid edge late
/// (channel_4_frequency_alignment's code-1 rows; DocBoy double-speed
/// shift{1,2,4}_divider1_nops{2,3}, while divider2..7 start alike at every
/// phase).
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

/// A retrigger between a held start pulse (psg_noise_first_inc) and the grid
/// edge it counts on: the restart clears the stage, not the latch, so that
/// increment stands and the restarted stage's first pulse is the grid edge
/// after it. A restart on the pulse's own edge stops it reaching the latch.
/// DocBoy double-speed retrigger_shift{1,4}_divider1_delay{5,6}_nops3 and
/// _delay{6,7}_nops2 (CGB E).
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

/// Code 0, a retrigger of a running channel. Code 0's increments ride the
/// 1 MHz grid, but a restart still goes through the 512 kHz stage: when the
/// old stage's increment at the trigger's edge (or, before its first, the one
/// a tick later) lands off the 512 kHz grid, it still counts and the restarted
/// stage makes a whole turn of its 3-bit count (code 0 read as 8: 16 ticks
/// from the next grid edge) before its first increment. On the grid the
/// restart is the ordinary one (DocBoy double-speed retrigger_shift*_divider0_*,
/// ch4_retrigger_delay16_*). False leaves the ordinary restart to the caller.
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

/// The 1 MHz edge a trigger restarts the divisor stage on, or PSG_NO_STEP. A
/// restart holds the stage's restart input for two ticks: a trigger one tick
/// after the last restart joins it, and on the 512 kHz stage (codes >= 1) one
/// two ticks after is taken a tick late. DocBoy double-speed ch4 retrigger_*,
/// double_retrigger_* and tools/gbprobe probe (m) c0_pend_b (CGB E;
/// docs/dev/gb-failure-triage.md I1, docs/dev/hwprobe-questions.md row 20). Not
/// modelled on the AGB, which has no test of it.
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
    // steps == 0: the tie went to the observer; checking `enabled` first would
    // park the channel a step early.
    if steps == 0 {
        return;
    }
    // A disabled channel shifts once more, then parks: every path that clears
    // `enabled` catches this channel up first. The LFSR has no cheap closed
    // form, and a scheduler event per shift would pin the event horizon at 32
    // cycles and defeat HALT/fast-forward. The divisor stage is not advanced
    // here: only NR43 writes, triggers and speed switches change it, and each
    // settles it.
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
            // An increment on this very cycle leaves the countdown at a fresh
            // reload, which takes the new divisor. Asked before advancing: after
            // a trigger the first increment is also one period off, with no
            // reload behind it.
            let landed =
                ch.div_next != PSG_NO_STEP && ch.div_next <= now && (now - ch.div_next).is_multiple_of(old_inc);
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
                    // The pending count finishes as loaded; a code >= 1 stage
                    // only increments on the 512 kHz grid.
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
                    let v = h.psg_ch4().ch4_timer() << h.psg_shl();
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
                // A running channel keeps its count, including increments up to
                // the restart point (which can be a tick past the write).
                let inc = ch4_inc_period(h);
                let prev_edge = h.psg_ch4().restart_edge;
                let edge = ch4_restart_edge(h, was_running);
                // No restart edge, or one of the two special restarts took it.
                let handled = edge == PSG_NO_STEP
                    || (was_running && h.psg_ch4().divisor_code == 0 && psg_noise_slow_restart(h, edge))
                    || (was_running && !H::PSG_AGB && ch4_held_start_pulse(h, prev_edge, edge));
                if !handled && was_running {
                    ch4_advance_divisor(h);
                    // GB: a running stage restarts without the start hold. The
                    // AGB keeps code 1's round-up while the counter is at zero
                    // (no test of it).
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
                } else if !handled {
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

/// The readable bits of a channel register; each host ORs its own values for
/// the rest (GB: ones; GBA: zeros, plus SOUND3CNT's bank/dimension and force
/// bits).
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
        NR44 if h.psg_ch4().length_enable => 0x40u8,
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

// GB only.
/// The envelope-enable glitch's tick lands on its step (psg_write_nrx2) after
/// any regular clock of that step, and acts only on a timer that has not
/// counted since a period-0 load: it stands in for that timer running out
/// (step the volume, load the new period, one more if step 7 is next, as a
/// trigger's load: Pan Docs, "Audio Details"). Once the timer has counted it
/// changes nothing. A tick on step 6 delays the next by a clock (DocBoy
/// ch1_change_volume_sweep_pace_2_timer_0_div_apu_4_round3: $D on the 24th
/// step, not the 16th).
pub fn psg_env_glitch<A: PsgApu>(apu: &mut A, stage: isize) {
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

// The APU is `h.psg_apu()`: the GBA runs its first step once the APU is in
// place.
/// One 512 Hz step: length on the even steps, sweep on 2 and 6, envelopes on
/// 7. Every channel must be current first: length_step clears `enabled` and
/// sweep_step rewrites channel 1's frequency. Each host's driver handles its
/// own skipped edge and re-arms the next.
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
        7 if H::PSG_AGB => {
            h.psg_env(Ch1).volume_step();
            h.psg_env(Ch2).volume_step();
            h.psg_env(Ch4).volume_step();
        }
        _ => {}
    }
    if H::PSG_AGB {
        if (*h.psg_apu().psg_frame_sequencer_stage() & 1) == 1 {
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
            // Step 7 reaches the envelopes ENV_CLOCK_DS_LATE_T later
            // (GbQuirks.env_clock_ds_late); apu_env_late_due runs it.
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

// ---- Save states ----

#[inline]
pub fn psg_catchup_all<H: PsgHost>(h: &mut H) {
    ch1_catchup(h);
    ch2_catchup(h);
    ch3_catchup(h);
    ch4_catchup(h);
}

/// The waveform deadlines go into the state as scheduler events, armed for
/// the scheduler section and taken out again after it.
pub fn psg_arm_state_events<H: PsgHost>(h: &mut H) {
    // The catch-up guarantees each deadline is in the future.
    psg_catchup_all(h);
    let steps = [h.psg_ch1().next_step, h.psg_ch2().next_step, h.psg_ch3().next_step, h.psg_ch4().next_step];
    let kinds = [EventType::ApuChannel1, EventType::ApuChannel2, EventType::ApuChannel3, EventType::ApuChannel4];
    let sched = h.psg_sched();
    for (at, kind) in steps.into_iter().zip(kinds) {
        if at != PSG_NO_STEP {
            let c = (at - sched.cycles) as isize;
            sched.schedule(c, kind);
        }
    }
}

pub fn psg_disarm_state_events<H: PsgHost>(h: &mut H) {
    let sched = h.psg_sched();
    sched.clear(EventType::ApuChannel1);
    sched.clear(EventType::ApuChannel2);
    sched.clear(EventType::ApuChannel3);
    sched.clear(EventType::ApuChannel4);
}

pub fn save_channel_base(ch: &PsgChannel, w: &mut Writer) {
    w.write_bool(ch.enabled);
    w.write_bool(ch.dac_enabled);
    w.write_i32(ch.length_counter as i32);
    w.write_bool(ch.length_enable);
}

pub fn load_channel_base(ch: &mut PsgChannel, r: &mut Reader) -> Result<(), StateError> {
    ch.enabled = r.read_bool()?;
    ch.dac_enabled = r.read_bool()?;
    ch.length_counter = r.read_i32()? as isize;
    ch.length_enable = r.read_bool()?;
    Ok(())
}

pub fn save_channel_env(ch: &PsgEnvChannel, w: &mut Writer) {
    save_channel_base(ch, w);
    w.write_u8(ch.starting_volume);
    w.write_bool(ch.envelope_add_mode);
    w.write_u8(ch.period);
    w.write_u8(ch.volume_envelope_timer);
    w.write_u8(ch.current_volume);
    w.write_bool(ch.vol_env_is_updating);
}

pub fn load_channel_env(ch: &mut PsgEnvChannel, r: &mut Reader) -> Result<(), StateError> {
    load_channel_base(ch, r)?;
    ch.starting_volume = r.read_u8()?;
    ch.envelope_add_mode = r.read_bool()?;
    ch.period = r.read_u8()?;
    ch.volume_envelope_timer = r.read_u8()?;
    ch.current_volume = r.read_u8()?;
    ch.vol_env_is_updating = r.read_bool()?;
    Ok(())
}

impl Writer {
    /// An absolute deadline as its distance from the payload's clock, which
    /// may be negative for a stamp in the past; PSG_NO_STEP as a flag. Each
    /// core reads it back by its own rule (gb_savestate_read_deadline,
    /// gba_savestate_read_deadline).
    pub fn write_psg_deadline(&mut self, at: CycleCount, now: CycleCount) {
        self.write_bool(at != PSG_NO_STEP);
        self.write_i32(if at == PSG_NO_STEP { 0i32 } else { (at as i64 - now as i64) as i32 });
    }
}
