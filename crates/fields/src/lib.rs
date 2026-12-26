//! Electromagnetic fields in space, followed through time on a grid (FDTD, after Yee).
//!
//! For all that a cut through a line cannot tell: antennas, and what goes out into the air. Each step
//! moves the voltages along the edges of the grid and the currents around them on by less than a
//! picosecond. That is some ten thousand steps for a million cells, so it is all about speed: copper
//! and insulation are in the numbers of each edge, and the loops know nothing of them.

mod flat;
pub mod grid;
mod run;
mod scene;
mod slab;

pub use flat::{Area, Copper, Flat, Layer};
pub use grid::{Axis, Fine};
pub use run::{Answer, Run};
pub use scene::{Feed, Point, Post, Scene, Shape, Sheet, Solid};
