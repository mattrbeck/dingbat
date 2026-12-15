//! Port of `src/dingbat/common/timestretch.nim`: WSOLA 2:1 time compression
//! for pitch-preserving fast-forward.
//!
//! Both APUs pace emulation off the output sample count, so at 2x they must
//! emit exactly half as many frames. That holds by construction: the analysis
//! pointer advances on a fixed grid of HA input frames per step and each step
//! emits HS = HA/2; the similarity search only picks which segment to grab
//! within a bounded window and never moves the grid. Callers push every input
//! frame and pull exactly half as many; the output FIFO absorbs the HS-frame
//! chunking, and the only transient is a ~4 ms warm-up at turbo-on where
//! pull() returns silence. Reset when turbo toggles on. Frames are stereo
//! float32 (mono callers pass R = L). Presentation-only: never on the
//! bit-exact 1x path, never serialised.
//!

pub const HS: isize = 128; // synthesis hop: output frames per step
pub const HA: isize = HS * 2; // analysis hop: input frames per step (2x)
pub const FRAME: isize = HS * 2; // segment length: 50% overlap, periodic Hann (unity COLA)
pub const OVL: isize = FRAME - HS;
pub const SEARCH: isize = 64; // similarity search radius, +- frames (~2 ms at 32768 Hz)
pub const CAP: isize = 2048;
pub const CAPMASK: isize = CAP - 1;

#[derive(Clone, Debug)]
pub struct TimeStretch {
    // The CAP-frame rings (8 KiB each).
    pub in_l: Vec<f32>,
    pub in_r: Vec<f32>,
    pub write_pos: isize,
    pub an_nominal: isize,
    pub prev_grab: isize,
    pub started: bool,
    pub acc_l: [f32; FRAME as usize],
    pub acc_r: [f32; FRAME as usize],
    pub out_l: Vec<f32>,
    pub out_r: Vec<f32>,
    pub out_head: isize,
    pub win: [f32; FRAME as usize],
    pub mono_ref: [f32; OVL as usize],
    pub mono_cand: [f32; (2 * SEARCH + OVL) as usize],
}

impl Default for TimeStretch {
    fn default() -> Self {
        TimeStretch {
            in_l: vec![0.0f32; CAP as usize],
            in_r: vec![0.0f32; CAP as usize],
            write_pos: 0,
            an_nominal: 0,
            prev_grab: 0,
            started: false,
            acc_l: [0.0f32; FRAME as usize],
            acc_r: [0.0f32; FRAME as usize],
            out_l: Vec::new(),
            out_r: Vec::new(),
            out_head: 0,
            win: [0.0f32; FRAME as usize],
            mono_ref: [0.0f32; OVL as usize],
            mono_cand: [0.0f32; (2 * SEARCH + OVL) as usize],
        }
    }
}

impl TimeStretch {
    /// A stretcher with its window built (the Default's window is zero).
    pub fn new() -> Self {
        let mut result = TimeStretch::default();
        for n in 0..FRAME {
            // Nim: `0.5'f32 - 0.5'f32 * cos(2.0'f32 * PI * float32(n) / float32(FRAME))`
            // is float64 throughout (PI is float64), stored as float32.
            result.win[n as usize] = (0.5f32 as f64
                - 0.5f32 as f64
                    * (2.0f32 as f64 * core::f64::consts::PI * (n as f32) as f64 / (FRAME as f32) as f64).cos())
                as f32;
        }
        result
    }
}

impl TimeStretch {
    pub fn reset(&mut self) {
        self.write_pos = 0;
        self.an_nominal = 0;
        self.prev_grab = 0;
        self.started = false;
        for i in 0..FRAME as usize {
            self.acc_l[i] = 0.0f32;
            self.acc_r[i] = 0.0f32;
        }
        self.out_l.clear();
        self.out_r.clear();
        self.out_head = 0;
    }

    #[inline]
    pub fn push(&mut self, l: f32, r: f32) {
        let idx = (self.write_pos & CAPMASK) as usize;
        self.in_l[idx] = l;
        self.in_r[idx] = r;
        self.write_pos += 1;
    }

