//! Turns a schematic into a circuit that can be simulated.
//!
//! The fields `Sim.*` of its symbols say which model each part has. [`Circuit::new`] reads them
//! as KiCad does, [`Circuit::to_spice`] writes the netlist, and [`Study`] runs analyses.

mod circuit;
mod fields;
mod infer;
mod kind;
mod legacy;
mod library;
mod measure;
mod model;
mod nodes;
mod parameter;
mod run;
mod several;
mod signal;
mod sources;
mod unit;
mod value;
mod workbook;
mod write;

pub use circuit::{Circuit, Item, Problem};
pub use kind::{DEVICES, Family, Kind, kinds};
pub use library::Library;
pub use measure::Measure;
pub use model::{Model, Pin};
pub use parameter::{Group, Parameter, Table};
pub use run::{Curve, Record, Study};
pub use sources::Sources;
pub use unit::Unit;
pub use value::{Notation, convert, number, short, to_spice};
pub use workbook::{Tab, Workbook};
