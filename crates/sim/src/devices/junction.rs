//! What all semiconductors share: junctions, their charges, and limits for the iteration.

use super::Setup;
use crate::matrix::{Complex, Entry};
use crate::state::{Goal, Phase, Sim, SmallSignal, State};
use ecad_spice::Settings;

/// The charge of an electron and the constant of Boltzmann, as ngspice has them.
pub const CHARGE: f64 = 1.6021766208e-19;
pub const BOLTZMANN: f64 = 1.38064852e-23;
/// The temperature to which built-in formulas refer, in kelvin.
pub const REFERENCE: f64 = 300.15;

/// The nodes of a device and what it adds to their equations.
///
/// Nodes are named by their place in the device. Currents are positive if they flow through the
/// device from the first node to the second.
pub struct Block {
    pub nodes: Vec<usize>,
    entries: Vec<Entry>,
    cells: Vec<(usize, usize, Entry)>,
    /// The conductances from voltages to currents, by row and column.
    conductances: Vec<f64>,
    currents: Vec<f64>,
    /// -1 for devices with all voltages and currents the other way round.
    pub sign: f64,
    /// How many devices there are in parallel.
    pub count: f64,
}

/// A voltage that a current depends on: between which nodes, how much the current changes, and at
/// which voltage it was calculated.
pub type Slope = ([usize; 2], f64, f64);

impl Block {
    /// Nodes in the same group affect each other.
    pub fn new(setup: &mut Setup, nodes: Vec<usize>, groups: &[&[usize]]) -> Block {
        let size = nodes.len();
        let mut block = Block {
            entries: vec![0; size * size],
            cells: Vec::new(),
            conductances: vec![0.0; size * size],
            currents: vec![0.0; size],
            sign: 1.0,
            count: 1.0,
            nodes,
        };
        block.link(setup, groups);
        block
    }

    /// Lets more nodes affect each other.
    pub fn link(&mut self, setup: &mut Setup, groups: &[&[usize]]) {
        let size = self.nodes.len();
        for group in groups {
            for &row in *group {
                for &column in *group {
                    let entry = setup.entries.at(self.nodes[row], self.nodes[column]);
                    if entry != 0 && self.entries[row * size + column] == 0 {
                        self.entries[row * size + column] = entry;
                        self.cells.push((row, column, entry));
                    }
                }
            }
        }
    }

    /// The voltage between two nodes, turned round for devices of the other polarity.
    pub fn voltage(&self, sim: &Sim, a: usize, b: usize) -> f64 {
        self.sign * sim.voltage(self.nodes[a], self.nodes[b])
    }

    pub fn clear(&mut self) {
        self.conductances.fill(0.0);
        self.currents.fill(0.0);
    }

    /// Adds a current from one node to another.
    pub fn flow(&mut self, [from, to]: [usize; 2], current: f64, slopes: &[Slope]) {
        let size = self.nodes.len();
        let mut rest = current;
        for &([a, b], conductance, voltage) in slopes {
            rest -= conductance * voltage;
            self.conductances[from * size + a] += conductance;
            self.conductances[from * size + b] -= conductance;
            self.conductances[to * size + a] -= conductance;
            self.conductances[to * size + b] += conductance;
        }
        self.currents[from] += rest;
        self.currents[to] -= rest;
    }

    /// Puts a conductance between two nodes.
    pub fn conduct(&mut self, a: usize, b: usize, conductance: f64) {
        self.flow([a, b], 0.0, &[([a, b], conductance, 0.0)]);
    }

    /// Writes everything into the equations of the circuit.
    pub fn load(&self, sim: &mut Sim) {
        let size = self.nodes.len();
        for &(row, column, entry) in &self.cells {
            sim.matrix[entry] += self.count * self.conductances[row * size + column];
        }
        for (&node, current) in self.nodes.iter().zip(&self.currents) {
            sim.right[node] -= self.sign * self.count * current;
        }
    }

