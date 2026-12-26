//! Joins what is not joined any more, on all layers at once, and takes others up for that if they
//! find another way themselves.
//!
//! Pushing keeps the order in which tracks lie next to each other. Where that leaves no room, a
//! track has to go to the other side of another one, or to another layer. This works like an
//! automatic router, but only around the places that need it: each way is searched on a fine grid,
//! where going over a track of another net costs something. Tracks it goes over are taken up as far
//! as they are in the way, and have to be joined again after that. Nets that are taken up often
//! cost more and more, so that in the end each one has the place that it needs the most.

use crate::carry::taps;
use crate::chain::Chain;
use crate::dir::{CornerMode, Dir};
use crate::item::{Item, Kinds, Layers, Net, Thing};
use crate::line::Line;
use crate::optimize::{Effort, Optimizer};
use crate::seg::{between, box_of, distance, dot, seg};
use crate::world::{Along, ItemId, NodeId, Search, World};
use ecad_board::ViaKind;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::Segment;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::time::Instant;

/// Something that a piece of a net has to stay joined to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    /// A pad, or something else that is not taken up.
    Thing(ItemId),
    /// Any copper area of the net.
    Plane,
}

/// Two parts of a net that have to be joined.
#[derive(Clone, Debug)]
pub struct Demand {
    pub net: Net,
    pub width: Nm,
    pub ends: [Anchor; 2],
    /// Things that may be closer than the rules want, because they were so right from the start.
    pub too_close: Vec<u64>,
}

/// Things of one net that are joined.
pub struct Cluster {
    pub items: Vec<ItemId>,
    /// The first pad that was found.
    pad: Option<ItemId>,
    pub is_on_plane: bool,
}

/// Where a way can start or end.
#[derive(Clone, Copy)]
struct Port {
    at: Pt,
    layer: i16,
}

/// A way that was found.
struct Way {
    /// On each layer after the other, with vias in between.
    pieces: Vec<(i16, Chain)>,
    vias: Vec<Pt>,
}

/// What was taken off the board.
#[derive(Default)]
struct Taken {
    /// Cut where something is joined to them, with what was too close to them before.
    lines: Vec<(Line, Vec<u64>)>,
    vias: Vec<Item>,
    groups: Vec<Group>,
}

/// What was joined, of one net.
struct Group {
    net: Net,
    width: Nm,
    anchors: Vec<Anchor>,
    too_close: Vec<u64>,
}

pub struct Mend {
    pub layers: i16,
    pub corners: CornerMode,
    /// Whether it may take up what belongs to other nets.
    pub may_take: bool,
    /// How often tracks of a net were taken up.
    taken: HashMap<Net, u32>,
    demands: VecDeque<Demand>,
    /// Ends of tracks that may lead nowhere now.
    tips: Vec<(Pt, i16, Net)>,
    until: Instant,
}

/// How long a track may be for the price of a via.
const VIA: i64 = 2_500_000;
/// How much longer a track may be to stay out of an area of another net on its layer.
const PLANE: u32 = 3;
/// How much more it costs to go where a track of another net is, for each step.
const OVER: u32 = 4;
/// So many tracks are taken up at most for one that needs room.
const MOST_TAKEN: u32 = 40;
/// Steps in one direction.
const SIDE: Nm = 320;
/// What is there is looked up for squares with so many steps.
const TILE: i32 = 16;

const CLOSED: u32 = u32::MAX;
const NOWHERE: u32 = u32::MAX;

impl Mend {
    pub fn new(layers: i16, corners: CornerMode, until: Instant) -> Mend {
        Mend {
            layers,
            corners,
            may_take: true,
            taken: HashMap::new(),
            demands: VecDeque::new(),
            tips: Vec::new(),
            until,
        }
    }

    /// Takes something up that is in the way of what is there now, and joins what it joined. The
    /// branch is only good if this gives true.
    pub fn take_away(&mut self, world: &mut World, node: NodeId, id: ItemId) -> bool {
        self.start();
        self.take_up(world, node, id) && self.settle(world, node)
    }

    /// Joins what a line joined that was cut off at its last end. As much of it stays as there is room for. The branch is only good if this gives true.
    pub fn lead_back(
        &mut self,
        world: &mut World,
        node: NodeId,
        line: Line,
        too_close: Vec<u64>,
        ends: [Anchor; 2],
    ) -> bool {
        self.start();
        self.put_back(world, node, &line, &too_close, [true, false]);
        self.demands.push_back(Demand { net: line.net, width: line.width, ends, too_close });
        self.settle(world, node)
    }

    fn start(&mut self) {
        self.taken.clear();
        self.demands.clear();
        self.tips.clear();
    }

    fn settle(&mut self, world: &mut World, node: NodeId) -> bool {
        while let Some(demand) = self.demands.pop_front() {
            let taken: u32 = self.taken.values().sum();
            if Instant::now() > self.until || taken > MOST_TAKEN {
                return false;
            }
            let clock = Instant::now();
            let is_met = self.meet(world, node, &demand);
            if std::env::var_os("MEND").is_some() {
                println!("      net {:?} {:?}: {is_met} {:.1?} taken {taken}", demand.net, demand.ends, clock.elapsed());
            }
            if !is_met {
                return false;
            }
        }
        self.cut_tips(world, node);
        true
    }

