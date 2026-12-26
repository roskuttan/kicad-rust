//! Schematics and symbol libraries of OrCAD Capture.

mod bytes;
pub mod convert;
pub mod design;
pub mod look;
mod nets;
mod picture;
pub mod records;
pub mod sheet;
pub mod shelf;
pub mod symbol;
mod variants;

pub use convert::{PROGRAM, import, import_library, visit};
pub use design::{Design, Scope};

#[cfg(test)]
mod tests;
