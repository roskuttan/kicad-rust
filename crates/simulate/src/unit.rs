//! Units of signals, and numbers with them.

const LETTERS: [&str; 11] = ["a", "f", "p", "n", "u", "m", "", "k", "M", "G", "T"];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Unit {
    /// Volts, amperes and seconds, each to a power.
    Of(i8, i8, i8),
    Decibel,
    Degree,
    Celsius,
}

impl Default for Unit {
    fn default() -> Unit {
        Unit::NONE
    }
}

impl Unit {
    pub const NONE: Unit = Unit::Of(0, 0, 0);
    pub const VOLT: Unit = Unit::Of(1, 0, 0);
    pub const AMPERE: Unit = Unit::Of(0, 1, 0);
    pub const WATT: Unit = Unit::Of(1, 1, 0);
    pub const OHM: Unit = Unit::Of(1, -1, 0);
    pub const SECOND: Unit = Unit::Of(0, 0, 1);
    pub const HERTZ: Unit = Unit::Of(0, 0, -1);

    /// Empty if there is no unit, or none with a name.
    pub fn symbol(self) -> &'static str {
        match self {
            Unit::Of(1, 0, 0) => "V",
            Unit::Of(0, 1, 0) => "A",
            Unit::Of(1, 1, 0) => "W",
            Unit::Of(1, -1, 0) => "Ω",
            Unit::Of(-1, 1, 0) => "S",
            Unit::Of(0, 0, 1) => "s",
            Unit::Of(0, 0, -1) => "Hz",
            Unit::Of(1, 1, 1) => "J",
            Unit::Of(0, 1, 1) => "C",
            Unit::Of(1, 0, 1) => "Vs",
            Unit::Of(1, 0, -1) => "V/s",
            Unit::Of(0, 1, -1) => "A/s",
            Unit::Of(-1, 1, 1) => "F",
            Unit::Of(1, -1, 1) => "H",
            Unit::Of(..) => "",
            Unit::Decibel => "dB",
            Unit::Degree => "°",
            Unit::Celsius => "°C",
        }
    }

    /// The unit of `a * b^power`.
    pub(crate) fn times(self, other: Unit, power: i8) -> Unit {
        match (self, other) {
            (Unit::Of(a, b, c), Unit::Of(x, y, z)) => {
                let add = |a: i8, x: i8| a.saturating_add(x.saturating_mul(power));
                Unit::Of(add(a, x), add(b, y), add(c, z))
            }
            _ => Unit::NONE,
        }
    }

    /// A value for people to read: `3.302 mV`.
    pub fn write(self, value: f64) -> String {
        let symbol = self.symbol();
        if !value.is_finite() {
            return "-".to_owned();
        }
        if !matches!(self, Unit::Of(..)) {
            let text = format!("{value:.2}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            let text = if text == "-0" { "0" } else { text };
            return format!("{text} {symbol}");
        }
        // Rounded first, so that 999.96 becomes 1 k and not 1000.
        let rounded = format!("{value:.3e}");
        let (digits, exponent) = rounded.split_once('e').unwrap_or((&rounded, "0"));
        let (digits, exponent) =
            (digits.parse::<f64>().unwrap_or(0.0), exponent.parse::<i32>().unwrap_or(0));
        if digits == 0.0 || exponent < -18 {
            return format!("0 {symbol}").trim_end().to_owned();
        }
        let shift = exponent.rem_euclid(3);
        let Some(letter) = LETTERS.get(((exponent - shift) / 3 + 6) as usize) else {
            return format!("{digits}e{exponent} {symbol}").trim_end().to_owned();
        };
        let text =
            format!("{:.*}", 3 - shift as usize, digits * f64::from(10i32.pow(shift as u32)));
        let text = text.trim_end_matches('0').trim_end_matches('.');
        format!("{text} {letter}{symbol}").trim_end().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_values() {
        for (value, unit, text) in [
            (3.30199, Unit::VOLT, "3.302 V"),
            (-0.00999996, Unit::AMPERE, "-10 mA"),
            (999.96, Unit::OHM, "1 kΩ"),
            (1.5e-13, Unit::WATT, "150 fW"),
            (0.0, Unit::NONE, "0"),
            (2e-15, Unit::AMPERE, "2 fA"),
            (12e3, Unit::NONE, "12 k"),
            (4.5e22, Unit::VOLT, "4.5e22 V"),
            (1e-30, Unit::VOLT, "0 V"),
            (-3.0103, Unit::Decibel, "-3.01 dB"),
            (90.0, Unit::Degree, "90 °"),
            (f64::NAN, Unit::VOLT, "-"),
        ] {
            assert_eq!(unit.write(value), text);
        }
    }

    #[test]
    fn multiplies_units() {
        assert_eq!(Unit::VOLT.times(Unit::AMPERE, 1), Unit::WATT);
        assert_eq!(Unit::VOLT.times(Unit::AMPERE, -1), Unit::OHM);
        assert_eq!(Unit::VOLT.times(Unit::VOLT, -1), Unit::NONE);
        assert_eq!(Unit::VOLT.times(Unit::Decibel, 1), Unit::NONE);
    }
}
