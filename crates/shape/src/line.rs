//! Nearest points of straight lines and circles.

use ecad_geom::{Pt, Vec2, pt, round};
use ecad_poly::{Segment, angle, resized};

pub fn distance_sq(a: Pt, b: Pt) -> i64 {
    let (dx, dy) = (a.x as i64 - b.x as i64, a.y as i64 - b.y as i64);
    dx * dx + dy * dy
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
        let d = distance(self.center, other.center);
        let (r1, r2) = (self.radius as i64, other.radius as i64);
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
