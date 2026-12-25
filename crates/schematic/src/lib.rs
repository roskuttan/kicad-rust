//! Schematics: the pages, the hierarchy they form, and the nets they describe.
//!
//! [`Page`] is one `.kicad_sch` file. [`Design`] is a project's pages put together, where a page
//! used by several sheet symbols appears several times. [`Nets`] tells what connects to what,
//! under the names KiCad would give.

mod bus;
mod connection;
mod design;
mod drag;
mod edit;
mod island;
mod model;
mod motion;
mod netlist;
mod nets;
mod read;
mod variables;

pub use design::{Design, LoadError, Part, PlacedPin, Sheet};
pub use ecad_edit::EditError;
pub use edit::Edit;
pub use island::Item;
pub use ecad_sexpr::markup::{escape_net_name, unescape};
pub use model::*;
pub use netlist::natural_order;
pub use nets::{Net, Nets, Node};
pub use ecad_project::{BusAlias, Project};
pub use read::ReadError;
