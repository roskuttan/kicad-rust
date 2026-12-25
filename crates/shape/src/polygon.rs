//! Copper as polygons that are grown on all sides, as fills and mask openings need it.

use crate::item::{curve, pad_center, ring_of, rounded_parts};
use ecad_board::{Geometry, Pad, PadCopper, PadShape, TextBox};
use ecad_geom::{Angle, Arc, Nm, Pt, Rect, pt, round};
use ecad_poly::angle::rotated;
use ecad_poly::{CornerSet, Corners, Fit, PolySet, Polygon, Ring, edges};

/// How curves become straight pieces.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Curves {
    pub max_error: Nm,
    pub fit: Fit,
}

impl Curves {
    pub fn circle(self, center: Pt, radius: Nm) -> PolySet {
        ecad_poly::circle(center, radius, self.max_error, self.fit).into()
    }

    pub fn track(self, a: Pt, b: Pt, width: Nm) -> PolySet {
        ecad_poly::oval(a, b, width, self.max_error, self.fit)
    }

    pub fn arc(self, arc: &Arc, width: Nm) -> PolySet {
        ecad_poly::arc(arc, width, self.max_error, self.fit)
    }

    /// Straight lines between points, drawn with a round pen.
    fn line(self, points: &[Pt], width: Nm, out: &mut PolySet) {
        points.windows(2).for_each(|w| out.append(self.track(w[0], w[1], width)));
    }

    pub(crate) fn filled(self, ring: Ring, width: Nm) -> PolySet {
        let mut out = PolySet::from(ring);
        if width > 0 {
            let extra = if self.fit == Fit::Outside { self.max_error } else { 0 };
            out.inflate(width / 2 + extra, Corners::RoundAll, self.max_error);
        }
        out
    }

    /// A drawing with a pen of some width, grown by `grow`. The parts may overlap.
    pub fn drawing(self, g: &Geometry, width: Nm, filled: bool, grow: Nm) -> PolySet {
        let width = width + 2 * grow;
        let mut out = PolySet::new();
        match g {
            Geometry::Line(a, b) => out = self.track(*a, *b, width),
            Geometry::Arc(arc) => out = self.arc(arc, width),
            Geometry::Circle { center, radius } if filled => {
                out = self.circle(*center, radius + width / 2);
            }
            Geometry::Circle { center, radius } => {
                out = ecad_poly::ring(*center, *radius, width, self.max_error, self.fit);
            }
            Geometry::Rect { a, b, radius: 0, angle } => {
                let size = *b - *a;
                let corners = [pt(0, 0), pt(size.x, 0), size, pt(0, size.y)];
                let ring: Ring = corners.map(|p| rotated(p, angle.0) + *a).to_vec();
                if filled {
                    out.push(ring.clone());
                }
                if width > 0 || !filled {
                    edges(&ring).for_each(|e| out.append(self.track(e.a, e.b, width)));
                }
            }
            Geometry::Rect { a, b, radius, angle } => {
                let turn = |p: Pt| rotated(p - *a, angle.0) + *a;
                if filled {
                    let r = Rect::of([*a, *b]);
                    let center = pt((r.min.x + r.max.x) / 2, (r.min.y + r.max.y) / 2);
                    let look = CornerSet { radius: *radius, ..CornerSet::default() };
                    let size = r.max - r.min;
                    out = ecad_poly::rect(
                        center, size, Angle::ZERO, &look, width / 2, self.max_error, self.fit,
                    )
                    .into();
                    out.map(turn);
                } else {
                    let (lines, arcs) = rounded_parts(*a, *b, *radius);
                    lines.iter().for_each(|l| out.append(self.track(turn(l.0), turn(l.1), width)));
                    arcs.iter().for_each(|arc| {
                        let arc = Arc { start: turn(arc.start), mid: turn(arc.mid), end: turn(arc.end) };
                        out.append(self.arc(&arc, width));
                    });
                }
            }
            Geometry::Polygon(chain) => {
                let ring = ring_of(chain);
                if filled {
                    out = self.filled(ring, width);
                } else {
                    edges(&ring).for_each(|e| out.append(self.track(e.a, e.b, width)));
                }
            }
            Geometry::Bezier(_) | Geometry::Ellipse { arc: Some(_), .. } => {
                self.line(&curve(g, self.max_error), width, &mut out);
            }
            Geometry::Ellipse { arc: None, .. } => {
                let points = curve(g, self.max_error);
                if filled {
                    out = self.filled(points, width);
                } else {
                    edges(&points).for_each(|e| out.append(self.track(e.a, e.b, width)));
                }
            }
        }
        out
    }

