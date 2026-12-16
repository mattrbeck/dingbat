//! A seeded xoroshiro128+ generator, as Nim's std/random seeds and draws
//! from one: what a seed generates is fixed.

pub struct Rand {
    a0: u64,
    a1: u64,
}

impl Rand {
    /// Seed 0 is a fixed point, so it stands for i32::MAX.
    pub fn new(seed: i64) -> Rand {
        let mut r = Rand::jumped(seed);
        r.next();
        r
    }

    /// `new` without its first draw (nds_2d_test draws its scenes so).
    pub fn jumped(seed: i64) -> Rand {
        let seed = if seed != 0 { seed } else { i32::MAX as i64 };
        let mut r = Rand { a0: (seed >> 16) as u64, a1: (seed & 0xffff) as u64 };
        // the generator's jump: 2^64 draws ahead
        const JUMP: [u64; 2] = [0xbeac0467eba5facb, 0xd86b048b86aa9922];
        let (mut s0, mut s1) = (0u64, 0u64);
        for j in JUMP {
            for b in 0..64 {
                if j & (1u64 << b) != 0 {
                    s0 ^= r.a0;
                    s1 ^= r.a1;
                }
                r.next();
            }
        }
        r.a0 = s0;
        r.a1 = s1;
        r
    }

    pub fn next(&mut self) -> u64 {
        let s0 = self.a0;
        let s1 = self.a1 ^ s0;
        let result = s0.wrapping_add(self.a1);
        self.a0 = s0.rotate_left(55) ^ s1 ^ (s1 << 14);
        self.a1 = s1.rotate_left(36);
        result
    }

    /// A value in 0..=max.
    pub fn rand_u64(&mut self, max: u64) -> u64 {
        if max == 0 {
            return 0;
        }
        if max == u64::MAX {
            return self.next();
        }
        let mut iters = 0;
        loop {
            let x = self.next();
            // drawn again past the last whole multiple of max (mod bias)
            if x <= u64::MAX - (u64::MAX % max) || iters > 20 {
                return x % (max + 1);
            }
            iters += 1;
        }
    }

    /// A value in 0..=max.
    pub fn rand(&mut self, max: isize) -> isize {
        self.rand_u64(max as u64) as isize
    }

    /// A value in a..=b.
    pub fn rand_range(&mut self, a: isize, b: isize) -> isize {
        assert!(a <= b);
        self.rand_u64((b as u64).wrapping_sub(a as u64)).wrapping_add(a as u64) as isize
    }

    pub fn shuffle<T>(&mut self, x: &mut [T]) {
        for i in (1..x.len()).rev() {
            let j = self.rand(i as isize);
            x.swap(i, j as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    // The sequences the programs' own copies drew before they shared this one.
    #[test]
    fn seeded() {
        let mut r = super::Rand::new(42);
        let got: Vec<isize> = (0..6).map(|_| r.rand(1000)).collect();
        assert_eq!(got, [842, 929, 376, 630, 1000, 721]);
        let mut r = super::Rand::new(-7);
        assert_eq!((r.next(), r.next()), (0x9a545fa6ebc441e0, 0xe174ad55e32dc159));
    }
}
