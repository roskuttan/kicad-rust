//! Reads schematics (`.sch`) and symbol libraries (`.lib`) of KiCad 5 and older, and gives them
//! as the files that KiCad has since version 6. Port of KiCad's `SCH_IO_KICAD_LEGACY`.

mod library;
mod lines;
mod page;
mod project;
mod write;

pub use library::{Library, Symbol};
pub use project::{Failure, schematic};
use std::fmt;

/// What is wrong with a file, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub what: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.what)
    }
}

impl std::error::Error for Error {}