    #[inline]
    pub fn can_produce(&self) -> bool {
        self.write_pos >= self.an_nominal + SEARCH + FRAME
    }

    pub fn best_offset(&mut self) -> isize {
        if !self.started {
            return 0;
        }
        let ref_base = self.prev_grab + HS;
        let mut d: isize = 0;
        let mut best = -1e30f32;
        let mut lo = -SEARCH;
        if self.an_nominal + lo < 0 {
            lo = -self.an_nominal;
        }
        for n in 0..OVL {
            let i = ((ref_base + n) & CAPMASK) as usize;
            self.mono_ref[n as usize] = self.in_l[i] + self.in_r[i];
        }
        for n in 0..SEARCH - lo + OVL {
            let i = ((self.an_nominal + lo + n) & CAPMASK) as usize;
            self.mono_cand[n as usize] = self.in_l[i] + self.in_r[i];
        }
        // The window's energy slides one sample per candidate and the dot
        // product runs eight independent sums: one chain of dependent adds was
        // the whole cost of the search (-76 % native). The scores round
        // differently, so a near-tie could pick another offset; on 70 s of
        // FireRed audio every output bit was the same.
        let mut energy = 0.0f32;
        for n in 0..OVL as usize {
            energy += self.mono_cand[n] * self.mono_cand[n];
        }
        for cand in lo..=SEARCH {
            let cbase = (cand - lo) as usize;
            if cbase > 0 {
                let gone = self.mono_cand[cbase - 1];
                let come = self.mono_cand[cbase + OVL as usize - 1];
                energy += come * come - gone * gone;
            }
            let (mut d0, mut d1, mut d2, mut d3) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let (mut d4, mut d5, mut d6, mut d7) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            let mut n = 0usize;
            while n < OVL as usize {
                d0 += self.mono_ref[n] * self.mono_cand[cbase + n];
                d1 += self.mono_ref[n + 1] * self.mono_cand[cbase + n + 1];
                d2 += self.mono_ref[n + 2] * self.mono_cand[cbase + n + 2];
                d3 += self.mono_ref[n + 3] * self.mono_cand[cbase + n + 3];
                d4 += self.mono_ref[n + 4] * self.mono_cand[cbase + n + 4];
                d5 += self.mono_ref[n + 5] * self.mono_cand[cbase + n + 5];
                d6 += self.mono_ref[n + 6] * self.mono_cand[cbase + n + 6];
                d7 += self.mono_ref[n + 7] * self.mono_cand[cbase + n + 7];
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
        let grab = self.an_nominal + d;
        for n in 0..FRAME as usize {
            let s_idx = ((grab + n as isize) & CAPMASK) as usize;
            let w = self.win[n];
            self.acc_l[n] += self.in_l[s_idx] * w;
            self.acc_r[n] += self.in_r[s_idx] * w;
        }
        for n in 0..HS as usize {
            self.out_l.push(self.acc_l[n]);
            self.out_r.push(self.acc_r[n]);
        }
        for n in 0..(FRAME - HS) as usize {
            self.acc_l[n] = self.acc_l[n + HS as usize];
            self.acc_r[n] = self.acc_r[n + HS as usize];
        }
        for n in (FRAME - HS) as usize..FRAME as usize {
            self.acc_l[n] = 0.0f32;
            self.acc_r[n] = 0.0f32;
        }
        self.prev_grab = grab;
        self.started = true;
        self.an_nominal += HA;
    }

    #[inline]
    pub fn available(&self) -> isize {
        self.out_l.len() as isize - self.out_head
    }

    #[inline]
    pub fn pull(&mut self) -> (f32, f32) {
        let result;
        while self.out_head >= self.out_l.len() as isize && self.can_produce() {
            self.produce_step();
        }
        if self.out_head < self.out_l.len() as isize {
            result = (self.out_l[self.out_head as usize], self.out_r[self.out_head as usize]);
            self.out_head += 1;
            if self.out_head >= self.out_l.len() as isize {
                self.out_l.clear();
                self.out_r.clear();
                self.out_head = 0;
            }
        } else {
            result = (0.0f32, 0.0f32);
        }
        result
    }
}
