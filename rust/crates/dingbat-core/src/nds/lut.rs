//! arm/cpu.nim's `arm_lut` / `thumb_lut` / `dispatch_tables`: the dispatch
//! tables, one entry per index, each the handler instantiated with the
//! index bits it fixes as const generics (`exec_arm_k::<B, K, M>`).
//!
//! bus9.rs / bus7.rs write, where Nim expands `dispatch_tables(B)`:
//!   use crate::nds::cpu::{arm_fixed, exec_arm_k, exec_thumb_k, thumb_fixed};
//!   pub static ARM_TABLE9: [ArmExec; 4096] =
//!       crate::nds_arm_lut!(ArmExec, exec_arm_k, Arm9Bus, arm_fixed);
//!   pub static THUMB_TABLE9: [ArmExec; 1024] =
//!       crate::nds_thumb_lut!(ArmExec, exec_thumb_k, Arm9Bus, thumb_fixed);
//! and return them from `ArmBus::arm_table` / `thumb_table`. `arm_fixed` and
//! `thumb_fixed` are `pub const fn` in cpu.rs (Nim runs them in the
//! macro at compile time). The index is a sum of three literal digits, so
//! each const argument is a constant expression.

/// Nim arm_lut's `k`: the opcode bits of table index `i` (bits 27-20, 7-4).
pub const fn lut_arm_k(i: u32) -> u32 {
    ((i & 0xFF0) << 16) | ((i & 0xF) << 4)
}

/// Nim thumb_lut's `k` before the mask: bits 15-6 of the opcode.
pub const fn lut_thumb_k(i: u32) -> u32 {
    i << 6
}

/// `[F; 4096]` (ARM) or `[F; 1024]` (Thumb) of `exec::<B, K, M> as F`.
#[macro_export]
macro_rules! nds_arm_lut {
    ($F:ty, $exec:ident, $B:ty, $fixed:ident) => {{
        let t: [[[$F; 16]; 16]; 16] = $crate::nds_arm_lut!(@a $F, $exec, $B, $fixed;
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15);
        $crate::nds_lut_flat!(t, $F, 4096)
    }};
    (@a $F:ty, $exec:ident, $B:ty, $fixed:ident; $($a:literal)*) => {
        [$($crate::nds_arm_lut!(@b $F, $exec, $B, $fixed, $a;
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15)),*]
    };
    (@b $F:ty, $exec:ident, $B:ty, $fixed:ident, $a:literal; $($b:literal)*) => {
        [$($crate::nds_arm_lut!(@c $F, $exec, $B, $fixed, $a, $b;
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15)),*]
    };
    (@c $F:ty, $exec:ident, $B:ty, $fixed:ident, $a:literal, $b:literal; $($c:literal)*) => {
        [$($crate::nds::Nds::$exec::<$B,
            { $crate::nds::lut::lut_arm_k($a * 256 + $b * 16 + $c) & $fixed($a * 256 + $b * 16 + $c) },
            { $fixed($a * 256 + $b * 16 + $c) }> as $F),*]
    };
}

#[macro_export]
macro_rules! nds_thumb_lut {
    ($F:ty, $exec:ident, $B:ty, $fixed:ident) => {{
        let t: [[[$F; 16]; 16]; 4] = $crate::nds_thumb_lut!(@a $F, $exec, $B, $fixed; 0 1 2 3);
        $crate::nds_lut_flat!(t, $F, 1024)
    }};
    (@a $F:ty, $exec:ident, $B:ty, $fixed:ident; $($a:literal)*) => {
        [$($crate::nds_thumb_lut!(@b $F, $exec, $B, $fixed, $a;
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15)),*]
    };
    (@b $F:ty, $exec:ident, $B:ty, $fixed:ident, $a:literal; $($b:literal)*) => {
        [$($crate::nds_thumb_lut!(@c $F, $exec, $B, $fixed, $a, $b;
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15)),*]
    };
    (@c $F:ty, $exec:ident, $B:ty, $fixed:ident, $a:literal, $b:literal; $($c:literal)*) => {
        [$($crate::nds::Nds::$exec::<$B,
            { $crate::nds::lut::lut_thumb_k($a * 256 + $b * 16 + $c) & $fixed($a * 256 + $b * 16 + $c) },
            { $fixed($a * 256 + $b * 16 + $c) }> as $F),*]
    };
}

/// `t[i shr 8][(i shr 4) and 15][i and 15]` laid out flat, at compile time.
#[macro_export]
macro_rules! nds_lut_flat {
    ($t:ident, $F:ty, $n:expr) => {{
        let mut out: [$F; $n] = [$t[0][0][0]; $n];
        let mut i = 0;
        while i < $n {
            out[i] = $t[i >> 8][(i >> 4) & 15][i & 15];
            i += 1;
        }
        out
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    type Probe = fn() -> (u32, u32);
    struct Tag;
    // The tables name `Nds::$exec`.
    impl crate::nds::Nds {
        fn probe<B, const K: u32, const M: u32>() -> (u32, u32) {
            (K, M)
        }
    }
    const fn fixed_a(i: u32) -> u32 {
        if (i >> 9) & 7 == 5 { 0x0F00_0000 } else { 0x0FF0_00F0 }
    }
    const fn fixed_t(i: u32) -> u32 {
        if (i >> 5) == 8 { 0xFFC0 } else { 0xF800 }
    }
    static ARM: [Probe; 4096] = crate::nds_arm_lut!(Probe, probe, Tag, fixed_a);
    static THUMB: [Probe; 1024] = crate::nds_thumb_lut!(Probe, probe, Tag, fixed_t);

    #[test]
    fn tables_fix_the_index_bits() {
        for i in 0..4096u32 {
            assert_eq!(ARM[i as usize](), (lut_arm_k(i) & fixed_a(i), fixed_a(i)));
        }
        for i in 0..1024u32 {
            assert_eq!(THUMB[i as usize](), (lut_thumb_k(i) & fixed_t(i), fixed_t(i)));
        }
    }
}
