//! Keeps schematics neat.
//!
//! [`faults`] finds what makes a page hard to read. [`tidy`] makes it easier to read: it moves
//! things a little, draws wires anew and finds places for texts. What is connected never changes:
//! the nets, their names and their classes are compared before and after, and a page on which
//! anything differs is left as it was.

mod faults;
mod grid;
mod model;
pub mod picture;
mod state;
mod text;
mod tidy;
mod touch;

pub use faults::{Fault, FaultKind, Faults, faults};
pub use tidy::{Tidied, tidy};
