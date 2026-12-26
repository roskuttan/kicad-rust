//! The way from a schematic to the files for the factory: [`build`] makes the board, [`doubts`]
//! says what is not finished yet, and [`files`] gives what a factory needs.

mod build;
mod create;
mod doubts;
mod facts;
mod files;
mod fine;
mod ground;
mod layers;
mod layouts;
mod making;
mod ready;
mod smaller;
mod spokes;

pub use build::{Built, How, Wish, build, build_with};
pub use create::create;
pub use doubts::{About, Doubt, doubts};
pub use facts::{Facts, Warmth};
pub use files::{Output, files};
pub use ground::add_ground;
pub use layers::stacks;
pub use layouts::{Aim, Allowed, Ask, Layout, aims, layouts};
pub use fine::{keep_sizes, sizes_beside};
pub use ready::{Ready, is_open, marked, ready};
pub use smaller::Swap;

/// Writes what a board tried on to the project and the rules next to `path`: classes for its fast signals,
/// and gaps for the mains. To be called when the board itself is saved.
pub fn keep(board: &mut ecad_board::Board, path: &std::path::Path) -> std::io::Result<()> {
    ecad_isolation::keep(board, path)?;
    ecad_classes::keep(board, path)
}
