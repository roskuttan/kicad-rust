//! Makes a board of a schematic, or brings one up to date, with all parts placed and connected.

use crate::doubts::{About, Doubt, count, doubts};
use crate::ground::add_ground_inside;
use crate::ready::{marked, ready};
use crate::smaller::{Heat, Swap, shrink};
use ecad_arrange::{Form, Options, Trial, fit, place_and_route_with, place_art, smallest};
use ecad_autoroute::wishes::Wishes;
use ecad_autoroute::{ground_vias, route_as_wished};
use ecad_board::{Board, EditError};
use ecad_classes::Plan;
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
    /// How many copper layers a new board got and why.
    pub layers: Option<String>,
    /// How wide the tracks of its fast signals are and why, and which of them are equally long. The
    /// board goes by it already; [`ecad_classes::keep`] writes it to the project once it is saved.
    pub signals: Plan,
    /// What was done for the mains or an isolation, such as slots between pins, and what would be good besides.
    pub notes: Vec<String>,
    /// Parts that got a smaller package than the schematic says.
    pub swaps: Vec<Swap>,
}

/// How a board is made, for those who want something else than usual.
#[derive(Clone, Copy)]
pub struct Wish<'a> {
    pub update: &'a ecad_update::Options,
    /// Nobody placed the parts that are on the board yet, so all of them get a new place.
    pub anew: bool,
    /// How many copper layers a new board gets. `None` takes the best, see [`crate::stacks`].
    pub layers: Option<usize>,
    pub how: How<'a>,
    /// Gets to see the board now and then on its way. May be called by several threads at once.
    pub show: &'a (dyn Fn(&Board) + Sync),
}

/// What a new board is like that nobody drew an edge for.
#[derive(Clone, Copy, Default)]
pub struct How<'a> {
    pub form: Form,
    /// As small as everything still fits and gets connected.
    pub small: bool,
    /// Only boards smaller than so many square millimetres are of use, if it is to be small.
    pub below: Option<f64>,
    /// Parts may go to both sides.
    pub both_sides: bool,
    /// The parts get more room and hot ones keep away from each other.
    pub cool: bool,
    /// Resistors and capacitors get the smallest package that does, by the heat they make.
    pub(crate) swaps: Option<&'a Heat>,
}

/// How much larger than its parts a board is that is to stay cool, and how much more warmth matters.
const COOL: (f64, f64) = (2.6, 5.0);
/// Where the search for the smallest board begins.
const SMALL: f64 = 1.5;

