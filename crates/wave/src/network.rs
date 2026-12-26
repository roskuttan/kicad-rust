//! Lines and parts joined to a network, solved at one frequency after the other.

use crate::dense::{ONE, Square, ZERO};
use crate::line::{AtFrequency, Line};
use crate::touchstone::Touchstone;
use ecad_sim::Complex;
use ecad_sim::matrix::{Entries, Entry, Factors, Pattern};
use rayon::prelude::*;
use std::f64::consts::TAU;
use std::sync::Arc;

/// A point of the network. [`GROUND`] is the one that all voltages are measured from.
pub type Node = usize;
pub const GROUND: Node = 0;

/// What holds a point that nothing else holds, in siemens. Far less than any part has.
const HOLD: f64 = 1e-9;
/// The lowest frequency that lines are worked out for. Below it nothing changes any more.
const LOWEST: f64 = 1.0;

/// A resistance, an inductance and a capacitance one after the other. Every real capacitor or coil
/// has all three.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Branch {
    pub ohms: f64,
    pub henries: f64,
    /// `None` for a part that lets direct current through.
    pub farads: Option<f64>,
    /// The frequency at which `ohms` is right, if it grows with the root of the frequency, as in the
    /// wire of a coil.
    pub skin_from: Option<f64>,
}

impl Branch {
    pub fn resistor(ohms: f64) -> Branch {
        Branch { ohms, ..Branch::default() }
    }

    pub fn coil(henries: f64) -> Branch {
        Branch { henries, ..Branch::default() }
    }

    pub fn capacitor(farads: f64) -> Branch {
        Branch { farads: Some(farads), ..Branch::default() }
    }

    pub fn impedance(&self, hertz: f64) -> Complex {
        let omega = TAU * hertz.max(LOWEST);
        let ohms = match self.skin_from {
            Some(at) => self.ohms * (hertz / at).sqrt().max(0.02),
            None => self.ohms,
        };
        let back = self.farads.map_or(0.0, |c| 1.0 / (omega * c));
        Complex::new(ohms.max(1e-6), omega * self.henries - back)
    }
}

#[derive(Clone, Debug)]
enum Part {
    /// The first half of the points is the near end of its tracks.
    Line { line: usize, metres: f64 },
    Branch(Branch),
    /// A line without loss, for holes and connectors: ohms and seconds.
    Ideal(f64, f64),
    /// A part that was measured or that its maker describes. The last point is its ground.
    Measured(Arc<Touchstone>),
}

/// A place where a signal goes in or comes out, between two points.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Port {
    pub at: Node,
    pub back: Node,
    pub ohms: f64,
}

impl Port {
    pub fn new(at: Node, ohms: f64) -> Port {
        Port { at, back: GROUND, ohms }
    }

    /// Between the two lines of a pair.
    pub fn between(at: Node, back: Node, ohms: f64) -> Port {
        Port { at, back, ohms }
    }
}

/// There is no solution at this frequency, in hertz.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct NoSolution(pub f64);

impl std::fmt::Display for NoSolution {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "the circuit has no solution at {:.3} GHz", self.0 / 1e9)
    }
}

impl std::error::Error for NoSolution {}

#[derive(Clone, Debug, Default)]
pub struct Network {
    points: usize,
    lines: Vec<Line>,
    parts: Vec<(Part, Vec<Node>)>,
}

impl Network {
    pub fn point(&mut self) -> Node {
        self.points += 1;
        self.points
    }

    pub fn points(&self) -> usize {
        self.points
    }

    /// Makes a kind of line known, to be used for any number of stretches.
    pub fn line(&mut self, line: Line) -> usize {
        self.lines.push(line);
        self.lines.len() - 1
    }

    /// Adds some metres of a line. `near` and `far` have a point for each of its tracks.
    ///
    /// Gives its number, for [`Solved::along`].
    pub fn stretch(&mut self, line: usize, metres: f64, near: &[Node], far: &[Node]) -> usize {
        let tracks = self.lines[line].tracks();
        assert!(near.len() == tracks && far.len() == tracks, "a point for each end of each track");
        let points = near.iter().chain(far).copied().collect();
        self.parts.push((Part::Line { line, metres }, points));
        self.parts.len() - 1
    }

