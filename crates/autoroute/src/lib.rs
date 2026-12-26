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
pub mod cuts;
pub mod exits;
pub mod guide;
pub mod joined;
pub mod layers;
pub mod own;
pub mod pairs;
pub mod plane;
pub mod price;
pub mod quiet;
pub mod polish;
pub mod real;
pub mod route;
pub mod search;
pub mod shadow;
pub mod solid;
pub mod split;
pub mod stitch;
pub mod task;
pub mod tidy;
pub mod widen;
pub mod wishes;
pub mod world;

use ecad_board::{Board, Edit, EditError, Layer, NetId};
use ecad_compute::{Compute, Watch};
use ecad_geom::{Nm, Pt, Vec2, format_mm};
use ecad_rules::Rules;
use ecad_sexpr::NodeId;
use ecad_shape::Places;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;
use crate::pairs::Link;
use crate::route::{Effort, Router};
use crate::task::{Task, ViaSize};
use crate::wishes::{Before, Wishes};

/// What came out of routing a board.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// Keeps all the rules, also if the work was stopped early.
    pub copper: Copper,
    pub open: Vec<Open>,
    /// How many connections there were to make.
    pub wanted: u32,
    /// What a person should know about the wishes, such as names that do not exist.
    pub notes: Vec<String>,
    /// Whether [`route_soon`] stopped looking for ways that may be there.
    pub is_cut_short: bool,
    /// How many of the vias join the ground areas of several layers. They are the last ones.
    pub ground_vias: usize,
}

/// A connection that could not be made: the two places that are closest to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Open {
    pub net: NetId,
    pub from: Pt,
    pub to: Pt,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Parts, holes, edges or tracks that were there before leave no room.
    NoRoom,
    /// There is no way that keeps a gap this wide to some other net, which the rules ask for. It is
    /// never made smaller.
    Apart(Nm),
    /// A rule or a wish allows no tracks or vias where they would have to be.
    Forbidden,
    /// No way was found next to the other nets.
    Crowded,
}

impl Open {
    /// Whether it cannot be made whatever happens to the other nets.
    pub fn is_impossible(&self) -> bool {
        self.why != Why::Crowded
    }
}

/// Makes the connections that a board still needs. Tracks that are there already stay as they are,
/// so take them off with [`strip`] to route a board from the start.
///
/// `watch` counts connections. If it is stopped, this gives what is good so far. Wishes that the board's
/// project holds are kept.
pub fn route(board: &Board, rules: &Rules, compute: &Compute, watch: &Watch) -> Outcome {
    let (wishes, wrong) = Wishes::of(board);
    let mut out = route_as_wished(board, rules, &wishes, compute, watch);
    out.notes.splice(0..0, wrong);
    out
}

/// The same with these wishes only. To see what they cost, compare with what comes out
/// [without them](Wishes::without_shapes).
pub fn route_as_wished(board: &Board, rules: &Rules, wishes: &Wishes, compute: &Compute, watch: &Watch) -> Outcome {
    route_plans(board, rules, wishes, compute, watch, false)
}

/// The same, but it soon stops looking for the last connections on boards with gaps through all layers,
/// where a net often has no way at all and each try takes long. Good for a first look at several layouts.
pub fn route_soon(board: &Board, rules: &Rules, wishes: &Wishes, compute: &Compute, watch: &Watch) -> Outcome {
    route_plans(board, rules, wishes, compute, watch, true)
}

fn route_plans(board: &Board, rules: &Rules, wishes: &Wishes, compute: &Compute, watch: &Watch, is_short: bool) -> Outcome {
    compute.pool.install(|| {
        let (plans, notes) = wishes.plans(board, rules);
        let mut out = Outcome { notes, ..Outcome::default() };
        let whole = board;
        let mut board = Cow::Borrowed(board);
        let count = plans.len();
        for (i, plan) in plans.into_iter().enumerate() {
            let plan = Arc::new(plan);
            let task = Task::planned(&board, rules, &Places::new(&board), plan.clone());
            if task.layers.is_empty() || task.pins.is_empty() {
                break;
            }
            let is_short = is_short && task.nets.iter().zip(0..).any(|(n, i)| n.pins.len() > 1 && task.widest_gap(i) >= task.plan.through());
            let found = route_with(task, &board, rules, watch, false, is_short);
            out.is_cut_short |= found.is_cut_short;
            out.wanted += found.wanted;
            if i + 1 < count {
                // What is still open is tried again with all others.
                out.wanted -= found.open.len() as u32;
                if found.copper.add_to(board.to_mut()).is_err() {
                    break;
                }
            }
            out.copper.tracks.extend(found.copper.tracks);
            out.copper.vias.extend(found.copper.vias);
            out.open = found.open;
            if i + 1 == count && out.wanted > 0 {
                stitch::add_ground_vias(whole, rules, &plan, watch, &mut out);
            }
        }
        out
    })
}

