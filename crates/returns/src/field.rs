//! How much currents in flat squares and in thin wires act on each other, in nanohenries. All lengths are in
//! millimetres.

/// The magnetic constant over 4 pi, in nanohenries per millimetre.
pub const BY: f64 = 0.1;

/// The mean of 1/r from a point to a square with a side of 1 around the origin.
fn over_square(x: f64, y: f64, z: f64) -> f64 {
    let corner = |a: f64, b: f64| {
        let r = (a * a + b * b + z * z).sqrt();
        let log = |v: f64, w: f64| {
            // Without taking away numbers that are nearly equal.
            let sum = if w >= 0.0 { w + r } else { (v * v + z * z) / (r - w) };
            if v == 0.0 { 0.0 } else { v * sum.max(1e-300).ln() }
        };
        let turn = if z == 0.0 { 0.0 } else { z * (a * b / (z * r)).atan() };
        log(a, b) + log(b, a) - turn
    };
    corner(x + 0.5, y + 0.5) - corner(x - 0.5, y + 0.5) - corner(x + 0.5, y - 0.5) + corner(x - 0.5, y - 0.5)
}

/// The mean of 1/r between two squares with a side of 1 that are so far apart.
pub fn between_squares(x: f64, y: f64, z: f64) -> f64 {
    const AT: [(f64, f64); 4] = [
        (-0.430_568_155_797_026_3, 0.173_927_422_568_726_93),
        (-0.169_990_521_792_428_13, 0.326_072_577_431_273_07),
        (0.169_990_521_792_428_13, 0.326_072_577_431_273_07),
        (0.430_568_155_797_026_3, 0.173_927_422_568_726_93),
    ];
    let far = x.abs().max(y.abs());
    if far > 6.0 {
        return 1.0 / (x * x + y * y + z * z).sqrt();
    }
    let mut sum = 0.0;
    for (dx, by) in AT {
        for (dy, also) in AT {
            sum += by * also * over_square(x + dx, y + dy, z);
        }
    }
    sum
}

/// A straight wire with a current of one ampere from `a` to `b`. `thick` is the radius that a round one had to
/// have to act the same on itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Wire {
    pub a: [f64; 3],
    pub b: [f64; 3],
    pub thick: f64,
    pub amps: f64,
}

impl Wire {
    pub fn length(&self) -> f64 {
        (0..3).map(|i| (self.b[i] - self.a[i]).powi(2)).sum::<f64>().sqrt()
    }

    /// The integral of 1/r along the wire, seen from a point.
    pub fn seen_from(&self, p: [f64; 3]) -> f64 {
        let length = self.length().max(1e-9);
        let along = |i: usize| (self.b[i] - self.a[i]) / length;
        let from: [f64; 3] = std::array::from_fn(|i| p[i] - self.a[i]);
        let s: f64 = (0..3).map(|i| from[i] * along(i)).sum();
        let far: f64 = from.iter().map(|v| v * v).sum::<f64>() - s * s;
        let rho = (far.max(0.0) + self.thick * self.thick).sqrt();
        ((length - s) / rho).asinh() + (s / rho).asinh()
    }
}

/// Between two upright wires `far` apart that go from the first to the second height.
pub fn between_upright(far: f64, one: [f64; 2], other: [f64; 2]) -> f64 {
    let f = |u: f64| u * (u / far).asinh() - (u * u + far * far).sqrt();
    BY * (f(one[1] - other[0]) - f(one[1] - other[1]) - f(one[0] - other[0]) + f(one[0] - other[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squares_as_in_books() {
        // The mean of 1/r inside of one square: 4 ln(1 + sqrt 2) - 4 (sqrt 2 - 1) / 3.
        let own = 4.0 * (1.0 + 2f64.sqrt()).ln() - 4.0 * (2f64.sqrt() - 1.0) / 3.0;
        assert!((between_squares(0.0, 0.0, 0.0) / own - 1.0).abs() < 0.01);
        // From far away a square is a point, and nothing jumps where the way to work it out changes.
        let near = between_squares(6.0, 2.0, 0.3);
        assert!((near * (36.0f64 + 4.0 + 0.09).sqrt() - 1.0).abs() < 0.003, "{near}");
    }

    #[test]
    fn a_hole_as_in_books() {
        // Two wires that carry a current to and back: mu / pi * l * ln(d / r), for long ones.
        let (length, far, radius) = (1000.0, 1.0, 0.1);
        let own = between_upright(radius, [0.0, length], [0.0, length]);
        let both = between_upright(far, [0.0, length], [0.0, length]);
        let per_mm = 2.0 * (own - both) / length;
        assert!((per_mm / (0.4 * (far / radius).ln()) - 1.0).abs() < 0.01, "{per_mm}");
        let wire = Wire { a: [0.0; 3], b: [0.0, 0.0, 10.0], thick: 0.0, amps: 1.0 };
        assert!((wire.seen_from([0.0, 1000.0, 5.0]) - 0.01).abs() < 1e-5);
    }
}
