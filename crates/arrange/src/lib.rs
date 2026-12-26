//! Finds good places for the parts of a board, without any setup and without a language model.
//!
//! [`arrange`] reads from the board what belongs together ([`ecad_roles`]), searches many layouts at
//! once, and gives the best few. In each of them parts keep out of each other's way and on the board
//! as long as there is room. Connectors go to the edge and look outwards, holes go to the corners, and
//! a board without an outline gets one. Sheets that the schematic uses several times are laid out alike.
//!
//! [`try_out`] routes these layouts and says which one is really the best, and [`place_and_route`] does
//! both. [`adapt`] makes the others follow after parts were moved by hand, and [`place_near`] finds the
//! free place for one part that is nearest to a point.
//!
//! ```no_run
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut board = ecad_board::Board::open("board.kicad_pcb".as_ref())?;
//! let roles = ecad_roles::Roles::of(&board);
//! let found = ecad_arrange::arrange(&board, roles, &Default::default(), &|_| true);
//! if let Some(best) = found.first() {
//!     board.edit("Place parts", |e| best.apply(e))?;
//! }
//! # Ok(())
//! # }
//! ```

pub mod alike;
pub mod anneal;
mod apart;
pub mod art;
mod circuits;
pub mod cover;
pub mod edge;
pub mod fit;
pub mod frame;
pub mod heat;
pub mod here;
pub mod labels;
pub mod measure;
pub mod moves;
pub mod problem;
pub mod proposal;
pub mod random;
pub mod region;
pub mod shield;
pub mod spot;
pub mod state;
pub mod tall;
pub mod tidy;
pub mod trial;
pub mod unit;
pub mod wish;

pub use art::{is_art, place_art};
pub use fit::{Fit, fit};
pub use frame::{Form, Outline};
pub use measure::Report;
pub use here::Here;
pub use tall::broken;
pub use wish::{Broken, FIELD, Wish};
pub use proposal::{PartMove, Proposal, old_tracks};
pub use trial::{Prepare, Trial, place_and_route, place_and_route_with, smallest, try_out, try_out_with};

use anneal::{Found, Plan, Start, search};
use ecad_board::Board;
use ecad_geom::{Angle, Pt};
use ecad_roles::Roles;
use ecad_sexpr::NodeId;
use moves::Moves;
use problem::{Place, Problem};
use rayon::prelude::*;
use state::State;
use std::collections::HashSet;

/// What may move, and how long to search. The defaults are meant to be right for all boards.
#[derive(Clone, Debug)]
pub struct Options {
    /// Only these parts move. Otherwise all do that are not locked, except for connectors, switches,
    /// batteries, holes and the like that are on the board already.
    pub only: Option<HashSet<NodeId>>,
    /// These stay where they are.
    pub stay: HashSet<NodeId>,
    /// Also move connectors, switches and batteries that are on the board already.
    pub move_connectors: bool,
    /// All parts may go to the other side of the board. Otherwise only capacitors do, to be right under
    /// a chip with a field of pins.
    pub both_sides: bool,
    /// How much larger than its parts a board gets that nobody drew an edge for. Boards of people lie
    /// around 1.8.
    pub room: f64,
    /// Or how large it is in square millimetres, whatever the parts take.
    pub area: Option<f64>,
    /// The edge of a new board, and its width compared with its height if it is a rectangle.
    pub form: Form,
    pub aspect: f64,
    /// The board has to be small, so nothing is left free around few parts and beside connectors.
    pub tight: bool,
    /// A board that somebody drew counts as so many times as long and wide, to see what would fit then.
    pub grown: f64,
    /// How much it matters that parts warm each other, compared with usual boards.
    pub warmth: f64,
    /// How long to search, compared with the usual time.
    pub effort: f64,
    /// How many different layouts to give.
    pub count: usize,
    /// Another number finds other layouts. The same one finds the same again.
    pub seed: u64,
    /// Leaves parts at the angle they have, to measure a finished board. Otherwise parts that lie
    /// aslant are put straight when they move.
    pub keep_angles: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            only: None,
            stay: HashSet::new(),
            move_connectors: false,
            both_sides: false,
            room: 1.6,
            area: None,
            form: Form::Rectangle,
            aspect: 1.4,
            tight: false,
            grown: 1.0,
            warmth: 1.0,
            effort: 1.0,
            count: 3,
            seed: 1,
            keep_angles: false,
        }
    }
}

/// Is asked now and then with the progress from 0 to 1, and ends the search with `false`.
pub type Progress<'a> = &'a (dyn Fn(f64) -> bool + Sync);

