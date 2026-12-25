//! How currents spread over the copper of a board, and what they lose on the way.

pub mod mesh;
mod net;
pub mod solve;

pub use net::{Flow, Hole, Net, Picture, Sheet};