impl How<'_> {
    fn options(&self) -> Options {
        let usual = Options::default();
        let room = match (self.small, self.cool) {
            (true, _) => SMALL,
            (_, true) => COOL.0,
            _ => usual.room,
        };
        let warmth = if self.cool { COOL.1 } else { usual.warmth };
        Options { form: self.form, both_sides: self.both_sides, room, warmth, ..usual }
    }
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
    let wish = Wish { update: &ecad_update::Options::default(), anew: false, layers: None, how: How::default(), show: &|_| {} };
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
    // Parts that wait beside the board get their place too.
    let mut there = crate::ready::placed(&board);
    if wish.anew {
        there.clear();
    }
    let mut components = design.components(&Nets::new(design), Audience::Board);
    let swaps = wish.how.swaps.map_or_else(Vec::new, |heat| shrink(&mut components, libraries, heat));
    let variants = design.variants();
    let update = ecad_update::apply(&mut board, &components, &variants, libraries, wish.update)?;

    let (mut layers, mut tight, mut signals, mut notes) = (None, None, Plan::default(), Vec::new());
    let nodes = board.footprints.iter().map(|f| f.node);
    let new: HashSet<NodeId> = nodes.filter(|n| !there.contains(n)).collect();
    let mut printed = new.clone();
    let mut gets_ground = false;
    if !new.is_empty() {
        (wish.show)(&board);
        let only = (!there.is_empty()).then_some(new);
        let ready = ready(board, &Drawn::of(design), there.is_empty(), wish.layers)?;
        if there.is_empty() {
            // With other layers it is a new file.
            printed = ready.board.footprints.iter().map(|f| f.node).collect();
        }
        let with_ground = |b: &mut Board| {
            ready.add_ground(b)?;
            (wish.show)(b);
            Ok(())
        };
        let options = Options { only, ..wish.how.options() };
        let found: Vec<Trial> = if wish.how.small && there.is_empty() {
            let below = wish.how.below;
            smallest(&ready.board, &ready.roles, &options, below, compute, watch, &with_ground)?.into_iter().collect()
        } else {
            place_and_route_with(&ready.board, &ready.roles, &options, compute, watch, &with_ground)?
        };
        if found.is_empty() && wish.how.small {
            let text = "No smaller board got a place for everything and all connections".to_owned();
            let doubts = vec![Doubt { about: About::Outline, text, nodes: Vec::new() }];
            return Ok(Built { board: ready.board, update, doubts, layers: ready.layers, signals: ready.signals, notes: ready.rooms, swaps });
        }
        board = match found.first() {
            Some(best) => best.finished()?,
            None => ready.board.clone(),
        };
        layers = ready.layers.clone();
        signals = ready.signals.clone();
        gets_ground = ready.gets_ground;
        notes = ready.rooms.clone();
        if found.first().is_some_and(|f| !f.proposal.no_room.is_empty()) {
            watch.begin("finding out what would fit");
            let look = || fit(&ready.board, &ready.roles, &options, &|_| !watch.is_stopped());
            tight = compute.pool.install(look).filter(|f| !f.is_good());
        }
        (wish.show)(&board);
    }
    if board.footprints.iter().any(|f| !f.pads.is_empty()) {
        watch.begin("laying what is still open");
        let has_areas = board.zones.iter().any(|z| z.keepout.is_none());
        // Tracks of the mains need room on the other layers, too. That takes copper of areas away that other
        // pads hang on, which get tracks then.
        const ROUNDS: usize = 3;
        for _ in 0..ROUNDS {
            let is_isolated = has_areas && ecad_isolation::free_areas(&mut board)?;
            let rules = Rules::load(&board, &Places::new(&board));
            // Vias between ground areas come at the end, where these are for good.
            let wishes = Wishes { no_ground_vias: true, ..Wishes::of(&board).0 };
            let copper = route_as_wished(&board, &rules, &wishes, compute, watch).copper;
            let is_done = copper.tracks.is_empty() && copper.vias.is_empty();
            copper.add_to(&mut board)?;
            if is_done || !is_isolated {
                break;
            }
        }
        if gets_ground {
            let roles = Roles::of(&board);
            add_ground_inside(&mut board, &roles)?;
        }
        if has_areas {
            ecad_isolation::free_areas(&mut board)?;
        }
        let rules = Rules::load(&board, &Places::new(&board));
        ground_vias(&board, &rules, compute, watch).add_to(&mut board)?;
    }
    watch.begin("filling the copper areas");
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e))?;
    if !board.zones.is_empty() {
        crate::spokes::mend(&mut board)?;
    }
    let homeless = place_art(&mut board, &printed)?;

    watch.begin("checking the board");
    let missing = missing_parts(&update);
    let mut all = Vec::new();
    if !missing.is_empty() {
        let n = count(missing.len(), "part of the schematic is", "parts of the schematic are");
        let text = format!("{n} not on the board: {}", missing.join(", "));
        all.push(Doubt { about: About::Schematic, text, nodes: Vec::new() });
    }
    if let Some(fit) = tight {
        all.push(Doubt { about: About::Outline, text: fit.text(), nodes: Vec::new() });
    }
    if !homeless.is_empty() {
        let of = |n: &NodeId| board.footprints.iter().find(|f| f.node == *n).map(|f| f.reference().to_owned());
        let names: Vec<String> = homeless.iter().filter_map(of).collect();
        let text = format!("There is no free place to print {}, so it lies where the schematic left it", names.join(", "));
        all.push(Doubt { about: About::Outline, text, nodes: homeless });
    }
    all.extend(doubts(&board, false));
    notes.extend(ecad_isolation::hints(&board, &Roles::of(&board)));
    Ok(Built { board, update, doubts: all, layers, signals, notes, swaps })
}

/// Parts for which there was no footprint.
pub(crate) fn missing_parts(update: &Report) -> Vec<&str> {
    use ecad_update::NoteKind::{FootprintNotFound, NoFootprint};
    let notes = update.notes.iter();
    let missing = notes.filter(|n| matches!(n.kind, NoFootprint | FootprintNotFound { .. }));
    missing.map(|n| n.reference.as_str()).collect()
}
