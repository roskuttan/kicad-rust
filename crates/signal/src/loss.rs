//! What a line loses on the way: heat in the copper and in the insulation.
//!
//! At high frequencies current only flows in a thin skin of the copper. How it is spread over the
//! surface follows from the field without any loss, so that field gives the resistance too. It is
//! the usual first order: right as long as the loss of each wavelength is small, as on all boards.

use crate::field::{PerMetre, Section};
use std::f64::consts::PI;

/// Of copper foil, in ohm metres. Foil is a little worse than pure copper.
pub const RESISTIVITY: f64 = 1.8e-8;
const MU_0: f64 = 4e-7 * PI;

/// What the loss of a line follows from, for all tracks that are not ground. Lengths are in the unit
/// of the cut.
#[derive(Clone, PartialEq, Debug)]
pub struct Losses {
    /// One over the width that a current really uses, row by row. With the resistance of a square of
    /// skin this gives the resistance of a length. Values beside the diagonal are what a current in
    /// one track heats with that of another.
    pub narrow: Vec<Vec<f64>>,
    /// The cut through the copper of each track.
    pub area: Vec<f64>,
    /// Each insulating material.
    pub shares: Vec<Share>,
}

/// What one insulating material does to a line.
#[derive(Clone, PartialEq, Debug)]
pub struct Share {
    pub permittivity: f64,
    /// The loss tangent.
    pub loss: f64,
    /// How much capacitance changes with this material, for a change by its whole permittivity. In
    /// farads per metre.
    pub capacitance: Vec<Vec<f64>>,
}

/// The surface of the copper.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Surface {
    /// In ohm metres.
    pub resistivity: f64,
    /// How rough it is, as the root of the mean square, in micrometres.
    pub roughness: f64,
}

impl Default for Surface {
    /// Foil for usual boards, with the inner side roughened to hold on to the insulation.
    fn default() -> Surface {
        Surface { resistivity: RESISTIVITY, roughness: 1.0 }
    }
}

impl Surface {
    /// How deep a current goes, in metres.
    pub fn skin(&self, hertz: f64) -> f64 {
        (self.resistivity / (PI * hertz * MU_0)).sqrt()
    }

    /// The resistance of a square at a frequency. Rough copper has a longer way for the current, by
    /// the formula of Hammerstad and Jensen, which ends at twice the resistance.
    pub fn square(&self, hertz: f64) -> f64 {
        let skin = self.skin(hertz);
        let rough = 1.4 * (self.roughness * 1e-6 / skin).powi(2);
        self.resistivity / skin * (1.0 + 2.0 / PI * rough.atan())
    }
}

/// How far surfaces step back, as a part of the thickness of the copper. The result is the same from
/// a tenth down to a thousandth.
const STEP: f64 = 0.01;
/// By this part a permittivity is changed to see what that does.
const NUDGE: f64 = 0.02;

impl Section {
    /// Works out what the loss follows from. `None` where [`Section::solve`] has no answer.
    pub fn losses(&self) -> Option<Losses> {
        let base = self.solve()?;
        let signals = self.strips.iter().filter(|s| !s.is_ground);
        Some(Losses {
            narrow: self.narrow()?,
            area: signals.map(|s| (s.right - s.left) * self.copper).collect(),
            shares: self.shares(&base)?,
        })
    }

    /// By the rule of Wheeler: a current in the skin makes as much resistance as the inductance
    /// would grow if all surfaces of the copper stepped back a little. That is far steadier than to
    /// add up the current itself, which has no limit at the edges.
    fn narrow(&self) -> Option<Vec<Vec<f64>>> {
        let step = STEP * self.copper;
        let (more, less) = (self.stepped(step).bare_inductance()?, self.stepped(-step).bare_inductance()?);
        let row = |(a, b): (&Vec<f64>, &Vec<f64>)| {
            a.iter().zip(b).map(|(a, b)| (a - b) / (2.0 * step) / MU_0).collect()
        };
        Some(more.iter().zip(&less).map(row).collect())
    }

    /// The same with all copper surfaces moved back into the copper.
    fn stepped(&self, by: f64) -> Section {
        let mut out = self.clone();
        // The plane goes down and the underside of the tracks up. The plane above goes up as much as
        // that underside does.
        if let Some(sheet) = out.below.first_mut() {
            sheet.height += 2.0 * by;
        }
        out.copper -= 2.0 * by;
        for s in &mut out.strips {
            (s.left, s.right) = (s.left + by, s.right - by);
        }
        out
    }

    /// How the capacitance follows each material, found by changing one after the other.
    fn shares(&self, base: &PerMetre) -> Option<Vec<Share>> {
        let sheets = self.below.iter().chain(&self.above).map(|s| (s.permittivity, s.loss));
        let coat = self.coat.iter().map(|c| (c.permittivity, c.loss));
        let mut kinds: Vec<(f64, f64)> = Vec::new();
        for kind in sheets.chain(coat).filter(|k| k.0 > 1.0) {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        let change = |kind: (f64, f64)| {
            let mut other = self.clone();
            let more = |permittivity: &mut f64, loss: f64| {
                if (*permittivity, loss) == kind {
                    *permittivity *= 1.0 + NUDGE;
                }
            };
            other.below.iter_mut().chain(&mut other.above).for_each(|s| more(&mut s.permittivity, s.loss));
            other.coat.iter_mut().for_each(|c| more(&mut c.permittivity, c.loss));
            let mut change = other.solve()?.capacitance;
            for (row, base) in change.iter_mut().zip(&base.capacitance) {
                row.iter_mut().zip(base).for_each(|(v, b)| *v = (*v - b) / NUDGE);
            }
            Some(Share { permittivity: kind.0, loss: kind.1, capacitance: change })
        };
        kinds.into_iter().map(change).collect()
    }
}
