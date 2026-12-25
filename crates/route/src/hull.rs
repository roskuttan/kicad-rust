//! Eight-sided outlines around obstacles. A track that keeps to the outline keeps its distance.

use crate::chain::{Chain, Crossing};
use crate::dir::is_on_grid;
use crate::seg::{Line, distance, perpendicular, seg};
use ecad_geom::{Nm, Pt, Rect, pt, round};
use ecad_poly::{Segment, resized};
use ecad_shape::{ArcLine, Shape};
use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};

/// How far the straight pieces of an arc may be off, in outlines and in the result.
const ROUGH_ARC_ERROR: Nm = 20_000;
const ARC_ERROR: Nm = 5000;

/// A rectangle grown by `clearance`, with its corners cut off.
fn octagon(corner: Pt, size: Pt, clearance: Nm, chamfer: Nm) -> Chain {
    let min = corner - pt(clearance, clearance);
    let max = corner + size + pt(clearance, clearance);
    let c = chamfer;
    if c == 0 {
        return Chain::ring([min, pt(max.x, min.y), max, pt(min.x, max.y)]);
    }
    Chain::ring([
        pt(min.x, min.y + c),
        pt(min.x + c, min.y),
        pt(max.x - c, min.y),
        pt(max.x, min.y + c),
        pt(max.x, max.y - c),
        pt(max.x - c, max.y),
        pt(min.x + c, max.y),
        pt(min.x, max.y - c),
    ])
}

/// How much to cut off the corners for the sides to touch a circle.
fn round_chamfer(radius: Nm) -> Nm {
    (2.0 * (1.0 - FRAC_1_SQRT_2) * radius as f64) as Nm
}

fn round_octagon(center: Pt, radius: Nm, clearance: Nm) -> Chain {
    let r = pt(radius, radius);
    octagon(center - r, pt(2 * radius, 2 * radius), clearance, round_chamfer(radius + clearance))
}

/// The outline around a via or a round hole.
pub fn round_hull(center: Pt, size: Nm, clearance: Nm) -> Chain {
    let half = size / 2;
    let chamfer = ((2 * clearance + size) as f64 * (1.0 - FRAC_1_SQRT_2)) as Nm;
    octagon(center - pt(half, half), pt(size, size), clearance, chamfer)
}

/// Turns the outline so that `inside` is on the right side of it.
fn oriented(hull: Chain, inside: Pt) -> Chain {
    if hull.side(0).side(inside) < 0 { hull.reversed() } else { hull }
}

/// Whether a segment is long enough for an outline that follows its exact direction.
pub fn is_long(line: &Segment, clearance: Nm) -> bool {
    line.a != line.b && line.length() > clearance / 10
}

/// An outline around a track, for others that are `thickness` wide.
pub fn track_hull(line: &Segment, width: Nm, clearance: Nm, thickness: Nm) -> Chain {
    let mut cl = clearance + thickness / 2;
    let d = width as f64 / 2.0 + cl as f64;
    let x = 2.0 / (1.0 + SQRT_2) * d;
    let (dr, xr2) = (round(d), round(x / 2.0));
    let (a, mut b) = (line.a, line.b);
    let (mut w, mut h) = (b.x - a.x, b.y - a.y);
    let long = is_long(line, clearance);
    if a != b && !long {
        let most = w.abs().max(h.abs());
        if !is_on_grid(line) {
            b = a + pt(w.signum() * most, h.signum() * most);
        } else {
            let off_diagonal = (w.abs() - h.abs()).abs();
            if w.abs() <= 1 {
                w = 0;
                cl += 1;
            } else if h.abs() <= 1 {
                h = 0;
                cl += 1;
            } else if off_diagonal <= 2 {
                (w, h) = (w.signum() * most, h.signum() * most);
                cl += 2;
            }
            b = a + pt(w, h);
        }
    }
    if a == b {
        let half = width / 2;
        let chamfer = round(2.0 * (1.0 - FRAC_1_SQRT_2) * d);
        return octagon(a - pt(half, half), pt(width, width), cl, chamfer);
    }
    let dir = b - a;
    let p0 = resized(perpendicular(dir), dr);
    let ds = resized(perpendicular(dir), xr2);
    let (pd, dp) = (resized(dir, xr2), resized(dir, dr));
    let hull = Chain::ring([
        b + p0 + pd,
        b + dp + ds,
        b + dp - ds,
        b - p0 + pd,
        a - p0 - pd,
        a - dp - ds,
        a - dp + ds,
        a + p0 - pd,
    ]);
    oriented(hull, a)
}

