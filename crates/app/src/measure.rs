//! Reads lengths as people type them: `0.25`, `10 mil`, `1.27 * 3 + 0.1in`.

use crate::facts::Unit;
use ecad_geom::Nm;

/// Reads a length. Numbers without a unit are in `unit`.
pub fn length(text: &str, unit: Unit) -> Option<Nm> {
    let nm = calculate(text, unit)?.round();
    (nm.abs() < i32::MAX as f64 / 2.0).then_some(nm as Nm)
}

/// Reads an angle in degrees.
pub fn angle(text: &str) -> Option<f64> {
    let text = text.trim().trim_end_matches('°');
    let v: f64 = text.trim_end().replace(',', ".").parse().ok()?;
    v.is_finite().then_some(v)
}

fn calculate(text: &str, unit: Unit) -> Option<f64> {
    let mut reader = Reader { rest: text, unit };
    let sum = reader.sum()?;
    (reader.next().is_none() && sum.nm.is_finite()).then(|| sum.as_length(unit))
}

/// A number, which is a length once a unit was named.
#[derive(Clone, Copy)]
struct Value {
    nm: f64,
    is_length: bool,
}

impl Value {
    fn as_length(self, unit: Unit) -> f64 {
        if self.is_length { self.nm } else { self.nm * unit.size() }
    }
}

struct Reader<'a> {
    rest: &'a str,
    unit: Unit,
}

impl Reader<'_> {
    fn next(&mut self) -> Option<char> {
        self.rest = self.rest.trim_start();
        self.rest.chars().next()
    }

    fn takes(&mut self, wanted: char) -> bool {
        let found = self.next() == Some(wanted);
        if found {
            self.rest = &self.rest[wanted.len_utf8()..];
        }
        found
    }

    fn sum(&mut self) -> Option<Value> {
        let mut all = self.product()?;
        loop {
            let sign = match () {
                () if self.takes('+') => 1.0,
                () if self.takes('-') => -1.0,
                () => return Some(all),
            };
            let next = self.product()?;
            all = match (all.is_length, next.is_length) {
                (false, false) => Value { nm: all.nm + sign * next.nm, ..all },
                _ => Value {
                    nm: all.as_length(self.unit) + sign * next.as_length(self.unit),
                    is_length: true,
                },
            };
        }
    }

    fn product(&mut self) -> Option<Value> {
        let mut all = self.factor()?;
        loop {
            let divide = match () {
                () if self.takes('*') => false,
                () if self.takes('/') => true,
                () => return Some(all),
            };
            let next = self.factor()?;
            if next.is_length && (divide || all.is_length) {
                return None;
            }
            let nm = if divide { all.nm / next.nm } else { all.nm * next.nm };
            all = Value { nm, is_length: all.is_length || next.is_length };
        }
    }

    fn factor(&mut self) -> Option<Value> {
        if self.takes('-') {
            let v = self.factor()?;
            return Some(Value { nm: -v.nm, ..v });
        }
        if self.takes('(') {
            let v = self.sum()?;
            return self.takes(')').then_some(v);
        }
        self.next();
        let end = self.rest.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',');
        let (number, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        let v: f64 = number.replace(',', ".").parse().ok()?;
        self.rest = rest.trim_start();
        let end = self.rest.find(|c: char| !c.is_alphabetic() && c != '"');
        let (name, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        let size = match name {
            "" => return Some(Value { nm: v, is_length: false }),
            "mm" => 1e6,
            "um" | "µm" | "μm" => 1e3,
            "cm" => 1e7,
            "mil" | "mils" | "th" | "thou" => Unit::Mil.size(),
            "in" | "inch" | "\"" => Unit::Inch.size(),
            _ => return None,
        };
        self.rest = rest;
        Some(Value { nm: v * size, is_length: true })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lengths_with_and_without_units() {
        let mm = |t| length(t, Unit::Millimetre);
        assert_eq!(mm("0.25"), Some(250_000));
        assert_eq!(mm(" 0,25 mm "), Some(250_000));
        assert_eq!(mm("10mil"), Some(254_000));
        assert_eq!(length("10", Unit::Mil), Some(254_000));
        assert_eq!(length("1mm", Unit::Inch), Some(1_000_000));
        assert_eq!(mm("-3"), Some(-3_000_000));
    }

    #[test]
    fn calculates() {
        let mm = |t| length(t, Unit::Millimetre);
        assert_eq!(mm("1.27 * 3 + 100mil"), Some(6_350_000));
        assert_eq!(mm("(1 + 2) / 4"), Some(750_000));
        assert_eq!(mm("1in - 0.4"), Some(25_000_000));
        assert_eq!(mm("2 * 3 mm"), Some(6_000_000));
    }

    #[test]
    fn refuses_the_rest() {
        for t in ["", "x", "1 2", "1..2", "3 apples", "1/0", "2mm*3mm", "(1", "1)", "9999999"] {
            assert_eq!(length(t, Unit::Millimetre), None, "{t}");
        }
        assert_eq!((angle("90°"), angle("-12,5"), angle("x")), (Some(90.0), Some(-12.5), None));
    }
}
