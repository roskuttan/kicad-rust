//! The bare board: its two faces, the walls around it and in its holes.

use crate::{Stack, flat};
use earcut::Earcut;
use ecad_board::{Board, Layer, PadKind};
use ecad_geom::{Nm, Pt, Rect, Vec2, pt};
use ecad_poly::{PolySet, segments_for};

/// Straight pieces stay this close to curves.
const ERROR: Nm = 5_000;
/// Walls that turn by less than this from one piece to the next look round.
const ROUND: f32 = 0.9;

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub points: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// An area in the plane of the board.
#[derive(Clone, Debug, Default)]
pub struct Face {
    pub points: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
}

/// A hole, or a slot with round ends.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hole {
    pub middle: [f32; 2],
    /// From the middle to the outermost point of one end. As long as the radius if it is round.
    pub along: [f32; 2],
    pub radius: f32,
    /// Has copper inside.
    pub plated: bool,
    /// Between these heights.
    pub top: f32,
    pub bottom: f32,
    /// Whether it opens on the front and on the back.
    pub opens: [bool; 2],
    /// It cuts into the board's edge or into another hole, so [`Body::face`] leaves it out.
    pub in_outline: bool,
}

#[derive(Clone, Debug)]
pub struct Body {
    pub thickness: f32,
    /// The board seen from the front. Most holes are not cut out, see [`Hole::in_outline`].
    pub face: Face,
    pub holes: Vec<Hole>,
    /// Walls around the board and in holes without copper.
    pub walls: Mesh,
    /// Walls with copper, and the floors of blind holes.
    pub plating: Mesh,
    /// Smallest and largest x and y.
    pub bounds: [[f32; 2]; 2],
    /// False if the drawings on `Edge.Cuts` do not make an outline, and a box stands in for it.
    pub has_outline: bool,
}

/// The board's area, as it lies in the file.
pub struct Outline {
    area: PolySet,
    is_good: bool,
}

impl Outline {
    pub fn new(board: &Board) -> Outline {
        let closed = ecad_shape::closed::board_area(board, ERROR);
        if closed.is_good && !closed.area.is_empty() {
            return Outline { area: closed.area, is_good: true };
        }
        let mut edge = Rect::EMPTY;
        let mut all = Rect::EMPTY;
        let own = board.shapes.iter();
        for s in own.chain(board.footprints.iter().flat_map(|f| &f.shapes)) {
            if s.layers.contains(Layer::EDGE) {
                edge = edge.union(crate::parts::reach(&s.geometry));
            }
        }
        for t in &board.tracks {
            all = all.union(Rect::of([t.start, t.end]).grown(t.width));
        }
        for v in &board.vias {
            all = all.union(Rect::of([v.position]).grown(v.size_on(v.top)));
        }
        for p in board.footprints.iter().flat_map(|f| &f.pads) {
            let size = p.stack.on(Layer::F_CU).size;
            all = all.union(Rect::of([p.position]).grown(size.x.max(size.y)));
        }
        let is_box = !edge.is_empty() && edge.min.x < edge.max.x && edge.min.y < edge.max.y;
        let r = if is_box { edge } else { all };
        let r = if r.is_empty() { Rect::of([pt(0, 0)]).grown(10_000_000) } else { r };
        let mut area = PolySet::new();
        area.push(vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]);
        Outline { area, is_good: false }
    }

    pub fn middle(&self) -> Pt {
        let r = self.area.bounds();
        let middle = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2) as Nm;
        pt(middle(r.min.x, r.max.x), middle(r.min.y, r.max.y))
    }
}

/// A hole as it lies in the file.
struct Drilled {
    at: Vec2,
    /// From the middle to the centre of the round end.
    arm: Vec2,
    radius: f64,
    plated: bool,
    top: f32,
    bottom: f32,
    opens: [bool; 2],
}

impl Drilled {
    fn bounds(&self) -> Rect {
        let half = Vec2::new(self.arm.x.abs() + self.radius, self.arm.y.abs() + self.radius);
        Rect::of([(self.at - half).round(), (self.at + half).round()])
    }

    /// From the hole's axis.
    fn distance(&self, p: Vec2) -> f64 {
        let d = p - self.at;
        let length = self.arm.dot(self.arm);
        let t = if length > 0.0 { (d.dot(self.arm) / length).clamp(-1.0, 1.0) } else { 0.0 };
        (d - self.arm.scaled(t)).length()
    }

