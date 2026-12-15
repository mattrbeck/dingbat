//! Port of src/dingbat/nds/hle_bios.nim.
//!
//! Nim's `[B]` procs take `n: &mut Nds` (`cpu.` -> `B::cpu(n).`) when
//! they reach the bus, `<B>(cpu)` when they only test `armv5(B)`, and `cpu`
//! alone otherwise (see arm/cpu.rs).
//!
//! The DS runs without Nintendo's BIOS dumps. Two halves: a synthesized image
//! per CPU (ARM9 4 KB at 0xFFFF0000, ARM7 16 KB at 0) holding real ARM code
//! from hle_bios.s (vectors, IRQ dispatcher, a GBATEK-shaped SWI dispatcher,
//! and the SWIs that block or call back into the game: IntrWait,
//! VBlankIntrWait, WaitByLoop, the ReadByCallback decompressors); and
//! `hle_swi`, which answers every other SWI before the vector is taken. GBATEK
//! "BIOS Functions" (NDS7/NDS9 columns) is the spec. Nothing is taken from a
//! dump: the tables are generated from formulas, and nds_hle_bios_test runs
//! every pure SWI against the real BIOS on the same inputs.

use crate::nds::cpu::*;
use crate::nds::divsqrt::isqrt;
use crate::nds::*;

pub use crate::nds::hle_bios_image::*;

pub const BIOS9_SIZE: isize = 4 * 1024;
pub const BIOS7_SIZE: isize = 16 * 1024;

pub fn hle_bios9_image() -> Vec<u8> {
    let mut result = vec![0u8; BIOS9_SIZE as usize];
    for (i, b) in HLE_BIOS9_CODE.iter().enumerate() {
        result[i] = *b;
    }
    result
}

pub fn hle_bios7_image() -> Vec<u8> {
    let mut result = vec![0u8; BIOS7_SIZE as usize];
    for (i, b) in HLE_BIOS7_CODE.iter().enumerate() {
        result[i] = *b;
    }
    result
}

// ---------------------------------------------------------------------------
// Tables (ARM7 SWIs 1Ah-1Ch), generated from formulas
//
// Rust cannot run sin/pow/round at compile time, so the values are
// literals; `tests::tables_match_formulas` recomputes them.
//
// GetSineTable: a quarter wave in 64 steps, sin(i * 90/64 degrees) in 1.15
// fixed point, full scale 7FFFh, rounded (GBATEK: 0000h..7FF5h).
// GetPitchTable: one octave in 768 steps, 2^(i/768) - 1 in 0.16 fixed point,
// rounded (GBATEK: 0000h..FF8Ah); a note's SPU timer is its base timer scaled
// by 1 + entry/10000h.
// GetVolumeTable: 724 steps of 0.1 dB, -72.3 .. 0 dB, as the SPU's 7-bit
// volume (GBATEK: 00h..7Fh) under a divider (shift 0, 1, 2 or 4) the caller
// picks from the index: 10^((i - 723) / 200) * 128, scaled up by the largest
// of 16, 4, 2 that keeps it below full scale, rounded, clamped to 7Fh.
// Measured against the console BIOS, the last entry under each divider step
// (602, 662, 722) reads 126, one below the formula.

