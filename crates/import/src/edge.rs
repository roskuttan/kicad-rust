//! Makes the lines on a board's edge closed ones that do not cross, as they have to be here.
//! Others allow slots that are lines as wide as the tool, lines that end anywhere, and lines that
//! are there twice.

use crate::board::{Board, Drawing, Layer, LayerSet};
use crate::motion::map_geometry;
use crate::outline::stroke;
use crate::{Level, Report};
use ecad_geom::{Arc, Chain, Geometry, Nm, Pt, Rect, Vec2, pt};
use ecad_poly::PolySet;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

/// How far apart ends may be that are meant to meet.
const SNAP: f64 = 25_000.0;

/// How far from a line something may be that is meant to lie on it.
const TOUCH: f64 = 2_000.0;

/// Lines at least this wide are the way of a tool.
const TOOL: Nm = 400_000;

/// How far apart ends may be in an outline that would be open otherwise. KiCad allows as much
/// when it imports.
const GAP: f64 = 1_500_000.0;

/// Ends that are nearer than this are moved. Wider gaps get a line.
const MOVED: f64 = 100_000.0;

/// What [`Board::repair_edge`] has done.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct EdgeRepair {
    /// Lines that are now the outlines of slots.
    pub slots: usize,
    /// Lines that cut nothing and went to the layer for drawings.
    pub loose: usize,
    /// Gaps in the outline that were closed.
    pub gaps: usize,
    /// There is no closed outline.
    pub open: bool,
}

impl EdgeRepair {
    /// Says what the user has to know about it.
    pub fn tell(&self, report: &mut Report) {
        let mut tell = |yes: bool, level, text: &str| {
            if yes {
                report.add(level, text);
            }
        };
        let text = "Slots that were drawn as wide lines are now cut-outs with their outline";
        tell(self.slots > 0, Level::Changed, text);
        let text = "Small gaps in the board's outline were closed";
        tell(self.gaps > 0, Level::Changed, text);
        let text = "Lines on the board's edge that enclose nothing moved to the layer for drawings";
        tell(self.loose > 0, Level::Changed, text);
        let text = "The board has no closed outline. Draw one on the layer Edge.Cuts";
        tell(self.open, Level::Lost, text);
    }
}

/// The middle of the part of an arc from one point on it to another.
fn bend(arc: &Arc, from: Pt, to: Pt) -> Pt {
    let Some(c) = arc.circle() else { return arc.mid };
    let angle = |p: Pt| (p.vec() - c.center).y.atan2((p.vec() - c.center).x);
    let turn = (angle(to) - angle(from)).rem_euclid(TAU);
    let turn = if c.sweep < 0.0 { turn - TAU } else { turn };
    let (sin, cos) = (angle(from) + turn / 2.0).sin_cos();
    (c.center + Vec2::new(cos, sin).scaled(c.radius)).round()
}

fn scaled(p: Pt, k: f64) -> Pt {
    p.vec().scaled(k).round()
}

/// A straight line or an arc, or a part of one.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Piece {
    from: Pt,
    to: Pt,
    /// The middle, if it is an arc.
    mid: Option<Pt>,
    /// The drawing it comes from. `None` for one that has to stay as it is.
    drawing: Option<usize>,
    /// The part it comes from, if it has to stay.
    part: usize,
}

impl Piece {
    fn of(g: &Geometry, drawing: Option<usize>) -> Option<Piece> {
        let (from, to, mid) = match g {
            Geometry::Line(a, b) => (*a, *b, None),
            Geometry::Arc(a) => (a.start, a.end, a.circle().map(|_| a.mid)),
            _ => return None,
        };
        (from != to).then_some(Piece { from, to, mid, drawing, part: 0 })
    }

    /// The sides of a closed outline.
    fn around(g: &Geometry) -> Vec<Piece> {
        let c = match g {
            Geometry::Polygon(c) => c.clone(),
            Geometry::Rect { a, b, radius: 0, .. } => {
                let corner = |x, y| {
                    let Geometry::Rect { angle, .. } = g else { return *a };
                    (pt(x, y) - *a).rotated(*angle) + *a
                };
                let all =
                    vec![corner(a.x, a.y), corner(b.x, a.y), corner(b.x, b.y), corner(a.x, b.y)];
                Chain::from_points(all)
            }
            _ => return Vec::new(),
        };
        let (points, arcs) = (c.points(), c.arcs());
        let side = |i: usize| {
            let (from, to) = (points[i], points[(i + 1) % points.len()]);
            let mid = arcs.iter().find(|a| a.0 as usize == i).map(|a| a.1);
            Piece { from, to, mid, drawing: None, part: 0 }
        };
        (0..points.len()).map(side).filter(|p| p.from != p.to).collect()
    }