/// Vias between the ground areas of all layers of a board that is routed already, unless its project
/// says that nobody wants them. [`route`] lays them by itself if it has anything to connect.
pub fn ground_vias(board: &Board, rules: &Rules, compute: &Compute, watch: &Watch) -> Copper {
    compute.pool.install(|| {
        let plan = Wishes::of(board).0.plans(board, rules).0.pop().unwrap_or_default();
        let mut out = Outcome::default();
        stitch::add_ground_vias(board, rules, &Arc::new(plan), watch, &mut out);
        out.copper
    })
}

/// Does a task that was made of a board. `log` tells on the way what is going on.
pub fn route_task(task: Task, board: &Board, rules: &Rules, watch: &Watch, log: bool) -> Outcome {
    route_with(task, board, rules, watch, log, false)
}

fn route_with(task: Task, board: &Board, rules: &Rules, watch: &Watch, log: bool, is_short: bool) -> Outcome {
    let mut best: Option<Outcome> = None;
    let effort = Arc::new(Effort::new(is_short));
    for (i, via_price) in task::VIA_PRICES.into_iter().enumerate() {
        // On full boards much depends on what goes first. Another price leads to another order.
        // A wished price is changed by as much.
        let via_price = task.plan.via_price.map_or(via_price, |p| p * via_price / task::VIA_PRICES[0]);
        let task = Task { via_price, ..task.clone() };
        let is_last = i + 1 == task::VIA_PRICES.len() || effort.is_over();
        let (out, hopeless) = with_pairs(task, board, rules, watch, log, &effort, is_last).unwrap_or_else(|task| {
            let mut router = Router::new(&task, task.grid_step(), watch);
            (router.log, router.effort) = (log, effort.clone());
            router.run();
            let out = outcome(&mut router, board, rules);
            let hopeless = out.open.iter().filter(|o| o.is_impossible()).count();
            (out, hopeless)
        });
        let is_done = out.open.len() <= hopeless || watch.is_stopped();
        if best.as_ref().is_none_or(|b| out.open.len() < b.open.len()) {
            best = Some(out);
        }
        if let Some(best) = best.as_mut().filter(|_| is_short) {
            best.is_cut_short = !is_done;
        }
        if is_done || is_last {
            break;
        }
    }
    let mut best = best.unwrap_or_default();
    find_reasons(&task, &mut best.open, watch);
    best
}

/// Finds out which connections cannot be made only because of rules for areas or wide gaps.
fn find_reasons(task: &Task, open: &mut [Open], watch: &Watch) {
    let is_ruled = |o: &Open| o.why == Why::NoRoom && task.has_rules_for_areas(o.net.0);
    let ruled: BTreeSet<u32> = open.iter().filter(|o| is_ruled(o)).map(|o| o.net.0).collect();
    if !ruled.is_empty() && !watch.is_stopped() {
        let free = task.without_rules_for_areas();
        let found = Router::new(&free, free.grid_step(), watch).can_connect(&ruled.into_iter().collect::<Vec<_>>());
        open.iter_mut().filter(|o| is_ruled(o) && found.contains(&o.net.0)).for_each(|o| o.why = Why::Forbidden);
    }
    let is_near = |o: &Open| o.why == Why::NoRoom && task.widest_gap(o.net.0) >= task.plan.through();
    let nets: BTreeSet<u32> = open.iter().filter(|o| is_near(o)).map(|o| o.net.0).collect();
    if nets.is_empty() || watch.is_stopped() {
        return;
    }
    let loose = task.without_wide_gaps();
    let mut router = Router::new(&loose, loose.grid_step(), watch);
    let nets: Vec<u32> = nets.into_iter().collect();
    let found: BTreeSet<u32> = router.can_connect(&nets).into_iter().collect();
    for o in open.iter_mut().filter(|o| is_near(o) && found.contains(&o.net.0)) {
        o.why = Why::Apart(task.widest_gap(o.net.0) as Nm / 1_000 * 1_000);
    }
}

