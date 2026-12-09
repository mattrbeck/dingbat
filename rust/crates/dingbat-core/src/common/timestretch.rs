//! Port of `src/dingbat/common/timestretch.nim`: WSOLA 2:1 time compression
//! for pitch-preserving fast-forward. See the Nim file for the design notes.
//!
//! PORT: the procs are methods (Nim calls them with method syntax, and
//! `reset` would clash with Resampler's); camelCase procs are snake_case.

pub const HS: isize = 128;
pub const HA: isize = HS * 2;
pub const FRAME: isize = HS * 2;
pub const OVL: isize = FRAME - HS;
pub const SEARCH: isize = 64;
pub const CAP: isize = 2048;
pub const CAPMASK: isize = CAP - 1;

#[derive(Clone, Debug)]
pub struct TimeStretch {
    // PORT: the CAP-frame rings are Vecs of length CAP (8 KiB each).
    pub inL: Vec<f32>,
    pub inR: Vec<f32>,
    pub writePos: isize,
    pub anNominal: isize,
    pub prevGrab: isize,
    pub started: bool,
    pub accL: [f32; FRAME as usize],
    pub accR: [f32; FRAME as usize],
    pub outL: Vec<f32>,
    pub outR: Vec<f32>,
    pub outHead: isize,
    pub win: [f32; FRAME as usize],
    pub monoRef: [f32; OVL as usize],
    pub monoCand: [f32; (2 * SEARCH + OVL) as usize],
}

impl Default for TimeStretch {
    fn default() -> Self {
        TimeStretch {
            inL: vec![0.0f32; CAP as usize],
            inR: vec![0.0f32; CAP as usize],
            writePos: 0,
            anNominal: 0,
            prevGrab: 0,
            started: false,
            accL: [0.0f32; FRAME as usize],
            accR: [0.0f32; FRAME as usize],
            outL: Vec::new(),
            outR: Vec::new(),
            outHead: 0,
            win: [0.0f32; FRAME as usize],
            monoRef: [0.0f32; OVL as usize],
            monoCand: [0.0f32; (2 * SEARCH + OVL) as usize],
        }
    }
}

pub fn new_time_stretch() -> TimeStretch {
    let mut result = TimeStretch::default();
    for n in 0..FRAME {
        // Nim: `0.5'f32 - 0.5'f32 * cos(2.0'f32 * PI * float32(n) / float32(FRAME))`
        // is float64 throughout (PI is float64), stored as float32.
        result.win[n as usize] = (0.5f32 as f64
            - 0.5f32 as f64
                * (2.0f32 as f64 * core::f64::consts::PI * (n as f32) as f64 / (FRAME as f32) as f64)
                    .cos()) as f32;
    }
    result
}

impl TimeStretch {
    pub fn reset(&mut self) {
        self.writePos = 0;
        self.anNominal = 0;
        self.prevGrab = 0;
        self.started = false;
        for i in 0..FRAME as usize {
            self.accL[i] = 0.0f32;
            self.accR[i] = 0.0f32;
        }
        self.outL.clear();
        self.outR.clear();
        self.outHead = 0;
    }

    #[inline]
    pub fn push(&mut self, l: f32, r: f32) {
        let idx = (self.writePos & CAPMASK) as usize;
        self.inL[idx] = l;
        self.inR[idx] = r;
        self.writePos += 1;
    }

    #[inline]
    pub fn can_produce(&self) -> bool {
        self.writePos >= self.anNominal + SEARCH + FRAME
    }

    pub fn best_offset(&mut self) -> isize {
        if !self.started {
            return 0;
        }
        let refBase = self.prevGrab + HS;
        let mut d: isize = 0;
        let mut best = -1e30f32;
        let mut lo = -SEARCH;
        if self.anNominal + lo < 0 {
            lo = -self.anNominal;
        }
        for n in 0..OVL {
            let i = ((refBase + n) & CAPMASK) as usize;
            self.monoRef[n as usize] = self.inL[i] + self.inR[i];
        }
        for n in 0..SEARCH - lo + OVL {
            let i = ((self.anNominal + lo + n) & CAPMASK) as usize;
            self.monoCand[n as usize] = self.inL[i] + self.inR[i];
        }
        let mut energy = 0.0f32;
        for n in 0..OVL as usize {
            energy += self.monoCand[n] * self.monoCand[n];
        }
        for cand in lo..=SEARCH {
            let cbase = (cand - lo) as usize;
            if cbase > 0 {
                let gone = self.monoCand[cbase - 1];
                let come = self.monoCand[cbase + OVL as usize - 1];
                energy += come * come - gone * gone;
            }
            let (mut d0, mut d1, mut d2, mut d3) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let (mut d4, mut d5, mut d6, mut d7) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let mut n = 0usize;
            while n < OVL as usize {
                d0 += self.monoRef[n] * self.monoCand[cbase + n];
                d1 += self.monoRef[n + 1] * self.monoCand[cbase + n + 1];
                d2 += self.monoRef[n + 2] * self.monoCand[cbase + n + 2];
                d3 += self.monoRef[n + 3] * self.monoCand[cbase + n + 3];
                d4 += self.monoRef[n + 4] * self.monoCand[cbase + n + 4];
                d5 += self.monoRef[n + 5] * self.monoCand[cbase + n + 5];
                d6 += self.monoRef[n + 6] * self.monoCand[cbase + n + 6];
                d7 += self.monoRef[n + 7] * self.monoCand[cbase + n + 7];
                n += 8;
            }
            let dot = ((d0 + d1) + (d2 + d3)) + ((d4 + d5) + (d6 + d7));
            let score = dot / (energy.max(0.0f32).sqrt() + 1e-6f32);
            if score > best {
                best = score;
                d = cand;
            }
        }
        d
    }

    pub fn produce_step(&mut self) {
        let d = self.best_offset();
        let grab = self.anNominal + d;
        for n in 0..FRAME as usize {
            let sIdx = ((grab + n as isize) & CAPMASK) as usize;
            let w = self.win[n];
            self.accL[n] += self.inL[sIdx] * w;
            self.accR[n] += self.inR[sIdx] * w;
        }
        for n in 0..HS as usize {
            self.outL.push(self.accL[n]);
            self.outR.push(self.accR[n]);
        }
        for n in 0..(FRAME - HS) as usize {
            self.accL[n] = self.accL[n + HS as usize];
            self.accR[n] = self.accR[n + HS as usize];
        }
        for n in (FRAME - HS) as usize..FRAME as usize {
            self.accL[n] = 0.0f32;
            self.accR[n] = 0.0f32;
        }
        self.prevGrab = grab;
        self.started = true;
        self.anNominal += HA;
    }

    #[inline]
    pub fn available(&self) -> isize {
        self.outL.len() as isize - self.outHead
    }

    #[inline]
    pub fn pull(&mut self) -> (f32, f32) {
        let result;
        while self.outHead >= self.outL.len() as isize && self.can_produce() {
            self.produce_step();
        }
        if self.outHead < self.outL.len() as isize {
            result = (self.outL[self.outHead as usize], self.outR[self.outHead as usize]);
            self.outHead += 1;
            if self.outHead >= self.outL.len() as isize {
                self.outL.clear();
                self.outR.clear();
                self.outHead = 0;
            }
        } else {
            result = (0.0f32, 0.0f32);
        }
        result
    }
}
