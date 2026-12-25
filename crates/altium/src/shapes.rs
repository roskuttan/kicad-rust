//! Outlines and arcs as Altium has them, in our terms.

use crate::records::{Vertex, VertexArc};
use ecad_geom::{Arc, Chain, Geometry, Nm, Pt, Vec2};
use ecad_poly::{PolySet, Polygon, Ring, Segment};

/// How far flat edges may be from the curves they stand for.
pub const TOLERANCE: f64 = 2_000.0;

/// Shorter pieces are only noise from rounding.
const NOISE: f64 = 1_000.0;

/// Counter-clockwise on screen from one angle to the other, in degrees.
pub fn arc(center: Pt, radius: Nm, start: f64, end: f64) -> Arc {
    let sweep = sweep(start, end);
    Arc {
        start: on_circle(center, radius, start),
        mid: on_circle(center, radius, start + sweep / 2.0),
        end: on_circle(center, radius, start + sweep),
    }
}

/// From 0 up to a full turn.
pub fn sweep(start: f64, end: f64) -> f64 {
    if (end - start).abs() >= 360.0 { 360.0 } else { (end - start).rem_euclid(360.0) }
}

fn on_circle(center: Pt, radius: Nm, degrees: f64) -> Pt {
    let (s, c) = degrees.to_radians().sin_cos();
    (center.vec() + Vec2::new(c, -s).scaled(radius as f64)).round()
}

/// The two halves of a full circle, or the arc itself.
pub fn arc_pieces(center: Pt, radius: Nm, start: f64, end: f64) -> Vec<Arc> {
    if sweep(start, end) > 359.9 {
        vec![
            arc(center, radius, start, start + 180.0),
            arc(center, radius, start + 180.0, start + 360.0),
        ]
    } else {
        vec![arc(center, radius, start, end)]
    }
}

/// A drawing of an arc. `None` if it is too short to be seen.
pub fn arc_geometry(center: Pt, radius: Nm, start: f64, end: f64) -> Option<Geometry> {
    let sweep = sweep(start, end);
    if radius <= 0 || sweep < 0.1 {
        return None;
    }
    if sweep > 359.9 {
        return Some(Geometry::Circle { center, radius });
    }
    let a = arc(center, radius, start, end);
    // So small that no circle goes through its points any more.
    Some(if a.circle().is_none() { Geometry::Line(a.start, a.end) } else { Geometry::Arc(a) })
}

/// A piece of an outline.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Edge {
    Line(Pt, Pt),
    Arc(Arc),
}

impl Edge {
    pub fn start(&self) -> Pt {
        match self {
            Edge::Line(a, _) => *a,
            Edge::Arc(a) => a.start,
        }
    }

    pub fn end(&self) -> Pt {
        match self {
            Edge::Line(_, b) => *b,
            Edge::Arc(a) => a.end,
        }
    }

    pub fn geometry(&self) -> Geometry {
        match self {
            Edge::Line(a, b) => Geometry::Line(*a, *b),
            Edge::Arc(a) => Geometry::Arc(*a),
        }
    }

    fn is_short_line(&self, limit: f64) -> bool {
        matches!(self, Edge::Line(a, b) if a.distance(*b) <= limit)
    }

    /// Where it runs to at its start or at its end.
    fn direction(&self, at_end: bool) -> Vec2 {
        match self {
            Edge::Line(a, b) => (*b - *a).vec(),
            Edge::Arc(a) => match a.circle() {
                Some(c) => {
                    let r = if at_end { a.end } else { a.start }.vec() - c.center;
                    if c.sweep > 0.0 { Vec2::new(-r.y, r.x) } else { Vec2::new(r.y, -r.x) }
                }
                None => (a.end - a.start).vec(),
            },
        }
    }
}

