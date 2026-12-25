//! Schematics: the pages, the hierarchy they form, and the nets they describe.
//!
//! [`Page`] is one `.kicad_sch` file. [`Design`] is a project's pages put together, where a page
//! used by several sheet symbols appears several times. [`Nets`] tells what connects to what,
//! under the names KiCad would give.

mod bus;
mod connection;
mod design;
mod formula;
mod island;
mod markup;
mod model;
mod netlist;
mod nets;
mod project;
mod read;
mod variables;

pub use design::{Design, LoadError, Part, PlacedPin, Sheet};
pub use island::Item;
pub use markup::{escape_net_name, unescape};
pub use model::*;
pub use netlist::natural_order;
pub use nets::{Net, Nets, Node};
pub use project::Project;
pub use read::ReadError;
