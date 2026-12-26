//! Lays several tracks side by side, from pads, vias or tracks to the mouse.
//!
//! They are led as one wide line, as a pair is. Before it and after it they fan out: see `fan.rs`.
//! They are laid anew from their start for each move.

use crate::chain::Chain;
use crate::dir::{CornerMode, Dir};
use crate::fan::{End, Fan, Lanes, fans};
use crate::item::{Item, Kinds, Layers, Net, Origin, Thing};
use crate::lay::Lay;
use crate::line::Line;
use crate::maze::{Fineness, Maze, Port};
use crate::optimize::{Effort, Optimizer};
use crate::places::Place;
use crate::seg::{distance, distance_sq, halved};
use crate::settings::{Mode, Settings, Sizes};
use crate::shove::{Outcome, Policy, Shove};
use crate::together::{Tie, Together, are_apart};
use crate::wide::{beside, fits};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_geom::{Nm, Pt, Rect, Vec2, pt};
use ecad_poly::resized;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Lines may come this much closer than they should, because corners are rounded to whole numbers.
const ROUNDING: Nm = 20;
/// The steps of the search are not finer than this part of the distance between two lines.
const FINE: Nm = 4;
/// How many steps a side of the grid may have.
const MOST: Nm = 200;
/// So often it looks for another way if the lines get in their own way.
const TRIES: usize = 3;

/// How long it may look for ways that take many corners. The user waits for each only once.
const PATIENCE: Duration = Duration::from_millis(400);

/// How far apart the lines are, from middle to middle.
#[derive(Clone, Debug, Default)]
struct Apart {
    count: usize,
    all: Vec<Nm>,
}

impl Lanes for Apart {
    fn apart(&self, a: usize, b: usize) -> f64 {
        f64::from(self.all[a * self.count + b])
    }
}

/// How things were before a click.
#[derive(Clone, Debug)]
struct Fixed {
    from: Vec<End>,
    items: Vec<Item>,
    layer: i16,
    is_chained: bool,
    base: NodeId,
}

/// A fan, and where the wide line can start after it.
#[derive(Clone, Debug)]
struct Exit {
    fan: Fan,
    from: Pt,
    cost: i64,
    /// Far enough after the fan for a turn right at the start.
    can_turn: bool,
}

/// What was found for one move.
#[derive(Clone, Debug, Default)]
struct Trace {
    chains: Vec<Chain>,
    vias: Option<Vec<Item>>,
    /// What the lines end at, if they got there.
    target: Option<Vec<ItemId>>,
}

impl Trace {
    fn length(&self) -> i64 {
        self.chains.iter().map(Chain::length).sum()
    }

    fn left(&self, to: Pt) -> i64 {
        let last = self.chains.iter().map(|c| c.last().vec());
        let sum = last.fold(Vec2 { x: 0.0, y: 0.0 }, |a, b| a + b);
        distance(sum.scaled(1.0 / self.chains.len().max(1) as f64).round(), to) as i64
    }
}

/// What is gone around: these kinds, and own tracks and vias or not.
type Around = (u8, bool);

/// What takes long to find, and stays the same while only the pointer moves. The keys tell what is
/// gone around.
#[derive(Debug, Default)]
struct Known {
    /// Ways into lanes that take more than a few corners, by the direction of the lanes.
    gathered: HashMap<(Around, Dir), Option<Exit>>,
    /// Ways of each line for itself to these things.
    single: HashMap<(Around, Vec<ItemId>), Option<Vec<Chain>>>,
}

#[derive(Debug)]
pub struct BusPlacer {
    settings: Settings,
    sizes: Sizes,
    nets: Vec<Net>,
    /// Whose looks the tracks take over.
    sources: Vec<Option<Origin>>,
    /// Between the outlines of any two lines.
    gaps: Vec<Nm>,
    apart: Apart,
    layer: i16,
    from: Vec<End>,
    items: Vec<Item>,
    trace: Trace,
    /// Nothing is in the way of the trace.
    is_free: bool,
    /// The own tracks and vias are in the way too.
    keeps_off_own: bool,
    /// The last one that was free.
    good: Option<Trace>,
    end: Pt,
    /// Nothing is pushed yet on this branch.
    base: NodeId,
    node: NodeId,
    /// The branch with what belongs to the last move.
    last: Option<NodeId>,
    shove: Shove,
    /// What each number that things have from the board stands for.
    places: Arc<[Place]>,
    fixed: Vec<Fixed>,
    with_via: bool,
    is_done: bool,
    is_chained: bool,
    known: RefCell<Known>,
}

impl BusPlacer {
    /// `gaps` has the distance between each two lines, one row after the other.
    pub fn new(
        world: &mut World,
        settings: Settings,
        sizes: Sizes,
        gaps: Vec<Nm>,
        starts: &[(Pt, ItemId)],
        layer: i16,
        places: Arc<[Place]>,
    ) -> BusPlacer {
        world.square_hulls = false;
        world.kill_children(ROOT);
        let base = world.branch(ROOT);
        let from = starts.iter().map(|&(at, id)| end_at(world, base, at, id, layer)).collect();
        for &(at, id) in starts {
            world.split_track(base, id, at);
        }
        let items: Vec<Item> = starts.iter().map(|s| world.item(s.1).clone()).collect();
        let nets: Vec<Net> = items.iter().map(|i| i.net).collect();
        let source = |i: &Item| i.parent.or(i.source).filter(|_| i.is_track());
        let mut placer = BusPlacer {
            settings,
            sizes,
            shove: new_shove(base, &nets),
            nets,
            sources: items.iter().map(source).collect(),
            gaps,
            apart: Apart::default(),
            layer,
            end: middle_of(starts.iter().map(|s| s.0)),
            from,
            items,
            trace: Trace::default(),
            is_free: false,
            keeps_off_own: false,
            good: None,
            base,
            node: base,
            last: None,
            places,
            fixed: Vec::new(),
            with_via: false,
            is_done: false,
            is_chained: false,
            known: RefCell::default(),
        };
        placer.measure();
        placer
    }

