//! The elements a circuit is made of.
//!
//! Each one adds its part to the equations: conductances to the matrix, currents to the right
//! side. The equations of the semiconductors are those of ngspice.

mod bipolar;
mod channel;
mod diode;
mod formula;
mod gain;
mod jfet;
mod junction;
mod line;
mod mosfet;
mod passive;
mod source;
mod switch;
mod vdmos;

use crate::matrix::{Complex, Entries, Entry};
use crate::state::{Options, Sim, SmallSignal, State};
use ecad_spice::{Circuit, Element, Error, Kind, Settings};

pub(crate) trait Device: Send {
    /// Adds to the equations at the voltages of the last iteration.
    fn load(&mut self, sim: &mut Sim);

    /// Adds to the equations for small signals. The solution at rest is in `sim`.
    fn load_small(&self, sim: &Sim, small: &mut SmallSignal);

    /// Called when a point in time is final.
    fn accept(&mut self, _sim: &mut Sim) {}

    /// Lowers the next step in time if this device needs it shorter.
    fn limit_step(&self, _sim: &Sim, _step: &mut f64) {}

    /// Sets the value that is swept: that of a source, or a resistance.
    fn set_value(&mut self, _value: f64) {}

    /// Changes a capacitance or an inductance while it runs. Its voltage or current stays, so what it
    /// holds becomes so many times as much. Gives where that is kept.
    fn resize(&mut self, _value: f64) -> Option<(State, f64)> {
        None
    }

    /// The current into one of the terminals.
    fn current(&self, sim: &Sim, terminal: usize) -> f64;

    /// The same for small signals. The unknowns are in `x`.
    fn small_current(
        &self,
        sim: &Sim,
        small: &SmallSignal,
        x: &[Complex],
        terminal: usize,
    ) -> Complex;
}

/// What an unknown stands for.
#[derive(Clone, PartialEq, Debug)]
pub enum Unknown {
    /// The voltage at a node.
    Voltage(String),
    /// The current through an element.
    Current(String),
}

/// Collects what the devices of a circuit need.
pub(crate) struct Setup<'a> {
    pub circuit: &'a Circuit,
    pub options: &'a Options,
    /// In kelvin.
    pub temperature: f64,
    pub entries: Entries,
    /// From place 1 on. The nodes come first.
    pub unknowns: Vec<Unknown>,
    /// The current of each element that has one among the unknowns, else 0.
    pub currents: Vec<usize>,
    pub states: usize,
    /// Charges whose errors limit the step in time.
    pub charges: Vec<State>,
    /// For each device, where its charges begin among them.
    pub charges_from: Vec<usize>,
    pub warnings: Vec<Error>,
}

/// The four entries of a conductance between two nodes.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pair {
    pub a: usize,
    pub b: usize,
    aa: Entry,
    ab: Entry,
    ba: Entry,
    bb: Entry,
}

impl Pair {
    /// Adds a conductance between the nodes.
    pub fn conduct(&self, sim: &mut Sim, conductance: f64) {
        let matrix = &mut sim.matrix;
        matrix[self.aa] += conductance;
        matrix[self.bb] += conductance;
        matrix[self.ab] -= conductance;
        matrix[self.ba] -= conductance;
    }

    /// Adds a current that flows from `a` to `b` through the device.
    pub fn draw(&self, sim: &mut Sim, current: f64) {
        sim.right[self.a] -= current;
        sim.right[self.b] += current;
    }

    pub fn small(&self, small: &mut SmallSignal, conductance: f64, capacitance: f64) {
        small.add(self.aa, conductance, capacitance);
        small.add(self.bb, conductance, capacitance);
        small.add(self.ab, -conductance, -capacitance);
        small.add(self.ba, -conductance, -capacitance);
    }

    pub fn voltage(&self, sim: &Sim) -> f64 {
        sim.voltage(self.a, self.b)
    }

    pub fn small_voltage(&self, x: &[Complex]) -> Complex {
        x[self.a] - x[self.b]
    }
}

/// The current into the first or the second terminal of an element with two of them. More are for
/// control only.
pub(crate) fn into<T: Default + std::ops::Neg<Output = T>>(terminal: usize, current: T) -> T {
    match terminal {
        0 => current,
        1 => -current,
        _ => T::default(),
    }
}

/// Entries of a branch whose current is an unknown.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Branch {
    /// The place of the current among the unknowns.
    pub current: usize,
    ac: Entry,
    bc: Entry,
    ca: Entry,
    cb: Entry,
}

impl Branch {
    pub fn load(&self, sim: &mut Sim) {
        sim.matrix[self.ac] += 1.0;
        sim.matrix[self.bc] -= 1.0;
        sim.matrix[self.ca] += 1.0;
        sim.matrix[self.cb] -= 1.0;
    }

    pub fn small(&self, small: &mut SmallSignal) {
        small.add(self.ac, 1.0, 0.0);
        small.add(self.bc, -1.0, 0.0);
        small.add(self.ca, 1.0, 0.0);
        small.add(self.cb, -1.0, 0.0);
    }
}

