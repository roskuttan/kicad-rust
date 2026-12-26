//! What a board sends out by accident: which signal, by which way, and how that stands to the limits.
//!
//! This is an estimate before the first board is built, never a pass. A test in a lab measures the finished
//! device in its case with its own cables.

pub mod body;
mod board;
pub mod limits;
mod source;
mod switcher;

pub use board::{Change, Fault, Level, Loud, Noise, Setup, What, sheet};
pub use source::{Beat, Known, Source};
