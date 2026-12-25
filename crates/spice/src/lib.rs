//! SPICE netlists and model libraries, read as ngspice reads them.
//!
//! [`Netlist`] holds a netlist as written, [`Netlist::circuit`] expands it into a [`Circuit`]: a
//! plain list of elements with all subcircuits, parameters and expressions worked out.

mod analysis;
mod circuit;
mod dialect;
mod expr;
mod flatten;
mod formula;
mod netlist;
mod number;
mod reader;
mod scan;
mod scope;

pub use analysis::{Analysis, Spacing, Sweep};
pub use circuit::{
    Circuit, Element, Kind, Model, Port, Setting, Settings, Shape, Source, Start, Wave,
};
pub use dialect::Dialect;
pub use expr::{Binary, Expr};
pub use formula::{Ends, Formula, Input, Moment, Table, Work};
pub use netlist::Netlist;
pub use reader::{Files, Place, decode, statements};

/// What is wrong with a netlist, and where.
#[derive(Clone, PartialEq, Debug)]
pub struct Error {
    pub place: Place,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.place.file, self.place.line, self.message)
    }
}

impl std::error::Error for Error {}