fn arc_hull(arc: &ArcLine, clearance: Nm, thickness: Nm) -> Chain {
    let cl = clearance + (thickness + 1) / 2;
    if arc.sweep().0 > 180.0 && distance(arc.arc.start, arc.arc.end) < cl {
        let r = arc.radius as Nm;
        let chamfer = (2.0 * (1.0 - FRAC_1_SQRT_2) * (r + cl) as f64) as Nm;
        return octagon(arc.center - pt(r, r), pt(2 * r, 2 * r), cl, chamfer);
    }
    let d = arc.width / 2 + cl + ARC_ERROR;
    let x = (2.0 / (1.0 + SQRT_2) * d as f64) as Nm / 2;
    let points = arc.points(ROUGH_ARC_ERROR);
    let sides: Vec<Segment> = points.windows(2).map(|w| seg(w[0], w[1])).collect();
    let across = |s: &Segment, by: Nm| resized(perpendicular(s.b - s.a), by);
    let along = |s: &Segment, by: Nm| resized(s.b - s.a, by);
    let (first, last) = (sides[0], sides[sides.len() - 1]);

    let mut hull = Vec::with_capacity(2 * sides.len() + 6);
    let (p0, ds) = (-across(&first, d), -across(&first, x));
    let (pd, dp) = (along(&first, x), along(&first, d));
    let a = first.a;
    hull.extend([a + p0 - pd, a - dp + ds, a - dp - ds, a - p0 - pd]);
    let mut back = Vec::with_capacity(sides.len());
    for w in sides.windows(2) {
        let shifted = |by: Nm| {
            let s = w.iter().map(|s| (s, across(s, by)));
            let s: Vec<Segment> = s.map(|(s, o)| seg(s.a + o, s.b + o)).collect();
            s[0].lines_meet(&s[1]).unwrap_or(w[0].b + across(&w[0], by))
        };
        hull.push(shifted(d));
        back.push(shifted(-d));
    }
    let (p0, ds) = (-across(&last, d), -across(&last, x));
    let (pd, dp) = (along(&last, x), along(&last, d));
    let b = last.b;
    hull.extend([b - p0 + pd, b + dp - ds, b + dp + ds, b + p0 + pd]);
    hull.extend(back.into_iter().rev());
    oriented(Chain::ring(hull), first.a)
}

/// Moves a diagonal towards the corners of a polygon until it is `clearance` away.
fn against(diagonal: Segment, corners: &[Pt], clearance: Nm) -> Segment {
    let near = corners.iter().map(|&p| diagonal.line_distance(p)).min().unwrap_or(0);
    let by = resized(perpendicular(diagonal.a - diagonal.b), near - clearance);
    seg(diagonal.a + by, diagonal.b + by)
}

/// An outline around a polygon without dents.
fn polygon_hull(corners: &[Pt], clearance: Nm) -> Option<Chain> {
    let r = Rect::of(corners.iter().copied()).grown(clearance);
    let (min, max, h) = (r.min, r.max, r.max.y - r.min.y);
    let top = seg(pt(min.x, max.y), max);
    let right = seg(max, pt(max.x, min.y));
    let bottom = seg(pt(max.x, min.y), min);
    let left = seg(min, pt(min.x, max.y));
    let place = |s: Segment| against(s, corners, clearance);
    let top_right = place(seg(max, max + pt(h, -h)));
    let corner = pt(max.x, min.y);
    let bottom_right = place(seg(corner + pt(h, h), corner));
    let bottom_left = place(seg(min, min + pt(-h, h)));
    let corner = pt(min.x, max.y);
    let top_left = place(seg(corner + pt(-h, -h), corner));
    Some(Chain::ring([
        left.lines_meet(&bottom_left)?,
        bottom.lines_meet(&bottom_left)?,
        bottom.lines_meet(&bottom_right)?,
        right.lines_meet(&bottom_right)?,
        right.lines_meet(&top_right)?,
        top.lines_meet(&top_right)?,
        top.lines_meet(&top_left)?,
        left.lines_meet(&top_left)?,
    ]))
}

