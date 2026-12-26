//! How tips write numbers.

use ecad_geom::{MM, Nm};

/// A number with at most so many digits behind the point, and none that say nothing.
pub fn number(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_owned(),
        false => text,
    }
}

/// A length on the board, such as `0.35 mm`.
pub fn size(length: Nm) -> String {
    format!("{} mm", number(f64::from(length) / f64::from(MM), 3))
}

/// With a large first letter, for the start of a sentence.
pub fn capital(words: &str) -> String {
    let mut all = words.chars();
    all.next().map_or(String::new(), |c| c.to_uppercase().chain(all).collect())
}

/// Such as `1 track` or `3 tracks`.
pub fn count(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

/// Such as `C1, C2 and 5 more`.
pub fn list(all: &[&str]) -> String {
    const MOST: usize = 8;
    match all.len() {
        n if n > MOST => format!("{} and {} more", all[..MOST - 1].join(", "), n + 1 - MOST),
        _ => all.join(", "),
    }
}

/// The name of a net without the sheets it is on. A net that is named after a pin, such as
/// `Net-(U6-SW-Pad2)`, becomes `U6 SW`.
pub fn net(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or("");
    let pin = name.strip_prefix("Net-(").and_then(|n| n.strip_suffix(')'));
    let Some((part, pin)) = pin.and_then(|p| p.split_once('-')) else { return last.to_owned() };
    match pin.strip_prefix("Pad") {
        Some(number) => format!("{part} pad {number}"),
        None => format!("{part} {}", pin.split("-Pad").next().unwrap_or(pin)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_nets_are_called() {
        for (name, short) in [
            ("/USB/D+", "D+"),
            ("GND", "GND"),
            ("Net-(U6-SW)", "U6 SW"),
            ("Net-(IC29-SW-Pad10)", "IC29 SW"),
            ("Net-(C408-Pad1)", "C408 pad 1"),
        ] {
            assert_eq!(net(name), short);
        }
    }

    #[test]
    fn writes_short_numbers() {
        assert_eq!(number(103.499_999, 0), "103");
        assert_eq!(number(10.0, 1), "10");
        assert_eq!(number(0.0, 0), "0");
        assert_eq!(
            (size(350_000), size(127_000), size(2_000_000)),
            ("0.35 mm".into(), "0.127 mm".into(), "2 mm".into())
        );
        assert_eq!((count(1, "place"), count(2, "place")), ("1 place".into(), "2 places".into()));
    }
}
