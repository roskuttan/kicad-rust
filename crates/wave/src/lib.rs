//! Fast signals on real boards: what is lost on the way, what comes back, and what arrives.

pub mod dense;
pub mod line;
pub mod network;
pub mod time;
pub mod touchstone;

pub use ecad_sim::Complex;
pub use line::Line;
pub use time::{Clocking, Eye};
pub use network::{Branch, GROUND, Network, Node, Port};
pub use touchstone::Touchstone;
