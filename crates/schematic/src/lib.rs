//! Schematics: the pages, the hierarchy they form, and the nets they describe.
//!
//! [`Page`] is one `.kicad_sch` file. [`Design`] is a project's pages put together, where a page
//! used by several sheet symbols appears several times. [`Nets`] tells what connects to what,
//! under the names KiCad would give.

mod area;
mod blank;
mod bends;
mod classes;
mod clear;
mod clip;
mod components;
mod connection;
mod convert;
mod design;
mod drag;
mod edit;
mod edit_all;
mod pairing;
mod graphics;
mod island;
mod maze;
mod junction;
mod model;
mod motion;
mod netlist;
mod nets;
mod number;
mod place;
mod read;
mod tidy;
mod variables;
mod variants;
mod wiring;

pub use blank::BLANK;
pub use classes::Classes;
pub use clear::Others;
pub use components::{Audience, Component, ComponentVariant, Simulated, Terminal};
pub use design::{Design, is_old, LoadError, Part, PlacedPin, Sheet};
pub use ecad_edit::EditError;
pub use edit::Edit;
pub use edit_all::EditAll;
pub use pairing::Pairing;
pub use graphics::{
    Drawing, DrawingKind, Figure, Margins, Note, NoteBox, Paint, Pen, Table, TextStyle,
};
pub use island::{Driver, Island, Item, Strength, TOUCHED, stacked_numbers};
pub use ecad_sexpr::markup::{escape_net_name, unescape};
pub use model::*;
pub use netlist::natural_order;
pub use nets::{Net, Nets, Node};
pub use number::{Renamed, Renumber};
pub use ecad_project::{BusAlias, NetClass, NumberOrder, NumberRange, NumberRules, Project};
pub use ecad_project::{Setting, Variant, Vary};
pub use variants::Difference;
pub use read::{ReadError, read_lib_symbol};
pub use wiring::{Bus, Wiring};
