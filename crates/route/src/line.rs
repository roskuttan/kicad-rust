//! A chain of tracks between two joints, perhaps with a via at its end, and the ways to drag it.

use crate::chain::Chain;
use crate::circle::Circle;
use crate::dir::{CornerMode, Dir, Turn};
use crate::hull::meet_hull;
use crate::item::{Item, Kinds, Layers, Net, Origin};
use crate::seg::{Line as _, box_of, distance, distance_sq, perpendicular, seg};
use crate::world::{ItemId, NodeId, World};
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::Segment;
use ecad_shape::Shape;

/// The via at the end of a line.
#[derive(Clone, Debug)]
pub enum LineVia {
    /// One that is not on the board yet.
    New(Box<Item>),
    Placed(ItemId),
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub chain: Chain,
    pub width: Nm,
    pub net: Net,
    pub layers: Layers,
    pub marker: u8,
    /// Which line gives way. Lines made of placed tracks take the lowest of theirs.
    pub rank: i32,
    /// How close a dragged track has to be to another to line up with it.
    pub snap: Nm,
    pub source: Option<Origin>,
    /// The tracks and the via this line is made of, if it is on the board.
    pub links: Vec<ItemId>,
    pub via: Option<LineVia>,
}

impl Line {
    /// A line without tracks, only a via.
    pub fn of_via(id: ItemId) -> Line {
        Line { width: 1, links: vec![id], via: Some(LineVia::Placed(id)), ..Line::default() }
    }

    /// The same line along another way. It has no via.
    pub fn along(&self, chain: Chain) -> Line {
        let links = self.links.clone();
        Line { chain, links, via: None, ..*self }
    }

    pub fn layer(&self) -> i16 {
        self.layers.start
    }

    /// One of the straight pieces as a track of its own.
    pub fn track(&self, line: Segment) -> Item {
        let mut item = Item::segment(line, self.width, self.net, self.layers.start);
        item.layers = self.layers;
        item.flashed = self.layers.bits();
        item.marker = self.marker;
        item.rank = self.rank;
        item.source = self.source;
        item
    }

    /// All pieces as tracks of their own, the arcs first.
    pub fn tracks(&self) -> Vec<Item> {
        let arcs = self.chain.arcs().iter().map(|a| {
            let shape = Shape::arc(a.arc, self.width);
            Item { kind: Kinds::ARC, shape, ..self.track(seg(a.arc.start, a.arc.end)) }
        });
        let sides = (0..self.chain.sides()).filter(|&i| !self.chain.is_arc_side(i));
        let sides = sides.map(|i| self.chain.side(i)).filter(|s| s.a != s.b);
        arcs.chain(sides.map(|s| self.track(s))).collect()
    }

    /// Stands for the whole line when asking for a clearance.
    pub fn as_item(&self) -> Item {
        let ends = match self.chain.points() {
            [] => seg(Pt::default(), Pt::default()),
            [a, .., b] => seg(*a, *b),
            [a] => seg(*a, *a),
        };
        Item::for_line(ends, self.width, self.net, self.layers)
    }

    pub fn is_linked(&self) -> bool {
        !self.links.is_empty()
    }

    /// Whether all of its tracks are still there on a branch.
    pub fn is_on(&self, world: &World, node: NodeId) -> bool {
        self.links.iter().all(|&l| {
            world.exists(l) && {
                let item = world.item(l);
                let joint = world.joint_of(node, item.anchor(0), item);
                joint.is_some_and(|j| j.links.contains(&l))
            }
        })
    }

    pub fn link(&mut self, id: ItemId) {
        if !self.links.contains(&id) {
            self.links.push(id);
        }
    }

    pub fn reverse(&mut self) {
        self.chain = self.chain.reversed();
        self.links.reverse();
    }

    /// Puts a copy of a via at the end that it is on.
    pub fn append_via(&mut self, via: &Item) {
        if self.chain.len() > 1 && via.pos == self.chain.first() {
            self.reverse();
        }
        let via = Item { net: self.net, ..via.clone() };
        self.via = Some(LineVia::New(Box::new(via)));
    }