pub const SINE_TABLE: [u16; 64] = [
    0, 804, 1608, 2410, 3212, 4011, 4808, 5602, 6393, 7179, 7962, 8739, 9512, 10278, 11039, 11793, 12539, 13279, 14010,
    14732, 15446, 16151, 16846, 17530, 18204, 18868, 19519, 20159, 20787, 21403, 22005, 22594, 23170, 23731, 24279,
    24811, 25329, 25832, 26319, 26790, 27245, 27683, 28105, 28510, 28898, 29268, 29621, 29956, 30273, 30571, 30852,
    31113, 31356, 31580, 31785, 31971, 32137, 32285, 32412, 32521, 32609, 32678, 32728, 32757,
];
pub const PITCH_TABLE: [u16; 768] = [
    0, 59, 118, 178, 237, 296, 356, 415, 475, 535, 594, 654, 714, 773, 833, 893, 953, 1013, 1073, 1134, 1194, 1254,
    1314, 1375, 1435, 1496, 1556, 1617, 1677, 1738, 1799, 1859, 1920, 1981, 2042, 2103, 2164, 2225, 2287, 2348, 2409,
    2471, 2532, 2593, 2655, 2716, 2778, 2840, 2902, 2963, 3025, 3087, 3149, 3211, 3273, 3335, 3397, 3460, 3522, 3584,
    3647, 3709, 3772, 3834, 3897, 3960, 4022, 4085, 4148, 4211, 4274, 4337, 4400, 4463, 4526, 4590, 4653, 4716, 4780,
    4843, 4907, 4971, 5034, 5098, 5162, 5226, 5289, 5353, 5417, 5481, 5546, 5610, 5674, 5738, 5803, 5867, 5932, 5996,
    6061, 6125, 6190, 6255, 6320, 6384, 6449, 6514, 6579, 6645, 6710, 6775, 6840, 6906, 6971, 7037, 7102, 7168, 7233,
    7299, 7365, 7431, 7496, 7562, 7628, 7694, 7761, 7827, 7893, 7959, 8026, 8092, 8159, 8225, 8292, 8358, 8425, 8492,
    8559, 8626, 8693, 8760, 8827, 8894, 8961, 9028, 9096, 9163, 9230, 9298, 9366, 9433, 9501, 9569, 9636, 9704, 9772,
    9840, 9908, 9976, 10045, 10113, 10181, 10250, 10318, 10386, 10455, 10524, 10592, 10661, 10730, 10799, 10868, 10937,
    11006, 11075, 11144, 11213, 11283, 11352, 11421, 11491, 11560, 11630, 11700, 11769, 11839, 11909, 11979, 12049,
    12119, 12189, 12259, 12330, 12400, 12470, 12541, 12611, 12682, 12752, 12823, 12894, 12965, 13036, 13106, 13177,
    13249, 13320, 13391, 13462, 13533, 13605, 13676, 13748, 13819, 13891, 13963, 14035, 14106, 14178, 14250, 14322,
    14394, 14467, 14539, 14611, 14684, 14756, 14829, 14901, 14974, 15046, 15119, 15192, 15265, 15338, 15411, 15484,
    15557, 15630, 15704, 15777, 15850, 15924, 15997, 16071, 16145, 16218, 16292, 16366, 16440, 16514, 16588, 16662,
    16737, 16811, 16885, 16960, 17034, 17109, 17183, 17258, 17333, 17408, 17483, 17557, 17633, 17708, 17783, 17858,
    17933, 18009, 18084, 18160, 18235, 18311, 18387, 18462, 18538, 18614, 18690, 18766, 18842, 18918, 18995, 19071,
    19147, 19224, 19300, 19377, 19454, 19530, 19607, 19684, 19761, 19838, 19915, 19992, 20070, 20147, 20224, 20302,
    20379, 20457, 20534, 20612, 20690, 20768, 20846, 20924, 21002, 21080, 21158, 21236, 21315, 21393, 21472, 21550,
    21629, 21708, 21786, 21865, 21944, 22023, 22102, 22181, 22260, 22340, 22419, 22498, 22578, 22658, 22737, 22817,
    22897, 22977, 23056, 23136, 23216, 23297, 23377, 23457, 23537, 23618, 23698, 23779, 23860, 23940, 24021, 24102,
    24183, 24264, 24345, 24426, 24507, 24589, 24670, 24752, 24833, 24915, 24996, 25078, 25160, 25242, 25324, 25406,
    25488, 25570, 25652, 25735, 25817, 25900, 25982, 26065, 26148, 26230, 26313, 26396, 26479, 26562, 26645, 26729,
    26812, 26895, 26979, 27062, 27146, 27230, 27313, 27397, 27481, 27565, 27649, 27733, 27818, 27902, 27986, 28071,
    28155, 28240, 28324, 28409, 28494, 28579, 28664, 28749, 28834, 28919, 29005, 29090, 29175, 29261, 29346, 29432,
    29518, 29604, 29690, 29776, 29862, 29948, 30034, 30120, 30207, 30293, 30380, 30466, 30553, 30640, 30727, 30814,
    30900, 30988, 31075, 31162, 31249, 31337, 31424, 31512, 31599, 31687, 31775, 31863, 31951, 32039, 32127, 32215,
    32303, 32392, 32480, 32568, 32657, 32746, 32834, 32923, 33012, 33101, 33190, 33279, 33369, 33458, 33547, 33637,
    33726, 33816, 33906, 33995, 34085, 34175, 34265, 34355, 34446, 34536, 34626, 34717, 34807, 34898, 34988, 35079,
    35170, 35261, 35352, 35443, 35534, 35626, 35717, 35808, 35900, 35991, 36083, 36175, 36267, 36359, 36451, 36543,
    36635, 36727, 36820, 36912, 37004, 37097, 37190, 37282, 37375, 37468, 37561, 37654, 37747, 37841, 37934, 38028,
    38121, 38215, 38308, 38402, 38496, 38590, 38684, 38778, 38872, 38966, 39061, 39155, 39250, 39344, 39439, 39534,
    39629, 39724, 39819, 39914, 40009, 40104, 40200, 40295, 40391, 40486, 40582, 40678, 40774, 40870, 40966, 41062,
    41158, 41255, 41351, 41448, 41544, 41641, 41738, 41835, 41932, 42029, 42126, 42223, 42320, 42418, 42515, 42613,
    42710, 42808, 42906, 43004, 43102, 43200, 43298, 43396, 43495, 43593, 43692, 43790, 43889, 43988, 44087, 44186,
    44285, 44384, 44483, 44583, 44682, 44781, 44881, 44981, 45081, 45180, 45280, 45381, 45481, 45581, 45681, 45782,
    45882, 45983, 46083, 46184, 46285, 46386, 46487, 46588, 46690, 46791, 46892, 46994, 47095, 47197, 47299, 47401,
    47503, 47605, 47707, 47809, 47912, 48014, 48117, 48219, 48322, 48425, 48528, 48631, 48734, 48837, 48940, 49044,
    49147, 49251, 49354, 49458, 49562, 49666, 49770, 49874, 49978, 50082, 50187, 50291, 50396, 50500, 50605, 50710,
    50815, 50920, 51025, 51131, 51236, 51341, 51447, 51552, 51658, 51764, 51870, 51976, 52082, 52188, 52295, 52401,
    52507, 52614, 52721, 52827, 52934, 53041, 53148, 53256, 53363, 53470, 53578, 53685, 53793, 53901, 54008, 54116,
    54224, 54333, 54441, 54549, 54658, 54766, 54875, 54983, 55092, 55201, 55310, 55419, 55529, 55638, 55747, 55857,
    55966, 56076, 56186, 56296, 56406, 56516, 56626, 56736, 56847, 56957, 57068, 57179, 57289, 57400, 57511, 57622,
    57734, 57845, 57956, 58068, 58179, 58291, 58403, 58515, 58627, 58739, 58851, 58964, 59076, 59189, 59301, 59414,
    59527, 59640, 59753, 59866, 59979, 60092, 60206, 60319, 60433, 60547, 60661, 60774, 60889, 61003, 61117, 61231,
    61346, 61460, 61575, 61690, 61805, 61920, 62035, 62150, 62265, 62381, 62496, 62612, 62727, 62843, 62959, 63075,
    63191, 63308, 63424, 63540, 63657, 63774, 63890, 64007, 64124, 64241, 64358, 64476, 64593, 64711, 64828, 64946,
    65064, 65182, 65300, 65418,
];
pub const VOLUME_TABLE: [u8; 724] = [
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3,
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4,
    4, 4, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 7, 7, 7, 7,
    7, 7, 7, 7, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 8, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 10, 10, 10, 10, 10, 10, 10,
    10, 11, 11, 11, 11, 11, 11, 11, 11, 12, 12, 12, 12, 12, 12, 12, 12, 13, 13, 13, 13, 13, 13, 14, 14, 14, 14, 14, 14,
    14, 15, 15, 15, 15, 15, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 19, 19, 19, 19, 20, 20, 20,
    20, 20, 21, 21, 21, 21, 22, 22, 22, 22, 23, 23, 23, 24, 24, 24, 24, 25, 25, 25, 25, 26, 26, 26, 27, 27, 27, 28, 28,
    28, 29, 29, 29, 30, 30, 30, 31, 31, 31, 32, 32, 32, 33, 33, 34, 34, 34, 35, 35, 36, 36, 36, 37, 37, 38, 38, 39, 39,
    39, 40, 40, 41, 41, 42, 42, 43, 43, 44, 44, 45, 45, 46, 46, 47, 47, 48, 49, 49, 50, 50, 51, 51, 52, 53, 53, 54, 54,
    55, 56, 56, 57, 58, 58, 59, 60, 60, 61, 62, 63, 63, 64, 65, 66, 66, 67, 68, 69, 69, 70, 71, 72, 73, 74, 74, 75, 76,
    77, 78, 79, 80, 81, 82, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 93, 94, 95, 96, 97, 98, 99, 100, 101, 103, 104,
    105, 106, 107, 109, 110, 111, 113, 114, 115, 117, 118, 119, 121, 122, 123, 125, 126, 127, 32, 33, 33, 33, 34, 34,
    35, 35, 35, 36, 36, 37, 37, 38, 38, 38, 39, 39, 40, 40, 41, 41, 42, 42, 43, 43, 44, 44, 45, 45, 46, 46, 47, 47, 48,
    48, 49, 49, 50, 51, 51, 52, 52, 53, 54, 54, 55, 55, 56, 57, 57, 58, 59, 59, 60, 61, 62, 62, 63, 64, 64, 65, 66, 67,
    67, 68, 69, 70, 71, 71, 72, 73, 74, 75, 76, 77, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93,
    94, 95, 96, 98, 99, 100, 101, 102, 103, 105, 106, 107, 108, 109, 111, 112, 113, 115, 116, 117, 119, 120, 121, 123,
    124, 126, 126, 64, 65, 66, 67, 67, 68, 69, 70, 71, 71, 72, 73, 74, 75, 76, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85,
    86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 100, 101, 102, 103, 104, 105, 107, 108, 109, 110, 112, 113,
    114, 116, 117, 118, 120, 121, 123, 124, 125, 126, 64, 65, 66, 66, 67, 68, 69, 70, 70, 71, 72, 73, 74, 75, 75, 76,
    77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 101, 102, 103, 104,
    105, 106, 108, 109, 110, 111, 113, 114, 115, 117, 118, 119, 121, 122, 124, 125, 126, 127,
];

