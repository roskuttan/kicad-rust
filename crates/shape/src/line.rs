//! Nearest points of straight lines and circles.

use ecad_geom::{Pt, Vec2, pt, round};
use ecad_poly::{Segment, angle, resized};

/// The square of the distance, or the largest number if it is more than that. The centres of two
/// nearly straight arcs can be that far apart.
pub fn distance_sq(a: Pt, b: Pt) -> i64 {
    let (dx, dy) = (a.x as i64 - b.x as i64, a.y as i64 - b.y as i64);
    dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
}

/// The distance between two points, rounded to the nearest.
pub fn distance(a: Pt, b: Pt) -> i64 {
    let sq = distance_sq(a, b);
    let floor = sq.isqrt();
    floor + (sq - floor * floor > floor) as i64
}

pub fn halfway(a: Pt, b: Pt) -> Pt {
    let half = |a: i32, b: i32| a.wrapping_add(b) / 2;
    pt(half(a.x, b.x), half(a.y, b.y))
}

pub fn rescale(a: i64, b: i64, c: i64) -> i64 {
    let (n, c) = (a as i128 * b as i128, c as i128);
    let half = if (n < 0) != (c < 0) { -(c / 2) } else { c / 2 };
    ((n + half) / c) as i64
}

/// A point both lines share.
pub fn crossing(a: &Segment, b: &Segment) -> Option<Pt> {
    if !a.crosses(b) {
        return None;
    }
    let v = |s: &Segment| (s.b.x as i64 - s.a.x as i64, s.b.y as i64 - s.a.y as i64);
    let (d1, d2) = (v(a), v(b));
    let offset = (b.a.x as i64 - a.a.x as i64, b.a.y as i64 - a.a.y as i64);
    let det = d2.0 * d1.1 - d2.1 * d1.0;
    if det != 0 {
        let t = d1.0 * offset.1 - d1.1 * offset.0;
        let x = b.a.x as i64 + rescale(t, d2.0, det);
        let y = b.a.y as i64 + rescale(t, d2.1, det);
        return Some(pt(x as i32, y as i32));
    }
    // On one line: the middle of the part they share.
    let along = |p: Pt| if d1.0.abs() >= d1.1.abs() { (p.x, p.y) } else { (p.y, p.x) };
    let ((a1, side1), (a2, side2)) = (along(a.a), along(a.b));
    let (b1, b2) = (along(b.a).0, along(b.b).0);
    let middle = a1.min(a2).max(b1.min(b2)).wrapping_add(a1.max(a2).min(b1.max(b2))) / 2;
    let side = if a1 == a2 {
        side1
    } else {
        let part = rescale((middle - a1) as i64, (side2 - side1) as i64, (a2 - a1) as i64);
        side1 + part as i32
    };
    Some(if d1.0.abs() >= d1.1.abs() { pt(middle, side) } else { pt(side, middle) })
}

/// The point on each line that is nearest to the other, and their squared distance.
pub fn nearest_points(a: &Segment, b: &Segment) -> (Pt, Pt, i64) {
    if let Some(p) = crossing(a, b) {
        return (p, p, 0);
    }
    let pairs =
        [(a.a, b.nearest(a.a)), (a.b, b.nearest(a.b)), (a.nearest(b.a), b.a), (a.nearest(b.b), b.b)];
    let mut best = (pairs[0].0, pairs[0].1, distance_sq(pairs[0].0, pairs[0].1));
    for (p, q) in pairs {
        let d = distance_sq(p, q);
        if d < best.2 {
            best = (p, q, d);
        }
    }
    best
}

/// The parts of two parallel lines that run side by side. `None` if there are none, or if the
/// lines lie on each other.
pub fn side_by_side(a: &Segment, b: &Segment) -> Option<[Segment; 2]> {
    let between = |a: Pt, b: Pt| (b.x as i64 - a.x as i64, b.y as i64 - a.y as i64);
    let dot = |a: (i64, i64), b: (i64, i64)| a.0 * b.0 + a.1 * b.1;
    let cross = |a: (i64, i64), b: (i64, i64)| a.0 as i128 * b.1 as i128 - a.1 as i128 * b.0 as i128;
    let (d1, d2, offset) = (between(a.a, a.b), between(b.a, b.b), between(a.a, b.a));
    // Lines of a nanometre are parallel to anything.
    if dot(d1, d1) <= 2 || dot(d2, d2) <= 2 {
        return None;
    }
    let (det, t) = (cross(d2, d1), cross(d1, offset));
    let is_far = |from: i32, step: i64| i32::try_from(from as i128 + t * step as i128 / det).is_err();
    let is_parallel = if det == 0 { t != 0 } else { is_far(b.a.x, d2.0) || is_far(b.a.y, d2.1) };
    if !is_parallel {
        return None;
    }
    let along = |p: Pt| dot(d1, between(a.a, p));
    let (shadow1, shadow2) = (along(project(a, b.a)), along(project(a, b.b)));
    let length = dot(d1, d1);
    let (from, to) = (shadow1.min(shadow2).max(0), shadow1.max(shadow2).min(length));
    if from >= to {
        return None;
    }
    let at = |t: i64| pt(a.a.x + rescale(d1.0, t, length) as i32, a.a.y + rescale(d1.1, t, length) as i32);
    let own = Segment { a: at(from), b: at(to) };
    Some([own, Segment { a: project(b, own.a), b: project(b, own.b) }])
}

