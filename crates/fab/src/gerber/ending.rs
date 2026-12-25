//! Arrowheads and other figures at the ends of lines.

use ecad_board::{EndShape, LineEnd};
use ecad_geom::{Nm, Pt, Vec2, pt, round};
use ecad_poly::{Ring, angle};
use std::f64::consts::TAU;

/// Sizes in line widths when none are given.
const AUTO: f64 = 5.0;
const CIRCLE_CORNERS: usize = 32;
/// Points and weights of the sum that gives a curve's length.
const GAUSS: [(f64, f64); 8] = [
    (0.0950125098376374, 0.1894506104550685),
    (0.281_603_550_779_259, 0.1826034150449236),
    (0.4580167776572274, 0.1691565193950025),
    (0.6178762444026438, 0.1495959888165767),
    (0.755_404_408_355_003, 0.1246289712555339),
    (0.8656312023878318, 0.0951585116824928),
    (0.9445750230732326, 0.0622535239386479),
    (0.9894009349916499, 0.0271524594117541),
];

pub type Ends = [Option<LineEnd>; 2];

/// Size along the line and across it.
fn size(e: &LineEnd, pen: Nm) -> (Nm, Nm) {
    match (e.length, e.width) {
        (l, w) if l > 0 && w > 0 => (l, w),
        (l, _) if l > 0 => (l, l),
        (_, w) if w > 0 => (w, w),
        _ => (round(pen as f64 * AUTO), round(pen as f64 * AUTO)),
    }
}

/// How far before its end the line stops, so that it does not show beside the figure.
fn depth(e: &Option<LineEnd>, pen: Nm) -> Nm {
    let Some(e) = e else { return 0 };
    let length = size(e, pen).0;
    let whole = match e.shape {
        EndShape::Arrow => length,
        EndShape::OpenArrow => 0,
        EndShape::Circle | EndShape::Square => length / 2,
    };
    if e.pen > 0 { (whole - e.pen / 2).max(0) } else { whole }
}

fn depths(ends: &Ends, pen: Nm) -> (Nm, Nm) {
    (depth(&ends[0], pen).max(0), depth(&ends[1], pen).max(0))
}

/// The line without the parts its ends stand on. `None` if nothing is left.
pub fn shorten_line(a: Pt, b: Pt, ends: &Ends, pen: Nm) -> Option<(Pt, Pt)> {
    let (from, to) = depths(ends, pen);
    let d = b.vec() - a.vec();
    let length = d.length();
    if from + to == 0 || length == 0.0 {
        return Some((a, b));
    }
    if (from + to) as f64 >= length {
        return None;
    }
    let along = |by: Nm| pt(round(d.x / length * by as f64), round(d.y / length * by as f64));
    Some((a + along(from), b - along(to)))
}

/// The same for the first angle and the sweep of an arc, in degrees.
pub fn shorten_arc(from: f64, sweep: f64, radius: f64, ends: &Ends, pen: Nm) -> Option<(f64, f64)> {
    let (first, last) = depths(ends, pen);
    let all = (first + last) as f64;
    if radius <= 0.0 || all == 0.0 {
        return Some((from, sweep));
    }
    if all >= (radius * sweep.to_radians()).abs() {
        return None;
    }
    let angle = |length: f64| (length / radius).to_degrees();
    Some((from + angle(first as f64), sweep - angle(all)))
}

pub fn shorten_curve(curve: [Vec2; 4], ends: &Ends, pen: Nm) -> Option<[Vec2; 4]> {
    let (from, to) = depths(ends, pen);
    let c = Curve(curve);
    if from + to == 0 || curve[0] == curve[3] {
        return Some(curve);
    }
    let whole = c.length(1.0);
    if whole <= 0.0 || (from + to) as f64 >= whole {
        return None;
    }
    let first = c.at_length(from as f64, whole);
    let last = c.at_length(whole - to as f64, whole);
    (last > first).then(|| c.part(first, last))
}

