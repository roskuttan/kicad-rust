//! Numbers that carry their slopes.
//!
//! Long device equations are written once, for the current, and give their derivatives with it.

use std::ops::{Add, Div, Mul, Neg, Sub};

/// A number with its slopes by `N` others.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Dual<const N: usize> {
    pub value: f64,
    pub by: [f64; N],
}

impl<const N: usize> Dual<N> {
    /// One of the numbers that the others depend on.
    pub fn variable(value: f64, place: usize) -> Dual<N> {
        let mut by = [0.0; N];
        by[place] = 1.0;
        Dual { value, by }
    }

    /// The result of a function from its value and slope at this number.
    pub fn chain(self, value: f64, slope: f64) -> Dual<N> {
        Dual { value, by: self.by.map(|by| slope * by) }
    }

    pub fn sqrt(self) -> Dual<N> {
        let root = self.value.sqrt();
        self.chain(root, 0.5 / root)
    }

    pub fn exp(self) -> Dual<N> {
        let grown = self.value.exp();
        self.chain(grown, grown)
    }

    pub fn powf(self, exponent: f64) -> Dual<N> {
        self.chain(self.value.powf(exponent), exponent * self.value.powf(exponent - 1.0))
    }

    pub fn max(self, other: impl Into<Dual<N>>) -> Dual<N> {
        let other = other.into();
        if self.value >= other.value { self } else { other }
    }

    pub fn min(self, other: impl Into<Dual<N>>) -> Dual<N> {
        let other = other.into();
        if self.value <= other.value { self } else { other }
    }
}

impl<const N: usize> From<f64> for Dual<N> {
    fn from(value: f64) -> Dual<N> {
        Dual { value, by: [0.0; N] }
    }
}

impl<const N: usize> Neg for Dual<N> {
    type Output = Dual<N>;
    fn neg(self) -> Dual<N> {
        self.chain(-self.value, -1.0)
    }
}

/// Gives an operator for all pairs of numbers with and without slopes. The formula is for the value
/// and the slopes by both sides.
macro_rules! operator {
    ($trait:ident, $name:ident, |$a:ident, $b:ident| $value:expr, $by_a:expr, $by_b:expr) => {
        #[allow(clippy::suspicious_arithmetic_impl)]
        impl<const N: usize> $trait for Dual<N> {
            type Output = Dual<N>;
            fn $name(self, other: Dual<N>) -> Dual<N> {
                let ($a, $b) = (self.value, other.value);
                let (by_a, by_b): (f64, f64) = ($by_a, $by_b);
                let slope = |place| by_a * self.by[place] + by_b * other.by[place];
                Dual { value: $value, by: std::array::from_fn(slope) }
            }
        }
        impl<const N: usize> $trait<f64> for Dual<N> {
            type Output = Dual<N>;
            fn $name(self, $b: f64) -> Dual<N> {
                let $a = self.value;
                self.chain($value, $by_a)
            }
        }
        impl<const N: usize> $trait<Dual<N>> for f64 {
            type Output = Dual<N>;
            fn $name(self, other: Dual<N>) -> Dual<N> {
                let ($a, $b) = (self, other.value);
                other.chain($value, $by_b)
            }
        }
    };
}

operator!(Add, add, |_a, _b| _a + _b, 1.0, 1.0);
operator!(Sub, sub, |_a, _b| _a - _b, 1.0, -1.0);
operator!(Mul, mul, |a, b| a * b, b, a);
operator!(Div, div, |a, b| a / b, 1.0 / b, -a / (b * b));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slopes_follow_the_rules() {
        let formula = |x: Dual<2>, y: Dual<2>| {
            (2.0 * x + y / x - 1.0).sqrt() * (-y).exp() / (1.0 + y.powf(1.5)) - x * y
        };
        let (x, y) = (1.3, 0.7);
        let at = |x: f64, y: f64| formula(Dual::variable(x, 0), Dual::variable(y, 1));
        let step = 1e-6;
        let by_x = (at(x + step, y).value - at(x - step, y).value) / (2.0 * step);
        let by_y = (at(x, y + step).value - at(x, y - step).value) / (2.0 * step);
        let given = at(x, y).by;
        assert!((given[0] - by_x).abs() < 1e-8 && (given[1] - by_y).abs() < 1e-8);
    }

    #[test]
    fn choices_keep_the_slopes() {
        let x: Dual<1> = Dual::variable(2.0, 0);
        assert_eq!(x.max(1.0), x);
        assert_eq!(x.min(1.0).by, [0.0]);
    }
}
