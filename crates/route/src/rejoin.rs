//! After copper areas were filled again: finds what they do not reach any more, and joins it.

use crate::changes::Changes;
use crate::router::{JoinEnd, Router};
use crate::settings::Settings;
use ecad_board::{Board, NetId};
use ecad_connect::{Gap, Network, Part};
use ecad_geom::Pt;
use ecad_rules::Rules;
use ecad_shape::Places;
use ecad_shape::item::Outlines;
use std::time::Duration;

/// How to join again what a change has cut apart.
pub struct Rejoined {
    /// For the board as it is now.
    pub changes: Changes,
    /// What stays apart, as there is no way.
    pub left: Vec<(NetId, Pt)>,
}

/// Looks for pads that were connected in `before`, and are not any more in `now`. Both are the
/// same board with its areas filled. Gives `None` if there are none.
pub fn rejoin(
    before: &Board,
    now: &Board,
    settings: Settings,
    patience: Duration,
) -> Option<Rejoined> {
    let rules = Rules::load(now, &Places::new(now));
    let gaps = lost(before, now, &rules);
    if gaps.is_empty() {
        return None;
    }
    let places = Places::with_rules(now, &rules);
    let mut router = Router::new(rules.on(now, &places), settings);
    let ends: Vec<[JoinEnd; 2]> = gaps.iter().map(|g| g.1).collect();
    let unknown = router.join(&ends, patience);
    let mut left = router.open_ends();
    left.extend(unknown.into_iter().map(|i| gaps[i].0));
    Some(Rejoined { changes: router.changes(), left })
}

/// Where pads are not connected any more that were in `before`.
pub fn torn(before: &Board, now: &Board) -> Vec<(NetId, Pt)> {
    let rules = Rules::load(now, &Places::new(now));
    lost(before, now, &rules).into_iter().map(|g| g.0).collect()
}

fn lost(before: &Board, now: &Board, rules: &Rules) -> Vec<((NetId, Pt), [JoinEnd; 2])> {
    let outlines = [now, before].map(|b| Outlines::new(b, rules));
    let [now, before] = outlines.each_ref().map(Network::new);
    let ends = |gap: &Gap| {
        let [a, b] = gap.ends.map(|end| match end.part {
            Part::Item(i) => now.contacts.items[i as usize].item.node().map(JoinEnd::Thing),
            Part::Piece(i) => Some(JoinEnd::Pour(gap.net, end.at, now.pieces[i as usize].layer)),
        });
        Some(((gap.net, gap.ends[0].at), [a?, b?]))
    };
    now.lost(&before).iter().filter_map(ends).collect()
}
