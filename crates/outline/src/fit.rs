//! Draws a line of many points with few straight pieces and arcs.

use crate::path::Piece;
use ecad_geom::{Arc, Nm, Pt, Vec2};
use ecad_poly::ring_area;
use std::f64::consts::PI;

/// How far a piece may be off from the points, and from the lines between them. With more, KiCad
/// finds the copper around such an edge a micrometre too near.
const OFF: f64 = 1_000.0;
/// Flatter arcs are straight.
const FLAT: f64 = 1e10;

/// The circle through three points, as centre and radius.
pub(crate) fn circle(a: Vec2, b: Vec2, c: Vec2) -> Option<(Vec2, f64)> {
    let (u, v) = (b - a, c - a);
    let d = 2.0 * u.cross(v);
    let (uu, vv) = (u.dot(u), v.dot(v));
    let to = Vec2::new(v.y * uu - u.y * vv, u.x * vv - v.x * uu).scaled(1.0 / d);
    let r = to.length();
    (d != 0.0 && r.is_finite() && r < FLAT).then_some((a + to, r))
}

fn is_line(p: &[Vec2]) -> bool {
    let (a, along) = (p[0], p[p.len() - 1] - p[0]);
    let length = along.length();
    // Never back and forth.
    let mut last = 0.0;
    length > 0.0
        && p.iter().all(|q| {
            let (at, off) = ((*q - a).dot(along) / length, (*q - a).cross(along) / length);
            let is_on = at >= last - 1.0 && off.abs() <= OFF;
            last = at;
            is_on
        })
}

/// Points on a curve that bends little from one to the next are taken as such. Otherwise the lines
/// between them count too.
fn is_arc(p: &[Vec2], is_curve: bool) -> bool {
    let n = p.len();
    let Some((c, r)) = circle(p[0], p[n / 2], p[n - 1]) else { return false };
    let is_on = |q: Vec2| ((q - c).length() - r).abs() <= OFF;
    let way = (p[n / 2] - p[0]).cross(p[n - 1] - p[0]).signum();
    let mut over = 0.0;
    p.windows(2).all(|w| {
        let (a, b) = (w[0] - c, w[1] - c);
        let turn = a.cross(b).atan2(a.dot(b)) * way;
        over += turn;
        turn > 0.0 && over < 6.0 && is_on(w[1]) && (is_curve && turn < 0.1 || is_on((w[0] + w[1]).scaled(0.5)))
    })
}

/// The pieces from the first point to the last one. The points lie on a curve, or are the corners
/// of a line.
pub(crate) fn pieces(points: &[Pt], is_curve: bool) -> Vec<Piece> {
    let v: Vec<Vec2> = points.iter().map(|p| p.vec()).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < v.len() {
        // As far as it goes: in growing steps first, then to the point.
        let reach = |fits: &dyn Fn(&[Vec2]) -> bool, least: usize| {
            if i + least >= v.len() || !fits(&v[i..=i + least]) {
                return 0;
            }
            let (mut good, mut step) = (least, 1);
            while step > 0 {
                if i + good + step < v.len() && fits(&v[i..=i + good + step]) {
                    good += step;
                    step *= 2;
                } else {
                    step /= 2;
                }
            }
            good
        };
        let straight = reach(&is_line, 1).max(1);
        let round = reach(&|p| is_arc(p, is_curve), 2);
        let (start, piece) = (points[i], round > straight);
        i += straight.max(round);
        out.push(match piece {
            true => Piece::Arc(Arc { start, mid: points[i - round + round / 2], end: points[i] }),
            false => Piece::Line(start, points[i]),
        });
    }
    out
}

/// The same for a closed ring, which begins at a corner if there is one.
pub(crate) fn closed(ring: &[Pt]) -> Vec<Piece> {
    let n = ring.len();
    if n < 3 {
        return Vec::new();
    }
    let sharpness = |i: usize| {
        let (a, b, c) = (ring[(i + n - 1) % n].vec(), ring[i].vec(), ring[(i + 1) % n].vec());
        let (u, v) = (b - a, c - b);
        u.cross(v).atan2(u.dot(v)).abs()
    };
    let first = (0..n).max_by(|a, b| sharpness(*a).total_cmp(&sharpness(*b))).unwrap_or(0);
    let around: Vec<Pt> = (0..=n).map(|i| ring[(first + i) % n]).collect();
    let found = pieces(&around, false);
    // One circle comes out as an arc and the rest of it.
    let first_circle = found.first().and_then(|p| match p {
        Piece::Arc(a) => circle(a.start.vec(), a.mid.vec(), a.end.vec()),
        _ => None,
    });
    // The straight side of a half circle has both of its ends on it too.
    let is_whole = |r: f64| (ring_area(ring).abs() / (r * r * PI) - 1.0).abs() < 0.01;
    if let Some((c, r)) = first_circle
        && is_whole(r)
        && ring.iter().all(|p| ((p.vec() - c).length() - r).abs() <= OFF)
    {
        return vec![Piece::Circle(c.round(), r.round() as Nm)];
    }
    found
}
