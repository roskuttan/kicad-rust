//! Whether shapes are near each other, without finding out where. This is asked millions of times
//! when routing. The answers are the same as those of `Shape::hit`, to the last nanometre.

use crate::{distance_sq, edges, near_enough, rect_sides};
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::{Ring, Segment, ring_contains};

fn box_of(s: &Segment) -> Rect {
    let (a, b) = (s.a, s.b);
    Rect { min: Pt { x: a.x.min(b.x), y: a.y.min(b.y) }, max: Pt { x: a.x.max(b.x), y: a.y.max(b.y) } }
}

/// The squared distance between two boxes, 0 when they touch.
fn gap_sq(a: &Rect, b: &Rect) -> i64 {
    let gap = |a: (Nm, Nm), b: (Nm, Nm)| (b.0 as i64 - a.1 as i64).max(a.0 as i64 - b.1 as i64).max(0);
    let x = gap((a.min.x, a.max.x), (b.min.x, b.max.x));
    let y = gap((a.min.y, a.max.y), (b.min.y, b.max.y));
    x * x + y * y
}

pub fn rects(a: &Rect, b: &Rect, clearance: Nm) -> bool {
    near_enough(gap_sq(a, b), clearance)
}

/// `measure` gives the squared distance of a point.
fn lines_by(
    a: &Segment,
    b: &Segment,
    clearance: Nm,
    measure: impl Fn(&Segment, Pt) -> i64,
) -> bool {
    if !rects(&box_of(a), &box_of(b), clearance) {
        return false;
    }
    if a.a == a.b || b.a == b.b {
        let (line, p) = if a.a == a.b { (b, a.a) } else { (a, b.a) };
        return near_enough(line.distance_sq_to(p), clearance);
    }
    let is_near = |s: &Segment, p: Pt| near_enough(measure(s, p), clearance);
    is_near(a, b.a) || is_near(a, b.b) || is_near(b, a.a) || is_near(b, a.b) || a.crosses(b)
}

pub fn lines(a: &Segment, b: &Segment, clearance: Nm) -> bool {
    lines_by(a, b, clearance, |s, p| distance_sq(s.nearest(p), p))
}

pub fn rect_line(r: &Rect, s: &Segment, clearance: Nm) -> bool {
    rects(r, &box_of(s), clearance)
        && (r.contains(s.a) || r.contains(s.b) || rect_sides(r).iter().any(|e| lines(e, s, clearance)))
}

pub fn ring_line(ring: &Ring, s: &Segment, clearance: Nm) -> bool {
    rects(&Rect::of(ring.iter().copied()), &box_of(s), clearance)
        && (edges(ring).any(|e| lines(&e, s, clearance)) || ring_contains(ring, s.a))
}

pub fn rings(a: &Ring, b: &Ring, clearance: Nm) -> bool {
    let (Some(&a0), Some(&b0)) = (a.first(), b.first()) else { return false };
    let bounds = Rect::of(b.iter().copied());
    if !rects(&Rect::of(a.iter().copied()), &bounds, clearance) {
        return false;
    }
    let mut near = edges(a).filter(|s| rects(&box_of(s), &bounds, clearance));
    ring_contains(b, a0)
        || ring_contains(a, b0)
        || near.any(|s| edges(b).any(|t| lines_by(&s, &t, clearance, Segment::distance_sq_to)))
}

#[cfg(test)]
mod tests {
    use crate::Shape;
    use ecad_geom::{Nm, Pt, Rect, pt};

    /// The same sequence each time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, range: std::ops::Range<Nm>) -> Nm {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            range.start + ((self.0 >> 33) % (range.end - range.start) as u64) as Nm
        }

        fn point(&mut self, size: Nm) -> Pt {
            pt(self.roll(-size..size), self.roll(-size..size))
        }

        fn shape(&mut self, size: Nm) -> Shape {
            let at = self.point(size);
            let to = at + self.point(size);
            match self.roll(0..6) {
                0 => Shape::track(at, to, self.roll(0..size)),
                1 => Shape::track(at, pt(at.x, to.y), self.roll(0..size)),
                2 => Shape::Rect(Rect::of([at, to])),
                3 => Shape::Circle { center: at, radius: self.roll(0..size) },
                4 => Shape::Polygon((0..self.roll(3..7)).map(|_| at + self.point(size)).collect()),
                _ => Shape::Group(vec![Shape::track(at, to, 2), Shape::Rect(Rect::of([to]))]),
            }
        }
    }

    #[test]
    fn touching_is_having_a_hit() {
        let mut dice = Dice(7);
        let mut near = 0;
        for size in [3, 10, 100, 1_000_000, 100_000_000] {
            for _ in 0..40_000 {
                let (a, b) = (dice.shape(size), dice.shape(size));
                let clearance = dice.roll(-1..size);
                let hit = a.hit(&b, clearance);
                assert_eq!(a.touches(&b, clearance), hit.is_some(), "{a:?} {b:?} {clearance}");
                near += hit.is_some_and(|h| h.distance > 0) as usize;
            }
        }
        assert!(near > 10_000, "{near}");
    }
}