/// The edges of a closed outline. Each one starts exactly where the one before ends.
pub fn edges(vertices: &[Vertex]) -> Vec<Edge> {
    let mut out: Vec<Edge> = Vec::new();
    let mut first = None;
    let mut last: Option<Pt> = None;
    let mut line_to = |out: &mut Vec<Edge>, p: Pt| {
        first.get_or_insert(p);
        if let Some(l) = last
            && l != p
        {
            out.push(Edge::Line(l, p));
        }
        last = Some(p);
    };
    for v in vertices {
        let arcs = v.arc.map(|a| directed(v.position, &a)).unwrap_or_default();
        if arcs.is_empty() {
            line_to(&mut out, v.position);
        }
        for a in arcs {
            line_to(&mut out, a.start);
            out.push(Edge::Arc(a));
            // From here on `last` is the end of the arc, without a line to it.
            let end = a.end;
            line_to(&mut out, end);
            if matches!(out.last(), Some(Edge::Line(s, e)) if *s == a.start && *e == end) {
                out.pop();
            }
        }
    }
    if let (Some(a), Some(b)) = (last, first)
        && a != b
    {
        out.push(Edge::Line(a, b));
    }
    tidy(&mut out);
    out
}

/// Drops pieces that are only noise and closes the gaps they leave.
pub fn tidy(edges: &mut Vec<Edge>) {
    if edges.iter().any(|e| !e.is_short_line(NOISE)) {
        edges.retain(|e| !e.is_short_line(NOISE));
    }
    join(edges);
}

/// The arc from the corner it belongs to. Both of its ends are known, and the nearer one is where
/// it starts.
fn directed(corner: Pt, a: &VertexArc) -> Vec<Arc> {
    let turn = sweep(a.start, a.end);
    let mut arcs = arc_pieces(a.center, a.radius, a.start, a.end);
    let (start, end) = (arcs[0].start, arcs[arcs.len() - 1].end);
    if turn < 0.2 || arcs.len() == 1 && start.distance(end) < NOISE {
        // Too short for an arc. A line joins its ends.
        return Vec::new();
    }
    if end.distance(corner) < start.distance(corner) {
        arcs.reverse();
        arcs.iter_mut().for_each(|a| std::mem::swap(&mut a.start, &mut a.end));
    }
    arcs
}

/// Lets every edge start where the one before it ends.
fn join(edges: &mut [Edge]) {
    let n = edges.len();
    if n < 2 {
        return;
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let (end, start) = (edges[i].end(), edges[j].start());
        if end == start {
            continue;
        }
        match (&mut edges[i], start) {
            (Edge::Line(_, b), s) => *b = s,
            _ => match &mut edges[j] {
                Edge::Line(a, _) => *a = end,
                Edge::Arc(a) => a.start = end,
            },
        }
    }
}

/// Takes out short steps that run back over their neighbours, which come from rounding and make
/// an outline cross itself. Says how many there were.
pub fn remove_jogs(edges: &mut Vec<Edge>) -> usize {
    const LONGEST: f64 = 50_000.0;
    let mut count = 0;
    let mut i = 0;
    while edges.len() > 3 && i < edges.len() {
        let n = edges.len();
        let (before, after) = ((i + n - 1) % n, (i + 1) % n);
        let (jog, prev, next) = (edges[i], edges[before], edges[after]);
        let arcs = matches!((prev, next), (Edge::Arc(_), Edge::Arc(_)));
        let along = jog.direction(false);
        if !jog.is_short_line(LONGEST)
            || arcs
            || prev.is_short_line(LONGEST)
            || next.is_short_line(LONGEST)
            || along.dot(prev.direction(true)) >= 0.0 && along.dot(next.direction(false)) >= 0.0
        {
            i += 1;
            continue;
        }
        match (&mut edges[after], prev) {
            (Edge::Line(a, _), prev) => *a = prev.end(),
            (Edge::Arc(a), Edge::Line(s, _)) => edges[before] = Edge::Line(s, a.start),
            _ => {}
        }
        edges.remove(i);
        count += 1;
        i = 0;
    }
    count
}

pub fn chain(edges: &[Edge]) -> Chain {
    let mut out = Chain::default();
    for e in edges {
        match e {
            Edge::Arc(a) => out.push_arc(*a),
            Edge::Line(a, _) if out.points().last() != Some(a) => out.push(*a),
            Edge::Line(..) => {}
        }
    }
    // Lines only say where they start, so the end is missing where an arc does not close it.
    if let (Some(Edge::Line(a, _)), Some(last)) = (edges.last(), out.points().last())
        && a != last
    {
        out.push(*a);
    }
    out
}

