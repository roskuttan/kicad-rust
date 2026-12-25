use std::fmt;
use std::ops::{Mul, Sub};
use std::str::FromStr;

/// A dimension in millimetres with its limits, as a datasheet gives it.
///
/// Reads `3.9`, `3.8..4.0`, `3.8...3.9...4.0`, `3.9±0.1`, `3.9+/-0.1` and `3.9 +0.1 -0.2`.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Size {
    pub min: f64,
    pub nominal: f64,
    pub max: f64,
    /// How much it varies when it is made of others that vary independently. For a plain one, this
    /// is `max - min`.
    varies: f64,
}

impl Size {
    pub fn new(min: f64, nominal: f64, max: f64) -> Size {
        Size { min, nominal, max, varies: max - min }
    }

    pub fn exact(value: f64) -> Size {
        Size::new(value, value, value)
    }

    pub fn between(min: f64, max: f64) -> Size {
        Size::new(min, (min + max) / 2.0, max)
    }

    pub fn within(nominal: f64, tolerance: f64) -> Size {
        Size::new(nominal - tolerance, nominal, nominal + tolerance)
    }

    /// The limits that are likely, which are closer together than those that are possible.
    pub(crate) fn likely(&self) -> (f64, f64, f64) {
        let less = (self.max - self.min - self.varies) / 2.0;
        (self.min + less, self.max - less, self.varies)
    }

    fn varying(min: f64, max: f64, varies: f64) -> Size {
        Size { varies: varies.min(max - min), ..Size::between(min, max) }
    }

    /// Whether it can be the size of something.
    pub fn is_real(&self) -> bool {
        let all = [self.min, self.nominal, self.max];
        all.iter().all(|v| v.is_finite() && (0.0..=500.0).contains(v))
            && self.min <= self.nominal
            && self.nominal <= self.max
    }
}

impl Sub for Size {
    type Output = Size;
    fn sub(self, o: Size) -> Size {
        Size::varying(self.min - o.max, self.max - o.min, self.varies.hypot(o.varies))
    }
}

impl Mul<f64> for Size {
    type Output = Size;
    fn mul(self, n: f64) -> Size {
        Size::varying(self.min * n, self.max * n, self.varies * n.sqrt())
    }
}

/// The text is not a dimension.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NotASize(pub String);

impl fmt::Display for NotASize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "'{}' is not a size. Write it like 3.9, 3.8..4.0 or 3.9±0.1", self.0)
    }
}

impl std::error::Error for NotASize {}

impl FromStr for Size {
    type Err = NotASize;

    fn from_str(text: &str) -> Result<Size, NotASize> {
        let wrong = || NotASize(text.trim().to_owned());
        let plain: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        let plain = plain.trim_end_matches("mm").replace("+/-", "±").replace("...", "..");
        // A comma is a point in many countries.
        let plain = plain.replace(',', ".").replace(['–', '—'], "..");
        let number = |t: &str| t.parse::<f64>().map_err(|_| wrong());
        let size = if let Some((nominal, tolerance)) = plain.split_once('±') {
            Size::within(number(nominal)?, number(tolerance)?)
        } else if let Some((nominal, after)) =
            plain.split_once(['+', '-']).filter(|(n, _)| !n.is_empty())
        {
            // Both tolerances, in any order.
            let (one, other) = after.split_once(['+', '-']).ok_or_else(wrong)?;
            let (one, other, nominal) = (number(one)?, number(other)?, number(nominal)?);
            let plus_first = plain.find('+') < plain.find('-');
            let (more, less) = if plus_first { (one, other) } else { (other, one) };
            if !plain.contains('+') || !plain.contains('-') {
                return Err(wrong());
            }
            Size::new(nominal - less, nominal, nominal + more)
        } else {
            let parts = plain.split("..").map(number).collect::<Result<Vec<_>, _>>()?;
            match parts[..] {
                [value] => Size::exact(value),
                [min, max] => Size::between(min, max),
                [min, nominal, max] => Size::new(min, nominal, max),
                _ => return Err(wrong()),
            }
        };
        if size.is_real() { Ok(size) } else { Err(wrong()) }
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.min == self.max {
            write!(f, "{}", self.nominal)
        } else {
            write!(f, "{}..{}..{}", self.min, self.nominal, self.max)
        }
    }
}
