//! Circles that touch two lines, for rounded corners.

use crate::seg::{Line, distance, distance_sq, seg};
use ecad_geom::{Arc, Nm, Pt, pt};
use ecad_poly::angle::{normalized, of, rotated};
use ecad_poly::{Segment, resized};
use ecad_shape::ArcLine;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Circle {
    pub center: Pt,
    pub radius: Nm,
}

/// A line this close to a circle touches it.
const NEAR: Nm = 4;

/// The arc from `start` to `end` around `center` that turns by at most half a circle.
pub fn minor_arc(start: Pt, end: Pt, center: Pt, width: Nm) -> ArcLine {
    ArcLine::new(Arc { start, mid: arc_middle(start, end, center), end }, width)
}

/// The middle of the shorter arc between two points.
fn arc_middle(start: Pt, end: Pt, center: Pt) -> Pt {
    let from = (start - center).vec();
    let to = (end - center).vec();
    let mut turn = normalized(of(from) - of(to));
    if turn > 180.0 {
        turn -= 360.0;
    }
    rotated(start - center, turn / 2.0) + center
}

impl Circle {
    /// The points it has in common with an endless line, or the one where it touches it.
    fn cross(&self, line: &Segment) -> Vec<Pt> {
        let m = line.project(self.center);
        let off = distance(m, self.center);
        if off - self.radius > NEAR {
            return Vec::new();
        }
        if (off - self.radius).abs() <= NEAR {
            return vec![m];
        }
        let (r, d) = (self.radius as i64, off as i64);
        let along = resized(line.b - line.a, ((r * r - d * d) as f64).sqrt() as Nm);
        vec![m + along, m - along]
    }

    pub fn nearest(&self, p: Pt) -> Pt {
        let mut v = p - self.center;
        if v == pt(0, 0) {
            v = pt(1, 0);
        }
        self.center + resized(v, self.radius)
    }

    /// The circle that touches two lines and passes through a point, on the side of the corner.
    pub fn touching(a: &Segment, b: &Segment, p: Pt) -> Option<Circle> {
        if a.is_nearly_parallel_to(b) {
            let mid = seg(a.a, b.project(a.a)).middle();
            let radius = distance(mid, a.a);
            let centers = Circle { center: p, radius }.cross(&a.parallel_through(mid));
            let center = nearer(&centers, a.a)?;
            return Some(Circle { center, radius });
        }
        let tip = a.lines_meet(b)?;
        if p == tip {
            return Some(Circle { center: p, radius: 0 });
        }
        let far = |s: &Segment| if distance(s.a, tip) > distance(s.b, tip) { s.a } else { s.b };
        let bisector = seg(tip, arc_middle(far(a), far(b), tip));
        // Any circle in the corner will do. Grown from the corner, it passes through the point.
        let center = bisector.project(p);
        let any = Circle { center, radius: a.line_distance(center) };
        let image = nearer(&any.cross(&seg(tip, p)), tip)?;
        let (on_a, on_b) = (a.project(center), b.project(center));
        let (line, on) =
            if distance_sq(on_a, p) > distance_sq(on_b, p) { (a, on_a) } else { (b, on_b) };
        let touch = seg(on, image).parallel_through(p).lines_meet(line)?;
        let center = line.upright_through(touch).lines_meet(&bisector)?;
        Some(Circle { center, radius: line.line_distance(center) })
    }
}

fn nearer(points: &[Pt], to: Pt) -> Option<Pt> {
    let (first, last) = (*points.first()?, *points.last()?);
    Some(if distance(first, to) <= distance(last, to) { first } else { last })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touches_both_lines() {
        let (a, b) = (seg(pt(0, 0), pt(100_000, 0)), seg(pt(0, 0), pt(0, 100_000)));
        let p = pt(20_000, 10_000);
        let c = Circle::touching(&a, &b, p).unwrap();
        assert!((a.line_distance(c.center) - c.radius).abs() <= 1);
        assert!((b.line_distance(c.center) - c.radius).abs() <= 1);
        assert!((distance(c.center, p) - c.radius).abs() <= 5, "{c:?}");
        let arc = minor_arc(pt(50_000, 0), pt(0, 50_000), pt(50_000, 50_000), 0);
        assert!(distance(arc.arc.mid, pt(14_645, 14_645)) <= 2);
    }
}
