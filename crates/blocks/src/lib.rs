//! Blocks: parts of a schematic that got a page of their own and are one box with pins on the page
//! they came from.
//!
//! [`make`] turns chosen parts into a block, [`put`] uses the page of a block once more, and
//! [`Shelf`] keeps blocks for other projects, in the form that KiCad has for its design blocks.
//! [`ready`] has circuits that nearly every board needs, with calculated values.
//! Each is one step to undo, and is refused if anything would be connected in another way.

mod cut;
mod draw;
mod flow;
mod make;
mod put;
pub mod ready;
mod shelf;

pub use make::{Made, make};
pub use put::{Put, put};
pub use shelf::{Kept, Shelf};

use ecad_edit::EditError;
use std::fmt;
use std::path::PathBuf;

#[derive(Debug)]
pub enum Refusal {
    /// Why it cannot be done, in words for people.
    No(&'static str),
    /// There already is such a file.
    Exists(PathBuf),
    Edit(EditError),
    Read(PathBuf, String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::No(why) => f.write_str(why),
            Refusal::Exists(path) => write!(f, "there already is a file {}", path.display()),
            Refusal::Edit(e) => write!(f, "{e}"),
            Refusal::Read(path, e) => write!(f, "{}: {e}", path.display()),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<EditError> for Refusal {
    fn from(e: EditError) -> Refusal {
        Refusal::Edit(e)
    }
}

/// A file name for a block: what people call it, without what some systems do not allow.
pub fn file_name(name: &str) -> String {
    let clean: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim_matches(['.', ' ']);
    format!("{}.kicad_sch", if clean.is_empty() { "block" } else { clean })
}
