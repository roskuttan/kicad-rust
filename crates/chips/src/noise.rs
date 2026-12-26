//! The noise of sensors. It is the same each time, so that a run can be repeated.

/// Makes numbers around zero whose usual size is 1.
#[derive(Clone, Copy, Debug)]
pub struct Noise(u64);

impl Noise {
    pub fn new(seed: u64) -> Noise {
        Noise(seed | 1)
    }

    /// Between 0 and 1.
    fn even(&mut self) -> f64 {
        // xorshift64*, Vigna.
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// Spread as the heat of the world makes it (Box and Muller).
    pub fn next(&mut self) -> f64 {
        let (a, b) = (self.even().max(1e-300), self.even());
        (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_spread_as_it_should_be() {
        let mut noise = Noise::new(7);
        let all: Vec<f64> = (0..100_000).map(|_| noise.next()).collect();
        let mean = all.iter().sum::<f64>() / 1e5;
        let size = (all.iter().map(|v| v * v).sum::<f64>() / 1e5).sqrt();
        assert!(mean.abs() < 0.01 && (size - 1.0).abs() < 0.01, "{mean} {size}");
        let far = all.iter().filter(|v| v.abs() > 2.0).count() as f64 / 1e5;
        assert!((far - 0.0455).abs() < 0.003, "{far}");
    }
}