    /// Joins two parts of a net.
    fn meet(&mut self, world: &mut World, node: NodeId, demand: &Demand) -> bool {
        let start = |anchor: Anchor| match anchor {
            Anchor::Thing(id) => Some(cluster(world, node, self.layers, &[id], usize::MAX)),
            Anchor::Plane => None,
        };
        let (from, to) = match (start(demand.ends[0]), start(demand.ends[1])) {
            (Some(a), b) => (a, b),
            (None, Some(b)) => (b, None),
            (None, None) => return true,
        };
        let is_met = match demand.ends {
            [Anchor::Thing(_), Anchor::Thing(b)] => {
                from.items.contains(&b)
                    || (from.is_on_plane && to.as_ref().is_some_and(|to| to.is_on_plane))
            }
            _ => from.is_on_plane,
        };
        if is_met {
            return true;
        }
        let to_plane = to.as_ref().is_none_or(|to| to.is_on_plane);
        let (ports, goals) = (self.ports(world, &from), to.map(|to| self.ports(world, &to)));
        for wider in [1, 3] {
            let look = Look { mend: self, world, node, demand, wider };
            let Some(way) = look.find(&ports, goals.as_deref().unwrap_or(&[]), to_plane) else {
                continue;
            };
            return self.put(world, node, demand, way);
        }
        false
    }

    /// All places where a track of a piece of a net can be joined.
    fn ports(&self, world: &World, cluster: &Cluster) -> Vec<Port> {
        const APART: Nm = 200_000;
        let mut out = Vec::new();
        for &id in &cluster.items {
            let item = world.item(id);
            if item.is_track() {
                let Segment { a, b } = item.ends();
                let layer = item.layers.start;
                out.push(Port { at: a, layer });
                out.push(Port { at: b, layer });
                if item.kind == Kinds::SEGMENT {
                    let count = distance(a, b) / APART;
                    out.extend((1..count).map(|i| Port { at: part_way(a, b, i, count), layer }));
                }
            } else {
                let layers = item.layers.iter().filter(|&l| l < self.layers);
                out.extend(layers.map(|layer| Port { at: item.pos, layer }));
            }
        }
        out
    }

    /// Puts a way on the board, and takes up what is there.
    fn put(&mut self, world: &mut World, node: NodeId, demand: &Demand, way: Way) -> bool {
        let line = |layer: i16, chain: Chain| Line {
            chain,
            width: demand.width,
            net: demand.net,
            layers: Layers::one(layer),
            ..Line::default()
        };
        let Some((diameter, drill)) = self.via_size(world, demand.net) else { return false };
        let gap = lenient(&demand.too_close);
        let search = Search { clearance: Some(&gap), ..Search::default() };
        let mut hits: Vec<ItemId> = Vec::new();
        for (layer, chain) in &way.pieces {
            let line = line(*layer, chain.clone());
            for track in line.tracks() {
                hits.extend(world.hits(node, &(&track).into(), &search).iter().map(|h| h.item));
            }
        }
        let all = Layers::new(0, self.layers - 1);
        let via = |p: Pt| Item::via(p, all, diameter, drill, demand.net, ViaKind::Through);
        for &p in &way.vias {
            hits.extend(world.hits(node, &(&via(p)).into(), &search).iter().map(|h| h.item));
        }
        let mut hits: Vec<ItemId> = hits.into_iter().map(ItemId::whole).collect();
        hits.sort_unstable();
        hits.dedup();
        // First all that is in the way goes, so that the new line can be made straight.
        let mut lines: Vec<Line> = Vec::new();
        let mut vias: Vec<ItemId> = Vec::new();
        for id in hits {
            let item = world.item(id);
            if item.is_locked() || item.kind == Kinds::SOLID || item.traits.is_virtual {
                if std::env::var_os("MEND").is_some() { for (layer, chain) in &way.pieces { let l = line(*layer, chain.clone()); for t in l.tracks() { for h in world.hits(node, &(&t).into(), &Search::default()) { if h.item.whole() == id { println!("        side {:?} layer {layer} gap {} hole {} net {:?} shape {:?}", t.ends(), h.clearance, h.item.is_hole(), item.net, item.shape_on(*layer)); } } } }
                println!("        FIXED {:?} at {:?} way", item.kind, item.pos); }
                return false;
            }
            if item.is_via() {
                vias.push(id);
            } else if !lines.iter().any(|l| l.links.contains(&id)) {
                let line = world.line_with(node, id, &Along::default()).0;
                if world.has_locked(&line) {
                    if std::env::var_os("MEND").is_some() { println!("        LOCKED LINE"); }
                    return false;
                }
                lines.push(line);
            }
        }
        let taken = self.lift(world, node, lines, &vias);
        let mut new: Vec<Line> = Vec::new();
        for (layer, chain) in way.pieces {
            let mut line = line(layer, chain);
            let effort = Effort { merge: true, corners: self.corners, ..Effort::default() };
            let mut optimizer = Optimizer::new(world, node, effort);
            optimizer.clearance = Some(&gap);
            optimizer.run(&mut line);
            new.push(line);
        }
        for line in &mut new {
            for p in [line.chain.first(), line.chain.last()] {
                split_at(world, node, p, line.layer(), line.net);
            }
            world.add_line(node, line, false);
        }
        for &p in &way.vias {
            for layer in 0..self.layers {
                split_at(world, node, p, layer, demand.net);
            }
            world.add(node, via(p));
        }
        self.put_down(world, node, taken)
    }

    /// Takes something up, and notes what has to be joined again.
    fn take_up(&mut self, world: &mut World, node: NodeId, id: ItemId) -> bool {
        let item = world.item(id).clone();
        if item.is_locked() || item.kind == Kinds::SOLID || item.traits.is_virtual {
            return false;
        }
        let taken = if item.is_via() {
            self.lift(world, node, Vec::new(), &[id])
        } else {
            let line = world.line_with(node, id, &Along::default()).0;
            if world.has_locked(&line) {
                return false;
            }
            self.lift(world, node, vec![line], &[])
        };
        self.put_down(world, node, taken)
    }

