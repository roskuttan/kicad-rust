//! Finds a shorter way for connections that are too long even when straight.
//!
//! Tracks often go around things that are no longer there, or leave a via on the wrong side. So a
//! stretch between two corners is laid anew by the router, which takes the old one off. Nothing
//! else moves for that, and the width stays as it is.

use crate::plan::router;
use crate::{Known, Want};
use ecad_board::{Board, Layer, LayerSet, NetId, Track};
use ecad_geom::Pt;
use ecad_route::{Changes, Copper, Place, Pointer, Router, Wish};
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};

/// So many stretches of a connection are tried.
const TRIES: usize = 100;
/// So many more once one is short enough, but so short that it needs a shape.
const MORE: usize = 10;

/// The part of a connection between two corners of its track, all on one layer.
struct Stretch {
    ends: [Pt; 2],
    layer: Layer,
    length: f64,
    /// How much shorter a way without anything around it would be.
    saves: f64,
}

/// Lays shorter ways. Gives what changes, and which of the wants got one.
pub fn shorten(board: &Board, known: &Known, wants: &[Want]) -> Option<(Changes, Vec<usize>)> {
    let is_long = |w: &Want| !w.is_open && w.length > w.most;
    let long: Vec<usize> = (0..wants.len()).filter(|&i| is_long(&wants[i])).collect();
    if long.is_empty() {
        return None;
    }
    let places = known.places(board);
    let mut router = router(board, known, &places);
    // A thinner track would have another impedance.
    router.settings.necks = false;
    let (mut changes, mut done) = (None, Vec::new());
    for i in long {
        if let Some(found) = shorten_one(board, known, &mut router, &wants[i]) {
            changes = Some(found);
            done.push(i);
        }
    }
    Some((changes?, done))
}

fn shorten_one(board: &Board, known: &Known, router: &mut Router, want: &Want) -> Option<Changes> {
    let each = |net: NetId, layer: Layer| match want.is_time {
        true => known.delay(net, layer),
        false => 1.0,
    };
    let net = want.nets[0];
    let over = (want.length - want.most) as f64;
    let range = (want.most - want.least) as f64;
    let mut all = stretches(board, want);
    all.retain(|s| s.saves * each(net, s.layer) >= over);
    // The least change first. Its way is also found soonest.
    all.sort_by(|a, b| a.length.total_cmp(&b.length));
    all.truncate(TRIES);
    // The least that is enough. More than that needs a shape to make up for it.
    let mut best: Option<(f64, &Stretch)> = None;
    let mut left = all.len();
    for stretch in &all {
        if left == 0 {
            break;
        }
        left -= 1;
        let before = length_of(board, &router.changes(), &want.nets);
        if !lay(router, stretch) {
            router.cancel();
            continue;
        }
        let saved = before - length_of(board, &router.changes(), &want.nets);
        let saved = saved * each(net, stretch.layer);
        if saved >= over && saved <= over + range {
            return router.finish(false);
        }
        router.cancel();
        if saved >= over {
            left = left.min(if best.is_none() { MORE } else { left });
            if best.is_none_or(|b| saved < b.0) {
                best = Some((saved, stretch));
            }
        }
    }
    let (_, stretch) = best?;
    lay(router, stretch).then(|| router.finish(false)).flatten()
}

/// Lays a new track between the ends of a stretch.
fn lay(router: &mut Router, stretch: &Stretch) -> bool {
    let layer = stretch.layer;
    let spot = |router: &Router, at: Pt| {
        let shown = LayerSet::ALL_COPPER;
        router.spot(&Pointer { at, reach: 0, grid: None, snaps: true, layer, shown })
    };
    let [from, to] = stretch.ends;
    let from = spot(router, from);
    if router.start_route(from, layer, Wish::default()).is_err() {
        return false;
    }
    let to = spot(router, to);
    router.lead_to(to, true)
}

fn length(track: &Track) -> f64 {
    match track.arc().and_then(|a| a.circle()) {
        Some(c) => c.radius * c.sweep.abs(),
        None => track.start.distance(track.end),
    }
}

/// How much longer some nets are after changes.
fn length_of(board: &Board, changes: &Changes, nets: &[NetId]) -> f64 {
    let own = |t: &&Track| nets.contains(&t.net);
    let gone = changes.hidden().filter_map(|p| match p {
        Place::Track(i) => Some(&board.tracks[i as usize]),
        _ => None,
    });
    let new = changes.shown().filter_map(|c| match c {
        Copper::Track(t) => Some(t),
        _ => None,
    });
    new.filter(own).map(length).sum::<f64>() - gone.filter(own).map(length).sum::<f64>()
}

/// The way between two points if nothing is around, with corners of 45 degrees.
fn straight(a: Pt, b: Pt) -> f64 {
    let (x, y) = (f64::from((a.x - b.x).abs()), f64::from((a.y - b.y).abs()));
    x.max(y) + (std::f64::consts::SQRT_2 - 1.0) * x.min(y)
}

/// All stretches between two corners of a connection.
fn stretches(board: &Board, want: &Want) -> Vec<Stretch> {
    let mut out = Vec::new();
    for (layer, points) in chains(board, want) {
        for (i, a) in points.iter().enumerate() {
            for b in points.iter().skip(i + 2) {
                let length = b.1 - a.1;
                let saves = length - straight(a.0, b.0);
                out.push(Stretch { ends: [a.0, b.0], layer, length, saves });
            }
        }
    }
    out
}

type Chain = (Layer, Vec<(Pt, f64)>);

/// The corners between two vias, pads or forks, each with the length up to there.
fn chains(board: &Board, want: &Want) -> Vec<Chain> {
    let items: HashSet<NodeId> = want.items.iter().copied().collect();
    let own = |net: NetId| want.nets.contains(&net);
    let mut at: HashMap<(Pt, Layer), Vec<usize>> = HashMap::new();
    for (i, t) in board.tracks.iter().enumerate().filter(|(_, t)| own(t.net)) {
        for p in [t.start, t.end] {
            at.entry((p, t.layer)).or_default().push(i);
        }
    }
    let vias = board.vias.iter().filter(|v| own(v.net)).map(|v| v.position);
    let pads = board.footprints.iter().flat_map(|f| &f.pads).filter(|p| own(p.net));
    let stops: HashSet<Pt> = vias.chain(pads.map(|p| p.position)).collect();
    let is_end = |p: Pt, l: Layer| stops.contains(&p) || at[&(p, l)].len() != 2;
    let mut seen: HashSet<usize> = HashSet::new();
    let mut out = Vec::new();
    for (i, t) in board.tracks.iter().enumerate() {
        let start = [t.start, t.end].into_iter().find(|&p| own(t.net) && is_end(p, t.layer));
        let Some(start) = start.filter(|_| !seen.contains(&i)) else { continue };
        let (mut points, mut sum, mut next) = (vec![(start, 0.0)], 0.0, Some(i));
        // Very short pieces are left out where the length is measured.
        let mut counts = false;
        while let Some(i) = next.filter(|&i| seen.insert(i)) {
            let track = &board.tracks[i];
            let from = points[points.len() - 1].0;
            let to = if track.start == from { track.end } else { track.start };
            sum += length(track);
            counts |= items.contains(&track.node);
            points.push((to, sum));
            next = (!is_end(to, t.layer))
                .then(|| at[&(to, t.layer)].iter().copied().find(|&j| j != i))
                .flatten();
        }
        if counts {
            out.push((t.layer, points));
        }
    }
    out
}
