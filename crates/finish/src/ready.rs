//! What a board needs before its parts get their places.

use crate::ground::add_ground;
use crate::layers::{told, with_planes};
use ecad_board::{Board, EditError, Layer};
use ecad_classes::{Plan, Scope, plan};
use ecad_roles::{Drawn, Roles};
use ecad_stackup::{offer, with_layers};

/// A board that is ready for placing: with all its layers, and with ground if it has an outline.
pub struct Ready {
    pub board: Board,
    pub roles: Roles,
    /// How many copper layers it got and why, if that was open.
    pub layers: Option<String>,
    /// What its fast signals get. The board goes by it, but no file is written yet.
    pub signals: Plan,
    /// Nobody drew tracks on it.
    is_bare: bool,
}

/// Prepares a board. If `is_new`, all parts get a new place, so that the layers are open too as long
/// as there is no outline. `wish` is the number of copper layers that a person wants, whatever we
/// think of it.
pub fn ready(
    mut board: Board,
    drawn: &Drawn,
    is_new: bool,
    wish: Option<usize>,
) -> Result<Ready, EditError> {
    let mut roles = Roles::with_hints(&board, drawn);
    let mut layers = None;
    let is_simple = board.layers.iter().filter(|l| l.layer.is_copper()).count() == 2;
    if is_new && is_simple && (wish.is_some() || !has_outline(&board)) {
        let offer = offer(&board, &roles);
        let taken = wish.map_or_else(|| offer.best().clone(), |n| offer.with(n));
        layers = Some(told(&offer, &taken));
        // A board of two layers may have come with what the person wants it to be made of.
        if taken.layers() > 2 || !has_stack(&board) {
            board = with_layers(&board, &taken);
            roles = Roles::with_hints(&board, drawn);
        }
    }
    let is_bare = board.tracks.is_empty() && board.vias.is_empty();
    let signals = if is_bare && std::env::var_os("ECAD_PLAIN").is_none() { plan(&board, Scope::Open) } else { Plan::default() };
    if !signals.is_empty() {
        signals.try_on(&mut board);
    }
    let mut ready = Ready { board, roles, layers, signals, is_bare };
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

fn has_stack(board: &Board) -> bool {
    let doc = &board.doc;
    doc.find(doc.root(), "setup").is_some_and(|s| doc.find(s, "stackup").is_some())
}