/// Routes pairs side by side along with all others, and then the rest again around their lines.
/// Also says how many connections cannot be made whatever it does. If `gives_up`, also fast pairs
/// that are in the way are routed like other nets. Gives the task back if there are none.
fn with_pairs(mut task: Task, board: &Board, rules: &Rules, watch: &Watch, log: bool, effort: &Arc<Effort>, gives_up: bool) -> Result<(Outcome, usize), Box<Task>> {
    /// Pairs so close to an open connection may be what is in its way.
    const NEAR: f64 = 3_000_000.0;
    if task.pairs.is_empty() {
        return Err(Box::new(task));
    }
    let mut links = task.join_pairs();
    let (via_price, plan) = (task.via_price, task.plan.clone());
    let again = || Task { via_price, ..Task::planned(board, rules, &Places::new(board), plan.clone()) };
    let (mut slim, whole) = (again(), again());
    if links.is_empty() {
        // Thinner lines may fit where these do not.
        slim.pairs.iter_mut().for_each(|p| {
            p.slim();
        });
        task = slim;
        links = task.join_pairs();
        slim = again();
    }
    if links.is_empty() {
        return Err(Box::new(whole));
    }
    // The same grid for all, so that ways can stay.
    let mut router = Router::new(&task, whole.grid_step(), watch);
    (router.log, router.effort) = (log, effort.clone());
    let nets = |links: &[Link]| links.iter().map(|l| l.net).collect::<Vec<u32>>();
    router.plan(&nets(&links));
    // Some may have more room with thinner lines.
    let lost: BTreeSet<usize> = links.iter().filter(|l| router.missing_of(l.net) > 0).map(|l| l.pair).collect();
    let has_link = |p: &usize| links.iter().any(|l| l.pair == *p);
    let without = (0..task.pairs.len()).filter(|p| !has_link(p));
    let lost = lost.into_iter().chain(without).filter(|&p| slim.pairs[p].slim()).count();
    if lost > 0 {
        router.say(|| format!("{lost} pairs need thinner lines"));
        links = slim.join_pairs();
        let mut second = Router::after(&router, &slim, watch);
        second.plan_from(&router, &nets(&links));
        router = second;
    }
    if router.is_stopped() {
        // What was planned for the other nets is better than nothing.
        let mut plain = Router::after(&router, &whole, watch);
        plain.run_from(&router);
        return Ok((outcome(&mut plain, board, rules), 0));
    }
    router.improve_plan(&nets(&links));
    // What cannot be connected even if nothing else is in the way.
    let hopeless = router.nets().iter().map(|&n| router.routes[n as usize].hopeless() as usize).sum::<usize>();
    // Pairs that only should lie together are not worth a long way around.
    let (near, far) = links.into_iter().partition::<Vec<Link>, _>(|l| router.task.pairs[l.pair].is_fast || !router.has_detour(l.net));
    links = near;
    if !far.is_empty() {
        router.say(|| format!("{} pairs would have to go a long way around", far.len()));
        far.iter().for_each(|l| router.clear(l.net));
    }
    let mut tidy = tidy::drawn(&mut router, &nets(&links));
    let mut made = split::split(&mut router, &mut tidy, &links);
    router.say(|| format!("{} of {} pairs lie side by side", made.len(), links.len()));
    drop(tidy);
    let mut best: Option<Outcome> = None;
    let mut better = |out: Outcome| {
        if best.as_ref().is_none_or(|b| out.open.len() < b.open.len()) {
            best = Some(out);
        }
    };
    while !made.is_empty() {
        let Some(out) = around(&router, &made, board, rules) else { break };
        let open = out.open.clone();
        better(out);
        if open.len() <= hopeless || watch.is_stopped() {
            return Ok((best.unwrap(), hopeless));
        }
        for o in &open {
            router.say(|| format!("open: net {} {} from {:?} to {:?} {:?}", o.net.0, board.nets[o.net.0 as usize], o.from, o.to, o.why));
        }
        // Without the pairs that are closest, there may be room. Slow ones are never worth an open
        // connection.
        let before = made.len();
        for o in &open {
            let far = |lines: &split::Lines| {
                let (a, b) = (o.from.vec(), o.to.vec());
                lines.iter().flatten().map(|p| solid::side_to_side(a, b, p.a, p.b)).fold(f64::INFINITY, f64::min)
            };
            let gives_way = |i: &usize| gives_up || !router.task.pairs[made[*i].0.pair].is_fast;
            let near = (0..made.len()).filter(gives_way).map(|i| (far(&made[i].1), i)).min_by(|a, b| a.partial_cmp(b).unwrap());
            if let Some((_, i)) = near.filter(|n| n.0 < NEAR) {
                made.remove(i);
            }
        }
        if made.len() == before {
            if gives_up {
                break;
            }
            return Ok((best.unwrap(), hopeless));
        }
        router.say(|| format!("{} are open, {} pairs less", open.len(), before - made.len()));
    }
    let mut plain = Router::after(&router, &whole, watch);
    plain.run_from(&router);
    better(outcome(&mut plain, board, rules));
    Ok((best.unwrap(), hopeless))
}

