//! The cross over a part that is not to be placed.

use super::attribute::Meta;
use super::layer::Plot;
use super::solid::{Form, bounds};
use ecad_board::{Footprint, Geometry, Layer, Pad, Shape};
use ecad_geom::{MM, Nm, Pt, Rect, pt, round};
use ecad_poly::angle;
use std::cmp::Reverse;

/// Ends of lines closer than this belong together.
const GAP: f64 = 20_000.0;
/// Courtyards are this much smaller, so that they may touch.
const YARD_GAP: Nm = MM / 200;
/// Width of a courtyard's line if it has none.
const COURTYARD_LINE: Nm = MM / 20;

/// The ends of a line that is not closed in itself.
fn ends(form: &Form) -> Option<[Pt; 2]> {
    match form {
        Form::Line(a, b) => Some([*a, *b]),
        Form::Arc(r) => Some([r.arc.start, r.arc.end]),
        Form::Curve(c) => Some([c[0].round(), c[3].round()]),
        _ => None,
    }
}

/// Whether every line goes on where another one ends.
fn is_closed(forms: &[Form]) -> bool {
    let ends: Vec<_> = forms.iter().filter_map(ends).collect();
    ends.iter().enumerate().all(|(i, own)| {
        let near = |p: Pt| {
            let mut others = ends.iter().enumerate().filter(|(j, _)| *j != i);
            others.any(|(_, e)| e.iter().any(|q| q.distance(p) <= GAP))
        };
        own.iter().all(|&p| near(p))
    })
}

/// The footprint seen with its own axes.
struct Local<'a>(&'a Footprint);

impl Local<'_> {
    fn point(&self, p: Pt) -> Pt {
        let t = &self.0.transform;
        angle::rotated(p - t.translate, -t.rotate.0) + t.translate
    }

    fn board(&self, p: Pt) -> Pt {
        let t = &self.0.transform;
        angle::rotated(p - t.translate, t.rotate.0) + t.translate
    }

    fn form(&self, s: &Shape) -> Form {
        let to = |p: &Pt| self.point(*p);
        Form::from(&match &s.geometry {
            Geometry::Line(a, b) => Geometry::Line(to(a), to(b)),
            Geometry::Circle { center, radius } => {
                Geometry::Circle { center: to(center), radius: *radius }
            }
            Geometry::Bezier(p) => Geometry::Bezier(p.map(|p| to(&p))),
            Geometry::Arc(a) => Geometry::Arc(ecad_geom::Arc {
                start: to(&a.start),
                mid: to(&a.mid),
                end: to(&a.end),
            }),
            Geometry::Rect { a, b, radius, angle } => Geometry::Rect {
                a: to(a),
                b: to(a) + (*b - *a),
                radius: *radius,
                angle: *angle + -self.0.transform.rotate,
            },
            Geometry::Polygon(chain) => {
                let points = super::solid::flat(chain);
                Geometry::Polygon(ecad_geom::Chain::from_points(points.iter().map(to).collect()))
            }
            Geometry::Ellipse { center, major, minor, rotation, arc } => Geometry::Ellipse {
                center: to(center),
                major: *major,
                minor: *minor,
                rotation: *rotation + -self.0.transform.rotate,
                arc: *arc,
            },
        })
    }

    fn pad(&self, p: &Pad) -> Rect {
        let c = p.stack.on(self.0.side);
        let half = pt(c.size.x / 2, c.size.y / 2);
        let place = |q: Pt| self.point(angle::rotated(q + c.offset, p.angle.0) + p.position);
        Rect::of([half, pt(-half.x, half.y), pt(-half.x, -half.y), pt(half.x, -half.y)].map(place))
    }

    /// The courtyard, or if there is none, everything but texts.
    fn bounds(&self) -> Rect {
        let courtyard = match self.0.side {
            Layer::B_CU => Layer::B_COURTYARD,
            _ => Layer::F_COURTYARD,
        };
        let all = |r: Rect, o: Rect| if r.is_empty() { o } else { r.union(o) };
        let shapes = || self.0.shapes.iter();
        let yard = || shapes().filter(|s| s.layers.contains(courtyard));
        let forms: Vec<_> = yard().map(|s| self.form(s)).collect();
        if !forms.is_empty() && is_closed(&forms) {
            // KiCad counts the line, which has the most common width.
            let count = |w: Nm| yard().filter(|s| s.width == w).count();
            let width = yard().map(|s| s.width).max_by_key(|&w| (count(w), Reverse(w)));
            let width = width.filter(|&w| w > 0).unwrap_or(COURTYARD_LINE);
            let r = forms.iter().map(|f| bounds(f, 0)).fold(Rect::EMPTY, all);
            return r.grown(width - YARD_GAP);
        }
        let shapes = shapes().map(|s| bounds(&self.form(s), s.width));
        self.0.pads.iter().map(|p| self.pad(p)).chain(shapes).fold(Rect::EMPTY, all)
    }
}

impl Plot<'_> {
    pub fn cross(&mut self, fp: &Footprint) {
        let own = match self.layer {
            Layer::F_FAB => Layer::F_CU,
            Layer::B_FAB => Layer::B_CU,
            _ => return,
        };
        if !self.shared.options.cross_out_dnp || fp.side != own || !fp.has_attribute("dnp") {
            return;
        }
        let local = Local(fp);
        let r = local.bounds();
        if r.is_empty() {
            return;
        }
        let width = self.shared.board.project.fab_line_width.unwrap_or(0.1);
        let width: Nm = round(width * MM as f64);
        for (a, b) in [(r.min, r.max), (pt(r.max.x, r.min.y), pt(r.min.x, r.max.y))] {
            self.writer.segment(local.board(a), local.board(b), width, &Meta::default());
        }
    }
}
