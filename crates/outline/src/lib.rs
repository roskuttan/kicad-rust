//! The shape of a board: one of a few with sizes that a person types, or an outline with holes
//! from the drawing of a case. Both are drawn on the layer for the board's edge, as anyone would
//! draw them, so that KiCad and everything here treats them like any other outline. A shape is
//! found again on a board by its edge, whoever drew it.

mod dxf;
mod fit;
mod form;
mod found;
mod inset;
mod path;
mod plan;

pub use form::{Corner, Form, Kind};
pub use found::{Found, find, put, room};
pub use path::{Path, Piece};
pub use plan::{Drawing, Loop, Plan, UNITS};
