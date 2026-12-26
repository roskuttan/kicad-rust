//! Which small parts bring the most of a signal into an antenna.

use ecad_channel::branch;
use ecad_roles::Kind;
use ecad_wave::dense::Square;
use ecad_wave::touchstone::reflection;
use ecad_wave::{Complex, Touchstone};
use rayon::prelude::*;
use std::f64::consts::TAU;

const ZERO: Complex = Complex::new(0.0, 0.0);
const ONE: Complex = Complex::new(1.0, 0.0);

/// A place for a small part: between two of the points, or from one of them to ground.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    pub at: usize,
    pub to: Option<usize>,
}

/// What to put into a place.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    /// Nothing to ground, or 0 ohms in the line.
    None,
    /// In henries.
    Coil(f64),
    /// In farads.
    Capacitor(f64),
}

/// The copper between the chip, the antenna and all places for parts.
pub struct Fit {
    /// Around a band, in hertz.
    pub hertz: Vec<f64>,
    /// Which of them are in the band itself.
    pub band: [f64; 2],
    /// For each frequency, how currents into the points follow from their voltages. The chip is point 0, the
    /// antenna point 1.
    pub copper: Vec<Square>,
    /// What the antenna takes, for each frequency.
    pub antenna: Vec<Complex>,
    pub ohms: f64,
}

/// Parts, and what comes of them.
#[derive(Clone, PartialEq, Debug)]
pub struct Fitted {
    pub parts: Vec<Part>,
    /// The least part of the power that gets into the antenna, over the band.
    pub least: f64,
    /// The same with parts as far off as they are sold.
    pub least_real: f64,
    /// The most that comes back, over the band, as a part of the wave.
    pub back: f64,
}

/// The steps in which small parts are sold (E24).
const VALUES: [f64; 24] = [
    1.0, 1.1, 1.2, 1.3, 1.5, 1.6, 1.8, 2.0, 2.2, 2.4, 2.7, 3.0, 3.3, 3.6, 3.9, 4.3, 4.7, 5.1, 5.6, 6.2, 6.8, 7.5, 8.2, 9.1,
];
/// Impedances that a part can have to be of use, in ohms.
const USEFUL: [f64; 2] = [6.0, 500.0];
/// The smallest that can be bought: henries, and farads.
const SMALLEST: [f64; 2] = [0.6e-9, 0.3e-12];
/// How far off parts may be: a part of the value, and at least so many henries or farads.
const OFF: f64 = 0.05;
const OFF_LEAST: [f64; 2] = [0.1e-9, 0.1e-12];
/// A further part has to be worth this much of the power.
const WORTH: f64 = 0.03;

impl Part {
    fn admittance(self, hertz: f64, is_series: bool) -> Complex {
        let of = |kind, value| branch(kind, Some(value)).map_or(ZERO, |b| ONE / b.impedance(hertz));
        match self {
            // Hardly any resistance.
            Part::None if is_series => Complex::from(50.0),
            Part::None => ZERO,
            Part::Coil(l) => of(Kind::Inductor, l),
            Part::Capacitor(c) => of(Kind::Capacitor, c),
        }
    }

    fn moved(self, by: f64) -> Part {
        match self {
            Part::None => Part::None,
            Part::Coil(l) => Part::Coil(l + by * (OFF * l).max(OFF_LEAST[0])),
            Part::Capacitor(c) => Part::Capacitor((c + by * (OFF * c).max(OFF_LEAST[1])).max(0.01e-12)),
        }
    }
}

impl std::fmt::Display for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let short = |v: f64| format!("{:.2}", v).trim_end_matches('0').trim_end_matches('.').to_owned();
        match self {
            Part::None => write!(f, "nothing"),
            Part::Coil(l) => write!(f, "{} nH", short(l * 1e9)),
            Part::Capacitor(c) => write!(f, "{} pF", short(c * 1e12)),
        }
    }
}

impl Fit {
    /// The part of the power that gets into the antenna, and what comes back to the chip, at one frequency.
    pub fn at(&self, i: usize, spots: &[Spot], parts: &[Part]) -> (f64, Complex) {
        let hertz = self.hertz[i];
        let values: Vec<Complex> =
            spots.iter().zip(parts).map(|(s, p)| p.admittance(hertz, s.to.is_some())).collect();
        self.with(i, spots, &values)
    }