    /// Takes a placed via as the end.
    pub fn link_via(&mut self, id: ItemId, pos: Pt) {
        if self.chain.len() > 1 && pos == self.chain.first() {
            self.reverse();
        }
        self.via = Some(LineVia::Placed(id));
        self.link(id);
    }

    pub fn remove_via(&mut self) {
        if let Some(LineVia::Placed(id)) = self.via {
            self.links.retain(|&l| l != id);
        }
        self.via = None;
    }

    pub fn clear(&mut self) {
        self.links.clear();
        self.remove_via();
        self.chain.clear();
    }

    /// Whether the line comes back to one of its corners.
    pub fn has_loops(&self) -> bool {
        let p = self.chain.points();
        (0..p.len()).any(|i| p.iter().skip(i + 2).any(|&q| q == p[i]))
    }

    /// Keeps the part between two corners, and the tracks it is made of.
    pub fn clip(&mut self, start: usize, end: usize) {
        let mut first = 0;
        let mut last = self.links.len().saturating_sub(1);
        let mut link = 0;
        let mut at = Some(0);
        while let Some(i) = at.filter(|&i| i < self.chain.len()) {
            if i <= start {
                first = link;
            }
            if i + 1 >= end || link >= last {
                last = link;
                break;
            }
            link += 1;
            at = self.chain.next_shape(i);
        }
        self.chain = self.chain.slice(start, end);
        if self.is_linked() {
            self.links = self.links.get(first..=last).unwrap_or_default().to_vec();
        }
    }

    /// Where this line and another run differently.
    pub fn changed_area(&self, other: &Line) -> Option<Rect> {
        let simple = |c: &Chain| {
            let mut c = c.clone();
            c.simplify(0);
            c
        };
        let (a, b) = (simple(&self.chain), simple(&other.chain));
        let (p, q) = (a.points(), b.points());
        let n = p.len().min(q.len());
        let start = (0..n).find(|&i| p[i] != q[i] && (i == n - 1 || !a.side(i).has(q[i])));
        let start = start.unwrap_or(n);
        let differs = (0..n).find(|&i| p[p.len() - 1 - i] != q[q.len() - 1 - i]);
        let same = differs.unwrap_or(0);
        let part = |p: &[Pt]| Rect::of(p[..p.len() - same].iter().skip(start).copied());
        let area = part(p).union(part(q));
        (!area.is_empty()).then(|| area.grown(self.width.max(other.width)))
    }

    pub fn drag_corner(&mut self, to: Pt, corner: usize, free: bool, ending: Dir) {
        if free {
            self.drag_corner_free(to, corner)
        } else {
            self.drag_corner_45(to, corner, ending)
        }
    }

    fn drag_corner_45(&mut self, to: Pt, corner: usize, ending: Dir) {
        let to = self.snap_corner(to, corner);
        let mut path;
        if corner == 0 {
            path = drag_end(&self.chain.reversed(), to, ending).reversed();
        } else if corner == self.chain.sides() {
            path = drag_end(&self.chain, to, ending);
        } else {
            // An arc that starts here stays an arc.
            if self.chain.on_arc(corner + 1) {
                self.chain.insert(corner + 1, self.chain.points()[corner + 1]);
            }
            path = drag_end(&self.chain.slice(0, corner), to, ending);
            let rest = drag_end(&self.chain.tail(corner).reversed(), to, ending);
            path.append(&rest.reversed());
        }
        path.simplify(0);
        self.chain = path;
    }

    fn drag_corner_free(&mut self, to: Pt, mut corner: usize) {
        let c = &mut self.chain;
        if c.on_arc(corner) {
            let p = c.points()[corner];
            if corner == 0 || !c.on_arc(corner - 1) {
                c.insert(corner, p);
            } else if corner == c.len() - 1 || !c.is_arc_side(corner) {
                corner += 1;
                c.insert(corner, p);
            }
        }
        c.set_point(corner, to);
        c.simplify(0);
    }

