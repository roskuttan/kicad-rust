//! Sources that follow an expression (B), and elements whose values do.

use super::{Branch, Device, Setup, into};
use crate::matrix::{Complex, Entry};
use crate::state::{Goal, Phase, Sim, SmallSignal, State};
use ecad_spice::{Element, Formula, Input, Moment, Work};

/// A formula with the unknowns it depends on.
struct Follower {
    formula: Formula,
    inputs: Vec<usize>,
    /// Quantities of which the formula takes the rate of change.
    rates: Vec<State>,
    values: Vec<f64>,
    slopes: Vec<f64>,
    offsets: Vec<f64>,
    value: f64,
    /// Whether the value depends on more than its inputs.
    is_moving: bool,
    /// Whether what was calculated last is for normal rounds.
    is_known: bool,
}

/// Inputs that moved less than that, in volts and as a part, leave a formula as it was. It goes on in
/// a straight line from there, so the error is only that of the curve over this way.
const STILL: f64 = 1e-8;

impl Follower {
    fn new(setup: &mut Setup, formula: &Formula) -> Follower {
        let place = |input: &Input| match *input {
            Input::Voltage(node) => node,
            Input::Current(element) => setup.currents[element],
        };
        let inputs: Vec<_> = formula.inputs.iter().map(place).collect();
        Follower {
            values: vec![0.0; inputs.len()],
            slopes: vec![0.0; inputs.len()],
            rates: (0..formula.rates).map(|_| setup.charge()).collect(),
            offsets: vec![0.0; formula.rates],
            formula: formula.clone(),
            inputs,
            value: 0.0,
            is_moving: formula.uses_time() || formula.rates > 0,
            is_known: false,
        }
    }

    /// Calculates the value and the slopes at the voltages of the last iteration.
    fn follow(&mut self, sim: &mut Sim) {
        let is_still = |(old, input): (&f64, &usize)| {
            let new = sim.x[*input];
            (new - old).abs() <= STILL * (1.0 + new.abs())
        };
        let is_normal = !self.is_moving && !sim.is_dc();
        if is_normal && self.is_known && self.values.iter().zip(&self.inputs).all(is_still) {
            return;
        }
        self.is_known = is_normal;
        for (value, input) in self.values.iter_mut().zip(&self.inputs) {
            *value = sim.x[*input];
        }
        let mut work = std::mem::take(&mut sim.work);
        let mut moment = Moment { time: sim.time, ..Moment::default() };
        if !self.rates.is_empty() && !sim.is_dc() {
            if sim.phase == Phase::First {
                // What changes from now on starts at rest.
                self.formula.value(&self.values, &moment, &mut work);
                self.formula.rate_values(&work, &mut self.offsets);
                for (state, value) in self.rates.iter().zip(&self.offsets) {
                    sim.charge(*state, *value);
                }
            }
            for (offset, state) in self.offsets.iter_mut().zip(&self.rates) {
                *offset = sim.history(*state);
            }
            moment.slope = sim.ag[0];
            moment.offsets = &self.offsets;
        }
        self.value = self.formula.value(&self.values, &moment, &mut work);
        self.formula.derivatives(&moment, &mut work, &mut self.slopes);
        if !moment.offsets.is_empty() {
            let mut charges = std::mem::take(&mut self.offsets);
            self.formula.rate_values(&work, &mut charges);
            for (state, charge) in self.rates.iter().zip(&charges) {
                sim.charge(*state, *charge);
            }
            self.offsets = charges;
        }
        sim.work = work;
        if sim.goal == Goal::Start && sim.source_factor != 1.0 {
            self.value *= sim.source_factor;
            for slope in &mut self.slopes {
                *slope *= sim.source_factor;
            }
        }
    }

    /// The value at voltages of zero, if it went on in a straight line.
    fn offset(&self) -> f64 {
        let terms = self.values.iter().zip(&self.slopes).map(|(value, slope)| value * slope);
        self.value - terms.sum::<f64>()
    }

