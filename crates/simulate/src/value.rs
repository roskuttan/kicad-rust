//! Numbers with unit prefixes. In fields of a schematic `M` is mega and `m` milli. SPICE does not
//! tell capitals from small letters: there `M` is milli, and mega is `Meg`.

/// How a number is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Notation {
    /// As in the fields of a schematic.
    Si,
    Spice,
}

const SI: [(&str, i32); 13] = [
    ("a", -18),
    ("f", -15),
    ("p", -12),
    ("n", -9),
    ("u", -6),
    ("m", -3),
    ("k", 3),
    ("K", 3),
    ("M", 6),
    ("G", 9),
    ("T", 12),
    ("P", 15),
    ("E", 18),
];

/// `meg` has to come before `m`.
const SPICE: [(&str, i32); 9] = [
    ("f", -15),
    ("p", -12),
    ("n", -9),
    ("u", -6),
    ("meg", 6),
    ("m", -3),
    ("k", 3),
    ("g", 9),
    ("t", 12),
];

/// The digits of a number and its power of ten.
fn parse(text: &str, notation: Notation) -> Option<(f64, i32)> {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let sign = usize::from(text.starts_with(['+', '-']));
    let whole = digits(&text[sign..]);
    let mut at = sign + whole;
    if text[at..].starts_with('.') {
        let part = digits(&text[at + 1..]);
        // More digits than this are no number a person typed.
        if part > 18 {
            return None;
        }
        at += 1 + part;
    }
    if at == 0 || whole > 18 || text[..at] == *"+" {
        return None;
    }
    let number = text[..at].parse().unwrap_or(0.0);
    let mut power = 0;
    let mut rest = &text[at..];
    if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
        let sign = usize::from(exponent.starts_with(['+', '-']));
        let end = sign + digits(&exponent[sign..]);
        power = exponent[..end].parse().ok()?;
        rest = &exponent[end..];
    }
    let (prefix, garbage) = match notation {
        Notation::Si => (SI.iter().find(|(p, _)| rest.starts_with(p)), false),
        Notation::Spice => {
            let lower = rest.to_ascii_lowercase();
            (SPICE.iter().find(|(p, _)| lower.starts_with(p)), true)
        }
    };
    if let Some((letters, exponent)) = prefix {
        power += exponent;
        rest = &rest[letters.len()..];
    }
    let done = rest.is_empty() || garbage && rest.bytes().all(|b| b.is_ascii_alphabetic());
    done.then_some((number, power))
}

/// The prefix for a power of ten, and the power that it stands for.
fn prefix(power: f64, to: Notation) -> (&'static str, i32) {
    let si = to == Notation::Si;
    match power {
        p if si && (-18.0..=-15.0).contains(&p) => ("a", -18),
        p if (-15.0..-12.0).contains(&p) => ("f", -15),
        p if (-12.0..-9.0).contains(&p) => ("p", -12),
        p if (-9.0..-6.0).contains(&p) => ("n", -9),
        p if (-6.0..-3.0).contains(&p) => ("u", -6),
        p if (-3.0..0.0).contains(&p) => ("m", -3),
        p if (3.0..6.0).contains(&p) => ("k", 3),
        p if (6.0..9.0).contains(&p) => (if si { "M" } else { "Meg" }, 6),
        p if (9.0..12.0).contains(&p) => ("G", 9),
        p if (12.0..15.0).contains(&p) => ("T", 12),
        p if si && (15.0..18.0).contains(&p) => ("P", 15),
        p if si && (18.0..=21.0).contains(&p) => ("E", 18),
        _ => ("", 0),
    }
}

/// Writes a number in another notation. Text that is no number stays as it is.
pub fn convert(text: &str, from: Notation, to: Notation) -> String {
    let Some((number, power)) = parse(&text.replace(',', "."), from) else {
        return text.to_owned();
    };
    let (letters, by) = prefix(f64::from(power), to);
    format!("{}{letters}", general(number * 10f64.powi(power - by)))
}

/// A value of a schematic for a netlist.
pub fn to_spice(text: &str) -> String {
    match is_plain(text) {
        true => text.to_owned(),
        false => convert(text, Notation::Si, Notation::Spice),
    }
}

/// Whether both notations agree on this number.
pub(crate) fn is_plain(text: &str) -> bool {
    text.bytes().all(|b| b == b'.' || b.is_ascii_digit())
}

/// Reads a value of a schematic.
pub fn number(text: &str) -> Option<f64> {
    parse(text, Notation::Si).map(|(number, power)| number * 10f64.powi(power))
}

/// Writes a number with a unit prefix, `4.7u`.
pub fn short(value: f64) -> String {
    let (letters, by) = prefix(value.abs().log10(), Notation::Si);
    format!("{}{letters}", general(value / 10f64.powi(by)))
}

/// Writes a number with six digits as C does for `%g`.
pub(crate) fn general(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return if value == 0.0 { "0".to_owned() } else { value.to_string().to_lowercase() };
    }
    let text = format!("{value:.5e}");
    let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let trim = |text: &str| match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_owned(),
        false => text.to_owned(),
    };
    if (-4..6).contains(&exponent) {
        return trim(&format!("{value:.*}", (5 - exponent) as usize));
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{}e{sign}{:02}", trim(digits), exponent.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_numbers_for_spice() {
        for (from, to) in [
            ("1M", "1Meg"),
            ("0.5", "0.5"),
            ("1e-3", "1m"),
            ("4,7k", "4.7k"),
            ("-10u", "-10u"),
            ("1e12", "1T"),
            ("100E-9", "100n"),
            (".5m", "0.5m"),
            ("1Meg", "1Meg"),
            ("{r}", "{r}"),
            ("10 k", "10 k"),
            ("1E", "1E"),
            ("", ""),
        ] {
            assert_eq!(to_spice(from), to, "{from}");
        }
    }

    #[test]
    fn reads_numbers_of_libraries() {
        let read = |text| convert(text, Notation::Spice, Notation::Si);
        assert_eq!(read("1MEG"), "1M");
        assert_eq!(read("1M"), "1m");
        assert_eq!(read("100uF"), "100u");
        assert_eq!(read("2.55e-9"), "2.55n");
        assert_eq!(read("abc"), "abc");
    }

    #[test]
    fn writes_six_digits() {
        assert_eq!(general(1234567.0), "1.23457e+06");
        assert_eq!(general(0.00001), "1e-05");
        assert_eq!(general(100000.0), "100000");
        assert_eq!(general(0.0001234), "0.0001234");
        assert_eq!(short(4.7e-6), "4.7u");
        assert_eq!(short(0.1), "100m");
    }
}
