//! Which layers a board needs, what each is for, and what makers build them of.
//!
//! [`offer`] looks at the parts of a board, before they have their places, and gives the layer
//! stacks that it could have: the one to take, why, and what gets worse with fewer layers.
//! [`with_layers`] writes one into the board. All stacks are such that a maker really builds them.

mod builds;
mod fields;
mod needs;
mod offer;
mod order;
mod room;
mod write;

pub use builds::{Build, Ply};
pub use fields::{Field, fields};
pub use needs::{Need, Needs};
pub use offer::{Choice, MOST, Offer, offer, offer_for, usual};
pub use order::{Goal, Purpose, best, cost, planned, purposes};
pub use room::Room;
pub use write::{stackup, with_layers};
