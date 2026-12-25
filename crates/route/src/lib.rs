//! Interactive routing: tracks and vias that find their way around others, or push them aside.
//! It works as KiCad's push-and-shove router does and gives the same results.
#![allow(dead_code)] // Pairs will use the rest.

mod chain;
mod changes;
mod circle;
mod cluster;
mod dir;
mod drag;
mod edit;
mod hash;
mod hull;
mod index;
mod item;
mod line;
mod load;
mod optimize;
mod pick;
mod place;
mod places;
#[cfg(test)]
mod probe;
mod router;
mod rules;
mod seg;
mod settings;
mod shove;
#[cfg(test)]
mod tests;
mod trail;
mod triangle;
mod via;
mod walk;
mod world;

pub use changes::{Added, Changes, Copper};
pub use dir::CornerMode;
pub use pick::{Grid, Pointer, Spot};
pub use places::Place;
pub use router::{Refusal, Router, Wish};
pub use settings::{Mode, Settings, Sizes, Tidying};
pub use world::ItemId;
