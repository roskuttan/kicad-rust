//! Makes a board of a schematic, or brings one up to date, with all parts placed and connected.

use crate::doubts::{About, Doubt, count, doubts};
use crate::ground::add_ground;
use ecad_arrange::{Options, Trial, place_and_route};
use ecad_autoroute::route;
use ecad_board::{Board, EditError};
use ecad_compute::{Compute, Watch};
use ecad_library::Libraries;
use ecad_roles::{Drawn, Roles};
use ecad_rules::Rules;
use ecad_schematic::{Audience, Design, Nets};
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use ecad_update::Report;
use std::collections::HashSet;

/// What came of it.
pub struct Built {
    pub board: Board,
    /// What the schematic changed on the board.
    pub update: Report,
    /// What is left to people. Nothing if the board can be made.
    pub doubts: Vec<Doubt>,
}

/// Puts all parts of a schematic on a board and connects them. On a board that has parts already,
/// these and their tracks stay where they are, and only new ones get a place. If `watch` is
/// stopped, connections stay open.
pub fn build(
    design: &Design,
    mut board: Board,
    libraries: &Libraries,
    compute: &Compute,
    watch: &Watch,
) -> Result<Built, EditError> {
    let there: HashSet<NodeId> = board.footprints.iter().map(|f| f.node).collect();
    let components = design.components(&Nets::new(design), Audience::Board);
    let (variants, options) = (design.variants(), ecad_update::Options::default());
    let update = ecad_update::apply(&mut board, &components, &variants, libraries, &options)?;

    let nodes = board.footprints.iter().map(|f| f.node);
    let new: HashSet<NodeId> = nodes.filter(|n| !there.contains(n)).collect();
    if !new.is_empty() {
        let only = (!there.is_empty()).then_some(new);
        let roles = Roles::with_hints(&board, &Drawn::of(design));
        let options = Options { only, ..Options::default() };
        let found = place_and_route(&board, &roles, &options, compute, watch)?;
        if let Some(best) = found.first() {
            board = best.finished()?;
            if there.is_empty() {
                board = with_ground(best, board, &roles, compute, watch)?;
            }
        }
    }
    if board.footprints.iter().any(|f| !f.pads.is_empty()) {
        let rules = Rules::load(&board, &Places::new(&board));
        route(&board, &rules, compute, watch).copper.add_to(&mut board)?;
    }
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e))?;

    let missing = missing_parts(&update);
    let mut all = Vec::new();
    if !missing.is_empty() {
        let n = count(missing.len(), "part of the schematic is", "parts of the schematic are");
        let text = format!("{n} not on the board: {}", missing.join(", "));
        all.push(Doubt { about: About::Schematic, text, nodes: Vec::new() });
    }
    all.extend(doubts(&board, false));
    Ok(Built { board, update, doubts: all })
}

/// The board with ground on both sides. With it most tracks to ground are not needed, so all tracks
/// are searched anew, and taken if no more connections stay open than in `routed`.
fn with_ground(
    layout: &Trial,
    mut routed: Board,
    roles: &Roles,
    compute: &Compute,
    watch: &Watch,
) -> Result<Board, EditError> {
    let mut board = layout.placed().clone();
    if !add_ground(&mut board, roles)? {
        return Ok(routed);
    }
    let rules = Rules::load(&board, &Places::new(&board));
    let found = route(&board, &rules, compute, watch);
    if found.open.len() <= layout.routed.open.len() {
        found.copper.add_to(&mut board)?;
        return Ok(board);
    }
    add_ground(&mut routed, roles)?;
    Ok(routed)
}

/// Parts for which there was no footprint.
fn missing_parts(update: &Report) -> Vec<&str> {
    use ecad_update::NoteKind::{FootprintNotFound, NoFootprint};
    let notes = update.notes.iter();
    let missing = notes.filter(|n| matches!(n.kind, NoFootprint | FootprintNotFound { .. }));
    missing.map(|n| n.reference.as_str()).collect()
}