// ---------------------------------------------------------------------------
// Helpers

#[inline]
pub fn bios_src_ok(src: u32, length: u32) -> bool {
    // The ARM7 BIOS's check before a copy or decompression reads memory
    // (GBATEK "BIOS Memory Copy": it silently does nothing when the source
    // start or end reaches into the BIOS area); the GBA BIOS's test. The ARM9
    // BIOS has no such check.
    if length == 0 {
        return false;
    }
    if (src & 0x0E000000u32) == 0 {
        return false;
    }
    ((src + (length & 0x01FFFFFFu32)) & 0x0E000000u32) != 0
}

impl ArmCpu {
    #[inline]
    pub fn src_ok<B: ArmBus>(&self, src: u32, length: u32) -> bool {
        if B::ARMV5 { true } else { bios_src_ok(src, length) }
    }

    pub fn hle_div(&mut self) {
        // Div (09h): r0 / r1 -> r0 quotient, r1 remainder, r3 |quotient|. A zero
        // denominator answers (+-1, numerator, 1): the DS BIOS's result for
        // numerators 0 and +-1 (as the GBA's); for larger ones it loops for ever
        // (GBATEK), where the HLE keeps the game running.
        let numer = self.r[0] as i32 as i64;
        let denom = self.r[1] as i32 as i64;
        if denom == 0 {
            self.r[0] = if numer < 0 { 0xFFFFFFFFu32 } else { 1u32 };
            self.r[1] = (numer & 0xFFFFFFFF) as u32;
            self.r[3] = 1;
        } else {
            let q = numer / denom;
            self.r[0] = (q & 0xFFFFFFFF) as u32;
            self.r[1] = ((numer % denom) & 0xFFFFFFFF) as u32;
            self.r[3] = (q.abs() & 0xFFFFFFFF) as u32;
        }
    }