    fn measure(&mut self) {
        self.known.take();
        let all = self.gaps.iter().map(|gap| gap + self.sizes.width).collect();
        self.apart = Apart { count: self.nets.len(), all };
    }

    /// Starts over from the last click.
    fn restart(&mut self, world: &mut World) {
        world.kill_children(self.base);
        self.node = self.base;
        self.last = None;
        let view = self.shove.view;
        self.shove = new_shove(self.base, &self.nets);
        self.shove.view = view;
        self.known.take();
        self.is_free = false;
        self.good = None;
        self.trace = Trace::default();
    }

    fn new_via(&self, i: usize, at: Pt) -> Item {
        let s = &self.sizes;
        Item::via(at, s.via_layers, s.via_diameter, s.via_drill, self.nets[i], s.via_kind)
    }

    fn line(&self, i: usize, chain: Chain) -> Line {
        Line {
            chain,
            net: self.nets[i],
            source: self.sources[i],
            width: self.sizes.width,
            layers: Layers::one(self.layer),
            rank: -1,
            ..Line::default()
        }
    }

    fn lines_of(&self, trace: &Trace) -> Vec<Line> {
        let line = |(i, chain): (usize, &Chain)| {
            let mut line = self.line(i, chain.clone());
            if let Some(vias) = &trace.vias {
                line.append_via(&vias[i]);
            }
            line
        };
        trace.chains.iter().enumerate().map(line).collect()
    }

    fn has_trace(&self) -> bool {
        !self.trace.chains.is_empty()
    }

    // Finding a way

    /// Whether a thing counts if the lines go around these kinds. The pads of all nets do. Own
    /// tracks and vias may be loops that go away, so they only do after they turned out to stay.
    fn counts(&self, thing: &Thing, kinds: Kinds) -> bool {
        if self.nets.contains(&thing.net()) {
            let is_pad = thing.kind() == Kinds::SOLID;
            return (is_pad || self.keeps_off_own) && kinds != Kinds::NONE;
        }
        thing.kind().any_of(kinds)
    }

    /// The things at the end of a net near `to`, one for each line, if the pointer is on one.
    fn targets(&self, world: &World, to: Pt, target: ItemId) -> Option<Vec<(End, ItemId)>> {
        const FAR: i64 = 10_000_000;
        let target = world.shown(self.node, target, to)?;
        let own = world.item(target);
        if !own.layers.has(self.layer) || !self.nets.contains(&own.net) {
            return None;
        }
        let part = |id: ItemId| match self.places[world.item(id).parent? as usize] {
            Place::Pad(f, _) => Some(f),
            _ => None,
        };
        let own_part = part(target);
        let find = |(i, &net): (usize, &Net)| {
            if net == own.net {
                let is_other = to != self.from[i].at;
                return is_other.then_some((to, target));
            }
            let kinds = Kinds::SOLID.or(Kinds::VIA).or(Kinds::TRACK);
            let all = world.in_net(self.node, net, kinds).into_iter();
            let all = all.filter(|&id| world.item(id).layers.has(self.layer));
            let ends = all.filter_map(|id| Some((world.loose_end(self.node, world.item(id))?, id)));
            let ends = ends.filter(|e| e.0 != self.from[i].at);
            // The pads of the same part come first, however far they are.
            let is_same = |id: ItemId| own_part.is_some() && part(id) == own_part;
            let ends = ends.filter(|e| is_same(e.1) || distance_sq(e.0, to) <= FAR * FAR);
            ends.min_by_key(|e| (!is_same(e.1), world.kind(e.1) != own.kind, distance_sq(e.0, to)))
        };
        let found: Option<Vec<(Pt, ItemId)>> = self.nets.iter().enumerate().map(find).collect();
        let end = |(at, id)| (end_at(world, self.node, at, id, self.layer), id);
        Some(found?.into_iter().map(end).collect())
    }

    /// Looks for a way around things of these kinds.
    fn find(&self, world: &World, kinds: Kinds, to: Pt, goal: &Goal, until: Instant) -> Found {
        let counts = |_: ItemId, t: &Thing| self.counts(t, kinds);
        let samples: Vec<Item> =
            (0..self.nets.len()).map(|i| self.line(i, Chain::default()).as_item()).collect();
        // The wide line has no net, but each of the lines in it has one.
        let clearance = |thing: &Thing, _: &Thing| {
            let search = Search { with_epsilon: false, ..Search::default() };
            samples.iter().map(|s| world.clearance(thing, &s.into(), &search)).max()
        };
        let kinds = (kinds.bits(), self.keeps_off_own);
        Way { bus: self, world, kinds, until, counts: &counts, clearance: &clearance }
            .route(to, goal)
    }

    /// Whether one of the lines is too close to a track or via of another one, after loops are
    /// removed.
    fn meets_own(&self, world: &World) -> bool {
        let is_own = |_: ItemId, t: &Thing| self.nets.contains(&t.net());
        let search = Search { filter: Some(&is_own), ..Search::any(Kinds::ANY) };
        let (node, lines) = (self.node(), self.lines_of(&self.trace));
        lines.iter().any(|line| world.line_hit(node, line, &search).is_some())
    }

    /// Pushes everything out of the way of the trace.
    fn push(&mut self, world: &mut World) -> bool {
        let lines = self.lines_of(&self.trace);
        self.shove.clear_heads();
        for line in &lines {
            self.shove.add_head(world, line, Policy::default());
        }
        let outcome = self.shove.run(world, &self.settings);
        self.node = self.shove.current();
        // Own things are looked at later, when loops are gone.
        let is_other = |_: ItemId, t: &Thing| !self.nets.contains(&t.net());
        let search = Search { filter: Some(&is_other), ..Search::any(Kinds::ANY) };
        // Lines that are pushed themselves would not be side by side any more.
        outcome == Outcome::Done
            && !(0..lines.len()).any(|i| self.shove.is_head_changed(i))
            && !lines.iter().any(|line| world.line_hit(self.node, line, &search).is_some())
    }