    /// Takes lines and vias off the board, and keeps in mind what they joined.
    fn lift(&mut self, world: &mut World, node: NodeId, lines: Vec<Line>, vias: &[ItemId]) -> Taken {
        let mut out = Taken::default();
        if std::env::var_os("MEND").is_some() {
            for l in &lines { println!("        LIFT {:?} w {} {:?}", l.net, l.width, l.chain.points()); }
            for v in vias { println!("        LIFT VIA {:?} {:?}", world.item(*v).net, world.item(*v).pos); }
        }
        let all = lines.iter().flat_map(|l| &l.links).chain(vias);
        let mut left: Vec<ItemId> = all.copied().collect();
        while let Some(&id) = left.first() {
            let joined = cluster(world, node, self.layers, &[id], usize::MAX);
            left.retain(|id| !joined.items.contains(id));
            let pads = joined.items.iter().filter(|&&id| world.item(id).kind == Kinds::SOLID);
            let mut anchors: Vec<Anchor> = pads.copied().map(Anchor::Thing).collect();
            if joined.is_on_plane {
                anchors.push(Anchor::Plane);
            }
            let item = world.item(id);
            *self.taken.entry(item.net).or_default() += 1;
            let width = joined.items.iter().map(|&id| world.item(id)).filter(|i| i.is_track());
            let width = width.map(Item::width).min().unwrap_or(0);
            out.groups.push(Group { net: item.net, width, anchors, too_close: Vec::new() });
        }
        for mut line in lines {
            let close = close_to(world, node, &line);
            let links = std::mem::take(&mut line.links);
            let taps = taps(world, node, &line, &|id| !links.contains(&id));
            links.into_iter().for_each(|id| world.remove(node, id));
            for &p in &taps {
                line.chain.split(p, true);
            }
            if let Some(group) = out.groups.iter_mut().find(|g| g.net == line.net) {
                group.width = line.width;
                group.too_close.extend(&close);
            }
            let last = line.chain.len() - 1;
            let points = line.chain.points().iter().enumerate();
            let cuts = points.filter(|(i, p)| *i == 0 || *i == last || taps.contains(p));
            let cuts: Vec<usize> = cuts.map(|(i, _)| i).collect();
            let parts = cuts.windows(2).map(|w| line.along(line.chain.slice(w[0], w[1])));
            out.lines.extend(parts.map(|part| (part, close.clone())));
        }
        for &id in vias {
            out.vias.push(world.item(id).clone());
            world.remove(node, id);
        }
        out
    }

    /// Puts back what there is room for, and asks for what is not joined any more.
    fn put_down(&mut self, world: &mut World, node: NodeId, taken: Taken) -> bool {
        for (line, close) in &taken.lines {
            self.put_back(world, node, line, close, [true, true]);
            for p in [line.chain.first(), line.chain.last()] {
                self.tips.push((p, line.layer(), line.net));
            }
        }
        for via in &taken.vias {
            for layer in via.layers.iter().filter(|&l| l < self.layers) {
                self.tips.push((via.pos, layer, via.net));
            }
            let is_joined = |l: i16| !here(world, node, via.pos, l, via.net).is_empty();
            // One that only joins areas goes somewhere near.
            if via.net.is_some()
                && !via.layers.iter().any(is_joined)
                && !taken.lines.iter().any(|(l, _)| l.net == via.net)
                && !self.reseat(world, node, via)
            {
                return false;
            }
        }
        for group in taken.groups {
            let mut left = group.anchors;
            let mut first = None;
            while let Some(&anchor) = left.first() {
                let is_same: Vec<Anchor> = match anchor {
                    Anchor::Plane => vec![Anchor::Plane],
                    Anchor::Thing(id) => {
                        let found = cluster(world, node, self.layers, &[id], usize::MAX);
                        let on_plane = found.is_on_plane.then_some(Anchor::Plane);
                        found.items.into_iter().map(Anchor::Thing).chain(on_plane).collect()
                    }
                };
                let is_on_plane = is_same.contains(&Anchor::Plane);
                left.retain(|a| !is_same.contains(a));
                match first {
                    None => first = Some((anchor, is_on_plane)),
                    Some((_, true)) if is_on_plane => {}
                    Some((one, _)) => self.demands.push_back(Demand {
                        net: group.net,
                        width: group.width,
                        ends: [one, anchor],
                        too_close: group.too_close.clone(),
                    }),
                }
            }
        }
        true
    }

    /// Puts back a line from its ends up to the first thing in the way. True if that is all of it.
    fn put_back(
        &mut self,
        world: &mut World,
        node: NodeId,
        line: &Line,
        too_close: &[u64],
        ends: [bool; 2],
    ) -> bool {
        const PARTS: i32 = 32;
        let gap = lenient(too_close);
        let is_free = |world: &World, side: Segment| {
            let search = Search { clearance: Some(&gap), ..Search::any(Kinds::ANY) };
            world.hits(node, &(&line.track(side)).into(), &search).is_empty()
        };
        let reach = |world: &World, chain: &Chain| {
            let mut out = Chain::default();
            out.push(chain.first());
            for (i, side) in chain.iter().enumerate() {
                let is_arc = chain.is_arc_side(i);
                if !is_arc && is_free(world, side) {
                    out.push(side.b);
                    continue;
                }
                let (mut good, mut bad) = (0, PARTS);
                while bad - good > 1 && !is_arc {
                    let middle = (good + bad) / 2;
                    let p = part_way(side.a, side.b, middle, PARTS);
                    if is_free(world, seg(side.a, p)) { good = middle } else { bad = middle }
                }
                if good > 0 {
                    out.push(part_way(side.a, side.b, good, PARTS));
                }
                return (out, false);
            }
            (out, true)
        };
        let mut is_whole = false;
        for i in (0..2).filter(|&i| ends[i]) {
            let chain = if i == 0 { line.chain.clone() } else { line.chain.reversed() };
            let part = if is_whole { continue } else { reach(world, &chain) };
            is_whole = part.1;
            if part.0.sides() == 0 {
                continue;
            }
            if !is_whole || !ends[1] {
                self.tips.push((part.0.last(), line.layer(), line.net));
            }
            world.add_line(node, &mut line.along(part.0), false);
        }
        is_whole
    }

