//! From frequencies to time: what a receiver sees of one bit, and the eye that all bits make.

use crate::dense::ZERO;
use ecad_sim::Complex;
use std::f64::consts::{PI, TAU};

/// How finely a bit is cut in time.
pub const STEPS: usize = 64;
/// An edge of 10 % to 90 % that is a bell curve summed up lasts so many times its spread.
const SPREAD: f64 = 2.563;
/// What is left of an edge at the highest frequency that is looked at.
const LEFT: f64 = 1e-4;

/// Which frequencies are needed to follow bits through a network.
#[derive(Clone, Debug)]
pub struct Clocking {
    /// How long a bit lasts, in seconds.
    pub bit: f64,
    /// Of an edge at the driver, from 10 % to 90 %.
    pub edge: f64,
    /// For how many bits echoes are followed. A power of two.
    pub bits: usize,
}

impl Clocking {
    /// `lasting` is how long echoes take to die down.
    pub fn new(bit: f64, edge: f64, lasting: f64) -> Clocking {
        let bits = (lasting / bit).ceil().clamp(16.0, 4096.0) as usize;
        Clocking { bit, edge, bits: bits.next_power_of_two() }
    }

    /// The frequencies to know the network at, from 0 on.
    pub fn hertz(&self) -> Vec<f64> {
        let step = 1.0 / (self.bit * self.bits as f64);
        let spread = self.edge / SPREAD;
        let highest = (-2.0 * LEFT.ln()).sqrt() / (TAU * spread);
        let count = ((highest / step).ceil() as usize).min(self.bits * STEPS / 2 - 1);
        (0..=count).map(|i| i as f64 * step).collect()
    }

    /// What comes out for a single bit, in [`STEPS`] steps for each bit, if `transfer` is what comes
    /// through at each of the frequencies. The bit begins one bit after the start.
    pub fn pulse(&self, transfer: &[Complex]) -> Vec<f64> {
        let size = self.bits * STEPS;
        let step = 1.0 / (self.bit * self.bits as f64);
        let spread = self.edge / SPREAD;
        let mut all = vec![ZERO; size];
        for (i, &through) in transfer.iter().enumerate().take(size / 2) {
            let f = i as f64 * step;
            let turn = PI * f * self.bit;
            let bit = if i == 0 { 1.0 } else { turn.sin() / turn };
            let edge = (-0.5 * (TAU * f * spread).powi(2)).exp();
            let size_here = bit * edge / self.bits as f64;
            // Half a bit for its middle, and one that it waits.
            let late = Complex::polar(size_here, -(360.0 * f * self.bit * 1.5) % 360.0);
            let value = through * late;
            all[i] = value;
            if i > 0 {
                all[size - i] = Complex::new(value.re, -value.im);
            }
        }
        transform(&mut all);
        all.into_iter().map(|v| v.re).collect()
    }
}

/// The sum of all frequencies at each time. The number of values is a power of two.
fn transform(values: &mut [Complex]) {
    let n = values.len();
    assert!(n.is_power_of_two());
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            values.swap(i, j);
        }
    }
    let turns: Vec<Complex> = (0..n / 2)
        .map(|k| {
            let (sin, cos) = (TAU * k as f64 / n as f64).sin_cos();
            Complex::new(cos, sin)
        })
        .collect();
    let mut size = 2;
    while size <= n {
        for block in values.chunks_mut(size) {
            let (low, high) = block.split_at_mut(size / 2);
            for (k, (a, b)) in low.iter_mut().zip(high).enumerate() {
                let turned = *b * turns[k * (n / size)];
                (*a, *b) = (*a + turned, *a - turned);
            }
        }
        size *= 2;
    }
}

/// The room between the ones and the zeros at a receiver, for the worst that any bits can do.
#[derive(Clone, PartialEq, Debug)]
pub struct Eye {
    /// The least height at each of [`STEPS`] places in a bit, with the middle of the eye in the middle.
    /// Below zero where it is closed.
    pub open: Vec<f64>,
    /// What the signal has at the best place without any echo or noise.
    pub full: f64,
    /// How much of that echoes of its own take at the best place, and how much neighbours do.
    pub echoes: f64,
    pub noise: f64,
    /// From the start of the bit at the driver to the middle of the eye, in seconds.
    pub delay: f64,
}

