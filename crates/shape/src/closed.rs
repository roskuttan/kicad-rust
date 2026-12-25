//! Areas whose outline is made of loose drawings: the board's edge, and courtyards.

use crate::item::{curve, ring_of};
use crate::line::distance_sq;
use crate::polygon::Curves;
use crate::{ArcLine, crossing, nearest_points};
use ecad_board::{Board, Footprint, Geometry, Layer, PadStack, Shape};
use ecad_geom::{Angle, Arc, Nm, Pt, Rect, pt};
use ecad_poly::angle::rotated;
use ecad_poly::{Corners, Fit, PolySet, Ring, Segment, arc_points, edges, resized, ring_contains};
use ecad_sexpr::NodeId;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

/// How far apart the ends of two drawings on the board's edge may be.
const EDGE_GAP: Nm = 10_000;
/// The same for a courtyard.
const COURTYARD_GAP: Nm = 20_000;
/// Courtyards are this much smaller than drawn, so that they may touch.
const COURTYARD_ERROR: Nm = 5_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FaultKind {
    /// Two ends do not meet.
    Open,
    Crossing,
    /// Footprints cannot hold more than one board outline.
    Several,
}

/// Why drawings do not make an area.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fault {
    pub kind: FaultKind,
    /// The drawings it is about.
    pub drawings: [Option<NodeId>; 2],
    pub at: Pt,
}

#[derive(Clone, Debug, Default)]
pub struct Closed {
    pub area: PolySet,
    /// Whether the area can be used.
    pub is_good: bool,
    pub faults: Vec<Fault>,
}

/// Where a drawing starts and ends, in KiCad's order. Closed ones also have such points.
fn ends(g: &Geometry, max_error: Nm) -> Option<(Pt, Pt)> {
    Some(match g {
        Geometry::Line(a, b) => (*a, *b),
        Geometry::Arc(arc) => {
            let turns_left = (arc.mid - arc.start).vec().cross((arc.end - arc.mid).vec()) < 0.0;
            if turns_left { (arc.end, arc.start) } else { (arc.start, arc.end) }
        }
        Geometry::Rect { a, b, angle, .. } => (*a, rotated(*b - *a, angle.0) + *a),
        Geometry::Circle { center, radius } => (*center, *center + pt(*radius, 0)),
        Geometry::Bezier(p) => (p[0], p[3]),
        Geometry::Ellipse { arc: Some(_), .. } => {
            let points = curve(g, max_error);
            (*points.first()?, *points.last()?)
        }
        Geometry::Polygon(_) | Geometry::Ellipse { .. } => return None,
    })
}

fn is_nearer_to_first(p: Pt, first: Pt, second: Pt) -> bool {
    distance_sq(p, first) < distance_sq(p, second)
}

/// The outline of a drawing that is closed by itself.
fn whole(g: &Geometry, max_error: Nm) -> Option<Ring> {
    let mut ring = match g {
        Geometry::Polygon(chain) => ring_of(chain),
        Geometry::Circle { center, radius } => {
            let arc = ArcLine::around(*center, *center + pt(*radius, 0), Angle(360.0), 0).arc;
            arc_points(&arc, 0, max_error)
        }
        Geometry::Rect { a, b, radius: 0, angle } => {
            let size = *b - *a;
            [pt(0, 0), pt(size.x, 0), size, pt(0, size.y)].map(|p| rotated(p, angle.0) + *a).to_vec()
        }
        Geometry::Rect { a, b, radius, angle } => {
            let r = Rect::of([*a, *b]);
            let mut ring = ecad_poly::round_rect(r.min, r.max - r.min, *radius, max_error);
            ring.iter_mut().for_each(|p| *p = rotated(*p - *a, angle.0) + *a);
            ring
        }
        Geometry::Ellipse { arc: None, .. } => curve(g, max_error),
        _ => return None,
    };
    ring.dedup();
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    Some(ring)
}

