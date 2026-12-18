//! WSOLA time compression at a ratio from 1 to 2 that may change every step.
//!
//! Fast forward's sound (skim.rs FfSound) plays its grains up to twice
//! as fast, pitch kept, easing toward 1x as the skimmer's backlog runs low,
//! so a game running slower than 2x never runs it dry. As timestretch.rs,
//! whose ratio is fixed at 2, but the analysis hop is ratio x HS with its
//! fraction carried. At ratio 1 the search's best match is the input's own
//! continuation, so the output is the input. Presentation-only.

const HS: u64 = 128; // synthesis hop: output frames a step
const FRAME: u64 = HS * 2; // segment: 50% overlap, periodic Hann (unity COLA)
const OVL: u64 = FRAME - HS;
const SEARCH: u64 = 64; // similarity search radius, +- frames
const CAP: u64 = 4096;
const MASK: u64 = CAP - 1;

#[derive(Clone, Debug)]
pub struct VarStretch {
    l: Vec<f32>,
    r: Vec<f32>,
    write: u64,
    an: f64, // the nominal analysis position: the grid the search moves around
    prev_grab: u64,
    started: bool,
    acc_l: [f32; FRAME as usize],
    acc_r: [f32; FRAME as usize],
    out: Vec<f32>, // interleaved, from out_head
    out_head: usize,
    win: [f32; FRAME as usize],
    mono_ref: [f32; OVL as usize],
    mono_cand: [f32; (2 * SEARCH + OVL) as usize],
}

impl Default for VarStretch {
    fn default() -> Self {
        Self::new()
    }
}

impl VarStretch {
    pub fn new() -> Self {
        let mut win = [0.0f32; FRAME as usize];
        for (n, w) in win.iter_mut().enumerate() {
            *w = (0.5 - 0.5 * (2.0 * core::f64::consts::PI * n as f64 / FRAME as f64).cos()) as f32;
        }
        VarStretch {
            l: vec![0.0; CAP as usize],
            r: vec![0.0; CAP as usize],
            write: 0,
            an: 0.0,
            prev_grab: 0,
            started: false,
            acc_l: [0.0; FRAME as usize],
            acc_r: [0.0; FRAME as usize],
            out: Vec::new(),
            out_head: 0,
            win,
            mono_ref: [0.0; OVL as usize],
            mono_cand: [0.0; (2 * SEARCH + OVL) as usize],
        }
    }

    pub fn reset(&mut self) {
        *self = VarStretch { win: self.win, ..Self::new() };
    }

    pub fn push_f32(&mut self, data: &[f32]) {
        for f in data.chunks_exact(2) {
            let i = (self.write & MASK) as usize;
            self.l[i] = f[0];
            self.r[i] = f[1];
            self.write += 1;
        }
    }

    /// Input frames still wanted before the next step can run.
    pub fn need(&self) -> usize {
        (self.an as u64 + SEARCH + FRAME).saturating_sub(self.write) as usize
    }

    /// Output frames ready.
    pub fn available(&self) -> usize {
        (self.out.len() - self.out_head) / 2
    }

    #[inline]
    fn mono(&self, pos: u64) -> f32 {
        let i = (pos & MASK) as usize;
        self.l[i] + self.r[i]
    }

    /// The offset from `nominal`, within +-SEARCH, whose segment best
    /// continues the last one (normalised correlation over the overlap).
    fn best_offset(&mut self, nominal: u64) -> i64 {
        if !self.started {
            return 0;
        }
        let lo = -(SEARCH.min(nominal) as i64);
        let span = (SEARCH as i64 - lo) as usize;
        for n in 0..OVL {
            self.mono_ref[n as usize] = self.mono(self.prev_grab + HS + n);
        }
        let base = (nominal as i64 + lo) as u64;
        for n in 0..span + OVL as usize {
            self.mono_cand[n] = self.mono(base + n as u64);
        }
        let x = OVL as usize;
        let mut energy: f32 = self.mono_cand[..x].iter().map(|v| v * v).sum();
        let (mut best, mut best_d) = (f32::MIN, 0i64);
        for c in 0..=span {
            if c > 0 {
                let (gone, come) = (self.mono_cand[c - 1], self.mono_cand[c + x - 1]);
                energy += come * come - gone * gone;
            }
            let mut d = [0.0f32; 8];
            for (a, b) in self.mono_ref.chunks_exact(8).zip(self.mono_cand[c..c + x].chunks_exact(8)) {
                for j in 0..8 {
                    d[j] += a[j] * b[j];
                }
            }
            let dot = ((d[0] + d[1]) + (d[2] + d[3])) + ((d[4] + d[5]) + (d[6] + d[7]));
            let score = dot / (energy.max(0.0).sqrt() + 1e-6);
            if score > best {
                best = score;
                best_d = lo + c as i64;
            }
        }
        best_d
    }