    /// Finds a way to a point. If there is none, the best part of one. True if it gets there.
    fn go(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        self.rest(world);
        if self.settings.mode == Mode::Shove {
            self.node = self.shove.current();
        }
        self.trace = Trace::default();
        self.is_free = false;
        let targets = target.filter(|_| !self.with_via);
        let targets = targets.and_then(|t| self.targets(world, to, t));
        let goal = match targets {
            Some(all) => Goal::Things(all),
            None if self.with_via => Goal::Vias,
            None => Goal::Point,
        };
        let is_push = self.settings.mode == Mode::Shove;
        let kinds = match self.settings.mode {
            Mode::MarkObstacles => vec![Kinds::NONE],
            Mode::WalkAround => vec![Kinds::ANY],
            // What can't be pushed far enough is something to go around.
            Mode::Shove => vec![Kinds::SOLID, Kinds::ANY],
        };
        let mut part: Option<Trace> = None;
        let until = Instant::now() + PATIENCE;
        for kinds in kinds {
            let found = self.find(world, kinds, to, &goal, until);
            if let Some(whole) = found.whole {
                self.trace = whole;
                self.is_free = !is_push || self.push(world);
                if self.is_free {
                    self.clean_up(world);
                    return true;
                }
            }
            part = part.into_iter().chain(found.part).min_by_key(|t| t.left(to));
        }
        // As far as possible, or back to the last one that was free if that one gets nearer.
        // People then see how far it gets, and can go on from there.
        let mut all: Vec<Trace> = part.into_iter().chain(self.good.clone()).collect();
        all.sort_by_key(|t| t.left(to));
        for trace in all {
            let is_usable = trace.vias.is_some() == self.with_via;
            self.trace = trace;
            self.is_free = is_usable && (!is_push || self.push(world));
            if self.is_free {
                break;
            }
        }
        self.clean_up(world);
        false
    }

    /// Makes the branch that belongs to the move, without the loops that the lines make.
    fn clean_up(&mut self, world: &mut World) {
        let last = world.branch(self.node);
        self.last = Some(last);
        let Some(target) = &self.trace.target else { return };
        for (&id, chain) in target.iter().zip(&self.trace.chains) {
            if world.exists(id) && world.item(id).is_track() {
                world.split_track(last, id, chain.last());
            }
        }
        if self.settings.remove_loops {
            self.lines_of(&self.trace).iter().for_each(|line| world.remove_loops(last, line));
        }
    }

    fn rest(&mut self, world: &mut World) {
        if let Some(last) = self.last.take().filter(|&l| world.is_alive(l)) {
            world.kill(last);
        }
    }
}

/// Where the lines go.
enum Goal {
    /// The pointer, side by side in any direction.
    Point,
    /// Vias, one for each line, as near to the pointer as they fit.
    Vias,
    Things(Vec<(End, ItemId)>),
}

#[derive(Default)]
struct Found {
    whole: Option<Trace>,
    /// If there is no whole one, what gets nearest.
    part: Option<Trace>,
}

/// Looks for the way of one move.
struct Way<'a> {
    bus: &'a BusPlacer,
    world: &'a World<'a>,
    /// What it goes around, as a key.
    kinds: Around,
    /// When to give up looking for ways that take long.
    until: Instant,
    /// Tells what to go around.
    counts: crate::world::Filter<'a>,
    /// How far the wide line stays away from things.
    clearance: crate::world::Override<'a>,
}