    /// Puts a via at the nearest place with room for it.
    fn reseat(&self, world: &mut World, node: NodeId, old: &Item) -> bool {
        const RINGS: Nm = 12;
        let step = old.diameter(old.layers.start) / 3;
        let ring = |r: Nm| Dir::all().map(move |d| (d, r));
        let place = (1..=RINGS).flat_map(ring).find_map(|(d, r)| {
            let long = if d.is_diagonal() { r * step * 7 / 10 } else { r * step };
            let mut via = old.clone();
            via.move_to(old.pos + pt(d.vector().x * long, d.vector().y * long));
            let is_free = |t: &Thing| world.hits(node, t, &Search::any(Kinds::ANY)).is_empty();
            let has_room =
                is_free(&(&via).into()) && Thing::hole_of(&via).is_none_or(|h| is_free(&h));
            has_room.then_some(via)
        });
        place.map(|via| world.add(node, via)).is_some()
    }

    /// What the piece of a net at a point is joined to.
    pub fn anchor_at(
        &self,
        world: &World,
        node: NodeId,
        p: Pt,
        layer: i16,
        net: Net,
    ) -> Option<Anchor> {
        let start = here(world, node, p, layer, net);
        if start.is_empty() {
            return touches_plane(world, p, layer, net).then_some(Anchor::Plane);
        }
        let found = cluster(world, node, self.layers, &start, 1);
        match found.pad {
            Some(pad) => Some(Anchor::Thing(pad)),
            None => found.is_on_plane.then_some(Anchor::Plane),
        }
    }

    /// Takes away tracks that lead nowhere now.
    fn cut_tips(&mut self, world: &mut World, node: NodeId) {
        let mut tips = std::mem::take(&mut self.tips);
        while let Some((p, layer, net)) = tips.pop() {
            let all = here(world, node, p, layer, net);
            // A via with something on one layer only joins nothing.
            if let Some(&via) = all.iter().find(|&&id| world.item(id).is_via()) {
                let (layers, p) = (world.item(via).layers, world.item(via).pos);
                let mut joined: Vec<(i16, ItemId)> = Vec::new();
                for layer in layers.iter().filter(|&l| l < self.layers) {
                    let others = here(world, node, p, layer, net).into_iter().filter(|&o| o != via);
                    joined.extend(others.map(|o| (layer, o)));
                }
                let is_poured = |l: i16| l < self.layers && is_on_plane(world, world.item(via), l);
                let is_on_plane = layers.iter().any(is_poured);
                let is_useless = joined.iter().all(|j| j.0 == joined[0].0);
                if is_useless && !is_on_plane && !world.item(via).is_locked() {
                    world.remove(node, via);
                    tips.extend(joined.first().map(|j| (p, j.0, net)));
                }
                continue;
            }
            let [id] = *all else { continue };
            let item = world.item(id);
            if item.is_locked() || touches_plane(world, p, layer, net) {
                continue;
            }
            let Segment { a, b } = item.ends();
            if !item.is_track() || (a != p && b != p) {
                continue;
            }
            // Only as far as the first thing that is joined to it.
            let line = world.item_line(id);
            let taps = taps(world, node, &line, &|other| other != id);
            let first = taps.into_iter().min_by_key(|&t| distance(t, p));
            let end = if a == p { b } else { a };
            if let Some(tap) = first.filter(|&t| t != end) {
                split_at(world, node, tap, layer, net);
                let all = here(world, node, p, layer, net);
                let [part] = *all else { continue };
                if part != id {
                    world.remove(node, part);
                }
                continue;
            }
            if std::env::var_os("MEND").is_some() { println!("        CUT {:?} {:?}", net, world.item(id).ends()); }
            world.remove(node, id);
            tips.push((end, layer, net));
        }
    }

    fn via_size(&self, world: &World, net: Net) -> Option<(Nm, Nm)> {
        world.rules.via_size(net)
    }
}

/// What was too close from the start may stay so, but must not touch.
fn lenient(too_close: &[u64]) -> impl Fn(&Thing, &Thing) -> Option<Nm> {
    let is_known = |t: &Thing| too_close.contains(&t.item.uid);
    move |a: &Thing, b: &Thing| (is_known(a) || is_known(b)).then_some(1)
}

/// What is closer to a line than the rules want, without what others have to make way for.
fn close_to(world: &World, node: NodeId, line: &Line) -> Vec<u64> {
    let mut out = Vec::new();
    for track in line.tracks() {
        for hit in world.hits(node, &(&track).into(), &Search::default()) {
            let item = world.item(hit.item.whole());
            if !item.is_locked() && !out.contains(&item.uid) {
                out.push(item.uid);
            }
        }
    }
    out
}

/// The point that is so many parts of the way from one to the other.
fn part_way(a: Pt, b: Pt, part: i32, parts: i32) -> Pt {
    let along = |a: Nm, b: Nm| a + ((b - a) as i64 * part as i64 / parts as i64) as Nm;
    pt(along(a.x, b.x), along(a.y, b.y))
}

/// Whether an area of the net has copper at a point.
fn touches_plane(world: &World, p: Pt, layer: i16, net: Net) -> bool {
    world.rules.is_poured(net, p, pt(0, 0), layer)
}

