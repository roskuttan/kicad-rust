use ecad_geom::{Pt, pt};

/// A straight line between two points. Distances and crossings are rounded as in KiCad.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Segment {
    pub a: Pt,
    pub b: Pt,
}

/// A vector whose products still fit in 64 bits, unless it reaches across nearly all places there
/// are, as arcs with a far centre can. Then they stop at the largest number.
type Long = (i64, i64);

fn between(from: Pt, to: Pt) -> Long {
    (to.x as i64 - from.x as i64, to.y as i64 - from.y as i64)
}

fn dot(a: Long, b: Long) -> i64 {
    a.0.saturating_mul(b.0).saturating_add(a.1.saturating_mul(b.1))
}

fn cross(a: Long, b: Long) -> i64 {
    a.0.saturating_mul(b.1).saturating_sub(a.1.saturating_mul(b.0))
}

/// `a * b / c`, rounded to the nearest.
pub fn rescale(a: i64, b: i64, c: i64) -> i64 {
    if let Some(n) = a.checked_mul(b)
        && let Some(n) = n.checked_add(if (n < 0) != (c < 0) { -(c / 2) } else { c / 2 })
    {
        return n / c;
    }
    let (n, c) = (a as i128 * b as i128, c as i128);
    let half = if (n < 0) != (c < 0) { -(c / 2) } else { c / 2 };
    ((n + half) / c) as i64
}

/// The length of a vector, rounded to the nearest.
pub fn length(v: Pt) -> i32 {
    let v = (v.x as i64, v.y as i64);
    let n = dot(v, v) as u64;
    let floor = n.isqrt();
    (floor + (n - floor * floor > floor) as u64).min(i32::MAX as u64) as i32
}

/// The same direction with another length. A negative length turns it around.
pub fn resized(v: Pt, length: i32) -> Pt {
    if v == pt(0, 0) {
        return v;
    }
    let (x, y) = (v.x as i64, v.y as i64);
    let (new_x, new_y) = if x.abs() == y.abs() {
        let side = (length as f64).abs() * std::f64::consts::FRAC_1_SQRT_2;
        (side, side)
    } else {
        let (xx, yy, wanted) = (x * x, y * y, length as i64 * length as i64);
        let side = |part| (rescale(wanted, part, xx + yy) as f64).sqrt();
        (side(xx), side(yy))
    };
    let sign = |c: i64| if (c < 0) != (length < 0) { -1 } else { 1 };
    if length == 0 {
        return pt(0, 0);
    }
    pt(sign(x) * ecad_geom::round(new_x), sign(y) * ecad_geom::round(new_y))
}

impl Segment {
    fn along(&self) -> Long {
        between(self.a, self.b)
    }

    /// The squared distance to a point.
    pub fn distance_sq_to(&self, p: Pt) -> i64 {
        let (ab, ap) = (self.along(), between(self.a, p));
        let e = dot(ap, ab);
        if e <= 0 {
            return dot(ap, ap);
        }
        let f = dot(ab, ab);
        if e >= f {
            let bp = between(self.b, p);
            return dot(bp, bp);
        }
        let cross = (ab.0 as i128 * ap.1 as i128 - ab.1 as i128 * ap.0 as i128) as f64;
        (cross * cross / f as f64).round() as i64
    }

    /// The distance to a point, rounded down.
    pub fn distance_to(&self, p: Pt) -> i32 {
        self.distance_sq_to(p).isqrt() as i32
    }

    pub fn nearest(&self, p: Pt) -> Pt {
        let d = self.along();
        let length = dot(d, d);
        let t = dot(d, between(self.a, p));
        if length == 0 || t < 0 {
            return self.a;
        }
        if t > length {
            return self.b;
        }
        self.a + pt(rescale(t, d.0, length) as i32, rescale(t, d.1, length) as i32)
    }

