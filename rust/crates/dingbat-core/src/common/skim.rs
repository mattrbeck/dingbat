//! Fast-forward sound at realtime rate: grains of the game's own audio,
//! played at up to 2x (FfSound).
//!
//! Unsynced, a core makes N seconds of sound per wall second. The skimmer
//! plays it at 1x a GRAIN of consecutive frames at a time; at a grain's end
//! it jumps to the newest audio, joined by an XFADE. The jump's target moves
//! by up to SEARCH frames back to where the waveform best matches what the
//! old grain would have played next (WSOLA's search, as timestretch.rs), so
//! the join is smooth. Inside a grain the pitch and tempo are the game's;
//! what is lost is the stretches between grains. Kept up with (1x or slower),
//! it never jumps: the output is the input, as is.
//! Presentation-only: never on the synced path, never serialised.
//!
//! Callers push every frame the core makes and pull only what the output
//! needs, as the output needs it, at most CAP - a grain frames apart.

use crate::common::varstretch::VarStretch;

const CAP: u64 = 1 << 16; // the newest frames kept: 2 s at 32768 Hz
const MASK: u64 = CAP - 1;
const GRAIN_MS: isize = 160;
const XFADE_MS: isize = 10;
const SEARCH_MS: isize = 12;

#[derive(Clone, Debug)]
pub struct Skimmer {
    l: Vec<f32>, // the ring of the newest frames
    r: Vec<f32>,
    write: u64, // frames pushed, ever
    // The grain playing. Streaming, it is read from the ring at `read`, which
    // only happens while it is kept up with, so the ring cannot overrun it.
    // Otherwise it was copied out when it began (a core at 60x fills the ring
    // in a grain): frames [cur_start, cur_start + grain + xfade) in cur, the
    // last xfade being what the next join fades from.
    streaming: bool,
    read: u64,
    left: u64,
    cur_l: Vec<f32>,
    cur_r: Vec<f32>,
    cur_start: u64,
    k: u64,
    // A join: the old grain's continuation, faded out under the new grain's
    // first xfade frames
    tail_l: Vec<f32>,
    tail_r: Vec<f32>,
    fading: bool,
    fade_k: u64,
    started: bool,
    grain: u64,
    xfade: u64,
    search: u64,
    fade_in: Vec<f32>,
    mono_ref: Vec<f32>,
    mono_cand: Vec<f32>,
    pub jumps: u64,
}

impl Skimmer {
    pub fn new(rate: isize) -> Self {
        let ms = |m: isize| (rate * m / 1000).max(8) as u64 & !7; // the search's 8 lanes
        let (grain, xfade, search) = (ms(GRAIN_MS), ms(XFADE_MS), ms(SEARCH_MS));
        // sin² in, cos² out: they sum to 1, so a matched join keeps its level
        let fade_in = (0..xfade)
            .map(|k| {
                let s = (0.5 * core::f64::consts::PI * (k as f64 + 0.5) / xfade as f64).sin();
                (s * s) as f32
            })
            .collect();
        let g = (grain + xfade) as usize;
        Skimmer {
            l: vec![0.0; CAP as usize],
            r: vec![0.0; CAP as usize],
            write: 0,
            streaming: true,
            read: 0,
            left: 0,
            cur_l: vec![0.0; g],
            cur_r: vec![0.0; g],
            cur_start: 0,
            k: 0,
            tail_l: vec![0.0; xfade as usize],
            tail_r: vec![0.0; xfade as usize],
            fading: false,
            fade_k: 0,
            started: false,
            grain,
            xfade,
            search,
            fade_in,
            mono_ref: vec![0.0; xfade as usize],
            mono_cand: vec![0.0; (search + xfade) as usize],
            jumps: 0,
        }
    }

    /// Frames between the newest pushed and the next to play: how far behind
    /// the core the sound is (0 before the first pull).
    pub fn lag(&self) -> u64 {
        if !self.started {
            0
        } else if self.streaming {
            self.write - self.read
        } else {
            self.write - (self.cur_start + self.k)
        }
    }

    /// Forget what was playing: the next pull starts at the newest audio.
    pub fn reset(&mut self) {
        self.started = false;
    }

