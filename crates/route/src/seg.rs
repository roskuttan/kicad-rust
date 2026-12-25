//! What the router asks of a straight line, beyond what [`Segment`] knows. All of it rounds as
//! KiCad does.

use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::{Segment, length, rescale};

pub fn seg(a: Pt, b: Pt) -> Segment {
    Segment { a, b }
}

pub type Long = (i64, i64);

pub fn between(from: Pt, to: Pt) -> Long {
    (to.x as i64 - from.x as i64, to.y as i64 - from.y as i64)
}

pub fn dot(a: Long, b: Long) -> i64 {
    a.0 * b.0 + a.1 * b.1
}

pub fn cross(a: Long, b: Long) -> i64 {
    a.0 * b.1 - a.1 * b.0
}

pub fn distance_sq(a: Pt, b: Pt) -> i64 {
    let d = between(a, b);
    dot(d, d)
}

/// The distance between two points, rounded to the nearest.
pub fn distance(a: Pt, b: Pt) -> Nm {
    length(b - a)
}

/// The vector turned by a quarter, clockwise on screen.
pub fn perpendicular(v: Pt) -> Pt {
    pt(-v.y, v.x)
}

pub fn box_of(a: Pt, b: Pt) -> Rect {
    Rect { min: pt(a.x.min(b.x), a.y.min(b.y)), max: pt(a.x.max(b.x), a.y.max(b.y)) }
}

/// Points this close (squared) to a segment count as on it.
const ON_LINE_SQ: i64 = 3;

pub trait Line {
    fn length(&self) -> Nm;
    fn reversed(&self) -> Segment;
    fn middle(&self) -> Pt;
    /// Positive on one side of the endless line, negative on the other, 0 on it.
    fn side(&self, p: Pt) -> i64;
    fn line_distance(&self, p: Pt) -> Nm;
    /// Whether a point is on the segment, give or take a nanometre.
    fn has(&self, p: Pt) -> bool;
    fn has_within(&self, p: Pt, distance_sq: i64) -> bool;
    /// Whether both ends of the other one are on this endless line.
    fn in_line(&self, other: &Segment) -> bool;
    fn overlaps(&self, other: &Segment) -> bool;
    /// Whether the ends of the shorter are within `distance` of the longer one's line.
    fn nearly_in_line_with(&self, other: &Segment, distance: Nm) -> bool;
    /// Whether the ends of the shorter are about as far from the longer one's line.
    fn is_nearly_parallel_to(&self, other: &Segment) -> bool;
    /// The same, with a difference in the distances of up to `off`.
    fn is_parallel_within(&self, other: &Segment, off: Nm) -> bool;
    /// A point both have.
    fn meet(&self, other: &Segment) -> Option<Pt>;
    /// The same, unless they only share an end.
    fn meet_inside(&self, other: &Segment) -> Option<Pt>;
    /// Where the endless lines cross.
    fn lines_meet(&self, other: &Segment) -> Option<Pt>;
    /// The nearest point of the endless line.
    fn project(&self, p: Pt) -> Pt;
    fn parallel_through(&self, p: Pt) -> Segment;
    fn upright_through(&self, p: Pt) -> Segment;
    fn touches(&self, other: &Segment, clearance: Nm) -> bool;
    fn distance_between(&self, other: &Segment) -> Nm;
}

fn along(s: &Segment) -> Long {
    between(s.a, s.b)
}

/// The signed squared distances of the shorter one's ends from the longer one's line.
fn offsets(a: &Segment, b: &Segment) -> Option<(i64, i64)> {
    let long = |s: &Segment| dot(along(s), along(s));
    let (a, b) = if long(a) < long(b) { (b, a) } else { (a, b) };
    let l = long(a);
    let at = |p| {
        let det = cross(along(a), between(a.a, p));
        det.signum() * rescale(det, det, l)
    };
    (l != 0).then(|| (at(b.a), at(b.b)))
}

fn in_order(a: Nm, b: Nm) -> (Nm, Nm) {
    (a.min(b), a.max(b))
}