/// Routes everything but the pairs around them.
fn around(router: &Router<'_>, made: &[(Link, split::Lines)], board: &Board, rules: &Rules) -> Option<Outcome> {
    let mut lines = Copper::default();
    made.iter().flat_map(|m| m.1.iter().flatten()).for_each(|p| lines.add(p, router.task));
    let mut paired = board.clone();
    lines.add_to(&mut paired).ok()?;
    let task = Task { via_price: router.task.via_price, ..Task::planned(&paired, rules, &Places::new(&paired), router.task.plan.clone()) };
    let mut own = Router::after(router, &task, router.watch);
    own.run_from(router);
    let mut out = outcome(&mut own, &paired, rules);
    out.wanted += 2 * made.len() as u32;
    lines.tracks.append(&mut out.copper.tracks);
    lines.vias.append(&mut out.copper.vias);
    out.copper = lines;
    Some(out)
}

/// Turns what the router found into tracks.
fn outcome(router: &mut Router<'_>, board: &Board, rules: &Rules) -> Outcome {
    let (tidy, gaps) = tidy::finish(router, |router, tidy| real::look(router, tidy, board, rules));
    let mut open = Vec::new();
    for net in router.nets() {
        let of_router = router.open(net).into_iter();
        let of_router = of_router.map(|o| {
            let why = if o.is_forbidden { Why::Forbidden } else if o.is_impossible { Why::NoRoom } else { Why::Crowded };
            Open { net: NetId(net), from: o.from.round(), to: o.to.round(), why }
        });
        let of_router: Vec<Open> = of_router.collect();
        // The router knows why something is open, but only has an estimate of the planes.
        let real = gaps.as_ref().filter(|_| !router.task.plan.is_for_parts()).map(|gaps| {
            let own = gaps.iter().filter(|g| g.net == NetId(net));
            own.map(|g| Open { net: g.net, from: g.ends[0].at, to: g.ends[1].at, why: Why::Crowded }).collect::<Vec<_>>()
        });
        open.extend(real.filter(|r| r.len() != of_router.len()).unwrap_or(of_router));
    }
    Outcome { copper: copper(&tidy, router.task), open, wanted: router.wanted, ..Outcome::default() }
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
    /// The small pad that it stands in. Then its hole has to be filled and capped, or it takes the solder.
    pub in_pad: Option<NodeId>,
}

/// Takes all tracks and vias off a board that are not locked. What they tell about widths and vias
/// between areas belongs into [`Wishes::before`].
pub fn strip(board: &mut Board) -> Result<Before, EditError> {
    let nodes = loose_copper(board);
    let before = Before::of(board, &nodes.iter().copied().collect());
    board.edit("Remove tracks", |e| e.delete(&nodes))?;
    Ok(before)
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
            // Older files cannot say it.
            const KNOWS_FILLED: u32 = 20250228;
            let filled = if v.in_pad.is_some() && e.board().version >= KNOWS_FILLED { " (capping yes) (filling yes)" } else { "" };
            let text = format!("(via (at {x} {y}) (size {size}) (drill {drill}) (layers \"F.Cu\" \"B.Cu\"){filled})");
            let node = e.add(&text)?;
            e.set_net(node, &names[v.net.0 as usize])?;
        }
        Ok(())
    }

    fn add(&mut self, p: &world::Piece, task: &Task) {
        let (a, b, width) = (p.a.round(), p.b.round(), (2.0 * p.half).round() as Nm);
        if p.drill > 0.0 {
            self.vias.push(NewVia { at: a, width, drill: p.drill.round() as Nm, net: NetId(p.net), in_pad: pad_around(task, p.net, p.a, 2.0 * p.half, p.drill) });
        } else if a != b {
            self.tracks.push(NewTrack { a, b, width, layer: task.layers[p.layers.trailing_zeros() as usize], net: NetId(p.net) });
        }
    }

    /// Millimetres of track.
    pub fn length(&self) -> f64 {
        self.tracks.iter().map(|t| t.a.distance(t.b)).sum::<f64>() / 1e6
    }
}

/// The small pad that a via stands in.
fn pad_around(task: &Task, net: u32, at: Vec2, width: f64, drill: f64) -> Option<NodeId> {
    let pins = task.nets[net as usize].pins.iter().map(|&p| &task.pins[p as usize]);
    pins.filter(|p| p.has_inside(at, ViaSize { width, drill })).find_map(|p| p.node)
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
        let in_pad = pad_around(task, v.net, v.at, 2.0 * v.half, v.drill);
        NewVia { at: v.at.round(), width: (2.0 * v.half).round() as Nm, drill: v.drill.round() as Nm, net: NetId(v.net), in_pad }
    });
    out.vias.extend(vias);
    out
}
