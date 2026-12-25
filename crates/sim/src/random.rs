//! Random numbers that are the same in each run.

pub struct Random(u64);

impl Random {
    /// Different seeds give different numbers.
    pub fn new(seed: u64) -> Random {
        Random(seed.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    /// Evenly spread between 0 and 1, without 0.
    pub fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    /// With a normal distribution around 0 and a deviation of 1.
    pub fn normal(&mut self) -> f64 {
        let radius = (-2.0 * self.unit().ln()).sqrt();
        radius * (std::f64::consts::TAU * self.unit()).cos()
    }

    /// The time until something happens that happens every `mean` on average.
    pub fn wait(&mut self, mean: f64) -> f64 {
        -mean * self.unit().ln()
    }

    /// How often something happens that happens `mean` times on average.
    pub fn count(&mut self, mean: f64) -> f64 {
        let (limit, mut product, mut count) = ((-mean).exp(), self.unit(), 0.0);
        while product > limit {
            product *= self.unit();
            count += 1.0;
        }
        count
    }

    /// Noise whose power falls with frequency to the power of `alpha`, after N. J. Kasdin,
    /// "Discrete simulation of colored noise and stochastic processes".
    pub fn colored(&mut self, count: usize, amplitude: f64, alpha: f64) -> Vec<f64> {
        let size = (2 * count).next_power_of_two();
        let mut filter = vec![(0.0, 0.0); size];
        let mut white = vec![(0.0, 0.0); size];
        let mut factor = 1.0;
        for i in 0..count {
            if i > 0 {
                factor *= (0.5 * alpha + i as f64 - 1.0) / i as f64;
            }
            filter[i].0 = factor;
            white[i].0 = amplitude * self.normal();
        }
        transform(&mut filter, 1.0);
        transform(&mut white, 1.0);
        for (white, filter) in white.iter_mut().zip(&filter) {
            *white =
                (white.0 * filter.0 - white.1 * filter.1, white.0 * filter.1 + white.1 * filter.0);
        }
        transform(&mut white, -1.0);
        white[..count].iter().map(|value| value.0 / size as f64).collect()
    }
}

/// The Fourier transform of complex numbers, whose count must be a power of two.
fn transform(values: &mut [(f64, f64)], sign: f64) {
    let size = values.len();
    let bits = size.trailing_zeros();
    for i in 0..size {
        let j = i.reverse_bits() >> (usize::BITS - bits).min(usize::BITS - 1);
        if i < j {
            values.swap(i, j);
        }
    }
    let mut half = 1;
    while half < size {
        for k in 0..half {
            let (sin, cos) = (-sign * std::f64::consts::PI * k as f64 / half as f64).sin_cos();
            for i in (k..size).step_by(2 * half) {
                let (a, b) = (values[i], values[i + half]);
                let b = (b.0 * cos - b.1 * sin, b.0 * sin + b.1 * cos);
                values[i] = (a.0 + b.0, a.1 + b.1);
                values[i + half] = (a.0 - b.0, a.1 - b.1);
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spreads() {
        let mut random = Random::new(1);
        let values: Vec<f64> = (0..20_000).map(|_| random.normal()).collect();
        let mean = values.iter().sum::<f64>() / 20_000.0;
        let square = values.iter().map(|v| v * v).sum::<f64>() / 20_000.0;
        assert!(mean.abs() < 0.03 && (square - 1.0).abs() < 0.05, "{mean} {square}");
        let waits = (0..20_000).map(|_| random.wait(3.0)).sum::<f64>() / 20_000.0;
        assert!((waits - 3.0).abs() < 0.1, "{waits}");
    }

    #[test]
    fn transforms_there_and_back() {
        let mut values: Vec<_> = (0..64).map(|i| (f64::from(i * i % 17), 1.0)).collect();
        let before = values.clone();
        transform(&mut values, 1.0);
        transform(&mut values, -1.0);
        for (a, b) in values.iter().zip(&before) {
            assert!((a.0 / 64.0 - b.0).abs() < 1e-12 && (a.1 / 64.0 - b.1).abs() < 1e-12);
        }
    }

    /// Noise without a slope is the white noise itself.
    #[test]
    fn white_noise_stays_white() {
        let colored = Random::new(5).colored(100, 2.0, 0.0);
        let mut random = Random::new(5);
        for value in colored {
            assert!((value - 2.0 * random.normal()).abs() < 1e-12);
        }
    }
}
