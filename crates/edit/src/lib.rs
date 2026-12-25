//! What the editors of boards and schematics share: undo, errors, ids, and values in the tree.

mod history;
mod ids;
pub mod values;

pub use history::{History, Step};
pub use ids::{id, is_group, new_id, renew_ids, with_members};

use ecad_sexpr::NodeId;
use std::fmt;

#[derive(Debug)]
pub enum EditError {
    /// The node is not an item, or part of one that can change by itself.
    NotAnItem(NodeId),
    /// Only the whole item that this belongs to can do this.
    PartOfAnother(NodeId),
    /// This cannot be done to this kind of item.
    Unsupported(NodeId, &'static str),
    /// Whoever makes the change called it off.
    Stopped,
    Syntax(ecad_sexpr::Error),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NotAnItem(_) => f.write_str("this is not an item that can be changed"),
            EditError::PartOfAnother(_) => {
                f.write_str("only the whole item that this belongs to can do this")
            }
            EditError::Unsupported(_, why) => f.write_str(why),
            EditError::Stopped => f.write_str("the change was called off"),
            EditError::Syntax(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for EditError {}

impl From<ecad_sexpr::Error> for EditError {
    fn from(e: ecad_sexpr::Error) -> Self {
        EditError::Syntax(e)
    }
}
