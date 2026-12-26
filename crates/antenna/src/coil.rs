//! Coils made of the tracks of a board, such as those that a phone reads by NFC.

use crate::band::Band;
use crate::model::{areas, mm, nm, rectangle};
use ecad_advice::Advisor;
use ecad_board::{Board, Layer, NetId};
use ecad_fields::{Bar, Near};
use ecad_geom::{Arc, Geometry, Nm, Pt, Rect};
use ecad_poly::{Fit, PolySet, Segment};
use ecad_roles::PadRef;
use ecad_rules::Item;
use ecad_shape::item::Outlines;
use ecad_sim::Complex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::f64::consts::PI;

/// A track that goes around several times, from one pad to another.
#[derive(Clone, Debug)]
pub struct Coil {
    pub ends: [PadRef; 2],
    pub nets: [NetId; 2],
    /// How often it goes around.
    pub turns: f64,
    /// Of the rectangle around it, in millimetres.
    pub size: [f64; 2],
    pub band: Option<Band>,
    /// What it does as if nothing were near it.
    pub alone: ecad_fields::Coil,
    /// The same with the other copper of the board.
    pub on_board: ecad_fields::Coil,
    /// Between its own turns, in farads. Only about right.
    pub capacitance: f64,
}

impl Coil {
    /// What it does at a frequency: henries, and ohms of losses.
    pub fn of(coil: &ecad_fields::Coil, hertz: f64) -> [f64; 2] {
        let Complex { re, im } = coil.impedance(hertz);
        [im / (2.0 * PI * hertz), re]
    }
}

/// A track that goes around more often than this is meant as a coil.
const TURNS: f64 = 1.5;
/// The same if its name says what it is for.
const NAMED: f64 = 0.8;
/// Smaller ones are shields around something, in millimetres.
const SMALL: f64 = 4.0;
/// Curves are followed in steps of this angle.
const BEND: f64 = PI / 10.0;
/// Nets with more tracks than this are no coils.
const MOST: usize = 4000;

/// A straight piece of copper, or a hole between two layers.
#[derive(Clone, Copy)]
struct Piece {
    ends: [(usize, Pt); 2],
    width: Nm,
}

impl Piece {
    fn is_hole(&self) -> bool {
        self.ends[0].0 != self.ends[1].0
    }
}

fn bent(arc: &Arc) -> Vec<Pt> {
    let Some(c) = arc.circle() else { return vec![arc.start, arc.end] };
    let angle = |p: Pt| (f64::from(p.y) - c.center.y).atan2(f64::from(p.x) - c.center.x);
    let (a, m, b) = (angle(arc.start), angle(arc.mid), angle(arc.end));
    let on = |v: f64| v.rem_euclid(2.0 * PI);
    let whole = if on(m - a) <= on(b - a) { on(b - a) } else { on(b - a) - 2.0 * PI };
    let n = (whole.abs() / BEND).ceil().max(1.0) as usize;
    let mut out = vec![arc.start];
    out.extend((1..n).map(|i| {
        let v = a + whole * i as f64 / n as f64;
        Pt { x: (c.center.x + c.radius * v.cos()).round() as i32, y: (c.center.y + c.radius * v.sin()).round() as i32 }
    }));
    out.push(arc.end);
    out
}

