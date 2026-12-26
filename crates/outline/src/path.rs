//! Closed lines made of straight pieces and arcs.

use ecad_geom::{Arc, MM, Nm, Pt, Rect, format_mm, pt};
use ecad_poly::{Ring, arc_points, ring_area};

/// How far straight pieces may be off from an arc.
pub(crate) const CURVES: Nm = 5_000;
/// Of the lines that are drawn.
const WIDTH: Nm = MM / 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Piece {
    Line(Pt, Pt),
    Arc(Arc),
    Circle(Pt, Nm),
}

/// Pieces that follow each other and come back to where they began.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Path(pub Vec<Piece>);

fn xy(p: Pt) -> String {
    format!("{} {}", format_mm(p.x), format_mm(p.y))
}

const EDGE: &str = "(layer \"Edge.Cuts\")";

fn stroke() -> String {
    format!("(stroke (width {}) (type solid))", format_mm(WIDTH))
}

impl Piece {
    /// As in a file, on the layer for the edge.
    fn item(&self) -> String {
        let (end, on) = (stroke(), EDGE);
        match self {
            Piece::Line(a, b) => format!("(gr_line (start {}) (end {}) {end} {on})", xy(*a), xy(*b)),
            Piece::Arc(a) => {
                let [start, mid, stop] = [a.start, a.mid, a.end].map(xy);
                format!("(gr_arc (start {start}) (mid {mid}) (end {stop}) {end} {on})")
            }
            Piece::Circle(c, r) => {
                let edge = *c + pt(*r, 0);
                format!("(gr_circle (center {}) (end {}) {end} (fill none) {on})", xy(*c), xy(edge))
            }
        }
    }

    fn moved(&self, by: Pt) -> Piece {
        match *self {
            Piece::Line(a, b) => Piece::Line(a + by, b + by),
            Piece::Arc(a) => Piece::Arc(Arc { start: a.start + by, mid: a.mid + by, end: a.end + by }),
            Piece::Circle(c, r) => Piece::Circle(c + by, r),
        }
    }
}

impl Path {
    pub fn circle(center: Pt, radius: Nm) -> Path {
        Path(vec![Piece::Circle(center, radius)])
    }

    /// Straight lines between corners.
    pub fn straight(ring: &[Pt]) -> Path {
        let next = |i: usize| ring[(i + 1) % ring.len()];
        let line = |(i, &a): (usize, &Pt)| (a != next(i)).then(|| Piece::Line(a, next(i)));
        Path(ring.iter().enumerate().filter_map(line).collect())
    }

    /// Upright corners, each rounded.
    pub(crate) fn rounded(corners: &[Pt], radius: Nm) -> Path {
        let n = corners.len();
        // The point that is `radius` away from a corner, towards another one.
        let towards = |from: Pt, to: Pt| {
            from + pt((to.x - from.x).signum() * radius, (to.y - from.y).signum() * radius)
        };
        let mut pieces = Vec::new();
        for i in 0..n {
            let (before, at, after) = (corners[(i + n - 1) % n], corners[i], corners[(i + 1) % n]);
            let (start, end) = (towards(at, before), towards(at, after));
            if radius > 0 {
                let center = start + (end - at);
                let out = (at - center).vec().scaled(std::f64::consts::FRAC_1_SQRT_2);
                pieces.push(Piece::Arc(Arc { start, mid: center + out.round(), end }));
            }
            let next = towards(after, at);
            if end != next {
                pieces.push(Piece::Line(end, next));
            }
        }
        Path(pieces)
    }

    pub fn ring(&self) -> Ring {
        self.ring_within(CURVES)
    }

    /// Its corners, with arcs as lines that are off by no more than this.
    pub(crate) fn ring_within(&self, off: Nm) -> Ring {
        let mut ring = Ring::new();
        for piece in &self.0 {
            match piece {
                Piece::Line(a, _) => ring.push(*a),
                Piece::Arc(a) => {
                    let mut points = arc_points(a, 0, off);
                    if points.first().is_some_and(|p| p.distance(a.end) < p.distance(a.start)) {
                        points.reverse();
                    }
                    points.pop();
                    ring.extend(points);
                }
                Piece::Circle(c, r) => {
                    return ecad_poly::circle(*c, *r, off, ecad_poly::Fit::Inside);
                }
            }
        }
        ring.dedup();
        ring
    }

    pub fn bounds(&self) -> Rect {
        let of = |p: &Piece| match *p {
            Piece::Line(a, b) => Rect::of([a, b]),
            Piece::Arc(a) => a.bounds(),
            Piece::Circle(c, r) => Rect { min: c - pt(r, r), max: c + pt(r, r) },
        };
        self.0.iter().map(of).fold(Rect::EMPTY, Rect::union)
    }

    /// In square millimetres.
    pub fn area(&self) -> f64 {
        ring_area(&self.ring()).abs() / f64::from(MM) / f64::from(MM)
    }

    pub fn moved(&self, by: Pt) -> Path {
        Path(self.0.iter().map(|p| p.moved(by)).collect())
    }

    /// The drawings that make it up, as in a file.
    pub fn items(&self) -> Vec<String> {
        if let Some(r) = self.rectangle() {
            let (a, b) = (xy(r.min), xy(r.max));
            return vec![format!("(gr_rect (start {a}) (end {b}) {} (fill none) {EDGE})", stroke())];
        }
        self.0.iter().map(Piece::item).collect()
    }

    /// If it is one that is upright and has sharp corners.
    fn rectangle(&self) -> Option<Rect> {
        let [Piece::Line(a, _), Piece::Line(b, _), Piece::Line(c, _), Piece::Line(d, _)] = self.0[..]
        else {
            return None;
        };
        let r = Rect::of([a, c]);
        let sides = |x: Pt, y: Pt| x.x == y.x && a.y == x.y && c.y == y.y;
        let is_one = sides(a, d) && sides(b, c) || sides(a, b) && sides(d, c);
        is_one.then_some(r)
    }
}
