//! Fast signals on real boards: what is lost on the way, what comes back, and what arrives.

pub mod beside;
pub mod dense;
pub mod line;
pub mod network;
pub mod time;
pub mod touchstone;

pub use beside::{Beside, Wave};
pub use ecad_sim::Complex;
pub use line::Line;
pub use network::{Branch, GROUND, Network, Node, Port, Solved};
pub use time::{Clocking, Eye, STEPS, worst};
pub use touchstone::Touchstone;
