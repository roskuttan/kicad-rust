//! Resistors, capacitors and coupled inductors.

use super::{Branch, Device, Pair, Setup, into};
use crate::matrix::{Complex, Entry};
use crate::state::{Sim, SmallSignal, State};
use ecad_spice::{Element, Kind, Settings};

/// How a value changes with temperature. Values of the element go before those of its model.
fn temperature_factor(setup: &Setup, element: &Settings, model: &Settings) -> f64 {
    let dt = setup.temperature_of(element) - setup.nominal_temperature(model);
    let get = |name| element.get(name).or(model.get(name));
    match get("tce") {
        Some(tce) => 1.01f64.powf(tce * dt),
        None => (get("tc2").unwrap_or(0.0) * dt + get("tc1").unwrap_or(0.0)) * dt + 1.0,
    }
}

pub struct Resistor {
    pair: Pair,
    /// The conductance for a resistance of one.
    scale: f64,
    conductance: f64,
    small: f64,
}

impl Resistor {
    pub fn new(setup: &mut Setup, element: &Element) -> Resistor {
        let (settings, model) = (&element.settings, setup.model(element));
        let resistance = settings.get("r").unwrap_or_else(|| {
            let width = settings.or("w", model.or("defw", 10e-6));
            let length = settings.or("l", model.or("l", 10e-6));
            let sheet = model.or("rsh", 0.0);
            if length * width * sheet > 0.0 {
                (length - 2.0 * model.or("short", 0.0)) / (width - 2.0 * model.or("narrow", 0.0))
                    * sheet
            } else {
                model.or("r", model.or("res", 1e-3))
            }
        });
        // ngspice takes this for a resistance of zero.
        let resistance = if resistance == 0.0 { 1e-3 } else { resistance };
        let factor = temperature_factor(setup, settings, model) * settings.or("scale", 1.0);
        let count = settings.or("m", 1.0);
        let small = settings.or("ac", resistance);
        Resistor {
            pair: setup.pair(element.nodes[0], element.nodes[1]),
            scale: count / factor,
            conductance: count / (resistance * factor),
            small: count / (small * factor),
        }
    }
}

impl Device for Resistor {
    fn load(&mut self, sim: &mut Sim) {
        self.pair.conduct(sim, self.conductance);
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        self.pair.small(small, self.small, 0.0);
    }

    fn set_value(&mut self, value: f64) {
        self.conductance = self.scale / value;
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = self.pair.voltage(sim) * self.conductance;
        into(terminal, current)
    }

    fn small_current(&self, _: &Sim, _: &SmallSignal, x: &[Complex], terminal: usize) -> Complex {
        into(terminal, Complex::from(self.small) * self.pair.small_voltage(x))
    }
}

pub struct Capacitor {
    pair: Pair,
    capacitance: f64,
    /// The voltage it starts with, if it does not follow from its nodes.
    initial: Option<f64>,
    charge: State,
}

impl Capacitor {
    pub fn new(setup: &mut Setup, element: &Element) -> Capacitor {
        let (settings, model) = (&element.settings, setup.model(element));
        let capacitance = settings.get("c").unwrap_or_else(|| {
            model.get("cap").unwrap_or_else(|| {
                let width = settings.or("w", model.or("defw", 10e-6)) - model.or("narrow", 0.0);
                let length = settings.or("l", model.or("defl", 0.0)) - model.or("short", 0.0);
                let area = model.get("cj").unwrap_or_else(|| match model.get("thick") {
                    Some(thick) if thick > 0.0 => model.or("di", 3.9) * 8.854214871e-12 / thick,
                    _ => 0.0,
                });
                area * width * length + model.or("cjsw", 0.0) * 2.0 * (length + width)
            })
        });
        let factor = temperature_factor(setup, settings, model)
            * settings.or("scale", 1.0)
            * settings.or("m", 1.0);
        Capacitor {
            pair: setup.pair(element.nodes[0], element.nodes[1]),
            capacitance: capacitance * factor,
            initial: settings.get("ic"),
            charge: setup.charge(),
        }
    }
}

impl Device for Capacitor {
    fn load(&mut self, sim: &mut Sim) {
        if sim.is_dc() {
            return;
        }
        let initial = self.initial.filter(|_| sim.takes_initial());
        let voltage = initial.unwrap_or_else(|| self.pair.voltage(sim));
        sim.charge(self.charge, self.capacitance * voltage);
        let past = sim.history(self.charge);
        self.pair.conduct(sim, sim.ag[0] * self.capacitance);
        self.pair.draw(sim, past);
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        self.pair.small(small, 0.0, self.capacitance);
    }

