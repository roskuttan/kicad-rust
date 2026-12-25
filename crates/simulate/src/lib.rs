//! Turns a schematic into a circuit that can be simulated.
//!
//! The fields `Sim.*` of its symbols say which model each part has. [`Circuit::new`] reads them
//! as KiCad does and [`Circuit::to_spice`] writes the netlist.

mod circuit;
mod fields;
mod infer;
mod kind;
mod legacy;
mod library;
mod model;
mod nodes;
mod parameter;
mod several;
mod sources;
mod value;
mod write;

pub use circuit::{Circuit, Item, Problem};
pub use kind::{DEVICES, Family, Kind, kinds};
pub use library::Library;
pub use model::{Model, Pin};
pub use parameter::{Group, Parameter, Table};
pub use sources::Sources;
pub use value::{Notation, convert, number, short, to_spice};
