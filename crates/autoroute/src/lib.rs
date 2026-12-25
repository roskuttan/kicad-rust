//! Routes whole boards by itself.
//!
//! All nets are planned at once on a fine grid. They may cross at first, and each round makes that
//! more expensive, until every net has a way of its own. Then the tracks are pulled tight, with the
//! exact distances that the design rules ask for. What could not be connected is said, with its
//! place, and nothing is left too close to anything else.
//!
//! There is nothing to set up: widths, distances, vias and planes come from the board and its rules.
//!
//! ```no_run
//! # let mut board = ecad_board::Board::open("board.kicad_pcb".as_ref()).unwrap();
//! let rules = ecad_rules::Rules::load(&board, &ecad_shape::Places::new(&board));
//! let compute = ecad_compute::Compute::new(Default::default());
//! let found = ecad_autoroute::route(&board, &rules, &compute, &Default::default());
//! found.copper.add_to(&mut board).unwrap();
//! println!("{} of {} connections are open", found.open.len(), found.wanted);
//! ```

pub mod grid;
pub mod bridge;
pub mod current;
pub mod guide;
pub mod joined;
pub mod own;
pub mod pairs;
pub mod plane;
pub mod polish;
pub mod real;
pub mod route;
pub mod search;
pub mod solid;
pub mod split;
pub mod task;
pub mod tidy;
pub mod widen;
pub mod world;

use ecad_board::{Board, Edit, EditError, Layer, NetId};
use ecad_compute::{Compute, Watch};
use ecad_geom::{Nm, Pt, format_mm};
use ecad_rules::Rules;
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use std::collections::BTreeSet;
use crate::route::Router;
use crate::task::Task;

/// What came out of routing a board.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// Keeps all the rules, also if the work was stopped early.
    pub copper: Copper,
    pub open: Vec<Open>,
    /// How many connections there were to make.
    pub wanted: u32,
}

/// A connection that could not be made: the two places that are closest to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Open {
    pub net: NetId,
    pub from: Pt,
    pub to: Pt,
    /// Parts, holes, edges or tracks that were there before leave no room. Otherwise it is only that
    /// no way was found next to the other nets.
    pub is_impossible: bool,
}

/// Makes the connections that a board still needs. Tracks that are there already stay as they are,
/// so take them off with [`strip`] to route a board from the start.
///
/// `watch` counts connections. If it is stopped, this gives what is good so far.
pub fn route(board: &Board, rules: &Rules, compute: &Compute, watch: &Watch) -> Outcome {
    compute.pool.install(|| {
        let places = Places::new(board);
        let task = Task::new(board, rules, &places);
        if task.layers.is_empty() || task.pins.is_empty() {
            return Outcome::default();
        }
        route_task(task, board, rules, watch, false)
    })
}

/// Does a task that was made of a board. `log` tells on the way what is going on.
pub fn route_task(task: Task, board: &Board, rules: &Rules, watch: &Watch, log: bool) -> Outcome {
    with_pairs(task, board, rules, watch, log).unwrap_or_else(|task| {
        let mut router = Router::new(&task, task.grid_step(), watch);
        router.log = log;
        router.run();
        outcome(&mut router, board, rules)
    })
}

/// Routes pairs side by side along with all others, and then the rest again around their lines.
/// Gives the task back if there are none.
fn with_pairs(mut task: Task, board: &Board, rules: &Rules, watch: &Watch, log: bool) -> Result<Outcome, Task> {
    if task.pairs.is_empty() {
        return Err(task);
    }
    let mut links = task.join_pairs();
    let again = || Task::new(board, rules, &Places::new(board));
    if links.is_empty() {
        return Err(again());
    }
    let mut slim = again();
    let mut router = Router::new(&task, task.grid_step(), watch);
    router.log = log;
    router.run();
    // Some may have more room with thinner lines.
    let lost: BTreeSet<usize> = links.iter().filter(|l| router.missing_of(l.net) > 0).map(|l| l.pair).collect();
    let lost = lost.into_iter().filter(|&p| slim.pairs[p].slim()).count();
    if lost > 0 {
        router.say(|| format!("{lost} pairs need thinner lines"));
        links = slim.join_pairs();
        let mut second = Router::new(&slim, slim.grid_step(), watch);
        second.log = log;
        second.run_from(&router);
        router = second;
    }
    if router.is_stopped() {
        return Err(again());
    }
    let mut tidy = tidy::finished(&mut router);
    let made = split::split(&router, &mut tidy, &links);
    router.say(|| format!("{} of {} pairs lie side by side", made.len(), links.len()));
    let mut lines = Copper::default();
    for p in made.iter().flat_map(|m| m.1.iter().flatten()) {
        lines.add(p, &task);
    }
    let mut paired = board.clone();
    if lines.add_to(&mut paired).is_err() {
        return Err(again());
    }
    let rest = Task::new(&paired, rules, &Places::new(&paired));
    let mut second = Router::new(&rest, rest.grid_step(), watch);
    second.log = log;
    second.run_from(&router);
    let mut out = outcome(&mut second, &paired, rules);
    out.wanted += 2 * made.len() as u32;
    lines.tracks.append(&mut out.copper.tracks);
    lines.vias.append(&mut out.copper.vias);
    out.copper = lines;
    Ok(out)
}

