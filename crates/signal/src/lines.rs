//! Tracks as electric lines: impedance, delay and what neighbours do to each other.

use crate::field::{LIGHT, PerMetre, Section};
use crate::hole::{AtLayer, capacitance};
use crate::loss::Losses;
use crate::stack::{Place, Stack};
use ecad_geom::Nm;
use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::{Arc, PoisonError, RwLock};

/// Works out lines on a board and remembers them, since each takes some milliseconds.
///
/// Several threads can ask at once.
#[derive(Debug)]
pub struct Lines {
    pub stack: Stack,
    known: RwLock<HashMap<Key, Option<Arc<PerMetre>>>>,
    /// The same by the cut itself, as most boards look the same from the front and from the back.
    cuts: RwLock<HashMap<Vec<i64>, Option<Arc<PerMetre>>>>,
    losses: RwLock<HashMap<Vec<i64>, Option<Arc<Losses>>>>,
    holes: RwLock<HashMap<Vec<i64>, Arc<Vec<f64>>>>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Key {
    place: Place,
    /// Widths of the tracks and of the gaps between them, in turn.
    sizes: Vec<Nm>,
}

/// One track over a plane.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Single {
    pub ohms: f64,
    /// In picoseconds per millimetre.
    pub delay: f64,
}

/// Two tracks that carry one signal.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pair {
    /// What a signal between the two tracks sees.
    pub differential: f64,
    /// What a signal on both together sees.
    pub common: f64,
    /// Of the signal between the two, in picoseconds per millimetre.
    pub delay: f64,
}

/// How much of a signal gets into a track beside it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Coupling {
    /// The part that comes out at the near end if the tracks are side by side for long enough.
    pub near: f64,
    /// At the far end, in picoseconds per millimetre. Divided by the rise time and multiplied by
    /// the length it is a part of the signal. Mostly negative on outer layers, 0 between planes.
    pub far: f64,
    /// Of the disturbed track, in picoseconds per millimetre.
    pub delay: f64,
}

impl Coupling {
    /// The largest part of the signal seen at the near and at the far end, for tracks that are
    /// side by side for `length` millimetres and a signal that rises in `rise` picoseconds. Both
    /// ends of the disturbed track are matched.
    pub fn noise(&self, length: f64, rise: f64) -> (f64, f64) {
        let near = self.near * (2.0 * length * self.delay / rise).min(1.0);
        let far = (self.far * length / rise).abs().min(0.5);
        (near, far)
    }
}

const PER_MILLIMETRE: f64 = 1e9;

impl Lines {
    pub fn new(stack: Stack) -> Lines {
        Lines { stack, known: RwLock::default(), cuts: RwLock::default(), losses: RwLock::default(), holes: RwLock::default() }
    }

