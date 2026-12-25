//! The way from a schematic to the files for the factory: [`build`] makes the board, [`doubts`]
//! says what is not finished yet, and [`files`] gives what a factory needs.

mod build;
mod doubts;
mod files;
mod ground;

pub use build::{Built, build};
pub use doubts::{About, Doubt, doubts};
pub use files::{Output, files};
pub use ground::add_ground;
