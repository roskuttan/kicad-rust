//! The way from a schematic to the files for the factory: [`build`] makes the board, [`doubts`]
//! says what is not finished yet, and [`files`] gives what a factory needs.

mod build;
mod doubts;
mod files;
mod ground;
mod layers;
mod mend;
mod ready;

pub use build::{Built, Wish, build, build_with};
pub use doubts::{About, Doubt, doubts};
pub use files::{Output, files};
pub use ground::{Purpose, add_ground, planned, purposes};
pub use mend::mend;
pub use ready::{Ready, marked, ready};