impl Way<'_> {
    fn route(&self, to: Pt, goal: &Goal) -> Found {
        /// So many places for vias are tried if there is no way to the nearest ones.
        const PLACES: usize = 4;
        let bus = self.bus;
        let mut out = Found::default();
        let mut starts = self.exits(&bus.from, &[]);
        if starts.is_empty() {
            let ahead = Dir::of(to - middle_of(bus.from.iter().map(|e| e.at)));
            // Lanes on a slant would not lie on the grid that the ways are found on.
            let dirs = [ahead, ahead.left(), ahead.right()].into_iter();
            let mut dirs = dirs.filter(|d| d.is_some() && !d.is_diagonal());
            starts.extend(dirs.find_map(|dir| self.gathered(dir)));
        }
        match goal {
            Goal::Things(all) if starts.is_empty() => {
                out.whole = self.straight(all).or_else(|| self.singly(all));
                return out;
            }
            Goal::Point if starts.is_empty() => out.whole = self.comb(to),
            _ if starts.is_empty() => return out,
            Goal::Point => {
                self.connect(&starts, None, to, &mut out);
                // Close to where they start there is no room to come together. A long way round
                // to the pointer is not what anyone wants then.
                let ahead = i64::from(distance(middle_of(bus.from.iter().map(|e| e.at)), to));
                let most = (2 * ahead + 2 * i64::from(self.wide().width)) * bus.nets.len() as i64;
                if out.whole.as_ref().is_none_or(|t| t.length() > most) {
                    out.whole = self.comb(to).or(out.whole);
                }
            }
            Goal::Things(all) => {
                let ends: Vec<End> = all.iter().map(|e| e.0.clone()).collect();
                self.connect(&starts, Some((&self.exits(&ends, &[]), None)), to, &mut out);
                match &mut out.whole {
                    Some(whole) => whole.target = Some(all.iter().map(|e| e.1).collect()),
                    None => out.whole = self.singly(all),
                }
                let straight = self.straight(all);
                out.whole = straight.into_iter().chain(out.whole).min_by_key(Trace::length);
            }
            Goal::Vias => {
                let mut orders: Vec<&[usize]> = starts.iter().map(|e| &e.fan.order[..]).collect();
                orders.sort_unstable();
                orders.dedup();
                for (places, exits) in self.places_for_vias(to, &orders).take(PLACES) {
                    self.connect(&starts, Some((&exits, Some(&places))), to, &mut out);
                    if out.whole.is_some() {
                        break;
                    }
                }
            }
        }
        out
    }

    /// All lines straight on, as far as the pointer is.
    fn comb(&self, to: Pt) -> Option<Trace> {
        let bus = self.bus;
        let off = to - middle_of(bus.from.iter().map(|e| e.at));
        let is_level = off.x.abs() > off.y.abs();
        let dir = if is_level { Dir::of(pt(off.x, 0)) } else { Dir::of(pt(0, off.y)) };
        let way = |e: &End| {
            let last = if is_level { pt(to.x, e.at.y) } else { pt(e.at.x, to.y) };
            let goes_on = e.dir == Dir::NONE || [e.dir, e.dir.left(), e.dir.right()].contains(&dir);
            let is_ahead = last != e.at && Dir::of(last - e.at) == dir;
            (goes_on && is_ahead).then(|| [e.at, last].into_iter().collect())
        };
        let chains: Vec<Chain> = bus.from.iter().map(way).collect::<Option<_>>()?;
        self.is_sound(&chains).then_some(Trace { chains, ..Trace::default() })
    }

    /// The ways to things there with one corner at most, if none is in the way of another. Between
    /// two rows that are alike this is better than lanes that are closer together.
    fn straight(&self, all: &[(End, ItemId)]) -> Option<Trace> {
        let bus = self.bus;
        let trace = |diagonal: bool| {
            let way = |(a, b): (&End, &(End, ItemId))| {
                Dir::NONE.trace(a.at, b.0.at, diagonal, bus.settings.corners)
            };
            let chains: Vec<Chain> = bus.from.iter().zip(all).map(way).collect();
            // A track goes on from its end without a sharp corner.
            let goes_on = |(a, c): (&End, &Chain)| {
                let first =
                    c.points().first().zip(c.points().get(1)).map(|(&p, &q)| Dir::between(p, q));
                a.dir == Dir::NONE
                    || [a.dir, a.dir.left(), a.dir.right()].map(Some).contains(&first)
            };
            let is_good = bus.from.iter().zip(&chains).all(goes_on) && self.is_sound(&chains);
            let target = Some(all.iter().map(|e| e.1).collect());
            is_good.then_some(Trace { chains, vias: None, target })
        };
        [false, true].into_iter().filter_map(trace).min_by_key(Trace::length)
    }

    /// The ways of all lines to things there, each for itself.
    fn singly(&self, all: &[(End, ItemId)]) -> Option<Trace> {
        let bus = self.bus;
        let target: Vec<ItemId> = all.iter().map(|e| e.1).collect();
        let key = (self.kinds, target.clone());
        let known = bus.known.borrow().single.get(&key).cloned();
        let chains = known.unwrap_or_else(|| {
            let port = |e: &End| vec![Port { at: e.at, dir: e.dir, cost: 0 }];
            let ports: Vec<[Vec<Port>; 2]> =
                bus.from.iter().zip(all).map(|(a, b)| [port(a), port(&b.0)]).collect();
            let found = self.together(&ports).map(|all| all.into_iter().map(|t| t.chain).collect());
            bus.known.borrow_mut().single.insert(key, found.clone());
            found
        })?;
        let trace = Trace { chains, vias: None, target: Some(target) };
        self.is_sound(&trace.chains).then_some(trace)
    }

    fn together(&self, ports: &[[Vec<Port>; 2]]) -> Option<Vec<Tie>> {
        let bus = self.bus;
        let lines: Vec<Line> = (0..bus.nets.len()).map(|i| bus.line(i, Chain::default())).collect();
        let pitch = bus.apart.all.iter().copied().max()?;
        let node = bus.node;
        Together {
            world: self.world,
            node,
            filter: self.counts,
            lines: &lines,
            pitch,
            until: self.until,
        }
        .find(ports)
    }

    /// A way into lanes in this direction for ends that lie in no order, such as the pins of a
    /// connector with several rows. Each line gets the lane that it comes to best.
    fn gathered(&self, dir: Dir) -> Option<Exit> {
        /// So many places for the lanes are tried.
        const PLACES: usize = 3;
        let bus = self.bus;
        let key = (self.kinds, dir);
        if let Some(known) = bus.known.borrow().gathered.get(&key) {
            return known.clone();
        }
        let count = bus.from.len();
        let pitch = f64::from(bus.apart.all.iter().copied().max()?);
        let line = self.wide();
        let along = dir.vector().vec();
        let along = along.scaled(1.0 / along.length());
        let across = Vec2 { x: -along.y, y: along.x };
        let middle = middle_of(bus.from.iter().map(|e| e.at)).vec();
        let half = f64::from(line.width) / 2.0;
        let first = bus.from.iter().map(|e| along.dot(e.at.vec() - middle));
        let first = first.fold(0.0, f64::max) + half;
        let places = (0..12).flat_map(|n| [0.0, 1.0, -1.0].map(|side| (n, side)));
        let places = places.map(|(n, side)| {
            let on = first + f64::from(n) * half / 2.0;
            // On the grid, which starts at the first line.
            let first_lane = side * half - (count - 1) as f64 / 2.0 * pitch;
            let grid = pitch / f64::from(Together::FINE);
            let off = across.dot(bus.from[0].at.vec() - middle) - first_lane;
            let off = side * half + off - (off / grid).round() * grid;
            (middle + along.scaled(on) + across.scaled(off)).round()
        });
        let is_open = |at: &Pt| {
            let ahead = *at + along.scaled(pitch).round();
            self.is_wide_free(&line.along([*at, ahead].into_iter().collect()))
        };
        let exit = |at: Pt| {
            let lane = |k: usize| {
                let off = (k as f64 - (count - 1) as f64 / 2.0) * pitch;
                (at.vec() + across.scaled(off)).round()
            };
            // Straight into the lanes, so the way out of them is against that.
            let port = |k: usize| Port { at: lane(k), dir: dir.opposite(), cost: 0 };
            let lanes: Vec<Port> = (0..count).map(port).collect();
            let start = |e: &End| [vec![Port { at: e.at, dir: e.dir, cost: 0 }], lanes.clone()];
            let ports: Vec<_> = bus.from.iter().map(start).collect();
            let ties = self.together(&ports)?;
            let mut order: Vec<usize> = (0..count).collect();
            order.sort_by_key(|&i| ties[i].end);
            // The lanes were as far apart as any two lines need.
            let offsets = bus.apart.offsets(&order);
            let is_even = order.iter().zip(offsets).all(|(&i, off)| {
                let here = (at.vec() + across.scaled(off)).round();
                distance(here, lane(ties[i].end)) <= 2
            });
            let cost = ties.iter().map(|t| t.chain.length()).sum::<i64>() / count as i64;
            let ways = ties.iter().map(|t| t.chain.points().to_vec()).collect();
            is_even.then_some(Exit {
                fan: Fan { order, ways, middle: at, dir, cost },
                from: at,
                cost,
                can_turn: false,
            })
        };
        let found = places.filter(is_open).take(PLACES).find_map(exit);
        bus.known.borrow_mut().gathered.insert(key, found.clone());
        found
    }

    /// All ways into lanes that nothing is in the way of. One for each direction and order.
    /// `vias` are at these ends and not on the board yet, if there are any.
    fn exits(&self, ends: &[End], vias: &[Item]) -> Vec<Exit> {
        let mut out: Vec<Exit> = Vec::new();
        for dir in Dir::all() {
            let near = [dir, dir.left(), dir.right(), dir.left().left(), dir.right().right()];
            for first in near {
                let mut all = fans(ends, first, dir, &self.bus.apart);
                let is_clear = |fan: &Fan| {
                    let chain = |way: &Vec<Pt>| way.iter().copied().collect();
                    vias.is_empty()
                        || self.pass(&fan.ways.iter().map(chain).collect::<Vec<_>>(), vias)
                };
                let found = all.find_map(|fan| self.exit(Some(fan).filter(is_clear)?));
                let Some(found) = found else { continue };
                for exit in found.into_iter().flatten() {
                    let kind = |e: &Exit| (e.fan.dir, e.can_turn);
                    let is_same =
                        |e: &&mut Exit| kind(e) == kind(&exit) && e.fan.order == exit.fan.order;
                    match out.iter_mut().find(is_same) {
                        Some(old) if old.cost <= exit.cost => {}
                        Some(old) => *old = exit,
                        None => out.push(exit),
                    }
                }
            }
        }
        out
    }

    /// Where the wide line can start after a fan. Its end is round, so it may touch something
    /// beside the lines that they pass. Then they go straight on for longer first.
    ///
    /// Lines on the inside of a turn by 45 degrees turn earlier than the middle, by a fifth of the
    /// width at most. So there is one more start that is as far on, if there is room for it.
    fn exit(&self, fan: Fan) -> Option<[Option<Exit>; 2]> {
        /// In steps of an eighth of the width.
        const TURN: Nm = 2;
        let bus = self.bus;
        let is_open =
            |(i, way): (usize, &Vec<Pt>)| self.is_free(&bus.line(i, way.iter().copied().collect()));
        if !fan.ways.iter().enumerate().all(is_open) {
            return None;
        }
        let line = self.wide();
        let step = (line.width / 8).max(1);
        let place = |n: Nm| fan.middle + resized(fan.dir.vector(), step * n);
        let exit = |first: Nm| {
            let mut steps = first..=8;
            let n = steps.find(|&n| {
                let at = place(n);
                self.is_wide_free(&line.along([at, at + pt(1, 0)].into_iter().collect()))
            })?;
            let from = place(n);
            let ahead = from - fan.middle;
            let is_straight_free = fan.ways.iter().enumerate().all(|(i, way)| {
                let at = way[way.len() - 1];
                self.is_free(&bus.line(i, [at, at + ahead].into_iter().collect()))
            });
            let cost = fan.cost + distance(from, fan.middle) as i64;
            is_straight_free.then(|| Exit { fan: fan.clone(), from, cost, can_turn: n >= TURN })
        };
        let mut first = exit(0)?;
        let second = if first.can_turn { None } else { exit(TURN) };
        // The one that can turn is as good if the way goes straight on, so it comes first.
        first.cost += if second.is_some() { i64::from(line.width) } else { 0 };
        Some([Some(first), second])
    }

    /// Rows of vias around a point, the nearest first, with the ways out of them for lines in any
    /// of these orders.
    fn places_for_vias(
        &self,
        to: Pt,
        orders: &[&[usize]],
    ) -> impl Iterator<Item = (Vec<Item>, Vec<Exit>)> {
        const RINGS: i32 = 12;
        let bus = self.bus;
        let s = &bus.sizes;
        // In a slanted row, the line of the one before passes at the side.
        let pitch = s.via_diameter + s.via_gap;
        let widest = bus.gaps.iter().copied().max().unwrap_or(0);
        let slant = f64::from((s.via_diameter + s.width) / 2 + widest) * std::f64::consts::SQRT_2;
        let slant = pitch.max(slant.ceil() as Nm + ROUNDING);
        let places = (0..=RINGS).flat_map(move |ring| {
            let count = if ring == 0 { 1 } else { 8 * ring.min(2) };
            (0..count).map(move |i| {
                let (y, x) = (f64::from(i) / f64::from(count) * std::f64::consts::TAU).sin_cos();
                let off = f64::from(pitch) / 2.0 * f64::from(ring);
                to + Vec2 { x: x * off, y: y * off }.round()
            })
        });
        places.filter_map(move |middle| {
            let mut exits = Vec::new();
            let mut vias = Vec::new();
            for row in Dir::all().take(4) {
                for order in orders {
                    let both = [order.to_vec(), order.iter().rev().copied().collect::<Vec<_>>()];
                    for order in both {
                        let (n, v) = (order.len() as i32, row.vector().vec());
                        let pitch = if row.is_diagonal() { slant } else { pitch };
                        let mut ends = vec![End::free(middle, 0); order.len()];
                        for (k, &i) in order.iter().enumerate() {
                            let off = f64::from(2 * k as i32 - n + 1) / 2.0 * f64::from(pitch);
                            let at = middle + v.scaled(off / v.length()).round();
                            ends[i] = End::free(at, s.via_diameter / 2);
                        }
                        let all: Vec<Item> =
                            ends.iter().enumerate().map(|(i, e)| bus.new_via(i, e.at)).collect();
                        if !all.iter().all(|via| self.has_room(via)) {
                            continue;
                        }
                        for exit in self.exits(&ends, &all) {
                            vias.push(all.clone());
                            exits.push(exit);
                        }
                    }
                }
            }
            (!exits.is_empty()).then(|| (vias.concat(), exits))
        })
    }

    /// Finds the best way from one of the exits to one of others, or to a point. For vias, there is
    /// a row of them for each of the others.
    fn connect(
        &self,
        starts: &[Exit],
        ends: Option<(&[Exit], Option<&[Item]>)>,
        to: Pt,
        out: &mut Found,
    ) {
        let bus = self.bus;
        let line = self.wide();
        let port = |e: &Exit| Port { at: e.from, dir: e.fan.dir, cost: e.cost };
        let others = ends.map_or(&[][..], |e| e.0);
        let places = starts.iter().chain(others).map(|e| e.from).chain([to]);
        let finest = bus.apart.all.iter().copied().max().unwrap_or(line.width) / FINE;
        // A line on the inside of two turns by 45 degrees loses a little less than that.
        let run = (line.width - bus.sizes.width) * 9 / 20;
        let fineness = Fineness { finest, most: MOST, margin: 2 * line.width + 2_000_000, run };
        let maze = Maze::new(self.world, bus.node, self.search_wide(), &line, places, fineness);
        let mut offer = |trace: Trace, is_whole: bool| {
            if is_whole {
                if out.whole.as_ref().is_none_or(|old| trace.length() < old.length()) {
                    out.whole = Some(trace);
                }
            } else if out.part.as_ref().is_none_or(|old| trace.left(to) < old.left(to)) {
                out.part = Some(trace);
            }
        };
        let near = {
            let dot = line.along([to, to + pt(1, 0)].into_iter().collect());
            let is_free = self.is_wide_free(&dot);
            let at = if is_free { Some(to) } else { maze.nearest_free(to) };
            (at.map(|at| Port { at, dir: Dir::NONE, cost: 0 }), is_free)
        };
        // Only ends with the lines in the same order fit together.
        let mut orders: Vec<&[usize]> = starts.iter().map(|e| &e.fan.order[..]).collect();
        orders.sort_unstable();
        orders.dedup();
        let mut is_found = false;
        for order in orders.iter().filter(|_| ends.is_some()) {
            let from: Vec<&Exit> = starts.iter().filter(|e| e.fan.order == *order).collect();
            let fits = |e: &(usize, &Exit)| e.1.fan.order.iter().rev().eq(order.iter());
            let into: Vec<(usize, &Exit)> = others.iter().enumerate().filter(fits).collect();
            if into.is_empty() {
                continue;
            }
            let goals: Vec<Port> = into.iter().map(|e| port(e.1)).collect();
            let found = self.search(&maze, &from, &goals, to, |path| {
                let end = into[path.end?];
                let chains = self.shortened(from[path.start], Some(end.1), &path.chain)?;
                let count = order.len();
                let vias = ends?.1.map(|v| v[end.0 * count..][..count].to_vec());
                if vias.as_ref().is_some_and(|vias| !self.pass(&chains, vias)) {
                    return None;
                }
                Some(Trace { chains, vias, target: None })
            });
            if let Some(trace) = found {
                offer(trace, true);
                is_found = true;
            }
        }
        if is_found {
            return;
        }
        let from: Vec<&Exit> = starts.iter().collect();
        let (goal, is_free) = near;
        let goals: Vec<Port> = goal.into_iter().collect();
        let mut is_there = false;
        let found = self.search(&maze, &from, &goals, to, |path| {
            is_there = path.end.is_some();
            let mut chain = path.chain.clone();
            let mut found = self.shortened(from[path.start], None, &chain);
            // On the way to the nearest point it may turn back, but it gets near before that.
            while found.is_none() && path.end.is_none() && chain.sides() > 1 {
                chain.pop();
                found = self.shortened(from[path.start], None, &chain);
            }
            Some(Trace { chains: found?, ..Trace::default() })
        });
        if let Some(trace) = found {
            offer(trace, ends.is_none() && is_free && is_there);
        }
        if out.whole.is_none() && out.part.is_none() {
            // At least out of where they start.
            let left = |e: &&Exit| distance(e.fan.middle, to) as i64 + e.cost;
            let nearest =
                starts.iter().filter(|e| e.fan.ways.iter().all(|w| w.len() > 1)).min_by_key(left);
            let chains =
                |e: &Exit| e.fan.ways.iter().map(|w| w.iter().copied().collect()).collect();
            out.part = nearest.map(|e| Trace { chains: chains(e), ..Trace::default() });
        }
    }

    /// Searches until something can be made of the way that comes out.
    fn search(
        &self,
        maze: &Maze,
        from: &[&Exit],
        goals: &[Port],
        to: Pt,
        mut make: impl FnMut(&crate::maze::Path) -> Option<Trace>,
    ) -> Option<Trace> {
        let port = |e: &&Exit| Port { at: e.from, dir: e.fan.dir, cost: e.cost };
        let mut begins: Vec<Port> = from.iter().map(port).collect();
        (0..TRIES).find_map(|_| {
            let path = maze.find(&begins, goals, to)?;
            let found = make(&path);
            // If they get in their own way, they have to leave to another side.
            begins[path.start].cost = i64::MAX;
            found
        })
    }

    /// The wide line, without a way.
    fn wide(&self) -> Line {
        let bus = self.bus;
        // Any order is as wide as any other if all gaps are the same. If not, this is enough.
        let most = bus.apart.all.iter().copied().max().unwrap_or(0);
        let width = most * (bus.nets.len() as Nm - 1) + bus.sizes.width;
        Line { width, net: Net::NONE, source: None, ..bus.line(0, Chain::default()) }
    }

    fn has_room(&self, via: &Item) -> bool {
        self.world.hits(self.bus.node, &via.into(), &self.filtered()).is_empty()
    }

    fn filtered(&self) -> Search<'_> {
        Search { filter: Some(self.counts), limit: Some(1), ..Search::any(Kinds::ANY) }
    }

    fn search_wide(&self) -> Search<'_> {
        Search {
            other_nets_only: false,
            override_exempt: true,
            clearance: Some(self.clearance),
            ..self.filtered()
        }
    }

    fn is_free(&self, line: &Line) -> bool {
        self.world.line_hit(self.bus.node, line, &self.filtered()).is_none()
    }

    fn is_wide_free(&self, line: &Line) -> bool {
        self.world.line_hit(self.bus.node, line, &self.search_wide()).is_none()
    }

    fn shortened(&self, start: &Exit, end: Option<&Exit>, way: &Chain) -> Option<Vec<Chain>> {
        let gates = (start.fan.dir, end.map(|e| e.fan.dir));
        // Nothing is shorter than a way with one corner.
        let direct = [false, true].into_iter().filter_map(|diagonal| {
            let way = Dir::NONE.trace(way.first(), way.last(), diagonal, CornerMode::Mitered45);
            let is_good = fits(&way, gates) && self.is_wide_free(&self.wide().along(way.clone()));
            is_good.then_some(way)
        });
        if let Some(chains) = direct.into_iter().find_map(|way| self.split(start, end, &way)) {
            return Some(chains);
        }
        let mut shorter = self.wide().along(way.clone());
        let effort = Effort { merge: true, ..Effort::default() };
        let mut optimizer = Optimizer::new(self.world, self.bus.node, effort);
        optimizer.filter = Some(self.counts);
        optimizer.clearance = Some(self.clearance);
        optimizer.run(&mut shorter);
        self.split(start, end, &shorter.chain).or_else(|| self.split(start, end, way))
    }

    /// Turns the wide line into single ones, if it fits to where they fan out.
    fn split(&self, start: &Exit, end: Option<&Exit>, way: &Chain) -> Option<Vec<Chain>> {
        if !fits(way, (start.fan.dir, end.map(|e| e.fan.dir))) {
            return None;
        }
        let bus = self.bus;
        let mut middle = way.points().to_vec();
        middle.insert(0, start.fan.middle);
        match end {
            Some(end) => middle.push(end.fan.middle),
            // A turn right at the end would leave nothing of the lines on its inside.
            None if middle.len() > 3 => {
                let last = distance(middle[middle.len() - 2], middle[middle.len() - 1]);
                if last < self.wide().width / 4 {
                    middle.pop();
                }
            }
            None => {}
        }
        middle.dedup();
        let offsets = bus.apart.offsets(&start.fan.order);
        let mut chains = vec![Chain::default(); bus.nets.len()];
        for (&i, off) in start.fan.order.iter().zip(offsets) {
            let points = beside(&middle, off)?;
            let mut chain: Chain = start.fan.ways[i].iter().copied().collect();
            // Rounding would leave a tiny step where the parts meet.
            let last = if end.is_some() { points.len() - 1 } else { points.len() };
            points[1..last].iter().for_each(|&p| chain.push(p));
            if let Some(end) = end {
                end.fan.ways[i].iter().rev().for_each(|&p| chain.push(p));
            }
            chain.tidy();
            chains[i] = chain;
        }
        self.is_sound(&chains).then_some(chains)
    }

    /// Whether each line keeps clear of the vias that the others end at.
    fn pass(&self, chains: &[Chain], vias: &[Item]) -> bool {
        let bus = self.bus;
        let half = (bus.sizes.via_diameter + bus.sizes.width) / 2;
        let is_clear = |i: usize, j: usize| {
            let at = vias[j].anchor(0);
            let dot = [at, at + pt(1, 0)].into_iter().collect();
            let least = half + bus.gaps[i * chains.len() + j] - ROUNDING;
            i == j || are_apart(&chains[i], &dot, least)
        };
        (0..chains.len()).all(|i| (0..vias.len()).all(|j| is_clear(i, j)))
    }

    /// Whether the lines are clear of each other and of all else.
    fn is_sound(&self, chains: &[Chain]) -> bool {
        let bus = self.bus;
        let is_apart = |a: usize, b: usize| {
            let least = bus.apart.all[a * bus.apart.count + b] - ROUNDING;
            are_apart(&chains[a], &chains[b], least)
        };
        let is_free = |(i, c): (usize, &Chain)| self.is_free(&bus.line(i, c.clone()));
        chains.iter().all(|c| c.sides() > 0 && c.self_crossing().is_none())
            && (1..chains.len()).all(|a| (0..a).all(|b| is_apart(a, b)))
            && chains.iter().enumerate().all(is_free)
    }
}