/// The outline around a shape that a track of a given thickness follows to keep its distance.
pub fn hull(shape: &Shape, clearance: Nm, thickness: Nm) -> Chain {
    let cl = clearance + (thickness + 1) / 2;
    match shape {
        Shape::Rect(r) => octagon(r.min, r.max - r.min, cl, 0),
        Shape::Circle { center, radius } => round_octagon(*center, *radius, cl),
        Shape::Track { line, width } => track_hull(line, *width, clearance, thickness),
        Shape::Arc(arc) => arc_hull(arc, clearance, thickness),
        Shape::Polygon(p) => polygon_hull(p, cl).unwrap_or_default(),
        Shape::Area(_) | Shape::Group(_) => Chain::default(),
    }
}

/// Where a line meets an outline. Places where it only touches a corner from outside are left
/// out.
pub fn meet_hull(hull: &Chain, line: &Chain) -> Vec<Crossing> {
    if line.len() < 2 {
        return Vec::new();
    }
    let mut found = hull.crossings(line);
    let sides = hull.sides();
    found.retain(|c| {
        if !c.our_corner && !c.their_corner {
            return true;
        }
        let ours = if c.ours >= sides { c.ours - sides } else { c.ours };
        let before = c.our_corner.then(|| hull.side(if ours == 0 { sides - 1 } else { ours - 1 }));
        let points = line.points();
        let ends = if c.their_corner {
            [c.theirs.checked_sub(1), Some(c.theirs + 1)]
        } else {
            [Some(c.theirs), Some(c.theirs + 1)]
        };
        let ends = ends.into_iter().flatten().filter_map(|i| points.get(i));
        let walls = [Some(hull.side(ours)), before];
        ends.into_iter().any(|&p| walls.iter().flatten().any(|w| w.side(p) > 0))
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every outline is a ring that runs clockwise on screen and keeps its distance.
    #[test]
    fn hulls_keep_their_distance() {
        let arc = ecad_geom::Arc {
            start: pt(-4_000_000, 0),
            mid: pt(0, -4_000_000),
            end: pt(4_000_000, 0),
        };
        let shapes = [
            Shape::Circle { center: pt(5, 7), radius: 300_000 },
            Shape::Rect(Rect { min: pt(0, 0), max: pt(900_000, 400_000) }),
            Shape::track(pt(0, 0), pt(3_000_000, 1_000_000), 200_000),
            Shape::track(pt(0, 0), pt(-3_000_000, 0), 200_000),
            Shape::track(pt(0, 0), pt(1000, 0), 200_000),
            Shape::track(pt(0, 0), pt(0, 0), 200_000),
            Shape::arc(arc, 200_000),
            Shape::Polygon(vec![pt(0, 0), pt(500_000, 100_000), pt(100_000, 700_000)]),
        ];
        for shape in &shapes {
            let hull = hull(shape, 200_000, 250_000);
            assert!(hull.is_closed() && hull.len() >= 4, "{shape:?}");
            assert_eq!(hull.self_crossing(), None, "{shape:?}");
            assert!(!hull.touches(shape, 310_000), "{shape:?}");
            assert!(hull.touches(shape, 390_000), "{shape:?}");
            assert!(ecad_poly::ring_area(hull.points()) > 0.0, "{shape:?}");
        }
    }

    #[test]
    fn touching_a_corner_is_no_crossing() {
        let ring = hull(&Shape::Rect(Rect { min: pt(0, 0), max: pt(1000, 1000) }), 0, 0);
        let past = Chain::from([pt(-1000, -500), pt(0, 0), pt(-500, -1000)]);
        assert!(meet_hull(&ring, &past).is_empty());
        let through = Chain::from([pt(-500, 500), pt(1500, 500)]);
        assert_eq!(meet_hull(&ring, &through).len(), 2);
    }
}
