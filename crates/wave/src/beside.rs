//! What one signal does to another one beside it.
//!
//! Both are worked out alone. The electric field between them is a small current out of the one into
//! the other at each place, and the magnetic field a small voltage along it. What such a source does at
//! the receiver follows from the other way round, by reciprocity: from what a current at the receiver
//! would do at that place. What the disturbed track does back is left out, which is right to the square
//! of the coupling: to 1 % where a tenth comes over.

use crate::dense::ZERO;
use crate::line::Line;
use ecad_sim::Complex;

/// The voltage of a track at one place, and its current from near to far, at each frequency.
pub type Wave = Vec<[Complex; 2]>;

/// What two tracks are to each other at each frequency: ohms along them and siemens across, each metre.
/// Most of it is the magnetic and the electric field, a little is loss in planes that both share. Between
/// two planes the fields cancel out at the far end, so there it is the loss that counts.
pub type Between = Vec<[Complex; 2]>;

/// Takes [`Between`] for two tracks of a line of several.
pub fn between(line: &Line, a: usize, b: usize, hertz: &[f64]) -> Between {
    let one = |&f: &f64| {
        let at = line.at(f);
        [at.along.at(a, b), at.across.at(a, b)]
    };
    hertz.iter().map(one).collect()
}

/// Some metres of two tracks side by side.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Beside {
    pub metres: f64,
    /// Whether both go the same way, from near to far.
    pub is_along: bool,
}

impl Beside {
    /// Adds what the receiver of a track gets to see. `sent` is the wave on the other track, and `heard`
    /// the one on this track for one ampere into its receiver. The stretch has to be short compared
    /// with a wave, a millimetre or two.
    pub fn add(&self, between: &Between, sent: &Wave, heard: &Wave, out: &mut [Complex]) {
        let metres = Complex::from(self.metres);
        let same = Complex::from(if self.is_along { 1.0 } else { -1.0 });
        for (((b, s), h), out) in between.iter().zip(sent).zip(heard).zip(out) {
            *out += (same * b[0] * s[1] * h[1] - b[1] * s[0] * h[0]) * metres;
        }
    }
}

/// Nothing yet, at each frequency.
pub fn silence(hertz: &[f64]) -> Vec<Complex> {
    vec![ZERO; hertz.len()]
}