    /// One step at `ratio` (clamped to 1..2): HS frames out, ratio x HS in.
    /// Call only when need() is 0.
    pub fn step(&mut self, ratio: f64) {
        let nominal = self.an as u64;
        let grab = (nominal as i64 + self.best_offset(nominal)) as u64;
        for n in 0..FRAME as usize {
            let i = ((grab + n as u64) & MASK) as usize;
            self.acc_l[n] += self.l[i] * self.win[n];
            self.acc_r[n] += self.r[i] * self.win[n];
        }
        if self.out_head == self.out.len() {
            self.out.clear();
            self.out_head = 0;
        }
        for n in 0..HS as usize {
            self.out.push(self.acc_l[n]);
            self.out.push(self.acc_r[n]);
        }
        self.acc_l.copy_within(HS as usize.., 0);
        self.acc_r.copy_within(HS as usize.., 0);
        self.acc_l[OVL as usize..].fill(0.0);
        self.acc_r[OVL as usize..].fill(0.0);
        self.prev_grab = grab;
        self.started = true;
        self.an += ratio.clamp(1.0, 2.0) * HS as f64;
    }

    /// Up to `frames` ready frames onto `out`; returns how many.
    pub fn take(&mut self, frames: usize, out: &mut Vec<f32>) -> usize {
        let n = frames.min(self.available());
        out.extend_from_slice(&self.out[self.out_head..self.out_head + 2 * n]);
        self.out_head += 2 * n;
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(t: u64) -> f32 {
        ((t as f64 * 2.0 * core::f64::consts::PI * 440.0 / 32768.0).sin() * 1000.0) as f32
    }

    /// Runs `ratio(step)` for `steps` steps over a tone; returns (output,
    /// input frames consumed).
    fn run(steps: usize, ratio: impl Fn(usize) -> f64) -> (Vec<f32>, u64) {
        let mut v = VarStretch::new();
        let mut out = Vec::new();
        let mut t = 0u64;
        for s in 0..steps {
            while v.need() > 0 {
                v.push_f32(&[tone(t), tone(t)]);
                t += 1;
            }
            v.step(ratio(s));
            v.take(HS as usize, &mut out);
        }
        (out.chunks_exact(2).map(|f| f[0]).collect(), v.an as u64)
    }

    /// At ratio 1 the output is the input, one segment late (the first half
    /// window ramps in).
    #[test]
    fn ratio_one_is_the_input() {
        let (out, _) = run(400, |_| 1.0);
        for (i, &v) in out.iter().enumerate().skip(HS as usize) {
            assert!((v - tone(i as u64)).abs() < 0.05, "frame {i}: {v} vs {}", tone(i as u64));
        }
    }

    /// Any ratio in 1..2, steady or sweeping: input consumed at that ratio,
    /// and the tone comes out without a step.
    #[test]
    fn ratios_consume_and_stay_smooth() {
        for (name, f) in [
            ("2", Box::new(|_| 2.0) as Box<dyn Fn(usize) -> f64>),
            ("1.5", Box::new(|_| 1.5)),
            ("sweep", Box::new(|s| 1.0 + (s as f64 / 50.0).sin().abs())),
        ] {
            let (out, consumed) = run(2000, &f);
            let want: f64 = (0..2000).map(|s| f(s).clamp(1.0, 2.0) * HS as f64).sum();
            assert!((consumed as f64 - want).abs() < HS as f64 * 2.0, "{name}: {consumed} vs {want}");
            let worst = out.windows(2).skip(HS as usize).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
            assert!(worst < 90.0, "{name}: a step of {worst}");
        }
    }
}
