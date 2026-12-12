//! zippy/adler32.nim's value: zlib's Adler-32.

// PORT: zippy's scalar loop runs at a third of the speed of the NEON path
// it takes on arm64. This keeps 16 lane sums per NMAX chunk, which the
// compiler vectorizes; the result is the same number.
pub fn adler32(src: &[u8]) -> u32 {
    // See https://github.com/madler/zlib/blob/master/adler32.c

    const NMAX: usize = 5552;

    let mut s1: u32 = 1;
    let mut s2: u32 = 0;

    for chunk in src.chunks(NMAX) {
        let mut blocks = chunk.chunks_exact(16);
        let n = (chunk.len() / 16 * 16) as u64;
        // a: each lane's byte sum; c: the sum of a before each block.
        let mut a = [0u32; 16];
        let mut c = [0u32; 16];
        for blk in &mut blocks {
            for i in 0..16 {
                c[i] += a[i];
                a[i] += blk[i] as u32;
            }
        }
        let mut s2w = s2 as u64 + n * s1 as u64;
        for i in 0..16 {
            s1 += a[i];
            s2w += 16 * (c[i] as u64 + a[i] as u64) - i as u64 * a[i] as u64;
        }
        s2 = (s2w % 65521) as u32;

        for &x in blocks.remainder() {
            s1 += x as u32;
            s2 += s1;
        }

        s1 %= 65521;
        s2 %= 65521;
    }

    (s2 << 16) | s1
}
