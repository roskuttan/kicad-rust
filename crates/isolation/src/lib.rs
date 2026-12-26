//! Keeps the mains and isolated circuits apart on a board: finds them, tells how far apart they have to be
//! by the tables of IEC 60664-1, and where a board has less.
//!
//! It never says that a board is safe. That takes more than gaps, and someone qualified.
mod areas;
mod check;
mod circuits;
mod pins;
mod rules;
mod standard;
mod why;

pub use areas::free_areas;
pub use check::{ASK, Lack, hints, lacks};
pub use circuits::{ISOLATION_VOLTS, MAINS_VOLTS, Barrier, Carries, Circuit, Circuits, circuits};
pub use pins::{Room, make_room};
pub use rules::{Gap, Gaps, gaps, keep};
pub use standard::{Kind, Need, SLOT, SOURCE};
pub use why::Reasons;