    pub fn hle_sqrt(&mut self) {
        // Sqrt (0Dh): r0 = floor(sqrt(r0)), by the maths unit's root. r1 and
        // r3, scratch on the console, are left alone.
        self.r[0] = isqrt(self.r[0] as u64);
    }
}

impl Nds {
    pub fn hle_cpu_set<B: ArmBus>(&mut self) {
        // CpuSet (0Bh): r2 bits 0-20 count, 24 fill, 26 32-bit units.
        let cpu = B::cpu(self);
        let mut src = cpu.r[0];
        let mut dst = cpu.r[1];
        let ctrl = cpu.r[2];
        let count = ctrl & 0x1FFFFFu32;
        let fill = (ctrl & (1u32 << 24)) != 0;
        if (ctrl & (1u32 << 26)) != 0 {
            if !B::cpu(self).src_ok::<B>(src, count << 2) {
                return;
            }
            let v = B::read32(self, src & !3u32);
            if fill {
                src += 4;
            }
            for _ in 0u32..count {
                let w = if fill { v } else { B::read32(self, src & !3u32) };
                B::write32(self, dst & !3u32, w);
                if !fill {
                    src += 4;
                }
                dst += 4;
            }
            let cpu = B::cpu(self);
            cpu.r[0] = src;
            cpu.r[1] = dst;
        } else {
            if !B::cpu(self).src_ok::<B>(src, count << 1) {
                return;
            }
            let v = B::read16(self, src & !1u32);
            for _ in 0u32..count {
                let h = (if fill { v } else { B::read16(self, src & !1u32) }) as u16;
                B::write16(self, dst & !1u32, h);
                if !fill {
                    src += 2;
                }
                dst += 2;
            }
        }
    }

