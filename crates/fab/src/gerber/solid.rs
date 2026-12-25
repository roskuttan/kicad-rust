//! Drawings as areas, for solder masks and for pads made of drawings.

use ecad_board::Geometry;
use ecad_geom::{Angle, Arc, Chain, Nm, Pt, Rect, Vec2, pt, round};
use ecad_poly::{
    CornerSet, Corners, Fit, PolySet, Polygon, Ring, angle, arc_center, arc_is_straight,
    arc_points, arc_sweep,
};

/// How far the arcs of a polygon in the file may be off when they are turned into lines.
pub const CHAIN_ERROR: f64 = 1000.0;
/// The same for the box around a curve.
const BOX_ERROR: Nm = 5000;

/// A drawing in the terms KiCad keeps it in.
pub enum Form {
    Line(Pt, Pt),
    /// `corners` start where the drawing was started. `bounds` is the same rectangle.
    Box {
        corners: [Pt; 4],
        bounds: Rect,
        radius: Nm,
    },
    Circle {
        center: Pt,
        radius: Nm,
    },
    Arc(Round),
    Polygon(Chain),
    Curve([Vec2; 4]),
    Ellipse(Ellipse),
}

/// An arc that runs clockwise on screen.
pub struct Round {
    pub arc: Arc,
    pub center: Pt,
    pub radius: Nm,
    /// In degrees, both measured clockwise.
    pub from: f64,
    pub sweep: f64,
}

pub struct Ellipse {
    pub center: Pt,
    pub major: Nm,
    pub minor: Nm,
    pub rotation: f64,
    pub part: Option<(f64, f64)>,
}

impl Round {
    fn new(arc: &Arc) -> Round {
        let Arc { start, mid, end } = *arc;
        let center = arc_center(start, mid, end);
        let (start, end) = if arc_sweep(arc) < 0.0 { (end, start) } else { (start, end) };
        let from = angle::of(start.vec() - center.vec());
        let mut to = angle::of(end.vec() - center.vec());
        if to == from {
            to += 360.0;
        }
        while to < from {
            to += 360.0;
        }
        let radius = round((start.vec() - center.vec()).length()).clamp(1, Nm::MAX / 2);
        Round { arc: Arc { start, mid, end }, center, radius, from, sweep: to - from }
    }
}

impl Ellipse {
    pub fn points(&self, max_error: Nm) -> Ring {
        let Ellipse { center, major, minor, rotation, part } = *self;
        ecad_poly::ellipse(center, major, minor, rotation, part, max_error)
    }
}

impl From<&Geometry> for Form {
    fn from(g: &Geometry) -> Form {
        match g {
            Geometry::Line(a, b) => Form::Line(*a, *b),
            Geometry::Rect { a, b, radius, angle } => boxed(*a, *b, *radius, *angle),
            Geometry::Circle { center, radius } => {
                Form::Circle { center: *center, radius: *radius }
            }
            Geometry::Arc(arc) if arc_is_straight(arc) => Form::Line(arc.start, arc.end),
            Geometry::Arc(arc) => Form::Arc(Round::new(arc)),
            Geometry::Polygon(chain) => Form::Polygon(chain.clone()),
            Geometry::Bezier(p) => Form::Curve(p.map(Pt::vec)),
            Geometry::Ellipse { center, major, minor, rotation, arc } => Form::Ellipse(Ellipse {
                center: *center,
                major: *major,
                minor: *minor,
                rotation: rotation.0,
                part: arc.map(|(from, to)| (from.0, to.0)),
            }),
        }
    }
}

/// A rectangle turned around `a`. Only one along the axes is still a rectangle for KiCad.
fn boxed(a: Pt, b: Pt, radius: Nm, turn: Angle) -> Form {
    let bounds = Rect::of([a, b]);
    let (w, h) = bounds.size();
    let radius = radius.clamp(0, (w.min(h) / 2) as Nm);
    if turn.normalized().0 % 90.0 == 0.0 {
        let b = angle::rotated(b - a, turn.0) + a;
        let corners = [a, pt(b.x, a.y), b, pt(a.x, b.y)];
        return Form::Box { corners, bounds: Rect::of([a, b]), radius };
    }
    let place = |p: Pt| angle::rotated(p - a, turn.0) + a;
    let Some(outline) = Rounded::new(bounds, radius) else {
        return Form::Polygon(Chain::default());
    };
    let mut chain = Chain::default();
    let mut arcs = outline.arcs.iter().peekable();
    for (i, &p) in outline.points.iter().enumerate() {
        if let Some((_, mid)) = arcs.next_if(|a| a.0 as usize == i) {
            let end = outline.points[(i + 1) % outline.points.len()];
            chain.push_arc(Arc { start: place(p), mid: place(*mid), end: place(end) });
        } else if chain.points().last() != Some(&place(p)) {
            chain.push(place(p));
        }
    }
    Form::Polygon(chain)
}