    /// Whether it touches or crosses another one.
    fn meets(&self, o: &Piece) -> bool {
        let (a, b) = (self.points(), o.points());
        let (p, q) = (Rect::of(a.iter().copied()), Rect::of(b.iter().copied()));
        let near = SNAP as Nm;
        if p.min.x > q.max.x + near
            || q.min.x > p.max.x + near
            || p.min.y > q.max.y + near
            || q.min.y > p.max.y + near
        {
            return false;
        }
        let ends = [(self.from, o), (self.to, o), (o.from, self), (o.to, self)];
        ends.iter().any(|(p, l)| {
            l.along(*p).is_some() || p.distance(l.from) <= SNAP || p.distance(l.to) <= SNAP
        }) || a
            .windows(2)
            .any(|a| b.windows(2).any(|b| crossing((a[0], a[1]), (b[0], b[1])).is_some()))
    }

    fn geometry(&self) -> Geometry {
        match self.mid {
            Some(mid) => Geometry::Arc(Arc { start: self.from, mid, end: self.to }),
            None => Geometry::Line(self.from, self.to),
        }
    }

    fn arc(&self) -> Option<Arc> {
        self.mid.map(|mid| Arc { start: self.from, mid, end: self.to })
    }

    fn points(&self) -> Vec<Pt> {
        self.arc().map_or_else(|| vec![self.from, self.to], |a| a.points(500.0))
    }

    /// How far along it a point lies, from 0 to 1, if it lies on it and not at an end.
    fn along(&self, p: Pt) -> Option<f64> {
        if p.distance(self.from) <= SNAP || p.distance(self.to) <= SNAP {
            return None;
        }
        let at = match self.arc().and_then(|a| a.circle()) {
            Some(c) => {
                let v = p.vec() - c.center;
                if (v.length() - c.radius).abs() > TOUCH {
                    return None;
                }
                let turn = (v.y.atan2(v.x) - c.start_angle).rem_euclid(TAU);
                if c.sweep < 0.0 { (turn - TAU) / c.sweep } else { turn / c.sweep }
            }
            None => {
                let (d, v) = ((self.to - self.from).vec(), (p - self.from).vec());
                if (d.cross(v) / d.length()).abs() > TOUCH {
                    return None;
                }
                d.dot(v) / d.dot(d)
            }
        };
        (0.0..1.0).contains(&at).then_some(at)
    }

    /// Its parts between some points on it.
    fn cut(&self, mut points: Vec<Pt>) -> Vec<Piece> {
        if points.is_empty() {
            return vec![*self];
        }
        points.sort_by(|a, b| self.along(*a).partial_cmp(&self.along(*b)).unwrap());
        points.dedup_by(|a, b| a.distance(*b) <= TOUCH);
        points.push(self.to);
        let mut from = self.from;
        let mut out = Vec::new();
        for to in points {
            let mid = self.arc().map(|a| bend(&a, from, to));
            out.push(Piece { from, to, mid, ..*self });
            from = to;
        }
        out
    }

    /// The nearest place on it, but not beyond its ends.
    fn nearest(&self, p: Pt) -> Pt {
        let ends = [self.from, self.to];
        let points = self.points();
        let on = points.windows(2).map(|w| {
            let (d, v) = ((w[1] - w[0]).vec(), (p - w[0]).vec());
            let at = (d.dot(v) / d.dot(d).max(1.0)).clamp(0.0, 1.0);
            (w[0].vec() + d.scaled(at)).round()
        });
        let all = on.chain(ends);
        all.min_by(|a, b| a.distance(p).total_cmp(&b.distance(p))).unwrap_or(self.from)
    }