    fn with(&self, i: usize, spots: &[Spot], parts: &[Complex]) -> (f64, Complex) {
        const MOST: usize = 10;
        let n = self.copper[i].size;
        assert!(n <= MOST, "few points");
        let mut a = [[ZERO; MOST + 1]; MOST];
        for (r, row) in a.iter_mut().enumerate().take(n) {
            for (c, v) in row.iter_mut().enumerate().take(n) {
                *v = self.copper[i].at(r, c);
            }
        }
        let feeds = Complex::from(1.0 / self.ohms);
        a[0][0] += feeds;
        a[0][n] = feeds;
        a[1][1] += self.antenna[i];
        for (s, &y) in spots.iter().zip(parts) {
            a[s.at][s.at] += y;
            if let Some(to) = s.to {
                a[to][to] += y;
                a[s.at][to] = a[s.at][to] - y;
                a[to][s.at] = a[to][s.at] - y;
            }
        }
        for k in 0..n {
            let best = (k..n).max_by(|&x, &y| a[x][k].magnitude().total_cmp(&a[y][k].magnitude())).unwrap_or(k);
            a.swap(k, best);
            let pivot = ONE / a[k][k];
            for r in k + 1..n {
                let by = a[r][k] * pivot;
                if by != ZERO {
                    for c in k + 1..=n {
                        a[r][c] = a[r][c] - by * a[k][c];
                    }
                }
            }
        }
        let mut volts = [ZERO; MOST];
        for r in (0..n).rev() {
            let known = (r + 1..n).fold(a[r][n], |sum, c| sum - a[r][c] * volts[c]);
            volts[r] = known / a[r][r];
        }
        // With 1 V behind the resistance, this much could be had at most.
        let could = 1.0 / (4.0 * self.ohms);
        let got = volts[1].magnitude().powi(2) * self.antenna[i].re.max(0.0);
        (got / could, volts[0] * Complex::from(2.0) - ONE)
    }

    fn in_band(&self) -> Vec<usize> {
        let inside = |&i: &usize| (self.band[0]..=self.band[1]).contains(&self.hertz[i]);
        let all: Vec<usize> = (0..self.hertz.len()).filter(inside).collect();
        // Some are enough to choose by.
        let count = all.len().min(5);
        (0..count).map(|k| all[k * (all.len() - 1) / (count - 1).max(1)]).collect()
    }

    fn least(&self, spots: &[Spot], parts: &[Part], at: &[usize]) -> f64 {
        at.iter().map(|&i| self.at(i, spots, parts).0).fold(f64::INFINITY, f64::min)
    }

    /// All about some parts.
    pub fn judge(&self, spots: &[Spot], parts: &[Part]) -> Fitted {
        let at = self.in_band();
        let back = at.iter().map(|&i| self.at(i, spots, parts).1.magnitude()).fold(0.0, f64::max);
        Fitted { parts: parts.to_vec(), least: self.least(spots, parts, &at), least_real: self.real(spots, parts, &at), back }
    }

    /// With all parts at their limits, in all combinations.
    fn real(&self, spots: &[Spot], parts: &[Part], at: &[usize]) -> f64 {
        let used: Vec<usize> = (0..parts.len()).filter(|&i| parts[i] != Part::None).collect();
        let one = |sides: usize| {
            let mut moved = parts.to_vec();
            for (bit, &i) in used.iter().enumerate() {
                moved[i] = parts[i].moved(if sides >> bit & 1 == 1 { 1.0 } else { -1.0 });
            }
            self.least(spots, &moved, at)
        };
        (0..1 << used.len()).map(one).fold(f64::INFINITY, f64::min)
    }
}