/// All coils of a board.
pub fn coils(advisor: &Advisor, board: &Board) -> Vec<Coil> {
    let layers = advisor.layers();
    let place = |l: Layer| layers.iter().position(|x| *x == l);
    let mut nets: HashMap<NetId, Vec<Piece>> = HashMap::new();
    for t in board.tracks.iter().filter(|t| t.net != NetId::NONE) {
        let Some(layer) = place(t.layer) else { continue };
        let points = t.arc().map_or_else(|| vec![t.start, t.end], |a| bent(&a));
        let pieces = points.windows(2).map(|p| Piece { ends: [(layer, p[0]), (layer, p[1])], width: t.width });
        nets.entry(t.net).or_default().extend(pieces);
    }
    for v in &board.vias {
        if let (Some(a), Some(b), Some(all)) = (place(v.top), place(v.bottom), nets.get_mut(&v.net)) {
            all.push(Piece { ends: [(a, v.position), (b, v.position)], width: v.size_on(v.top) });
        }
    }
    let mut out = Vec::new();
    // Drawn as a footprint, with a net at each end.
    for (i, f) in board.footprints.iter().enumerate() {
        let mut pieces = Vec::new();
        for s in &f.shapes {
            let Some(layer) = layers.iter().position(|l| s.layers.contains(*l)) else { continue };
            let points = match &s.geometry {
                Geometry::Line(a, b) => vec![*a, *b],
                Geometry::Arc(a) => bent(a),
                _ => continue,
            };
            pieces.extend(points.windows(2).map(|p| Piece { ends: [(layer, p[0]), (layer, p[1])], width: s.width }));
        }
        if pieces.len() >= 4 {
            for p in f.pads.iter().filter(|p| p.drill.is_some()) {
                pieces.push(Piece {
                    ends: [(0, p.position), (layers.len() - 1, p.position)],
                    width: p.stack.on(Layer::F_CU).size.x,
                });
            }
            let pads: Vec<PadRef> = (0..f.pads.len()).map(|k| PadRef { part: i as u32, pad: k as u32 }).collect();
            out.extend(wound(advisor, board, &pieces, &pads, Some(i)));
        }
    }
    let mut named: Vec<_> = nets.into_iter().filter(|(_, p)| p.len() >= 4 && p.len() < MOST).collect();
    named.sort_by_key(|n| n.0);
    for (net, pieces) in named {
        let mut pads = Vec::new();
        for (i, f) in board.footprints.iter().enumerate() {
            let own = f.pads.iter().enumerate().filter(|(_, p)| p.net == net);
            pads.extend(own.map(|(k, _)| PadRef { part: i as u32, pad: k as u32 }));
        }
        if (2..=12).contains(&pads.len()) {
            out.extend(wound(advisor, board, &pieces, &pads, None));
        }
    }
    out
}