    fn same(&self, o: &Piece) -> bool {
        let ends = (self.from, self.to) == (o.from, o.to) || (self.from, self.to) == (o.to, o.from);
        // A flat arc is as good as a line.
        let middle = |p: &Piece| p.mid.unwrap_or_else(|| p.from + scaled(p.to - p.from, 0.5));
        ends && middle(self).distance(middle(o)) <= SNAP
    }

    fn turned(&self) -> Piece {
        Piece { from: self.to, to: self.from, ..*self }
    }
}

/// Moves ends that nearly meet to the same place.
fn snap(pieces: &mut Vec<Piece>) {
    let mut cells: HashMap<(i32, i32), Vec<Pt>> = HashMap::new();
    let cell = |p: Pt| (p.x.div_euclid(50_000), p.y.div_euclid(50_000));
    // What has to stay decides.
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by_key(|i| pieces[*i].drawing.is_some());
    for i in order {
        let p = &mut pieces[i];
        let fixed = p.drawing.is_none();
        for end in [&mut p.from, &mut p.to] {
            let (x, y) = cell(*end);
            let around = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, y + j)));
            let near = around
                .filter_map(|c| cells.get(&c))
                .flatten()
                .filter(|q| q.distance(*end) <= SNAP)
                .min_by(|a, b| a.distance(*end).total_cmp(&b.distance(*end)));
            match near {
                Some(q) if !fixed => *end = *q,
                _ => cells.entry(cell(*end)).or_default().push(*end),
            }
        }
    }
    pieces.retain(|p| p.from != p.to);
}

fn crossing(a: (Pt, Pt), b: (Pt, Pt)) -> Option<Pt> {
    let (r, s) = ((a.1 - a.0).vec(), (b.1 - b.0).vec());
    let q = (b.0 - a.0).vec();
    let det = r.cross(s);
    if det == 0.0 {
        return None;
    }
    let (t, u) = (q.cross(s) / det, q.cross(r) / det);
    let inside = (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u);
    inside.then(|| (a.0.vec() + r.scaled(t)).round())
}

/// Cuts all pieces where others touch or cross them.
fn split(pieces: &[Piece]) -> Vec<Piece> {
    let points: Vec<Vec<Pt>> = pieces.iter().map(Piece::points).collect();
    let boxes: Vec<Rect> = points.iter().map(|p| Rect::of(p.iter().copied())).collect();
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by_key(|i| boxes[*i].min.x);
    let mut cuts: Vec<Vec<Pt>> = vec![Vec::new(); pieces.len()];
    let near = SNAP as Nm;
    for (at, &i) in order.iter().enumerate() {
        for &j in &order[at + 1..] {
            let (a, b) = (&boxes[i], &boxes[j]);
            if b.min.x > a.max.x + near {
                break;
            }
            if b.min.y > a.max.y + near || a.min.y > b.max.y + near {
                continue;
            }
            let (p, q) = (&pieces[i], &pieces[j]);
            cuts[i].extend([q.from, q.to].into_iter().filter(|e| p.along(*e).is_some()));
            cuts[j].extend([p.from, p.to].into_iter().filter(|e| q.along(*e).is_some()));
            for a in points[i].windows(2) {
                for b in points[j].windows(2) {
                    let Some(c) = crossing((a[0], a[1]), (b[0], b[1])) else { continue };
                    let known = |all: &[Pt]| all.iter().any(|k| k.distance(c) <= SNAP);
                    if !known(&cuts[i]) && !known(&cuts[j]) {
                        cuts[i].extend(p.along(c).map(|_| c));
                        cuts[j].extend(q.along(c).map(|_| c));
                    }
                }
            }
        }
    }
    pieces.iter().zip(cuts).flat_map(|(p, c)| p.cut(c)).collect()
}

/// Lines as the ways between the places where they meet.
struct Net<'a> {
    pieces: &'a [Piece],
    /// The pieces that go away from each place, and whether from their end.
    at: BTreeMap<(Nm, Nm), Vec<(usize, bool)>>,
}