impl End {
    fn free(at: Pt, half: Nm) -> End {
        End { at, dir: Dir::NONE, half: pt(half, half).vec() }
    }
}

/// How something looks to a line that starts at it.
fn end_at(world: &World, node: NodeId, at: Pt, id: ItemId, layer: i16) -> End {
    let item = world.item(id);
    if item.is_track() {
        let far = [item.anchor(0), item.anchor(1)];
        let is_loose = world.loose_end(node, item) == Some(at);
        let far = if far[0] == at { far[1] } else { far[0] };
        let dir =
            if is_loose && item.kind == Kinds::SEGMENT { Dir::between(far, at) } else { Dir::NONE };
        return End { dir, ..End::free(at, 0) };
    }
    let bounds = item.shape_on(layer).bounds();
    End { at, dir: Dir::NONE, half: halved(bounds.max - bounds.min).vec() }
}

fn middle_of(points: impl Iterator<Item = Pt>) -> Pt {
    let area = Rect::of(points);
    area.min + halved(area.max - area.min)
}

fn new_shove(node: NodeId, nets: &[Net]) -> Shove {
    let mut shove = Shove::new(node);
    shove.skipped = nets.to_vec();
    shove
}

impl Lay for BusPlacer {
    fn go_to(&mut self, world: &mut World, to: Pt, target: Option<ItemId>) -> bool {
        self.end = to;
        self.keeps_off_own = false;
        let mut is_there = self.go(world, to, target);
        if self.settings.mode != Mode::MarkObstacles && self.is_free && self.meets_own(world) {
            self.keeps_off_own = true;
            is_there = self.go(world, to, target);
            if self.is_free && self.meets_own(world) {
                (is_there, self.is_free) = (false, false);
            }
        }
        if is_there {
            self.good = Some(self.trace.clone());
        }
        is_there
    }