/// The way between two pads that goes around the most, if that is a coil.
fn wound(advisor: &Advisor, board: &Board, pieces: &[Piece], pads: &[PadRef], part: Option<usize>) -> Option<Coil> {
    let layers = advisor.layers();
    let pad = |r: &PadRef| &board.footprints[r.part as usize].pads[r.pad as usize];
    let pieces = split(pieces);
    // Ends that touch are one point.
    let mut points: Vec<(usize, Pt, Nm)> = Vec::new();
    let mut grid: HashMap<(usize, i32, i32), Vec<usize>> = HashMap::new();
    const CELL: i32 = 500_000;
    let mut number = |(layer, at): (usize, Pt), width: Nm| {
        let near = (width / 2).min(CELL);
        let (x, y) = (at.x.div_euclid(CELL), at.y.div_euclid(CELL));
        for (i, j) in (-1..=1).flat_map(|i| (-1..=1).map(move |j| (i, j))) {
            for &k in grid.get(&(layer, x + i, y + j)).into_iter().flatten() {
                let (_, p, w) = points[k];
                if p.distance(at) <= f64::from(near.min(w)) {
                    return k;
                }
            }
        }
        points.push((layer, at, near));
        grid.entry((layer, x, y)).or_default().push(points.len() - 1);
        points.len() - 1
    };
    let ways: Vec<[usize; 2]> = pieces.iter().map(|p| p.ends.map(|e| number(e, p.width))).collect();
    let mut at: Vec<Vec<(usize, usize)>> = vec![Vec::new(); points.len()];
    for (i, &[a, b]) in ways.iter().enumerate().filter(|(_, w)| w[0] != w[1]) {
        at[a].push((i, b));
        at[b].push((i, a));
    }
    let outlines = Outlines::without_rules(board, 5000);
    let mut starts: Vec<(PadRef, usize)> = Vec::new();
    for r in pads {
        let p = pad(r);
        let item = Item::Pad(&board.footprints[r.part as usize], p);
        for (l, &layer) in layers.iter().enumerate().filter(|(_, l)| p.layers.contains(**l)) {
            let shape = outlines.polygons(item, layer, 0, Fit::Outside);
            let ends = points.iter().enumerate().filter(|(_, q)| q.0 == l && shape.contains(q.1));
            let nearest = ends.min_by(|a, b| a.1.1.distance(p.position).total_cmp(&b.1.1.distance(p.position)));
            starts.extend(nearest.map(|(k, _)| (*r, k)));
        }
    }
    let mut best: Option<(f64, [PadRef; 2], Vec<usize>)> = None;
    for (n, &(first, start)) in starts.iter().enumerate() {
        let mut from: HashMap<usize, (usize, usize)> = HashMap::new();
        let mut open = VecDeque::from([start]);
        while let Some(p) = open.pop_front() {
            for &(piece, far) in &at[p] {
                if far != start && !from.contains_key(&far) {
                    from.insert(far, (piece, p));
                    open.push_back(far);
                }
            }
        }
        for &(last, end) in starts[n + 1..].iter().filter(|s| s.0 != first && s.1 != start) {
            let mut way = vec![end];
            while let Some(&(_, before)) = from.get(way.last()?) {
                way.push(before);
            }
            if way.last() != Some(&start) {
                continue;
            }
            way.reverse();
            let turned = turned(&way.iter().map(|&k| points[k].1).collect::<Vec<_>>());
            let turns = turned.last()?.abs();
            if best.as_ref().is_none_or(|b| b.0 < turns) {
                best = Some((turns, [first, last], way));
            }
        }
    }
    let (turns, ends, way) = best?;
    let mut bounds = Rect::EMPTY;
    // Without the tracks that lead to it.
    let so_far = turned(&way.iter().map(|&k| points[k].1).collect::<Vec<_>>());
    let is_wound = |t: &f64| (0.05..0.95).contains(&(t.abs() / turns));
    let around = way.iter().zip(&so_far).filter(|(_, t)| is_wound(t)).map(|(&k, _)| points[k].1);
    around.for_each(|p| bounds = bounds.union(Rect { min: p, max: p }));
    // A way without any turn winds around nothing.
    if bounds.is_empty() {
        return None;
    }
    let size = [bounds.max.x - bounds.min.x, bounds.max.y - bounds.min.y].map(mm);
    let nets = ends.map(|e| pad(&e).net);
    let band = band(board, &nets, &ends, part);
    let least = if band.is_some_and(|b| b.to < 30e6) { NAMED } else { TURNS };
    if turns < least || size[0].min(size[1]) < SMALL {
        return None;
    }
    let below: Vec<f64> = advisor.lines.stack.between.iter().map(|b| b.height()).collect();
    let height = |layer: usize| below[layer.min(below.len())..].iter().sum::<f64>();
    let mut bars = Vec::new();
    for w in way.windows(2) {
        let i = at[w[0]].iter().find(|n| n.1 == w[1])?.0;
        if !pieces[i].is_hole() {
            let [from, to] = [w[0], w[1]].map(|k| [mm(points[k].1.x), mm(points[k].1.y)]);
            bars.push(Bar { from, to, height: height(points[w[0]].0), width: mm(pieces[i].width) });
        }
    }
    let bars = plain(&bars);
    let thickness = 0.035;
    let alone = ecad_fields::Coil { bars, thickness, near: vec![] };
    let more = nm(0.5 * size[0].max(size[1]));
    let window = bounds.grown(more);
    let own: HashSet<NetId> = nets.into_iter().filter(|n| *n != NetId::NONE).collect();
    let mut near = Vec::new();
    for (l, &layer) in layers.iter().enumerate() {
        let mut all = PolySet::new();
        for i in outlines.on(layer) {
            let is_own = match i {
                // Tracks and pads of the coil are the coil. An area of the same net is something else.
                Item::Track(t) => own.contains(&t.net),
                Item::Via(v) => own.contains(&v.net),
                Item::Pad(_, p) => own.contains(&p.net) || !outlines.has_copper(i, layer),
                Item::Shape(..) => part.is_some_and(|p| i.footprint().is_some_and(|f| std::ptr::eq(f, &board.footprints[p]))),
                _ => false,
            };
            if !is_own {
                let set = outlines.polygons(i, layer, 0, Fit::Inside);
                if set.bounds().touches(&window) {
                    all.append(set);
                }
            }
        }
        all.intersect(&rectangle(window));
        all.simplify();
        if !all.is_empty() {
            near.push(Near { height: height(l), areas: areas(&all) });
        }
    }
    let sheets = advisor.lines.stack.between.iter().flat_map(|b| &b.sheets);
    let (thick, all) = sheets.fold((0.0, 0.0), |(t, a), s| (t + s.height, a + s.height * s.permittivity));
    let capacitance = between_turns(&alone.bars, if thick > 0.0 { all / thick } else { 4.3 });
    let on_board = ecad_fields::Coil { near, ..alone.clone() };
    Some(Coil { ends, nets, turns, size, band, alone, on_board, capacitance })
}

