//! Polygon sets in whole nanometres: joining, cutting, growing, and turning round shapes into
//! points. Every function gives the same points in the same order as KiCad 11, so fills, solder
//! masks and Gerbers come out the same.

pub mod angle;
mod clip;
mod curve;
mod fracture;
mod index;
mod segment;
mod shapes;
mod split;

pub use clip::Corners;
pub use curve::{bezier, ellipse};
pub use segment::{Segment, length, rescale, resized};
pub use shapes::{
    CornerSet, Fit, arc, arc_center, arc_is_straight, arc_points, arc_points_about, arc_sweep, circle, oval,
    pad_circle, pad_oval, rect, ring, round_rect, segments_for, trapezoid,
};

use ecad_geom::{Angle, Pt, Rect};

/// A closed outline. The last point is not repeated.
pub type Ring = Vec<Pt>;

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Polygon {
    pub outline: Ring,
    pub holes: Vec<Ring>,
}

/// Any number of polygons, which may touch or overlap until [`PolySet::simplify`] joins them.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PolySet {
    pub polygons: Vec<Polygon>,
}

impl Polygon {
    pub fn new(outline: Ring) -> Polygon {
        Polygon { outline, holes: Vec::new() }
    }

    /// The outline, then the holes.
    pub fn rings(&self) -> impl Iterator<Item = &Ring> {
        std::iter::once(&self.outline).chain(&self.holes)
    }

    pub fn rings_mut(&mut self) -> impl Iterator<Item = &mut Ring> {
        std::iter::once(&mut self.outline).chain(&mut self.holes)
    }

    pub fn contains(&self, p: Pt) -> bool {
        ring_contains(&self.outline, p) && !self.holes.iter().any(|h| ring_contains(h, p))
    }

    pub fn area(&self) -> f64 {
        let holes: f64 = self.holes.iter().map(|h| ring_area(h).abs()).sum();
        ring_area(&self.outline).abs() - holes
    }
}

impl PolySet {
    pub fn new() -> PolySet {
        PolySet::default()
    }

    pub fn is_empty(&self) -> bool {
        self.polygons.is_empty()
    }

    pub fn push(&mut self, outline: Ring) {
        self.polygons.push(Polygon::new(outline));
    }

    pub fn append(&mut self, other: PolySet) {
        self.polygons.extend(other.polygons);
    }

    pub fn rings(&self) -> impl Iterator<Item = &Ring> {
        self.polygons.iter().flat_map(Polygon::rings)
    }

    pub fn map(&mut self, f: impl Fn(Pt) -> Pt) {
        let rings = self.polygons.iter_mut().flat_map(Polygon::rings_mut);
        rings.flatten().for_each(|p| *p = f(*p));
    }

    pub fn shift(&mut self, by: Pt) {
        self.map(|p| p + by);
    }

    /// Turns everything around the origin.
    pub fn rotate(&mut self, angle: Angle) {
        self.map(|p| angle::rotated(p, angle.0));
    }

    pub fn contains(&self, p: Pt) -> bool {
        self.polygons.iter().any(|poly| poly.contains(p))
    }

    /// The area without holes. Overlaps count twice.
    pub fn area(&self) -> f64 {
        self.polygons.iter().map(Polygon::area).sum()
    }

    /// The smallest outline without notches around everything.
    pub fn hull(&self) -> PolySet {
        let mut points: Vec<Pt> = self.polygons.iter().flat_map(|p| p.outline.iter().copied()).collect();
        points.sort_by_key(|p| (p.x, p.y));
        let turns_right = |a: Pt, b: Pt, c: Pt| {
            let d = |v: i32, w: i32| v as i64 - w as i64;
            d(b.x, a.x) * d(c.y, a.y) - d(b.y, a.y) * d(c.x, a.x) <= 0
        };
        let mut out: Vec<Pt> = Vec::new();
        let mut add = |p: Pt, least: usize| {
            while out.len() >= least && turns_right(out[out.len() - 2], out[out.len() - 1], p) {
                out.pop();
            }
            out.push(p);
            out.len()
        };
        let mut count = 0;
        for &p in &points {
            count = add(p, 2);
        }
        for &p in points.iter().rev().skip(1) {
            add(p, count + 1);
        }
        if out.len() > 1 && out.first() == out.last() {
            out.pop();
        }
        out.into()
    }

