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
use crate::joints::{Cluster, Island, Joints, here, is_fixed, place_of};
use crate::line::Line;
use crate::optimize::{Effort, Optimizer};
use crate::seg::{between, box_of, distance, dot, seg};
use crate::world::{Along, ItemId, NodeId, Search, World};
use ecad_board::ViaKind;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::Segment;
use ecad_shape::Shape;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::time::Instant;

/// Something that a piece of a net has to stay joined to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anchor {
    /// A pad, or something else that is not taken up.
    Thing(ItemId),
    /// A piece of poured copper.
    Pour(Island),
}

/// Two parts of a net that have to be joined.
#[derive(Clone, Debug)]
pub struct Demand {
    pub net: Net,
    pub width: Nm,
    /// Where it is tight, it may be as thin as this.
    pub least: Nm,
    pub ends: [Anchor; 2],
    /// Where to start if both are poured copper.
    pub near: Pt,
    /// Things that may be closer than the rules want, because they were so right from the start.
    pub too_close: Vec<u64>,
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
    least: Nm,
    anchors: Vec<Anchor>,
    near: Pt,
    too_close: Vec<u64>,
}

pub struct Mend {
    layers: i16,
    pub joints: Joints,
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
const MOST_TAKEN: u32 = 200;
/// Steps in one direction.
const SIDE: Nm = 320;
/// What is there is looked up for squares with so many steps.
const TILE: i32 = 16;

const CLOSED: u32 = u32::MAX;
const NOWHERE: u32 = u32::MAX;

impl Mend {
    pub fn new(joints: Joints, corners: CornerMode, until: Instant) -> Mend {
        Mend {
            layers: joints.layers,
            joints,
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

    /// Takes something up without a need to join again what it joined.
    pub fn take_off(&mut self, world: &mut World, node: NodeId, id: ItemId) -> bool {
        self.start();
        let is_off = self.take_up(world, node, id);
        self.cut_tips(world, node);
        is_off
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
        let near = line.chain.last();
        let (net, width) = (line.net, line.width);
        let fixed = here(world, node, line.chain.first(), line.layer(), net);
        let least = self.joints.thinnest(world, node, &fixed).map_or(width, |w| w.min(width));
        self.demands.push_back(Demand { net, width, least, ends, near, too_close });
        self.settle(world, node)
    }

    /// Joins two parts of a net. The branch is only good if this gives true.
    pub fn join(&mut self, world: &mut World, node: NodeId, net: Net, near: Pt, ends: [Anchor; 2]) -> bool {
        self.start();
        let Some(width) = self.usual_width(world, net) else { return false };
        let from = ends.iter().filter_map(|a| if let Anchor::Thing(id) = a { Some(*id) } else { None });
        let from: Vec<ItemId> = from.collect();
        let least = self.joints.thinnest(world, node, &from).map_or(width, |w| w.min(width));
        self.demands.push_back(Demand { net, width, least, ends, near, too_close: Vec::new() });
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
        let net = demand.net;
        let start = |anchor: Anchor| {
            let mut all = match anchor {
                Anchor::Thing(id) => self.joints.cluster(world, node, &[id], usize::MAX),
                Anchor::Pour(i) => Cluster { items: Vec::new(), pad: None, islands: vec![i] },
            };
            all.islands = self.joints.linked(world, node, net, &all.islands);
            all
        };
        let [mut from, mut to] = demand.ends.map(start);
        let is_same = |a: &Cluster, b: &Cluster| {
            a.items.iter().any(|id| b.items.contains(id))
                || a.islands.iter().any(|i| b.islands.contains(i))
        };
        if is_same(&from, &to) {
            return true;
        }
        // Tracks can join poured copper too, which takes longer to find out.
        if !from.islands.is_empty() && !to.islands.is_empty() {
            let all = self.joints.whole(world, node, net, &from.items, &from.islands);
            if is_same(&all, &to) {
                return true;
            }
            from.islands = all.islands;
            to = self.joints.whole(world, node, net, &to.items, &to.islands);
        }
        // Poured copper is easy to hit.
        if to.islands.is_empty() && !from.islands.is_empty() {
            std::mem::swap(&mut from, &mut to);
        }
        let near = demand.near;
        let ports = match from.items.is_empty() {
            true => self.ports_on(world, net, &from.islands, near),
            false => self.ports(world, &from, near),
        };
        let goals = Goals { ports: self.ports(world, &to, near), islands: to.islands };
        let thin = Demand { width: demand.least, ..demand.clone() };
        let is_thinner = demand.least < demand.width;
        for demand in [Some(demand), is_thinner.then_some(&thin)].into_iter().flatten() {
            for wider in [1, 3] {
                let look = Look { mend: self, world, node, demand, wider };
                let Some(way) = look.find(&ports, &goals) else { continue };
                return self.put(world, node, demand, way);
            }
        }
        false
    }

    /// Places on poured copper around a point.
    fn ports_on(&self, world: &World, net: Net, islands: &[Island], near: Pt) -> Vec<Port> {
        const RINGS: i32 = 12;
        let step = self.via_size(world, net).map_or(300_000, |v| v.0 / 2);
        let mut out = Vec::new();
        for (x, y) in (-RINGS..=RINGS).flat_map(|x| (-RINGS..=RINGS).map(move |y| (x, y))) {
            let at = near + pt(x * step, y * step);
            for layer in 0..self.layers {
                let here = self.joints.at_point(world, at, layer, net);
                if here.iter().any(|i| islands.contains(i)) {
                    out.push(Port { at, layer });
                }
            }
        }
        out
    }

    /// All places near a point where a track of a piece of a net can be joined.
    fn ports(&self, world: &World, cluster: &Cluster, near: Pt) -> Vec<Port> {
        const APART: Nm = 200_000;
        const MOST: usize = 4000;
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
        if out.len() > MOST {
            out.sort_by_key(|p| distance(p.at, near));
            out.truncate(MOST);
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
        let gap = lenient(world, &demand.too_close);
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
        drop(gap);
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
            let gap = lenient(world, &demand.too_close);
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
            let joined = self.joints.cluster(world, node, &[id], usize::MAX);
            left.retain(|id| !joined.items.contains(id));
            let pads = joined.items.iter().filter(|&&id| is_fixed(world.item(id)));
            let mut anchors: Vec<Anchor> = pads.copied().map(Anchor::Thing).collect();
            anchors.extend(joined.islands.iter().map(|&i| Anchor::Pour(i)));
            let item = world.item(id);
            *self.taken.entry(item.net).or_default() += 1;
            let least = self.joints.thinnest(world, node, &[id]);
            let width = least.or_else(|| self.usual_width(world, item.net)).unwrap_or(0);
            let (least, near, too_close) = (width, place_of(item), Vec::new());
            out.groups.push(Group { net: item.net, width, least, anchors, near, too_close });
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
            {
                self.reseat(world, node, via);
            }
        }
        for group in taken.groups {
            let mut left = group.anchors;
            let mut first: Option<(Anchor, Vec<Island>)> = None;
            while let Some(&anchor) = left.first() {
                let mut found = match anchor {
                    Anchor::Pour(i) => Cluster { items: Vec::new(), pad: None, islands: vec![i] },
                    Anchor::Thing(id) => self.joints.cluster(world, node, &[id], usize::MAX),
                };
                found.islands = self.joints.linked(world, node, group.net, &found.islands);
                left.retain(|a| match a {
                    Anchor::Thing(id) => !found.items.contains(id),
                    Anchor::Pour(i) => !found.islands.contains(i),
                });
                match &first {
                    None => first = Some((anchor, found.islands)),
                    Some((_, islands)) if islands.iter().any(|i| found.islands.contains(i)) => {}
                    Some((one, _)) => self.demands.push_back(Demand {
                        net: group.net,
                        width: group.width,
                        least: group.least,
                        ends: [*one, anchor],
                        near: group.near,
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
        let is_free = |world: &World, side: Segment| {
            let gap = lenient(world, too_close);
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
            return self.joints.at_point(world, p, layer, net).first().map(|&i| Anchor::Pour(i));
        }
        let found = self.joints.cluster(world, node, &start, 1);
        match found.pad {
            Some(pad) => Some(Anchor::Thing(pad)),
            None => found.islands.first().map(|&i| Anchor::Pour(i)),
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
                let is_on_plane = !self.joints.islands_at(world, world.item(via)).is_empty();
                let is_useless = joined.iter().all(|j| j.0 == joined[0].0);
                if is_useless && !is_on_plane && !world.item(via).is_locked() {
                    if std::env::var_os("MEND").is_some() { println!("        CUT VIA {p:?} {joined:?}"); }
                    world.remove(node, via);
                    tips.extend(joined.first().map(|j| (p, j.0, net)));
                }
                continue;
            }
            let [id] = *all else { continue };
            let item = world.item(id);
            if item.is_locked() || !self.joints.at_point(world, p, layer, net).is_empty() {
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

    /// For what has no track any more.
    fn usual_width(&self, world: &World, net: Net) -> Option<Nm> {
        let from_via = || self.via_size(world, net).map(|(diameter, _)| diameter / 2);
        self.joints.usual_width(world, net).or_else(from_via)
    }
}

/// What was too close from the start may stay so, but not come closer.
fn lenient<'a>(world: &'a World, too_close: &'a [u64]) -> impl Fn(&Thing, &Thing) -> Option<Nm> + 'a {
    move |a: &Thing, b: &Thing| world.old_gap(a, b, |uid| too_close.contains(&uid))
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

/// Where a way may end.
struct Goals {
    ports: Vec<Port>,
    islands: Vec<Island>,
}

/// What wants to be somewhere.
#[derive(Clone, Copy)]
enum Probe {
    /// On a layer.
    Track(i16),
    /// With its diameter and drill.
    Via((Nm, Nm)),
}

/// What it costs to be somewhere, as far as that is known.
struct Maps {
    floors: Vec<Option<Floor>>,
    /// For vias.
    drills: Floor,
}

/// How long a diagonal step is.
fn diagonal(step: u32) -> u32 {
    step / 1000 * 1415
}

/// For each place on each layer, how far it is to the nearest end if nothing is in the way.
fn far_from(grid: &Grid, ends: &[u32], layers: usize) -> Vec<u32> {
    let (count, step) = (grid.size(), grid.step as u32);
    let slant = diagonal(step).min(2 * step);
    let mut out: Vec<u32> = ends.iter().map(|&e| if e == NOWHERE { u32::MAX } else { 0 }).collect();
    let mut any = vec![u32::MAX; count];
    for layer in 0..layers {
        let own = &mut out[layer * count..(layer + 1) * count];
        if own.iter().all(|&d| d == u32::MAX) {
            continue;
        }
        let near = |own: &[u32], cell: usize, sides: [(i32, i32); 4]| {
            let (x, y) = (cell as i32 % grid.across, cell as i32 / grid.across);
            let all = sides.into_iter().filter_map(|(dx, dy)| {
                let long = if dx != 0 && dy != 0 { slant } else { step };
                grid.cell(x + dx, y + dy).map(|c| own[c].saturating_add(long))
            });
            all.min().unwrap_or(u32::MAX).min(own[cell])
        };
        for cell in 0..count {
            own[cell] = near(own, cell, [(-1, 0), (-1, -1), (0, -1), (1, -1)]);
        }
        for cell in (0..count).rev() {
            own[cell] = near(own, cell, [(1, 0), (1, 1), (0, 1), (-1, 1)]);
        }
        any.iter_mut().zip(own.iter()).for_each(|(a, &d)| *a = d.min(*a));
    }
    for (state, far) in out.iter_mut().enumerate() {
        *far = (*far).min(any[state % count].saturating_add(VIA as u32));
    }
    out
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
    fn find(&self, ports: &[Port], goals: &Goals) -> Option<Way> {
        /// So often it looks for another place for a via.
        const TRIES: usize = 12;
        let mut no_via: Vec<Pt> = Vec::new();
        let grid = self.grid(ports, &goals.ports)?;
        let mut maps = Maps {
            floors: (0..self.mend.layers).map(|_| None).collect(),
            drills: self.floor(&grid, 0),
        };
        for _ in 0..TRIES {
            let way = self.find_with(&grid, &mut maps, ports, goals, &no_via)?;
            // Holes are only looked at here, as that takes longer.
            let bad = way.vias.iter().filter(|&&p| !self.has_room_for_via(p));
            let old = no_via.len();
            no_via.extend(bad);
            if no_via.len() == old {
                return Some(way);
            }
        }
        None
    }

    fn find_with(
        &self,
        grid: &Grid,
        maps: &mut Maps,
        ports: &[Port],
        goals: &Goals,
        no_via: &[Pt],
    ) -> Option<Way> {
        let (goals, islands) = (&goals.ports, &goals.islands);
        let to_plane = !islands.is_empty();
        let Maps { floors, drills } = maps;
        let count = grid.size();
        let layers = self.mend.layers as usize;
        let via_size = self.mend.via_size(self.world, self.demand.net);
        let total = count * layers;
        let mut best = vec![CLOSED; total];
        let mut before = vec![NOWHERE; count * layers];
        let mut ends = vec![NOWHERE; count * layers];
        let is_inside = |p: &&Port| grid.area().contains(p.at);
        let cost_at = |floors: &mut Vec<Option<Floor>>, layer: usize, cell: usize| {
            let floor = floors[layer].get_or_insert_with(|| self.floor(grid, layer as i16));
            self.look_at(grid, Probe::Track(layer as i16), floor, cell);
            floor.cost[cell]
        };
        for (i, goal) in goals.iter().enumerate().filter(|(_, p)| is_inside(p)) {
            let on = goal.layer as usize;
            let is_tight = grid.near(goal.at).any(|cell| cost_at(floors, on, cell) == CLOSED);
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
        let own_pads = self.own_pads(grid);
        // How far it is to the goals at least, on each layer.
        let far = if to_plane { Vec::new() } else { far_from(grid, &ends, layers) };
        let left = |state: usize| far.get(state).copied().unwrap_or(0);
        let mut open = BinaryHeap::new();
        let first = u32::MAX / 2;
        for (i, port) in ports.iter().enumerate().filter(|(_, p)| is_inside(p)) {
            let on = port.layer as usize;
            let is_tight = grid.near(port.at).any(|cell| cost_at(floors, on, cell) == CLOSED);
            for cell in grid.near(port.at) {
                let state = port.layer as usize * count + cell;
                let extra = cost_at(floors, on, cell);
                if extra == CLOSED
                    || (is_tight && !self.is_linked(port.at, grid.place(cell), port.layer))
                {
                    continue;
                }
                let cost = (distance(port.at, grid.place(cell)) as u32).saturating_add(extra);
                if cost < best[state] {
                    best[state] = cost;
                    before[state] = first + i as u32;
                    open.push(Reverse((cost.saturating_add(left(state)), cost, state)));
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
                let Some(size) = via_size else { continue };
                self.look_at(grid, Probe::Via(size), drills, cell);
                let via = drills.cost[cell];
                if via == CLOSED || no_via.contains(&here) || !self.may_drill_at(here, &own_pads) {
                    continue;
                }
                if to_plane && (0..layers).any(|l| self.is_poured(here, l as i16, islands)) {
                    found = Some((state, None, true));
                    break;
                }
                let cost = cost.saturating_add(VIA as u32).saturating_add(via);
                for l in (0..layers).filter(|&l| l != layer) {
                    let next = l * count + cell;
                    if cost >= best[next] {
                        continue;
                    }
                    if cost_at(floors, l, cell) == CLOSED {
                        continue;
                    }
                    best[next] = cost;
                    before[next] = state as u32;
                    open.push(Reverse((cost.saturating_add(left(next)), cost, next)));
                }
                continue;
            }
            if ends[state] != NOWHERE {
                found = Some((state, Some(ends[state]), false));
                break;
            }
            let here = grid.place(cell);
            if to_plane && self.is_poured(here, layer as i16, islands) {
                found = Some((state, None, false));
                break;
            }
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
                let extra = cost_at(floors, layer, next);
                if extra == CLOSED {
                    continue;
                }
                let long = grid.step as u32;
                let long = if dir.is_diagonal() { diagonal(long) } else { long };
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
                    open.push(Reverse((cost.saturating_add(left(next_state)), cost, next_state)));
                }
            }
            // Through to the other layers. Whether there is room is only asked if that is needed.
            let base = cost.saturating_add(VIA as u32);
            let is_worth = layers > 1
                && (to_plane || (0..layers).any(|l| l != layer && base < best[l * count + cell]));
            if is_worth {
                let left = (0..layers).filter(|&l| l != layer).map(|l| left(l * count + cell));
                let left = left.min().unwrap_or(0);
                open.push(Reverse((base.saturating_add(left), cost, total + state)));
            }
        }
        if std::env::var_os("MEND").is_some() {
            println!("        {} ports {} goals plane {to_plane} grid {}x{} step {} looks {looks} found {}", ports.len(), goals.len(), grid.across, grid.down, grid.step, found.is_some());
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
        let gap = lenient(self.world, &demand.too_close);
        let search = Search { filter: Some(&is_fixed), clearance: Some(&gap), ..Search::any(Kinds::ANY) };
        self.world.line_hit(self.node, &line, &search).is_none()
    }

    /// The grid around the nearest places of both sides.
    fn grid(&self, ports: &[Port], goals: &[Port]) -> Option<Grid> {
        let width = self.demand.width;
        let first = ports.iter().min_by_key(|p| distance(p.at, self.demand.near))?.at;
        let mut pair = (i64::MAX, first, first);
        for a in ports {
            for b in goals {
                let off = between(a.at, b.at);
                let off = dot(off, off);
                if off < pair.0 {
                    pair = (off, a.at, b.at);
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
            || item.net == self.demand.net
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
    fn look_at(&self, grid: &Grid, probe: Probe, floor: &mut Floor, cell: usize) {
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
        let extra = if let Probe::Track(_) = probe { grid.step * 3 / 10 + 1 } else { 0 };
        // One that covers all places at once.
        let covers = |width: Nm| {
            let more = width / 2 + extra;
            let line = seg(pt(area.min.x - more, middle), pt(area.max.x + more, middle));
            Shape::Track { line, width: area.max.y - area.min.y + 2 * more }
        };
        let (all, layers) = match probe {
            Probe::Track(layer) => {
                let mut all = Item::segment(seg(area.min, area.max), demand.width, demand.net, layer);
                all.shape = covers(demand.width);
                (all, Layers::one(layer))
            }
            Probe::Via((diameter, drill)) => {
                let layers = Layers::new(0, self.mend.layers - 1);
                let kind = ViaKind::Through;
                let mut all = Item::via(area.min, layers, diameter, drill, demand.net, kind);
                all.shape = covers(diameter);
                if let Some(via) = &mut all.via {
                    via.discs = vec![(0, covers(diameter))];
                }
                if let Some(hole) = &mut all.hole {
                    hole.shape = covers(drill);
                }
                (all, layers)
            }
        };
        let gap = lenient(self.world, &demand.too_close);
        let search = Search { clearance: Some(&gap), ..Search::default() };
        let mut priced: HashSet<ItemId> = HashSet::new();
        for hit in world.hits(self.node, &(&all).into(), &search) {
            let gap = hit.clearance + extra;
            let layer = world.thing(hit.item).layers().shared(layers).start;
            let (width, steps) = match probe {
                Probe::Track(_) => (demand.width, grid.step),
                Probe::Via((diameter, drill)) => {
                    (if hit.is_of_hole() { drill } else { diameter }, diameter)
                }
            };
            let hull = world.hull(hit.item, gap, width, layer);
            let r = hull.bounds();
            let price = self.price(hit.item).saturating_mul(steps as u32);
            // Its hole does not cost more.
            if price < CLOSED && !priced.insert(hit.item.whole()) {
                continue;
            }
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

    /// Whether nothing fixed is in the way of a via, also of its hole.
    fn has_room_for_via(&self, p: Pt) -> bool {
        let (world, net) = (self.world, self.demand.net);
        let Some((diameter, drill)) = self.mend.via_size(world, net) else { return false };
        let all = Layers::new(0, self.mend.layers - 1);
        let via = Item::via(p, all, diameter, drill, net, ViaKind::Through);
        let is_fixed = |id: ItemId, _: &Thing| self.price(id) == CLOSED;
        let search = Search { filter: Some(&is_fixed), ..Search::default() };
        let is_free = |t: &Thing| world.hits(self.node, t, &search).is_empty();
        is_free(&(&via).into()) && Thing::hole_of(&via).is_none_or(|h| is_free(&h))
    }

    fn is_poured(&self, p: Pt, layer: i16, islands: &[Island]) -> bool {
        let here = self.mend.joints.at_point(self.world, p, layer, self.demand.net);
        here.iter().any(|i| islands.contains(i))
    }
}