/// Whether something is joined to an area of its net.
fn is_on_plane(world: &World, item: &Item, layer: i16) -> bool {
    let half = |a: Nm, b: Nm| (b - a) / 2;
    let on = |p: Pt, reach: Pt| world.rules.is_poured(item.net, p, reach, layer);
    if item.is_track() {
        let half = item.width() / 2;
        let ends = item.ends();
        return on(ends.a, pt(half, half)) || on(ends.b, pt(half, half));
    }
    let r = item.shape_on(layer).bounds();
    let middle = pt(r.min.x + half(r.min.x, r.max.x), r.min.y + half(r.min.y, r.max.y));
    on(middle, pt(half(r.min.x, r.max.x), half(r.min.y, r.max.y)))
}

/// The things of a net that have copper at a point.
fn here(world: &World, node: NodeId, p: Pt, layer: i16, net: Net) -> Vec<ItemId> {
    let mut all: Vec<ItemId> = world.at_point(node, p).into_iter().map(ItemId::whole).collect();
    all.sort_unstable();
    all.dedup();
    all.retain(|&id| {
        let item = world.item(id);
        let joins = item.kind != Kinds::SOLID || item.routable;
        joins && item.net == net && item.layers.has(layer) && !item.traits.is_virtual
    });
    all
}

/// Everything that is joined to some things, or as far as the first so many pads.
pub fn cluster(world: &World, node: NodeId, layers: i16, from: &[ItemId], pads: usize) -> Cluster {
    const MOST: usize = 3000;
    let mut out = Cluster { items: from.to_vec(), pad: None, is_on_plane: false };
    let mut seen: HashSet<ItemId> = from.iter().copied().collect();
    let mut found = 0;
    let mut next = 0;
    let touching = |_: &Thing, _: &Thing| Some(0);
    while next < out.items.len() && next < MOST {
        let id = out.items[next];
        next += 1;
        let item = world.item(id);
        let is_pad = item.kind == Kinds::SOLID;
        let mut on = item.layers.iter().filter(|&l| l < layers);
        out.is_on_plane |= on.any(|l| is_on_plane(world, item, l));
        if is_pad {
            out.pad = out.pad.or(Some(id));
            found += 1;
        }
        if found >= pads || (pads < usize::MAX && out.is_on_plane) {
            return out;
        }
        let same = |other: ItemId, t: &Thing| {
            let others = t.item;
            let joins = others.kind != Kinds::SOLID || others.routable;
            t.net() == item.net
                && !other.is_hole()
                && joins
                && !others.traits.is_virtual
                && !seen.contains(&other)
        };
        let search = Search {
            other_nets_only: false,
            override_exempt: true,
            clearance: Some(&touching),
            filter: Some(&same),
            ..Search::default()
        };
        let hits = world.hits(node, &item.into(), &search);
        let mut whole: Vec<ItemId> = hits.into_iter().map(|h| h.item.whole()).collect();
        whole.dedup();
        whole.retain(|id| !seen.contains(id));
        let joined = whole.into_iter().filter(|&other| {
            let other = world.item(other);
            let shared = item.layers.shared(other.layers);
            shared.iter().any(|l| is_joined(item, other, l) || is_joined(other, item, l))
        });
        let joined: Vec<ItemId> = joined.collect();
        out.items.extend(joined.into_iter().filter(|&id| seen.insert(id)));
    }
    out
}

/// Whether an end of something is on the copper of another thing.
fn is_joined(a: &Item, b: &Item, layer: i16) -> bool {
    let ends = if a.is_track() { vec![a.ends().a, a.ends().b] } else { vec![a.pos] };
    ends.into_iter().any(|p| b.shape_on(layer).contains(p))
}

/// Cuts a track in two where another one is joined to it.
fn split_at(world: &mut World, node: NodeId, p: Pt, layer: i16, net: Net) {
    let all = here(world, node, p, layer, net);
    // It is on the middle of the track, give or take what rounding does.
    let hits = all.into_iter().find(|&id| {
        let item = world.item(id);
        let Segment { a, b } = item.ends();
        if item.kind != Kinds::SEGMENT || a == p || b == p {
            return false;
        }
        let (ab, ap) = (between(a, b), between(a, p));
        let long = dot(ab, ab);
        let along = dot(ab, ap);
        along > 0 && along < long && seg(a, b).distance_to(p) <= 2
    });
    let Some(id) = hits else { return };
    let old = world.item(id).clone();
    let Segment { a, b } = old.ends();
    let half = |a: Pt, b: Pt| {
        let mut new = Item::segment(seg(a, b), old.width(), old.net, layer);
        new.source = old.source.or(old.parent);
        new.marker = old.marker;
        new
    };
    world.remove(node, id);
    world.add_track(node, half(a, p));
    world.add_track(node, half(p, b));
}

/// The short way between two places next to each other. It is the same in both directions.
fn link(a: Pt, b: Pt) -> Chain {
    let is_turned = (a.x, a.y) > (b.x, b.y);
    let (from, to) = if is_turned { (b, a) } else { (a, b) };
    let chain = Dir::NONE.trace(from, to, true, CornerMode::Mitered45);
    if is_turned { chain.reversed() } else { chain }
}

/// One search for a way.
struct Look<'a, 'w> {
    mend: &'a Mend,
    world: &'a World<'w>,
    node: NodeId,
    demand: &'a Demand,
    /// How much more room than usual it looks at.
    wider: Nm,
}

/// What it costs to be at a place, one map for each layer.
struct Floor {
    /// The largest number closes it.
    cost: Vec<u32>,
    /// Which squares of it were looked at.
    is_known: Vec<bool>,
    /// How many times as much each step costs.
    times: u32,
}

/// The grid, that is the same on all layers.
#[derive(Clone, Copy)]
struct Grid {
    origin: Pt,
    step: Nm,
    across: i32,
    down: i32,
}

