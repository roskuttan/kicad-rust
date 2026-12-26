//! Fills the planes of a routed board as it is really done, and compares.
//!
//! While it routes, the router only estimates where the copper of planes will be. That is wrong in
//! some places, such as in planes that are hatched, or at corners that are cut.

use crate::bridge::bridges;
use crate::route::Router;
use crate::solid::Outline;
use crate::tidy::Tidy;
use crate::world::Piece;
use ecad_board::{Board, NetId};
use ecad_connect::{Gap, Network, settle_nets};
use ecad_fill::{Refill, pour};
use ecad_poly::{Polygon, PolySet};
use ecad_rules::Rules;
use ecad_shape::Places;
use ecad_shape::item::Outlines;
use std::collections::BTreeSet;

/// How exactly round shapes are followed, in nanometres.
const MAX_ERROR: i32 = 5_000;

/// The connections that a board still needs once its zones are filled.
pub fn gaps(board: &Board, rules: &Rules) -> Vec<Gap> {
    filled(board, rules).1
}

/// The board with filled zones, and what is not connected then.
pub(crate) fn filled(board: &Board, rules: &Rules) -> (Board, Vec<Gap>) {
    let mut board = board.clone();
    settle_nets(&mut board);
    let poured = pour(&Outlines::new(&board, rules), &Places::with_rules(&board, rules), rules);
    Refill::new(&board, poured).show(&mut board);
    let gaps = Network::new(&Outlines::without_rules(&board, MAX_ERROR)).gaps();
    (board, gaps)
}

/// What a board looks like with its planes filled.
pub struct Seen {
    /// The connections that are open.
    pub gaps: Vec<Gap>,
    /// Short tracks for pads that too few spokes join to their planes.
    pub bridges: Vec<Piece>,
}

/// Finds the connections that are really open with some copper on the board, and tells the router
/// where the planes of their nets have no copper, though it seemed so.
pub fn look<'a>(router: &mut Router<'a>, tidy: &Tidy<'a>, board: &Board, rules: &Rules) -> Seen {
    let mut board = board.clone();
    if crate::copper(tidy, router.task).add_to(&mut board).is_err() {
        return Seen { gaps: Vec::new(), bridges: Vec::new() };
    }
    let (board, mut gaps) = filled(&board, rules);
    let task = router.task;
    // What is open in nets that nobody asked for is no reason to try again.
    let own: BTreeSet<u32> = router.nets().into_iter().collect();
    gaps.retain(|g| own.contains(&g.net.0));
    for g in &gaps {
        router.say(|| format!("open: {} from {:?} to {:?}", board.nets[g.net.0 as usize], g.ends[0], g.ends[1]));
    }
    let nets: BTreeSet<NetId> = gaps.iter().map(|g| g.net).collect();
    for net in nets {
        let outline = |zone: usize, layer| {
            let fills = board.zones[zone].fills.iter().filter(|f| f.layer == layer);
            let polygons = fills.map(|f| Polygon { outline: ecad_shape::item::ring_of(&f.outline), holes: Vec::new() });
            Outline::new(&PolySet { polygons: polygons.collect() })
        };
        router.correct(net.0, outline);
    }
    gaps.retain(|g| task.plan.counts(g.ends[0].at, g.ends[1].at));
    Seen { gaps, bridges: bridges(router.task, &board, tidy) }
}