fn band(board: &Board, nets: &[NetId], ends: &[PadRef], part: Option<usize>) -> Option<Band> {
    let mut words: Vec<&str> = nets.iter().filter_map(|n| board.nets.get(n.0 as usize)).map(|n| &**n).collect();
    // The chips and plugs that are joined to it.
    for (i, f) in board.footprints.iter().enumerate() {
        let is_there = part == Some(i) || ends.iter().any(|e| e.part as usize == i);
        if is_there || f.pads.iter().any(|p| p.net != NetId::NONE && nets.contains(&p.net)) {
            words.extend([&*f.lib_id, f.field("Value").unwrap_or_default()]);
        }
    }
    Band::of_coil(&words)
}

/// Pieces are cut where another one ends on them.
fn split(pieces: &[Piece]) -> Vec<Piece> {
    let ends: Vec<(usize, Pt)> = pieces.iter().flat_map(|p| p.ends).collect();
    let mut out = Vec::with_capacity(pieces.len());
    for p in pieces {
        let [(layer, a), (_, b)] = p.ends;
        if p.is_hole() {
            out.push(*p);
            continue;
        }
        let bounds = Rect { min: a, max: a }.union(Rect { min: b, max: b }).grown(p.width / 2);
        let line = Segment { a, b };
        let free = f64::from(p.width / 2);
        let on = |e: &&(usize, Pt)| {
            e.0 == layer && bounds.contains(e.1) && e.1.distance(a) > free && e.1.distance(b) > free
        };
        let near = |e: &(usize, Pt)| line.nearest(e.1);
        let mut cuts: Vec<Pt> =
            ends.iter().filter(on).filter(|e| line.distance_to(e.1) <= p.width / 2).map(near).collect();
        cuts.push(a);
        cuts.push(b);
        cuts.sort_by(|x, y| x.distance(a).total_cmp(&y.distance(a)));
        cuts.dedup_by(|x, y| x.distance(*y) < 0.5 * f64::from(p.width));
        // The last one has to stay where it is.
        if let Some(last) = cuts.last_mut() {
            *last = b;
        }
        if cuts.len() < 2 {
            cuts = vec![a, b];
        }
        out.extend(cuts.windows(2).map(|c| Piece { ends: [(layer, c[0]), (layer, c[1])], width: p.width }));
    }
    out
}

/// How far a way has gone around at each of its points, in turns. The middle is that of the area inside, where
/// what is inside of two turns counts twice.
fn turned(way: &[Pt]) -> Vec<f64> {
    let Some(first) = way.first() else { return vec![] };
    let points: Vec<[f64; 2]> = way.iter().map(|p| [f64::from(p.x - first.x), f64::from(p.y - first.y)]).collect();
    let (mut area, mut middle) = (0.0, [0.0; 2]);
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let cross = a[0] * b[1] - a[1] * b[0];
        area += cross;
        middle = [0, 1].map(|d| middle[d] + cross * (a[d] + b[d]) / 3.0);
    }
    let middle = middle.map(|m| if area == 0.0 { 0.0 } else { m / area });
    let from: Vec<[f64; 2]> = points.iter().map(|p| [p[0] - middle[0], p[1] - middle[1]]).collect();
    let angle = |a: [f64; 2], b: [f64; 2]| (a[0] * b[1] - a[1] * b[0]).atan2(a[0] * b[0] + a[1] * b[1]);
    let mut sum = 0.0;
    let steps = from.windows(2).map(|w| {
        sum += angle(w[0], w[1]) / (2.0 * PI);
        sum
    });
    std::iter::once(0.0).chain(steps).collect()
}