/// Where two segments on one line overlap.
fn shared_middle(a: &Segment, b: &Segment, inside: bool) -> Option<Pt> {
    let d = along(a);
    let flat = d.0.abs() >= d.1.abs();
    let split = |p: Pt| if flat { (p.x, p.y) } else { (p.y, p.x) };
    let ((a1, side1), (a2, side2)) = (split(a.a), split(a.b));
    let (from, to) = in_order(a1, a2);
    let (other_from, other_to) = in_order(split(b.a).0, split(b.b).0);
    if to < other_from || other_to < from {
        return None;
    }
    let (start, end) = (from.max(other_from), to.min(other_to));
    if inside
        && start == end
        && [from, to].contains(&start)
        && [other_from, other_to].contains(&start)
    {
        return None;
    }
    let middle = start.wrapping_add(end) / 2;
    let side = match a2 as i64 - a1 as i64 {
        0 => side1,
        run => side1 + rescale(middle as i64 - a1 as i64, side2 as i64 - side1 as i64, run) as Nm,
    };
    Some(if flat { pt(middle, side) } else { pt(side, middle) })
}

fn crossing(a: &Segment, b: &Segment, inside: bool) -> Option<Pt> {
    if !box_of(a.a, a.b).touches(&box_of(b.a, b.b)) {
        return None;
    }
    let (d1, d2, offset) = (along(a), along(b), between(a.a, b.a));
    let det = cross(d2, d1);
    let (p, q) = (cross(d2, offset), cross(d1, offset));
    if det == 0 {
        return if q == 0 { shared_middle(a, b, inside) } else { None };
    }
    let within = |n: i64| if det > 0 { (0..=det).contains(&n) } else { (det..=0).contains(&n) };
    let at_end = |n: i64| n == 0 || n == det;
    if !within(p) || !within(q) || (inside && at_end(p) && at_end(q)) {
        return None;
    }
    let x = b.a.x as i64 + rescale(q, d2.0, det);
    let y = b.a.y as i64 + rescale(q, d2.1, det);
    Some(pt(x.try_into().ok()?, y.try_into().ok()?))
}

impl Line for Segment {
    fn length(&self) -> Nm {
        distance(self.a, self.b)
    }

    fn reversed(&self) -> Segment {
        seg(self.b, self.a)
    }

    fn middle(&self) -> Pt {
        let d = self.b - self.a;
        self.a + halved(d)
    }

    fn side(&self, p: Pt) -> i64 {
        cross(along(self), between(self.a, p)).signum()
    }

    fn line_distance(&self, p: Pt) -> Nm {
        let l = dot(along(self), along(self));
        if l == 0 {
            return 0;
        }
        let det = cross(along(self), between(self.a, p));
        rescale(det, det, l).isqrt() as Nm
    }

    fn has(&self, p: Pt) -> bool {
        self.has_within(p, ON_LINE_SQ)
    }

    fn has_within(&self, p: Pt, distance_sq: i64) -> bool {
        self.distance_sq_to(p) <= distance_sq
    }

    fn in_line(&self, other: &Segment) -> bool {
        let off = |p| cross(along(self), between(self.a, p)).abs();
        off(other.a) <= 1 && off(other.b) <= 1
    }

    fn overlaps(&self, other: &Segment) -> bool {
        if other.a == other.b {
            return self.a != other.a && self.b != other.a && self.has(other.a);
        }
        self.in_line(other)
            && (self.has(other.a) || self.has(other.b) || other.has(self.a) || other.has(self.b))
    }

    fn nearly_in_line_with(&self, other: &Segment, distance: Nm) -> bool {
        let limit = distance as i64 * distance as i64;
        offsets(self, other).is_some_and(|(a, b)| a.abs() <= limit && b.abs() <= limit)
    }

    fn is_nearly_parallel_to(&self, other: &Segment) -> bool {
        self.is_parallel_within(other, 1)
    }

