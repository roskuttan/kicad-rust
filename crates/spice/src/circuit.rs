//! A netlist with its subcircuits expanded and all values known.

use crate::{Error, Formula, Place};
use std::collections::HashMap;

/// All elements of a netlist, those inside subcircuits included.
#[derive(Clone, Debug, Default)]
pub struct Circuit {
    pub title: String,
    /// Names of the nodes. Ground comes first and is called `0`.
    pub nodes: Vec<String>,
    pub elements: Vec<Element>,
    pub models: Vec<Model>,
    pub starts: Vec<Start>,
    /// Simulator settings from `.options`.
    pub options: Settings,
    /// Things that were left out or guessed.
    pub warnings: Vec<Error>,
    /// Where the subcircuits are connected that the netlist itself uses. Those inside of other
    /// subcircuits are not listed.
    pub ports: Vec<Port>,
}

/// A connection of a subcircuit.
#[derive(Clone, Debug)]
pub struct Port {
    /// Where the subcircuit is used, such as `xu1`.
    pub user: String,
    /// What the subcircuit calls it.
    pub name: String,
    /// By its place in [`Circuit::nodes`].
    pub node: usize,
    /// What it leads to inside: elements by their place in [`Circuit::elements`], with the
    /// terminal.
    pub terminals: Vec<(usize, usize)>,
}

/// One element, such as a resistor.
#[derive(Clone, Debug)]
pub struct Element {
    /// The name, with the names of the subcircuits it is in, such as `xu1.r3`.
    pub name: String,
    pub kind: Kind,
    /// The nodes it is connected to, by their place in [`Circuit::nodes`].
    pub nodes: Vec<usize>,
    /// Its model, by its place in [`Circuit::models`].
    pub model: Option<usize>,
    pub settings: Settings,
    pub place: Place,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Resistor,
    Capacitor,
    Inductor,
    /// Two coupled inductors, by their place among the elements.
    Coupling {
        inductors: [usize; 2],
        factor: f64,
    },
    VoltageSource(Source),
    CurrentSource(Source),
    /// A voltage that follows from other quantities (B).
    VoltageFormula(Formula),
    /// A current that follows from other quantities (B).
    CurrentFormula(Formula),
    /// Gains between two pairs of nodes (E and G).
    VoltageByVoltage {
        gain: f64,
    },
    CurrentByVoltage {
        gain: f64,
    },
    /// Gains from the current through an element (H and F).
    VoltageByCurrent {
        through: usize,
        gain: f64,
    },
    CurrentByCurrent {
        through: usize,
        gain: f64,
    },
    Diode,
    Bipolar,
    Mosfet,
    /// A field effect transistor with a junction (J) or a Schottky contact (Z) as its gate.
    JunctionFet,
    /// A switch, and whether it is on at the start.
    Switch {
        on: bool,
    },
    /// A switch worked by the current through an element.
    CurrentSwitch {
        through: usize,
        on: bool,
    },
    /// A line without loss (T).
    Line,
    /// A line with loss (O).
    LossyLine,
}

/// An independent source.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Source {
    pub dc: Option<f64>,
    /// Magnitude and phase in degrees for AC analysis.
    pub ac: Option<(f64, f64)>,
    pub wave: Option<Wave>,
}

/// How a source changes over time.
#[derive(Clone, PartialEq, Debug)]
pub struct Wave {
    pub shape: Shape,
    /// The values as given. Missing ones have defaults that depend on the analysis.
    pub args: Vec<f64>,
    /// Named values: `r` and `td` of `pwl`.
    pub repeat: Option<f64>,
    pub delay: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Pulse,
    Sine,
    Exponential,
    /// Frequency modulation by a single tone.
    Sffm,
    Am,
    /// Straight lines between points.
    Points,
    Noise,
    Random,
}

/// Values shared by elements of a kind.
#[derive(Clone, Debug)]
pub struct Model {
    pub name: String,
    /// The type, such as `npn` or `d`.
    pub kind: String,
    pub settings: Settings,
    pub place: Place,
}

/// A voltage from `.ic` or `.nodeset`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Start {
    pub node: usize,
    pub voltage: f64,
    /// Whether the node keeps it while the first solution is found (`.ic`).
    pub holds: bool,
}

/// Named values of an element or a model.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Settings(pub HashMap<String, Setting>);

#[derive(Clone, PartialEq, Debug)]
pub enum Setting {
    Number(f64),
    List(Vec<f64>),
    /// A word or a quoted text.
    Text(String),
    /// A word that stands alone, such as `off`.
    Flag,
}

impl Settings {
    /// A number, if it is given.
    pub fn get(&self, name: &str) -> Option<f64> {
        self.list(name).and_then(|list| list.first().copied())
    }

    /// The number that is given under one of several names.
    pub fn any(&self, names: &[&str]) -> Option<f64> {
        names.iter().find_map(|name| self.get(name))
    }

    pub fn or(&self, name: &str, default: f64) -> f64 {
        self.get(name).unwrap_or(default)
    }

    pub fn list(&self, name: &str) -> Option<&[f64]> {
        match self.0.get(name)? {
            Setting::Number(value) => Some(std::slice::from_ref(value)),
            Setting::List(list) => Some(list),
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.0.get(name)? {
            Setting::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Whether a word stands there alone or the value is given and not zero.
    pub fn flag(&self, name: &str) -> bool {
        match self.0.get(name) {
            Some(Setting::Flag) => true,
            Some(Setting::Text(text)) => matches!(text.as_str(), "true" | "yes" | "on"),
            Some(_) => self.get(name) != Some(0.0),
            None => false,
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn set(&mut self, name: &str, value: f64) {
        self.0.insert(name.to_string(), Setting::Number(value));
    }
}