/// Without the smallest pieces, and those that go on straight joined.
fn plain(bars: &[Bar]) -> Vec<Bar> {
    let long = |b: &Bar| (b.to[0] - b.from[0]).hypot(b.to[1] - b.from[1]);
    let mut out: Vec<Bar> = Vec::new();
    for b in bars.iter().filter(|b| long(b) > 1e-3) {
        if let Some(last) = out.last_mut()
            && last.width == b.width
            && last.height == b.height
        {
            let whole = Bar { to: b.to, ..*last };
            // How far the point between them is from the line past it.
            let (dx, dy) = (whole.to[0] - whole.from[0], whole.to[1] - whole.from[1]);
            let (px, py) = (b.from[0] - whole.from[0], b.from[1] - whole.from[1]);
            if long(&whole) > long(last) && (dx * py - dy * px).abs() / long(&whole) < 0.02 {
                *last = whole;
                continue;
            }
        }
        out.push(*b);
    }
    out
}

/// The whole integral of an ellipse, by the mean of arithmetic and geometric means.
fn elliptic(k: f64) -> f64 {
    let (mut a, mut b) = (1.0, (1.0 - k * k).sqrt());
    for _ in 0..12 {
        (a, b) = (0.5 * (a + b), (a * b).sqrt());
    }
    PI / (2.0 * a)
}

/// Between turns that lie beside each other, seen from the two ends of the coil. The voltage grows evenly along
/// the track, so only a part of it is between two turns.
fn between_turns(bars: &[Bar], permittivity: f64) -> f64 {
    let long = |b: &Bar| (b.to[0] - b.from[0]).hypot(b.to[1] - b.from[1]);
    let whole: f64 = bars.iter().map(long).sum();
    let mut so_far = 0.0;
    let middle: Vec<f64> = bars
        .iter()
        .map(|b| {
            so_far += long(b);
            (so_far - 0.5 * long(b)) / whole
        })
        .collect();
    let mut sum = 0.0;
    for (i, b) in bars.iter().enumerate() {
        let along = [0, 1].map(|d| (b.to[d] - b.from[d]) / long(b));
        let centre = [0, 1].map(|d| 0.5 * (b.to[d] + b.from[d]));
        // The next turn on each side. Both count this gap, so half of it is taken.
        let mut next = [(f64::MAX, 0.0); 2];
        for (k, c) in bars.iter().enumerate().filter(|(k, c)| *k != i && c.height == b.height) {
            let there = [0, 1].map(|d| c.from[d] - centre[d]);
            let way = [0, 1].map(|d| c.to[d] - c.from[d]);
            // Where the line across the middle of this bar meets the other one.
            let speed = way[0] * along[0] + way[1] * along[1];
            if speed.abs() < 0.7 * long(c) {
                continue;
            }
            let t = -(there[0] * along[0] + there[1] * along[1]) / speed;
            let meet = [0, 1].map(|d| there[d] + t * way[d]);
            let aside = meet[1] * along[0] - meet[0] * along[1];
            let side = usize::from(aside > 0.0);
            if (0.0..=1.0).contains(&t) && aside.abs() < next[side].0 {
                next[side] = (aside.abs(), middle[k] - middle[i]);
            }
        }
        for (apart, volts) in next {
            let gap = apart - b.width;
            if apart < f64::MAX && gap > 0.0 {
                let k = gap / (gap + 2.0 * b.width);
                let each = 8.854e-15 * 0.5 * (1.0 + permittivity) * elliptic((1.0 - k * k).sqrt()) / elliptic(k);
                sum += 0.5 * each * long(b) * volts * volts;
            }
        }
    }
    sum
}
