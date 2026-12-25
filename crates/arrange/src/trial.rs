//! Routes finished layouts, as only that shows which one is really the best. The estimate that the
//! search goes by cannot tell layouts apart that are a few vias from each other.

use crate::{Options, Proposal, arrange, old_tracks};
use ecad_autoroute::{Outcome, route};
use ecad_board::{Board, EditError};
use ecad_compute::{Compute, Watch};
use ecad_congest::Weights;
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_shape::Places;
use rayon::prelude::*;

/// A layout and the tracks that the router found for it.
#[derive(Clone, Debug)]
pub struct Trial {
    pub proposal: Proposal,
    pub routed: Outcome,
    /// The board with the parts in their places, without the tracks.
    placed: Board,
}

impl Trial {
    /// What is left to people: open connections and parts without room.
    pub fn left(&self) -> usize {
        self.proposal.no_room.len() + self.routed.open.len()
    }

    /// Everything else that tells good layouts from bad ones, in millimetres of track: tracks, vias,
    /// fast signals and parts that should be near each other.
    fn cost(&self) -> f64 {
        let (r, copper) = (&self.proposal.report, &self.routed.copper);
        let tracks = copper.length() + Weights::default().via * copper.vias.len() as f64;
        tracks + r.extra + r.pulls
    }

    /// The board with the parts in their places.
    pub fn placed(&self) -> &Board {
        &self.placed
    }

    /// The board with the parts in their places and the tracks between them. Areas of copper are to
    /// be filled again after this.
    pub fn finished(&self) -> Result<Board, EditError> {
        let mut board = self.placed.clone();
        self.routed.copper.add_to(&mut board)?;
        Ok(board)
    }
}

/// So often new layouts are searched while the best one leaves something open.
const ROUNDS: u64 = 4;
/// With more parts than this, a layout and its tracks take minutes. Chance evens out over so many
/// parts, so that one layout is about as good as the best of several.
const MANY: usize = 400;

/// Places and routes a board: searches layouts as [`arrange`] does, routes them, and searches others
/// as long as none of them gets all connections. Gives the best ones with their tracks. If `watch` is
/// stopped, this gives what is good so far, which is nothing while the first layouts are searched.
pub fn place_and_route(
    board: &Board, roles: &Roles, options: &Options, compute: &Compute, watch: &Watch,
) -> Result<Vec<Trial>, EditError> {
    place_and_route_with(board, roles, options, compute, watch, &|_| Ok(()))
}

/// Something that is done to a board between placing and routing, such as adding areas on ground.
pub type Prepare<'a> = &'a (dyn Fn(&mut Board) -> Result<(), EditError> + Sync);

/// The same, but each board is changed with `prepare` once its parts are placed.
pub fn place_and_route_with(
    board: &Board, roles: &Roles, options: &Options, compute: &Compute, watch: &Watch, prepare: Prepare,
) -> Result<Vec<Trial>, EditError> {
    let mut all: Vec<Trial> = Vec::new();
    let is_large = board.footprints.len() > MANY;
    for round in 0..if is_large { 1 } else { ROUNDS } {
        let count = if is_large { 1 } else { options.count };
        // If a small board is too tight, the next one is larger.
        let room = options.room + 0.3 * round as f64;
        let options = Options { seed: options.seed.wrapping_add(round), count, room, ..options.clone() };
        watch.begin("placing the parts");
        let search = || arrange(board, roles.clone(), &options, &|_| !watch.is_stopped());
        let layouts = compute.pool.install(search);
        if layouts.is_empty() {
            break;
        }
        all.extend(try_with(board, layouts, compute, watch, prepare)?);
        best_first(&mut all);
        if all[0].left() == 0 || watch.is_stopped() {
            break;
        }
    }
    all.truncate(options.count.max(1));
    Ok(all)
}

/// Routes some layouts for a board at once and gives them back with their tracks, the best one first.
/// If `watch` is stopped, they are compared by what is routed so far.
pub fn try_out(board: &Board, layouts: Vec<Proposal>, compute: &Compute, watch: &Watch) -> Result<Vec<Trial>, EditError> {
    try_with(board, layouts, compute, watch, &|_| Ok(()))
}

fn try_with(
    board: &Board, layouts: Vec<Proposal>, compute: &Compute, watch: &Watch, prepare: Prepare,
) -> Result<Vec<Trial>, EditError> {
    watch.begin("laying tracks");
    let one = |proposal: Proposal| {
        let mut placed = board.clone();
        let old = old_tracks(&placed, &proposal);
        placed.edit("Place parts", |e| {
            e.delete(&old)?;
            proposal.apply(e)
        })?;
        prepare(&mut placed)?;
        let rules = Rules::load(&placed, &Places::new(&placed));
        let routed = route(&placed, &rules, compute, &watch.part());
        Ok(Trial { proposal, routed, placed })
    };
    let all: Result<Vec<Trial>, EditError> = compute.pool.install(|| layouts.into_par_iter().map(one).collect());
    let mut all = all?;
    best_first(&mut all);
    Ok(all)
}

fn best_first(all: &mut [Trial]) {
    all.sort_by(|a, b| a.left().cmp(&b.left()).then(a.cost().total_cmp(&b.cost())));
}