    /// Adds the slopes for small signals to the entries.
    fn small(&self, sim: &Sim, frequency: f64, mut add: impl FnMut(usize, f64, f64)) {
        let values: Vec<f64> = self.inputs.iter().map(|&input| sim.x[input]).collect();
        let mut work = Work::default();
        let mut moment = Moment { frequency, ..Moment::default() };
        self.formula.value(&values, &moment, &mut work);
        let mut still = vec![0.0; values.len()];
        self.formula.derivatives(&moment, &mut work, &mut still);
        let mut moving = still.clone();
        if self.formula.rates > 0 {
            let offsets = vec![0.0; self.formula.rates];
            moment.slope = 1.0;
            moment.offsets = &offsets;
            self.formula.derivatives(&moment, &mut work, &mut moving);
        }
        for (at, (still, moving)) in still.into_iter().zip(moving).enumerate() {
            add(at, still, moving - still);
        }
    }

    /// The value for the present unknowns, without a change of what is remembered.
    fn present(&self, sim: &Sim) -> f64 {
        let values: Vec<f64> = self.inputs.iter().map(|&input| sim.x[input]).collect();
        let mut moment = Moment { time: sim.time, ..Moment::default() };
        let offsets: Vec<f64> = self.rates.iter().map(|&state| sim.history(state)).collect();
        if !sim.is_dc() {
            moment.slope = sim.ag[0];
            moment.offsets = &offsets;
        }
        self.formula.value(&values, &moment, &mut Work::default())
    }
}

pub struct VoltageFormula {
    branch: Branch,
    follower: Follower,
    entries: Vec<Entry>,
}

impl VoltageFormula {
    pub fn new(setup: &mut Setup, at: usize, _: &Element, formula: &Formula) -> VoltageFormula {
        let branch = setup.branch(at);
        let follower = Follower::new(setup, formula);
        let row = branch.current;
        let entries = follower.inputs.iter().map(|&input| setup.entries.at(row, input)).collect();
        VoltageFormula { branch, follower, entries }
    }
}

impl Device for VoltageFormula {
    fn load(&mut self, sim: &mut Sim) {
        self.branch.load(sim);
        self.follower.follow(sim);
        for (&entry, slope) in self.entries.iter().zip(&self.follower.slopes) {
            sim.matrix[entry] -= slope;
        }
        sim.right[self.branch.current] += self.follower.offset();
    }

    fn load_small(&self, sim: &Sim, small: &mut SmallSignal) {
        self.branch.small(small);
        self.follower.small(sim, small.frequency, |at, still, moving| {
            small.add(self.entries[at], -still, -moving);
        });
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = sim.x[self.branch.current];
        into(terminal, current)
    }

    fn small_current(&self, _: &Sim, _: &SmallSignal, x: &[Complex], terminal: usize) -> Complex {
        into(terminal, x[self.branch.current])
    }
}

pub struct CurrentFormula {
    pair: [usize; 2],
    follower: Follower,
    entries: Vec<[Entry; 2]>,
}

impl CurrentFormula {
    pub fn new(setup: &mut Setup, element: &Element, formula: &Formula) -> CurrentFormula {
        let follower = Follower::new(setup, formula);
        let pair = [element.nodes[0], element.nodes[1]];
        let entries = follower.inputs.iter();
        let entries = entries.map(|&input| pair.map(|node| setup.entries.at(node, input)));
        CurrentFormula { pair, entries: entries.collect(), follower }
    }
}

impl Device for CurrentFormula {
    fn load(&mut self, sim: &mut Sim) {
        self.follower.follow(sim);
        for (&[a, b], slope) in self.entries.iter().zip(&self.follower.slopes) {
            sim.matrix[a] += slope;
            sim.matrix[b] -= slope;
        }
        let offset = self.follower.offset();
        sim.right[self.pair[0]] -= offset;
        sim.right[self.pair[1]] += offset;
    }

    fn load_small(&self, sim: &Sim, small: &mut SmallSignal) {
        self.follower.small(sim, small.frequency, |at, still, moving| {
            let [a, b] = self.entries[at];
            small.add(a, still, moving);
            small.add(b, -still, -moving);
        });
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = self.follower.present(sim);
        into(terminal, current)
    }

    fn small_current(
        &self,
        sim: &Sim,
        small: &SmallSignal,
        x: &[Complex],
        terminal: usize,
    ) -> Complex {
        let mut current = Complex::default();
        self.follower.small(sim, small.frequency, |at, still, moving| {
            let slope = Complex::new(still, small.omega * moving);
            current += slope * x[self.follower.inputs[at]];
        });
        into(terminal, current)
    }
}
