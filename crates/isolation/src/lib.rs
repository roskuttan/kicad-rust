//! Keeps the mains and isolated circuits apart on a board: finds them, tells how far apart they have to be
//! by the tables of IEC 60664-1, and where a board has less.
//!
//! It never says that a board is safe. That takes more than gaps, and someone qualified.
mod check;
mod circuits;
mod rules;
mod standard;

pub use check::{ASK, Lack, lacks};
pub use circuits::{ISOLATION_VOLTS, MAINS_VOLTS, Barrier, Carries, Circuit, Circuits, circuits};
pub use rules::{Gap, Gaps, gaps};
pub use standard::{Kind, Need, SLOT, SOURCE};
