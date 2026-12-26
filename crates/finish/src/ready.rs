//! What a board needs before its parts get their places.

use crate::ground::add_ground;
use crate::layers::{wanted, with_layers, with_planes};
use ecad_board::{Board, EditError, Layer};
use ecad_roles::{Drawn, Roles};

/// A board that is ready for placing: with all its layers, and with ground if it has an outline.
pub struct Ready {
    pub board: Board,
    pub roles: Roles,
    /// How many copper layers it got and why, if it got more than usual.
    pub layers: Option<String>,
    /// Nobody drew tracks on it.
    is_bare: bool,
}

/// Prepares a board. If `is_new`, all parts get a new place, so that the number of layers is open too
/// as long as there is no outline.
pub fn ready(mut board: Board, drawn: &Drawn, is_new: bool) -> Result<Ready, EditError> {
    let mut roles = Roles::with_hints(&board, drawn);
    let mut layers = None;
    let is_simple = board.layers.iter().filter(|l| l.layer.is_copper()).count() == 2;
    if is_new && is_simple && !has_outline(&board) {
        let (count, why) = wanted(&board, &roles);
        if count > 2 {
            board = with_layers(&board, count);
            roles = Roles::with_hints(&board, drawn);
        }
        layers = why.map(|why| format!("{count} copper layers, because {why}"));
    }
    let is_bare = board.tracks.is_empty() && board.vias.is_empty();
    let mut ready = Ready { board, roles, layers, is_bare };
    // If there is an outline already, the parts are placed for the planes that there will be.
    let mut board = ready.board.clone();
    ready.add_ground(&mut board)?;
    ready.board = board;
    Ok(ready)
}

impl Ready {
    /// Adds the ground to this board once its parts have their places, and with them its outline.
    pub fn add_ground(&self, board: &mut Board) -> Result<(), EditError> {
        if self.is_bare {
            add_ground(board, &self.roles)?;
        }
        Ok(())
    }
}

/// The board with its planes marked, if nobody began with the copper yet.
pub fn marked(board: Board) -> Board {
    let is_area = |z: &ecad_board::Zone| z.keepout.is_none();
    let has_copper = !board.tracks.is_empty() || !board.vias.is_empty() || board.zones.iter().any(is_area);
    if has_copper { board } else { with_planes(&board).unwrap_or(board) }
}

fn has_outline(board: &Board) -> bool {
    board.shapes.iter().any(|s| s.layers.contains(Layer::EDGE))
}