/// The ends of all drawings, to find what continues a line.
struct Ends {
    all: Vec<(Pt, usize)>,
    cells: HashMap<(i32, i32), Vec<usize>>,
    gap: Nm,
}

impl Ends {
    fn new(ends: &[Option<(Pt, Pt)>], gap: Nm) -> Ends {
        let both = |(i, e): (usize, &Option<(Pt, Pt)>)| e.map(|(a, b)| [(a, i), (b, i)]);
        let all: Vec<_> = ends.iter().enumerate().filter_map(both).flatten().collect();
        let mut cells: HashMap<_, Vec<usize>> = HashMap::new();
        for (i, (p, _)) in all.iter().enumerate() {
            cells.entry((p.x.div_euclid(gap), p.y.div_euclid(gap))).or_default().push(i);
        }
        Ends { all, cells, gap }
    }

    /// The drawings other than `own` with an end near `p`, nearest first.
    fn near(&self, p: Pt, own: usize) -> impl Iterator<Item = usize> + '_ {
        let cell = |v: i32| v.div_euclid(self.gap);
        let mut found = Vec::new();
        for x in cell(p.x) - 1..=cell(p.x) + 1 {
            for y in cell(p.y) - 1..=cell(p.y) + 1 {
                for &i in self.cells.get(&(x, y)).into_iter().flatten() {
                    let d = distance_sq(p, self.all[i].0);
                    if d < (self.gap as i64).pow(2) {
                        found.push((d, i));
                    }
                }
            }
        }
        found.sort_unstable();
        found.into_iter().map(|(_, i)| self.all[i].1).filter(move |&s| s != own)
    }

    /// The two different drawings nearest to a point.
    fn nearest_two(&self, p: Pt) -> Option<(usize, usize)> {
        let mut by_distance: Vec<_> = self.all.iter().enumerate().map(|(i, (e, _))| (distance_sq(p, *e), i)).collect();
        by_distance.sort_unstable();
        let mut near = by_distance.iter().take(8).map(|&(_, i)| self.all[i].1);
        let first = near.next()?;
        Some((first, near.find(|&s| s != first).unwrap_or(first)))
    }
}

struct Closer<'a> {
    shapes: &'a [&'a Shape],
    ends: Vec<Option<(Pt, Pt)>>,
    max_error: Nm,
    gap: Nm,
    /// Which drawing an edge comes from.
    owners: HashMap<(Pt, Pt), usize>,
    faults: Vec<Fault>,
}

