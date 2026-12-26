//! The way of a signal over a board, from chip to chip: what its tracks, holes, pads and small parts
//! do to it.

mod channel;
mod eye;
mod traffic;

pub use channel::{Channel, End, SURFACE};
pub use eye::{Eyes, Sight};
pub use traffic::{Limit, Traffic};