    fn fix(&mut self, world: &mut World, _target: Option<ItemId>, finish: bool) -> bool {
        let Some(last) = self.last.filter(|_| self.has_trace()) else { return false };
        if !(self.is_free || self.settings.may_violate()) {
            return false;
        }
        let is_end = self.trace.target.is_some() || finish;
        let trace = std::mem::take(&mut self.trace);
        for via in trace.vias.iter().flatten() {
            let mut via = via.clone();
            via.new_uid();
            world.add(last, via);
        }
        let mut lines = self.lines_of(&trace);
        lines.iter_mut().for_each(|line| world.add_line(last, line, false));
        let from = |chain: &Chain| match trace.vias {
            Some(_) => End::free(chain.last(), self.sizes.via_diameter / 2),
            None => End { dir: Dir::along(&chain.last_side()), ..End::free(chain.last(), 0) },
        };
        let from = trace.chains.iter().map(from).collect();
        let is_chained = trace.vias.is_none();
        let items = trace.vias.unwrap_or_else(|| {
            lines.iter().map(|l| world.item(l.links[l.links.len() - 1]).clone()).collect()
        });
        self.fixed.push(Fixed {
            from: std::mem::replace(&mut self.from, from),
            items: std::mem::replace(&mut self.items, items),
            layer: self.layer,
            is_chained: std::mem::replace(&mut self.is_chained, is_chained),
            base: self.base,
        });
        self.with_via = false;
        self.base = last;
        if is_end {
            self.is_done = true;
            return true;
        }
        self.restart(world);
        false
    }