impl<'a> Closer<'a> {
    fn new(shapes: &'a [&'a Shape], max_error: Nm, gap: Nm) -> Closer<'a> {
        let ends = shapes.iter().map(|s| ends(&s.geometry, max_error)).collect();
        Closer { shapes, ends, max_error, gap, owners: HashMap::new(), faults: Vec::new() }
    }

    /// Joins the drawings to outlines, and tells which are closed.
    fn rings(&mut self) -> Vec<(Ring, bool)> {
        let near = Ends::new(&self.ends, self.gap);
        let mut used = vec![false; self.shapes.len()];
        let mut rings = Vec::new();
        for (i, shape) in self.shapes.iter().enumerate() {
            if std::mem::replace(&mut used[i], true) {
                continue;
            }
            if let Some(ring) = whole(&shape.geometry, self.max_error) {
                self.own(&ring, i);
                rings.push((ring, true));
            } else {
                rings.push(self.follow(i, &near, &mut used));
            }
        }
        rings
    }

    fn fault(&mut self, kind: FaultKind, a: Option<usize>, b: Option<usize>, at: Pt) {
        let drawings = [a, b].map(|s| s.map(|s| self.shapes[s].node));
        self.faults.push(Fault { kind, drawings, at });
    }

    fn own(&mut self, points: &[Pt], shape: usize) {
        self.owners.extend(points.windows(2).map(|w| ((w[0], w[1]), shape)));
    }

    fn is_close(&self, a: Pt, b: Pt) -> bool {
        distance_sq(a, b) <= (self.gap as i64).pow(2)
    }

    /// Adds a drawing to a line that has come to `at`. Returns where the line ends then.
    fn append(&mut self, shape: usize, at: Pt, line: &mut Ring) -> Pt {
        let Some((start, end)) = self.ends[shape] else { return at };
        let geometry = &self.shapes[shape].geometry;
        let (points, next) = match geometry {
            Geometry::Line(..) => {
                let next = if is_nearer_to_first(at, start, end) { end } else { start };
                (vec![next], next)
            }
            Geometry::Arc(arc) => {
                if !self.is_close(at, start) && !self.is_close(at, end) {
                    return at;
                }
                let next = if is_nearer_to_first(at, end, start) { start } else { end };
                (arc_points(&Arc { start: at, mid: arc.mid, end: next }, 0, self.max_error), next)
            }
            Geometry::Bezier(_) => {
                let mut points = curve(geometry, self.max_error);
                if is_nearer_to_first(at, start, end) {
                    (points, end)
                } else {
                    points.reverse();
                    (points, start)
                }
            }
            Geometry::Ellipse { .. } => {
                if !self.is_close(at, start) && !self.is_close(at, end) {
                    return at;
                }
                let mut points = curve(geometry, self.max_error);
                if is_nearer_to_first(at, end, start) {
                    points.reverse();
                    (points, start)
                } else {
                    (points, end)
                }
            }
            _ => return at,
        };
        let from = line.len().saturating_sub(1);
        for p in points {
            if line.last() != Some(&p) {
                line.push(p);
            }
        }
        let added = line[from..].to_vec();
        self.own(&added, shape);
        next
    }

    /// Follows drawings from one whose ends are free. The bool tells whether the line is closed.
    fn follow(&mut self, seed: usize, ends: &Ends, used: &mut [bool]) -> (Ring, bool) {
        let Some((mut front, mut back)) = self.ends[seed] else { return (Ring::new(), false) };
        let mut line = VecDeque::from([seed]);
        let mut is_closed = false;
        for forward in [true, false] {
            let mut last = if forward { line[line.len() - 1] } else { line[0] };
            let mut at = if forward { back } else { front };
            loop {
                let (mut free, mut taken) = (None, None);
                for s in ends.near(at, last) {
                    let slot = if used[s] { &mut taken } else { &mut free };
                    slot.get_or_insert(s);
                }
                let Some(next) = free else {
                    let other = if forward { front } else { back };
                    if line.len() > 1 && self.is_close(at, other) {
                        is_closed = true;
                    } else if taken.is_some() {
                        self.fault(FaultKind::Crossing, Some(last), taken, at);
                    }
                    break;
                };
                used[next] = true;
                if forward { line.push_back(next) } else { line.push_front(next) }
                if let Some((start, end)) = self.ends[next] {
                    at = if is_nearer_to_first(at, start, end) { end } else { start };
                }
                last = next;
            }
            if forward { back = at } else { front = at }
            if is_closed {
                break;
            }
        }
        let first = line[0];
        let (start, end) = self.ends[first].unwrap_or_default();
        let start = match line.get(1).and_then(|&second| self.ends[second]) {
            Some((a, b)) => {
                let gap = |p: Pt| distance_sq(p, a).min(distance_sq(p, b));
                if gap(start) <= gap(end) { end } else { start }
            }
            None => start,
        };
        let mut ring = vec![start];
        let mut at = start;
        for s in line {
            at = self.append(s, at, &mut ring);
        }
        let last = ring[ring.len() - 1];
        if !self.is_close(ring[0], last) {
            for p in [ring[0], last] {
                self.open_end(p, ends);
            }
            return (ring, false);
        }
        if ring[0] != last && ring.len() > 2 {
            // The last edge moves with its end.
            let before = ring[ring.len() - 2];
            if let Some(&owner) = self.owners.get(&(before, last)) {
                self.owners.insert((before, ring[0]), owner);
            }
            ring.pop();
        } else if ring[0] == last && ring.len() > 1 {
            ring.pop();
        }
        (ring, true)
    }

    fn open_end(&mut self, p: Pt, ends: &Ends) {
        let Some((a, b)) = ends.nearest_two(p) else { return };
        let is_known = self.faults.iter().any(|f| {
            let pair = [a, b].map(|s| Some(self.shapes[s].node));
            f.kind == FaultKind::Open && (f.drawings == pair || f.drawings == [pair[1], pair[0]])
        });
        if !is_known {
            self.fault(FaultKind::Open, Some(a), Some(b), self.gap(a, b).unwrap_or(p));
        }
    }

    /// The middle of the gap between two drawings, or of a drawing that is alone.
    fn gap(&self, a: usize, b: usize) -> Option<Pt> {
        let [one, other] = [a, b].map(|s| self.lines(s));
        let pairs = one.iter().flat_map(|a| other.iter().map(move |b| nearest_points(a, b)));
        let (from, to, _) = pairs.min_by_key(|n| n.2)?;
        let [w1, w2] = [a, b].map(|s| self.shapes[s].width / 2);
        let (from, to) = (from + resized(to - from, w1), to + resized(from - to, w2));
        let half = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2) as Nm;
        Some(pt(half(from.x, to.x), half(from.y, to.y)))
    }

    /// The straight pieces of a drawing.
    fn lines(&self, shape: usize) -> Vec<Segment> {
        let geometry = &self.shapes[shape].geometry;
        let points = match geometry {
            Geometry::Line(a, b) => vec![*a, *b],
            Geometry::Arc(arc) => arc_points(arc, 0, self.max_error),
            _ => match whole(geometry, self.max_error) {
                Some(ring) => return edges(&ring).collect(),
                None => curve(geometry, self.max_error),
            },
        };
        points.windows(2).map(|w| Segment { a: w[0], b: w[1] }).collect()
    }

    fn owner(&self, s: &Segment) -> Option<usize> {
        self.owners.get(&(s.a, s.b)).copied()
    }
}