impl<'a> Net<'a> {
    fn new(pieces: &'a [Piece], kept: &[bool]) -> Net<'a> {
        let mut at: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (i, p) in pieces.iter().enumerate().filter(|(i, _)| kept[*i]) {
            at.entry((p.from.x, p.from.y)).or_default().push((i, false));
            at.entry((p.to.x, p.to.y)).or_default().push((i, true));
        }
        Net { pieces, at }
    }

    fn directed(&self, (i, back): (usize, bool)) -> Piece {
        if back { self.pieces[i].turned() } else { self.pieces[i] }
    }

    /// The first way that one meets when one turns at a place, starting in a direction.
    fn next(&self, place: Pt, from: f64, came: Option<(usize, bool)>) -> (usize, bool) {
        let turn = |w: &(usize, bool)| {
            let p = self.directed(*w);
            // Arcs go off along their start.
            let ahead = p.arc().map_or(p.to, |a| a.points(100.0)[1]);
            let d = (ahead - p.from).vec();
            let turn = (d.y.atan2(d.x) - from).rem_euclid(TAU);
            // The way back is the last one.
            if came == Some(*w) || turn < 1e-9 { TAU } else { turn }
        };
        let all = &self.at[&(place.x, place.y)];
        *all.iter().min_by(|a, b| turn(a).total_cmp(&turn(b))).expect("a way leads here")
    }

    /// Walks along the side of a way until it comes back.
    fn face(&self, start: (usize, bool)) -> Vec<(usize, bool)> {
        let (mut way, mut all) = (start, Vec::new());
        loop {
            all.push(way);
            let p = self.directed(way);
            let back = p.turned();
            let behind = back.arc().map_or(back.to, |a| a.points(100.0)[1]);
            let d = (behind - back.from).vec();
            way = self.next(p.to, d.y.atan2(d.x), Some((way.0, !way.1)));
            if way == start || all.len() > 2 * self.pieces.len() {
                return all;
            }
        }
    }

    /// Pieces with the same area on both sides, which part nothing.
    fn useless(&self) -> HashSet<usize> {
        let mut face_of: HashMap<(usize, bool), usize> = HashMap::new();
        let all: Vec<(usize, bool)> = self.at.values().flatten().copied().collect();
        for (n, start) in all.iter().enumerate() {
            if !face_of.contains_key(start) {
                self.face(*start).into_iter().for_each(|w| _ = face_of.insert(w, n));
            }
        }
        all.iter().filter(|w| face_of[w] == face_of[&(w.0, !w.1)]).map(|w| w.0).collect()
    }

    /// The outermost lines of everything that hangs together.
    fn outer(&self) -> HashSet<usize> {
        let mut out = HashSet::new();
        let mut seen: HashSet<(Nm, Nm)> = HashSet::new();
        // The places come from left to right, so the first one of each group is outside.
        for place in self.at.keys() {
            if seen.contains(place) {
                continue;
            }
            let start = self.next(pt(place.0, place.1), std::f64::consts::PI, None);
            out.extend(self.face(start).into_iter().map(|w| w.0));
            let mut open = vec![*place];
            while let Some(p) = open.pop() {
                if seen.insert(p) {
                    let ends = self.at[&p].iter().map(|w| self.directed(*w).to);
                    open.extend(ends.map(|e| (e.x, e.y)));
                }
            }
        }
        out
    }
}

/// Which pieces are the outlines of the board and of its cut-outs.
fn outlines(pieces: &[Piece]) -> Vec<bool> {
    let mut kept = vec![true; pieces.len()];
    let useless = Net::new(pieces, &kept).useless();
    useless.iter().for_each(|i| kept[*i] = false);
    let outer = Net::new(pieces, &kept).outer();
    (0..pieces.len()).map(|i| outer.contains(&i)).collect()
}

/// What a tool cuts that moves along some lines.
fn slots(lines: &[Drawing]) -> Vec<Geometry> {
    if let [Drawing { geometry: Geometry::Line(a, b), width, .. }] = lines
        && a != b
    {
        let along = scaled(*b - *a, *width as f64 / 2.0 / a.distance(*b));
        let side = pt(-along.y, along.x);
        let mut slot = Chain::default();
        slot.push_arc(Arc { start: *b - side, mid: *b + along, end: *b + side });
        slot.push_arc(Arc { start: *a + side, mid: *a - along, end: *a - side });
        return vec![Geometry::Polygon(slot)];
    }
    let mut area = PolySet::new();
    lines.iter().for_each(|d| area.append(stroke(&d.geometry, d.width)));
    area.simplify();
    let ring = |r: &Vec<Pt>| Geometry::Polygon(Chain::from_points(r.clone()));
    area.polygons.iter().flat_map(|p| p.rings().map(ring).collect::<Vec<_>>()).collect()
}

fn on_edge(d: &Drawing) -> bool {
    d.layers.contains(Layer::EDGE)
}

/// All lines on the edge, cut where they meet, and which of them are outlines. `others` are those
/// of parts.
fn woven(drawings: &[Drawing], others: &[Piece]) -> (Vec<Piece>, Vec<bool>) {
    let own = drawings.iter().enumerate().filter(|(_, d)| on_edge(d));
    let mut pieces: Vec<Piece> = own.filter_map(|(i, d)| Piece::of(&d.geometry, Some(i))).collect();
    pieces.extend(others);
    snap(&mut pieces);
    let mut parts = split(&pieces);
    snap(&mut parts);
    // Of those that are there twice, the ones of others stay.
    parts.sort_by_key(|p| p.drawing.is_some());
    let mut single: Vec<Piece> = Vec::new();
    let mut by_place: HashMap<(Nm, Nm), Vec<usize>> = HashMap::new();
    for p in parts {
        let place = (p.from.x.min(p.to.x), p.from.y.min(p.to.y));
        let same = by_place.entry(place).or_default();
        if !same.iter().any(|i| single[*i].same(&p)) {
            same.push(single.len());
            single.push(p);
        }
    }
    let kept = outlines(&single);
    (single, kept)
}

/// Repairs what lies on the edge. `others` are lines of parts that count too. In a part itself,
/// only slots are of interest, because its lines may belong to those of the board.
fn clean(drawings: &mut Vec<Drawing>, others: &[Piece], part: bool) -> EdgeRepair {
    let (single, kept) = woven(drawings, others);
    let mut out = EdgeRepair::default();
    let mut new: Vec<Drawing> = Vec::new();
    let mut tools: Vec<Drawing> = Vec::new();
    let mut at_slots = None;
    let mut closed = false;
    for (i, d) in drawings.iter().enumerate() {
        let line = matches!(d.geometry, Geometry::Line(..) | Geometry::Arc(_));
        let round = matches!(&d.geometry, Geometry::Arc(a) if a.start == a.end);
        if !on_edge(d) || !line || round {
            closed |= on_edge(d);
            new.push(d.clone());
            continue;
        }
        let mut own: Vec<(Piece, bool)> = single
            .iter()
            .zip(&kept)
            .filter(|(p, _)| p.drawing == Some(i))
            .map(|(p, k)| (*p, *k))
            .collect();
        let cuts = own.iter().any(|(_, kept)| *kept);
        if !cuts && d.width >= TOOL && !own.is_empty() {
            at_slots.get_or_insert(new.len());
            tools.push(d.clone());
            continue;
        }
        if part {
            new.push(d.clone());
            continue;
        }
        closed |= cuts;
        // Parts that stay together become one line again.
        let whole = Piece::of(&d.geometry, None);
        own.sort_by(|(a, _), (b, _)| {
            let from = |p: &Piece| whole.and_then(|w| w.along(p.from)).unwrap_or(0.0);
            from(a).total_cmp(&from(b))
        });
        let mut runs: Vec<(Piece, bool)> = Vec::new();
        for (p, kept) in own {
            match runs.last_mut() {
                Some((last, k)) if *k == kept && last.to == p.from => {
                    last.mid = last.arc().map(|_| {
                        let Geometry::Arc(a) = &d.geometry else { return p.from };
                        if (last.from, p.to) == (a.start, a.end) {
                            return a.mid;
                        }
                        bend(a, last.from, p.to)
                    });
                    last.to = p.to;
                }
                _ => runs.push((p, kept)),
            }
        }
        for (p, kept) in runs {
            let mut d = Drawing { geometry: p.geometry(), ..d.clone() };
            if !kept {
                out.loose += 1;
                d.layers = LayerSet::of(&[Layer::DWGS]);
            }
            new.push(d);
        }
    }
    out.slots = tools.len();
    if let Some(at) = at_slots {
        let cut = slots(&tools).into_iter().map(|g| Drawing::line(g, 50_000, Layer::EDGE));
        new.splice(at..at, cut);
    }
    out.open = !closed;
    if part || closed || !others.is_empty() {
        *drawings = new;
    } else {
        // It is better to see what there is than to have nothing.
        out = EdgeRepair { open: true, ..EdgeRepair::default() };
    }
    out
}

impl Board {
    /// Makes the lines on the board's edge closed ones that do not cross. Gaps are only closed if
    /// there is no outline without that.
    pub fn repair_edge(&mut self) -> EdgeRepair {
        let before = self.clone();
        let out = self.clean_edge();
        if !out.open {
            return out;
        }
        let after = std::mem::replace(self, before);
        let gaps = self.close_gaps();
        if gaps > 0 {
            let again = self.clean_edge();
            if !again.open {
                return EdgeRepair { gaps, ..again };
            }
        }
        *self = after;
        out
    }