    fn undo(&mut self, world: &mut World) -> Option<Pt> {
        let before = self.fixed.pop()?;
        let start = middle_of(self.from.iter().map(|e| e.at));
        (self.from, self.items, self.layer) = (before.from, before.items, before.layer);
        (self.is_chained, self.base) = (before.is_chained, before.base);
        self.with_via = false;
        self.restart(world);
        Some(start)
    }

    fn finish(&mut self, _world: &mut World) -> Option<NodeId> {
        self.last = None;
        (!self.fixed.is_empty()).then_some(self.base)
    }

    fn set_layer(&mut self, world: &mut World, layer: i16) -> bool {
        let can_start = |i: &Item| !i.is_track() && i.layers.has(layer);
        if self.is_chained || !self.items.iter().all(can_start) {
            return false;
        }
        self.layer = layer;
        self.restart(world);
        true
    }

    fn set_via(&mut self, _world: &mut World, with_via: bool) {
        self.with_via = with_via;
    }

    /// The best way is found anew for each place, so there is nothing to choose.
    fn flip(&mut self, _world: &mut World) {}

    fn set_sizes(&mut self, sizes: Sizes, _world: &World) {
        self.sizes = sizes;
        self.measure();
    }

    fn set_gaps(&mut self, gaps: Vec<Nm>) {
        self.gaps = gaps;
        self.measure();
    }

    fn set_view(&mut self, view: Option<Rect>) {
        self.shove.view = view;
    }

    fn sizes(&self) -> Sizes {
        self.sizes
    }

    fn layer(&self) -> i16 {
        self.layer
    }

    fn nets(&self) -> Vec<Net> {
        self.nets.clone()
    }

    fn ends(&self) -> (Pt, Pt) {
        (middle_of(self.from.iter().map(|e| e.at)), self.end)
    }

    fn all_ends(&self) -> Vec<(Pt, Pt)> {
        let end = |i: usize| self.trace.chains.get(i).map(Chain::last);
        self.from.iter().enumerate().map(|(i, e)| (e.at, end(i).unwrap_or(e.at))).collect()
    }

    fn lines(&self) -> Vec<Line> {
        self.lines_of(&self.trace)
    }

    fn node(&self) -> NodeId {
        self.last.unwrap_or(self.node)
    }

    fn current(&self) -> NodeId {
        self.node
    }

    fn is_ok(&self) -> bool {
        self.is_free || self.settings.may_violate()
    }

    fn is_placing_via(&self) -> bool {
        self.with_via
    }

    fn is_done(&self) -> bool {
        self.is_done
    }
}
