//! Numbers as KiCad writes them in its messages.

/// What a number measures. A million of the units that boards count in make one of these.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Unit {
    Mm,
    Ps,
}

impl Unit {
    pub fn write(self, v: f64) -> String {
        self.short(v) + self.name()
    }

    /// Two numbers that are not the same. If they would look alike, both get more digits.
    pub fn pair(self, a: f64, b: f64) -> [String; 2] {
        let texts = [a, b].map(|v| self.short(v));
        let texts = if texts[0] == texts[1] { [a, b].map(exact) } else { texts };
        texts.map(|t| t + self.name())
    }

    fn name(self) -> &'static str {
        if self == Unit::Mm { " mm" } else { " ps" }
    }

    fn short(self, v: f64) -> String {
        let v = v / 1e6;
        let text = if self == Unit::Mm { format!("{v:.4}") } else { format!("{v:.2}") };
        // Tiny numbers would look like nothing.
        let is_blank = !text.bytes().any(|b| (b'1'..=b'9').contains(&b));
        if v != 0.0 && is_blank { scientific(v) } else { text }
    }
}

/// A single length.
pub(crate) fn distance(v: f64) -> String {
    Unit::Mm.write(v)
}

fn scientific(v: f64) -> String {
    let text = format!("{v:.3e}");
    let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
    let power: i32 = power.parse().unwrap_or(0);
    format!("{digits}e{}{:02}", if power < 0 { '-' } else { '+' }, power.abs())
}

fn exact(v: f64) -> String {
    let text = format!("{:.10}", v / 1e6);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Two lengths that are not the same.
pub(crate) fn pair(a: impl Into<f64>, b: impl Into<f64>) -> [String; 2] {
    Unit::Mm.pair(a.into(), b.into())
}

/// The same for two angles in degrees.
pub(crate) fn angles(a: f64, b: f64) -> [String; 2] {
    let texts = [a, b].map(|v| format!("{v:.1}°"));
    let exact = |v: f64| {
        let text = format!("{v:.8}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned() + "°"
    };
    if texts[0] == texts[1] { [a, b].map(exact) } else { texts }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_look_as_in_kicad() {
        assert_eq!(pair(200_000, 150_000), ["0.2000 mm", "0.1500 mm"]);
        assert_eq!(pair(300_000, 1), ["0.3000 mm", "1.000e-06 mm"]);
        assert_eq!(pair(200_000, 199_999), ["0.2 mm", "0.199999 mm"]);
        assert_eq!(pair(0, -1_250_000), ["0.0000 mm", "-1.2500 mm"]);
        assert_eq!(Unit::Ps.pair(5e6, 1_234_567.0), ["5.00 ps", "1.23 ps"]);
        assert_eq!(angles(90.0, 45.0), ["90.0°", "45.0°"]);
        assert_eq!(angles(90.0, 89.99), ["90°", "89.99°"]);
    }
}
