//! The fast Fourier transform of squares of numbers, for sides that are a power of two.

use rayon::prelude::*;
use std::f64::consts::TAU;

/// A complex number.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct C {
    pub re: f64,
    pub im: f64,
}

pub struct Transform {
    side: usize,
    turns: Vec<C>,
    swaps: Vec<u32>,
}

impl Transform {
    pub fn new(side: usize) -> Transform {
        assert!(side.is_power_of_two() && side > 1);
        let bits = side.trailing_zeros();
        let turn = |i: usize| {
            let (im, re) = (-TAU * i as f64 / side as f64).sin_cos();
            C { re, im }
        };
        Transform {
            side,
            turns: (0..side / 2).map(turn).collect(),
            swaps: (0..side as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect(),
        }
    }

    fn row(&self, a: &mut [C]) {
        for (i, &j) in self.swaps.iter().enumerate() {
            if i < j as usize {
                a.swap(i, j as usize);
            }
        }
        let mut half = 1;
        while half < self.side {
            let stride = self.side / (2 * half);
            for part in a.chunks_exact_mut(2 * half) {
                let (low, high) = part.split_at_mut(half);
                for (i, (l, h)) in low.iter_mut().zip(high).enumerate() {
                    let t = self.turns[i * stride];
                    let v = C { re: h.re * t.re - h.im * t.im, im: h.re * t.im + h.im * t.re };
                    (*h, *l) = (C { re: l.re - v.re, im: l.im - v.im }, C { re: l.re + v.re, im: l.im + v.im });
                }
            }
            half *= 2;
        }
    }

    fn turn_over(&self, a: &mut [C]) {
        for y in 0..self.side {
            for x in 0..y {
                a.swap(y * self.side + x, x * self.side + y);
            }
        }
    }

    /// Turns a square, row by row, into its waves. Those come out with x and y exchanged, and `back` takes them
    /// like that.
    pub fn to_waves(&self, a: &mut [C]) {
        a.par_chunks_exact_mut(self.side).for_each(|r| self.row(r));
        self.turn_over(a);
        a.par_chunks_exact_mut(self.side).for_each(|r| self.row(r));
    }

    /// The other way round.
    pub fn back(&self, a: &mut [C]) {
        // Backwards is forwards with real and imaginary parts exchanged.
        let swap = |c: &mut C| (c.re, c.im) = (c.im, c.re);
        a.iter_mut().for_each(swap);
        self.to_waves(a);
        let by = 1.0 / (self.side * self.side) as f64;
        a.iter_mut().for_each(|c| (c.re, c.im) = (c.im * by, c.re * by));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waves_and_back() {
        let t = Transform::new(16);
        let start: Vec<C> = (0..256).map(|i| C { re: (i * 7 % 13) as f64, im: (i * 5 % 11) as f64 }).collect();
        let mut a = start.clone();
        t.to_waves(&mut a);
        let sum: f64 = start.iter().map(|c| c.re).sum();
        assert!((a[0].re - sum).abs() < 1e-9);
        t.back(&mut a);
        let worst = a.iter().zip(&start).map(|(a, b)| (a.re - b.re).abs() + (a.im - b.im).abs());
        assert!(worst.fold(0.0, f64::max) < 1e-9);
    }
}
