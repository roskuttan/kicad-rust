//! Leads the pads of a chip out: a short track and a via to the copper that fills a layer for
//! supplies, and for the rest a track to where there is room, on as many layers as it takes. All
//! of them look for their ways at once, so nobody closes the way of another.

mod board;
mod lattice;
mod mask;
mod solve;
mod words;

pub use words::Trouble;

use crate::chain::Chain;
use crate::item::{Item, Kinds, Layers, Net};
use crate::line::Line;
use crate::optimize::{Effort, Optimizer};
use crate::changes::{Changes, Copper};
use crate::places::Place;
use crate::router::Router;
use crate::seg::seg;
use crate::world::{NodeId, ROOT, Search};
use board::Chip;
use ecad_board::{Layer, NetId, ViaKind};
use ecad_geom::{Nm, Pt};
use solve::{Goal, Route, Solver, Way};
use std::time::{Duration, Instant};

/// How pads are led out. By default everything comes from the board.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Escape {
    /// Tracks only run on these layers. Else on all that are no planes.
    pub layers: Option<Vec<Layer>>,
    pub width: Option<Nm>,
    /// Diameter and drill.
    pub via: Option<(Nm, Nm)>,
    /// Vias may stand in small pads. The factory has to fill and cap them.
    pub vias_in_pads: bool,
    /// How far tracks go beyond the outermost pads.
    pub beyond: Option<Nm>,
}

/// What became of a pad.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Fate {
    /// A track leads out on this layer, up to this point.
    Out(Layer, Pt),
    /// A via leads to copper of the net that fills a layer.
    Down(Layer),
    /// It is joined to another pad of its net.
    Joined,
    /// It had a track or via before.
    Before,
    /// It has no net, or nothing else is on its net.
    Alone,
    Open(Why),
}

/// Why a pad could not be led out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// Even the smallest via that is allowed has no room beside the pad.
    NoVia,
    /// What was there before is in the way.
    Blocked,
    /// All ways are taken by others.
    Full,
}

/// Another way to lead the same pads out, which was tried and leaves fewer of them open.
#[derive(Clone, PartialEq, Debug)]
pub struct Idea {
    pub what: What,
    pub wish: Escape,
    /// So many stay open with it.
    pub open: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    ViasInPads,
    /// Sizes and layers that fit best, not those that were asked for.
    OwnVia,
    OwnWidth,
    AllLayers,
}

#[derive(Clone, Debug, Default)]
pub struct Escaped {
    pub pads: Vec<(Place, Fate)>,
    /// The width and the via that most nets have elsewhere on the board.
    pub usual: (Nm, (Nm, Nm)),
    /// The diameter of the largest via that has room beside the pads.
    pub room: Nm,
    /// The narrowest track and the smallest via that rules allow, for most nets.
    pub least: (Nm, (Nm, Nm)),
    /// Where tracks may run.
    pub layers: Vec<Layer>,
    /// The width of most tracks on the layer of the pads, and on the others.
    pub widths: [Nm; 2],
    /// Diameter and drill of most vias.
    pub via: (Nm, Nm),
    /// From one pad to the next.
    pub pitch: Nm,
    /// How many vias it took.
    pub vias: usize,
    /// How far tracks go beyond the outermost pads, and whether that is more than usual because
    /// some pads would have stayed open.
    pub reach: Nm,
    pub went_farther: bool,
    /// The distance that most of these nets keep.
    gap: Nm,
    /// Whether the user has chosen the width, and the via.
    is_wished: [bool; 2],
    /// How the board differs from what it was when the router was made.
    pub changes: Changes,
}

impl Escaped {
    pub fn open(&self) -> impl Iterator<Item = (Place, Why)> + '_ {
        self.pads.iter().filter_map(|(p, fate)| match fate {
            Fate::Open(why) => Some((*p, *why)),
            _ => None,
        })
    }
}