impl Grid {
    fn place(&self, cell: usize) -> Pt {
        let (x, y) = (cell as i32 % self.across, cell as i32 / self.across);
        pt(self.origin.x + x * self.step, self.origin.y + y * self.step)
    }

    fn cell(&self, x: i32, y: i32) -> Option<usize> {
        let is_inside = (0..self.across).contains(&x) && (0..self.down).contains(&y);
        is_inside.then_some((y * self.across + x) as usize)
    }

    fn size(&self) -> usize {
        (self.across * self.down) as usize
    }

    fn area(&self) -> Rect {
        Rect { min: self.origin, max: self.place(self.size() - 1) }
    }

    /// The places around a point.
    fn near(&self, p: Pt) -> impl Iterator<Item = usize> + use<> {
        let off = p - self.origin;
        let (x, y) = (off.x.div_euclid(self.step), off.y.div_euclid(self.step));
        let grid = *self;
        let all = [(0, 0), (1, 0), (0, 1), (1, 1)];
        all.into_iter().filter_map(move |(dx, dy)| grid.cell(x + dx, y + dy))
    }
}

impl Look<'_, '_> {
    /// The best way from one of the ports to one of the goals, or to an area of the net.
    fn find(&self, ports: &[Port], goals: &[Port], to_plane: bool) -> Option<Way> {
        let grid = self.grid(ports, goals, to_plane)?;
        let count = grid.size();
        let layers = self.mend.layers as usize;
        let mut floors: Vec<Option<Floor>> = (0..layers).map(|_| None).collect();
        let mut vias: HashMap<usize, u32> = HashMap::new();
        let total = count * layers;
        let mut best = vec![CLOSED; total];
        let mut before = vec![NOWHERE; count * layers];
        let mut ends = vec![NOWHERE; count * layers];
        let is_inside = |p: &&Port| grid.area().contains(p.at);
        let cost_at = |floors: &mut Vec<Option<Floor>>, layer: usize, cell: usize| {
            let floor = floors[layer].get_or_insert_with(|| self.floor(&grid, layer as i16));
            self.look_at(&grid, layer as i16, floor, cell);
            floor.cost[cell]
        };
        for (i, goal) in goals.iter().enumerate().filter(|(_, p)| is_inside(p)) {
            let on = goal.layer as usize;
            let is_tight = grid.near(goal.at).any(|cell| cost_at(&mut floors, on, cell) == CLOSED);
            for cell in grid.near(goal.at) {
                if is_tight && !self.is_linked(goal.at, grid.place(cell), goal.layer) {
                    continue;
                }
                let state = goal.layer as usize * count + cell;
                let off = |i: u32| distance(goals[i as usize].at, grid.place(cell));
                if ends[state] == NOWHERE || off(i as u32) < off(ends[state]) {
                    ends[state] = i as u32;
                }
            }
        }
        let own_pads = self.own_pads(&grid);
        let goal_area = goals.iter().filter(is_inside).fold(None, |r: Option<Rect>, p| {
            let r = r.unwrap_or(Rect { min: p.at, max: p.at });
            Some(Rect {
                min: pt(r.min.x.min(p.at.x), r.min.y.min(p.at.y)),
                max: pt(r.max.x.max(p.at.x), r.max.y.max(p.at.y)),
            })
        });
        let left = |cell: usize| -> u32 {
            let (Some(r), false) = (goal_area, to_plane) else { return 0 };
            let p = grid.place(cell);
            let x = (r.min.x - p.x).max(p.x - r.max.x).max(0) as i64;
            let y = (r.min.y - p.y).max(p.y - r.max.y).max(0) as i64;
            (x.max(y) + x.min(y) * 41 / 100) as u32
        };
        let mut open = BinaryHeap::new();
        let first = u32::MAX / 2;
        for (i, port) in ports.iter().enumerate().filter(|(_, p)| is_inside(p)) {
            let on = port.layer as usize;
            let is_tight = grid.near(port.at).any(|cell| cost_at(&mut floors, on, cell) == CLOSED);
            for cell in grid.near(port.at) {
                let state = port.layer as usize * count + cell;
                let extra = cost_at(&mut floors, on, cell);
                if extra == CLOSED
                    || (is_tight && !self.is_linked(port.at, grid.place(cell), port.layer))
                {
                    continue;
                }
                let cost = (distance(port.at, grid.place(cell)) as u32).saturating_add(extra);
                if cost < best[state] {
                    best[state] = cost;
                    before[state] = first + i as u32;
                    open.push(Reverse((cost + left(cell), cost, state)));
                }
            }
        }
        let (mut looks, mut found) = (0u32, None);
        while let Some(Reverse((_, cost, state))) = open.pop() {
            let is_via = state >= total;
            let state = state % total;
            if cost > best[state] {
                continue;
            }
            looks += 1;
            if looks.is_multiple_of(2048) && Instant::now() > self.mend.until {
                return None;
            }
            let (layer, cell) = (state / count, state % count);
            if is_via {
                let here = grid.place(cell);
                let via = *vias.entry(cell).or_insert_with(|| self.via_cost(here, &own_pads));
                if via == CLOSED {
                    continue;
                }
                if to_plane && self.is_plane_below(here) {
                    found = Some((state, None, true));
                    break;
                }
                let cost = cost.saturating_add(VIA as u32).saturating_add(via);
                for l in (0..layers).filter(|&l| l != layer) {
                    let next = l * count + cell;
                    if cost >= best[next] {
                        continue;
                    }
                    if cost_at(&mut floors, l, cell) == CLOSED {
                        continue;
                    }
                    best[next] = cost;
                    before[next] = state as u32;
                    open.push(Reverse((cost.saturating_add(left(cell)), cost, next)));
                }
                continue;
            }
            if ends[state] != NOWHERE {
                found = Some((state, Some(ends[state]), false));
                break;
            }
            let here = grid.place(cell);
            // Where it came from, to go on without sharp turns.
            let came = match before[state] {
                b if b < first && b as usize / count == layer => {
                    let old = grid.place(b as usize % count);
                    Some(pt((here.x - old.x).signum(), (here.y - old.y).signum()))
                }
                _ => None,
            };
            let (x, y) = (cell as i32 % grid.across, cell as i32 / grid.across);
            for dir in Dir::all() {
                let v = dir.vector();
                let along = came.map_or(2, |c| {
                    let dot = c.x * v.x + c.y * v.y;
                    let is_same = c == v;
                    if is_same { 2 } else { dot.min(1) }
                });
                if along < 0 {
                    continue;
                }
                let Some(next) = grid.cell(x + v.x, y + v.y) else { continue };
                let extra = cost_at(&mut floors, layer, next);
                if extra == CLOSED {
                    continue;
                }
                let long = grid.step as u32;
                let long = if dir.is_diagonal() { long / 1000 * 1415 } else { long };
                let turn = match along {
                    2 => 0,
                    1 => self.demand.width as u32 / 2,
                    _ => 2 * self.demand.width as u32,
                };
                let cost = cost.saturating_add(long * floors[layer].as_ref().map_or(1, |f| f.times) + turn).saturating_add(extra);
                let next_state = layer * count + next;
                if cost < best[next_state] {
                    best[next_state] = cost;
                    before[next_state] = state as u32;
                    open.push(Reverse((cost.saturating_add(left(next)), cost, next_state)));
                }
            }
            // Through to the other layers. Whether there is room is only asked if that is needed.
            let base = cost.saturating_add(VIA as u32);
            let is_worth = layers > 1
                && (to_plane || (0..layers).any(|l| l != layer && base < best[l * count + cell]));
            if is_worth {
                open.push(Reverse((base.saturating_add(left(cell)), cost, total + state)));
            }
        }
        if std::env::var_os("MEND").is_some() {
            println!("        {} ports {} goals plane {to_plane} grid {}x{} step {} looks {looks} vias {} found {}", ports.len(), goals.len(), grid.across, grid.down, grid.step, vias.len(), found.is_some());
        }
        let (mut state, goal, ends_in_via) = found?;
        // Back to the start.
        let mut pieces: Vec<(i16, Vec<Pt>)> = vec![((state / count) as i16, Vec::new())];
        let mut vias = Vec::new();
        if ends_in_via {
            vias.push(grid.place(state % count));
        }
        if let Some(goal) = goal {
            pieces[0].1.push(goals[goal as usize].at);
        }
        let start = loop {
            let here = grid.place(state % count);
            let layer = (state / count) as i16;
            if pieces.last().is_some_and(|p| p.0 != layer) {
                vias.push(here);
                pieces.push((layer, Vec::new()));
            }
            if let Some(piece) = pieces.last_mut() {
                piece.1.push(here);
            }
            let b = before[state];
            if b >= first {
                break ports[(b - first) as usize].at;
            }
            state = b as usize;
        };
        if let Some(piece) = pieces.last_mut() {
            piece.1.push(start);
        }
        // Each piece starts where the one before ended.
        let mut out: Vec<(i16, Chain)> = Vec::new();
        for (layer, points) in pieces {
            let mut chain = Chain::default();
            for p in points {
                if chain.is_empty() {
                    chain.push(p);
                    continue;
                }
                // The first and the last step may be to a place beside the grid.
                let from = chain.last();
                link(from, p).points().iter().for_each(|&p| chain.push(p));
            }
            out.push((layer, chain));
        }
        // Where a layer changes, the next piece starts at the same place.
        for i in 1..out.len() {
            let from = vias[i - 1 + usize::from(ends_in_via)];
            if out[i].1.first() != from {
                let mut chain = Chain::default();
                chain.push(from);
                out[i].1.points().to_vec().into_iter().for_each(|p| chain.push(p));
                out[i].1 = chain;
            }
            if out[i - 1].1.last() != from {
                out[i - 1].1.push(from);
            }
        }
        for piece in &mut out {
            piece.1.simplify(0);
        }
        out.retain(|p| p.1.sides() > 0);
        Some(Way { pieces: out, vias })
    }

