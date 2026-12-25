//! Cuts or rounds the corners of an outline.

use ecad_board::ZoneCorners;
use ecad_geom::{Nm, Pt, pt, round};
use ecad_poly::{PolySet, Polygon, Ring, segments_for};

/// Adds the points that stand for a corner.
type NewCorner = fn(Corner, f64, Nm, &mut Ring);

/// Cuts or rounds every corner, by at most half of the sides next to it.
pub(crate) fn smooth(set: &mut PolySet, corners: ZoneCorners, max_error: Nm) {
    let (size, corner): (Nm, NewCorner) = match corners {
        ZoneCorners::Sharp => return,
        ZoneCorners::Cut(size) => (size, cut),
        ZoneCorners::Round(radius) => (radius, rounded),
    };
    for p in &mut set.polygons {
        p.rings_mut().for_each(drop_repeats);
        if size == 0 {
            continue;
        }
        let smoothed = |ring: &Ring| {
            let mut out = Ring::new();
            for i in 0..ring.len() {
                let next = ring[(i + 1) % ring.len()];
                let at = Corner::new(ring[(i + ring.len() - 1) % ring.len()], ring[i], next);
                // Sides of the same length in opposite directions make no corner.
                if at.a.0 + at.b.0 != 0.0 || at.a.1 + at.b.1 != 0.0 {
                    corner(at, size as f64, max_error, &mut out);
                }
            }
            if out.len() > 1 && out.first() == out.last() {
                out.pop();
            }
            out
        };
        *p = Polygon { outline: smoothed(&p.outline), holes: p.holes.iter().map(smoothed).collect() };
    }
}

fn drop_repeats(ring: &mut Ring) {
    // Of equal points the last one stays, and the first point goes if it repeats the last.
    let n = ring.len();
    let repeats: Vec<bool> = (0..n).map(|i| n > 1 && ring[i] == ring[(i + 1) % n]).collect();
    let mut repeats = repeats.into_iter();
    ring.retain(|_| repeats.next() != Some(true));
}

/// A point of a ring and the ways to its neighbours.
struct Corner {
    at: Pt,
    a: (f64, f64),
    b: (f64, f64),
    len_a: f64,
    len_b: f64,
}

impl Corner {
    fn new(before: Pt, at: Pt, after: Pt) -> Corner {
        let to = |p: Pt| ((p.x - at.x) as f64, (p.y - at.y) as f64);
        let (a, b) = (to(before), to(after));
        Corner { at, a, b, len_a: a.0.hypot(a.1), len_b: b.0.hypot(b.1) }
    }
}

fn add(out: &mut Ring, p: Pt) {
    if out.last() != Some(&p) {
        out.push(p);
    }
}

fn cut(c: Corner, size: f64, _: Nm, out: &mut Ring) {
    let size = size.min(0.5 * c.len_a).min(0.5 * c.len_b);
    let along = |v: (f64, f64), len: f64| c.at + pt(round(size * v.0 / len), round(size * v.1 / len));
    add(out, along(c.a, c.len_a));
    add(out, along(c.b, c.len_b));
}

/// The order of the calculations is KiCad's, because it decides how the points are rounded.
fn rounded(c: Corner, radius: f64, max_error: Nm, out: &mut Ring) {
    let Corner { at, a, b, len_a, len_b } = c;
    let (x, y) = (at.x as f64, at.y as f64);
    let cosine = (a.0 * b.0 + a.1 * b.1) / (len_a * len_b);
    let slope = (2.0 / (1.0 + cosine) - 1.0).sqrt();
    if slope.is_infinite() {
        return;
    }
    let mut radius = radius;
    if 0.5 * len_a * slope < radius {
        radius = 0.5 * len_a * slope;
    }
    if 0.5 * len_b * slope < radius {
        radius = 0.5 * len_b * slope;
    }
    let k = radius / (0.5 * (1.0 - cosine)).sqrt();
    let sum = (a.0 / len_a + b.0 / len_b, a.1 / len_a + b.1 / len_b);
    let len = (sum.0 * sum.0 + sum.1 * sum.1).sqrt();
    let center = (x + k * sum.0 / len, y + k * sum.1 / len);
    let k = radius / (2.0 / (1.0 + cosine) - 1.0).sqrt();
    let start = (x + k * a.0 / len_a - center.0, y + k * a.1 / len_a - center.1);
    let end = (x + k * b.0 / len_b - center.0, y + k * b.1 / len_b - center.1);
    let turn = ((start.0 * end.0 + start.1 * end.1) / (radius * radius)).clamp(-1.0, 1.0).acos();
    let sides = segments_for(radius as Nm, max_error, ecad_poly::angle::degrees(turn));
    let mut step = turn / sides as f64;
    let from = (-start.1).atan2(start.0);
    if a.0 * b.1 - a.1 * b.0 <= 0.0 {
        step *= -1.0;
    }
    let first = (center.0 + start.0, center.1 + start.1);
    if first.0.is_nan() || first.1.is_nan() {
        return;
    }
    add(out, pt(round(first.0), round(first.1)));
    for i in 0..sides {
        let angle = from + (i + 1) as f64 * step;
        let p = (center.0 + angle.cos() * radius, center.1 - angle.sin() * radius);
        if !p.0.is_nan() && !p.1.is_nan() {
            add(out, pt(round(p.0), round(p.1)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> PolySet {
        vec![pt(0, 0), pt(1000, 0), pt(1000, 1000), pt(1000, 1000), pt(0, 1000)].into()
    }

    #[test]
    fn corners_are_cut_by_half_a_side_at_most() {
        let mut set = square();
        smooth(&mut set, ZoneCorners::Cut(100), 5);
        let first = &set.polygons[0].outline;
        assert_eq!(first.len(), 8);
        assert_eq!(first[..2], [pt(0, 100), pt(100, 0)]);
        let mut set = square();
        smooth(&mut set, ZoneCorners::Cut(9000), 5);
        assert_eq!(set.polygons[0].outline, [pt(0, 500), pt(500, 0), pt(1000, 500), pt(500, 1000)]);
    }

    #[test]
    fn round_corners_stay_inside() {
        let mut set = square();
        smooth(&mut set, ZoneCorners::Round(200), 5);
        let area = set.area();
        // Four straight sides for each quarter of a circle.
        let quarter = 4.0 * 0.5 * 200.0 * 200.0 * 22.5f64.to_radians().sin();
        let exact = 1e6 - 4.0 * (200.0 * 200.0 - quarter);
        assert!((area - exact).abs() < 200.0, "{area} {exact}");
    }
}