/// A pad to be led out.
#[derive(Clone, Debug)]
struct Ball {
    place: Place,
    net: Net,
    at: Pt,
    layer: i16,
}

/// Looks for what would help the pads that stay open: vias in pads, or what the user has chosen
/// left to the program. Each is tried on a router of its own. The best comes first.
pub fn ideas<'b>(
    new: impl Fn() -> Router<'b>,
    pads: &[Place],
    wish: &Escape,
    open: usize,
    patience: Duration,
) -> Vec<Idea> {
    let other = |what: What| {
        let mut wish = wish.clone();
        let is_new = match what {
            What::ViasInPads => !std::mem::replace(&mut wish.vias_in_pads, true),
            What::OwnVia => wish.via.take().is_some(),
            What::OwnWidth => wish.width.take().is_some(),
            What::AllLayers => wish.layers.take().is_some(),
        };
        is_new.then_some((what, wish))
    };
    let mut out = Vec::new();
    if open > 0 {
        // What costs nothing comes before what the factory wants more money for.
        for (what, wish) in [What::OwnVia, What::OwnWidth, What::AllLayers, What::ViasInPads].into_iter().filter_map(other) {
            let left = new().escape(pads, &wish, patience).open().count();
            if left < open {
                out.push(Idea { what, wish, open: left });
            }
        }
    }
    out.sort_by_key(|i| i.open);
    out
}