    pub fn hle_cpu_fast_set<B: ArmBus>(&mut self) {
        // CpuFastSet (0Ch): words, any count on the DS (no rounding up to 8).
        // GBATEK's bug, the 8-word bursts covering only the first `count` bytes,
        // shows in r3: a fill leaves the fill word, a copy the second word of
        // the last burst, ceil((count & !7) / 32) bursts in (none: r3 untouched).
        let cpu = B::cpu(self);
        let mut src = cpu.r[0] & !3u32;
        let mut dst = cpu.r[1] & !3u32;
        let ctrl = cpu.r[2];
        let count = ctrl & 0x1FFFFFu32;
        let fill = (ctrl & (1u32 << 24)) != 0;
        if !B::cpu(self).src_ok::<B>(src, count << 2) {
            return;
        }
        let bursts = (count & !7u32).div_ceil(32);
        let mut v = B::read32(self, src);
        for i in 0u32..count {
            if !fill {
                v = B::read32(self, src);
                src += 4;
                if bursts > 0 && i == 8 * (bursts - 1) + 1 {
                    B::cpu(self).r[3] = v;
                }
            }
            B::write32(self, dst, v);
            dst += 4;
        }
        if count > 0 {
            let cpu = B::cpu(self);
            if fill {
                cpu.r[3] = v;
            } else {
                cpu.r[0] = src;
            }
            cpu.r[1] = dst;
        }
    }

    pub fn hle_crc16<B: ArmBus>(&mut self) {
        // GetCRC16 (0Eh): r0 initial, r1 address, r2 length in bytes, read as
        // halfwords; r0 = CRC, r1 = the end, r3 = the last halfword read. The
        // ARM7's reads are not checked against the BIOS area (GBATEK).
        let cpu = B::cpu(self);
        let mut crc = cpu.r[0] & 0xFFFF;
        let mut a = cpu.r[1] & !1u32;
        let nn = cpu.r[2] >> 1;
        for _ in 0u32..nn {
            let h = B::read16(self, a);
            a += 2;
            B::cpu(self).r[3] = h;
            crc ^= h;
            for _ in 0..16 {
                crc = if (crc & 1) != 0 { (crc >> 1) ^ 0xA001u32 } else { crc >> 1 };
            }
        }
        let cpu = B::cpu(self);
        cpu.r[0] = crc;
        if nn > 0 {
            cpu.r[1] = a;
        }
    }

    pub fn hle_bit_unpack<B: ArmBus>(&mut self) {
        // BitUnPack (10h): r0 source, r1 destination, r2 info {u16 source length,
        // u8 source width, u8 destination width, u32 offset | zero flag}.
        let cpu = B::cpu(self);
        let mut src = cpu.r[0];
        let mut dst = cpu.r[1];
        let info = cpu.r[2];
        let src_len = B::read16(self, info & !1u32);
        if !B::cpu(self).src_ok::<B>(src, src_len) {
            return;
        }
        let src_width = B::read8(self, info + 2);
        let dst_width = B::read8(self, info + 3);
        let data_offset = B::read32(self, (info + 4) & !3u32);
        if ![1u32, 2, 4, 8].contains(&src_width) || ![1u32, 2, 4, 8, 16, 32].contains(&dst_width) {
            return;
        }
        let offset = data_offset & 0x7FFFFFFFu32;
        let zero_flag = (data_offset & 0x80000000u32) != 0;
        let src_mask = (1u32 << src_width) - 1;
        let dst_mask = if dst_width >= 32 { 0xFFFFFFFFu32 } else { (1u32 << dst_width) - 1 };
        let mut out_word = 0u32;
        let mut out_bits = 0u32;
        for _ in 0u32..src_len {
            let b = B::read8(self, src);
            src += 1;
            let mut bit = 0u32;
            while bit < 8 {
                let v = (b >> bit) & src_mask;
                let e = if v != 0 || zero_flag { v + offset } else { 0u32 };
                out_word |= (e & dst_mask) << out_bits;
                out_bits += dst_width;
                if out_bits >= 32 {
                    B::write32(self, dst & !3u32, out_word);
                    dst += 4;
                    out_word = 0;
                    out_bits = 0;
                }
                bit += src_width;
            }
        }
        let cpu = B::cpu(self);
        cpu.r[0] = src;
        cpu.r[1] = dst;
        cpu.r[3] = out_word;
    }

    // The DS decompressors finish the token they are in: a back-reference or a
    // run that crosses the header's size is written out whole. The size is only
    // checked between tokens.