    fn ring(&self) -> Vec<Pt> {
        let radius = ecad_geom::round(self.radius);
        // An even number, and both ends of a slot get half of them.
        let half = (segments_for(radius, ERROR, 180.0) as usize).max(6);
        let length = self.arm.length();
        let x = if length > 0.0 { self.arm.scaled(1.0 / length) } else { Vec2::new(1.0, 0.0) };
        let y = Vec2::new(-x.y, x.x);
        let mut out = Vec::with_capacity(2 * half + 2);
        for (end, side) in [(self.arm, 1.0), (self.arm.scaled(-1.0), -1.0)] {
            let last = if length > 0.0 { half } else { half - 1 };
            for i in 0..=last {
                let angle = std::f64::consts::PI * (i as f64 / half as f64 - 0.5);
                let (sin, cos) = angle.sin_cos();
                let way = x.scaled(cos * side) + y.scaled(sin * side);
                out.push((self.at + end + way.scaled(self.radius)).round());
            }
        }
        out
    }
}

fn holes(board: &Board, stack: &Stack) -> Vec<Drilled> {
    let half = stack.thickness / 2.0;
    let mut out = Vec::new();
    for v in &board.vias {
        let front = v.top == Layer::F_CU;
        let back = v.bottom == Layer::B_CU;
        if v.drill <= 0 || !(front || back) {
            continue;
        }
        let height = |l, end: f32| stack.height(l).unwrap_or(end);
        out.push(Drilled {
            at: v.position.vec(),
            arm: Vec2::new(0.0, 0.0),
            radius: v.drill as f64 / 2.0,
            plated: true,
            top: if front { half } else { height(v.top, half) },
            bottom: if back { -half } else { height(v.bottom, -half) },
            opens: [front, back],
        });
    }
    for p in board.footprints.iter().flat_map(|f| &f.pads) {
        let Some(d) = p.drill.filter(|d| d.size.x > 0) else { continue };
        let size = if d.slot && d.size.y > 0 {
            d.size.vec()
        } else {
            Vec2::new(d.size.x as f64, d.size.x as f64)
        };
        let radius = size.x.min(size.y) / 2.0;
        let arm = Vec2::new(size.x / 2.0 - radius, size.y / 2.0 - radius);
        out.push(Drilled {
            at: p.position.vec(),
            arm: arm.rotated(p.angle),
            radius,
            plated: p.kind != PadKind::Mechanical,
            top: half,
            bottom: -half,
            opens: [true; 2],
        });
    }
    out
}

