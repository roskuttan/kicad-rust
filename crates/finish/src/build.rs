//! Makes a board of a schematic, or brings one up to date, with all parts placed and connected.

use crate::doubts::{About, Doubt, count, doubts};
use crate::ready::{marked, ready};
use ecad_arrange::{Options, place_and_route_with};
use ecad_autoroute::route;
use ecad_board::{Board, EditError};
use ecad_classes::Plan;
use ecad_compute::{Compute, Watch};
use ecad_library::Libraries;
use ecad_roles::Drawn;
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
    /// How many copper layers a new board got and why.
    pub layers: Option<String>,
    /// How wide the tracks of its fast signals are and why, and which of them are equally long. The
    /// board goes by it already; [`ecad_classes::keep`] writes it to the project once it is saved.
    pub signals: Plan,
}

/// How a board is made, for those who want something else than usual.
#[derive(Clone, Copy)]
pub struct Wish<'a> {
    pub update: &'a ecad_update::Options,
    /// Nobody placed the parts that are on the board yet, so all of them get a new place.
    pub anew: bool,
    /// How many copper layers a new board gets. `None` takes the best, see [`crate::stacks`].
    pub layers: Option<usize>,
    /// Gets to see the board now and then on its way. May be called by several threads at once.
    pub show: &'a (dyn Fn(&Board) + Sync),
}

/// Puts all parts of a schematic on a board and connects them. On a board that has parts already,
/// these and their tracks stay where they are, and only new ones get a place. If `watch` is
/// stopped, connections stay open.
pub fn build(
    design: &Design,
    board: Board,
    libraries: &Libraries,
    compute: &Compute,
    watch: &Watch,
) -> Result<Built, EditError> {
    let wish = Wish { update: &ecad_update::Options::default(), anew: false, layers: None, show: &|_| {} };
    build_with(design, board, libraries, wish, compute, watch)
}

/// The same with a wish.
pub fn build_with(
    design: &Design,
    mut board: Board,
    libraries: &Libraries,
    wish: Wish,
    compute: &Compute,
    watch: &Watch,
) -> Result<Built, EditError> {
    board = marked(board);
    let mut there: HashSet<NodeId> = board.footprints.iter().map(|f| f.node).collect();
    if wish.anew {
        there.clear();
    }
    let components = design.components(&Nets::new(design), Audience::Board);
    let variants = design.variants();
    let update = ecad_update::apply(&mut board, &components, &variants, libraries, wish.update)?;

    let (mut layers, mut signals) = (None, Plan::default());
    let nodes = board.footprints.iter().map(|f| f.node);
    let new: HashSet<NodeId> = nodes.filter(|n| !there.contains(n)).collect();
    if !new.is_empty() {
        (wish.show)(&board);
        let only = (!there.is_empty()).then_some(new);
        let ready = ready(board, &Drawn::of(design), there.is_empty(), wish.layers)?;
        let with_ground = |b: &mut Board| {
            ready.add_ground(b)?;
            (wish.show)(b);
            Ok(())
        };
        let options = Options { only, ..Options::default() };
        let found = place_and_route_with(&ready.board, &ready.roles, &options, compute, watch, &with_ground)?;
        board = match found.first() {
            Some(best) => best.finished()?,
            None => ready.board.clone(),
        };
        layers = ready.layers.clone();
        signals = ready.signals.clone();
        (wish.show)(&board);
    }
    if board.footprints.iter().any(|f| !f.pads.is_empty()) {
        watch.begin("laying what is still open");
        let rules = Rules::load(&board, &Places::new(&board));
        route(&board, &rules, compute, watch).copper.add_to(&mut board)?;
    }
    watch.begin("filling the copper areas");
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e))?;
    if !board.zones.is_empty() {
        crate::spokes::mend(&mut board)?;
    }

    watch.begin("checking the board");
    let missing = missing_parts(&update);
    let mut all = Vec::new();
    if !missing.is_empty() {
        let n = count(missing.len(), "part of the schematic is", "parts of the schematic are");
        let text = format!("{n} not on the board: {}", missing.join(", "));
        all.push(Doubt { about: About::Schematic, text, nodes: Vec::new() });
    }
    all.extend(doubts(&board, false));
    Ok(Built { board, update, doubts: all, layers, signals })
}

/// Parts for which there was no footprint.
pub(crate) fn missing_parts(update: &Report) -> Vec<&str> {
    use ecad_update::NoteKind::{FootprintNotFound, NoFootprint};
    let notes = update.notes.iter();
    let missing = notes.filter(|n| matches!(n.kind, NoFootprint | FootprintNotFound { .. }));
    missing.map(|n| n.reference.as_str()).collect()
}
