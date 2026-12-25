//! Arrowheads and other figures at the ends of lines.

use crate::sink::Sink;
use crate::stroke::bezier;
use crate::{Surface, TOLERANCE};
use ecad_board::{EndShape, Geometry, LineEnd};
use ecad_geom::{Arc, Nm, Pt, Vec2, circle_segments, round};
use std::f64::consts::TAU;

type Ends = [Option<LineEnd>; 2];

/// Sizes in line widths when none are given.
const AUTO: f64 = 5.0;

/// Size along the line and across it.
fn size(e: &LineEnd, pen: Nm) -> (Nm, Nm) {
    match (e.length, e.width) {
        (0, 0) => (round(pen as f64 * AUTO), round(pen as f64 * AUTO)),
        (0, w) => (w, w),
        (l, 0) => (l, l),
        both => both,
    }
}

/// How far before its end the line stops, so that it does not show beside the figure.
fn depth(e: &Option<LineEnd>, pen: Nm) -> f64 {
    let Some(e) = e else { return 0.0 };
    let length = size(e, pen).0;
    let raw = match e.shape {
        EndShape::Arrow => length,
        EndShape::OpenArrow => 0,
        EndShape::Circle | EndShape::Square => length / 2,
    };
    (raw - e.pen / 2).max(0) as f64
}

/// The line without the parts its ends stand on. `None` if nothing is left.
pub(crate) fn body(g: &Geometry, ends: &Ends, pen: Nm) -> Option<Geometry> {
    let [from, to] = [depth(&ends[0], pen), depth(&ends[1], pen)];
    if from + to <= 0.0 {
        return Some(g.clone());
    }
    match g {
        Geometry::Line(a, b) => {
            let d = b.vec() - a.vec();
            let length = d.length();
            if length == 0.0 {
                return Some(g.clone());
            }
            let along = |t: f64| (a.vec() + d.scaled(t / length)).round();
            (from + to < length).then(|| Geometry::Line(along(from), along(length - to)))
        }
        Geometry::Arc(arc) => {
            let Some(c) = arc.circle() else {
                return body(&Geometry::Line(arc.start, arc.end), ends, pen);
            };
            let length = c.radius * c.sweep.abs();
            let along = |t: f64| {
                let a = c.start_angle + c.sweep * t / length;
                (c.center + Vec2::new(a.cos(), a.sin()).scaled(c.radius)).round()
            };
            (from + to < length).then(|| {
                let mid = along((from + length - to) / 2.0);
                Geometry::Arc(Arc {
                    start: along(from),
                    mid,
                    end: along(length - to),
                })
            })
        }
        Geometry::Bezier(p) => {
            let curve = Curve(p.map(Pt::vec));
            let length = curve.length(1.0);
            (from + to < length).then(|| {
                let part = curve.part(
                    curve.at_length(from, length),
                    curve.at_length(length - to, length),
                );
                Geometry::Bezier(part.map(Vec2::round))
            })
        }
        _ => Some(g.clone()),
    }
}

/// Both end points, each with the direction pointing out of the line.
fn tips(g: &Geometry, ends: &Ends, pen: Nm) -> Option<[(Pt, Vec2); 2]> {
    Some(match g {
        Geometry::Line(a, b) => [(*a, a.vec() - b.vec()), (*b, b.vec() - a.vec())],
        Geometry::Arc(arc) => {
            let Some(c) = arc.circle() else {
                return tips(&Geometry::Line(arc.start, arc.end), ends, pen);
            };
            let along = |a: f64| Vec2::new(-a.sin(), a.cos()).scaled(c.sweep.signum());
            [
                (arc.start, along(c.start_angle).scaled(-1.0)),
                (arc.end, along(c.start_angle + c.sweep)),
            ]
        }
        Geometry::Ellipse {
            center,
            major,
            minor,
            rotation,
            arc: Some((from, to)),
        } => {
            let at = |a: f64| {
                let (s, c) = a.to_radians().sin_cos();
                let turn = |v: Vec2| v.rotated(-*rotation);
                let (major, minor) = (*major as f64, *minor as f64);
                let p = turn(Vec2::new(major * c, minor * s)) + center.vec();
                (p.round(), turn(Vec2::new(-major * s, minor * c)))
            };
            let (start, end) = (at(from.0), at(to.0));
            [(start.0, start.1.scaled(-1.0)), end]
        }
        Geometry::Bezier(p) => {
            let curve = Curve(p.map(Pt::vec));
            let length = curve.length(1.0);
            // A figure follows the line from where it meets the curve to the tip.
            let reach = ends.map(|e| match e {
                Some(e) if e.shape == EndShape::OpenArrow => size(&e, pen).0 as f64,
                e => depth(&e, pen),
            });
            let out = |tip: Vec2, inner: Vec2, handle: Vec2| {
                let d = tip - inner;
                if d.length() > 0.0 { d } else { tip - handle }
            };
            let [a, c1, c2, b] = curve.0;
            let start = curve.at(curve.at_length(reach[0].min(length), length));
            let end = curve.at(curve.at_length((length - reach[1]).max(0.0), length));
            [(p[0], out(a, start, c1)), (p[3], out(b, end, c2))]
        }
        _ => return None,
    })
}

