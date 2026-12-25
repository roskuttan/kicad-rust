//! Boards and footprints of Allegro and OrCAD's board program, from version 16 on.

pub mod blocks;
mod board;
pub mod file;
pub mod reader;

pub use board::{Converted, convert, footprint};
pub use file::{is_one, is_too_old};
