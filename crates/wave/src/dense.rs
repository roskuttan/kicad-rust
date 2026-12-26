//! Small square matrices of complex numbers.

use ecad_sim::Complex;

pub const ZERO: Complex = Complex::new(0.0, 0.0);
pub const ONE: Complex = Complex::new(1.0, 0.0);

/// Row by row.
#[derive(Clone, PartialEq, Debug)]
pub struct Square {
    pub size: usize,
    pub values: Vec<Complex>,
}

impl Square {
    pub fn zero(size: usize) -> Square {
        Square { size, values: vec![ZERO; size * size] }
    }

    pub fn one(size: usize) -> Square {
        Square::from_fn(size, |i, j| if i == j { ONE } else { ZERO })
    }

    pub fn from_fn(size: usize, of: impl Fn(usize, usize) -> Complex) -> Square {
        Square { size, values: (0..size * size).map(|k| of(k / size, k % size)).collect() }
    }

    pub fn at(&self, row: usize, column: usize) -> Complex {
        self.values[row * self.size + column]
    }

    pub fn at_mut(&mut self, row: usize, column: usize) -> &mut Complex {
        &mut self.values[row * self.size + column]
    }

    pub fn plus(&self, other: &Square) -> Square {
        let values = self.values.iter().zip(&other.values).map(|(&a, &b)| a + b).collect();
        Square { size: self.size, values }
    }

    pub fn minus(&self, other: &Square) -> Square {
        let values = self.values.iter().zip(&other.values).map(|(&a, &b)| a - b).collect();
        Square { size: self.size, values }
    }

    pub fn scaled(&self, by: Complex) -> Square {
        Square { size: self.size, values: self.values.iter().map(|&v| v * by).collect() }
    }

    pub fn times(&self, other: &Square) -> Square {
        let n = self.size;
        let mut out = Square::zero(n);
        for i in 0..n {
            for k in 0..n {
                let a = self.values[i * n + k];
                if a == ZERO {
                    continue;
                }
                for j in 0..n {
                    out.values[i * n + j] += a * other.values[k * n + j];
                }
            }
        }
        out
    }

    /// The one that gives [`Square::one`] together with this one. `None` if there is none.
    pub fn inverse(&self) -> Option<Square> {
        let n = self.size;
        let (mut a, mut out) = (self.clone(), Square::one(n));
        for k in 0..n {
            let size = |r: usize| a.at(r, k).magnitude();
            let pivot = (k..n).max_by(|&i, &j| size(i).total_cmp(&size(j)))?;
            if size(pivot) < 1e-300 {
                return None;
            }
            for j in 0..n {
                a.values.swap(k * n + j, pivot * n + j);
                out.values.swap(k * n + j, pivot * n + j);
            }
            let by = ONE / a.at(k, k);
            for j in 0..n {
                *a.at_mut(k, j) = a.at(k, j) * by;
                *out.at_mut(k, j) = out.at(k, j) * by;
            }
            for i in (0..n).filter(|&i| i != k) {
                let factor = a.at(i, k);
                if factor == ZERO {
                    continue;
                }
                for j in 0..n {
                    let (from_a, from_out) = (a.at(k, j), out.at(k, j));
                    *a.at_mut(i, j) -= factor * from_a;
                    *out.at_mut(i, j) -= factor * from_out;
                }
            }
        }
        Some(out)
    }

    /// `e` to the power of this one.
    pub fn exp(&self) -> Square {
        let largest = self.values.iter().map(|v| v.magnitude()).fold(0.0, f64::max);
        // Halved until the series needs few terms, and squared as often.
        let halvings = (largest * self.size as f64 * 4.0).log2().ceil().max(0.0) as i32;
        let small = self.scaled(Complex::new(0.5f64.powi(halvings), 0.0));
        let (mut term, mut sum) = (Square::one(self.size), Square::one(self.size));
        for k in 1..=10 {
            term = term.times(&small).scaled(Complex::new(1.0 / f64::from(k), 0.0));
            sum = sum.plus(&term);
        }
        for _ in 0..halvings {
            sum = sum.times(&sum);
        }
        sum
    }
}

pub fn sqrt(v: Complex) -> Complex {
    let size = v.magnitude();
    let re = ((size + v.re) / 2.0).max(0.0).sqrt();
    let im = ((size - v.re) / 2.0).max(0.0).sqrt();
    Complex::new(re, if v.im < 0.0 { -im } else { im })
}

pub fn exp(v: Complex) -> Complex {
    let size = v.re.exp();
    Complex::new(size * v.im.cos(), size * v.im.sin())
}
