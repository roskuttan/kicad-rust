//! Bézier curves and ellipses as points.

use ecad_geom::{Pt, Vec2};

/// How often an ellipse may be cut in half.
const ELLIPSE_DEPTH: u32 = 20;

/// A cubic curve as points before rounding, ends included.
pub fn bezier(points: [Vec2; 4], max_error: i32) -> Vec<Vec2> {
    let curve = Cubic(points);
    let error = if max_error <= 0 { 10.0 } else { max_error as f64 };
    let mut out = vec![curve.0[0]];
    if curve.surely_has_no_inflection() {
        curve.parabolas(error, &mut out);
        return out;
    }
    match curve.inflections()[..] {
        [first, _] => {
            let (start, rest) = curve.cut(first);
            start.parabolas(error, &mut out);
            let Some(&second) = rest.inflections().first() else {
                out.push(rest.0[3]);
                return out;
            };
            let (middle, end) = rest.cut(second);
            middle.halves(error, &mut out);
            end.parabolas(error, &mut out);
        }
        [only] => {
            let (start, end) = curve.cut(only);
            start.parabolas(error, &mut out);
            end.parabolas(error, &mut out);
        }
        _ => curve.parabolas(error, &mut out),
    }
    out
}

#[derive(Clone, Copy)]
struct Cubic([Vec2; 4]);

impl Cubic {
    fn is_flat(&self, max_error: f64) -> bool {
        let [a, b, c, d] = self.0;
        let chord = d - a;
        let (cross1, cross2) = (chord.cross(b - a), chord.cross(c - a));
        let inverse = 1.0 / chord.dot(chord);
        let d1 = (cross1 * cross1) * inverse;
        let d2 = (cross2 * cross2) * inverse;
        let factor = if cross1 * cross2 > 0.0 { 3.0 / 4.0 } else { 4.0 / 9.0 };
        let (f2, limit) = (factor * factor, max_error * max_error);
        d1 * f2 <= limit && d2 * f2 <= limit
    }

    fn surely_has_no_inflection(&self) -> bool {
        let [a, b, c, d] = self.0;
        let (ab, bc, cd) = (b - a, c - b, d - c);
        let turn = ab.cross(bc);
        if turn * bc.cross(cd) < 0.0 {
            return false;
        }
        turn * ab.cross(cd) > 0.0 || (ab.dot(bc) > 0.0) != (bc.dot(cd) > 0.0)
    }

    /// Where the curve starts to bend the other way.
    fn inflections(&self) -> Vec<f64> {
        let [p, q, r, s] = self.0;
        let sum =
            |f: fn([f64; 4]) -> f64| Vec2::new(f([p.x, q.x, r.x, s.x]), f([p.y, q.y, r.y, s.y]));
        let v3 = sum(|[a, b, c, d]| -a + 3.0 * b - 3.0 * c + d);
        let v2 = sum(|[a, b, c, _]| 3.0 * a - 6.0 * b + 3.0 * c);
        let v1 = sum(|[a, b, _, _]| -3.0 * a + 3.0 * b);
        let (a, b, c) = (3.0 * v3.cross(v2), 3.0 * v3.cross(v1), v2.cross(v1));
        let square = b * b - 4.0 * a * c;
        if square < 0.0 || a == 0.0 {
            return Vec::new();
        }
        let root = square.sqrt();
        let mut found = vec![(-b + root) / (2.0 * a), (-b - root) / (2.0 * a)];
        found.retain(|t| *t > 0.0 && *t < 1.0);
        found.sort_by(f64::total_cmp);
        if let [first, second] = found[..]
            && second - first <= 0.00001
        {
            found.pop();
        }
        found
    }

    fn cut(&self, t: f64) -> (Cubic, Cubic) {
        let mix = |a: Vec2, b: Vec2| a + (b - a).scaled(t);
        let [a, b, c, d] = self.0;
        let left1 = mix(a, b);
        let between = mix(b, c);
        let left2 = mix(left1, between);
        let right2 = mix(c, d);
        let right1 = mix(between, right2);
        let shared = mix(left2, right1);
        (Cubic([a, left1, left2, shared]), Cubic([shared, right1, right2, d]))
    }

    /// Cuts in half until every piece is flat.
    fn halves(&self, max_error: f64, out: &mut Vec<Vec2>) {
        let mut stack = vec![*self];
        while let Some(c) = stack.pop() {
            if c.0[3] == c.0[0] {
                continue;
            }
            if c.is_flat(max_error) {
                out.push(c.0[3]);
            } else {
                let (left, right) = c.cut(0.5);
                stack.extend([right, left]);
            }
        }
    }

