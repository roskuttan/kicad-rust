//! Numbers with SPICE's suffixes: `10k`, `4.7uF`, `1Meg`, `2n2`.

/// Reads the number at the start of `text`. Returns it with the length of its digits and suffix,
/// any unit after them included.
pub fn number(text: &str) -> Option<(f64, usize)> {
    let bytes = text.as_bytes();
    let (digits, mut at) = mantissa(bytes)?;
    let mut exponent = 0;
    if matches!(bytes.get(at), Some(b'e' | b'E' | b'd' | b'D')) {
        let sign = usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
        let from = at + 1 + sign;
        let len = bytes[from.min(bytes.len())..].iter().take_while(|b| b.is_ascii_digit()).count();
        if len > 0 {
            exponent = text[at + 1..from + len].parse::<i32>().unwrap_or(0);
            at = from + len;
        }
    }
    let (power, factor) = scale(&bytes[at..]);
    let end = at + bytes[at..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
    Some((join(digits, exponent + power) * factor, end))
}

/// Reads a whole word as a number. What follows the suffix does not matter, as in `2200uF_63V`.
pub fn word(text: &str) -> Option<f64> {
    number(text).map(|(value, _)| value)
}

/// Reads a word where a suffix may stand in for the decimal point, as in `4k7` and `0R33`.
pub fn part_value(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let (digits, at) = mantissa(bytes)?;
    if !digits.contains('.') {
        let (power, skip) = match bytes.get(at).map(u8::to_ascii_lowercase) {
            Some(b'r') => (0, 1),
            Some(b'l') => (-3, 1),
            Some(b'm') if is_meg(&bytes[at..]) => (6, 3),
            Some(b't' | b'g' | b'k' | b'm' | b'u' | b'n' | b'p' | b'f' | b'a') => {
                (scale(&bytes[at..]).0, 1)
            }
            Some(_) => return word(text),
            None => (0, 0),
        };
        let rest = &text[at + skip..];
        if skip > 0 && !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            return Some(join(&format!("{digits}.{rest}"), power));
        }
    }
    word(text)
}

/// The digits at the start with their sign and point, and where they end.
fn mantissa(bytes: &[u8]) -> Option<(&str, usize)> {
    let count = |from: usize| bytes[from..].iter().take_while(|b| b.is_ascii_digit()).count();
    let start = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = count(start);
    let mut at = start + whole;
    let mut part = 0;
    if bytes.get(at) == Some(&b'.') {
        part = count(at + 1);
        at += 1 + part;
    }
    let text = std::str::from_utf8(&bytes[..at]).ok()?;
    (whole + part > 0).then_some((text, at))
}

fn is_meg(rest: &[u8]) -> bool {
    rest.len() >= 3 && rest[..3].eq_ignore_ascii_case(b"meg")
}

/// The power of ten that a suffix stands for, and a factor for mils.
fn scale(rest: &[u8]) -> (i32, f64) {
    let power = match rest.first().map(u8::to_ascii_lowercase) {
        Some(b't') => 12,
        Some(b'g') => 9,
        Some(b'k') => 3,
        Some(b'm') if is_meg(rest) => 6,
        Some(b'm') if rest.len() >= 3 && rest[..3].eq_ignore_ascii_case(b"mil") => {
            return (-6, 25.4);
        }
        Some(b'm') => -3,
        Some(b'u') => -6,
        Some(b'n') => -9,
        Some(b'p') => -12,
        Some(b'f') => -15,
        Some(b'a') => -18,
        _ => 0,
    };
    (power, 1.0)
}

fn join(digits: &str, power: i32) -> f64 {
    format!("{digits}e{power}").parse().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes() {
        for (text, value) in [
            ("10k", 10e3),
            ("-1.5", -1.5),
            (".5", 0.5),
            ("5.", 5.0),
            ("1Meg", 1e6),
            ("1megohm", 1e6),
            ("1M", 1e-3),
            ("2200uF_63V", 2200e-6),
            ("1e-3", 1e-3),
            ("1e3k", 1e6),
            ("1.5E+2", 150.0),
            ("2ns", 2e-9),
            ("1F", 1e-15),
            ("1mil", 25.4e-6),
            ("5V", 5.0),
            ("1e", 1.0),
        ] {
            let read = word(text).unwrap();
            assert!((read - value).abs() <= 1e-15 * value.abs(), "{text}: {read}");
        }
        assert_eq!(word("abc"), None);
        assert_eq!(word("-"), None);
        assert_eq!(word("."), None);
        assert_eq!(number("10kOhm*2"), Some((10e3, 6)));
    }

    #[test]
    fn suffix_as_the_point() {
        for (text, value) in [
            ("4k7", 4700.0),
            ("0R33", 0.33),
            ("47R", 47.0),
            ("2n2", 2.2e-9),
            ("1meg5", 1.5e6),
            ("5k6", 5600.0),
            ("10k", 10e3),
            ("1.5k", 1500.0),
            ("1e12", 1e12),
        ] {
            assert_eq!(part_value(text), Some(value), "{text}");
        }
    }
}