/// Joins drawings to areas. `several` allows more than one area; inside of an area other
/// outlines are holes.
pub fn close(shapes: &[&Shape], max_error: Nm, gap: Nm, several: bool) -> Closed {
    if shapes.is_empty() {
        return Closed { is_good: true, ..Closed::default() };
    }
    let mut c = Closer::new(shapes, max_error, gap);
    let rings = c.rings();
    if rings.iter().any(|r| !r.1) {
        return Closed { faults: c.faults, ..Closed::default() };
    }
    let rings: Vec<Ring> = rings.into_iter().map(|r| r.0).collect();
    let Some(area) = nested(&mut c, &rings, several) else {
        return Closed { faults: c.faults, ..Closed::default() };
    };
    let is_good = !crosses_itself(&mut c, &area);
    Closed { area, is_good, faults: c.faults }
}

/// Outlines inside of others are holes, and those inside of holes are areas again.
fn nested(c: &mut Closer<'_>, rings: &[Ring], several: bool) -> Option<PolySet> {
    let boxes: Vec<Rect> = rings.iter().map(|r| Rect::of(r.iter().copied())).collect();
    let around = |i: usize| -> Option<Vec<usize>> {
        let p = *rings[i].first()?;
        let holds = |j: &usize| *j != i && boxes[*j].contains(p) && ring_contains(&rings[*j], p);
        Some((0..rings.len()).filter(holds).collect())
    };
    let around: Vec<Option<Vec<usize>>> = (0..rings.len()).map(around).collect();
    let crossing: BTreeSet<usize> = crossing_rings(rings, &boxes).into_iter().flat_map(|c| [c.0, c.1]).collect();
    let mut area = PolySet::new();
    let mut place = HashMap::new();
    for (i, parents) in around.iter().enumerate() {
        let Some(parents) = parents else { continue };
        if parents.len() % 2 == 1 || (!parents.is_empty() && crossing.contains(&i)) {
            continue;
        }
        if !several && !area.is_empty() {
            let first = |r: &Ring| edges(r).next();
            let a = first(&area.polygons[0].outline).and_then(|s| c.owner(&s));
            let b = first(&rings[i]).and_then(|s| c.owner(&s));
            if a.is_some() && b.is_some() {
                c.fault(FaultKind::Several, a, b, rings[i][0]);
                return None;
            }
        }
        place.insert(i, area.polygons.len());
        area.push(rings[i].clone());
    }
    let inner = || around.iter().enumerate().filter_map(|(i, p)| Some((i, p.as_ref()?)));
    if crossing.is_empty() {
        for (i, parents) in inner().filter(|(_, p)| p.len() % 2 == 1) {
            let direct = |p: &&usize| around[**p].as_ref().is_some_and(|a| a.len() == parents.len() - 1);
            if let Some(at) = parents.iter().find(direct).and_then(|p| place.get(p)) {
                area.polygons[*at].holes.push(rings[i].clone());
            }
        }
        return Some(area);
    }
    let (mut holes, mut islands) = (PolySet::new(), PolySet::new());
    for (i, parents) in inner().filter(|(_, p)| !p.is_empty()) {
        let is_hole = parents.len() % 2 == 1 || crossing.contains(&i);
        if is_hole { &mut holes } else { &mut islands }.push(rings[i].clone());
    }
    if !holes.is_empty() {
        holes.simplify();
        area.subtract(&holes);
    }
    if !islands.is_empty() {
        islands.simplify();
        area.union(&islands);
    }
    Some(area)
}