impl Eye {
    /// `own` is the pulse of the signal, `others` are what its neighbours do with one bit of theirs, all
    /// as [`Clocking::pulse`] gives them. They all go by the same clock. `more` is what comes from
    /// elsewhere at any time.
    ///
    /// All bits that came before and after are taken as the worst ones, which is the bound that
    /// Casper and others gave in 2002. No pattern of bits is worse.
    pub fn of(clocking: &Clocking, own: &[f64], others: &[Vec<f64>], more: f64) -> Eye {
        let bits = clocking.bits;
        let sum = |pulse: &[f64], at: usize| -> f64 { (0..bits).map(|k| pulse[k * STEPS + at].abs()).sum() };
        let more = more.max(0.0);
        // The bit itself is the largest value, where the pulse is as wide as a bit: the place where the
        // energy of a bit is the largest.
        let window = |start: usize| -> f64 { (0..STEPS).map(|i| own[(start + i) % own.len()]).sum() };
        let start = (0..own.len()).max_by(|&a, &b| window(a).total_cmp(&window(b))).unwrap_or(0);
        let noise: Vec<f64> = (0..STEPS).map(|at| more + others.iter().map(|o| sum(o, at)).sum::<f64>()).collect();
        let each = (0..STEPS).map(|i| {
            let here = (start + i) % own.len();
            let main = own[here];
            let echoes = sum(own, here % STEPS) - main.abs();
            (main, echoes, noise[here % STEPS])
        });
        let each: Vec<(f64, f64, f64)> = each.collect();
        let open: Vec<f64> = each.iter().map(|(m, e, n)| m - e - n).collect();
        // The middle of the open part, or the best place if there is none.
        let best = (0..STEPS).max_by(|&a, &b| open[a].total_cmp(&open[b])).unwrap_or(0);
        let is_open = |i: &usize| open[*i] > 0.0;
        let from = (0..=best).rev().take_while(is_open).last().unwrap_or(best);
        let to = (best..STEPS).take_while(is_open).last().unwrap_or(best);
        let middle = (from + to) / 2;
        let (full, echoes, noise) = each[middle];
        let turned = (0..STEPS).map(|i| {
            let at = middle as i64 + i as i64 - STEPS as i64 / 2;
            if (0..STEPS as i64).contains(&at) { open[at as usize] } else { f64::MIN.max(-full.abs()) }
        });
        // The pulse waits one bit before it begins.
        let delay = ((start + middle) as f64 / STEPS as f64 - 1.0) * clocking.bit;
        Eye { open: turned.collect(), full, echoes, noise, delay }
    }

    /// The height in the middle.
    pub fn height(&self) -> f64 {
        self.open[STEPS / 2]
    }

    /// How high it is for a part of a bit, wherever that is best.
    pub fn height_for(&self, part: f64) -> f64 {
        let count = ((part * STEPS as f64).ceil() as usize).clamp(1, STEPS);
        let least = |w: &[f64]| w.iter().copied().fold(f64::INFINITY, f64::min);
        self.open.windows(count).map(least).fold(f64::MIN, f64::max)
    }

    /// For which part of a bit the eye is higher than `height`.
    pub fn width(&self, height: f64) -> f64 {
        let is_open = |i: &usize| self.open[*i] >= height;
        let before = (0..STEPS / 2).rev().take_while(is_open).count();
        let after = (STEPS / 2..STEPS).take_while(is_open).count();
        (before + after) as f64 / STEPS as f64
    }
}

/// The most that a neighbour can do with any bits, at the worst time.
pub fn worst(pulse: &[f64]) -> f64 {
    let at = |at: usize| pulse.iter().skip(at).step_by(STEPS).map(|v| v.abs()).sum::<f64>();
    (0..STEPS).map(at).fold(0.0, f64::max)
}

/// What a receiver sees of a row of bits, in [`STEPS`] steps for each. Starts once echoes of earlier
/// bits are there, so the first [`Clocking::bits`] bits are left out.
pub fn follow(clocking: &Clocking, pulse: &[f64], bits: &[bool]) -> Vec<f64> {
    let first = clocking.bits;
    let mut out = Vec::with_capacity(bits.len().saturating_sub(first) * STEPS);
    for now in first..bits.len() {
        for at in 0..STEPS {
            let each = (0..clocking.bits).filter(|k| bits[now - k]);
            out.push(each.map(|k| pulse[k * STEPS + at]).sum());
        }
    }
    out
}

/// Bits in a random order that is always the same: the pattern PRBS-15 of the standards.
pub fn random_bits(count: usize) -> Vec<bool> {
    let mut state: u32 = 0x7fff;
    (0..count)
        .map(|_| {
            let new = (state >> 14 ^ state >> 13) & 1;
            state = (state << 1 | new) & 0x7fff;
            new == 1
        })
        .collect()
}