    /// Moves a corner to where nearby straight parts of the line would meet.
    fn snap_corner(&self, p: Pt, corner: usize) -> Pt {
        if self.snap <= 0 {
            return p;
        }
        let first = corner.saturating_sub(2);
        let last = (corner + 2).min(self.chain.sides().saturating_sub(1));
        let mut best = (Nm::MAX, p);
        for i in first..=last {
            let a = self.chain.side(i);
            for j in first..i {
                let b = self.chain.side(j);
                if !Dir::along(&a).is_obtuse(Dir::along(&b)) {
                    continue;
                }
                if let Some(at) = a.lines_meet(&b) {
                    let d = distance(at, p);
                    if d < self.snap && d < best.0 {
                        best = (d, at);
                    }
                }
            }
        }
        best.1
    }

    /// Moves a side onto the line of one of its parallel neighbours, if that is near.
    fn snap_side(&self, p: Pt, side: usize) -> Pt {
        if self.snap == 0 {
            return p;
        }
        let dir = Dir::along(&self.chain.side(side));
        let mut best = (Nm::MAX, p);
        let next = (side + 2 < self.chain.sides()).then_some(side + 2);
        for i in [side.checked_sub(2), next].into_iter().flatten() {
            let s = self.chain.side(i);
            if Dir::along(&s) == dir {
                let d = s.line_distance(p);
                if d < best.0 && d <= self.snap {
                    best = (d, s.a);
                }
            }
        }
        best.1
    }

    /// Moves a side in parallel, so that it passes through `to`.
    pub fn drag_side(&mut self, to: Pt, side: usize) {
        let mut path = self.chain.clone();
        let to = self.snap_side(to, side);
        let sides = self.chain.sides();
        let mut i = side;
        // Room for the sides that join the moved one to the rest.
        if i == 0 || path.on_arc(i) {
            path.insert(if i > 0 { i + 1 } else { 0 }, path.points()[i]);
            i += 1;
        }
        if i == path.sides() - 1 {
            path.insert(path.len() - 1, path.last());
        } else if path.on_arc(i + 1) {
            path.insert(i + 1, path.points()[i + 1]);
        }
        let dir = Dir::along(&path.side(i));
        let mut before = Dir::along(&path.side(i - 1));
        let mut after = Dir::along(&path.side(i + 1));
        if before == dir {
            before = before.left();
            path.insert(i, path.points()[i]);
            i += 1;
        } else if !before.is_some() {
            before = dir.left();
        }
        if after == dir {
            after = after.right();
            path.insert(i + 1, path.points()[i + 1]);
        } else if !after.is_some() {
            after = dir.right();
        }
        let (prev, dragged, next) = (path.side(i - 1), path.side(i), path.side(i + 1));

        let ray = |p: Pt, dir: Dir| seg(p, p + dir.vector());
        let blunt = |d: Dir| matches!(d.turn(dir), Turn::Obtuse | Turn::Straight);
        let guides_a = match () {
            _ if side == 0 => [ray(dragged.a, dir.right()), ray(dragged.a, dir.left())],
            _ if blunt(before) => [ray(prev.a, dir.left()), ray(prev.a, dir.right())],
            _ => [ray(dragged.a, before); 2],
        };
        let guides_b = match () {
            _ if side == sides - 1 => [ray(dragged.b, dir.right()), ray(dragged.b, dir.left())],
            _ if blunt(after) => [ray(next.b, dir.left()), ray(next.b, dir.right())],
            _ => [ray(dragged.b, after); 2],
        };
        let current = ray(to, dir);
        let mut best = (i32::MAX as i64, Chain::default());
        for a in &guides_a {
            for b in &guides_b {
                let Some((p, q)) = current.lines_meet(a).zip(current.lines_meet(b)) else {
                    continue;
                };
                let (s1, s3) = (seg(prev.a, p), seg(q, next.b));
                let short = s1.meet(&next).or_else(|| s3.meet(&prev)).or_else(|| s1.meet(&s3));
                let new = match short {
                    Some(at) => Chain::from([prev.a, at, next.b]),
                    None => Chain::from([prev.a, p, q, next.b]),
                };
                if new.length() < best.0 {
                    best = (new.length(), new);
                }
            }
        }
        let n = self.chain.len();
        match () {
            _ if n == 1 => self.chain = best.1,
            _ if side == 0 => self.chain.replace(0, 1, &best.1),
            _ if side == sides - 1 => self.chain.replace(n - 2, n - 1, &best.1),
            _ => self.chain.replace(side, side + 1, &best.1),
        }
        self.chain.simplify(0);
    }