    /// Whether nothing fixed is between a port and a place of the grid.
    fn is_linked(&self, a: Pt, b: Pt, layer: i16) -> bool {
        let demand = self.demand;
        let line = Line {
            chain: link(a, b),
            width: demand.width,
            net: demand.net,
            layers: Layers::one(layer),
            ..Line::default()
        };
        let is_fixed = |id: ItemId, _: &Thing| self.price(id) == CLOSED;
        let gap = lenient(&demand.too_close);
        let search = Search { filter: Some(&is_fixed), clearance: Some(&gap), ..Search::any(Kinds::ANY) };
        self.world.line_hit(self.node, &line, &search).is_none()
    }

    /// The grid around the nearest places of both sides.
    fn grid(&self, ports: &[Port], goals: &[Port], to_plane: bool) -> Option<Grid> {
        let width = self.demand.width;
        let first = ports.first()?.at;
        let mut pair = (i64::MAX, first, first);
        if !to_plane || !goals.is_empty() {
            for a in ports {
                for b in goals {
                    let off = between(a.at, b.at);
                    let off = dot(off, off);
                    if off < pair.0 {
                        pair = (off, a.at, b.at);
                    }
                }
            }
        }
        let area = box_of(pair.1, pair.2);
        let size = area.max - area.min;
        let margin = (size.x.max(size.y) / 2).max(2_000_000).max(10 * width) * self.wider;
        let size = pt(size.x + 2 * margin, size.y + 2 * margin);
        let step = (width / 3).max(size.x.max(size.y) / SIDE).max(1000);
        // The start is on the grid.
        let before = |from: Nm, first: Nm| first - (first - from + margin) / step * step;
        Some(Grid {
            origin: pt(before(area.min.x, pair.1.x), before(area.min.y, pair.1.y)),
            step,
            across: size.x / step + 1,
            down: size.y / step + 1,
        })
    }