/// The pairs of outlines that share a point, and where.
fn crossing_rings(rings: &[Ring], boxes: &[Rect]) -> Vec<(usize, usize, Pt)> {
    let mut out = Vec::new();
    for i in 0..rings.len() {
        for j in i + 1..rings.len() {
            if !boxes[i].touches(&boxes[j]) {
                continue;
            }
            let near: Vec<Segment> = edges(&rings[j]).filter(|s| Rect::of([s.a, s.b]).touches(&boxes[i])).collect();
            let meets = |a: Segment| near.iter().find_map(|b| crossing(&a, b));
            let sides = edges(&rings[i]).filter(|s| Rect::of([s.a, s.b]).touches(&boxes[j]));
            out.extend(sides.filter_map(meets).next().map(|at| (i, j, at)));
        }
    }
    out
}

fn crosses_itself(c: &mut Closer<'_>, area: &PolySet) -> bool {
    let key = |p: Pt| (p.x, p.y);
    let forward = |s: Segment| if key(s.a) > key(s.b) { Segment { a: s.b, b: s.a } } else { s };
    let mut all: Vec<Segment> = area.rings().flat_map(|r| edges(r)).map(forward).collect();
    all.sort_unstable_by_key(|s| (key(s.a), key(s.b)));
    let mut found = false;
    for (i, one) in all.iter().enumerate() {
        for two in all[i + 1..].iter().take_while(|two| key(two.a) <= key(one.b)) {
            let at = if one == two { Some(one.a) } else { crossing_inside(one, two) };
            if let Some(at) = at {
                let (a, b) = (c.owner(one), c.owner(two));
                c.fault(FaultKind::Crossing, a, b, at);
                found = true;
            }
        }
    }
    found
}

/// Where two edges cross, unless they only share an end.
fn crossing_inside(a: &Segment, b: &Segment) -> Option<Pt> {
    let at = crossing(a, b)?;
    let v = |s: &Segment| (s.b.x as i64 - s.a.x as i64, s.b.y as i64 - s.a.y as i64);
    let (d1, d2) = (v(a), v(b));
    let is_parallel = d2.0 * d1.1 - d2.1 * d1.0 == 0;
    let shares_end = if is_parallel {
        // Along the longer axis, as both lie on one line.
        let along = |p: Pt| if d1.0.abs() >= d1.1.abs() { p.x } else { p.y };
        let range = |s: &Segment| (along(s.a).min(along(s.b)), along(s.a).max(along(s.b)));
        let ((from1, to1), (from2, to2)) = (range(a), range(b));
        let (from, to) = (from1.max(from2), to1.min(to2));
        from == to && (from == from1 || from == to1) && (from == from2 || from == to2)
    } else {
        a.a == b.a || a.a == b.b || a.b == b.a || a.b == b.b
    };
    (!shares_end).then_some(at)
}