    pub fn hle_lz77_8bit<B: ArmBus>(&mut self) {
        // LZ77UnCompReadNormalWrite8bit (11h). r0/r1 come back past the stream
        // and the output.
        let mut src = B::cpu(self).r[0];
        let header = B::read32(self, src & !3u32);
        src += 4;
        if !B::cpu(self).src_ok::<B>(src, header >> 8) {
            return;
        }
        let mut remaining = (header >> 8) as i64;
        let mut dst = B::cpu(self).r[1];
        while remaining > 0 {
            let flags = B::read8(self, src);
            src += 1;
            for i in 0..8 {
                if (flags & (0x80u32 >> i)) != 0 {
                    let b1 = B::read8(self, src);
                    let b2 = B::read8(self, src + 1);
                    src += 2;
                    let length = (b1 >> 4) + 3;
                    let disp = (((b1 & 0xF) << 8) | b2) + 1;
                    for _ in 0u32..length {
                        let v = B::read8(self, dst - disp) as u8;
                        B::write8(self, dst, v);
                        dst += 1;
                    }
                    remaining -= length as i64;
                } else {
                    let v = B::read8(self, src) as u8;
                    B::write8(self, dst, v);
                    src += 1;
                    dst += 1;
                    remaining -= 1;
                }
                if remaining <= 0 {
                    break;
                }
            }
        }
        let cpu = B::cpu(self);
        cpu.r[0] = src;
        cpu.r[1] = dst;
    }

    pub fn hle_rl_8bit<B: ArmBus>(&mut self) {
        // RLUnCompReadNormalWrite8bit (14h). r1 comes back past the output, and
        // on the ARM9 r0 past the stream.
        let mut src = B::cpu(self).r[0];
        let header = B::read32(self, src & !3u32);
        src += 4;
        if !B::cpu(self).src_ok::<B>(src, header >> 8) {
            return;
        }
        let mut remaining = (header >> 8) as i64;
        let mut dst = B::cpu(self).r[1];
        while remaining > 0 {
            let flag = B::read8(self, src);
            src += 1;
            if (flag & 0x80) != 0 {
                let length = (flag & 0x7F) + 3;
                let v = B::read8(self, src);
                src += 1;
                for _ in 0u32..length {
                    B::write8(self, dst, v as u8);
                    dst += 1;
                }
                remaining -= length as i64;
            } else {
                let length = (flag & 0x7F) + 1;
                for _ in 0u32..length {
                    let v = B::read8(self, src) as u8;
                    B::write8(self, dst, v);
                    src += 1;
                    dst += 1;
                }
                remaining -= length as i64;
            }
        }
        let cpu = B::cpu(self);
        if B::ARMV5 {
            cpu.r[0] = src;
        }
        cpu.r[1] = dst;
    }

    pub fn hle_diff8<B: ArmBus>(&mut self) {
        // Diff8bitUnFilterWrite8bit (16h, ARM9). r0/r1 come back past the data.
        let mut src = B::cpu(self).r[0];
        let header = B::read32(self, src & !3u32);
        let length = header >> 8;
        src += 4;
        if length == 0 {
            return;
        }
        let mut dst = B::cpu(self).r[1];
        let mut v = 0u32;
        for i in 0u32..length {
            v = if i == 0 { B::read8(self, src) } else { (v + B::read8(self, src)) & 0xFF };
            src += 1;
            B::write8(self, dst, v as u8);
            dst += 1;
        }
        let cpu = B::cpu(self);
        cpu.r[0] = src;
        cpu.r[1] = dst;
    }

    pub fn hle_diff16<B: ArmBus>(&mut self) {
        // Diff16bitUnFilter (18h, ARM9). r0/r1 come back past the data.
        let mut src = B::cpu(self).r[0];
        let header = B::read32(self, src & !3u32);
        let length = header >> 8;
        src += 4;
        if length < 2 {
            return;
        }
        let mut dst = B::cpu(self).r[1];
        let mut v = 0u32;
        let mut done = 0u32;
        while done < length {
            let d = B::read16(self, src & !1u32);
            v = if done == 0 { d } else { (v + d) & 0xFFFF };
            src += 2;
            B::write16(self, dst & !1u32, v as u16);
            dst += 2;
            done += 2;
        }
        let cpu = B::cpu(self);
        cpu.r[0] = src;
        cpu.r[1] = dst;
    }

