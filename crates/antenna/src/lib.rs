//! Antennas made of the copper of a board: where they are, and what a network analyzer would see of them.

mod band;
mod find;
mod model;

pub use band::Band;
pub use find::{Antenna, Feed, Found, find};
pub use model::{Case, Model, Options, Seen};