    /// Moves an arc so that it passes near `to` and still runs into the straight parts beside it.
    pub fn drag_arc(&mut self, to: Pt, side: usize) {
        if let Some(chain) = arc_dragged(&self.chain, to, side) {
            self.chain = chain;
        }
    }
}

pub fn count_corners(chain: &Chain, turns: u8) -> usize {
    let dirs: Vec<Dir> = chain.iter().map(|s| Dir::along(&s)).collect();
    dirs.windows(2).filter(|w| w[0].turn(w[1]) as u8 & turns != 0).count()
}

/// Moves the last point of a chain. As much as possible of the rest stays as it is.
fn drag_end(chain: &Chain, to: Pt, ending: Dir) -> Chain {
    let from = chain.first();
    let straight = |diagonal| Dir::NONE.trace(from, to, diagonal, CornerMode::Mitered45);
    match chain.sides() {
        0 => return straight(false),
        1 => return straight(Dir::between(chain.points()[1], from).is_diagonal()),
        _ => {}
    }
    for i in (0..chain.sides()).rev() {
        let dir = Dir::along(&chain.side(i));
        let before = if i > 0 { Dir::along(&chain.side(i - 1)) } else { Dir::NONE };
        let start = chain.points()[i];
        // A direction fixes how the trace starts, so both are alike.
        let paths: Vec<Chain> = [false, true]
            .into_iter()
            .map(|d| dir.trace(start, to, d, CornerMode::Mitered45))
            .collect();
        let starts: Vec<Dir> =
            paths.iter().filter(|p| p.sides() > 0).map(|p| Dir::along(&p.side(0))).collect();
        let find = |f: &dyn Fn(usize) -> bool| (0..starts.len()).find(|&j| f(j));
        let picked = Some(ending)
            .filter(|e| e.is_some())
            .and_then(|e| find(&|j| Dir::along(&paths[j].last_side()) == e))
            .or_else(|| find(&|j| starts[j] == dir))
            .or_else(|| find(&|j| starts[j].is_obtuse(before)));
        if let Some(j) = picked {
            let mut path = chain.slice(0, i);
            path.append(&paths[j]);
            return path;
        }
    }
    straight(Dir::along(&chain.last_side()).is_diagonal())
}

/// Degrees that a straight part may be off to count as the arc's own extension.
const MAX_BEND: f64 = 1.0;
/// Shorter pieces beside an arc are left out.
const SHORTEST: Nm = 500;