    #[inline]
    pub fn push(&mut self, l: f32, r: f32) {
        let i = (self.write & MASK) as usize;
        self.l[i] = l;
        self.r[i] = r;
        self.write += 1;
    }

    pub fn push_f32(&mut self, data: &[f32]) {
        for f in data.chunks_exact(2) {
            self.push(f[0], f[1]);
        }
    }

    pub fn push_s16(&mut self, data: &[i16]) {
        for f in data.chunks_exact(2) {
            self.push(f[0] as f32, f[1] as f32);
        }
    }

    #[inline]
    fn at(&self, pos: u64) -> (f32, f32) {
        let i = (pos & MASK) as usize;
        (self.l[i], self.r[i])
    }

    /// Ring frames [from, from + n) into cur from index `to`.
    fn copy_out(&mut self, from: u64, to: usize, n: usize) {
        for j in 0..n {
            let (l, r) = self.at(from + j as u64);
            self.cur_l[to + j] = l;
            self.cur_r[to + j] = r;
        }
    }

    /// Start (or restart after an overrun) one grain behind the newest audio,
    /// fading in from silence unless this is the stream's very beginning.
    fn start(&mut self) {
        let behind = self.grain + self.xfade;
        self.read = self.write.saturating_sub(behind);
        self.left = self.grain;
        self.streaming = true;
        self.fading = self.read > 0;
        self.fade_k = 0;
        self.tail_l.fill(0.0);
        self.tail_r.fill(0.0);
        self.started = true;
    }

    /// Where to land a jump whose target is `target`: the offset in
    /// [target - search, target] whose next xfade frames best match the
    /// tail, by normalised correlation.
    fn best_landing(&mut self, target: u64) -> u64 {
        let (x, s) = (self.xfade as usize, self.search as usize);
        let lo = target - self.search;
        for n in 0..x {
            self.mono_ref[n] = self.tail_l[n] + self.tail_r[n];
        }
        for n in 0..s + x {
            let (l, r) = self.at(lo + n as u64);
            self.mono_cand[n] = l + r;
        }
        let mut energy: f32 = self.mono_cand[..x].iter().map(|v| v * v).sum();
        let (mut best, mut best_at) = (f32::MIN, s);
        for c in 0..=s {
            if c > 0 {
                let (gone, come) = (self.mono_cand[c - 1], self.mono_cand[c + x - 1]);
                energy += come * come - gone * gone;
            }
            // Eight independent sums: one dependent chain is the whole cost
            let mut d = [0.0f32; 8];
            let (rf, cd) = (&self.mono_ref[..x], &self.mono_cand[c..c + x]);
            for (a, b) in rf.chunks_exact(8).zip(cd.chunks_exact(8)) {
                for j in 0..8 {
                    d[j] += a[j] * b[j];
                }
            }
            let dot = ((d[0] + d[1]) + (d[2] + d[3])) + ((d[4] + d[5]) + (d[6] + d[7]));
            let score = dot / (energy.max(0.0).sqrt() + 1e-6);
            if score > best {
                best = score;
                best_at = c;
            }
        }
        lo + best_at as u64
    }

    /// A grain ended: play on if kept up with, else jump to the newest audio.
    fn decide(&mut self) {
        let natural = if self.streaming { self.read } else { self.cur_start + self.grain };
        let lag_max = self.grain + self.xfade + self.search;
        if self.write - natural <= lag_max {
            self.streaming = true;
            self.read = natural;
            self.left = self.grain;
            return;
        }
        // What the old grain would have played next fades out under the new
        for n in 0..self.xfade as usize {
            let (l, r) = if self.streaming {
                self.at(natural + n as u64)
            } else {
                (self.cur_l[self.grain as usize + n], self.cur_r[self.grain as usize + n])
            };
            self.tail_l[n] = l;
            self.tail_r[n] = r;
        }
        let c = self.best_landing(self.write - (self.grain + self.xfade));
        self.copy_out(c, 0, (self.grain + self.xfade) as usize);
        self.cur_start = c;
        self.k = 0;
        self.streaming = false;
        self.fading = true;
        self.fade_k = 0;
        self.jumps += 1;
    }

