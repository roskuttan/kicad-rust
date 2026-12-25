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

/// Such as `1 track` or `3 tracks`.
pub fn count(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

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