fn arc_dragged(chain: &Chain, to: Pt, side: usize) -> Option<Chain> {
    let old = *chain.arc_at(side)?;
    let points = chain.points();
    let is_ours = |i: &usize| chain.arc_at(*i).is_some_and(|a| a.arc == old.arc);
    let first = (0..points.len()).find(is_ours)?;
    let last = (0..points.len()).rfind(is_ours)?;
    let (start, end) = (old.arc.start, old.arc.end);
    let tangent = |p: Pt| {
        let across = perpendicular(p - old.center);
        seg(p - across, p + across)
    };
    let (at_start, at_end) = (tangent(start), tangent(end));
    let runs_on = |a: &Segment, b: &Segment| {
        let (a, b) = ((a.b - a.a).vec(), (b.b - b.a).vec());
        let lengths = a.length() * b.length();
        let bend = (a.cross(b).abs() / lengths).clamp(0.0, 1.0).asin().to_degrees();
        lengths > 0.0 && bend <= MAX_BEND
    };
    let before = (first > 0).then(|| seg(points[first - 1], points[first]));
    let after = (last + 1 < points.len()).then(|| seg(points[last], points[last + 1]));
    let before = before.filter(|s| runs_on(s, &at_start));
    let after = after.filter(|s| runs_on(s, &at_end));
    let own = at_start.lines_meet(&at_end);
    let line_a = before.or_else(|| Some(seg(own?, start)))?;
    let line_b = after.or_else(|| Some(seg(own?, end)))?;
    let tip = line_a.lines_meet(&line_b)?;

    // The largest circle that touches both straight parts within their length.
    let far = |a: Pt, b: Pt| if distance(a, tip) > distance(b, tip) { a } else { b };
    let (far_a, far_b) = (far(line_a.a, line_a.b), far(line_b.a, line_b.b));
    let limit = if far(far_a, far_b) == far_b { far_a } else { far_b };
    let (leg_a, leg_b) = (seg(tip, start), seg(tip, end));
    let largest = Circle::touching(&leg_a, &leg_b, limit)?;
    let (max_a, max_b) = (leg_a.project(largest.center), leg_b.project(largest.center));
    let bounds = [seg(max_a, tip), seg(max_b, tip), seg(max_a, max_b)];
    let mut p = to;
    if bounds.iter().any(|s| s.side(old.arc.mid) != s.side(p)) {
        let near = bounds.map(|s| s.nearest(p));
        p = near.into_iter().min_by_key(|&n| distance_sq(n, p))?;
    }
    if distance(p, largest.center) < largest.radius {
        p = largest.nearest(p);
    }
    let circle = Circle::touching(&line_a, &line_b, p)?;
    if circle.radius <= 0 {
        return None;
    }
    let mut start = line_a.project(circle.center);
    let mut end = line_b.project(circle.center);
    let mut keep_to = if before.is_some() { first.checked_sub(1) } else { Some(first) };
    let mut keep_from = if after.is_some() { last + 1 } else { last };
    let assemble = |arc: Option<_>, keep_to: Option<usize>, keep_from: usize| {
        let mut out = Chain::default();
        if let Some(to) = keep_to {
            out.append(&chain.slice(0, to));
        }
        if let Some(arc) = arc {
            out.push_arc(&arc);
        }
        if keep_from < points.len() {
            out.append(&chain.tail(keep_from));
        }
        Some(out)
    };
    if distance(start, end) <= SHORTEST {
        return assemble(None, keep_to, keep_from);
    }
    if first > 0 {
        let anchor = points[if before.is_some() { first - 1 } else { first }];
        if distance(anchor, start) <= SHORTEST {
            start = anchor;
            keep_to = if before.is_some() { first.checked_sub(2) } else { first.checked_sub(1) };
        }
    }
    if last + 1 < points.len() {
        let anchor = points[if after.is_some() { last + 1 } else { last }];
        if distance(anchor, end) <= SHORTEST {
            end = anchor;
            keep_from = if after.is_some() { last + 2 } else { last + 1 };
        }
    }
    let arc = crate::circle::minor_arc(start, end, circle.center, 0);
    assemble(Some(arc), keep_to, keep_from)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Inside,
    Outside,
    Edge,
}

/// The points that can come after another one. There are never many.
#[derive(Clone, Copy, Default)]
struct Following {
    points: [u32; 6],
    count: usize,
}

impl Following {
    fn push(&mut self, i: usize) {
        if let Some(free) = self.points.get_mut(self.count) {
            *free = i as u32;
            self.count += 1;
        }
    }

    fn iter(&self) -> impl Iterator<Item = usize> {
        self.points.into_iter().take(self.count).map(|i| i as usize)
    }
}

struct Vertex {
    place: Place,
    is_hull: bool,
    at: Pt,
    next: Following,
    /// The number of the point on the line and on the hull, or -1.
    on_line: i32,
    on_hull: i32,
    visited: bool,
}

/// Whether `x` and `y` are numbers of points that follow each other.
fn are_neighbours(x: i32, y: i32, count: i32) -> bool {
    (x > 0 && x - 1 == y) || (x < count - 1 && x + 1 == y)
}

/// Longer lines are not walked.
pub const MOST_CORNERS: usize = 1000;

/// Whether no side of a line comes near an outline, so that there is nothing to walk around.
pub fn is_clear_of(line: &Chain, obstacle: &Chain) -> bool {
    let near = obstacle.bounds().grown(2);
    line.iter().all(|s| !box_of(s.a, s.b).touches(&near))
}