    fn is_parallel_within(&self, other: &Segment, off: Nm) -> bool {
        let limit = off as i64 * off as i64;
        offsets(self, other).is_some_and(|(a, b)| (a - b).abs() <= limit)
    }

    fn meet(&self, other: &Segment) -> Option<Pt> {
        crossing(self, other, false)
    }

    fn meet_inside(&self, other: &Segment) -> Option<Pt> {
        crossing(self, other, true)
    }

    fn lines_meet(&self, other: &Segment) -> Option<Pt> {
        let (d1, d2, offset) = (along(self), along(other), between(self.a, other.a));
        let det = cross(d2, d1);
        let q = cross(d1, offset);
        if det == 0 {
            return (q == 0).then(|| match () {
                _ if other.a == other.b => other.a,
                _ if self.a == self.b => self.a,
                _ => halved(self.a + other.a),
            });
        }
        let x = other.a.x as i64 + rescale(q, d2.0, det);
        let y = other.a.y as i64 + rescale(q, d2.1, det);
        Some(pt(x.try_into().ok()?, y.try_into().ok()?))
    }

    fn project(&self, p: Pt) -> Pt {
        let d = along(self);
        let l = dot(d, d);
        if l == 0 {
            return self.a;
        }
        let t = dot(d, between(self.a, p));
        self.a + pt(rescale(t, d.0, l) as Nm, rescale(t, d.1, l) as Nm)
    }

    fn parallel_through(&self, p: Pt) -> Segment {
        seg(p, p + (self.b - self.a))
    }

    fn upright_through(&self, p: Pt) -> Segment {
        seg(p, p + perpendicular(self.b - self.a))
    }

    fn touches(&self, other: &Segment, clearance: Nm) -> bool {
        if clearance < 0 {
            return false;
        }
        let near = |d: i64| d == 0 || d < clearance as i64 * clearance as i64;
        if self.a == self.b {
            // KiCad compares whole distances here.
            let d = other.distance_to(self.a);
            return d == 0 || d < clearance;
        }
        if other.a == other.b {
            let d = self.distance_to(other.a);
            return d == 0 || d < clearance;
        }
        if !box_of(self.a, self.b).grown(clearance.max(1)).touches(&box_of(other.a, other.b)) {
            return false;
        }
        self.crosses(other)
            || near(self.distance_sq_to(other.a))
            || near(self.distance_sq_to(other.b))
            || near(other.distance_sq_to(self.a))
            || near(other.distance_sq_to(self.b))
    }

    fn distance_between(&self, other: &Segment) -> Nm {
        self.distance_sq(other).isqrt() as Nm
    }
}

/// Half of a vector, rounded away from zero as KiCad's divisions of points do.
pub fn halved(v: Pt) -> Pt {
    let half = |c: Nm| ecad_geom::round(c as f64 / 2.0);
    pt(half(v.x), half(v.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeting_points() {
        let a = seg(pt(0, 0), pt(100, 0));
        assert_eq!(a.meet(&seg(pt(50, -50), pt(50, 50))), Some(pt(50, 0)));
        assert_eq!(a.meet(&seg(pt(50, 1), pt(50, 50))), None);
        assert_eq!(a.lines_meet(&seg(pt(50, 1), pt(50, 50))), Some(pt(50, 0)));
        assert_eq!(a.meet(&seg(pt(100, 0), pt(150, 50))), Some(pt(100, 0)));
        assert_eq!(a.meet_inside(&seg(pt(100, 0), pt(150, 50))), None);
        assert_eq!(a.meet_inside(&seg(pt(100, 0), pt(150, 0))), None);
        assert_eq!(a.meet_inside(&seg(pt(60, 0), pt(150, 0))), Some(pt(80, 0)));
    }

    #[test]
    fn clearance_is_allowed_but_not_less() {
        let a = seg(pt(0, 0), pt(100, 0));
        let b = seg(pt(0, 10), pt(100, 30));
        assert!(!a.touches(&b, 10) && a.touches(&b, 11));
        assert!(a.touches(&seg(pt(0, 0), pt(0, 0)), 0));
    }
}