    fn resize(&mut self, value: f64) -> Option<(State, f64)> {
        let times = value / std::mem::replace(&mut self.capacitance, value);
        Some((self.charge, times))
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        if sim.is_dc() {
            return 0.0;
        }
        let current = sim.states[0][self.charge + 1];
        into(terminal, current)
    }

    fn small_current(
        &self,
        _: &Sim,
        small: &SmallSignal,
        x: &[Complex],
        terminal: usize,
    ) -> Complex {
        let admittance = Complex::new(0.0, small.omega * self.capacitance);
        into(terminal, admittance * self.pair.small_voltage(x))
    }
}

pub struct Inductor {
    branch: Branch,
    own: Entry,
    inductance: f64,
    initial: f64,
    flux: State,
    /// Other inductors whose current adds to the flux: the entry of the current in the equation
    /// of this one, the current, the mutual inductance, the initial current.
    others: Vec<(Entry, usize, f64, f64)>,
}

impl Inductor {
    pub fn new(setup: &mut Setup, at: usize, element: &Element) -> Inductor {
        let branch = setup.branch(at);
        let mut others = Vec::new();
        for coupling in &setup.circuit.elements {
            let Kind::Coupling { inductors: [a, b], factor } = coupling.kind else { continue };
            let other = match at {
                _ if at == a => b,
                _ if at == b => a,
                _ => continue,
            };
            let mutual = factor * (inductance(setup, at) * inductance(setup, other)).abs().sqrt();
            let current = setup.currents[other];
            let initial = setup.circuit.elements[other].settings.or("ic", 0.0);
            others.push((setup.entries.at(branch.current, current), current, mutual, initial));
        }
        Inductor {
            branch,
            own: setup.entries.at(branch.current, branch.current),
            inductance: inductance(setup, at) / element.settings.or("m", 1.0),
            initial: element.settings.or("ic", 0.0),
            flux: setup.charge(),
            others,
        }
    }
}

fn inductance(setup: &Setup, at: usize) -> f64 {
    let element = &setup.circuit.elements[at];
    let (settings, model) = (&element.settings, setup.model(element));
    let value = settings.get("l").unwrap_or_else(|| match settings.get("nt") {
        Some(turns) => {
            let area = std::f64::consts::PI * 0.25 * model.or("dia", 0.0).powi(2);
            let length = model.or("length", 0.0);
            let specific = if length > 0.0 {
                model.or("mu", 1.0) * 4e-7 * std::f64::consts::PI * model.or("csect", area) / length
            } else {
                0.0
            };
            specific * turns * turns
        }
        None => model.or("ind", 0.0),
    });
    value * temperature_factor(setup, settings, model) * settings.or("scale", 1.0)
}

impl Device for Inductor {
    fn load(&mut self, sim: &mut Sim) {
        self.branch.load(sim);
        if sim.is_dc() {
            return;
        }
        let initial = sim.takes_initial();
        let mut flux =
            self.inductance * if initial { self.initial } else { sim.x[self.branch.current] };
        for &(_, current, mutual, start) in &self.others {
            flux += mutual * if initial { start } else { sim.x[current] };
        }
        sim.charge(self.flux, flux);
        let past = sim.history(self.flux);
        let slope = sim.ag[0];
        sim.matrix[self.own] -= slope * self.inductance;
        for &(entry, _, mutual, _) in &self.others {
            sim.matrix[entry] -= slope * mutual;
        }
        sim.right[self.branch.current] += past;
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        self.branch.small(small);
        small.add(self.own, 0.0, -self.inductance);
        for &(entry, _, mutual, _) in &self.others {
            small.add(entry, 0.0, -mutual);
        }
    }

    fn resize(&mut self, value: f64) -> Option<(State, f64)> {
        let times = value / std::mem::replace(&mut self.inductance, value);
        Some((self.flux, times))
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = sim.x[self.branch.current];
        into(terminal, current)
    }

    fn small_current(&self, _: &Sim, _: &SmallSignal, x: &[Complex], terminal: usize) -> Complex {
        into(terminal, x[self.branch.current])
    }
}

/// The inductors take care of their couplings.
pub struct Coupling;

impl Device for Coupling {
    fn load(&mut self, _: &mut Sim) {}

    fn load_small(&self, _: &Sim, _: &mut SmallSignal) {}

    fn current(&self, _: &Sim, _: usize) -> f64 {
        0.0
    }

    fn small_current(&self, _: &Sim, _: &SmallSignal, _: &[Complex], _: usize) -> Complex {
        Complex::default()
    }
}