impl Body {
    pub fn new(board: &Board, outline: &Outline, origin: Pt, stack: &Stack) -> Body {
        let drilled = holes(board, stack);
        let crossing = crossing(&outline.area, &drilled);
        let mut area = outline.area.clone();
        if !crossing.is_empty() {
            let mut cut = PolySet::new();
            crossing.iter().for_each(|&i| cut.push(drilled[i].ring()));
            cut.simplify();
            area.subtract(&cut);
        }

        let half = stack.thickness / 2.0;
        let ends = [half, -half];
        let mut walls = Mesh::default();
        let mut plating = Mesh::default();
        let doc = &board.doc;
        let stackup = doc.find(doc.root(), "setup").and_then(|n| doc.find(n, "stackup"));
        let plated_edge = stackup.and_then(|n| doc.find(n, "edge_plating"));
        let plated_edge =
            plated_edge.and_then(|n| doc.arg(n, 0)).is_some_and(|a| doc.raw(a) == "yes");
        // Which pieces of the outline belong to a hole that cuts into it.
        let is_plated = |a: Pt, b: Pt| {
            let p = (a.vec() + b.vec()).scaled(0.5);
            let near = |i: &&usize| {
                let h = &drilled[**i];
                (h.distance(p) - h.radius).abs() < 3.0 * ERROR as f64
            };
            crossing.iter().find(near).map_or(plated_edge, |&i| drilled[i].plated)
        };
        for p in &area.polygons {
            for (i, ring) in p.rings().enumerate() {
                // Around a hole the board is on the other side.
                let left = (ecad_poly::ring_area(ring) > 0.0) == (i == 0);
                let mut ring: Vec<Pt> = ring.clone();
                if left {
                    ring.reverse();
                }
                let plated: Vec<bool> = (0..ring.len())
                    .map(|i| is_plated(ring[i], ring[(i + 1) % ring.len()]))
                    .collect();
                let points: Vec<_> = ring.iter().map(|p| flat(*p, origin)).collect();
                walls.wall(&points, ends, |i| !plated[i]);
                plating.wall(&points, ends, |i| plated[i]);
            }
        }

        let bounds = outline.area.bounds();
        let mut holes = Vec::with_capacity(drilled.len());
        for (i, h) in drilled.iter().enumerate() {
            if !bounds.touches(&h.bounds()) {
                continue;
            }
            let in_outline = crossing.binary_search(&i).is_ok();
            if !in_outline {
                // Seen from the front these run to the right, with the board to their left.
                let points: Vec<_> = h.ring().iter().map(|p| flat(*p, origin)).collect();
                let mesh = if h.plated { &mut plating } else { &mut walls };
                mesh.wall(&points, [h.top, h.bottom], |_| true);
                if !h.opens[1] {
                    mesh.floor(&points, h.bottom, 1.0);
                } else if !h.opens[0] {
                    mesh.floor(&points, h.top, -1.0);
                }
            }
            let mm = |v: Vec2| [(v.x * 1e-6) as f32, (-v.y * 1e-6) as f32];
            let length = h.arm.length();
            let whole = h.arm.scaled(if length > 0.0 { 1.0 + h.radius / length } else { 0.0 });
            let along = if length > 0.0 { whole } else { Vec2::new(h.radius, 0.0) };
            holes.push(Hole {
                middle: flat(h.at.round(), origin),
                along: mm(along),
                radius: (h.radius * 1e-6) as f32,
                plated: h.plated,
                top: h.top,
                bottom: h.bottom,
                opens: h.opens,
                in_outline,
            });
        }

        let (a, b) = (flat(bounds.min, origin), flat(bounds.max, origin));
        Body {
            thickness: stack.thickness,
            face: face(&area, origin),
            holes,
            walls,
            plating,
            bounds: [[a[0], b[1]], [b[0], a[1]]],
            has_outline: outline.is_good,
        }
    }
}

/// The holes that go all the way through and touch the edge or each other, in order.
fn crossing(area: &PolySet, holes: &[Drilled]) -> Vec<usize> {
    let mut found = vec![false; holes.len()];
    let mut order: Vec<(Rect, usize)> = holes
        .iter()
        .enumerate()
        .filter(|(_, h)| h.opens == [true; 2])
        .map(|(i, h)| (h.bounds(), i))
        .collect();
    order.sort_by_key(|(r, _)| r.min.x);

    let mut edges: Vec<(Rect, Pt, Pt)> = area
        .rings()
        .flat_map(|ring| ecad_poly::edges(ring))
        .map(|s| (Rect::of([s.a, s.b]), s.a, s.b))
        .collect();
    edges.sort_by_key(|e| e.0.min.x);
    let mut next = 0;
    let mut open: Vec<&(Rect, Pt, Pt)> = Vec::new();
    let mut before: Vec<(Rect, usize)> = Vec::new();
    for &(r, i) in &order {
        while edges.get(next).is_some_and(|e| e.0.min.x <= r.max.x) {
            open.push(&edges[next]);
            next += 1;
        }
        open.retain(|e| e.0.max.x >= r.min.x);
        let h = &holes[i];
        let touches = |e: &&&(Rect, Pt, Pt)| {
            e.0.touches(&r) && {
                let edge = Drilled {
                    at: (e.1.vec() + e.2.vec()).scaled(0.5),
                    arm: (e.2.vec() - e.1.vec()).scaled(0.5),
                    ..*h
                };
                apart(&edge, h) < h.radius
            }
        };
        found[i] |= open.iter().find(touches).is_some();
        before.retain(|b| b.0.max.x >= r.min.x);
        for &(other, j) in &before {
            if other.touches(&r) && apart(&holes[j], h) < h.radius + holes[j].radius {
                (found[i], found[j]) = (true, true);
            }
        }
        before.push((r, i));
    }
    (0..holes.len()).filter(|&i| found[i]).collect()
}