    /// The current into a node of the device.
    pub fn current(&self, sim: &Sim, node: usize) -> f64 {
        let size = self.nodes.len();
        let row = &self.conductances[node * size..(node + 1) * size];
        let by_voltage: f64 = self.nodes.iter().zip(row).map(|(&n, g)| g * sim.x[n]).sum();
        self.count * (by_voltage + self.sign * self.currents[node])
    }

    /// Adds a current from one node to another that follows a small signal.
    pub fn small(
        &self,
        small: &mut SmallSignal,
        [from, to]: [usize; 2],
        [a, b]: [usize; 2],
        conductance: f64,
        capacitance: f64,
    ) {
        let size = self.nodes.len();
        let (g, c) = (self.count * conductance, self.count * capacitance);
        small.add(self.entries[from * size + a], g, c);
        small.add(self.entries[from * size + b], -g, -c);
        small.add(self.entries[to * size + a], -g, -c);
        small.add(self.entries[to * size + b], g, c);
    }

    /// What one of the currents above is at a node. `x` holds the unknowns.
    pub fn small_part(
        &self,
        x: &[Complex],
        node: usize,
        [from, to]: [usize; 2],
        [a, b]: [usize; 2],
        admittance: Complex,
    ) -> Complex {
        if (from == node) == (to == node) {
            return Complex::default();
        }
        let count = if from == node { self.count } else { -self.count };
        Complex::from(count) * admittance * (x[self.nodes[a]] - x[self.nodes[b]])
    }
}

impl Sim {
    /// Where a voltage goes if it changes as in the last step.
    pub fn predicted(&self, state: State) -> f64 {
        let part = self.delta / self.deltas[1];
        (1.0 + part) * self.states[1][state] - part * self.states[2][state]
    }

    /// Whether charges are needed at this moment.
    pub fn needs_charges(&self) -> bool {
        self.goal == Goal::Transient || self.phase == Phase::SmallSignal
    }

    /// Follows a charge whose capacitance changes with the voltage: each step adds its part. Gives
    /// the current into it and the slope of that.
    pub fn grow(&mut self, state: State, now: f64, change: f64, capacitance: f64) -> (f64, f64) {
        if self.goal != Goal::Transient {
            *self.now(state) = now * capacitance;
            return (0.0, 0.0);
        }
        let charge = match self.phase {
            Phase::First => {
                *self.now(state) = self.last(state);
                return (0.0, 0.0);
            }
            Phase::Predict => self.predicted(state),
            _ => self.last(state) + change * capacitance,
        };
        (self.charge(state, charge), self.ag[0] * capacitance)
    }

    /// Keeps the change of a junction's voltage so small that its current does not explode.
    pub fn limit_junction(&mut self, new: f64, old: f64, vt: f64, critical: f64) -> f64 {
        let limited = limit_junction(new, old, vt, critical);
        self.unsettled |= limited.is_some();
        limited.unwrap_or(new)
    }
}

/// Gives a new voltage if the change is too large.
fn limit_junction(new: f64, old: f64, vt: f64, critical: f64) -> Option<f64> {
    if new > critical && (new - old).abs() > vt + vt {
        return Some(if old > 0.0 {
            let steps = (new - old) / vt;
            if steps > 0.0 {
                old + vt * (2.0 + (steps - 2.0).ln())
            } else {
                old - vt * (2.0 + (2.0 - steps).ln())
            }
        } else {
            vt * (new / vt).ln()
        });
    }
    let least = if old > 0.0 { -old - 1.0 } else { 2.0 * old - 1.0 };
    (new < 0.0 && new < least).then_some(least)
}

/// Keeps the change of a gate's voltage small near the threshold.
pub fn limit_gate(new: f64, old: f64, threshold: f64) -> f64 {
    let high = (2.0 * (old - threshold)).abs() + 2.0;
    let low = (old - threshold).abs() + 1.0;
    let far = threshold + 3.5;
    let change = new - old;
    if old >= far {
        if change > 0.0 {
            if change >= high { old + high } else { new }
        } else if new >= far {
            if -change > low { old - low } else { new }
        } else {
            new.max(threshold + 2.0)
        }
    } else if old >= threshold {
        if change <= 0.0 { new.max(threshold - 0.5) } else { new.min(threshold + 4.0) }
    } else if change <= 0.0 {
        if -change > high { old - high } else { new }
    } else if new <= threshold + 0.5 {
        if change > low { old + low } else { new }
    } else {
        threshold + 0.5
    }
}