/// Layouts worked on at once for each one that is wanted, and changes tried for each part in them.
const LINES: usize = 5;
const TRIES: f64 = 2000.0;
/// Small boards take little time, so they get more tries for each part, up to these.
const TRIES_IN_ALL: f64 = 500_000.0;
const MOST_TRIES: f64 = 8000.0;
/// Changes tried for each part to put it in line with others.
const TIDY_TRIES: f64 = 800.0;

/// Finds places for all parts that may move. Gives the best layouts, the best one first. Empty if
/// nothing may move, or if the search was ended early.
pub fn arrange(board: &Board, roles: Roles, options: &Options, goes_on: Progress) -> Vec<Proposal> {
    let problem = Problem::new(board, roles, options);
    find(&problem, options, Start::Anywhere, goes_on)
}

/// Makes the other parts follow after some were moved by hand. Those in `moved` stay where they are
/// now, and the others move only as far as it pays.
pub fn adapt(board: &Board, roles: Roles, moved: &[NodeId], options: &Options, goes_on: Progress) -> Option<Proposal> {
    let mut options = Options { count: 1, ..options.clone() };
    options.stay.extend(moved);
    let mut problem = Problem::new(board, roles, &options);
    problem.staying = 0.3;
    let places = problem.parts.iter().map(|p| p.home).collect();
    find(&problem, &options, Start::From(places), goes_on).pop()
}

/// The free place for a part where one of its pads is nearest to a point, on the side of the board
/// that it is on. `pad` is a place in the footprint's list of pads. The angle is the part's new one.
pub fn place_near(board: &Board, roles: Roles, part: NodeId, pad: usize, target: Pt) -> Option<(Pt, Angle)> {
    let options = Options { only: Some(HashSet::from([part])), ..Options::default() };
    let problem = Problem::new(board, roles, &options);
    let i = problem.parts.iter().position(|p| p.node == part && !p.is_fixed)?;
    let pin = problem.parts[i].pads.iter().position(|&p| p as usize == pad)?;
    let mut state = State::new(&problem, problem.parts.iter().map(|p| p.home).collect());
    let place = spot::spot_near(&mut state, i, pin, target)?;
    Some((place.at, problem.parts[i].angle_at(place)))
}

fn find(problem: &Problem, options: &Options, start: Start, goes_on: Progress) -> Vec<Proposal> {
    let moves = Moves::new(problem);
    let parts = moves.movable.len() as f64;
    if moves.movable.is_empty() {
        // Parts with a place of their own go there, though there is nothing to search.
        let places: Vec<Place> = problem.parts.iter().map(|p| p.home).collect();
        let found = Proposal::new(problem, &places);
        return if found.moves.iter().any(PartMove::is_change) { vec![found] } else { Vec::new() };
    }
    let islands = options.count.max(1);
    let each = (TRIES_IN_ALL / parts).clamp(TRIES, MOST_TRIES);
    let tries = (each * parts * options.effort).max(1000.0) as u64;
    let plan = |island: usize| Plan {
        seed: options.seed.wrapping_mul(7919).wrapping_add(island as u64),
        starts: LINES,
        tries,
    };
    // The islands do not mix, so their best layouts differ.
    let best = |island: usize| {
        let found = search(problem, &moves, &plan(island), &start, &|p| goes_on(p * 0.95))?;
        let tries = (TIDY_TRIES * parts * options.effort.min(2.0)) as u64;
        Some(tidy::tidy(problem, &moves, &found[0], tries, plan(island).seed))
    };
    let found: Option<Vec<Found>> = (0..islands).into_par_iter().map(best).collect();
    let Some(mut found) = found.filter(|_| goes_on(1.0)) else { return Vec::new() };
    found.sort_by(Found::compare);
    let mut different: Vec<Found> = Vec::new();
    for f in found {
        if different.iter().all(|d| differ(problem, &d.places, &f.places)) {
            different.push(f);
        }
    }
    different.iter().map(|f| Proposal::new(problem, &f.places)).collect()
}

/// Whether two layouts are worth showing both: a quarter of the parts are elsewhere.
fn differ(problem: &Problem, a: &[Place], b: &[Place]) -> bool {
    let (w, h) = problem.region.bounds.size();
    let far = w.max(h) as f64 / 10.0;
    let is_elsewhere = |i: &usize| a[*i].at.distance(b[*i].at) > far;
    let movable = problem.parts.iter().filter(|p| !p.is_fixed).count();
    (0..a.len()).filter(is_elsewhere).count() * 4 > movable
}

#[cfg(test)]
mod tests;
