//! How long connections are, as rules about lengths see them: the way that a signal takes, which
//! goes straight to the middle of each pad and via, and only through the part of a via between the
//! layers that it joins.

use crate::Network;
use ecad_board::{Layer, PadKind, Via};
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::{Fit, PolySet, Segment, length};
use ecad_rules::{Item, Rules, TuningProfile};
use ecad_sexpr::NodeId;
use ecad_shape::{ArcLine, Round, Shape, Stack, Tree, nearest_to};
use std::collections::{HashMap, HashSet, VecDeque};

/// The length of some copper of one net.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Length {
    pub tracks: i64,
    /// Zero if the board is set up to ignore the height of vias.
    pub vias: i64,
    /// Inside of the parts, from the pad to the chip.
    pub parts: i64,
    pub via_count: usize,
    pub delay: Delay,
}

/// How long signals need, in attoseconds. All zero if the net has no tuning profile.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Delay {
    pub tracks: i64,
    pub vias: i64,
    pub parts: i64,
}

impl Length {
    pub fn total(&self) -> i64 {
        self.tracks + self.vias + self.parts
    }
}

impl Delay {
    pub fn total(&self) -> i64 {
        self.tracks + self.vias + self.parts
    }
}

/// Measures the copper of a board.
pub struct Lengths<'n, 'a> {
    network: &'n Network<'a>,
    rules: &'n Rules,
    stack: Stack,
    /// The place of each item in the network.
    places: HashMap<NodeId, usize>,
}

/// Tracks that follow each other on a layer.
struct Line {
    layer: Layer,
    parts: VecDeque<Part>,
}

#[derive(Clone, Copy)]
enum Part {
    Straight(Segment),
    Arc(ArcLine),
}

/// KiCad cuts arcs only at some of their points, which are this close to the true curve.
const ARC_ERROR: Nm = 1000;

impl<'n, 'a> Lengths<'n, 'a> {
    pub fn new(network: &'n Network<'a>, rules: &'n Rules) -> Lengths<'n, 'a> {
        let items = network.contacts.items.iter().enumerate();
        let places = items.filter_map(|(i, c)| Some((c.item.node()?, i))).collect();
        Lengths { network, rules, stack: Stack::new(network.contacts.outlines.board), places }
    }