/// Whether a closed outline crosses or touches itself, or runs back over itself.
pub fn touches_itself(c: &Chain) -> bool {
    let mut points = c.flat(TOLERANCE);
    points.dedup();
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    let n = points.len();
    if n < 3 {
        return n > 0;
    }
    let mut all: Vec<(usize, Segment)> =
        (0..n).map(|i| (i, Segment { a: points[i], b: points[(i + 1) % n] })).collect();
    all.sort_by_key(|(_, s)| s.a.x.min(s.b.x));
    all.iter().enumerate().any(|(k, (i, s))| {
        let end = s.a.x.max(s.b.x);
        all[k + 1..].iter().take_while(|(_, o)| o.a.x.min(o.b.x) <= end).any(|(j, o)| {
            let (first, second) = if (i + 1) % n == *j { (s, o) } else { (o, s) };
            if (i + 1) % n == *j || (j + 1) % n == *i {
                // Neighbours always share a corner, but must not fold back.
                let (a, b) = ((first.b - first.a).vec(), (second.b - second.a).vec());
                a.cross(b) == 0.0 && a.dot(b) < 0.0
            } else {
                s.crosses(o)
            }
        })
    })
}

/// An outline with its curves. Less than three corners mean there is none.
pub fn outline(vertices: &[Vertex]) -> Option<Chain> {
    let c = chain(&edges(vertices));
    (c.points().len() >= 3).then_some(c)
}

/// The area inside an outline, with curves broken into lines.
pub fn area(outline: &Chain, holes: &[Vec<Pt>]) -> PolySet {
    let holes = holes.iter().filter(|h| h.len() >= 3).cloned().collect();
    let mut p = PolySet { polygons: vec![Polygon { outline: outline.flat(TOLERANCE), holes }] };
    p.simplify();
    p
}

/// Takes out corners where a ring runs back over itself, as clipping leaves them.
pub fn without_spikes(ring: &Ring) -> Ring {
    let mut out = ring.clone();
    out.dedup();
    let mut i = 0;
    let mut calm = 0;
    while out.len() > 3 && calm < out.len() {
        let n = out.len();
        i %= n;
        let (before, tip, after) = (out[(i + n - 1) % n], out[i], out[(i + 1) % n]);
        let back = (before - tip).vec().dot((after - tip).vec()) > 0.0;
        let near =
            |p: Pt, q: Pt| Segment { a: tip, b: q }.distance_sq_to(p) as f64 <= NOISE * NOISE;
        if before == after || tip == after || back && (near(before, after) || near(after, before)) {
            out.remove(i);
            i = (i + n - 1) % n;
            calm = 0;
        } else {
            i += 1;
            calm += 1;
        }
    }
    out
}

/// Whether a ring is so narrow that it is only noise.
pub fn is_sliver(ring: &Ring) -> bool {
    let around: f64 = ecad_poly::edges(ring).map(|s| s.a.distance(s.b)).sum();
    ecad_poly::ring_area(ring).abs() < NOISE * around
}