/// The distance between two axes. They only cross where an end of one is near the other, or where
/// both lie on different sides of each other.
fn apart(a: &Drilled, b: &Drilled) -> f64 {
    let ends = |h: &Drilled| [h.at + h.arm, h.at - h.arm];
    let sides = |a: &Drilled, b: &Drilled| {
        let [p, q] = ends(b).map(|p| a.arm.cross(p - a.at));
        p * q < 0.0
    };
    if sides(a, b) && sides(b, a) {
        return 0.0;
    }
    let near = |a: &Drilled, b: &Drilled| {
        ends(b).map(|p| a.distance(p)).into_iter().fold(f64::MAX, f64::min)
    };
    near(a, b).min(near(b, a))
}

fn face(area: &PolySet, origin: Pt) -> Face {
    let mut out = Face::default();
    let mut ear = Earcut::new();
    let mut cut: Vec<u32> = Vec::new();
    for p in &area.polygons {
        let base = out.points.len() as u32;
        let mut holes = Vec::new();
        let mut points: Vec<[f64; 2]> = Vec::new();
        for (i, ring) in p.rings().enumerate() {
            if i > 0 {
                holes.push(points.len() as u32);
            }
            points.extend(ring.iter().map(|p| [p.x as f64, p.y as f64]));
            out.points.extend(ring.iter().map(|p| flat(*p, origin)));
        }
        cut.clear();
        ear.earcut(points.iter().copied(), &holes, &mut cut);
        out.triangles.extend(cut.as_chunks::<3>().0.iter().map(|t| {
            let [a, b, c] = t.map(|i| out.points[(base + i) as usize]);
            let turn = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            // Corners run to the left, seen from the front.
            let [a, b, c] = t.map(|i| base + i);
            if turn < 0.0 { [a, c, b] } else { [a, b, c] }
        }));
    }
    out
}

impl Mesh {
    /// Goes along a closed line that has the board on its left.
    fn wall(&mut self, ring: &[[f32; 2]], [top, bottom]: [f32; 2], wanted: impl Fn(usize) -> bool) {
        let count = ring.len();
        let normal = |i: usize| {
            let (a, b) = (ring[i % count], ring[(i + 1) % count]);
            let (x, y) = (b[1] - a[1], a[0] - b[0]);
            let length = x.hypot(y);
            if length > 0.0 { [x / length, y / length] } else { [0.0; 2] }
        };
        // At the corner between two pieces, seen from one of them.
        let corner = |own: [f32; 2], other: [f32; 2]| {
            if own[0] * other[0] + own[1] * other[1] < ROUND {
                return own;
            }
            let (x, y) = (own[0] + other[0], own[1] + other[1]);
            let length = x.hypot(y);
            [x / length, y / length]
        };
        for i in (0..count).filter(|i| wanted(*i)) {
            let own = normal(i);
            if own == [0.0; 2] {
                continue;
            }
            let ends = [corner(own, normal(i + count - 1)), corner(own, normal(i + 1))];
            let base = self.points.len() as u32;
            for (p, n) in [(ring[i], ends[0]), (ring[(i + 1) % count], ends[1])] {
                for z in [bottom, top] {
                    self.points.push([p[0], p[1], z]);
                    self.normals.push([n[0], n[1], 0.0]);
                }
            }
            self.triangles.push([base, base + 2, base + 3]);
            self.triangles.push([base, base + 3, base + 1]);
        }
    }