    /// Cuts off pieces that are as long as the error allows, taking each for a parabola.
    fn parabolas(&self, max_error: f64, out: &mut Vec<Vec2>) {
        let mut rest = *self;
        loop {
            if rest.0.iter().any(|p| p.x.is_nan() || p.y.is_nan()) {
                return;
            }
            if rest.is_flat(max_error) {
                return out.push(rest.0[3]);
            }
            let t = 2.0 * (max_error / (3.0 * rest.third_point_offset())).sqrt();
            // Also catches a third point on the line through the first two.
            if t > 1.0 {
                return rest.halves(max_error, out);
            }
            let (piece, after) = rest.cut(t);
            if piece.is_flat(max_error) {
                out.push(piece.0[3]);
            } else {
                piece.halves(max_error, out);
            }
            rest = after;
        }
    }

    fn third_point_offset(&self) -> f64 {
        let [a, b, c, _] = self.0;
        let d = b - a;
        let square = d.dot(d);
        if square < 1e-6 {
            return 0.0;
        }
        let length = square.sqrt();
        let r = (b.y - a.y) / length;
        let s = (a.x - b.x) / length;
        let u = (b.x * a.y - a.x * b.y) / length;
        (r * c.x + s * c.y + u).abs()
    }
}

/// An ellipse, or the part of it from one angle to another. Angles are in degrees. The ends of a
/// whole ellipse are not repeated.
pub fn ellipse(
    center: Pt,
    major: i32,
    minor: i32,
    rotation: f64,
    part: Option<(f64, f64)>,
    max_error: i32,
) -> Vec<Pt> {
    let turn = std::f64::consts::TAU;
    let (from, to) = match part.map(|(a, b)| (a.to_radians(), b.to_radians())) {
        None => (0.0, turn),
        Some((a, b)) if (b - a).abs() >= turn => (a, a + turn),
        Some((a, b)) if b < a => (a, b + turn),
        Some(part) => part,
    };
    let (sin, cos) = (crate::angle::sin(rotation), crate::angle::cos(rotation));
    let at = |a: f64| {
        let (x, y) = (major as f64 * a.cos(), minor as f64 * a.sin());
        let (wx, wy) = (x * cos - y * sin, x * sin + y * cos);
        Vec2::new(center.x as f64 + wx, center.y as f64 + wy).round()
    };
    let limit = (max_error.max(1) as f64).powi(2);
    let mut out = vec![at(from)];
    halve(&at, (from, at(from)), (to, at(to)), limit, ELLIPSE_DEPTH, &mut out);
    if part.is_none() && out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

fn halve(
    at: &impl Fn(f64) -> Pt,
    a: (f64, Pt),
    b: (f64, Pt),
    limit: f64,
    depth: u32,
    out: &mut Vec<Pt>,
) {
    let middle = 0.5 * (a.0 + b.0);
    let p = at(middle);
    let chord = Vec2::new((a.1.x as f64 + b.1.x as f64) * 0.5, (a.1.y as f64 + b.1.y as f64) * 0.5);
    let miss = p.vec() - chord;
    if depth == 0 || miss.dot(miss) <= limit {
        if out.last() != Some(&b.1) {
            out.push(b.1);
        }
        return;
    }
    halve(at, a, (middle, p), limit, depth - 1, out);
    halve(at, (middle, p), b, limit, depth - 1, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    #[test]
    fn curves_stay_close() {
        let points = [pt(0, 0), pt(0, 1_000_000), pt(1_000_000, 1_000_000), pt(1_000_000, 0)];
        let points = bezier(points.map(Pt::vec), 5000);
        assert_eq!(points.last(), Some(&Vec2::new(1e6, 0.0)));
        // The highest point of this curve is at three quarters.
        let top = points.iter().map(|p| p.y).fold(0.0, f64::max);
        assert!((740_000.0..=750_000.0).contains(&top));
    }

    #[test]
    fn whole_ellipse_does_not_repeat_its_start() {
        let points = ellipse(pt(0, 0), 2_000_000, 1_000_000, 0.0, None, 5000);
        assert_eq!(points[0], pt(2_000_000, 0));
        assert_ne!(points.last(), Some(&points[0]));
    }
}