    pub fn hle_soft_reset<B: ArmBus>(&mut self) {
        // SoftReset (00h): clear the BIOS RAM area, reset the stacks and r0-r12,
        // lr/spsr of SVC and IRQ, enter System mode (IRQs on, FIQs off) and
        // `bx [return address]`. The ARM9 also sets CP15 control to 0x12078 and
        // invalidates both caches, dirty data-cache lines dropped, not written
        // back (GBATEK "BIOS Reset Functions": "flushes caches and write buffer,
        // and sets the CP15 control register to 12078h").
        let sp_svc: u32;
        let sp_irq: u32;
        let sp_sys: u32;
        let clear_base: u32;
        let entry_ptr: u32;
        if B::ARMV5 {
            B::cp15_write(self, 0, 1, 0, 0, 0x00012078u32);
            B::cp15_write(self, 0, 7, 5, 0, 0);
            B::cp15_write(self, 0, 7, 6, 0, 0);
            let dtcm = B::cp15_read(self, 0, 9, 1, 0) & 0xFFFFF000u32;
            sp_svc = 0x00803FC0u32;
            sp_irq = 0x00803FA0u32;
            sp_sys = 0x00803EC0u32;
            clear_base = dtcm + 0x3E00;
            entry_ptr = 0x027FFE24u32;
        } else {
            sp_svc = 0x0380FFDCu32;
            sp_irq = 0x0380FFB0u32;
            sp_sys = 0x0380FF00u32;
            clear_base = 0x0380FE00u32;
            entry_ptr = 0x027FFE34u32;
        }
        for i in (0u32..0x1FD).step_by(4) {
            B::write32(self, clear_base + i, 0);
        }
        for (m, sp) in [(CpuMode::Svc, sp_svc), (CpuMode::Irq, sp_irq)] {
            let cpu = B::cpu(self);
            cpu.set_cpsr((m as u32) | FLAG_I | FLAG_F);
            cpu.r[13] = sp;
            cpu.r[14] = 0;
            cpu.spsr = 0x10; // an MSR of 0: mode bit 4 is wired high on both cores
        }
        let cpu = B::cpu(self);
        cpu.set_cpsr((CpuMode::Sys as u32) | FLAG_F);
        cpu.r[13] = sp_sys;
        for i in 0..13 {
            cpu.r[i] = 0;
        }
        let entry = B::read32(self, entry_ptr);
        let cpu = B::cpu(self);
        cpu.r[14] = entry;
        cpu.jump_interwork(entry);
    }
}

// ---------------------------------------------------------------------------
// Dispatch

impl ArmCpu {
    pub fn hle_overhead<B: ArmBus>(&mut self, comment: u32, r2: u32) {
        // The cycles the console's BIOS spends on top of the memory accesses the
        // HLE makes (those go through the bus and are charged there); master
        // cycles, fitted as base + per unit from the BIOS dumps' own code run in
        // this core on 8/64/512-unit calls (ARM9 with protection unit and caches
        // on); within 2 % from 8 to 512 units. nds-examples allocation_test
        // (CpuSet sprites) still runs a frame ahead of the real BIOS, so IRQ
        // entry or the guest IntrWait is cheaper too (docs/nds/compat.md).
        let units = (r2 & 0x1FFFFF) as i64;
        let fill = (r2 & (1u32 << 24)) != 0;
        let word = (r2 & (1u32 << 26)) != 0;
        let c: i64;
        if B::ARMV5 {
            c = match comment {
                0x0B => 296 + units * (if fill { 6 } else { if word { 8 } else { 7 } }),
                0x0C => 296 + units * (if fill { 4 } else { 5 }),
                0x09 => 616,
                0x0D => 1196,
                0x0E => 350 + (r2 as i64) * 99 / 2,
                _ => 0,
            };
            self.icycles += c;
        } else {
            c = match comment {
                0x0B => 150 + units * (if fill { if word { 26 } else { 28 } } else { if word { 14 } else { 16 } }),
                0x0C => 170 + units * (if fill { 19 } else { 2 }),
                0x09 => 640,
                0x0D => 1600,
                0x0E => 120 + (r2 as i64) * 114,
                _ => 0,
            };
            self.icycles += c / 2; // ARM7 clocks: step doubles them
        }
    }
}