    /// Closes a round hole or a slot at some height.
    fn floor(&mut self, ring: &[[f32; 2]], z: f32, up: f32) {
        let base = self.points.len() as u32;
        self.points.extend(ring.iter().map(|p| [p[0], p[1], z]));
        self.normals.extend(ring.iter().map(|_| [0.0, 0.0, up]));
        for i in 1..ring.len() as u32 - 1 {
            // The line runs to the right.
            let t = if up > 0.0 { [0, i + 1, i] } else { [0, i, i + 1] };
            self.triangles.push(t.map(|v| base + v));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(inside: &str) -> Body {
        let text = format!(
            "(kicad_pcb (version 20240108) (general (thickness 2)) (layers (0 \"F.Cu\" signal) \
             (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) (2 \"B.Cu\" signal)) (gr_rect (start 0 0) \
             (end 10 20) (stroke (width 0.1) (type solid)) (layer \"Edge.Cuts\")) {inside})"
        );
        let board = Board::parse(text).unwrap();
        let outline = Outline::new(&board);
        Body::new(&board, &outline, outline.middle(), &Stack::new(&board))
    }

    /// The area of all walls, and whether each triangle faces where its normals point.
    fn area(m: &Mesh) -> f32 {
        let mut sum = 0.0;
        for t in &m.triangles {
            let [a, b, c] = t.map(|i| m.points[i as usize]);
            let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
            let n =
                [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let normal = m.normals[t[0] as usize];
            assert!((0..3).map(|i| n[i] * normal[i]).sum::<f32>() >= 0.0);
            sum += n.iter().map(|c| c * c).sum::<f32>().sqrt() / 2.0;
        }
        sum
    }

    fn face_area(f: &Face) -> f32 {
        let of = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| f.points[i as usize]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0
        };
        f.triangles.iter().map(of).sum()
    }

    #[test]
    fn has_walls_around_it() {
        let b = body("");
        assert!(b.has_outline);
        assert_eq!(b.bounds, [[-5.0, -10.0], [5.0, 10.0]]);
        assert_eq!((area(&b.walls), area(&b.plating)), (120.0, 0.0));
        assert_eq!(face_area(&b.face), 200.0);
        // They look away from the middle.
        assert!(
            b.walls
                .points
                .iter()
                .zip(&b.walls.normals)
                .all(|(p, n)| p[0] * n[0] + p[1] * n[1] > 0.0)
        );
    }

    #[test]
    fn has_holes() {
        let via = |x: f32, layers| format!("(via (at {x} 5) (size 2) (drill 1) (layers {layers}))");
        let around = std::f32::consts::PI;
        let b = body(&via(5.0, "\"F.Cu\" \"B.Cu\""));
        assert_eq!((b.holes.len(), b.holes[0].in_outline), (1, false));
        assert!((area(&b.plating) - 2.0 * around).abs() < 0.1);
        // They look into the hole.
        assert!(
            b.plating
                .points
                .iter()
                .zip(&b.plating.normals)
                .all(|(p, n)| p[0] * n[0] + (p[1] - 5.0) * n[1] < 0.0)
        );

        // On the edge only half of it is left.
        let b = body(&via(0.0, "\"F.Cu\" \"B.Cu\""));
        assert!(b.holes[0].in_outline);
        assert!((area(&b.plating) - around).abs() < 0.1, "{}", area(&b.plating));
        assert!((area(&b.walls) - 118.0).abs() < 0.1);
        assert!((face_area(&b.face) - (200.0 - around / 8.0)).abs() < 0.02);

        // Down to the second layer, with a floor.
        let b = body(&via(5.0, "\"F.Cu\" \"In1.Cu\""));
        assert_eq!(b.holes[0].opens, [true, false]);
        let depth = 1.0 - b.holes[0].bottom;
        assert!((area(&b.plating) - around * (depth + 0.25)).abs() < 0.05);

        // Two holes that overlap become one.
        let two = via(5.0, "\"F.Cu\" \"B.Cu\"") + &via(5.5, "\"F.Cu\" \"B.Cu\"");
        let b = body(&two);
        assert!(b.holes.iter().all(|h| h.in_outline));
        assert!((area(&b.plating) - around * 2.0 * 4.0 / 3.0).abs() < 0.1);
    }

    #[test]
    fn has_slots() {
        let b = body(
            "(footprint \"a:b\" (layer \"F.Cu\") (at 5 5 90) (pad \"\" np_thru_hole oval (at 0 0 90) \
             (size 3 1) (drill oval 3 1) (layers \"*.Mask\")))",
        );
        let h = b.holes[0];
        assert!(!h.plated && h.radius == 0.5);
        assert!(h.along[0].abs() < 1e-5 && (h.along[1].abs() - 1.5).abs() < 1e-5, "{h:?}");
        let around = std::f32::consts::PI + 4.0;
        assert!((area(&b.walls) - 120.0 - 2.0 * around).abs() < 0.1);
    }

    #[test]
    fn works_without_an_outline() {
        let board = Board::parse("(kicad_pcb (version 20240108))").unwrap();
        let outline = Outline::new(&board);
        let b = Body::new(&board, &outline, outline.middle(), &Stack::new(&board));
        assert!(!b.has_outline && face_area(&b.face) > 0.0);
    }
}