/// Keeps the change of a drain's voltage small.
pub fn limit_drain(new: f64, old: f64) -> f64 {
    if old >= 3.5 {
        if new > old {
            new.min(3.0 * old + 2.0)
        } else if new < 3.5 {
            new.max(2.0)
        } else {
            new
        }
    } else if new > old {
        new.min(4.0)
    } else {
        new.max(-0.5)
    }
}

/// The voltage above which steps are limited.
pub fn critical_voltage(vt: f64, saturation: f64) -> f64 {
    vt * (vt / (std::f64::consts::SQRT_2 * saturation)).ln()
}

/// The current through a junction and its slope.
pub fn conduction(voltage: f64, vt: f64, saturation: f64) -> (f64, f64) {
    if voltage >= -3.0 * vt {
        let grown = (voltage / vt).exp();
        (saturation * (grown - 1.0), saturation * grown / vt)
    } else {
        reverse(voltage, vt, saturation)
    }
}

/// The current through a blocking junction and its slope.
pub fn reverse(voltage: f64, vt: f64, saturation: f64) -> (f64, f64) {
    let part = 3.0 * vt / (voltage * std::f64::consts::E);
    let part = part * part * part;
    (-saturation * (1.0 + part), saturation * 3.0 * part / voltage)
}

/// The charge that a junction holds in its depletion layer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Depletion {
    capacitance: f64,
    potential: f64,
    grading: f64,
    /// From here on the capacitance is a straight line.
    knee: f64,
    f1: f64,
    f2: f64,
    f3: f64,
}

impl Depletion {
    /// `fraction` of the potential is where the straight line begins (FC).
    pub fn new(capacitance: f64, potential: f64, grading: f64, fraction: f64) -> Depletion {
        let log = (1.0 - fraction).ln();
        Depletion {
            capacitance,
            potential,
            grading,
            knee: fraction * potential,
            f1: potential * (1.0 - ((1.0 - grading) * log).exp()) / (1.0 - grading),
            f2: ((1.0 + grading) * log).exp(),
            f3: 1.0 - fraction * (1.0 + grading),
        }
    }

    pub fn exists(&self) -> bool {
        self.capacitance != 0.0
    }

    /// The charge at a voltage and its slope.
    pub fn at(&self, voltage: f64) -> (f64, f64) {
        let Depletion { capacitance, potential, grading, knee, f1, f2, f3 } = *self;
        if capacitance == 0.0 {
            return (0.0, 0.0);
        }
        if voltage < knee {
            let part = 1.0 - voltage / potential;
            let power = (-grading * part.ln()).exp();
            let charge = potential * capacitance * (1.0 - part * power) / (1.0 - grading);
            (charge, capacitance * power)
        } else {
            let scale = capacitance / f2;
            let square = grading / (potential + potential) * (voltage * voltage - knee * knee);
            let charge = capacitance * f1 + scale * (f3 * (voltage - knee) + square);
            (charge, scale * (f3 + grading * voltage / potential))
        }
    }
}

/// How the values of a junction follow from its temperature and the one at which its model was
/// measured, both in kelvin.
#[derive(Clone, Copy, Debug)]
pub struct Warmth {
    pub temperature: f64,
    pub nominal: f64,
    /// The thermal voltage.
    pub vt: f64,
    /// By how much it is warmer.
    pub rise: f64,
    shift: f64,
    nominal_shift: f64,
}

impl Warmth {
    pub fn new(temperature: f64, nominal: f64) -> Warmth {
        Warmth {
            temperature,
            nominal,
            vt: BOLTZMANN / CHARGE * temperature,
            rise: temperature - nominal,
            shift: shift(temperature),
            nominal_shift: shift(nominal),
        }
    }

    /// The factor for a value with a linear and a quadratic coefficient.
    pub fn factor(&self, linear: f64, quadratic: f64) -> f64 {
        1.0 + linear * self.rise + quadratic * self.rise * self.rise
    }

