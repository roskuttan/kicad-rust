//! One or several tracks beside each other as a real line, with all loss, at one frequency.
//!
//! Insulation follows the wideband Debye model of Djordjevic and Sarkar: permittivity falls a
//! little with frequency, by as much as the loss asks for. Copper goes over from its plain
//! resistance to that of its skin. Both keep an effect from coming before its cause, which matters
//! once a signal in time is worked out from this.

use crate::dense::{Square, exp, sqrt};
use ecad_geom::Nm;
use ecad_signal::field::{PerMetre, Section};
use ecad_signal::loss::{Losses, Surface};
use ecad_signal::{Lines, Place};
use ecad_sim::Complex;
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

/// The frequency that makers give permittivity and loss for, in hertz.
const GIVEN_AT: f64 = 1e9;
/// Where permittivity begins and ends to fall, in radians per second.
const FALLS: [f64; 2] = [1e4, 1e12];
/// Losses are worked out for a cut in millimetres.
const PER_METRE: f64 = 1e3;

#[derive(Clone, Debug)]
pub struct Line {
    ideal: Arc<PerMetre>,
    losses: Arc<Losses>,
    pub surface: Surface,
}

/// What each metre of a line has at one frequency: ohms along it and siemens across.
#[derive(Clone, PartialEq, Debug)]
pub struct AtFrequency {
    pub along: Square,
    pub across: Square,
}

impl Line {
    /// `sizes` has the widths of the tracks with the gaps between them.
    pub fn of(lines: &Lines, place: &Place, sizes: &[Nm], surface: Surface) -> Option<Line> {
        let (ideal, losses) = (lines.per_metre(place, sizes)?, lines.losses(place, sizes)?);
        Some(Line { ideal, losses, surface })
    }

    /// For any cut, given in millimetres.
    pub fn of_section(section: &Section, surface: Surface) -> Option<Line> {
        let (ideal, losses) = (section.solve()?, section.losses()?);
        Some(Line { ideal: Arc::new(ideal), losses: Arc::new(losses), surface })
    }

    pub fn tracks(&self) -> usize {
        self.ideal.capacitance.len()
    }

    pub fn at(&self, hertz: f64) -> AtFrequency {
        let omega = TAU * hertz;
        let square = self.surface.square(hertz);
        let direct = |i: usize| self.surface.resistivity / (self.losses.area[i] * 1e-6);
        let along = Square::from_fn(self.tracks(), |i, j| {
            let skin = square * self.losses.narrow[i][j] * PER_METRE;
            let copper = if i == j {
                let direct = direct(i);
                sqrt(Complex::new(direct * direct, 2.0 * skin * skin))
            } else {
                // Tracks take part in each other's loss once there is a skin.
                let own = square * self.losses.narrow[i][i] * PER_METRE;
                let part = own / own.hypot(direct(i));
                Complex::new(skin * part, skin * part)
            };
            copper + Complex::new(0.0, omega * self.ideal.inductance[i][j])
        });
        let across = Square::from_fn(self.tracks(), |i, j| {
            let mut c = Complex::new(self.ideal.capacitance[i][j], 0.0);
            for share in &self.losses.shares {
                c += material(share.loss, hertz) * Complex::new(share.capacitance[i][j], 0.0);
            }
            c * Complex::new(0.0, omega)
        });
        AtFrequency { along, across }
    }

    /// What a metre takes from the signal of a single track, in decibels.
    pub fn loss(&self, hertz: f64) -> f64 {
        self.at(hertz).single().1.re * DECIBELS
    }

    /// The same for the signal between two tracks.
    pub fn loss_of_pair(&self, hertz: f64) -> f64 {
        self.at(hertz).between().single().1.re * DECIBELS
    }
}

/// Of a neper.
pub const DECIBELS: f64 = 8.685_889_638_065_037;

/// How far the permittivity of a material is from what the maker says, as a part of that.
fn material(loss: f64, hertz: f64) -> Complex {
    let falls = |omega: f64| {
        let [low, high] = FALLS;
        let size = ((high * high + omega * omega) / (low * low + omega * omega)).ln() / 2.0;
        Complex::new(size, (omega / high).atan() - (omega / low).atan())
    };
    let (here, given) = (falls(TAU * hertz), falls(TAU * GIVEN_AT));
    let slope = loss / -given.im;
    Complex::new(slope * (here.re - given.re), slope * here.im)
}

impl AtFrequency {
    /// The impedance of the first track alone, and how a wave on it fades and turns each metre.
    pub fn single(&self) -> (Complex, Complex) {
        let (z, y) = (self.along.at(0, 0), self.across.at(0, 0));
        (sqrt(z / y), sqrt(z * y))
    }

    /// The first two tracks as one line that carries the signal between them.
    pub fn between(&self) -> AtFrequency {
        let odd = |m: &Square| m.at(0, 0) + m.at(1, 1) - m.at(0, 1) - m.at(1, 0);
        let one = |v: Complex| Square { size: 1, values: vec![v] };
        AtFrequency {
            along: one(odd(&self.along)),
            across: one(odd(&self.across) * Complex::new(0.25, 0.0)),
        }
    }

    /// How currents into both ends follow from the voltages there, for a line of some metres. The
    /// first half of the rows and columns is the near end.
    pub fn admittance(&self, length: f64) -> Option<Square> {
        let n = self.along.size;
        if n == 1 {
            let (z, g) = self.single();
            let (up, down) = (
                exp(g * Complex::new(length, 0.0)),
                exp(g * Complex::new(-length, 0.0)),
            );
            let (sum, difference) = (up + down, up - down);
            let own = sum / (difference * z);
            let across = -(Complex::new(2.0, 0.0) / (difference * z));
            return Some(Square { size: 2, values: vec![own, across, across, own] });
        }
        let metres = Complex::new(-length, 0.0);
        let chain = Square::from_fn(2 * n, |i, j| match (i < n, j < n) {
            (true, false) => self.along.at(i, j - n) * metres,
            (false, true) => self.across.at(i - n, j) * metres,
            _ => crate::dense::ZERO,
        });
        // Voltages are some volts and currents some milliamperes. Alike in size, less is lost.
        let ohms = Complex::new(50.0, 0.0);
        let chain = Square::from_fn(2 * n, |i, j| match (i < n, j < n) {
            (true, false) => chain.at(i, j) / ohms,
            (false, true) => chain.at(i, j) * ohms,
            _ => chain.at(i, j),
        });
        let far = chain.exp();
        let part = |row: usize, column: usize| {
            Square::from_fn(n, |i, j| far.at(row * n + i, column * n + j))
        };
        let (a, b, c, d) = (part(0, 0), part(0, 1), part(1, 0), part(1, 1));
        let b = b.inverse()?;
        // far = a near + b current, so current = b' (far - a near).
        let (near_near, near_far) = (b.times(&a), b);
        let far_near = c.minus(&d.times(&near_near));
        let far_far = d.times(&near_far);
        let siemens = ONE_OVER_50;
        Some(Square::from_fn(2 * n, |i, j| {
            let v = match (i < n, j < n) {
                (true, true) => -near_near.at(i, j),
                (true, false) => near_far.at(i, j - n),
                (false, true) => -far_near.at(i - n, j),
                (false, false) => -far_far.at(i - n, j - n),
            };
            v * siemens
        }))
    }
}

const ONE_OVER_50: Complex = Complex::new(0.02, 0.0);

/// The wavelength of a wave that turns so much each metre.
pub fn wavelength(turn: Complex) -> f64 {
    2.0 * PI / turn.im
}
