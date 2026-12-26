//! The way of a signal over a board, from chip to chip: what its tracks, holes, pads and small parts
//! do to it.

mod channel;
mod eye;
mod traffic;
mod why;

pub use channel::{Channel, End, SURFACE, Without};
pub use eye::{Eyes, Sight};
pub use traffic::{Limit, Traffic};
pub use why::Change;