/// The best parts for some places. Fewer are taken if more would hardly help. `None` if the band is empty.
pub fn fit(on: &Fit, spots: &[Spot]) -> Option<Fitted> {
    let at = on.in_band();
    let middle = on.hertz[*at.get(at.len() / 2)?];
    let mut choices = vec![Part::None];
    for ten in [1e-13, 1e-12, 1e-11, 1e-10, 1e-9, 1e-8, 1e-7] {
        for v in VALUES.map(|v| v * ten) {
            let useful = |ohms: f64| (USEFUL[0]..USEFUL[1]).contains(&ohms);
            if v >= SMALLEST[0] && useful(TAU * middle * v) {
                choices.push(Part::Coil(v));
            }
            if v >= SMALLEST[1] && useful(1.0 / (TAU * middle * v)) {
                choices.push(Part::Capacitor(v));
            }
        }
    }
    let count = choices.len();
    // What each choice is worth in the line and to ground, for each frequency.
    let table: Vec<Vec<[Complex; 2]>> = at
        .iter()
        .map(|&i| choices.iter().map(|c| [c.admittance(on.hertz[i], false), c.admittance(on.hertz[i], true)]).collect())
        .collect();
    let mut best: Option<Fitted> = None;
    for used in 0..=spots.len().min(3) {
        let mut found: Vec<(f64, Vec<usize>)> = Vec::new();
        for places in groups(spots.len(), used) {
            // From many values to the best few, first with every other one.
            let every: usize = if used > 2 { 2 } else { 1 };
            let some: Vec<usize> = (1..count).step_by(every).collect();
            let all = some.len().pow(used as u32);
            let one = |number: usize| {
                let mut picks = vec![0; spots.len()];
                let mut rest = number;
                for &p in &places {
                    picks[p] = some[rest % some.len()];
                    rest /= some.len();
                }
                let mut least = f64::INFINITY;
                for (k, &i) in at.iter().enumerate() {
                    let mut parts = [ZERO; 8];
                    for (n, s) in spots.iter().enumerate() {
                        parts[n] = table[k][picks[n]][usize::from(s.to.is_some())];
                    }
                    least = least.min(on.with(i, spots, &parts[..spots.len()]).0);
                }
                (least, picks)
            };
            let mut these: Vec<(f64, Vec<usize>)> = (0..all).into_par_iter().map(one).collect();
            let keep = these.len().min(60);
            if keep < these.len() {
                these.select_nth_unstable_by(keep, |a, b| b.0.total_cmp(&a.0));
            }
            found.extend(these.into_iter().take(keep));
        }
        // Those that stay good with real parts come first.
        let judged = found.into_iter().map(|(_, picks)| {
            let parts: Vec<Part> = picks.iter().map(|&p| choices[p]).collect();
            on.judge(spots, &parts)
        });
        let Some(this) = judged.max_by(|a, b| a.least_real.total_cmp(&b.least_real)) else { continue };
        if best.as_ref().is_none_or(|b| this.least_real > b.least_real + WORTH) {
            best = Some(this);
        }
    }
    best
}

/// All ways to take `used` of `all` things.
fn groups(all: usize, used: usize) -> Vec<Vec<usize>> {
    let bits = (0..1usize << all).filter(|b| b.count_ones() as usize == used);
    bits.map(|b| (0..all).filter(|i| b >> i & 1 == 1).collect()).collect()
}

/// Ideal copper between a chip and an antenna that is right beside it, with room for three parts: at the
/// antenna to ground, in the line, and at the chip to ground.
impl Fit {
    pub fn beside(antenna: &Touchstone, band: [f64; 2], ohms: f64) -> (Fit, [Spot; 3]) {
        let around = (band[1] - band[0]) / 2.0;
        let is_near = |f: &f64| (band[0] - around..=band[1] + around).contains(f);
        let mut hertz: Vec<f64> = antenna.hertz.iter().copied().filter(is_near).collect();
        if hertz.iter().filter(|f| (band[0]..=band[1]).contains(f)).count() < 3 {
            hertz = (0..=20).map(|i| band[0] - around + f64::from(i) * 0.1 * around).collect();
        }
        let takes = |&f: &f64| {
            let back = antenna.at(f).map_or(ZERO, |s| s.at(0, 0));
            (ONE - back) / (ONE + back) * Complex::from(1.0 / antenna.ohms[0])
        };
        let antenna = hertz.iter().map(takes).collect();
        let copper = hertz.iter().map(|_| Square::zero(2)).collect();
        let spots = [Spot { at: 1, to: None }, Spot { at: 0, to: Some(1) }, Spot { at: 0, to: None }];
        (Fit { hertz, band, copper, antenna, ohms }, spots)
    }

    /// The impedance that the chip sees, in the middle of the band, after each part from the antenna on. Only
    /// for places right beside each other.
    pub fn steps(&self, spots: &[Spot], parts: &[Part]) -> Vec<Complex> {
        let at = self.in_band();
        let i = at[at.len() / 2];
        let mut now = self.antenna[i];
        let mut out = vec![ONE / now];
        for (s, p) in spots.iter().zip(parts).filter(|(_, p)| **p != Part::None) {
            let part = p.admittance(self.hertz[i], s.to.is_some());
            now = if s.to.is_some() { ONE / (ONE / now + ONE / part) } else { now + part };
            out.push(ONE / now);
        }
        out
    }

    pub fn back_of(&self, impedance: Complex) -> Complex {
        reflection(impedance, self.ohms)
    }
}