    pub fn branch(&mut self, branch: Branch, a: Node, b: Node) {
        self.parts.push((Part::Branch(branch), vec![a, b]));
    }

    /// Adds a line without loss that takes so many seconds, for holes, connectors and packages.
    pub fn ideal(&mut self, ohms: f64, seconds: f64, a: Node, b: Node) {
        self.parts.push((Part::Ideal(ohms, seconds), vec![a, b]));
    }

    /// Adds a part by its measured values, with a point for each port.
    pub fn measured(&mut self, part: Arc<Touchstone>, at: &[Node], ground: Node) {
        assert!(at.len() == part.ports(), "a point for each port");
        let points = at.iter().copied().chain([ground]).collect();
        self.parts.push((Part::Measured(part), points));
    }

    /// The network with something at its ports, ready to be solved at any frequency.
    pub fn with(&self, ports: &[Port]) -> Loaded<'_> {
        let mut entries = Entries::default();
        let mut places = |points: &[Node]| -> Vec<Entry> {
            let each = |&a: &Node| points.iter().map(move |&b| (a, b));
            points.iter().flat_map(each).map(|(a, b)| entries.at(a, b)).collect()
        };
        let parts = self.parts.iter().map(|(_, points)| places(points)).collect();
        let loads = ports.iter().map(|p| places(&[p.at, p.back])).collect();
        let hold = (1..=self.points).map(|n| places(&[n])[0]).collect();
        let pattern = entries.pattern(self.points);
        Loaded { network: self, ports: ports.to_vec(), parts, loads, hold, pattern, count: entries.count() }
    }

    /// The S-parameters between ports at each frequency.
    pub fn scattering(&self, ports: &[Port], hertz: &[f64]) -> Result<Vec<Square>, NoSolution> {
        let loaded = self.with(ports);
        loaded.each(hertz, |solved| solved.scattering())
    }
}

pub struct Loaded<'a> {
    network: &'a Network,
    ports: Vec<Port>,
    parts: Vec<Vec<Entry>>,
    loads: Vec<Vec<Entry>>,
    hold: Vec<Entry>,
    pattern: Pattern,
    count: usize,
}

/// A network at one frequency.
pub struct Solved<'a> {
    loaded: &'a Loaded<'a>,
    pub hertz: f64,
    /// How currents into each part follow from the voltages at its points.
    admittances: Vec<Square>,
    factors: Factors<Complex>,
}

impl Loaded<'_> {
    /// Solves at each frequency, several at once, and gives what `of` makes of it.
    pub fn each<T: Send>(
        &self,
        hertz: &[f64],
        of: impl Fn(&mut Solved) -> T + Sync,
    ) -> Result<Vec<T>, NoSolution> {
        // Neighbours can use the same order of the equations.
        let groups = hertz.par_chunks(16).map(|group| {
            let mut last: Option<Factors<Complex>> = None;
            group
                .iter()
                .map(|&f| {
                    let mut solved = self.at(f, last.take())?;
                    let out = of(&mut solved);
                    last = Some(solved.factors);
                    Ok(out)
                })
                .collect::<Result<Vec<T>, NoSolution>>()
        });
        Ok(groups.collect::<Result<Vec<_>, _>>()?.into_iter().flatten().collect())
    }

    fn at(&self, hertz: f64, factors: Option<Factors<Complex>>) -> Result<Solved<'_>, NoSolution> {
        let fault = NoSolution(hertz);
        let at = hertz.max(LOWEST);
        let lines: Vec<AtFrequency> = self.network.lines.iter().map(|l| l.at(at)).collect();
        let mut values = vec![ZERO; self.count];
        let mut add = |places: &[Entry], what: &Square| {
            places.iter().zip(&what.values).for_each(|(&p, &v)| values[p] += v);
        };
        let mut admittances = Vec::with_capacity(self.parts.len());
        for ((part, _), places) in self.network.parts.iter().zip(&self.parts) {
            let admittance = match part {
                Part::Line { line, metres } => lines[*line].admittance(*metres).ok_or(fault)?,
                Part::Branch(branch) => between(ONE / branch.impedance(at)),
                Part::Ideal(ohms, seconds) => {
                    let (sin, cos) = (TAU * at * seconds).sin_cos();
                    let by = Complex::new(0.0, -1.0 / (ohms * if sin.abs() < 1e-9 { 1e-9 } else { sin }));
                    let (own, across) = (by * Complex::from(cos), -by);
                    Square { size: 2, values: vec![own, across, across, own] }
                }
                Part::Measured(part) => part.admittance(at).ok_or(fault)?,
            };
            add(places, &admittance);
            admittances.push(admittance);
        }
        for (port, places) in self.ports.iter().zip(&self.loads) {
            add(places, &between(Complex::new(1.0 / port.ohms, 0.0)));
        }
        for &place in &self.hold {
            values[place] += Complex::new(HOLD, 0.0);
        }
        let factors = match factors {
            Some(mut f) => f.again(&values).ok().map(|()| f),
            None => None,
        };
        let factors = match factors {
            Some(f) => f,
            None => Factors::new(&self.pattern, &values).map_err(|_| fault)?,
        };
        Ok(Solved { loaded: self, hertz: at, admittances, factors })
    }
}