impl<'a> Setup<'a> {
    pub fn new(circuit: &'a Circuit, options: &'a Options, temperature: f64) -> Setup<'a> {
        let mut setup = Setup {
            circuit,
            options,
            temperature,
            entries: Entries::default(),
            unknowns: circuit.nodes.iter().map(|name| Unknown::Voltage(name.clone())).collect(),
            currents: Vec::new(),
            states: 0,
            charges: Vec::new(),
            charges_from: Vec::new(),
            warnings: Vec::new(),
        };
        for element in &circuit.elements {
            setup.currents.push(if element.kind.has_current() {
                setup.unknowns.push(Unknown::Current(element.name.clone()));
                setup.unknowns.len() - 1
            } else {
                0
            });
        }
        setup
    }

    /// Makes all devices of the circuit.
    pub fn devices(&mut self) -> Result<Vec<Box<dyn Device>>, Error> {
        let circuit = self.circuit;
        let mut devices: Vec<Box<dyn Device>> = Vec::new();
        for (at, element) in circuit.elements.iter().enumerate() {
            self.charges_from.push(self.charges.len());
            let device = self.device(at, element).map_err(|message| Error {
                place: element.place.clone(),
                message: format!("{}: {message}", element.name),
            })?;
            devices.push(device);
        }
        Ok(devices)
    }

    fn device(&mut self, at: usize, element: &Element) -> Result<Box<dyn Device>, String> {
        Ok(match &element.kind {
            Kind::Resistor => Box::new(passive::Resistor::new(self, element)),
            Kind::Capacitor => Box::new(passive::Capacitor::new(self, element)),
            Kind::Inductor => Box::new(passive::Inductor::new(self, at, element)),
            Kind::Coupling { .. } => Box::new(passive::Coupling),
            Kind::VoltageSource(source) => {
                Box::new(source::VoltageSource::new(self, at, element, source))
            }
            Kind::CurrentSource(source) => {
                Box::new(source::CurrentSource::new(self, at, element, source))
            }
            Kind::VoltageFormula(formula) => {
                Box::new(formula::VoltageFormula::new(self, at, element, formula))
            }
            Kind::CurrentFormula(formula) => {
                Box::new(formula::CurrentFormula::new(self, element, formula))
            }
            Kind::VoltageByVoltage { .. }
            | Kind::CurrentByVoltage { .. }
            | Kind::VoltageByCurrent { .. }
            | Kind::CurrentByCurrent { .. } => Box::new(gain::Gain::new(self, at, element)),
            Kind::Diode => Box::new(diode::Diode::new(self, element)),
            Kind::Bipolar => Box::new(bipolar::Bipolar::new(self, element)?),
            Kind::JunctionFet => Box::new(jfet::JunctionFet::new(self, element)?),
            Kind::Line => Box::new(line::Line::new(self, element)?),
            Kind::Mosfet => self.mosfet(element)?,
            Kind::Switch { on } => Box::new(switch::Switch::new(self, element, None, *on)),
            Kind::CurrentSwitch { through, on } => {
                Box::new(switch::Switch::new(self, element, Some(*through), *on))
            }
            _ => return Err("this kind of element is not supported yet".to_string()),
        })
    }

    fn mosfet(&mut self, element: &Element) -> Result<Box<dyn Device>, String> {
        let kind = element.model.map_or("", |model| self.circuit.models[model].kind.as_str());
        if kind.starts_with("vdmos") {
            return Ok(Box::new(vdmos::Vdmos::new(self, element)));
        }
        let level = self.model(element).or("level", 1.0) as i64;
        Ok(Box::new(mosfet::Mosfet::new(self, element, level)?))
    }

    pub fn pair(&mut self, a: usize, b: usize) -> Pair {
        let mut at = |row, column| self.entries.at(row, column);
        Pair { a, b, aa: at(a, a), ab: at(a, b), ba: at(b, a), bb: at(b, b) }
    }

    pub fn branch(&mut self, element: usize) -> Branch {
        let nodes = &self.circuit.elements[element].nodes;
        let (a, b, current) = (nodes[0], nodes[1], self.currents[element]);
        let mut at = |row, column| self.entries.at(row, column);
        Branch {
            current,
            ac: at(a, current),
            bc: at(b, current),
            ca: at(current, a),
            cb: at(current, b),
        }
    }

    /// A node inside a device.
    pub fn inner_node(&mut self, element: &Element, name: &str) -> usize {
        self.unknowns.push(Unknown::Voltage(format!("{}#{name}", element.name)));
        self.unknowns.len() - 1
    }

    /// A current inside a device.
    pub fn inner_current(&mut self, element: &Element, name: &str) -> usize {
        self.unknowns.push(Unknown::Current(format!("{}#{name}", element.name)));
        self.unknowns.len() - 1
    }

    /// Room for values that a device remembers.
    pub fn states(&mut self, count: usize) -> State {
        self.states += count;
        self.states - count
    }

    /// Room for a charge and the current into it. Its error limits the step in time.
    pub fn charge(&mut self) -> State {
        let state = self.states(2);
        self.charges.push(state);
        state
    }

    /// The temperature of an element in kelvin.
    pub fn temperature_of(&self, settings: &Settings) -> f64 {
        match settings.get("temp") {
            Some(celsius) => celsius + crate::state::ZERO_CELSIUS,
            None => self.temperature + settings.or("dtemp", 0.0),
        }
    }

    pub fn model(&self, element: &Element) -> &'a Settings {
        static NONE: std::sync::LazyLock<Settings> = std::sync::LazyLock::new(Settings::default);
        element.model.map_or(&NONE, |model| &self.circuit.models[model].settings)
    }

    /// The temperature at which a model was measured, in kelvin.
    pub fn nominal_temperature(&self, model: &Settings) -> f64 {
        match model.get("tnom").or(model.get("tref")) {
            Some(celsius) => celsius + crate::state::ZERO_CELSIUS,
            None => self.options.nominal_temperature,
        }
    }
}
