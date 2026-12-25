//! The board data model and its reader.
//!
//! ```no_run
//! let text = std::fs::read_to_string("board.kicad_pcb")?;
//! let board = ecad_board::Board::parse(text)?;
//! println!("{} footprints", board.footprints.len());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod annotate;
mod edit;
mod items;
mod layer;
mod model;
mod motion;
mod read;

pub use edit::{Edit, EditError};
pub use layer::{Layer, LayerSet};
pub use model::*;
pub use read::ReadError;