    /// The length of some tracks, vias and pads of one net together.
    pub fn of(&self, items: &[Item<'_>]) -> Length {
        let mut lines: Vec<Line> = items.iter().filter_map(|i| Line::new(*i)).collect();
        let vias: Vec<&Via> = items.iter().filter_map(|i| if let Item::Via(v) = i { Some(*v) } else { None }).collect();
        let around = |v: &&Via| Rect::of([v.position]).grown(v.largest_size() / 2);
        let near = Tree::new(&vias.iter().map(around).collect::<Vec<_>>());
        let profile = items.iter().find_map(|i| self.rules.tuning_profile(i.net()?));
        let spans = self.spans(&lines, &vias, &near);
        let mut sum = Length { via_count: vias.len(), ..Length::default() };
        for (v, (from, to)) in vias.iter().zip(spans) {
            sum.vias += self.height(from, to);
            sum.delay.vias += profile.map_or(0, |p| self.via_delay(p, v, from, to));
        }

        join(&mut lines);
        lines.iter_mut().for_each(|l| l.enter_vias(&vias, &near));
        let mut pads: HashMap<Pt, Vec<Item>> = HashMap::new();
        for &pad in items {
            let Item::Pad(_, p) = pad else { continue };
            pads.entry(p.position).or_default().push(pad);
            sum.parts += i64::from(self.inside(pad, "die_length"));
            sum.delay.parts += profile.map_or(0, |_| i64::from(self.inside(pad, "die_delay")));
        }
        lines.iter_mut().for_each(|l| self.enter_pads(l, &pads));
        for line in &lines {
            let length = line.length();
            sum.tracks += length;
            sum.delay.tracks += profile.map_or(0, |p| track_delay(p, line.layer, length));
        }
        sum
    }

    /// From layer to layer inside of a via.
    pub fn height(&self, from: Layer, to: Layer) -> i64 {
        let counts = self.rules.settings.setup.via_height_in_length && from != to;
        if counts { i64::from(self.stack.distance(from, to)) } else { 0 }
    }

    pub fn via_delay(&self, profile: &TuningProfile, via: &Via, from: Layer, to: Layer) -> i64 {
        if !profile.has_delays || !self.rules.settings.setup.via_height_in_length {
            return 0;
        }
        let sorted = |a: Layer, b: Layer| if a.copper_depth() > b.copper_depth() { (b, a) } else { (a, b) };
        let ((from, to), (top, bottom)) = (sorted(from, to), sorted(via.top, via.bottom));
        let key = [from, to, top, bottom].map(Some);
        let own = profile.via_delays.iter().rev().find(|d| d.0 == key).map(|d| i64::from(d.1));
        own.unwrap_or_else(|| (f64::from(profile.via_delay) * (self.height(from, to) as f64 / 1e6)) as i64)
    }

    /// What the file says about the way from a pad to the chip.
    fn inside(&self, pad: Item<'_>, what: &str) -> i32 {
        let doc = &self.network.contacts.outlines.board.doc;
        let value = pad.node().and_then(|n| doc.find(n, what)).and_then(|n| doc.arg(n, 0));
        value.and_then(|v| ecad_geom::parse_mm(&doc.text(v))).unwrap_or(0)
    }

    /// The layers between which a signal goes through each via.
    fn spans(&self, lines: &[Line], vias: &[&Via], near: &Tree) -> Vec<(Layer, Layer)> {
        let mut layers: Vec<HashSet<Layer>> = vec![HashSet::new(); vias.len()];
        for line in lines {
            for end in line.ends() {
                for i in near.find(&Rect::of([end])) {
                    if vias[i].position == end || disk(vias[i], line.layer).contains(end) {
                        layers[i].insert(line.layer);
                    }
                }
            }
        }
        for (v, layers) in vias.iter().zip(&mut layers) {
            layers.extend(self.pad_layer(v));
        }
        let ends = |(v, all): (&&Via, HashSet<Layer>)| {
            let depth = |l: &Layer| l.copper_depth();
            let first = all.iter().copied().min_by_key(depth).unwrap_or(v.top);
            (first, all.iter().copied().max_by_key(depth).unwrap_or(first))
        };
        vias.iter().zip(layers).map(ends).collect()
    }

    /// The layer on which the first pad that a via touches takes the signal further.
    fn pad_layer(&self, via: &Via) -> Option<Layer> {
        let contacts = &self.network.contacts;
        let place = *self.places.get(&via.node)?;
        contacts.links[place].iter().find_map(|&i| match contacts.items[i as usize].item {
            Item::Pad(f, p) if matches!(p.kind, PadKind::ThroughHole | PadKind::Mechanical) => Some(f.side),
            Item::Pad(_, p) => p.layers.iter().filter(|l| l.is_copper()).min_by_key(|l| l.copper_depth()),
            _ => None,
        })
    }

    /// Straightens the parts of a line that lie in the pads at its ends.
    fn enter_pads(&self, line: &mut Line, pads: &HashMap<Pt, Vec<Item<'_>>>) {
        // What lies in one pad can end in the middle of another one afterwards.
        let mut done: HashSet<NodeId> = HashSet::new();
        loop {
            let at_ends = line.ends().into_iter().filter_map(|p| pads.get(&p)).flatten();
            let next = at_ends.copied().find(|p| p.node().is_some_and(|n| !done.contains(&n)));
            let Some(pad) = next else { return };
            done.extend(pad.node());
            let (Item::Pad(_, p), outlines) = (pad, self.network.contacts.outlines) else { continue };
            if !outlines.has_copper(pad, line.layer) {
                continue;
            }
            let copper = outlines.polygons(pad, line.layer, 0, Fit::Inside);
            line.enter(p.position, |p| copper.contains(p), |out, last, arc| meet_pad(&copper, out, last, arc));
        }
    }
}

pub fn track_delay(profile: &TuningProfile, layer: Layer, length: i64) -> i64 {
    let own = profile.layers.iter().rev().find(|l| l.layer == Some(layer));
    let per_mm = own.filter(|_| profile.has_delays).map_or(0, |l| l.delay);
    (f64::from(per_mm) * (length as f64 / 1e6)) as i64
}

/// The copper of a via on a layer, there or not.
fn disk(via: &Via, layer: Layer) -> Shape {
    Shape::Circle { center: via.position, radius: via.size_on(layer) / 2 }
}

/// Where a line that leaves a pad crosses its edge.
fn meet_pad(copper: &PolySet, outside: Pt, inside: Pt, arc: Option<&ArcLine>) -> Option<Pt> {
    let edges = || copper.rings().flat_map(|r| ecad_poly::edges(r));
    if let Some(arc) = arc {
        let on_edge = edges().flat_map(|e| arc.cross_line(&e).filter(move |p| e.hits(*p, 1)).collect::<Vec<_>>());
        let found = on_edge.min_by_key(|p| p.distance_sq(inside));
        if found.is_some() {
            return found;
        }
    }
    let way = Segment { a: outside, b: inside };
    edges().find(|e| e.distance_sq(&way) == 0).map(|e| nearest_to(&e, &way))
}

/// Joins the lines that meet where nothing else ends.
fn join(lines: &mut Vec<Line>) {
    let mut ends: HashMap<(Pt, Layer), Vec<usize>> = HashMap::new();
    for (i, line) in lines.iter().enumerate() {
        for end in line.ends() {
            let all = ends.entry((end, line.layer)).or_default();
            if all.last() != Some(&i) {
                all.push(i);
            }
        }
    }
    let mut rest: Vec<Option<Line>> = std::mem::take(lines).into_iter().map(Some).collect();
    for i in 0..rest.len() {
        let Some(mut line) = rest[i].take() else { continue };
        let mut take = |at: Pt| match ends.get(&(at, line.layer)).map(Vec::as_slice) {
            Some(&[a, b]) => rest[a].take().or_else(|| rest[b].take()),
            _ => None,
        };
        loop {
            let [first, _] = line.parts.front().map_or_else(Default::default, Part::ends);
            let before = take(first);
            let is_last = before.is_none();
            if let Some(mut other) = before {
                if other.ends()[0] == first {
                    other.turn();
                }
                other.parts.into_iter().rev().for_each(|p| line.parts.push_front(p));
            }
            let [_, last] = line.parts.back().map_or_else(Default::default, Part::ends);
            match take(last) {
                Some(mut other) => {
                    if other.ends()[0] != last {
                        other.turn();
                    }
                    line.parts.extend(other.parts);
                }
                None if is_last => break,
                None => {}
            }
        }
        lines.push(line);
    }
}

impl Line {
    fn new(item: Item<'_>) -> Option<Line> {
        let Item::Track(t) = item else { return None };
        let straight = Part::Straight(Segment { a: t.start, b: t.end });
        let part = t.arc().map_or(straight, |a| Part::Arc(ArcLine::new(a, t.width)));
        Some(Line { layer: t.layer, parts: VecDeque::from([part]) })
    }

