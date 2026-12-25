//! Fills the planes of a routed board as it is really done, and compares.
//!
//! While it routes, the router only estimates where the copper of planes will be. That is wrong in
//! some places, such as in planes that are hatched, or at corners that are cut.

use crate::Copper;
use crate::route::Router;
use crate::solid::Outline;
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
fn filled(board: &Board, rules: &Rules) -> (Board, Vec<Gap>) {
    let mut board = board.clone();
    settle_nets(&mut board);
    let poured = pour(&Outlines::new(&board, rules), &Places::with_rules(&board, rules), rules);
    let joins = poured.joins.clone();
    let refill = Refill::new(&board, poured);
    refill.show(&mut board);
    let gaps = Network::with_joins(&Outlines::without_rules(&board, MAX_ERROR), &joins).gaps();
    (board, gaps)
}

/// Finds the connections that are really open with some copper on the board, and tells the router
/// where the planes of their nets have no copper, though it seemed so.
pub fn look(router: &mut Router<'_>, board: &Board, rules: &Rules, copper: &Copper) -> Vec<Gap> {
    let mut board = board.clone();
    if copper.add_to(&mut board).is_err() {
        return Vec::new();
    }
    let (board, gaps) = filled(&board, rules);
    let nets: BTreeSet<NetId> = gaps.iter().map(|g| g.net).collect();
    for net in nets {
        let outline = |zone: usize, layer| {
            let fills = board.zones[zone].fills.iter().filter(|f| f.layer == layer);
            let polygons = fills.map(|f| Polygon { outline: ecad_shape::item::ring_of(&f.outline), holes: Vec::new() });
            Outline::new(&PolySet { polygons: polygons.collect() })
        };
        router.correct(net.0, outline);
    }
    gaps
}
