//! Small language helpers: build knobs, a stderr `echo!`, enums with ordinals,
//! and the float formatting the reference files are written in.

/// Parses a knob override at compile time. Decimal, optional `-`, or `0x` hex.
pub const fn knob_i(s: Option<&str>, default: i64) -> i64 {
    let Some(s) = s else { return default };
    let b = s.as_bytes();
    let mut i = 0;
    let neg = !b.is_empty() && b[0] == b'-';
    if neg {
        i = 1;
    }
    let hex = b.len() >= i + 2 && b[i] == b'0' && (b[i + 1] == b'x' || b[i + 1] == b'X');
    if hex {
        i += 2;
    }
    assert!(i < b.len(), "empty knob value");
    let mut v: i64 = 0;
    while i < b.len() {
        let c = b[i];
        let d = match c {
            b'0'..=b'9' => (c - b'0') as i64,
            b'a'..=b'f' if hex => (c - b'a' + 10) as i64,
            b'A'..=b'F' if hex => (c - b'A' + 10) as i64,
            b'_' => {
                i += 1;
                continue;
            }
            _ => panic!("knob value is not a number"),
        };
        v = v * (if hex { 16 } else { 10 }) + d;
        i += 1;
    }
    if neg { -v } else { v }
}

pub const fn knob_b(s: Option<&str>, default: bool) -> bool {
    let Some(s) = s else { return default };
    let b = s.as_bytes();
    match b {
        b"1" | b"true" | b"on" => true,
        b"0" | b"false" | b"off" => false,
        _ => panic!("knob value is not a bool"),
    }
}

/// A diagnostic line to stderr. Unlike `eprintln!` it never panics: a log line
/// that cannot be written (a full disk, a closed stream) must not end the
/// game.
#[macro_export]
macro_rules! echo {
    ($($a:tt)*) => {{
        use ::std::io::Write as _;
        let _ = writeln!(::std::io::stderr(), $($a)*);
    }};
}

/// `knob!(X: t = d)`: a constant a build can override through the environment
/// variable `DINGBAT_X`.
#[macro_export]
macro_rules! knob {
    ($name:ident : bool = $d:expr) => {
        pub const $name: bool = $crate::nim::knob_b(option_env!(concat!("DINGBAT_", stringify!($name))), $d);
    };
    ($name:ident : $t:ty = $d:expr) => {
        pub const $name: $t =
            $crate::nim::knob_i(option_env!(concat!("DINGBAT_", stringify!($name))), ($d) as i64) as $t;
    };
}

/// An enum with `ord`, `from_ord`, `ALL`, `COUNT`, and the first member as
/// the default.
#[macro_export]
macro_rules! nim_enum {
    ($(#[$m:meta])* $vis:vis enum $name:ident { $($(#[$vm:meta])* $var:ident $(= $val:expr)?),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
        #[repr(u8)]
        $vis enum $name { $($(#[$vm])* $var $(= $val)?),* }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$var),*];
            pub const COUNT: usize = Self::ALL.len();
            #[inline]
            pub const fn ord(self) -> isize { self as u8 as isize }
            #[inline]
            pub fn from_ord(v: isize) -> Option<Self> {
                Self::ALL.iter().copied().find(|x| x.ord() == v)
            }
        }
        impl Default for $name {
            fn default() -> Self { Self::ALL[0] }
        }
    };
}

/// A fixed-length zeroed `Vec`, for struct fields too large to sit inline.
pub fn zeroed<T: Default + Clone>(n: usize) -> Vec<T> {
    vec![T::default(); n]
}

/// A `f64` as the reference and results files print it: the shortest
/// round-trip digits, fixed for a decimal point in -6..=17, else `d.ddde+X`;
/// always a `.0` on an integral value.
pub fn nim_float_str(v: f64) -> String {
    nim_float_fmt(v.is_nan(), v.is_infinite(), v == 0.0, v.is_sign_negative(), format!("{:e}", v.abs()), -6, 17)
}

/// A `f32` as the reference and results files print it: as `nim_float_str`
/// with a fixed window of -4..=9.
pub fn nim_float32_str(v: f32) -> String {
    nim_float_fmt(v.is_nan(), v.is_infinite(), v == 0.0, v.is_sign_negative(), format!("{:e}", v.abs()), -4, 9)
}

fn nim_float_fmt(nan: bool, inf: bool, zero: bool, neg: bool, sci: String, min_fixed: i32, max_fixed: i32) -> String {
    if nan {
        return "nan".to_string();
    }
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if inf {
        out.push_str("inf");
        return out;
    }
    if zero {
        out.push_str("0.0");
        return out;
    }
    // Rust's `{:e}` gives the same shortest round-trip digits ("d.dddeX")
    let (mant, exp) = sci.split_once('e').unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let n = digits.len() as i32;
    let dp = exp.parse::<i32>().unwrap() + 1;
    if min_fixed <= dp && dp <= max_fixed {
        if dp <= 0 {
            out.push_str("0.");
            for _ in 0..-dp {
                out.push('0');
            }
            out.push_str(digits);
        } else if dp < n {
            out.push_str(&digits[..dp as usize]);
            out.push('.');
            out.push_str(&digits[dp as usize..]);
        } else {
            out.push_str(digits);
            for _ in 0..dp - n {
                out.push('0');
            }
            out.push_str(".0");
        }
    } else {
        out.push_str(&digits[..1]);
        if n > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let s = dp - 1;
        out.push('e');
        out.push(if s < 0 { '-' } else { '+' });
        out.push_str(&s.abs().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    knob!(T_INT: isize = 4 + 4);
    knob!(T_NEG: i32 = -128);
    knob!(T_BOOL: bool = T_INT != 0);
    nim_enum! { pub enum E { A, B = 4, C } }

    #[test]
    fn knobs_and_enums() {
        assert_eq!((T_INT, T_NEG, T_BOOL), (8, -128, true));
        assert_eq!(super::knob_i(Some("0x1F"), 0), 31);
        assert_eq!(super::knob_i(Some("-12"), 0), -12);
        assert_eq!(E::C.ord(), 5);
        assert_eq!(E::from_ord(4), Some(E::B));
        assert_eq!(E::from_ord(1), None);
        assert_eq!(E::default(), E::A);
        assert_eq!(E::COUNT, 3);
    }
}