    /// Up to `frames` stereo frames onto `out` (interleaved); fewer when the
    /// core has not made them yet. Returns how many.
    pub fn pull(&mut self, frames: usize, out: &mut Vec<f32>) -> usize {
        if !self.started {
            if self.write == 0 {
                return 0;
            }
            self.start();
        }
        if self.streaming {
            let lag = self.write - self.read;
            if lag > CAP - self.grain {
                self.start(); // the ring overran an unpulled stream
            } else if lag > self.grain + self.xfade + self.search {
                // Falling behind: copy the rest of this grain out before the
                // ring overruns it.
                let done = self.grain - self.left;
                self.copy_out(self.read, done as usize, (self.left + self.xfade) as usize);
                self.cur_start = self.read - done;
                self.k = done;
                self.streaming = false;
            }
        }
        let mut n = 0;
        while n < frames {
            if (self.streaming && self.left == 0) || (!self.streaming && self.k == self.grain) {
                self.decide();
            }
            let (il, ir) = if self.streaming {
                if self.read >= self.write {
                    break;
                }
                let v = self.at(self.read);
                self.read += 1;
                self.left -= 1;
                v
            } else {
                let v = (self.cur_l[self.k as usize], self.cur_r[self.k as usize]);
                self.k += 1;
                v
            };
            if self.fading {
                let f = self.fade_k as usize;
                let w = self.fade_in[f];
                out.push(self.tail_l[f] + (il - self.tail_l[f]) * w);
                out.push(self.tail_r[f] + (ir - self.tail_r[f]) * w);
                self.fade_k += 1;
                self.fading = self.fade_k < self.xfade;
            } else {
                out.push(il);
                out.push(ir);
            }
            n += 1;
        }
        n
    }
}

/// What fast forward plays: the skim's grains at up to 2x, pitch kept
/// (varstretch.rs), so twice as much of the game is heard. 2x while the
/// skimmer is LAG_HIGH_MS or more behind the core, 1x at LAG_LOW_MS or
/// less (both under a grain, so 1x-2x streams), so a core slower than 2x
/// does not run it dry.
pub struct FfSound {
    sk: Skimmer,
    vs: VarStretch,
    low: f64,
    high: f64,
    grains: Vec<f32>,
}

const LAG_LOW_MS: isize = 30;
const LAG_HIGH_MS: isize = 90;

impl FfSound {
    pub fn new(rate: isize) -> Self {
        FfSound {
            sk: Skimmer::new(rate),
            vs: VarStretch::new(),
            low: (rate * LAG_LOW_MS / 1000) as f64,
            high: (rate * LAG_HIGH_MS / 1000) as f64,
            grains: Vec::new(),
        }
    }

    /// Forget what was playing: the next pull starts at the newest audio.
    pub fn reset(&mut self) {
        self.sk.reset();
        self.vs.reset();
    }

    pub fn push_f32(&mut self, data: &[f32]) {
        self.sk.push_f32(data)
    }

    pub fn push_s16(&mut self, data: &[i16]) {
        self.sk.push_s16(data)
    }