/// The point of an endless line that is nearest to another point.
fn project(line: &Segment, p: Pt) -> Pt {
    let (dx, dy) = (line.b.x as i64 - line.a.x as i64, line.b.y as i64 - line.a.y as i64);
    let t = dx * (p.x as i64 - line.a.x as i64) + dy * (p.y as i64 - line.a.y as i64);
    let length = dx * dx + dy * dy;
    pt(line.a.x + rescale(t, dx, length) as i32, line.a.y + rescale(t, dy, length) as i32)
}

/// The point on `a` nearest to `b`.
pub fn nearest_to(a: &Segment, b: &Segment) -> Pt {
    nearest_points(a, b).0
}

/// A circle line. The radius has no fractions, as in KiCad.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Round {
    pub center: Pt,
    pub radius: i32,
}

/// Points nearer than this to a circle count as on it.
const NEAR: i64 = 4;

impl Round {
    pub fn nearest(&self, p: Pt) -> Pt {
        self.towards(p - self.center)
    }

    pub fn furthest(&self, p: Pt) -> Pt {
        self.towards(self.center - p)
    }

    fn towards(&self, v: Pt) -> Pt {
        resized(if v == pt(0, 0) { pt(1, 0) } else { v }, self.radius) + self.center
    }

    /// Where the circle crosses a line.
    pub fn cross(&self, s: &Segment) -> impl Iterator<Item = Pt> + use<> {
        let s = *s;
        self.cross_line(&s).into_iter().flatten().filter(move |&p| s.distance_sq_to(p) <= 3)
    }

    pub(crate) fn cross_line(&self, s: &Segment) -> [Option<Pt>; 2] {
        let d = (s.b.x as i64 - s.a.x as i64, s.b.y as i64 - s.a.y as i64);
        let length = d.0 * d.0 + d.1 * d.1;
        let middle = if length == 0 {
            s.a
        } else {
            let to = (self.center.x as i64 - s.a.x as i64, self.center.y as i64 - s.a.y as i64);
            let t = d.0 * to.0 + d.1 * to.1;
            let x = s.a.x as i64 + rescale(t, d.0, length);
            pt(x as i32, (s.a.y as i64 + rescale(t, d.1, length)) as i32)
        };
        let off = distance(middle, self.center);
        let radius = self.radius as i64;
        if off > radius + NEAR {
            return [None, None];
        }
        if off >= radius - NEAR {
            return [Some(middle), None];
        }
        let half = ((radius * radius - off * off) as f64).sqrt() as i32;
        let along = resized(s.b - s.a, half);
        [Some(middle + along), Some(middle - along)]
    }

    /// Where two circles cross.
    pub fn cross_round(&self, other: &Round) -> impl Iterator<Item = Pt> + use<> {
        self.common(other).into_iter().flatten()
    }

    fn common(&self, other: &Round) -> [Option<Pt>; 2] {
        let d = distance(self.center, other.center) as i128;
        let (r1, r2) = (self.radius as i128, other.radius as i128);
        if d > r1 + r2 || d < (r1 - r2).abs() || d == 0 {
            return [None, None];
        }
        let x = (d * d + r1 * r1 - r2 * r2) / (2 * d);
        let rest = r1 * r1 - x * x;
        if rest < 0 {
            return [None, None];
        }
        let y = round((rest as f64).sqrt());
        let turn = -angle::of(other.center.vec() - self.center.vec());
        let at = |y: i32| angle::rotated(pt(x as i32, y), turn) + self.center;
        [Some(at(y)), (y != 0).then(|| at(-y))]
    }
}

/// The nearest point on a circle, with fractions.
pub fn nearest_on(center: Vec2, radius: f64, p: Vec2) -> Vec2 {
    let mut v = p - center;
    if v == Vec2::new(0.0, 0.0) {
        v.x = 1.0;
    }
    let (x, y) = if v.x.abs() == v.y.abs() {
        let side = radius.abs() * std::f64::consts::FRAC_1_SQRT_2;
        (side, side)
    } else {
        let (xx, yy, rr) = (v.x * v.x, v.y * v.y, radius * radius);
        ((rr * xx / (xx + yy)).sqrt(), (rr * yy / (xx + yy)).sqrt())
    };
    Vec2::new(center.x + x.copysign(v.x), center.y + y.copysign(v.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: (i32, i32), b: (i32, i32)) -> Segment {
        Segment { a: pt(a.0, a.1), b: pt(b.0, b.1) }
    }

    #[test]
    fn parallel_lines_run_side_by_side_where_both_are() {
        let long = line((0, 0), (1000, 0));
        let shared = side_by_side(&long, &line((1500, 200), (400, 200)));
        assert_eq!(shared, Some([line((400, 0), (1000, 0)), line((400, 200), (1000, 200))]));
        // Behind each other, at an angle, and on each other.
        assert_eq!(side_by_side(&long, &line((1001, 200), (2000, 200))), None);
        assert_eq!(side_by_side(&long, &line((0, 200), (1000, 400))), None);
        assert_eq!(side_by_side(&long, &line((400, 0), (1500, 0))), None);
    }
}