/// Turns what the router found into tracks.
fn outcome(router: &mut Router<'_>, board: &Board, rules: &Rules) -> Outcome {
    let (tidy, gaps) = tidy::finish(router, |router, tidy| real::look(router, tidy, board, rules));
    let mut open = Vec::new();
    for net in router.nets() {
        let of_router = router.open(net).into_iter();
        let of_router = of_router.map(|o| Open { net: NetId(net), from: o.from.round(), to: o.to.round(), is_impossible: o.is_impossible });
        let of_router: Vec<Open> = of_router.collect();
        // The router knows why something is open, but only has an estimate of the planes.
        let real = gaps.as_ref().map(|gaps| {
            let own = gaps.iter().filter(|g| g.net == NetId(net));
            own.map(|g| Open { net: g.net, from: g.ends[0].at, to: g.ends[1].at, is_impossible: false }).collect::<Vec<_>>()
        });
        open.extend(real.filter(|r| r.len() != of_router.len()).unwrap_or(of_router));
    }
    Outcome { copper: copper(&tidy, router.task), open, wanted: router.wanted }
}

/// Tracks and vias to add to a board.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copper {
    pub tracks: Vec<NewTrack>,
    pub vias: Vec<NewVia>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewTrack {
    pub a: Pt,
    pub b: Pt,
    pub width: Nm,
    pub layer: Layer,
    pub net: NetId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewVia {
    pub at: Pt,
    pub width: Nm,
    pub drill: Nm,
    pub net: NetId,
}

/// Takes all tracks and vias off a board that are not locked.
pub fn strip(board: &mut Board) -> Result<(), EditError> {
    let nodes = loose_copper(board);
    board.edit("Remove tracks", |e| e.delete(&nodes))
}

/// The tracks and vias of a board that are not locked.
pub fn loose_copper(board: &Board) -> Vec<NodeId> {
    let tracks = board.tracks.iter().filter(|t| !t.locked).map(|t| t.node);
    let vias = board.vias.iter().filter(|v| !v.locked).map(|v| v.node);
    tracks.chain(vias).collect()
}

impl Copper {
    pub fn add_to(&self, board: &mut Board) -> Result<(), EditError> {
        let names = board.nets.clone();
        board.edit("Route", |e| self.store(e, &names))
    }

    /// Adds the copper as a part of a larger change. `names` are the nets of the board that was
    /// routed.
    pub fn store(&self, e: &mut Edit, names: &[String]) -> Result<(), EditError> {
        for t in &self.tracks {
            let at = |p: Pt| format!("{} {}", format_mm(p.x), format_mm(p.y));
            let (width, layer) = (format_mm(t.width), t.layer.name());
            let text = format!("(segment (start {}) (end {}) (width {width}) (layer \"{layer}\"))", at(t.a), at(t.b));
            let node = e.add(&text)?;
            e.set_net(node, &names[t.net.0 as usize])?;
        }
        for v in &self.vias {
            let (x, y, size, drill) = (format_mm(v.at.x), format_mm(v.at.y), format_mm(v.width), format_mm(v.drill));
            let text = format!("(via (at {x} {y}) (size {size}) (drill {drill}) (layers \"F.Cu\" \"B.Cu\"))");
            let node = e.add(&text)?;
            e.set_net(node, &names[v.net.0 as usize])?;
        }
        Ok(())
    }

    fn add(&mut self, p: &world::Piece, task: &Task) {
        let (a, b, width) = (p.a.round(), p.b.round(), (2.0 * p.half).round() as Nm);
        if p.drill > 0.0 {
            self.vias.push(NewVia { at: a, width, drill: p.drill.round() as Nm, net: NetId(p.net) });
        } else if a != b {
            self.tracks.push(NewTrack { a, b, width, layer: task.layers[p.layers.trailing_zeros() as usize], net: NetId(p.net) });
        }
    }

    /// Millimetres of track.
    pub fn length(&self) -> f64 {
        self.tracks.iter().map(|t| t.a.distance(t.b)).sum::<f64>() / 1e6
    }
}

/// The copper of a routed board.
pub(crate) fn copper(tidy: &tidy::Tidy<'_>, task: &task::Task) -> Copper {
    let mut out = Copper::default();
    for s in &tidy.strands {
        for p in s.points.windows(2) {
            let (a, b) = (p[0].round(), p[1].round());
            if a != b {
                let width = (2.0 * s.half).round() as Nm;
                out.tracks.push(NewTrack { a, b, width, layer: task.layers[s.layer], net: NetId(s.net) });
            }
        }
    }
    let vias = tidy.vias.iter().map(|v| {
        NewVia { at: v.at.round(), width: (2.0 * v.half).round() as Nm, drill: v.drill.round() as Nm, net: NetId(v.net) }
    });
    out.vias.extend(vias);
    out
}
