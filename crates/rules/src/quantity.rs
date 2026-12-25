//! Numbers as people write them on parts: `4k7`, `100nF`, `1,000.5 V`.

use crate::pattern::same_ignoring_case;

/// Reads a value. `None` if it is not just a number with a unit.
pub fn parse(text: &str) -> Option<f64> {
    let text = ecad_sexpr::markup::unescape(text);
    let chars: Vec<char> = text.chars().collect();
    let end = chars.iter().rposition(char::is_ascii_digit)? + 1;
    let after: String = chars[end..].iter().collect();
    let mut infix = None;
    let mut start = end;
    while start > 0 {
        let c = chars[start - 1];
        let can_split = |c: char| {
            (start > 1 || after.is_empty())
                && "pnuµμmLRFkKMGT".contains(c)
                && scale(&format!("{c}{after}")).is_some()
        };
        match c {
            '0'..='9' => {}
            _ if infix.is_none() && can_split(c) => infix = Some(c),
            '.' | ',' => {}
            _ => break,
        }
        start -= 1;
    }
    if !chars[..start].iter().all(|c| c.is_whitespace()) {
        return None;
    }
    let digits: Vec<char> = chars[start..end].iter().map(|&c| if Some(c) == infix { '.' } else { c }).collect();
    let number: f64 = plain(&digits)?.parse().ok()?;
    let unit = infix.map(String::from).unwrap_or_default() + &after;
    if unit.is_empty() { Some(number) } else { Some(number * scale(&unit)?) }
}

fn scale(unit: &str) -> Option<f64> {
    const UNITS: [&str; 9] = ["F", "hz", "Ω", "W", "V", "A", "H", "s", "m"];
    let unit = unit.trim_end();
    let first = unit.chars().next();
    let factor = match first {
        _ if unit == "m" => return Some(1.0),
        _ if unit == "mils" => return Some(0.0000254),
        _ if unit == "in" => return Some(0.0254),
        Some('a') => Some(1e-18),
        Some('f') => Some(1e-15),
        Some('p') => Some(1e-12),
        Some('n') => Some(1e-9),
        Some('u' | 'µ' | 'μ') => Some(1e-6),
        Some('m' | 'L') => Some(1e-3),
        Some('R' | 'F') => Some(1.0),
        Some('k' | 'K') => Some(1e3),
        Some('M') => Some(1e6),
        Some('G') => Some(1e9),
        Some('T') => Some(1e12),
        Some('P') => Some(1e15),
        Some('E') => Some(1e18),
        _ => None,
    };
    let rest = first.filter(|_| factor.is_some()).map_or(unit, |c| &unit[c.len_utf8()..]);
    let known = rest.is_empty() || UNITS.iter().any(|u| same_ignoring_case(u, rest));
    known.then_some(factor.unwrap_or(1.0))
}

/// Drops thousands separators and makes the decimal one a point. Which is which depends on how
/// often and where they are.
fn plain(digits: &[char]) -> Option<String> {
    let other = |c| if c == '.' { ',' } else { '.' };
    let (mut decimal, mut unsure) = (None, None);
    let (mut seen_decimal, mut seen_thousands) = (false, false);
    let mut run = 0;
    for (i, &c) in digits.iter().enumerate().rev() {
        if c.is_ascii_digit() {
            run += 1;
            continue;
        }
        match (decimal, unsure) {
            (Some(d), _) if c == d => {
                if seen_decimal || seen_thousands {
                    return None;
                }
                seen_decimal = true;
            }
            (Some(_), _) if run != 3 => return None,
            (Some(_), _) => seen_thousands = true,
            // Two of the same kind can only be thousands separators.
            (None, Some(u)) => {
                decimal = Some(if c == u { other(u) } else { u });
                seen_decimal = c != u;
                seen_thousands = true;
            }
            (None, None) if run != 3 || (i == 1 && digits[0] == '0') => {
                decimal = Some(c);
                seen_decimal = true;
            }
            (None, None) => unsure = Some(c),
        }
        run = 0;
    }
    let decimal = decimal.unwrap_or('.');
    let kept = digits.iter().filter(|&&c| c != other(decimal));
    Some(kept.map(|&c| if c == decimal { '.' } else { c }).collect())
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn values() {
        let near = |text: &str, want: f64| {
            let got = parse(text).unwrap_or(f64::NAN);
            assert!((got - want).abs() <= want.abs() * 1e-12, "{text}: {got}");
        };
        near("4k7", 4700.0);
        near("100nF", 1e-7);
        near("1,000.5V", 1000.5);
        near("1.234.567", 1234567.0);
        near("0,125", 0.125);
        near("1.250", 1.25);
        near(" 5m", 5.0);
        near("10mm", 0.01);
        near("K7", 700.0);
        near("R10", 0.1);
        for text in ["", "U10", "4k7k", "1.2.3", "10 V", "abc", "12x"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }
}