    /// What it costs to go over something. The largest number if that is not possible.
    fn price(&self, id: ItemId) -> u32 {
        let item = self.world.item(id.whole());
        if !self.mend.may_take
            || item.is_locked()
            || item.kind == Kinds::SOLID
            || item.traits.is_virtual
        {
            return CLOSED;
        }
        OVER * (1 + self.mend.taken.get(&item.net).copied().unwrap_or(0))
    }

    fn floor(&self, grid: &Grid, layer: i16) -> Floor {
        let area = grid.area();
        let center = pt(
            area.min.x + (area.max.x - area.min.x) / 2,
            area.min.y + (area.max.y - area.min.y) / 2,
        );
        let is_plane = self.world.rules.is_plane(self.demand.net, center, layer);
        Floor {
            cost: vec![0; grid.size()],
            is_known: vec![false; ((grid.across / TILE + 1) * (grid.down / TILE + 1)) as usize],
            times: if is_plane { PLANE } else { 1 },
        }
    }

    /// Finds out what the places around one cost, unless that is known.
    fn look_at(&self, grid: &Grid, layer: i16, floor: &mut Floor, cell: usize) {
        let (column, row) = (cell as i32 % grid.across / TILE, cell as i32 / grid.across / TILE);
        let tile = (row * (grid.across / TILE + 1) + column) as usize;
        if std::mem::replace(&mut floor.is_known[tile], true) {
            return;
        }
        let (world, demand) = (self.world, self.demand);
        let first = pt(column * TILE, row * TILE);
        let last = pt(
            (first.x + TILE - 1).min(grid.across - 1),
            (first.y + TILE - 1).min(grid.down - 1),
        );
        let place = |p: Pt| pt(grid.origin.x + p.x * grid.step, grid.origin.y + p.y * grid.step);
        let area = Rect { min: place(first), max: place(last) };
        let middle = area.min.y + (area.max.y - area.min.y) / 2;
        // Between two places, a line gets nearer to a corner than at the places.
        let extra = grid.step * 3 / 10 + 1;
        let more = demand.width / 2 + extra;
        let line = seg(pt(area.min.x - more, middle), pt(area.max.x + more, middle));
        let wide = area.max.y - area.min.y + 2 * more;
        let all = Item::segment(line, wide, demand.net, layer);
        let gap = lenient(&demand.too_close);
        let search = Search { clearance: Some(&gap), ..Search::default() };
        for hit in world.hits(self.node, &(&all).into(), &search) {
            let gap = hit.clearance + extra;
            let hull = world.hull(hit.item, gap, demand.width, layer);
            let r = hull.bounds();
            let price = self.price(hit.item).saturating_mul(grid.step as u32);
            let range = |a: Nm, b: Nm, from: Nm, first: i32, last: i32| {
                ((a - from).div_euclid(grid.step)).max(first)..=((b - from) / grid.step).min(last)
            };
            let columns = range(r.min.x, r.max.x, grid.origin.x, first.x, last.x);
            for y in range(r.min.y, r.max.y, grid.origin.y, first.y, last.y) {
                for x in columns.clone() {
                    let i = (y * grid.across + x) as usize;
                    if floor.cost[i] != CLOSED && hull.contains(grid.place(i)) {
                        floor.cost[i] = floor.cost[i].saturating_add(price);
                    }
                }
            }
        }
    }

    /// Pads of the same net without a hole. Vias don't belong into them.
    fn own_pads(&self, grid: &Grid) -> Vec<ItemId> {
        let world = self.world;
        let mut all: Vec<ItemId> = Vec::new();
        for layer in [0, self.mend.layers - 1] {
            all.extend(world.around(self.node, &grid.area(), layer).into_iter().filter(|&id| {
                let item = world.item(id.whole());
                !id.is_hole() && item.kind == Kinds::SOLID && item.net == self.demand.net
            }));
        }
        all.sort_unstable();
        all.dedup();
        all
    }

    fn may_drill_at(&self, p: Pt, own_pads: &[ItemId]) -> bool {
        let Some((diameter, _)) = self.mend.via_size(self.world, self.demand.net) else { return false };
        let disc = ecad_shape::Shape::Circle { center: p, radius: diameter / 2 };
        !own_pads.iter().any(|&id| {
            let item = self.world.item(id);
            item.layers.iter().take(1).any(|l| item.shape_on(l).touches(&disc, 0))
        })
    }

    /// What a via there costs besides its usual price.
    fn via_cost(&self, p: Pt, own_pads: &[ItemId]) -> u32 {
        if !self.may_drill_at(p, own_pads) {
            return CLOSED;
        }
        let (world, net) = (self.world, self.demand.net);
        let Some((diameter, drill)) = self.mend.via_size(world, net) else { return CLOSED };
        let all = Layers::new(0, self.mend.layers - 1);
        let via = Item::via(p, all, diameter, drill, net, ViaKind::Through);
        let hits = world.hits(self.node, &(&via).into(), &Search::default());
        hits.iter().fold(0u32, |sum, hit| {
            sum.saturating_add(self.price(hit.item).saturating_mul(diameter as u32))
        })
    }

    fn is_plane_below(&self, p: Pt) -> bool {
        (0..self.mend.layers).any(|l| touches_plane(self.world, p, l, self.demand.net))
    }
}