/// The way along a line that keeps out of an outline, passing it on one side.
pub fn walk_around(line: &Chain, obstacle: &Chain, clockwise: bool) -> Option<Chain> {
    if line.sides() == 0 {
        return None;
    }
    let mut path = line.clone();
    if let Some(p) = path.self_crossing()
        && p != path.last()
    {
        path.split(p, false);
    }
    if is_clear_of(line, obstacle) {
        if path.len() > MOST_CORNERS {
            return None;
        }
        let mut out = path.without_arcs();
        out.drop_repeated();
        restore_arcs(&mut out, &path);
        return Some(out);
    }
    let is_inside = |p: Pt| obstacle.contains(p) && !obstacle.has_on_edge(p, 0);
    if is_inside(line.first()) {
        return None;
    }
    let crossings = meet_hull(obstacle, line);
    let mut hull = obstacle.clone();
    for c in &crossings {
        let has = |chain: &Chain| chain.points().iter().any(|&p| distance_sq(p, c.at) <= 2);
        if !has(&path) {
            path.split(c.at, false);
        }
        if !has(&hull) {
            hull.split(c.at, false);
        }
    }
    let near = obstacle.bounds().grown(2);
    for &p in path.points() {
        if near.contains(p) && hull.has_on_edge(p, 0) && hull.find(p).is_none() {
            hull.split(p, false);
        }
    }
    if !clockwise {
        hull = hull.reversed();
    }
    let n = path.len();
    let hull_len = hull.len() as i32;
    let mut all: Vec<Vertex> = Vec::with_capacity(2 * (n + hull.len()));
    for (i, &p) in path.points().iter().enumerate() {
        let place = match () {
            _ if !near.contains(p) => Place::Outside,
            _ if hull.has_on_edge(p, 0) => Place::Edge,
            _ if hull.contains(p) => Place::Inside,
            _ => Place::Outside,
        };
        // The next point comes before the previous one.
        let mut next = Following::default();
        (i + 1 < n).then_some(i + 1).into_iter().chain(i.checked_sub(1)).for_each(|i| next.push(i));
        all.push(Vertex {
            place,
            is_hull: false,
            at: p,
            next,
            on_line: i as i32,
            on_hull: -1,
            visited: false,
        });
    }
    let find = |all: &[Vertex], p: Pt| all.iter().position(|v| v.at == p);
    for (i, &p) in hull.points().iter().enumerate() {
        match find(&all, p) {
            Some(v) => {
                all[v].is_hull = true;
                all[v].on_hull = i as i32;
            }
            None => all.push(Vertex {
                place: Place::Edge,
                is_hull: true,
                at: p,
                next: Following::default(),
                on_line: -1,
                on_hull: i as i32,
                visited: false,
            }),
        }
    }
    let ring = hull.points();
    for (i, &p) in ring.iter().enumerate() {
        if let (Some(v), Some(next)) = (find(&all, p), find(&all, ring[(i + 1) % ring.len()])) {
            all[v].next.push(next);
        }
    }

    let ends_inside = is_inside(line.last());
    let mut nearest = i64::MAX;
    let mut out = Chain::default();
    let mut at = 0;
    let mut before = usize::MAX;
    let mut reached = true;
    let count = n as i32;
    let mut left = MOST_CORNERS;
    while all[at].on_line != count - 1 {
        left -= 1;
        if left == 0 {
            return None;
        }
        let v = &all[at];
        if v.visited {
            break;
        }
        out.push(v.at);
        let on_line = |u: &Vertex| are_neighbours(u.on_line, v.on_line, count);
        let follows = |u: &Vertex| u.on_hull == (v.on_hull + 1) % hull_len;
        let mut next = None;
        match v.place {
            Place::Outside => {
                let mut fallback = None;
                for i in v.next.iter() {
                    let u = &all[i];
                    if on_line(u) && u.place != Place::Inside {
                        if !u.visited {
                            next = Some(i);
                            break;
                        } else if i != before {
                            fallback = Some(i);
                        }
                    }
                }
                next = next.or(fallback);
            }
            Place::Edge => {
                let pick = |f: &dyn Fn(&Vertex) -> bool| v.next.iter().find(|&i| f(&all[i]));
                next = pick(&|u| u.place == Place::Outside && !u.visited);
                next = next.or_else(|| {
                    pick(&|u| u.place == Place::Edge && !u.is_hull && on_line(u) && follows(u))
                });
                if next.is_none() {
                    next = pick(&|u| u.place == Place::Edge && follows(u));
                    if let Some(i) = next {
                        let (here, there) = (v.at, all[i].at);
                        all.iter_mut().filter(|u| u.is_hull).for_each(|u| u.visited = false);
                        if ends_inside {
                            let d = distance_sq(there, line.last());
                            if d >= nearest {
                                out.push(seg(here, there).nearest(line.last()));
                                reached = false;
                                break;
                            }
                            nearest = d;
                        }
                    }
                }
            }
            Place::Inside => {}
        }
        all[at].visited = true;
        before = at;
        at = next?;
    }
    if reached {
        out.push(all[at].at);
    }
    out.drop_repeated();
    restore_arcs(&mut out, &path);
    Some(out)
}