impl Router<'_> {
    /// Leads pads out, and keeps what came out. It takes no longer than about `patience`.
    pub fn escape(&mut self, pads: &[Place], wish: &Escape, patience: Duration) -> Escaped {
        self.cancel();
        let until = Instant::now() + patience;
        let mut wish = wish.clone();
        let openings = self.cover_openings(pads);
        let (mut best, mut node) = self.escape_once(pads, &wish, until);
        // Vias that find no room between the pads may find it farther out. One step is the room
        // that a row of them takes.
        let step = best.via.0 + best.gap;
        let is_free = wish.beyond.is_none();
        while is_free && best.open().next().is_some() && Instant::now() < until {
            wish.beyond = Some(best.reach + step);
            let (more, other) = self.escape_once(pads, &wish, until);
            let is_better = more.open().count() < best.open().count();
            let lost = if is_better { std::mem::replace(&mut node, other) } else { other };
            if let Some(lost) = lost {
                self.world.kill(lost);
            }
            if !is_better {
                break;
            }
            best = Escaped { went_farther: true, ..more };
        }
        if let Some(node) = node.filter(|_| !best.changes.is_empty()) {
            self.commit(node);
        }
        openings.into_iter().for_each(|o| self.world.remove(ROOT, o));
        self.cancel();
        best
    }

    fn escape_once(&mut self, pads: &[Place], wish: &Escape, until: Instant) -> (Escaped, Option<NodeId>) {
        let mut out = Escaped::default();
        let mut balls = Vec::new();
        for &place in pads {
            match self.ball(place) {
                Ok(ball) => balls.push(ball),
                Err(fate) => out.pads.push((place, fate)),
            }
        }
        if balls.is_empty() {
            return (out, None);
        }
        let chip = Chip::new(self, balls, wish);
        out.layers = chip.layers.iter().filter_map(|&l| self.layers.layer(l)).collect();
        (out.widths, out.via, out.pitch) = (chip.widths, chip.via, chip.pitch);
        (out.usual, out.room, out.least) = (chip.usual, chip.room, chip.least);
        (out.reach, out.gap) = (chip.reach, chip.gap);
        out.is_wished = [wish.width.is_some(), wish.via.is_some()];
        let mut solver = Solver::new(chip.field(self), &chip.jobs);
        solver.run(until);
        let node = self.lay(&chip, &mut solver);
        out.vias = solver.routes.iter().map(|r| r.vias().len()).sum();
        for i in 0..chip.jobs.len() {
            let job = &chip.jobs[i];
            let open = solver.routes[i].missing > 0 || solver.routes[i].ways.is_empty();
            let why = open.then(|| match solver.has_way_alone(i) {
                true => Why::Full,
                false if chip.has_via_room => Why::Blocked,
                false => Why::NoVia,
            });
            let ways = &solver.routes[i].ways;
            let mut is_first = true;
            for (n, &ball) in chip.balls_of[i].iter().enumerate() {
                let end = ways.get(n).and_then(|w| w.last());
                let layer = end.and_then(|&(_, l)| self.layers.layer(l as i16)).unwrap_or(Layer::F_CU);
                let fate = match (end, job.goal) {
                    (_, Goal::Net) if ways.len() < 2 => Fate::Alone,
                    (None, _) => Fate::Open(why.unwrap_or(Why::Full)),
                    (_, Goal::Fill) => Fate::Down(layer),
                    (Some(&(at, _)), Goal::Out) if is_first => Fate::Out(layer, chip.lattice.on_board(at)),
                    _ => Fate::Joined,
                };
                is_first &= end.is_none();
                out.pads.push((chip.balls[ball].place, fate));
            }
        }
        drop(solver);
        self.world.remove_doubles(node);
        out.changes = self.changes_at(node);
        for a in &mut out.changes.added {
            if let Copper::Via(v) = &a.copper {
                a.is_filled = chip.is_in_small_pad(self, v.position, v.size_on(v.top), v.drill);
            }
        }
        out.pads.sort_by_key(|(p, _)| pads.iter().position(|o| o == p));
        (out, Some(node))
    }

    /// A pad that needs a way out, or why it does not.
    fn ball(&self, place: Place) -> Result<Ball, Fate> {
        let Some(&id) = self.items_of(&[place]).first() else { return Err(Fate::Alone) };
        let item = self.world.item(id);
        // Not connected is a net of its own here, but none that joins anything.
        let is_connected = item.net.code().is_some_and(|c| c != 0);
        if !is_connected || item.traits.free_pad || !item.routable {
            return Err(Fate::Alone);
        }
        // One with a hole is on all layers already.
        if item.layers.is_several() || self.has_track(item) {
            return Err(Fate::Before);
        }
        Ok(Ball { place, net: item.net, at: item.pos, layer: item.layers.start })
    }

    /// Whether a track or via of its net touches a pad. It may end anywhere in it.
    fn has_track(&self, pad: &Item) -> bool {
        let layer = pad.layers.start;
        let (shape, bounds) = (pad.shape_on(layer), pad.shape.bounds());
        self.world.placed().filter(|id| !id.is_hole()).map(|id| self.world.item(id)).any(|item| {
            let is_copper = item.is_track() || item.via.is_some();
            let is_near = is_copper && item.net == pad.net && !item.traits.is_virtual && item.layers.has(layer);
            is_near && item.shape.bounds().touches(&bounds) && item.shape_on(layer).touches(shape, 0)
        })
    }

    /// Puts all ways on a branch. What the board does not allow after all looks for another way.
    fn lay(&mut self, chip: &Chip, solver: &mut Solver) -> NodeId {
        const TRIES: usize = 8;
        for attempt in 0..=TRIES {
            let node = self.world.branch(ROOT);
            let mut lines = Vec::new();
            for (i, route) in solver.routes.iter().enumerate() {
                lines.push(self.lay_route(node, chip, i, route));
            }
            let mut bad = Vec::new();
            for (i, route) in solver.routes.iter().enumerate() {
                let (steps, vias) = self.clashes_of(node, chip, solver, i, route);
                if !steps.is_empty() || !vias.is_empty() {
                    bad.push((i, steps, vias));
                }
            }
            if bad.is_empty() {
                self.tidy_ways(node, lines.into_iter().flatten().collect());
                return node;
            }
            self.world.kill(node);
            for (i, steps, vias) in bad {
                solver.forbid(i, &steps, &vias);
                solver.take_up(i);
                if attempt + 1 < TRIES {
                    solver.lead_strictly(i);
                } else {
                    solver.give_up(i);
                }
            }
        }
        self.world.branch(ROOT)
    }

    /// The pieces of a way on one layer each, and its vias.
    fn pieces(chip: &Chip, i: usize, n: usize, way: &Way) -> Vec<(i16, Vec<Pt>)> {
        let mut out: Vec<(i16, Vec<Pt>)> = Vec::new();
        for (k, &(at, layer)) in way.iter().enumerate() {
            let here = if k == 0 {
                chip.balls[chip.balls_of[i][n]].at
            } else {
                chip.lattice.on_board(at)
            };
            match out.last_mut() {
                Some((l, points)) if *l == layer as i16 => points.push(here),
                _ => out.push((layer as i16, vec![here])),
            }
        }
        out
    }

    fn lay_route(&mut self, node: NodeId, chip: &Chip, i: usize, route: &Route) -> Vec<Line> {
        let mut lines = Vec::new();
        let kind = &chip.kinds[chip.jobs[i].kind];
        let net = Net::new(chip.jobs[i].net);
        for v in route.vias() {
            self.world.add(node, chip.via_item(kind, net, chip.lattice.on_board(v)));
        }
        for (n, way) in route.ways.iter().enumerate() {
            for (layer, points) in Self::pieces(chip, i, n, way) {
                let mut chain = Chain::default();
                points.into_iter().for_each(|p| chain.push(p));
                if chain.sides() == 0 {
                    continue;
                }
                let chain = chain.tidied();
                let layers = Layers::one(layer);
                let mut line = Line { chain, width: kind.widths[layer as usize], net, layers, ..Line::default() };
                self.world.add_line(node, &mut line, false);
                lines.push(line);
            }
        }
        lines
    }

    /// The steps and vias of a route that are too close to something.
    fn clashes_of(&self, node: NodeId, chip: &Chip, solver: &Solver, i: usize, route: &Route) -> (Vec<u32>, Vec<usize>) {
        let kind = &chip.kinds[chip.jobs[i].kind];
        let net = Net::new(chip.jobs[i].net);
        let is_bad = |item: &Item| !self.world.hits(node, &item.into(), &Search::any(Kinds::ANY)).is_empty();
        let mut vias = route.vias();
        vias.retain(|&v| is_bad(&chip.via_item(kind, net, chip.lattice.on_board(v))));
        let places = chip.lattice.len();
        let mut steps = solver.steps_of(route);
        steps.retain(|&s| {
            let s = s as usize;
            let (layer, at) = (s / solve::DIRS / places, s / solve::DIRS % places);
            let Some(next) = chip.lattice.next(at, s % solve::DIRS) else { return false };
            let line = seg(chip.lattice.on_board(at), chip.lattice.on_board(next));
            is_bad(&Item::segment(line, kind.widths[layer], net, layer as i16))
        });
        (steps, vias)
    }

    /// Cuts corners where there is room.
    fn tidy_ways(&mut self, node: NodeId, mut lines: Vec<Line>) {
        let effort = Effort {
            merge: true,
            merge_obtuse: true,
            merge_in_line: true,
            corners: self.settings.corners,
            ..Effort::default()
        };
        // The second time what made way for others can use it.
        for _ in 0..2 {
            for line in &mut lines {
                let mut new = line.clone();
                self.world.remove_line(node, line);
                line.links.clear();
                let better = Optimizer::new(&self.world, node, effort).run(&mut new);
                new.links.clear();
                if better && new.chain.length() <= line.chain.length() && !self.world.is_blocked(node, &new) {
                    *line = new;
                }
                self.world.add_line(node, line, false);
            }
        }
    }
}

impl Chip {
    fn via_item(&self, kind: &solve::Kind, net: Net, at: Pt) -> Item {
        Item::via(at, self.all, kind.via, kind.drill, net, ViaKind::Through)
    }
}

/// The number of a net on the board.
fn code(net: Net) -> u32 {
    net.code().unwrap_or(NetId::NONE.0)
}
