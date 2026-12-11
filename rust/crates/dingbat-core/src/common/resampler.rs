//! Port of `src/dingbat/common/resampler.nim`: cubic interpolation resampler.

use core::ops::{Add, Mul, Sub};

#[derive(Clone, Default, Debug)]
pub struct Resampler<T> {
    pub data: [T; 4],
    pub ratio: f32,
    pub mu: f32,
    pub output: Vec<T>,
}

impl<T: Default> Resampler<T> {
    /// A resampler at ratio 1 (the Default has ratio 0).
    pub fn new() -> Self {
        Resampler { data: Default::default(), ratio: 1.0, mu: 0.0, output: Vec::new() }
    }
}

impl<T> Resampler<T>
where
    T: Copy + Default + Add<Output = T> + Sub<Output = T> + Mul<f32, Output = T>,
{
    pub fn set_freqs(&mut self, input_freq: isize, output_freq: isize) {
        self.ratio = (input_freq as f64 / output_freq as f64) as f32;
    }

    pub fn reset(&mut self, input_freq: isize, output_freq: isize) {
        self.set_freqs(input_freq, output_freq);
        self.mu = 0.0;
        self.data = [T::default(); 4];
        self.output.clear();
    }

    pub fn write(&mut self, sample: T) {
        self.data[0] = self.data[1];
        self.data[1] = self.data[2];
        self.data[2] = self.data[3];
        self.data[3] = sample;
        while self.mu <= 1.0 {
            let a = self.data[3] - self.data[2] - self.data[0] + self.data[1];
            let b = self.data[0] - self.data[1] - a;
            let c = self.data[2] - self.data[0];
            let d = self.data[1];
            self.output.push(a * self.mu * self.mu * self.mu + b * self.mu * self.mu + c * self.mu + d);
            self.mu += self.ratio;
        }
        self.mu -= 1.0;
    }
}
