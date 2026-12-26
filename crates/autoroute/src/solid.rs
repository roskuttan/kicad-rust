//! Filled shapes in nanometres with fractions, and fast distances to them.

use ecad_geom::{Nm, Pt, Rect, Vec2, pt};
use ecad_poly::{PolySet, arc_points};
use ecad_shape::{Shape, Tree};

/// How far straight pieces may be from the arcs that they stand for.
const ARC_ERROR: Nm = 1_000;

/// A part of a shape.
#[derive(Clone, Debug)]
pub enum Part {
    /// A line drawn with a round pen. A dot when both ends are the same.
    Bar { a: Vec2, b: Vec2, radius: f64 },
    Filled(Outline),
}

/// The sides of filled polygons with their holes.
#[derive(Clone, Debug)]
pub struct Outline {
    sides: Vec<(Vec2, Vec2)>,
    /// Finds sides in outlines that have many.
    tree: Option<Tree>,
}

#[derive(Clone, Debug)]
pub struct Solid {
    pub parts: Vec<Part>,
    /// Around each part.
    pub boxes: Vec<Rect>,
    pub bounds: Rect,
}

/// The point of a line that is closest to `p`.
pub fn closest(p: Vec2, a: Vec2, b: Vec2) -> Vec2 {
    let (d, e) = (b - a, p - a);
    let long = d.dot(d);
    let t = if long > 0.0 { (e.dot(d) / long).clamp(0.0, 1.0) } else { 0.0 };
    a + d.scaled(t)
}

pub fn point_to_side(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let (d, e) = (b - a, p - a);
    let long = d.dot(d);
    let t = if long > 0.0 { (e.dot(d) / long).clamp(0.0, 1.0) } else { 0.0 };
    let off = e - d.scaled(t);
    off.dot(off).sqrt()
}

pub fn side_to_side(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let turn = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    if a != b && c != d {
        let (s1, s2) = (turn(a, b, c), turn(a, b, d));
        let (s3, s4) = (turn(c, d, a), turn(c, d, b));
        if s1 * s2 < 0.0 && s3 * s4 < 0.0 {
            return 0.0;
        }
    }
    let first = point_to_side(a, c, d).min(point_to_side(b, c, d));
    first.min(point_to_side(c, a, b)).min(point_to_side(d, a, b))
}

const MANY_SIDES: usize = 40;

impl Outline {
    pub fn new(set: &PolySet) -> Outline {
        let mut sides = Vec::new();
        for ring in set.rings() {
            sides.extend(ecad_poly::edges(ring).map(|s| (s.a.vec(), s.b.vec())));
        }
        let tree = (sides.len() > MANY_SIDES).then(|| {
            let boxes: Vec<Rect> = sides.iter().map(|s| Rect::of([s.0.round(), s.1.round()])).collect();
            Tree::new(&boxes)
        });
        Outline { sides, tree }
    }

    pub fn sides(&self) -> &[(Vec2, Vec2)] {
        &self.sides
    }

    pub fn contains(&self, p: Vec2) -> bool {
        let mut inside = false;
        let mut look = |(a, b): (Vec2, Vec2)| {
            if (a.y > p.y) != (b.y > p.y) {
                inside ^= p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y);
            }
        };
        match &self.tree {
            None => self.sides.iter().for_each(|&s| look(s)),
            Some(tree) => {
                let from = p.round();
                tree.visit(&Rect { min: from + pt(-1, -1), max: pt(Nm::MAX, from.y + 1) }, |i| {
                    look(self.sides[i]);
                    true
                });
            }
        }
        inside
    }

    /// Where a level line crosses the sides, from left to right.
    pub fn crossings(&self, y: f64) -> Vec<f64> {
        let mut out = Vec::new();
        for (a, b) in &self.sides {
            if (a.y > y) != (b.y > y) {
                out.push(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y));
            }
        }
        out.sort_unstable_by(f64::total_cmp);
        out
    }

    /// A point inside, in the widest place at half the height.
    pub fn any_inside(&self) -> Option<Pt> {
        let heights = self.sides.iter().map(|s| s.0.y);
        let (low, high) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), y| (l.min(y), h.max(y)));
        let y = (low + high) / 2.0;
        let widest = self.crossings(y).chunks_exact(2).map(|c| (c[1] - c[0], c[0])).max_by(|a, b| a.0.total_cmp(&b.0));
        widest.map(|(wide, x)| Vec2::new(x + wide / 2.0, y).round())
    }

    /// How far a point is from the closest side. Distances above `reach` may come out larger.
    pub fn distance_to_sides(&self, p: Vec2, reach: f64) -> f64 {
        self.nearest(Rect::of([p.round()]), reach, |a, b| point_to_side(p, a, b))
    }

    /// How far a line is from the closest side.
    pub fn distance_to_line(&self, a: Vec2, b: Vec2, reach: f64) -> f64 {
        self.nearest(Rect::of([a.round(), b.round()]), reach, |c, d| side_to_side(a, b, c, d))
    }

    /// The least of `measure` over the sides near a box. Sides further than `reach` may be left out.
    fn nearest(&self, near: Rect, reach: f64, measure: impl Fn(Vec2, Vec2) -> f64) -> f64 {
        let mut least = f64::INFINITY;
        match &self.tree {
            None => self.sides.iter().for_each(|&(a, b)| least = least.min(measure(a, b))),
            Some(tree) => tree.visit(&near.grown(reach.min(1e9) as Nm + 1), |i| {
                let (a, b) = self.sides[i];
                least = least.min(measure(a, b));
                true
            }),
        }
        least
    }
}