    fn ends(&self) -> [Pt; 2] {
        let end = |part: Option<&Part>, i: usize| part.map_or_else(Pt::default, |p| p.ends()[i]);
        [end(self.parts.front(), 0), end(self.parts.back(), 1)]
    }

    fn turn(&mut self) {
        self.parts = self.parts.iter().rev().map(Part::turned).collect();
    }

    fn length(&self) -> i64 {
        self.parts.iter().map(Part::length).sum()
    }

    /// Straightens the parts that lie in the vias at its ends.
    fn enter_vias(&mut self, vias: &[&Via], near: &Tree) {
        let mut next = 0;
        loop {
            let at_ends = self.ends().into_iter().flat_map(|p| near.find(&Rect::of([p])));
            let Some(i) = at_ends.filter(|&i| i >= next).min() else { return };
            next = i + 1;
            let (via, disk) = (vias[i], disk(vias[i], self.layer));
            let edge = Round { center: via.position, radius: via.size_on(self.layer) / 2 };
            let meet = |outside: Pt, inside: Pt, _: Option<&ArcLine>| {
                edge.cross(&Segment { a: outside, b: inside }).min_by_key(|p| p.distance_sq(outside))
            };
            self.enter(via.position, |p| disk.contains(p), meet);
        }
    }

    /// Lets the end that is inside of something go straight to its middle from where it enters.
    fn enter(
        &mut self,
        middle: Pt,
        holds: impl Fn(Pt) -> bool,
        meet: impl Fn(Pt, Pt, Option<&ArcLine>) -> Option<Pt>,
    ) {
        let is_inside = self.ends().map(&holds);
        if is_inside == [false, false] {
            return;
        }
        let turned = !is_inside[0];
        if turned {
            self.turn();
        }
        if let Some((i, part, k)) = self.parts.iter().enumerate().find_map(|(i, part)| {
            let outside = part.points().iter().skip(1).position(|&p| !holds(p))?;
            Some((i, *part, outside + 1))
        }) {
            let points = part.points();
            let arc = if let Part::Arc(a) = &part { Some(a) } else { None };
            let edge = meet(points[k], points[k - 1], arc);
            self.parts.drain(..=i);
            if let Some(a) = arc.filter(|_| k + 1 < points.len()) {
                self.parts.push_front(Part::Arc(a.part(points[k], a.arc.end)));
            }
            let way = [Some(middle), edge, Some(points[k])].into_iter().flatten().collect::<Vec<_>>();
            for s in way.windows(2).rev() {
                self.parts.push_front(Part::Straight(Segment { a: s[0], b: s[1] }));
            }
        }
        if turned {
            self.turn();
        }
    }
}

impl Part {
    fn ends(&self) -> [Pt; 2] {
        match self {
            Part::Straight(s) => [s.a, s.b],
            Part::Arc(a) => [a.arc.start, a.arc.end],
        }
    }

    fn turned(&self) -> Part {
        match self {
            Part::Straight(s) => Part::Straight(Segment { a: s.b, b: s.a }),
            Part::Arc(a) => Part::Arc(a.reversed()),
        }
    }

    fn points(&self) -> Vec<Pt> {
        match self {
            Part::Straight(s) => vec![s.a, s.b],
            Part::Arc(a) => a.points(ARC_ERROR),
        }
    }

    /// Rounded for each part, as KiCad does.
    fn length(&self) -> i64 {
        match self {
            Part::Straight(s) => i64::from(length(s.b - s.a)),
            Part::Arc(a) => a.length() as i64,
        }
    }
}