impl Sink {
    /// Draws the figures at both ends of a line that is drawn with `pen`.
    pub fn line_ends(&mut self, s: Surface, g: &Geometry, ends: &Ends, pen: Nm) {
        if ends.iter().all(Option::is_none) {
            return;
        }
        let Some(tips) = tips(g, ends, pen) else {
            return;
        };
        for (end, (tip, out)) in ends.iter().zip(tips) {
            if let Some(end) = end {
                self.line_end(s, end, tip, out, pen);
            }
        }
    }

    fn line_end(&mut self, s: Surface, e: &LineEnd, tip: Pt, out: Vec2, pen: Nm) {
        let (length, width) = size(e, pen);
        let (l, w) = (length as f64, (width / 2) as f64);
        let half = (length / 2) as f64;
        let points = match e.shape {
            EndShape::Arrow | EndShape::OpenArrow => {
                vec![Vec2::new(-l, -w), Vec2::new(0.0, 0.0), Vec2::new(-l, w)]
            }
            EndShape::Square => {
                vec![
                    Vec2::new(half, w),
                    Vec2::new(half, -w),
                    Vec2::new(-half, -w),
                    Vec2::new(-half, w),
                ]
            }
            EndShape::Circle => {
                let n = circle_segments(half.max(w), TOLERANCE);
                let at = |i| (TAU * i as f64 / n as f64).sin_cos();
                (0..n)
                    .map(|i| Vec2::new(half * at(i).1, w * at(i).0))
                    .collect()
            }
        };
        let length = out.length();
        let u = if length > 0.0 {
            out.scaled(1.0 / length)
        } else {
            Vec2::new(1.0, 0.0)
        };
        let side = Vec2::new(-u.y, u.x);
        let points: Vec<Pt> = points
            .iter()
            .map(|p| (tip.vec() + u.scaled(p.x) + side.scaled(p.y)).round())
            .collect();
        if e.shape == EndShape::OpenArrow {
            return self.polyline(s, points, if e.pen > 0 { e.pen } else { pen });
        }
        if e.pen > 0 {
            self.polyline(s, points.iter().copied().chain([points[0]]), e.pen);
        }
        self.polygon(s, points);
    }
}

/// A cubic Bézier curve.
struct Curve([Vec2; 4]);

impl Curve {
    /// The two halves' control points when the curve is cut at `t`.
    fn cut(&self, t: f64) -> ([Vec2; 4], [Vec2; 4]) {
        let mix = |a: Vec2, b: Vec2| a + (b - a).scaled(t);
        let [a, b, c, d] = self.0;
        let (ab, bc, cd) = (mix(a, b), mix(b, c), mix(c, d));
        let (abc, bcd) = (mix(ab, bc), mix(bc, cd));
        let middle = mix(abc, bcd);
        ([a, ab, abc, middle], [middle, bcd, cd, d])
    }

    fn at(&self, t: f64) -> Vec2 {
        self.cut(t).0[3]
    }

    fn part(&self, from: f64, to: f64) -> [Vec2; 4] {
        let first = Curve(self.cut(to).0);
        first.cut(if to > 0.0 { from / to } else { 0.0 }).1
    }

    /// Length from the start up to `t`.
    fn length(&self, t: f64) -> f64 {
        bezier(self.cut(t).0)
            .windows(2)
            .map(|w| w[0].distance(w[1]))
            .sum()
    }

    fn at_length(&self, wanted: f64, whole: f64) -> f64 {
        if wanted <= 0.0 {
            return 0.0;
        }
        if wanted >= whole {
            return 1.0;
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let middle = (low + high) / 2.0;
            if self.length(middle) < wanted {
                low = middle;
            } else {
                high = middle;
            }
        }
        (low + high) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    const ARROW: LineEnd = LineEnd {
        shape: EndShape::Arrow,
        length: 1000,
        width: 0,
        pen: 0,
    };

    #[test]
    fn a_line_stops_behind_its_arrow() {
        let line = Geometry::Line(pt(0, 0), pt(10_000, 0));
        let cut = body(&line, &[None, Some(ARROW)], 100);
        assert_eq!(cut, Some(Geometry::Line(pt(0, 0), pt(9000, 0))));
        assert_eq!(
            body(
                &Geometry::Line(pt(0, 0), pt(900, 0)),
                &[None, Some(ARROW)],
                100
            ),
            None
        );
    }

    #[test]
    fn an_open_arrow_leaves_the_line_whole() {
        let line = Geometry::Line(pt(0, 0), pt(10_000, 0));
        let open = LineEnd {
            shape: EndShape::OpenArrow,
            ..ARROW
        };
        assert_eq!(body(&line, &[Some(open), None], 100), Some(line));
    }

    #[test]
    fn a_curve_is_cut_by_length() {
        let p = [
            pt(0, 0),
            pt(0, 1_000_000),
            pt(1_000_000, 1_000_000),
            pt(1_000_000, 0),
        ];
        let curve = Curve(p.map(Pt::vec));
        let whole = curve.length(1.0);
        let t = curve.at_length(whole / 4.0, whole);
        assert!((curve.length(t) - whole / 4.0).abs() < 1000.0);
        assert_eq!(curve.part(0.0, 1.0).map(Vec2::round), p);
    }
}