/// Finds the pieces of a ring that lie on one of the circles and makes arcs of them again.
pub fn with_arcs(ring: &Ring, circles: &[(Pt, Nm)]) -> Vec<Edge> {
    const CLOSE: f64 = 4.0;
    let n = ring.len();
    if n < 3 {
        return Vec::new();
    }
    // Corners of the original are on the circle. Where something was cut off, the new corner is on
    // an edge between them, so a little inside.
    let off = |p: Pt, c: &(Pt, Nm)| c.1 as f64 - p.distance(c.0);
    // The circle of each edge, if both of its ends are on it and it is short enough.
    let circle_of = |i: usize| {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        circles.iter().position(|c| {
            let r = c.1 as f64;
            let half = a.distance(b) / 2.0;
            let (a, b) = (off(a, c), off(b, c));
            a.abs().min(b.abs()) < CLOSE
                && a.min(b) > -CLOSE
                && a.max(b) < 1.5 * TOLERANCE
                && half < r
                && r - (r * r - half * half).sqrt() < 2.0 * TOLERANCE
        })
    };
    let on_circle: Vec<Option<usize>> = (0..n).map(circle_of).collect();
    // Begins where one ends, so that none is cut in two.
    let begin = (0..n).find(|i| on_circle[*i] != on_circle[(*i + n - 1) % n]).unwrap_or(0);
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let at = |k: usize| ring[(begin + k) % n];
        let c = on_circle[(begin + i) % n];
        let mut j = i + 1;
        while j < n && c.is_some() && on_circle[(begin + j) % n] == c {
            j += 1;
        }
        match c {
            Some(_) if j - i >= 3 => {
                // Half circles are easier to handle than longer arcs.
                let middle = i + (j - i) / 2;
                let quarter = |a: usize, b: usize| a + (b - a) / 2;
                if j - i >= 6 {
                    for (a, b) in [(i, middle), (middle, j)] {
                        out.push(Edge::Arc(Arc {
                            start: at(a),
                            mid: at(quarter(a, b)),
                            end: at(b),
                        }));
                    }
                } else {
                    out.push(Edge::Arc(Arc { start: at(i), mid: at(middle), end: at(j) }));
                }
            }
            _ => (i..j).for_each(|k| out.push(Edge::Line(at(k), at(k + 1)))),
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    const MM: Nm = 1_000_000;

    fn corner(x: Nm, y: Nm) -> Vertex {
        Vertex { position: pt(x * MM, y * MM), arc: None }
    }

    #[test]
    fn outlines_keep_their_arcs() {
        // A square with one round corner.
        let round = VertexArc { center: pt(9 * MM, MM), radius: MM, start: 0.0, end: 90.0 };
        let v = [
            corner(0, 0),
            Vertex { position: pt(9 * MM, 0), arc: Some(round) },
            corner(10, 10),
            corner(0, 10),
            corner(0, 0),
        ];
        let e = edges(&v);
        assert_eq!(e.len(), 5);
        assert!(e.iter().zip(e.iter().cycle().skip(1)).all(|(a, b)| a.end() == b.start()));
        assert_eq!(e[1].start(), pt(9 * MM, 0));
        let c = outline(&v).unwrap();
        assert_eq!((c.points().len(), c.arc_count()), (5, 1));
        let area = area(&c, &[]).area() / 1e12;
        assert!((area - (100.0 - 1.0 + std::f64::consts::PI / 4.0)).abs() < 0.01, "{area}");
    }

    #[test]
    fn a_circle_is_an_outline() {
        let round = VertexArc { center: pt(0, 0), radius: MM, start: 0.0, end: 360.0 };
        let v = [Vertex { position: pt(MM, 0), arc: Some(round) }, corner(1, 0)];
        let c = outline(&v).unwrap();
        assert_eq!(c.arc_count(), 2);
        assert!((area(&c, &[]).area() / 1e12 - std::f64::consts::PI).abs() < 0.02);
        assert!(outline(&[corner(0, 0), corner(1, 1)]).is_none());
    }

    #[test]
    fn jogs_go_away() {
        let near = |x, y| Vertex { position: pt(x, y), arc: None };
        let v = [
            corner(0, 0),
            near(10 * MM + 20_000, 0),
            near(10 * MM, 10),
            corner(10, 10),
            corner(0, 10),
        ];
        let mut e = edges(&v);
        assert_eq!(e.len(), 5);
        assert_eq!(remove_jogs(&mut e), 1);
        assert_eq!(e.len(), 4);
        assert!(e.iter().zip(e.iter().cycle().skip(1)).all(|(a, b)| a.end() == b.start()));
    }

    #[test]
    fn arcs_are_found_again() {
        let round =
            VertexArc { center: pt(5 * MM, 5 * MM), radius: 5 * MM, start: 0.0, end: 360.0 };
        let c = outline(&[Vertex { position: pt(10 * MM, 5 * MM), arc: Some(round) }]).unwrap();
        let mut disc = area(&c, &[]);
        let cut = [corner(4, 3), corner(12, 3), corner(12, 7), corner(4, 7)];
        disc.subtract(&area(&outline(&cut).unwrap(), &[]));
        let e = with_arcs(&disc.polygons[0].outline, &[(round.center, round.radius)]);
        let arcs = e.iter().filter(|e| matches!(e, Edge::Arc(_))).count();
        assert_eq!((arcs, e.len()), (2, 5));
        let back = area(&chain(&e), &[]).area();
        assert!((back - disc.area()).abs() / back < 1e-3);
    }
}