/// The outlines on `Edge.Cuts` that share a point. The first drawing of each stands for it.
pub fn touching_outlines(board: &Board, max_error: Nm) -> Vec<Fault> {
    let own = board.footprints.iter().flat_map(|f| &f.shapes).chain(&board.shapes);
    let shapes: Vec<&Shape> = own.filter(|s| s.layers.contains(Layer::EDGE)).collect();
    let mut c = Closer::new(&shapes, max_error, EDGE_GAP);
    let rings: Vec<Ring> = c.rings().into_iter().filter(|r| r.1).map(|r| r.0).collect();
    let boxes: Vec<Rect> = rings.iter().map(|r| Rect::of(r.iter().copied())).collect();
    c.faults.clear();
    for (i, j, at) in crossing_rings(&rings, &boxes) {
        let [a, b] = [i, j].map(|r| edges(&rings[r]).next().and_then(|s| c.owner(&s)));
        c.fault(FaultKind::Crossing, a, b, at);
    }
    c.faults
}

/// The board's area, from the drawings on `Edge.Cuts`.
pub fn board_area(board: &Board, max_error: Nm) -> Closed {
    board_area_or(board, max_error, || Rect::EMPTY)
}

/// The same, with a guess to take if the drawings are not closed.
pub fn board_area_or(board: &Board, max_error: Nm, guess: impl FnOnce() -> Rect) -> Closed {
    area_of(board, |_| true, max_error, |_| rectangle(guess()))
}

/// The same for a check of the board: an outline that crosses itself still has an area.
pub fn board_outline(board: &Board, max_error: Nm) -> Closed {
    area_of(board, |_| true, max_error, |area| area)
}

/// The same with the drawings of only some footprints, for when the others are to be moved.
pub fn board_area_with(board: &Board, counts: impl Fn(&Footprint) -> bool, max_error: Nm) -> Closed {
    area_of(board, counts, max_error, |_| PolySet::new())
}

fn rectangle(r: Rect) -> PolySet {
    let corners = vec![r.min, pt(r.min.x, r.max.y), r.max, pt(r.max.x, r.min.y)];
    if r.min.x < r.max.x && r.min.y < r.max.y { corners.into() } else { PolySet::new() }
}

/// `mend` gives the area to use instead of one that is not good.
fn area_of(
    board: &Board,
    counts: impl Fn(&Footprint) -> bool,
    max_error: Nm,
    mend: impl FnOnce(PolySet) -> PolySet,
) -> Closed {
    let on_edge = |s: &&Shape| s.layers.contains(Layer::EDGE);
    let mut cut = PolySet::new();
    let mut used = HashSet::new();
    for f in board.footprints.iter().filter(|f| counts(f)) {
        let own: Vec<&Shape> = f.shapes.iter().filter(on_edge).collect();
        if own.is_empty() {
            continue;
        }
        let closed = close(&own, max_error, EDGE_GAP, false);
        let is_hole = || closed.area.polygons.len() > 1 || is_copper_outside(f, &closed.area, max_error);
        if closed.is_good && is_hole() {
            cut.append(closed.area);
            used.insert(f.node);
        }
    }
    // Like in KiCad, footprints come first. The first drawing decides which way round an outline
    // goes, and so which end counts where two drawings do not quite meet.
    let parts = board.footprints.iter().filter(|f| counts(f) && !used.contains(&f.node));
    let mut edge: Vec<&Shape> = parts.flat_map(|f| f.shapes.iter().filter(on_edge)).collect();
    edge.extend(board.shapes.iter().filter(on_edge));
    let mut out = close(&edge, max_error, EDGE_GAP, true);
    out.is_good &= !edge.is_empty();
    if !out.is_good || out.area.is_empty() {
        out.area = mend(out.area);
    }
    if !cut.is_empty() {
        cut.simplify();
        out.area.subtract(&cut);
    }
    out
}