/// Brings back the arcs in the parts at both ends that are still as they were.
fn restore_arcs(path: &mut Chain, original: &Chain) {
    if original.arcs().is_empty() {
        return;
    }
    let (p, q) = (path.points(), original.points());
    let head = p.iter().zip(q).take_while(|(a, b)| a == b).count();
    let rest = p.len().min(q.len()) - head;
    let tail = p.iter().rev().zip(q.iter().rev()).take(rest).take_while(|(a, b)| a == b).count();
    if head == 0 && tail == 0 {
        return;
    }
    let mut new = Chain::default();
    if head > 0 {
        new = original.slice(0, head - 1);
    }
    if head + tail < p.len() {
        new.append(&path.slice(head.saturating_sub(1), p.len() - tail - 1));
    }
    if tail > 0 {
        new.append(&original.slice(q.len() - tail, q.len() - 1));
    }
    *path = new;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hull::hull;
    use ecad_geom::pt;
    use ecad_shape::Shape;

    #[test]
    fn walks_around_a_box() {
        let block = Shape::Rect(Rect { min: pt(-1000, -1000), max: pt(1000, 1000) });
        let hull = hull(&block, 0, 0);
        let line = Chain::from([pt(-5000, 0), pt(5000, 0)]);
        let ways = [true, false].map(|cw| walk_around(&line, &hull, cw).unwrap());
        for way in &ways {
            assert_eq!(way.points().len(), 6);
            assert_eq!((way.first(), way.last()), (line.first(), line.last()));
            assert!(way.points().iter().all(|&p| !hull.contains(p) || hull.has_on_edge(p, 0)));
        }
        assert_ne!(ways[0], ways[1]);
        assert!(walk_around(&Chain::from([pt(0, 0), pt(5000, 0)]), &hull, true).is_none());
        let past = Chain::from([pt(-5000, 2000), pt(5000, 2000)]);
        assert_eq!(walk_around(&past, &hull, true).unwrap(), past);
    }

    #[test]
    fn drags_sides_and_corners() {
        let chain = Chain::from([pt(0, 0), pt(1000, 0), pt(2000, 1000), pt(4000, 1000)]);
        let line = Line { chain, width: 100, ..Line::default() };
        let mut l = line.clone();
        l.drag_side(pt(1600, 400), 1);
        let p = l.chain.points();
        assert_eq!((p[0], p[p.len() - 1]), (pt(0, 0), pt(4000, 1000)));
        assert_eq!(p[1..3], [pt(1200, 0), pt(2200, 1000)]);
        let mut l = line.clone();
        l.drag_corner(pt(5000, 3000), 3, false, Dir::NONE);
        assert_eq!(l.chain.last(), pt(5000, 3000));
        assert!(l.chain.iter().all(|s| crate::dir::is_on_grid(&s)));
        let mut l = line.clone();
        l.drag_corner(pt(1500, -500), 1, true, Dir::NONE);
        assert_eq!(l.chain.points()[1], pt(1500, -500));
        assert_eq!(line.changed_area(&line.clone()), None);
        assert!(line.changed_area(&l).unwrap().contains(pt(1500, -500)));
    }
}
