use crate::{Nm, round};

/// Reads a length in millimetres. Up to six decimals is done in integers and is exact. Anything
/// else goes through `f64`, as in KiCad, so that both programs round the same way.
pub fn parse_mm(s: &str) -> Option<Nm> {
    exact(s.as_bytes()).or_else(|| {
        // Rust would also accept "inf" and "nan".
        let number = s
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b));
        number
            .then(|| s.parse::<f64>().ok())
            .flatten()
            .map(|v| round(v * 1e6))
    })
}

fn exact(s: &[u8]) -> Option<Nm> {
    let (negative, digits) = match s {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        rest => (false, rest),
    };
    // Longer numbers could overflow. They take the slow path, which clamps.
    if digits.is_empty() || digits.len() > 12 {
        return None;
    }
    let mut value: i64 = 0;
    let mut decimals: Option<u32> = None;
    for &b in digits {
        match b {
            b'0'..=b'9' => {
                value = value * 10 + (b - b'0') as i64;
                if let Some(d) = &mut decimals {
                    *d += 1;
                }
            }
            b'.' if decimals.is_none() && digits.len() > 1 => decimals = Some(0),
            _ => return None,
        }
    }
    value *= 10i64.checked_pow(6u32.checked_sub(decimals.unwrap_or(0))?)?;
    Nm::try_from(if negative { -value } else { value }).ok()
}

/// Writes a length in millimetres the way KiCad does: no trailing zeros and no exponent.
pub fn format_mm(v: Nm) -> String {
    let abs = v.unsigned_abs();
    let (whole, frac) = (abs / 1_000_000, abs % 1_000_000);
    let sign = if v < 0 { "-" } else { "" };
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    let frac = format!("{frac:06}");
    format!("{sign}{whole}.{}", frac.trim_end_matches('0'))
}
