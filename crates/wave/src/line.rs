//! One or several tracks beside each other as a real line, with all loss, at one frequency.
//!
//! Insulation follows the wideband Debye model of Djordjevic and Sarkar: permittivity falls a
//! little with frequency, by as much as the loss asks for. Copper goes over from its plain
//! resistance to that of its skin. Both keep an effect from coming before its cause, which matters
//! once a signal in time is worked out from this.

use crate::dense::{Square, exp, sqrt};
use ecad_geom::Nm;
use ecad_signal::field::{LIGHT, PerMetre, Section, Strip};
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
    open: Option<Open>,
}

/// A line with air above it. The higher the frequency, the more of its field is in the board and not
/// in the air, so waves get a little slower: 4 % at 5 GHz on a board of two layers, and next to
/// nothing where the plane is 0.1 mm away.
#[derive(Clone, Copy, Debug)]
struct Open {
    /// How far the field goes, in millimetres: to the plane, if there is no ground beside the track.
    reach: f64,
    /// Of the track, as a part of the height.
    width: f64,
    permittivity: f64,
    /// What a wave sees at low frequencies.
    seen: f64,
}

impl Open {
    fn of(section: &Section, ideal: &PerMetre) -> Option<Open> {
        let track = section.strips.iter().find(|s| !s.is_ground)?;
        let height: f64 = section.below.iter().map(|s| s.height).sum();
        // Ground beside it holds the field together, as a plane nearer to it would.
        let gap = |s: &Strip| (s.left - track.right).max(track.left - s.right);
        let gaps = section.strips.iter().filter(|s| s.is_ground).map(gap);
        let beside = gaps.fold(f64::INFINITY, f64::min);
        let reach = 1.0 / (1.0 / height + 1.0 / beside.max(1e-6));
        // Layers one on the other are capacitors in a row.
        let row: f64 = section.below.iter().map(|s| s.height / s.permittivity).sum();
        let seen = ideal.capacitance[0][0] * ideal.inductance[0][0] * LIGHT * LIGHT;
        let open = Open { reach, width: (track.right - track.left) / height, permittivity: height / row, seen };
        (!section.is_covered && open.permittivity > seen).then_some(open)
    }

    /// By how much its capacitance is larger than at low frequencies. After Kirschning and Jansen,
    /// Electronics Letters 1982, who give 0.6 % for the error up to 60 GHz.
    fn grows(&self, hertz: f64) -> f64 {
        let (u, e) = (self.width, self.permittivity);
        // In gigahertz times centimetres.
        let f = hertz * 1e-9 * self.reach * 0.1;
        let p1 = 0.27488 + (0.6315 + 0.525 / (1.0 + 0.157 * f).powi(20)) * u - 0.065683 * (-8.7513 * u).exp();
        let p2 = 0.33622 * (1.0 - (-0.03442 * e).exp());
        let p3 = 0.0363 * (-4.6 * u).exp() * (1.0 - (-(f / 3.87).powf(4.97)).exp());
        let p4 = 1.0 + 2.751 * (1.0 - (-(e / 15.916).powi(8)).exp());
        let p = p1 * p2 * ((0.1844 + p3 * p4) * 10.0 * f).powf(1.5763);
        (e - (e - self.seen) / (1.0 + p)) / self.seen
    }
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
        let open = Open::of(&lines.section(place, sizes)?, &ideal);
        Some(Line { ideal, losses, surface, open })
    }

    /// For any cut, given in millimetres.
    pub fn of_section(section: &Section, surface: Surface) -> Option<Line> {
        let (ideal, losses) = (section.solve()?, section.losses()?);
        let open = Open::of(section, &ideal);
        Some(Line { ideal: Arc::new(ideal), losses: Arc::new(losses), surface, open })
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
        let grows = Complex::from(self.open.map_or(1.0, |o| o.grows(hertz)));
        let across = Square::from_fn(self.tracks(), |i, j| {
            let mut c = Complex::new(self.ideal.capacitance[i][j], 0.0);
            for share in &self.losses.shares {
                c += material(share.loss, hertz) * Complex::new(share.capacitance[i][j], 0.0);
            }
            c * grows * Complex::new(0.0, omega)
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