    /// A text box counts as filled.
    pub fn boxed(self, t: &TextBox, grow: Nm) -> PolySet {
        let ring = t.corners.to_vec();
        let width = t.border.map_or(0, |b| b.width) + 2 * grow;
        let mut out = PolySet::from(ring.clone());
        if width > 0 {
            edges(&ring).for_each(|e| out.append(self.track(e.a, e.b, width)));
        }
        out
    }

    /// A pad's copper, grown by `grow`.
    pub fn pad(self, p: &Pad, copper: &PadCopper, grow: Nm) -> PolySet {
        let Curves { max_error, fit } = self;
        let center = pad_center(p, copper);
        let size = copper.size;
        let half = pt(size.x / 2, size.y / 2);
        let cornered = |radius_ratio: f64, chamfer: f64, cut: [bool; 4]| {
            let radius = round(size.x.min(size.y) as f64 * radius_ratio);
            let look = CornerSet { radius, chamfer, cut };
            ecad_poly::rect(center, size, p.angle, &look, grow, max_error, fit).into()
        };
        let slanted =
            |delta: Pt| ecad_poly::trapezoid(center, size, p.angle, delta, grow, max_error, fit).into();
        match &copper.shape {
            PadShape::Circle => ecad_poly::pad_circle(center, half.x + grow, max_error, fit).into(),
            PadShape::Oval if size.x == size.y => {
                ecad_poly::pad_circle(center, half.x + grow, max_error, fit).into()
            }
            PadShape::Oval => {
                let narrow = half.x.min(half.y);
                let reach = rotated(half - pt(narrow, narrow), p.angle.0);
                ecad_poly::pad_oval(center - reach, center + reach, (narrow + grow) * 2, max_error, fit)
            }
            PadShape::Rect => slanted(pt(0, 0)),
            PadShape::Trapezoid { delta } => slanted(pt(delta.x / 2, delta.y / 2)),
            PadShape::RoundRect { radius_ratio } => cornered(*radius_ratio, 0.0, [false; 4]),
            PadShape::ChamferedRect { radius_ratio, chamfer_ratio, corners: c } => {
                cornered(*radius_ratio, *chamfer_ratio, [c.top_left, c.top_right, c.bottom_right, c.bottom_left])
            }
            PadShape::Custom { .. } => {
                let mut out = self.merged(copper);
                out.map(|p1| rotated(p1, p.angle.0) + center);
                let extra = if fit == Fit::Outside { max_error } else { 0 };
                if grow > 0 || fit == Fit::Outside {
                    out.inflate(grow + extra, Corners::RoundAll, max_error);
                    out.fracture();
                } else if grow < 0 {
                    out.inflate(grow, Corners::AllowAcute, max_error);
                    out.fracture();
                }
                out
            }
        }
    }

    /// The drawings of a custom pad joined with its anchor, in the pad's own coordinates.
    pub fn merged(self, copper: &PadCopper) -> PolySet {
        let PadShape::Custom { round_anchor, shapes } = &copper.shape else { return PolySet::new() };
        let half = pt(copper.size.x / 2, copper.size.y / 2);
        let mut out = if *round_anchor {
            self.circle(pt(0, 0), half.x)
        } else {
            let (from, to) = (-half, copper.size - half);
            vec![from, pt(from.x, to.y), to, pt(to.x, from.y)].into()
        };
        let mut drawn = PolySet::new();
        for s in shapes {
            drawn.append(self.drawing(&s.geometry, s.width, s.fill != ecad_board::Fill::None, 0));
        }
        drawn.simplify();
        if !drawn.is_empty() {
            out.union(&drawn);
            out.fracture();
        }
        out
    }
}

/// A zone's outline with its holes.
pub fn outline(chains: &[ecad_geom::Chain]) -> PolySet {
    let mut rings = chains.iter().map(ring_of);
    rings.next().map_or_else(PolySet::new, |outline| Polygon { outline, holes: rings.collect() }.into())
}