    /// The squared distance to another segment, 0 when they cross.
    pub fn distance_sq(&self, other: &Segment) -> i64 {
        if self.a == self.b {
            return other.distance_sq_to(self.a);
        }
        if other.a == other.b {
            return self.distance_sq_to(other.a);
        }
        if self.crosses(other) {
            return 0;
        }
        let to = |s: &Segment, p: Pt| {
            let d = between(p, s.nearest(p));
            dot(d, d)
        };
        to(other, self.a).min(to(other, self.b)).min(to(self, other.a)).min(to(self, other.b))
    }

    /// Whether the two share a point.
    pub fn crosses(&self, other: &Segment) -> bool {
        let apart = |a: i32, b: i32, c: i32, d: i32| a.max(b) < c.min(d) || c.max(d) < a.min(b);
        if apart(self.a.x, self.b.x, other.a.x, other.b.x)
            || apart(self.a.y, self.b.y, other.a.y, other.b.y)
        {
            return false;
        }
        let (d1, d2, offset) = (self.along(), other.along(), between(self.a, other.a));
        let det = cross(d2, d1);
        if det == 0 {
            // Side by side, or on one line, where overlapping bounds mean a shared point.
            return cross(d1, offset) == 0;
        }
        let within = |n: i64| if det > 0 { (0..=det).contains(&n) } else { (det..=0).contains(&n) };
        within(cross(d1, offset)) && within(cross(d2, offset))
    }

    /// Where the endless lines through both cross. `None` when they are parallel.
    pub(crate) fn line_crossing(&self, other: &Segment) -> Option<Pt> {
        let (d1, d2, offset) = (self.along(), other.along(), between(self.a, other.a));
        let det = cross(d2, d1);
        let t = cross(d1, offset);
        if det == 0 {
            return (t == 0).then(|| match () {
                _ if other.a == other.b => other.a,
                _ if self.a == self.b => self.a,
                _ => crate::shapes::halved(self.a + other.a),
            });
        }
        let x = other.a.x as i64 + rescale(t, d2.0, det);
        let y = other.a.y as i64 + rescale(t, d2.1, det);
        Some(pt(x.try_into().ok()?, y.try_into().ok()?))
    }

    /// Positive on one side of the endless line, negative on the other, 0 on it.
    pub(crate) fn side(&self, p: Pt) -> i64 {
        cross(self.along(), between(self.a, p)).signum()
    }

    /// The point mirrored at the endless line.
    pub(crate) fn reflect(&self, p: Pt) -> Pt {
        let d = self.along();
        let length = dot(d, d);
        if length == 0 {
            return p;
        }
        let t = dot(d, between(self.a, p));
        let x = self.a.x as i64 + rescale(t, d.0, length);
        let y = self.a.y as i64 + rescale(t, d.1, length);
        pt((2 * x - p.x as i64) as i32, (2 * y - p.y as i64) as i32)
    }

    /// Whether both ends of the shorter one are within `distance` of the longer one's line.
    pub fn nearly_in_line(&self, other: &Segment, distance: i32) -> bool {
        let long = |s: &Segment| dot(s.along(), s.along());
        let (a, b) = if long(self) < long(other) { (other, self) } else { (self, other) };
        let length = long(a);
        let near = |p| {
            let det = cross(a.along(), between(a.a, p));
            rescale(det, det, length) <= distance as i64 * distance as i64
        };
        length != 0 && near(b.a) && near(b.b)
    }

    /// Whether a point is on the line, or within `distance` of it.
    pub fn hits(&self, p: Pt, distance: i32) -> bool {
        let (a, b) = (self.a, self.b);
        let (min, max) = (pt(a.x.min(b.x), a.y.min(b.y)), pt(a.x.max(b.x), a.y.max(b.y)));
        if min.y - p.y > distance
            || p.y - max.y > distance
            || min.x - p.x > distance
            || p.x - max.x > distance
        {
            return false;
        }
        if a.x == b.x && p.y > min.y && p.y < max.y {
            return (a.x - p.x).abs() <= distance;
        }
        if a.y == b.y && p.x > min.x && p.x < max.x {
            return (a.y - p.y).abs() <= distance;
        }
        self.distance_sq_to(p) < (distance as i64 + 1).pow(2)
    }
}