/// The outline of a rectangle with round corners. The first point is not repeated.
pub struct Rounded {
    pub points: Vec<Pt>,
    pub arcs: Vec<(u32, Pt)>,
}

impl Rounded {
    /// `None` if the corners do not fit.
    pub fn new(r: Rect, radius: Nm) -> Option<Rounded> {
        let (w, h) = (r.max.x - r.min.x, r.max.y - r.min.y);
        let (flat_x, flat_y) = (w - 2 * radius, h - 2 * radius);
        if flat_x < 0 || flat_y < 0 || radius < 0 {
            return None;
        }
        let mut out = Rounded { points: Vec::new(), arcs: Vec::new() };
        let at = |x: Nm, y: Nm| r.min + pt(x, y);
        if radius == 0 {
            out.points = vec![at(0, 0), at(w, 0), at(w, h), at(0, h)];
            return Some(out);
        }
        let (left, right) = (radius, radius + flat_x);
        let (top, bottom) = (radius, radius + flat_y);
        if flat_x == 0 && flat_y == 0 {
            out.arc(at(left, top), at(0, top), 360.0);
        } else if flat_x == 0 {
            out.point(at(0, top));
            out.arc(at(left, top), at(0, top), 180.0);
            out.point(at(w, bottom));
            out.arc(at(left, bottom), at(w, bottom), 180.0);
        } else {
            out.point(at(left, 0));
            out.point(at(right, 0));
            if flat_y > 0 {
                out.arc(at(right, top), at(right, 0), 90.0);
                out.point(at(w, bottom));
                out.arc(at(right, bottom), at(w, bottom), 90.0);
                out.point(at(left, h));
                out.arc(at(left, bottom), at(left, h), 90.0);
                out.point(at(0, top));
                out.arc(at(left, top), at(0, top), 90.0);
            } else {
                out.arc(at(right, top), at(right, 0), 180.0);
                out.point(at(left, h));
                out.arc(at(left, top), at(left, h), 180.0);
            }
        }
        if out.points.len() > 1 && out.points.first() == out.points.last() {
            out.points.pop();
        }
        Some(out)
    }

    fn point(&mut self, p: Pt) {
        if self.points.last() != Some(&p) {
            self.points.push(p);
        }
    }

    /// Clockwise on screen.
    fn arc(&mut self, center: Pt, start: Pt, sweep: f64) {
        self.point(start);
        let after = |a: f64| angle::rotated(start - center, -a) + center;
        self.arcs.push((self.points.len() as u32 - 1, after(sweep / 2.0)));
        self.points.push(after(sweep));
    }
}