/// Whether some pad is entirely outside of an area.
fn is_copper_outside(f: &Footprint, area: &PolySet, max_error: Nm) -> bool {
    let curves = Curves { max_error, fit: Fit::Inside };
    f.pads.iter().any(|p| {
        let layers: Vec<_> = match &p.stack {
            PadStack::Same(c) => vec![c],
            PadStack::FrontInnerBack { front, inner, back } => vec![front, inner, back],
            PadStack::Custom(all) => all.iter().map(|(_, c)| c).collect(),
        };
        layers.into_iter().any(|copper| {
            let mut common = area.clone();
            common.intersect(&curves.pad(p, copper, 0));
            common.is_empty()
        })
    })
}

/// The room a footprint needs on one side, `F.CrtYd` or `B.CrtYd`.
pub fn courtyard(f: &Footprint, layer: Layer) -> Closed {
    let drawn: Vec<&Shape> = f.shapes.iter().filter(|s| s.layers.contains(layer)).collect();
    let mut out = close(&drawn, COURTYARD_ERROR, COURTYARD_GAP, true);
    if out.is_good {
        out.area.inflate(-COURTYARD_ERROR, Corners::ChamferAcute, COURTYARD_ERROR);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(geometry: Geometry) -> Shape {
        Shape { geometry, ..sample() }
    }

    fn sample() -> Shape {
        let text = "(kicad_pcb (version 20240108) (generator \"x\") (gr_line (start 0 0) (end 1 1) \
                    (stroke (width 0.1) (type solid)) (layer \"Edge.Cuts\")))";
        Board::parse(text).unwrap().shapes[0].clone()
    }

    fn area(shapes: &[Shape], several: bool) -> Closed {
        close(&shapes.iter().collect::<Vec<_>>(), 5_000, EDGE_GAP, several)
    }

    fn line(a: (i32, i32), b: (i32, i32)) -> Shape {
        shape(Geometry::Line(pt(a.0, a.1), pt(b.0, b.1)))
    }

    #[test]
    fn joins_lines_in_any_order() {
        let mm = ecad_geom::MM;
        // The last corner has a gap of 5 µm.
        let shapes = [
            line((0, 0), (10 * mm, 0)),
            line((0, 5 * mm), (0, 5_000)),
            line((10 * mm, 5 * mm), (10 * mm, 0)),
            line((10 * mm, 5 * mm), (0, 5 * mm)),
            shape(Geometry::Circle { center: pt(2 * mm, 2 * mm), radius: mm }),
        ];
        let out = area(&shapes, true);
        assert!(out.is_good, "{:?}", out.faults);
        assert_eq!((out.area.polygons.len(), out.area.polygons[0].holes.len()), (1, 1));
        assert_eq!(out.area.polygons[0].outline.len(), 4);
        assert!(!out.area.contains(pt(2 * mm, 2 * mm)));
    }

    #[test]
    fn reports_gaps_and_crossings() {
        let open = [line((0, 0), (100_000, 0)), line((100_000, 0), (100_000, 100_000))];
        let out = area(&open, true);
        assert!(!out.is_good);
        assert!(out.faults.iter().all(|f| f.kind == FaultKind::Open));
        let bow = Geometry::Polygon(ecad_geom::Chain::from_points(vec![
            pt(0, 0),
            pt(100_000, 100_000),
            pt(100_000, 0),
            pt(0, 100_000),
        ]));
        let out = area(&[shape(bow)], true);
        assert!(!out.is_good);
        assert_eq!(out.faults[0].at, pt(50_000, 50_000));
    }
}
