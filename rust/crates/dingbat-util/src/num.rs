//! Numbers as the command lines and scripts write them. The `_arg` forms end
//! the program on a bad one (`unhandled`, ValueError).

use crate::unhandled;

/// A decimal integer: an optional sign, digits, `_` after a digit; the whole
/// string.
pub fn parse_int(s: &str) -> Result<i64, String> {
    let b = s.as_bytes();
    let mut i = 0;
    let neg = matches!(b.first(), Some(b'-'));
    if matches!(b.first(), Some(b'-' | b'+')) {
        i = 1;
    }
    if i >= b.len() || !b[i].is_ascii_digit() {
        return Err(format!("invalid integer: {}", s));
    }
    // Accumulated negative, so i64::MIN parses.
    let mut v: i64 = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            return Err(format!("invalid integer: {}", s));
        }
        v = v
            .checked_mul(10)
            .and_then(|v| v.checked_sub((b[i] - b'0') as i64))
            .ok_or("Parsed integer outside of valid range")?;
        i += 1;
        while i < b.len() && b[i] == b'_' {
            i += 1;
        }
    }
    if neg { Ok(v) } else { v.checked_neg().ok_or("Parsed integer outside of valid range".to_string()) }
}

/// A hex integer: an optional `0x`/`0X`/`#`, hex digits and `_`, the whole
/// string; past 64 bits the high digits are lost.
pub fn parse_hex_int(s: &str) -> Result<i64, String> {
    let t = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).or_else(|| s.strip_prefix('#')).unwrap_or(s);
    let mut v: u64 = 0;
    let mut any = false;
    for c in t.chars() {
        if c == '_' {
            continue;
        }
        let d = c.to_digit(16).ok_or_else(|| format!("invalid hex integer: {}", s))?;
        v = (v << 4) | d as u64;
        any = true;
    }
    if any { Ok(v as i64) } else { Err(format!("invalid hex integer: {}", s)) }
}

/// A float: decimal, or `inf`, `infinity`, `nan` in any case, signed; `_`
/// ignored.
pub fn parse_float(s: &str) -> Result<f64, String> {
    let t: String = s.chars().filter(|c| *c != '_').collect();
    let l = t.to_ascii_lowercase();
    let r = match l.trim_start_matches(['+', '-']) {
        "inf" | "infinity" | "nan" => l.replace("infinity", "inf").parse::<f64>().ok(),
        x if x.starts_with(|c: char| c.is_ascii_digit() || c == '.') => t.parse::<f64>().ok(),
        _ => None,
    };
    r.ok_or_else(|| format!("invalid float: {}", s))
}

pub fn int_arg(s: &str) -> isize {
    parse_int(s).unwrap_or_else(|e| unhandled(&e, "ValueError")) as isize
}

pub fn hex_arg(s: &str) -> isize {
    parse_hex_int(s).unwrap_or_else(|e| unhandled(&e, "ValueError")) as isize
}

pub fn float_arg(s: &str) -> f64 {
    parse_float(s).unwrap_or_else(|e| unhandled(&e, "ValueError"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ints() {
        assert_eq!(parse_int("1_000"), Ok(1000));
        assert_eq!(parse_int("+7"), Ok(7));
        assert_eq!(parse_int("-9223372036854775808"), Ok(i64::MIN));
        assert_eq!(parse_int("9223372036854775808"), Err("Parsed integer outside of valid range".to_string()));
        for bad in ["", "-", "_1", "1a", " 1", "0x10"] {
            assert_eq!(parse_int(bad), Err(format!("invalid integer: {}", bad)));
        }
        assert_eq!(parse_hex_int("0x1F"), Ok(31));
        assert_eq!(parse_hex_int("#ff_ff"), Ok(0xFFFF));
        assert_eq!(parse_hex_int("FFFFFFFFFFFFFFFF"), Ok(-1));
        for bad in ["", "0x", "#", "g", "0x1g"] {
            assert_eq!(parse_hex_int(bad), Err(format!("invalid hex integer: {}", bad)));
        }
        assert_eq!(parse_float("1.5"), Ok(1.5));
        assert!(parse_float("-INF").unwrap().is_infinite());
        assert!(parse_float("x").is_err());
    }
}