/// The corners of a polygon from the file, with its arcs turned into lines.
pub fn flat(chain: &Chain) -> Ring {
    let points = chain.points();
    let mut out = Ring::with_capacity(points.len());
    let mut arcs = chain.arcs().iter().peekable();
    for (i, &p) in points.iter().enumerate() {
        if out.last() != Some(&p) {
            out.push(p);
        }
        if let Some(&(_, mid)) = arcs.next_if(|a| a.0 as usize == i) {
            let arc = Arc { start: p, mid, end: points[i + 1] };
            let inner = arc_points(&arc, 0, CHAIN_ERROR as Nm);
            out.extend(inner.into_iter().skip(1));
        }
    }
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// Turns the lines of `ring` that came from an arc of `chain` back into that arc.
pub fn with_arcs(ring: &[Pt], chain: &Chain) -> Chain {
    let n = ring.len();
    let points = chain.points();
    // Where an arc begins in the ring, how many lines it has, and its middle.
    let mut found = Vec::new();
    for &(i, mid) in chain.arcs() {
        let i = i as usize;
        let mut lines =
            arc_points(&Arc { start: points[i], mid, end: points[i + 1] }, 0, CHAIN_ERROR as Nm);
        for _ in 0..2 {
            let fits = |at: &usize| (0..lines.len()).all(|k| ring[(at + k) % n] == lines[k]);
            if lines.len() <= n
                && let Some(at) = (0..n).find(fits)
            {
                found.push((at, lines.len() - 1, mid));
                break;
            }
            lines.reverse();
        }
    }
    found.sort_unstable_by_key(|f| f.0);
    // KiCad never begins in the middle of an arc.
    let first = found.iter().find(|f| f.0 + f.1 >= n && found[0].0 != 0).map_or(0, |f| f.0);
    let mut out = Chain::default();
    let mut at = first;
    while at < first + n {
        let start = ring[at % n];
        if let Some(&(_, lines, mid)) = found.iter().find(|f| f.0 == at % n) {
            out.push_arc(Arc { start, mid, end: ring[(at + lines) % n] });
            at += lines;
            if at == first + n {
                return out;
            }
        } else if out.points().last() != Some(&start) {
            out.push(start);
        }
        if found.iter().all(|f| f.0 != at % n) {
            at += 1;
        }
    }
    out
}

/// How curves become straight lines.
#[derive(Clone, Copy)]
pub struct Detail {
    pub error: Nm,
    pub fit: Fit,
}

impl Detail {
    pub fn oval(self, out: &mut PolySet, a: Pt, b: Pt, width: Nm) {
        out.append(ecad_poly::oval(a, b, width, self.error, self.fit));
    }

    /// Adds the area a drawing covers with a line of `width`.
    pub fn draw(self, out: &mut PolySet, form: &Form, width: Nm, solid: bool) {
        let Detail { error, fit } = self;
        match form {
            Form::Line(a, b) => self.oval(out, *a, *b, width),
            Form::Circle { center, radius } if solid => {
                out.push(ecad_poly::circle(*center, radius + width / 2, error, fit));
            }
            Form::Circle { center, radius } => {
                out.append(ecad_poly::ring(*center, *radius, width, error, fit));
            }
            Form::Arc(r) => out.append(ecad_poly::arc(&r.arc, width, error, fit)),
            Form::Curve(c) => {
                let points = ecad_poly::bezier(*c, error);
                for w in points.windows(2) {
                    self.oval(out, w[0].round(), w[1].round(), width);
                }
            }
            Form::Box { bounds, radius, .. } if *radius > 0 && solid => {
                let size = bounds.max - bounds.min;
                let center = bounds.min + pt(size.x / 2, size.y / 2);
                let look = CornerSet { radius: *radius, ..CornerSet::default() };
                let turn = Angle::ZERO;
                out.push(ecad_poly::rect(center, size, turn, &look, width / 2, error, fit));
            }
            Form::Box { bounds, radius, .. } if *radius > 0 => {
                let Some(outline) = Rounded::new(*bounds, *radius) else { return };
                let mut arcs = outline.arcs.iter().peekable();
                for (i, &start) in outline.points.iter().enumerate() {
                    let end = outline.points[(i + 1) % outline.points.len()];
                    match arcs.next_if(|a| a.0 as usize == i) {
                        Some(&(_, mid)) => {
                            let arc = Arc { start, mid, end };
                            out.append(ecad_poly::arc(&arc, width, error, fit));
                        }
                        None => self.oval(out, start, end, width),
                    }
                }
            }
            Form::Box { corners, .. } => {
                if solid {
                    out.push(corners.to_vec());
                }
                if width > 0 || !solid {
                    self.edges(out, corners, width);
                }
            }
            Form::Polygon(chain) if solid => self.filled(out, flat(chain), width),
            Form::Polygon(chain) => self.edges(out, &flat(chain), width),
            Form::Ellipse(e) if solid && e.part.is_none() => {
                self.filled(out, e.points(error), width);
            }
            Form::Ellipse(e) => {
                for w in e.points(error).windows(2) {
                    self.oval(out, w[0], w[1], width);
                }
            }
        }
    }

    pub fn edges(self, out: &mut PolySet, corners: &[Pt], width: Nm) {
        for (i, &a) in corners.iter().enumerate() {
            self.oval(out, a, corners[(i + 1) % corners.len()], width);
        }
    }

    fn filled(self, out: &mut PolySet, corners: Ring, width: Nm) {
        if corners.len() < 3 {
            return;
        }
        let mut area = PolySet::from(Polygon::new(corners));
        if width > 0 {
            let extra = if self.fit == Fit::Inside { 0 } else { self.error };
            area.inflate(width / 2 + extra, Corners::RoundAll, self.error);
        }
        out.append(area);
    }
}

/// The room a drawing takes up.
pub fn bounds(form: &Form, width: Nm) -> Rect {
    let r = match form {
        Form::Line(a, b) => Rect::of([*a, *b]),
        Form::Box { bounds, .. } => *bounds,
        Form::Circle { center, radius } => Rect::of([*center]).grown(*radius),
        Form::Arc(r) => r.arc.bounds(),
        Form::Polygon(chain) => chain.bounds(),
        Form::Curve(c) => Rect::of(ecad_poly::bezier(*c, BOX_ERROR).into_iter().map(Vec2::round)),
        Form::Ellipse(e) => Rect::of(e.points(BOX_ERROR)),
    };
    r.grown(width / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_box_starts_after_its_first_corner() {
        let r = Rect { min: pt(0, 0), max: pt(1000, 500) };
        let outline = Rounded::new(r, 100).unwrap();
        assert_eq!(outline.points[..3], [pt(100, 0), pt(900, 0), pt(1000, 100)]);
        assert_eq!(outline.points.len(), 8);
        assert_eq!(outline.arcs.len(), 4);
        assert!(Rounded::new(r, 300).is_none());
    }
}