    /// Capacitance and inductance of tracks beside each other. `sizes` has the widths of the
    /// tracks with the gaps between them, from left to right.
    pub fn per_metre(&self, place: &Place, sizes: &[Nm]) -> Option<Arc<PerMetre>> {
        let key = Key { place: *place, sizes: sizes.to_vec() };
        if let Some(known) = self.known.read().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return known.clone();
        }
        let section = self.section(place, sizes);
        let new = section.and_then(|s| {
            let cut = s.key();
            if let Some(known) = self.cuts.read().unwrap_or_else(PoisonError::into_inner).get(&cut) {
                return known.clone();
            }
            let new = s.solve().map(Arc::new);
            self.cuts.write().unwrap_or_else(PoisonError::into_inner).insert(cut, new.clone());
            new
        });
        let mut known = self.known.write().unwrap_or_else(PoisonError::into_inner);
        known.entry(key).or_insert(new).clone()
    }

    /// What the loss of the same tracks follows from. Lengths are in millimetres.
    pub fn losses(&self, place: &Place, sizes: &[Nm]) -> Option<Arc<Losses>> {
        let section = self.section(place, sizes)?;
        let cut = section.key();
        if let Some(known) = self.losses.read().unwrap_or_else(PoisonError::into_inner).get(&cut) {
            return known.clone();
        }
        let base = self.per_metre(place, sizes);
        let new = base.and_then(|b| section.losses_beside(&b)).map(Arc::new);
        self.losses.write().unwrap_or_else(PoisonError::into_inner).insert(cut, new.clone());
        new
    }

    /// The capacitance of a plated hole, as [`capacitance`] gives it. Sizes that are the same to 0.02 mm
    /// count as one, as no factory drills more exactly.
    pub fn hole(&self, wall: f64, first: usize, on: &[AtLayer]) -> Arc<Vec<f64>> {
        let whole = |v: f64| (v / 0.02).round() as i64;
        let size = |v: Option<f64>| v.map_or(-1, whole);
        let mut key = vec![whole(wall), first as i64];
        key.extend(on.iter().flat_map(|l| [size(l.ring), size(l.opening)]));
        if let Some(known) = self.holes.read().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return known.clone();
        }
        let even = |v: Option<f64>| v.map(|v| whole(v) as f64 * 0.02);
        let on: Vec<AtLayer> = on.iter().map(|l| AtLayer { ring: even(l.ring), opening: even(l.opening) }).collect();
        let new = Arc::new(capacitance(&self.stack, whole(wall) as f64 * 0.02, first, &on));
        self.holes.write().unwrap_or_else(PoisonError::into_inner).entry(key).or_insert(new).clone()
    }

    /// The cut through these tracks and what is around them.
    pub fn section(&self, place: &Place, sizes: &[Nm]) -> Option<Section> {
        let mut tracks = Vec::new();
        let mut x = 0.0;
        for (i, &size) in sizes.iter().enumerate() {
            let next = x + size as f64 * 1e-6;
            if i % 2 == 0 {
                tracks.push((x, next));
            }
            x = next;
        }
        sizes.iter().all(|&s| s > 0).then(|| self.stack.section(place, &tracks)).flatten()
    }

    pub fn single(&self, place: &Place, width: Nm) -> Option<Single> {
        let p = self.per_metre(place, &[width])?;
        let (l, c) = (p.inductance[0][0], p.capacitance[0][0]);
        Some(Single { ohms: (l / c).sqrt(), delay: (l * c).sqrt() * PER_MILLIMETRE })
    }

    pub fn pair(&self, place: &Place, width: Nm, gap: Nm) -> Option<Pair> {
        let p = self.per_metre(place, &[width, gap, width])?;
        let (l, c) = (&p.inductance, &p.capacitance);
        let (lo, co) = (l[0][0] - l[0][1], c[0][0] - c[0][1]);
        let (le, ce) = (l[0][0] + l[0][1], c[0][0] + c[0][1]);
        Some(Pair {
            differential: 2.0 * (lo / co).sqrt(),
            common: 0.5 * (le / ce).sqrt(),
            delay: (lo * co).sqrt() * PER_MILLIMETRE,
        })
    }

    /// What a track `width` wide does to another of the same kind, `gap` away from edge to edge.
    pub fn coupling(&self, place: &Place, width: Nm, gap: Nm, other: Nm) -> Option<Coupling> {
        let p = self.per_metre(place, &[width, gap, other])?;
        let (l, c) = (&p.inductance, &p.capacitance);
        let z = |i: usize| (l[i][i] / c[i][i]).sqrt();
        let delay = |i: usize| (l[i][i] * c[i][i]).sqrt();
        // Voltages are compared at equal power, so that both directions give the same.
        let mean = (z(0) * z(1)).sqrt();
        let (electric, magnetic) = (-c[0][1] * mean, l[0][1] / mean);
        Some(Coupling {
            near: (electric + magnetic) / (2.0 * (delay(0) + delay(1))),
            far: (electric - magnetic) / 2.0 * PER_MILLIMETRE,
            delay: delay(1) * PER_MILLIMETRE,
        })
    }

    /// The width within `range` that gives a track `ohms`. `None` if none does.
    pub fn width_for(&self, place: &Place, ohms: f64, range: RangeInclusive<Nm>) -> Option<Nm> {
        search(range, ohms, |w| Some(self.single(place, w)?.ohms))
    }

    /// The width within `range` that gives a pair with this gap `ohms` between its tracks.
    pub fn pair_width_for(
        &self,
        place: &Place,
        ohms: f64,
        gap: Nm,
        range: RangeInclusive<Nm>,
    ) -> Option<Nm> {
        search(range, ohms, |w| Some(self.pair(place, w, gap)?.differential))
    }

    /// The width within `range` that gives a pair `ohms` while the middles of its tracks stay `apart`.
    pub fn pair_width_at(
        &self,
        place: &Place,
        ohms: f64,
        apart: Nm,
        range: RangeInclusive<Nm>,
    ) -> Option<Nm> {
        search(range, ohms, |w| Some(self.pair(place, w, apart - w)?.differential))
    }

    /// The gap within `range` that gives a pair of this width `ohms` between its tracks.
    pub fn pair_gap_for(
        &self,
        place: &Place,
        ohms: f64,
        width: Nm,
        range: RangeInclusive<Nm>,
    ) -> Option<Nm> {
        // A wider gap raises the impedance, unlike a wider track.
        search(range, -ohms, |g| Some(-self.pair(place, width, g)?.differential))
    }
}

/// Finds where a falling function has a value, to a micrometre.
fn search(range: RangeInclusive<Nm>, wanted: f64, f: impl Fn(Nm) -> Option<f64>) -> Option<Nm> {
    const STEP: f64 = 1000.0;
    let round = |v: f64| ((v / STEP).round() * STEP) as Nm;
    let (mut low, mut high) = (*range.start() as f64, *range.end() as f64);
    let (mut at_low, mut at_high) = (f(*range.start())? - wanted, f(*range.end())? - wanted);
    if at_low < 0.0 || at_high > 0.0 {
        // A width at the very end still counts if it is as good as right.
        let near = |v: f64| v.abs() < 0.005 * wanted.abs();
        return if near(at_low) {
            Some(*range.start())
        } else {
            near(at_high).then_some(*range.end())
        };
    }
    // Impedance falls about evenly with the logarithm of the width.
    for turn in 0..24 {
        if high - low < 2.0 * STEP || (at_low - at_high).abs() < 1e-9 {
            break;
        }
        let part = if turn % 3 == 2 { 0.5 } else { at_low / (at_low - at_high) };
        let middle = low * (high / low).powf(part);
        let middle = round(middle.clamp(low + STEP, high - STEP).max(low)) as f64;
        let value = f(middle as Nm)? - wanted;
        if value.abs() < 2e-4 * wanted.abs() {
            return Some(middle as Nm);
        }
        if value > 0.0 {
            (low, at_low) = (middle, value);
        } else {
            (high, at_high) = (middle, value);
        }
    }
    Some(round(if at_low.abs() < at_high.abs() { low } else { high }))
}

/// The delay of a line in empty space, in picoseconds per millimetre. No line is faster.
pub const FASTEST: f64 = PER_MILLIMETRE / LIGHT;