impl Part {
    /// How far a point is from the shape: 0 inside. Distances above `reach` may come out larger.
    pub fn distance(&self, p: Vec2, reach: f64) -> f64 {
        match self {
            Part::Bar { a, b, radius } => (point_to_side(p, *a, *b) - radius).max(0.0),
            Part::Filled(outline) => {
                if outline.contains(p) {
                    return 0.0;
                }
                outline.nearest(Rect::of([p.round()]), reach, |a, b| point_to_side(p, a, b))
            }
        }
    }

    pub fn distance_to_line(&self, a: Vec2, b: Vec2, reach: f64) -> f64 {
        match self {
            Part::Bar { a: c, b: d, radius } => (side_to_side(a, b, *c, *d) - radius).max(0.0),
            Part::Filled(outline) => {
                if outline.contains(a) || outline.contains(b) {
                    return 0.0;
                }
                let near = Rect::of([a.round(), b.round()]);
                outline.nearest(near, reach, |c, d| side_to_side(a, b, c, d))
            }
        }
    }

    pub fn bounds(&self) -> Rect {
        match self {
            Part::Bar { a, b, radius } => Rect::of([a.round(), b.round()]).grown(radius.ceil() as Nm),
            Part::Filled(o) => Rect::of(o.sides.iter().map(|s| s.0.round())),
        }
    }
}

impl Solid {
    pub fn new(parts: Vec<Part>) -> Solid {
        let boxes: Vec<Rect> = parts.iter().map(Part::bounds).collect();
        let bounds = boxes.iter().copied().fold(Rect::EMPTY, Rect::union);
        Solid { parts, boxes, bounds }
    }

    pub fn dot(at: Vec2, radius: f64) -> Solid {
        Solid::new(vec![Part::Bar { a: at, b: at, radius }])
    }

    pub fn of(shape: &Shape) -> Solid {
        let mut parts = Vec::new();
        collect(shape, &mut parts);
        Solid::new(parts)
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The least of `measure` over the parts that may be closer than `reach` to a box. If none
    /// are, some distance that is not less.
    fn nearest(&self, near: Rect, reach: f64, measure: impl Fn(&Part, f64) -> f64) -> f64 {
        if let ([part], _) = (&self.parts[..], &self.boxes) {
            return measure(part, reach);
        }
        let mut least = f64::INFINITY;
        for (part, b) in self.parts.iter().zip(&self.boxes) {
            let off = |min: Nm, max: Nm, low: Nm, high: Nm| (min as i64 - high as i64).max(low as i64 - max as i64).max(0) as f64;
            let (x, y) = (off(b.min.x, b.max.x, near.min.x, near.max.x), off(b.min.y, b.max.y, near.min.y, near.max.y));
            let far = x.max(y);
            if far < least.min(reach) + 2.0 {
                least = least.min(measure(part, reach.min(least)));
            } else {
                least = least.min(far.max(reach));
            }
        }
        least
    }

    pub fn distance(&self, p: Vec2, reach: f64) -> f64 {
        self.nearest(Rect::of([p.round()]), reach, |s, reach| s.distance(p, reach))
    }

    pub fn distance_to_line(&self, a: Vec2, b: Vec2, reach: f64) -> f64 {
        self.nearest(Rect::of([a.round(), b.round()]), reach, |s, reach| s.distance_to_line(a, b, reach))
    }

    /// How far a point inside is from the edge, or 0 outside.
    pub fn depth(&self, p: Vec2) -> f64 {
        let depth = |part: &Part| match part {
            Part::Bar { a, b, radius } => (radius - point_to_side(p, *a, *b)).max(0.0),
            Part::Filled(outline) if outline.contains(p) => outline.distance_to_sides(p, f64::INFINITY),
            Part::Filled(_) => 0.0,
        };
        self.parts.iter().map(depth).fold(0.0, f64::max)
    }

    /// A direction in which the distance grows, and the distance.
    pub fn away(&self, p: Vec2, reach: f64) -> (Vec2, f64) {
        const STEP: f64 = 500.0;
        let d = self.distance(p, reach);
        let along = |by: Vec2| self.distance(p + by, reach) - self.distance(p - by, reach);
        let slope = Vec2::new(along(Vec2::new(STEP, 0.0)), along(Vec2::new(0.0, STEP)));
        let steep = slope.length();
        if d == 0.0 || !steep.is_normal() { (Vec2::default(), d) } else { (slope.scaled(1.0 / steep), d) }
    }
}

fn collect(shape: &Shape, out: &mut Vec<Part>) {
    let filled = |set: &PolySet| Part::Filled(Outline::new(set));
    match shape {
        Shape::Circle { center, radius } => {
            out.push(Part::Bar { a: center.vec(), b: center.vec(), radius: *radius as f64 });
        }
        Shape::Track { line, width } => {
            out.push(Part::Bar { a: line.a.vec(), b: line.b.vec(), radius: *width as f64 / 2.0 });
        }
        Shape::Arc(arc) => {
            let points = arc_points(&arc.arc, arc.width, ARC_ERROR);
            let radius = (arc.width + ARC_ERROR) as f64 / 2.0;
            out.extend(points.windows(2).map(|w| Part::Bar { a: w[0].vec(), b: w[1].vec(), radius }));
        }
        Shape::Rect(r) => {
            let corners: Vec<Pt> = vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
            out.push(filled(&corners.into()));
        }
        Shape::Polygon(ring) if ring.len() > 2 => out.push(filled(&ring.clone().into())),
        Shape::Polygon(_) => {}
        Shape::Area(area) if area.is_empty() => {}
        Shape::Area(area) => {
            // One by one, as overlapping polygons would cut holes into each other.
            out.extend(area.polygons().polygons.iter().map(|p| filled(&p.clone().into())));
        }
        Shape::Group(parts) => parts.iter().for_each(|p| collect(p, out)),
    }
}
