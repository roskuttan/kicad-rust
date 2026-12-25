use crate::index::Index;
use crate::segment::{length, resized};
use crate::shapes::halved;
use crate::{PolySet, Polygon, Ring, Segment, edges, ring_contains};
use ecad_geom::{Pt, pt};

impl PolySet {
    /// Splits outlines whose sides run along each other with nothing between them, so that a
    /// strip without any width does not hold two shapes together.
    pub(crate) fn split_waists(&mut self) {
        let mut i = 0;
        while i < self.polygons.len() {
            while let Some((a, b)) = self.waist(i) {
                let ring = &self.polygons[i].outline;
                let (first, second) = (walk(ring, a + 1, b), walk(ring, b + 1, a));
                self.polygons[i].outline = first;
                self.polygons.push(Polygon::new(second));
            }
            i += 1;
        }
    }

    /// The first two sides of polygon `i` with such a strip.
    fn waist(&self, i: usize) -> Option<(usize, usize)> {
        let sides: Vec<Segment> = edges(&self.polygons[i].outline).collect();
        let n = sides.len();
        let index = Index::new(&sides);
        sides.iter().enumerate().find_map(|(i, side)| {
            index.find(side, |j| {
                if j == i || j == (i + 1) % n || j == (i + n - 1) % n {
                    return None;
                }
                let other = sides[j];
                let same = other == *side || (other.a == side.b && other.b == side.a);
                (!same && side.nearly_in_line(&other, 10) && self.empty_around(side, &other))
                    .then_some((i, j))
            })
        })
    }

    /// Whether there is nothing on either side of where two segments on one line overlap.
    fn empty_around(&self, a: &Segment, b: &Segment) -> bool {
        let d = pt(a.b.x - a.a.x, a.b.y - a.a.y);
        let mut ends = [a.a, a.b, b.a, b.b];
        if d.x.abs() >= d.y.abs() {
            ends.sort_unstable_by_key(|p| (p.x, p.y));
        } else {
            ends.sort_unstable_by_key(|p| (p.y, p.x));
        }
        let [_, s, e, _] = ends;
        let along = e - s;
        if length(along) <= 25 {
            return false;
        }
        let middle = halved(s + e);
        let aside = resized(pt(-along.y, along.x), 10);
        let inside = |p| self.polygons.iter().any(|poly| ring_contains(&poly.outline, p));
        !inside(middle + aside) && !inside(middle - aside)
    }
}

/// The points from one corner to another, both included.
fn walk(ring: &[Pt], from: usize, to: usize) -> Ring {
    let n = ring.len();
    let count = (to + n - from % n) % n + 1;
    let mut out: Ring = (0..count).map(|i| ring[(from + i) % n]).collect();
    out.dedup();
    out
}
