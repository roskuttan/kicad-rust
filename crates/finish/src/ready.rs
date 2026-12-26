//! What a board needs before its parts get their places.

use crate::ground::add_ground;
use crate::layers::{told, with_planes};
use ecad_board::{Board, EditError, Footprint, Layer};
use ecad_classes::{Plan, Scope, plan};
use ecad_geom::{MM, Pt, Rect};
use ecad_roles::{Drawn, Roles};
use ecad_sexpr::NodeId;
use ecad_shape::closed::board_area;
use ecad_stackup::{offer, with_layers};
use std::collections::HashSet;

/// A board that is ready for placing: with all its layers, and with ground if it has an outline.
pub struct Ready {
    pub board: Board,
    pub roles: Roles,
    /// How many copper layers it got and why, if that was open.
    pub layers: Option<String>,
    /// What its fast signals get. The board goes by it, but no file is written yet.
    pub signals: Plan,
    /// What was done to pins of a part that are too close for the mains or an isolation.
    pub rooms: Vec<String>,
    /// Nobody drew tracks on it.
    is_bare: bool,
    /// Whether that and nobody drew any areas of copper, so all of them are ours.
    pub gets_ground: bool,
}

/// Prepares a board. If `is_new`, all parts get a new place, so that the layers are open too unless
/// somebody drew an outline and said how the board is made. `wish` is the number of copper layers that a person wants, whatever we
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
    if is_new && is_simple && (wish.is_some() || !has_outline(&board) || !has_stack(&board)) {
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
    let signals = if is_bare { plan(&board, Scope::Open) } else { Plan::default() };
    if !signals.is_empty() {
        signals.try_on(&mut board);
    }
    let circuits = ecad_isolation::circuits(&board, &Roles::of(&board));
    let rooms = if is_bare { ecad_isolation::make_room(&mut board, &circuits)? } else { Vec::new() };
    if !rooms.is_empty() {
        roles = Roles::with_hints(&board, drawn);
    }
    let rooms = rooms.into_iter().map(|r| r.text).collect();
    let gaps = ecad_isolation::gaps(&board, &circuits);
    if !gaps.is_empty() {
        gaps.try_on(&mut board);
    }
    let gets_ground = is_bare && board.zones.iter().all(|z| z.keepout.is_some());
    let mut ready = Ready { board, roles, layers, signals, rooms, is_bare, gets_ground };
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
            ecad_isolation::free_areas(board)?;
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

/// Whether nobody has begun with a board: there are no tracks, and either no outline or no part that
/// was put into it.
pub fn is_open(board: &Board) -> bool {
    let is_bare = board.tracks.is_empty() && board.vias.is_empty();
    is_bare && (!has_outline(board) || placed(board).is_empty())
}

/// The parts of a board that somebody put there: they are on it, locked, or have tracks. Without an
/// outline nobody can tell, so then it is all of them.
pub(crate) fn placed(board: &Board) -> HashSet<NodeId> {
    let all = board.footprints.iter();
    let closed = board_area(board, 50_000);
    if !has_outline(board) || !closed.is_good {
        return all.map(|f| f.node).collect();
    }
    let is_bare = board.tracks.is_empty() && board.vias.is_empty();
    if is_bare && ecad_update::wait(board) {
        return all.filter(|f| f.locked).map(|f| f.node).collect();
    }
    let ends = board.tracks.iter().flat_map(|t| [t.start, t.end]).chain(board.vias.iter().map(|v| v.position));
    let ends: Vec<Pt> = ends.collect();
    let is_placed = |f: &&Footprint| {
        let pads = Rect::of(f.pads.iter().map(|p| p.position)).grown(MM / 10);
        f.pads.is_empty() || f.locked || f.pads.iter().any(|p| closed.area.contains(p.position)) || ends.iter().any(|p| pads.contains(*p))
    };
    all.filter(is_placed).map(|f| f.node).collect()
}

fn has_outline(board: &Board) -> bool {
    board.shapes.iter().any(|s| s.layers.contains(Layer::EDGE))
}

fn has_stack(board: &Board) -> bool {
    ecad_board::has_chosen_stack(&board.doc)
}