/// The directions, in degrees, in which a curve's ends point.
pub fn curve_directions(curve: [Vec2; 4], ends: &Ends, pen: Nm) -> [f64; 2] {
    let [a, c1, c2, b] = curve;
    let short = shorten_curve(curve, ends, pen);
    let toward = |tip: Vec2, inner: Option<Vec2>, handle: Vec2| {
        let d = inner.map_or(Vec2::default(), |p| tip - p);
        if d.length() > 0.0 { angle::of(d) } else { angle::of(tip - handle) }
    };
    let mut out = [toward(a, short.map(|s| s[0]), c1), toward(b, short.map(|s| s[3]), c2)];
    for (i, end) in ends.iter().enumerate() {
        let Some(end) = end.filter(|e| e.shape == EndShape::OpenArrow) else { continue };
        let c = Curve(curve);
        let whole = c.length(1.0);
        let reach = (size(&end, pen).0 as f64).min(whole);
        if reach > 0.0 {
            let t = c.at_length(if i == 0 { reach } else { whole - reach }, whole);
            let d = curve[i * 3] - c.at(t);
            if d.length() > 0.0 {
                out[i] = angle::of(d);
            }
        }
    }
    out
}

/// The figure at `tip`. `direction` points out of the line.
pub fn figure(e: &LineEnd, tip: Pt, direction: f64, pen: Nm) -> Ring {
    let (length, width) = size(e, pen);
    let (x, y) = (length / 2, width / 2);
    let points = match e.shape {
        EndShape::Arrow => vec![pt(0, 0), pt(-length, y), pt(-length, -y), pt(0, 0)],
        EndShape::OpenArrow => vec![pt(-length, -y), pt(0, 0), pt(-length, y)],
        EndShape::Square => vec![pt(x, y), pt(x, -y), pt(-x, -y), pt(-x, y), pt(x, y)],
        EndShape::Circle => (0..=CIRCLE_CORNERS)
            .map(|i| {
                let a = TAU * i as f64 / CIRCLE_CORNERS as f64;
                pt(round(x as f64 * a.cos()), round(y as f64 * a.sin()))
            })
            .collect(),
    };
    points.into_iter().map(|p| angle::rotated(p, -direction) + tip).collect()
}

/// A cubic Bézier curve.
struct Curve([Vec2; 4]);

impl Curve {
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
        let first = if to >= 1.0 { self.0 } else { self.cut(to).0 };
        if from <= 0.0 { first } else { Curve(first).cut(from / to).1 }
    }

    fn speed(&self, t: f64) -> f64 {
        let [a, b, c, d] = self.0;
        let u = 1.0 - t;
        let v =
            (b - a).scaled(3.0 * u * u) + (c - b).scaled(6.0 * u * t) + (d - c).scaled(3.0 * t * t);
        v.length()
    }

    /// Length from the start up to `t`.
    fn length(&self, t: f64) -> f64 {
        let half = t / 2.0;
        let sum = GAUSS.iter().map(|(node, weight)| {
            weight * (self.speed(half - half * node) + self.speed(half + half * node))
        });
        half * sum.sum::<f64>()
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

    const ARROW: LineEnd = LineEnd { shape: EndShape::Arrow, length: 1000, width: 0, pen: 0 };

    #[test]
    fn a_line_stops_behind_its_arrow() {
        let ends = [None, Some(ARROW)];
        let cut = shorten_line(pt(0, 0), pt(10_000, 0), &ends, 100);
        assert_eq!(cut, Some((pt(0, 0), pt(9000, 0))));
        assert_eq!(shorten_line(pt(0, 0), pt(900, 0), &ends, 100), None);
    }

    #[test]
    fn an_arrow_points_along_its_line() {
        let arrow = figure(&ARROW, pt(0, 0), 90.0, 100);
        assert_eq!(arrow, [pt(0, 0), pt(-500, -1000), pt(500, -1000), pt(0, 0)]);
    }
}
