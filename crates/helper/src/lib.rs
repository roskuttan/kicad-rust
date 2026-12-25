//! Knows which parts belong around a chip.
//!
//! What it knows has two sources: rules about the names of pins that engineers agree on
//! ([`rules`]), and what was counted in finished designs whose owners put them under an open
//! licence ([`table`]). Every suggestion says how many designs have the part and how sure it is.
//! How often it is right is measured by the example `measure`: it takes the parts out of finished
//! designs and counts how many come back.

pub mod advice;
pub mod around;
pub mod join;
mod place;
pub mod room;
pub mod rules;
pub mod suggest;
pub mod table;
pub mod text;
pub mod view;

pub use advice::{Advice, End, Helper, LIKELY, WORTH};
pub use place::{Added, add};