/// Something that joins two points.
fn between(siemens: Complex) -> Square {
    Square { size: 2, values: vec![siemens, -siemens, -siemens, siemens] }
}

impl Solved<'_> {
    /// The voltage at each point, from place 1 on, if a source of 1 V feeds a port through the
    /// resistance of that port.
    pub fn driven(&mut self, port: usize) -> Vec<Complex> {
        let Port { at, back, ohms } = self.loaded.ports[port];
        self.fed(&[(at, 1.0 / ohms), (back, -1.0 / ohms)])
    }

    /// The same for currents into points, in amperes.
    pub fn fed(&mut self, currents: &[(Node, f64)]) -> Vec<Complex> {
        let mut volts = vec![ZERO; self.loaded.network.points + 1];
        currents.iter().for_each(|&(at, amps)| volts[at] += Complex::new(amps, 0.0));
        volts[GROUND] = ZERO;
        self.factors.solve(&mut volts);
        volts
    }

    /// The voltage of each track of a stretch and the current that goes from its near to its far end, both
    /// as the mean of the two ends. `volts` is what [`Solved::driven`] or [`Solved::fed`] gave.
    pub fn along(&self, stretch: usize, volts: &[Complex]) -> Vec<[Complex; 2]> {
        let (points, admittance) = (&self.loaded.network.parts[stretch].1, &self.admittances[stretch]);
        let n = points.len() / 2;
        let into = |i: usize| {
            let each = points.iter().enumerate().map(|(j, &p)| admittance.at(i, j) * volts[p]);
            each.fold(ZERO, |a, b| a + b)
        };
        let half = Complex::from(0.5);
        let mean = |i: usize| [(volts[points[i]] + volts[points[i + n]]) * half, (into(i) - into(i + n)) * half];
        (0..n).map(mean).collect()
    }

    /// The charge that each track of a stretch holds, in coulombs.
    pub fn held(&self, stretch: usize, volts: &[Complex]) -> Vec<Complex> {
        let (points, admittance) = (&self.loaded.network.parts[stretch].1, &self.admittances[stretch]);
        let n = points.len() / 2;
        let into = |i: usize| {
            let each = points.iter().enumerate().map(|(j, &p)| admittance.at(i, j) * volts[p]);
            each.fold(ZERO, |a, b| a + b)
        };
        // What goes in at both ends stays there until the voltage turns.
        let per = Complex::new(0.0, -1.0 / (TAU * self.hertz));
        (0..n).map(|i| (into(i) + into(i + n)) * per).collect()
    }

    pub fn scattering(&mut self) -> Square {
        let ports = self.loaded.ports.clone();
        let mut out = Square::zero(ports.len());
        for (j, from) in ports.iter().enumerate() {
            let volts = self.driven(j);
            for (i, to) in ports.iter().enumerate() {
                let part = (volts[to.at] - volts[to.back]) * Complex::from(2.0 * (from.ohms / to.ohms).sqrt());
                *out.at_mut(i, j) = if i == j { part - ONE } else { part };
            }
        }
        out
    }
}