    /// Joins ends on the edge that touch nothing with what is near. Gives how many there were.
    fn close_gaps(&mut self) -> usize {
        let mut all: Vec<Piece> = Vec::new();
        for (i, d) in self.drawings.iter().enumerate().filter(|(_, d)| on_edge(d)) {
            all.extend(Piece::of(&d.geometry, Some(i)));
        }
        for f in &self.footprints {
            for d in f.drawings.iter().filter(|d| on_edge(d)) {
                let g = map_geometry(&d.geometry, &|p| f.global(p));
                all.extend(Piece::of(&g, None));
            }
        }
        let touching = |all: &[Piece], i: usize, p: Pt| {
            let mut others = all.iter().enumerate().filter(|(j, _)| *j != i);
            others.any(|(_, o)| o.nearest(p).distance(p) <= TOUCH)
        };
        let mut count = 0;
        // The narrowest gap comes first, as it can end others.
        while count < 1_000 {
            let mut best: Option<(f64, usize, bool, Pt)> = None;
            for (i, piece) in all.iter().enumerate().filter(|(_, p)| p.drawing.is_some()) {
                for (at_end, p) in [(false, piece.from), (true, piece.to)] {
                    if touching(&all, i, p) {
                        continue;
                    }
                    for o in all.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, o)| o) {
                        let on = o.nearest(p);
                        let ends = [o.from, o.to].into_iter().map(|e| (e.distance(p), e));
                        // An end is better than a place on the way, if it is near too.
                        let near = Some((on.distance(p), on)).filter(|n| n.0 <= MOVED);
                        let end = ends.min_by(|a, b| a.0.total_cmp(&b.0));
                        let one = end.filter(|e| near.is_none_or(|n| e.0 <= 2.0 * n.0)).or(near);
                        let Some((gap, to)) = one else { continue };
                        if gap <= GAP && best.is_none_or(|b| gap < b.0) {
                            best = Some((gap, i, at_end, to));
                        }
                    }
                }
            }
            let Some((gap, i, at_end, to)) = best else { break };
            count += 1;
            let from = if at_end { all[i].to } else { all[i].from };
            let line = all[i].drawing.unwrap_or(0);
            if gap <= MOVED {
                *(if at_end { &mut all[i].to } else { &mut all[i].from }) = to;
                self.drawings[line].geometry = all[i].geometry();
            } else {
                let geometry = Geometry::Line(from, to);
                all.extend(Piece::of(&geometry, Some(self.drawings.len())));
                self.drawings.push(Drawing { geometry, ..self.drawings[line].clone() });
            }
        }
        count
    }

    fn clean_edge(&mut self) -> EdgeRepair {
        let mut slots = 0;
        let mut others: Vec<Piece> = Vec::new();
        for (part, f) in self.footprints.iter_mut().enumerate() {
            slots += clean(&mut f.drawings, &[], true).slots;
            let edge = f.drawings.iter().filter(|d| on_edge(d));
            let placed =
                edge.map(|d| map_geometry(&d.geometry, &|p| p.rotated(f.angle) + f.position));
            others.extend(placed.filter_map(|g| Some(Piece { part, ..Piece::of(&g, None)? })));
        }
        self.templates.iter_mut().for_each(|f| _ = clean(&mut f.drawings, &[], true));
        self.open_outlines(&others);
        // Lines of parts that lie inside of others can not stay there.
        let (single, kept) = woven(&self.drawings, &others);
        let all = single.iter().zip(&kept);
        let hidden: BTreeSet<usize> =
            all.filter(|(p, kept)| p.drawing.is_none() && !**kept).map(|(p, _)| p.part).collect();
        others.retain(|p| !hidden.contains(&p.part));
        for i in hidden {
            let f = &mut self.footprints[i];
            let (edge, rest) = std::mem::take(&mut f.drawings).into_iter().partition(on_edge);
            f.drawings = rest;
            let edge: Vec<Drawing> = edge;
            self.drawings.extend(edge.into_iter().map(|d| Drawing {
                geometry: map_geometry(&d.geometry, &|p| p.rotated(f.angle) + f.position),
                ..d
            }));
        }
        let mut out = clean(&mut self.drawings, &others, false);
        out.slots += slots;
        out
    }

    /// Makes lines of closed outlines that touch or cross something else on the edge.
    fn open_outlines(&mut self, others: &[Piece]) {
        let sides: Vec<Vec<Piece>> = self
            .drawings
            .iter()
            .map(|d| match Piece::of(&d.geometry, None) {
                _ if !on_edge(d) => Vec::new(),
                Some(line) => vec![line],
                None => Piece::around(&d.geometry),
            })
            .collect();
        // Of the many drawings of a board, only few are on its edge.
        let edge: Vec<usize> = (0..sides.len()).filter(|i| !sides[*i].is_empty()).collect();
        let meets = |i: usize| {
            let rest = edge.iter().filter(|j| **j != i).flat_map(|j| &sides[*j]);
            rest.chain(others).any(|o| sides[i].iter().any(|s| s.meets(o)))
        };
        let is_closed = |i: usize| Piece::of(&self.drawings[i].geometry, None).is_none();
        let open: BTreeSet<usize> =
            edge.iter().copied().filter(|i| is_closed(*i) && meets(*i)).collect();
        if open.is_empty() {
            return;
        }
        let mut new = Vec::new();
        for (i, d) in std::mem::take(&mut self.drawings).into_iter().enumerate() {
            if open.contains(&i) {
                new.extend(
                    sides[i].iter().map(|s| Drawing { geometry: s.geometry(), ..d.clone() }),
                );
            } else {
                new.push(d);
            }
        }
        self.drawings = new;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Footprint;

    fn at(p: (i32, i32)) -> Pt {
        pt(p.0 * 1_000, p.1 * 1_000)
    }

    fn line(a: (i32, i32), b: (i32, i32), width: Nm) -> Drawing {
        Drawing::line(Geometry::Line(at(a), at(b)), width, Layer::EDGE)
    }

    fn board(drawings: Vec<Drawing>) -> Board {
        Board { drawings, ..Board::default() }
    }

    fn on(b: &Board, l: Layer) -> usize {
        b.drawings.iter().filter(|d| d.layers.contains(l)).count()
    }

    #[test]
    fn good_ones_stay() {
        let all = vec![
            line((0, 0), (9000, 0), 0),
            Drawing::line(
                Geometry::Arc(Arc {
                    start: at((9000, 0)),
                    mid: at((10000, 500)),
                    end: at((9000, 9000)),
                }),
                0,
                Layer::EDGE,
            ),
            line((0, 9000), (9000, 9000), 0),
            line((0, 9000), (0, 0), 0),
            // A cut-out.
            line((1000, 1000), (2000, 1000), 0),
            line((2000, 1000), (1000, 2000), 0),
            line((1000, 2000), (1000, 1000), 0),
        ];
        let mut b = board(all.clone());
        assert_eq!(b.repair_edge(), EdgeRepair::default());
        assert_eq!(b.drawings, all);
    }

    #[test]
    fn slots_gaps_and_loose_ends() {
        let mut b = board(vec![
            line((0, 0), (9000, 0), 0),
            // The ends miss each other a little.
            line((9010, 10), (9000, 9000), 0),
            line((9000, 9000), (0, 9000), 0),
            line((0, 9000), (0, 0), 0),
            line((3000, 3000), (6000, 3000), 1_000_000),
            // Goes across, and is not needed.
            line((2000, 0), (2000, 9000), 0),
            // Hangs on a side.
            line((9000, 5000), (12000, 5000), 0),
        ]);
        assert_eq!(b.repair_edge(), EdgeRepair { slots: 1, loose: 2, gaps: 0, open: false });
        assert_eq!((on(&b, Layer::EDGE), on(&b, Layer::DWGS)), (5, 2));
        assert_eq!(b.drawings[1].geometry, line((9000, 0), (9000, 9000), 0).geometry);
        // The first line is whole again.
        assert_eq!(b.drawings[0].geometry, line((0, 0), (9000, 0), 0).geometry);
        let Geometry::Polygon(slot) = &b.drawings[4].geometry else { panic!() };
        let bounds = slot.bounds();
        assert_eq!((bounds.min, bounds.max), (pt(2_500_000, 2_500_000), pt(6_500_000, 3_500_000)));
    }

    #[test]
    fn lines_over_each_other() {
        // The lower side is there in two parts that overlap, and once as a whole.
        let mut b = board(vec![
            line((0, 0), (6000, 0), 0),
            line((9000, 0), (4000, 0), 0),
            line((0, 0), (9000, 0), 0),
            line((9000, 0), (9000, 9000), 0),
            line((9000, 9000), (0, 0), 0),
        ]);
        assert_eq!(b.repair_edge(), EdgeRepair::default());
        let length: f64 = b
            .drawings
            .iter()
            .map(|d| match d.geometry {
                Geometry::Line(a, b) => a.distance(b),
                _ => panic!(),
            })
            .sum();
        assert!((length - 9e6 * (2.0 + 2f64.sqrt())).abs() < 10.0, "{length}");
    }

    #[test]
    fn overlapping_cut_outs() {
        let mut b = board(vec![line((0, 0), (9000, 0), 0)]);
        let corners = [(2000, 2000), (5000, 2000), (5000, 5000), (2000, 5000)].map(at);
        let hole = Geometry::Polygon(Chain::from_points(corners.to_vec()));
        b.drawings = vec![Drawing::line(hole.clone(), 0, Layer::EDGE)];
        // Alone it stays what it is.
        assert_eq!(b.repair_edge(), EdgeRepair::default());
        assert_eq!(b.drawings, [Drawing::line(hole, 0, Layer::EDGE)]);
        // A part cuts nearly the same.
        let own = [(0, 0), (3000, 0), (3000, 2900), (0, 2900)];
        let sides = (0..4).map(|i| line(own[i], own[(i + 1) % 4], 0)).collect();
        let position = at((2050, 2050));
        b.footprints = vec![Footprint { position, drawings: sides, ..Footprint::default() }];
        let done = b.repair_edge();
        assert!(b.footprints[0].drawings.is_empty());
        assert_eq!((done.slots, done.open), (0, false));
        // Five of its corners are left, four of the hole's.
        assert_eq!(on(&b, Layer::EDGE), 8);
        let edge: Vec<Drawing> = b.drawings.iter().filter(|d| on_edge(d)).cloned().collect();
        let mut again = board(edge.clone());
        assert_eq!((again.repair_edge(), again.drawings), (EdgeRepair::default(), edge));
    }

    #[test]
    fn gaps_that_leave_no_outline() {
        let mut b = board(vec![
            line((0, 0), (9000, 0), 0),
            // One end misses another by 1 mm, and the other end a line by 0.05 mm.
            line((9000, 1000), (9000, 9050), 0),
            line((12000, 9000), (0, 9000), 0),
            line((9000, 9000), (0, 9000), 0),
            line((0, 9000), (0, 0), 0),
        ]);
        let done = b.repair_edge();
        assert!(!done.open && done.gaps == 2, "{done:?}");
        let mut b = board(vec![
            line((0, 0), (9000, 0), 0),
            line((9000, 0), (9000, 8950), 0),
            line((10000, 9000), (0, 9000), 0),
            line((0, 9000), (0, 0), 0),
        ]);
        let done = b.repair_edge();
        assert!(!done.open && done.gaps >= 1 && done.loose == 1, "{done:?}");
        assert_eq!(on(&b, Layer::EDGE), 4);
    }

    #[test]
    fn nothing_closed() {
        let mut b = board(vec![line((0, 0), (9000, 0), 0)]);
        assert!(b.repair_edge().open);
        assert_eq!(on(&b, Layer::EDGE), 1);
    }
}
