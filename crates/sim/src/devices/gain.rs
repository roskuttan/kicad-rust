//! Sources that follow a voltage or a current in proportion (E, F, G and H).

use super::{Branch, Device, Setup, into};
use crate::matrix::{Complex, Entry};
use crate::state::{Sim, SmallSignal};
use ecad_spice::{Element, Kind};

pub struct Gain {
    /// For sources of voltage.
    branch: Option<Branch>,
    /// Entries, each with its factor.
    entries: Vec<(Entry, f64)>,
    /// The unknowns that are followed, each with its factor.
    inputs: Vec<(usize, f64)>,
}

impl Gain {
    pub fn new(setup: &mut Setup, at: usize, element: &Element) -> Gain {
        let count = element.settings.or("m", 1.0);
        let nodes = &element.nodes;
        let (is_voltage, inputs) = match element.kind {
            Kind::VoltageByVoltage { gain } => (true, vec![(nodes[2], gain), (nodes[3], -gain)]),
            Kind::CurrentByVoltage { gain } => {
                (false, vec![(nodes[2], gain * count), (nodes[3], -gain * count)])
            }
            Kind::VoltageByCurrent { through, gain } => {
                (true, vec![(setup.currents[through], gain)])
            }
            Kind::CurrentByCurrent { through, gain } => {
                (false, vec![(setup.currents[through], gain * count)])
            }
            _ => unreachable!("only sources with a gain come here"),
        };
        let branch = is_voltage.then(|| setup.branch(at));
        let mut entries = Vec::new();
        for &(input, gain) in &inputs {
            match branch {
                Some(branch) => entries.push((setup.entries.at(branch.current, input), -gain)),
                None => {
                    entries.push((setup.entries.at(nodes[0], input), gain));
                    entries.push((setup.entries.at(nodes[1], input), -gain));
                }
            }
        }
        Gain { branch, entries, inputs }
    }
}

impl Device for Gain {
    fn load(&mut self, sim: &mut Sim) {
        if let Some(branch) = self.branch {
            branch.load(sim);
        }
        for &(entry, value) in &self.entries {
            sim.matrix[entry] += value;
        }
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        if let Some(branch) = self.branch {
            branch.small(small);
        }
        for &(entry, value) in &self.entries {
            small.add(entry, value, 0.0);
        }
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = match self.branch {
            Some(branch) => sim.x[branch.current],
            None => self.inputs.iter().map(|&(input, gain)| gain * sim.x[input]).sum(),
        };
        into(terminal, current)
    }

    fn small_current(&self, _: &Sim, _: &SmallSignal, x: &[Complex], terminal: usize) -> Complex {
        let mut current = Complex::default();
        match self.branch {
            Some(branch) => current = x[branch.current],
            None => {
                for &(input, gain) in &self.inputs {
                    current += Complex::from(gain) * x[input];
                }
            }
        }
        into(terminal, current)
    }
}