    pub fn bounds(&self) -> Rect {
        Rect::of(self.polygons.iter().flat_map(|p| &p.outline).copied())
    }

    /// The smallest squared distance to a segment, 0 when it touches or lies inside.
    pub fn distance_sq(&self, to: &Segment) -> i64 {
        if self.contains(to.a) {
            return 0;
        }
        let edges = self.rings().flat_map(|r| edges(r));
        edges.map(|e| e.distance_sq(to)).min().unwrap_or(i64::MAX)
    }
}

impl From<Polygon> for PolySet {
    fn from(p: Polygon) -> PolySet {
        PolySet { polygons: vec![p] }
    }
}

impl From<Ring> for PolySet {
    fn from(outline: Ring) -> PolySet {
        Polygon::new(outline).into()
    }
}

/// The ring's sides in order, the closing one last.
pub fn edges(ring: &[Pt]) -> impl Iterator<Item = Segment> + '_ {
    let next = ring.iter().cycle().skip(1);
    ring.iter().zip(next).map(|(&a, &b)| Segment { a, b })
}

/// Positive when the ring runs clockwise on screen.
pub fn ring_area(ring: &[Pt]) -> f64 {
    let Some(&last) = ring.last() else { return 0.0 };
    let mut previous = last;
    let mut area = 0.0;
    for &p in ring {
        area += (previous.x as f64 + p.x as f64) * (previous.y as f64 - p.y as f64);
        previous = p;
    }
    -area * 0.5
}

pub fn ring_contains(ring: &[Pt], p: Pt) -> bool {
    if ring.len() < 3 {
        return false;
    }
    let mut inside = false;
    for Segment { a, b } in edges(ring) {
        if (a.y >= p.y) == (b.y >= p.y) {
            continue;
        }
        let (dx, dy) = (b.x as i64 - a.x as i64, b.y as i64 - a.y as i64);
        inside ^= p.x as i64 - (a.x as i64) < segment::rescale(dx, p.y as i64 - a.y as i64, dy);
    }
    inside
}

/// Leaves out points closer than `tolerance` nm to the line between their neighbours.
pub fn simplify_ring(ring: &[Pt], tolerance: i32) -> Ring {
    let n = ring.len();
    if n < 3 {
        return ring.to_vec();
    }
    let mut out = Vec::with_capacity(n);
    let mut start = 0;
    while start < n {
        out.push(ring[start]);
        let mut end = (start + 2) % n;
        while end != start {
            let line = Segment { a: ring[start], b: ring[end] };
            let mut between = std::iter::successors(Some((start + 1) % n), |i| Some((i + 1) % n));
            if !between.by_ref().take_while(|&i| i != end).all(|i| line.hits(ring[i], tolerance)) {
                break;
            }
            end = (end + 1) % n;
        }
        let next = (end + n - 1) % n;
        if end == (start + 2) % n {
            start += 1;
        } else if next <= start {
            break;
        } else {
            start = next;
        }
    }
    if out.len() == 1 {
        out.push(ring[n - 1]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    fn square(at: i32, size: i32) -> Ring {
        vec![pt(at, at), pt(at + size, at), pt(at + size, at + size), pt(at, at + size)]
    }

    #[test]
    fn hole_is_outside() {
        let p = Polygon { outline: square(0, 100), holes: vec![square(40, 20)] };
        assert!(p.contains(pt(10, 10)));
        assert!(!p.contains(pt(50, 50)));
        assert_eq!(p.area(), 9600.0);
        let set = PolySet::from(p);
        let inside = Segment { a: pt(50, 50), b: pt(51, 50) };
        assert_eq!(set.distance_sq(&inside), 81);
    }

    #[test]
    fn simplify_drops_points_on_lines() {
        let ring = vec![pt(0, 0), pt(50, 0), pt(100, 0), pt(100, 100), pt(0, 100), pt(0, 50)];
        assert_eq!(simplify_ring(&ring, 0), square(0, 100));
    }
}
