//! Lays what a few nets lack around everything else that is on a board.

use ecad_autoroute::task::Task;
use ecad_autoroute::{Copper, Outcome, route_task};
use ecad_board::{Board, LayerSet, NetId};
use ecad_compute::Watch;
use ecad_connect::Network;
use ecad_geom::{Nm, Rect, pt};
use ecad_rules::Rules;
use ecad_shape::Places;
use ecad_shape::item::Outlines;
use std::collections::BTreeSet;

/// How exactly curves are followed, in nanometres.
const CURVES: Nm = 5_000;
/// How far around a gap tracks may go at first. A small window is searched in no time.
const NEAR: Nm = 5_000_000;

pub(crate) struct Laid {
    pub copper: Copper,
    /// The fast pair that one of the nets belongs to.
    pub pair: Option<[NetId; 2]>,
}

/// `place` is where something was taken away. If `is_loose`, nothing is missing there, but a pad
/// has too few bridges to the copper around it.
pub(crate) fn lay(
    settled: &Board,
    nets: &BTreeSet<NetId>,
    place: Rect,
    is_loose: bool,
    watch: &Watch,
) -> Laid {
    let gaps = Network::new(&Outlines::without_rules(settled, CURVES)).gaps();
    let ends = gaps.iter().filter(|g| nets.contains(&g.net)).flat_map(|g| g.ends.map(|e| e.at));
    let ends = Rect::of(ends);
    if ends.is_empty() && !is_loose {
        return Laid { copper: Copper::default(), pair: None };
    }
    let place = place.union(ends);
    let places = Places::new(settled);
    let rules = Rules::load(settled, &places);
    let mut whole = Task::new(settled, &rules, &places);
    let is_ours = |n: u32| nets.contains(&NetId(n));
    let pair = whole.pairs.iter().find(|p| p.is_fast && p.nets.iter().any(|&n| is_ours(n)));
    let pair = pair.map(|p| p.nets.map(NetId));
    whole.pairs.clear();
    // The others stay as they are, and in the way.
    for (i, net) in whole.nets.iter_mut().enumerate() {
        if !is_ours(i as u32) {
            net.pins.clear();
        }
    }
    // Only planes of these nets have to be filled to see what they join. Each stays at its place in
    // the list.
    let mut slim = settled.clone();
    for z in slim.zones.iter_mut().filter(|z| z.keepout.is_none() && !nets.contains(&z.net)) {
        z.layers = LayerSet::default();
        z.fills.clear();
    }
    let route = |task: Task| {
        let mut out = route_task(task, &slim, &rules, &watch.quiet_part(), false);
        only(&mut out, nets);
        out
    };
    let size = place.size();
    let window = place.grown(NEAR.max((size.0.max(size.1) / 2) as Nm));
    // The router knows no places beside the board, where parts may still wait.
    let on_board = |window| Some(within(&whole, window)).filter(|t| !t.bounds.is_empty());
    let Some(near) = on_board(window) else { return Laid { copper: Copper::default(), pair } };
    let mut out = route(near);
    if !out.open.is_empty() && !watch.is_stopped() {
        let wider = on_board(whole.bounds).map(route);
        if let Some(wider) = wider.filter(|w| w.open.len() < out.open.len()) {
            out = wider;
        }
    }
    Laid { copper: out.copper, pair }
}

/// Lays the two lines of a pair side by side.
pub(crate) fn lay_pair(settled: &Board, nets: [NetId; 2], watch: &Watch) -> Copper {
    let places = Places::new(settled);
    let rules = Rules::load(settled, &places);
    let task = Task::new(settled, &rules, &places);
    let task = within(&task, task.bounds);
    let mut out = route_task(task, settled, &rules, &watch.quiet_part(), false);
    only(&mut out, &BTreeSet::from(nets));
    out.copper
}

fn only(out: &mut Outcome, nets: &BTreeSet<NetId>) {
    out.copper.tracks.retain(|t| nets.contains(&t.net));
    out.copper.vias.retain(|v| nets.contains(&v.net));
    out.open.retain(|o| nets.contains(&o.net));
}

/// The part of a task that lies in a window.
fn within(task: &Task, window: Rect) -> Task {
    let mut task = task.clone();
    let old = task.bounds;
    task.bounds = Rect {
        min: pt(window.min.x.max(old.min.x), window.min.y.max(old.min.y)),
        max: pt(window.max.x.min(old.max.x), window.max.y.min(old.max.y)),
    };
    let Task { nets, pins, bounds, .. } = &mut task;
    let is_inside = |p: u32| pins[p as usize].copper.iter().any(|c| c.1.bounds.touches(bounds));
    nets.iter_mut().for_each(|n| n.pins.retain(|&p| is_inside(p)));
    task
}