    /// Up to `frames` stereo frames onto `out` (interleaved); fewer when the
    /// core has not made them yet. Returns how many.
    pub fn pull(&mut self, frames: usize, out: &mut Vec<f32>) -> usize {
        let mut n = 0;
        while n < frames {
            if self.vs.available() == 0 {
                let need = self.vs.need();
                if need > 0 {
                    self.grains.clear();
                    let got = self.sk.pull(need, &mut self.grains);
                    self.vs.push_f32(&self.grains);
                    if got < need {
                        break;
                    }
                }
                self.vs.step(1.0 + (self.sk.lag() as f64 - self.low) / (self.high - self.low));
            }
            n += self.vs.take(frames - n, out);
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(t: u64) -> f32 {
        ((t as f64 * 2.0 * core::f64::consts::PI * 440.0 / 32768.0).sin() * 1000.0) as f32
    }

    /// Kept up with, the output is the input exactly, with no jump.
    #[test]
    fn realtime_is_transparent() {
        let mut s = Skimmer::new(32768);
        let mut out = Vec::new();
        let mut t = 0u64;
        for _ in 0..200 {
            for _ in 0..128 {
                s.push(tone(t), -tone(t));
                t += 1;
            }
            s.pull(128, &mut out);
        }
        assert_eq!(s.jumps, 0);
        assert_eq!(out.len(), 200 * 128 * 2);
        for (i, f) in out.chunks_exact(2).enumerate() {
            assert_eq!(f[0], tone(i as u64));
            assert_eq!(f[1], -tone(i as u64));
        }
    }

    /// Faster than realtime (10x up to past a ring a grain): one jump a grain,
    /// each landing a grain and a join behind the newest audio, every pull
    /// filled, and a steady tone comes out without a step (the search lines
    /// the join up).
    #[test]
    fn fast_forward_joins_cleanly() {
        for speed in [10u64, 60, 200] {
            let mut s = Skimmer::new(32768);
            let mut out = Vec::new();
            let mut t = 0u64;
            let mut pulled = 0usize;
            for _ in 0..1000 {
                for _ in 0..128 * speed {
                    s.push(tone(t), tone(t));
                    t += 1;
                }
                let jumps = s.jumps;
                pulled += s.pull(128, &mut out);
                if s.jumps != jumps {
                    let lag = s.write - s.cur_start;
                    assert!(lag >= s.grain + s.xfade && lag <= s.grain + s.xfade + s.search, "{speed}x: {lag}");
                }
            }
            assert_eq!(pulled, 1000 * 128, "{speed}x");
            let per_s = s.jumps as f64 / (pulled as f64 / 32768.0);
            let grains = 32768.0 / s.grain as f64;
            assert!((per_s - grains).abs() < grains * 0.1, "{speed}x: {per_s} jumps/s");
            let left: Vec<f32> = out.chunks_exact(2).map(|f| f[0]).collect();
            let worst = left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
            // the tone's own steepest step is 1000 * 2π * 440 / 32768 ≈ 84
            assert!(worst < 90.0, "{speed}x: a step of {worst}");
        }
    }

    /// Starved (the core slower than realtime), it plays what there is, in
    /// order, and waits rather than repeating or inventing frames.
    #[test]
    fn starved_plays_everything_once() {
        let mut s = Skimmer::new(32768);
        let mut out = Vec::new();
        let mut t = 0u64;
        for _ in 0..100 {
            for _ in 0..64 {
                s.push(t as f32, 0.0);
                t += 1;
            }
            s.pull(128, &mut out);
        }
        let got: Vec<f32> = out.chunks_exact(2).map(|f| f[0]).collect();
        assert_eq!(got.len(), 6400);
        assert!(got.iter().enumerate().all(|(i, &v)| v == i as f32));
    }

    /// From realtime into fast forward and back: no step on a steady tone at
    /// either change, and back at 1x it stops jumping.
    #[test]
    fn speed_changes_are_smooth() {
        let mut s = Skimmer::new(32768);
        let mut out = Vec::new();
        let mut t = 0u64;
        for speed in [1u64, 20, 1] {
            let jumps = s.jumps;
            for _ in 0..600 {
                for _ in 0..128 * speed {
                    s.push(tone(t), tone(t));
                    t += 1;
                }
                s.pull(128, &mut out);
            }
            if speed == 1 && t > 600 * 128 {
                assert!(s.jumps - jumps <= 1, "settles back to streaming");
            }
        }
        let left: Vec<f32> = out.chunks_exact(2).map(|f| f[0]).collect();
        let worst = left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
        assert!(worst < 90.0, "a step of {worst}");
    }

    /// FfSound at a steady speed: after a startup, every realtime pull is
    /// filled (1.5x included, which a fixed 2x would run dry), and a steady
    /// tone comes out without a step.
    #[test]
    fn ff_sound_keeps_up() {
        for speed in [1.5f64, 3.0, 30.0] {
            let mut f = FfSound::new(32768);
            let mut out = Vec::new();
            let (mut t, mut made) = (0u64, 0.0f64);
            for i in 0..2000 {
                made += 128.0 * speed;
                while (t as f64) < made {
                    f.sk.push(tone(t), tone(t));
                    t += 1;
                }
                let got = f.pull(128, &mut out);
                assert!(i < 50 || got == 128, "{speed}x: pull {i} got {got}");
            }
            let left: Vec<f32> = out.chunks_exact(2).map(|f| f[0]).collect();
            let worst = left.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
            assert!(worst < 120.0, "{speed}x: a step of {worst}");
        }
    }
}