    /// A potential in silicon at this temperature.
    pub fn potential(&self, potential: f64) -> f64 {
        self.junction(potential, 0.0).0
    }

    /// The factor for saturation currents that follows from silicon alone.
    pub fn silicon(&self) -> f64 {
        let part = |temperature: f64| gap(temperature) / (BOLTZMANN / CHARGE * temperature);
        (part(self.nominal) - part(self.temperature)).exp()
    }

    /// The potential and the factor for the capacitance of a junction.
    pub fn junction(&self, potential: f64, grading: f64) -> (f64, f64) {
        let base = (potential - self.nominal_shift) / (self.nominal / REFERENCE);
        let grown = |temperature: f64, potential: f64| {
            1.0 + grading * (4e-4 * (temperature - REFERENCE) - (potential - base) / base)
        };
        let warm = self.temperature / REFERENCE * base + self.shift;
        (warm, grown(self.temperature, warm) / grown(self.nominal, potential))
    }

    /// The logarithm of the factor for saturation currents.
    pub fn saturation(&self, energy_gap: f64, exponent: f64, emission: f64) -> f64 {
        let ratio = self.temperature / self.nominal;
        (ratio - 1.0) * energy_gap / (emission * self.vt) + exponent / emission * ratio.ln()
    }
}

/// The energy gap of silicon in electron volts.
pub fn gap(temperature: f64) -> f64 {
    1.16 - 7.02e-4 * temperature * temperature / (temperature + 1108.0)
}

/// How far the potential of a silicon junction moves with temperature.
fn shift(temperature: f64) -> f64 {
    let vt = BOLTZMANN / CHARGE * temperature;
    let arg = -gap(temperature) / (2.0 * BOLTZMANN * temperature)
        + 1.1150877 / (BOLTZMANN * 2.0 * REFERENCE);
    -2.0 * vt * (1.5 * (temperature / REFERENCE).ln() + CHARGE * arg)
}

/// Values for the start of a transient analysis, from `ic=`.
pub fn initial(settings: &Settings, place: usize, name: &str) -> Option<f64> {
    settings.get(name).or_else(|| settings.list("ic")?.get(place).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charges_match_their_slope() {
        let layer = Depletion::new(1e-12, 0.7, 0.4, 0.5);
        for at in 0..60 {
            let voltage = -3.0 + 0.1 * at as f64 + 0.013;
            let step = 1e-5;
            let (above, below) = (layer.at(voltage + step).0, layer.at(voltage - step).0);
            let slope = (above - below) / (2.0 * step);
            let (_, given) = layer.at(voltage);
            assert!((slope - given).abs() < 1e-4 * given, "{voltage}: {slope} {given}");
        }
        // Both parts meet at the knee.
        let (low, high) = (layer.at(0.35 - 1e-9), layer.at(0.35 + 1e-9));
        assert!((low.0 - high.0).abs() < 1e-19 && (low.1 - high.1).abs() < 1e-19);
    }

    #[test]
    fn junctions_change_with_temperature() {
        let warmth = Warmth::new(REFERENCE, REFERENCE);
        let (potential, factor) = warmth.junction(0.75, 0.33);
        assert!((potential - 0.75).abs() < 1e-6 && (factor - 1.0).abs() < 1e-9);
        let warmth = Warmth::new(REFERENCE + 50.0, REFERENCE);
        let (potential, factor) = warmth.junction(0.75, 0.33);
        assert!(potential < 0.7 && factor > 1.0);
    }

    #[test]
    fn limits_steps() {
        assert_eq!(limit_junction(0.61, 0.6, 0.025, 0.6), None);
        assert!(limit_junction(5.0, 0.6, 0.025, 0.6).unwrap() < 0.8);
        assert_eq!(limit_junction(-30.0, 0.5, 0.025, 0.6), Some(-1.5));
        assert_eq!(limit_gate(20.0, 0.0, 1.0), 1.5);
        assert_eq!(limit_drain(20.0, 1.0), 4.0);
    }
}