impl Nds {
    /// Run SWI `comment` here (true), or leave it to the BIOS image's SWI vector
    /// (false: the guest-code SWIs). Unknown numbers, which the console sends to
    /// the debug handler, do nothing.
    pub fn hle_swi<B: ArmBus>(&mut self, comment: u32) -> bool {
        let r2 = B::cpu(self).r[2];
        B::cpu(self).hle_overhead::<B>(comment, r2);
        match comment {
            0x00 => self.hle_soft_reset::<B>(),
            0x03 | 0x04 | 0x05 | 0x12 | 0x13 | 0x15 => return false,
            0x06 => {
                // Halt
                if B::ARMV5 {
                    B::cpu(self).r[0] = 0;
                    B::cp15_write(self, 0, 7, 0, 4, 0);
                } else {
                    B::write8(self, 0x04000301u32, 0x80u8);
                }
            }
            0x09 => B::cpu(self).hle_div(),
            0x0B => self.hle_cpu_set::<B>(),
            0x0C => self.hle_cpu_fast_set::<B>(),
            0x0D => B::cpu(self).hle_sqrt(),
            0x0E => self.hle_crc16::<B>(),
            0x0F => {
                // IsDebugger: a retail 4 MB console; the BIOS's probe scribbles a
                // halfword it leaves zero. On the ARM9 with the data cache over the
                // probe (the scratch halfword or its mirror 4 MB below) it reports
                // 8 MB (GBATEK "IsDebugger": "Fails on ARM9 when cache is
                // enabled"; the real BIOS does the same under bus9.rs's cache).
                let scratch = if B::ARMV5 { 0x027FFFF8u32 } else { 0x027FFFFAu32 };
                B::write16(self, scratch, 0);
                let r0 = if B::data_cached(self, scratch) || B::data_cached(self, scratch - 0x40_0000) {
                    1u32
                } else {
                    0u32
                };
                let cpu = B::cpu(self);
                cpu.r[0] = r0;
                cpu.r[1] = 0;
            }
            0x10 => self.hle_bit_unpack::<B>(),
            0x11 => self.hle_lz77_8bit::<B>(),
            0x14 => self.hle_rl_8bit::<B>(),
            0x16 => {
                if B::ARMV5 {
                    self.hle_diff8::<B>();
                }
            }
            0x18 => {
                if B::ARMV5 {
                    self.hle_diff16::<B>();
                }
            }
            0x07 => {
                // Sleep (ARM7)
                if !B::ARMV5 {
                    B::write8(self, 0x04000301u32, 0xC0u8);
                }
            }
            0x08 => {
                // SoundBias (ARM7): ramp SOUNDBIAS to 0 or 0x200 (at once here, the
                // r1 delay per step is not spent); r3 = the register
                if !B::ARMV5 {
                    let v = if B::cpu(self).r[0] == 0 { 0u16 } else { 0x200u16 };
                    B::write16(self, 0x04000504u32, v);
                    B::cpu(self).r[3] = 0x04000504u32;
                }
            }
            0x1A => {
                // GetSineTable (ARM7)
                if !B::ARMV5 {
                    let cpu = B::cpu(self);
                    cpu.r[0] = SINE_TABLE[(cpu.r[0] & 63) as usize] as u32;
                }
            }
            0x1B => {
                // GetPitchTable (ARM7)
                if !B::ARMV5 {
                    let cpu = B::cpu(self);
                    cpu.r[0] = PITCH_TABLE[(cpu.r[0] % 768) as usize] as u32;
                }
            }
            0x1C => {
                // GetVolumeTable (ARM7)
                if !B::ARMV5 {
                    let cpu = B::cpu(self);
                    cpu.r[0] = VOLUME_TABLE[(cpu.r[0] % 724) as usize] as u32;
                }
            }
            0x1F => {
                if B::ARMV5 {
                    let v = B::cpu(self).r[0];
                    B::write32(self, 0x04000300u32, v); // CustomPost
                } else {
                    let v = B::cpu(self).r[2] as u8;
                    B::write8(self, 0x04000301u32, v); // CustomHalt
                }
            }
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table formulas above, run at test time.
    #[test]
    fn tables_match_formulas() {
        for i in 0..64usize {
            let v = ((i as f64) * std::f64::consts::PI / 128.0).sin() * 32767.0;
            assert_eq!(SINE_TABLE[i], v.round() as u16, "sine {i}");
        }
        for i in 0..768usize {
            let v = (2.0f64.powf((i as f64) / 768.0) - 1.0) * 65536.0;
            assert_eq!(PITCH_TABLE[i], v.round() as u16, "pitch {i}");
        }
        for i in 0..724isize {
            let a = 10.0f64.powf(((i - 723) as f64) / 200.0);
            let mut m = 1.0f64;
            for k in [16.0f64, 4.0, 2.0] {
                if a * k < 1.0 {
                    m = k;
                    break;
                }
            }
            let mut t = 127.0f64.min((a * m * 128.0).round()) as u8;
            if i == 602 || i == 662 || i == 722 {
                t = 126;
            }
            assert_eq!(VOLUME_TABLE[i as usize], t, "volume {i}");
        }
    }
}
