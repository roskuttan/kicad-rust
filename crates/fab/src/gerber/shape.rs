//! Lines, boxes, circles, curves and polygons.

use super::attribute::{Function, Meta, Owner};
use super::dash::{Track, dashes};
use super::ending::{Ends, curve_directions, figure, shorten_arc, shorten_curve, shorten_line};
use super::hatch::hatching;
use super::layer::{Plot, part_meta};
use super::solid::{Form, Round, Rounded, flat, with_arcs};
use super::writer::Path;
use ecad_board::{EndShape, Fill, Footprint, Geometry, Layer, LineStyle, NetId, Shape};
use ecad_geom::{Nm, Pt, Rect, Vec2, pt};
use ecad_poly::{Corners, PolySet, angle};

/// Width of the lines that stand for a part that is not to be placed.
const SKETCH: Nm = 100_000;

/// What to draw and how.
pub struct Drawing<'s> {
    pub geometry: &'s Geometry,
    pub width: Nm,
    pub style: LineStyle,
    pub solid: bool,
    pub ends: &'s Ends,
    /// Added to the width all around, for openings in the solder mask.
    pub grow: Nm,
}

impl Drawing<'_> {
    pub fn line(geometry: &Geometry, width: Nm) -> Drawing<'_> {
        Drawing {
            geometry,
            width,
            style: LineStyle::Solid,
            solid: false,
            ends: &[None, None],
            grow: 0,
        }
    }
}

/// The part of a box that is left when all sides move in.
fn inset(r: Rect, by: Nm) -> Rect {
    let side = |a: Nm, b: Nm| {
        if b - a < 2 * by { (a + (b - a) / 2, a + (b - a) / 2) } else { (a + by, b - by) }
    };
    let (x, y) = (side(r.min.x, r.max.x), side(r.min.y, r.max.y));
    Rect { min: pt(x.0, y.0), max: pt(x.1, y.1) }
}

fn cut(p: Vec2) -> Pt {
    pt(p.x as Nm, p.y as Nm)
}

impl<'a> Plot<'a> {
    pub fn shape_meta(&self, fp: Option<&'a Footprint>, net: Option<NetId>) -> Meta<'a> {
        let mut meta = part_meta(fp);
        let net = net.filter(|n| *n != NetId::NONE && fp.is_none());
        if self.layer == Layer::EDGE {
            meta.function = Function::Profile;
        } else if !self.layer.is_copper() {
        } else if fp.is_some() {
            meta.function = Function::EtchedComponent;
        } else if let Some(net) = net {
            meta.function = Function::Conductor;
            meta.owner = Owner { net: Some(self.net(net)), ..Owner::default() };
        } else {
            meta.function = Function::NonConductor;
        }
        meta
    }

    pub fn shape(&mut self, s: &Shape, fp: Option<&'a Footprint>) {
        if !s.layers.contains(self.layer) {
            return;
        }
        let meta = self.shape_meta(fp, Some(s.net));
        let mut drawing = Drawing {
            geometry: &s.geometry,
            width: s.width.max(0),
            style: s.style,
            solid: s.fill == Fill::Solid,
            ends: &s.ends,
            grow: 0,
        };
        let mut hatched = !matches!(s.fill, Fill::None | Fill::Solid);
        if self.is_mask() && s.layers.iter().any(|l| l.is_outer_copper()) {
            let margin = s.mask_margin.or(self.shared.board.margins.mask).unwrap_or(0);
            drawing.grow = margin.max(-drawing.width / 2);
            drawing.solid |= hatched;
            hatched = false;
        }
        let fab = matches!(self.layer, Layer::F_FAB | Layer::B_FAB);
        if self.shared.options.sketch_dnp && fab && fp.is_some_and(|fp| fp.has_attribute("dnp")) {
            drawing.width = SKETCH;
            drawing.solid = false;
            hatched = false;
        }
        self.draw(&drawing, &meta);
        if hatched {
            let area = hatching(self.shared, s, fp, self.layer);
            for p in &area.polygons {
                self.writer.region(Path::closed(&p.outline), &meta);
            }
        }
    }

    pub fn draw(&mut self, d: &Drawing, meta: &Meta) {
        let form = Form::from(d.geometry);
        let margin = d.width + 2 * d.grow;
        let pen = margin.max(0);
        if d.style == LineStyle::Solid {
            self.solid_line(&form, d, margin, meta);
        } else {
            self.dashed_line(&form, d, pen, meta);
        }
        if d.ends.iter().any(Option::is_some) {
            self.line_ends(&form, d.ends, pen, meta);
        }
    }

    /// `margin` is the width of the line. It is negative when the shape becomes smaller.
    fn solid_line(&mut self, form: &Form, d: &Drawing, margin: Nm, meta: &Meta) {
        let pen = margin.max(0);
        let error = self.shared.max_error;
        let w = &mut self.writer;
        match form {
            Form::Line(a, b) => {
                if let Some((a, b)) = shorten_line(*a, *b, d.ends, pen) {
                    w.segment(a, b, pen, meta);
                }
            }
            Form::Circle { center, radius } if d.solid => {
                w.disc(*center, (radius * 2 + margin).max(0), meta);
            }
            Form::Circle { center, radius } => w.ring(*center, radius * 2, pen, meta),
            Form::Arc(r) if r.sweep == 360.0 => w.ring(r.center, r.radius * 2, pen, meta),
            Form::Arc(r) => {
                let radius = r.radius as f64;
                if let Some((from, sweep)) = shorten_arc(r.from, r.sweep, radius, d.ends, pen) {
                    w.arc(r.center, from, sweep, radius, pen, meta);
                }
            }
            Form::Curve(c) => {
                let Some(c) = shorten_curve(*c, d.ends, pen) else { return };
                for p in ecad_poly::bezier(c, error).windows(2) {
                    w.segment(cut(p[0]), cut(p[1]), pen, meta);
                }
            }
            Form::Polygon(chain) => {
                if chain.points().len() < 3 {
                    return;
                }
                w.pen(pen, meta.function);
                if pen > 0 {
                    w.outline(chain, pen, meta);
                }
                if d.solid {
                    let mut area = PolySet::new();
                    area.push(flat(chain));
                    area.fracture();
                    if margin < 0 {
                        area.inflate(margin / 2, Corners::RoundAll, error);
                    }
                    for p in &area.polygons {
                        if chain.arc_count() > 0 {
                            w.region(&with_arcs(&p.outline, chain), meta);
                        } else {
                            w.region(Path::closed(&p.outline), meta);
                        }
                    }
                }
            }
            Form::Box { bounds, radius, .. } => {
                let (bounds, radius) = match margin {
                    0.. => (*bounds, *radius),
                    _ => (inset(*bounds, -margin), (*radius + margin).max(0)),
                };
                let Some(outline) = Rounded::new(bounds, radius) else { return };
                let path = Path::new(&outline.points, &outline.arcs);
                self.outline_and_area(path, pen, d.solid, meta);
            }
            Form::Ellipse(e) => {
                let points = e.points(error);
                if e.part.is_some() {
                    w.outline(Path::open(&points), pen, meta);
                } else {
                    self.outline_and_area(Path::closed(&points), pen, d.solid, meta);
                }
            }
        }
    }

    fn outline_and_area(&mut self, path: Path, pen: Nm, solid: bool, meta: &Meta) {
        if pen != 0 || !solid {
            self.writer.outline(path, pen, meta);
        }
        if solid {
            self.writer.region(path, meta);
        }
    }

    fn dashed_line(&mut self, form: &Form, d: &Drawing, pen: Nm, meta: &Meta) {
        for track in self.dash_tracks(form, d.ends, pen) {
            dashes(&track, d.style, d.width, |a, b| self.writer.segment(a, b, pen, meta));
        }
    }

    pub fn dash_tracks(&self, form: &Form, ends: &Ends, pen: Nm) -> Vec<Track> {
        let closed = |points: &[Pt]| {
            let edge = |i| Track::Line(points[i], points[(i + 1) % points.len()]);
            (0..points.len()).map(edge).collect()
        };
        let error = self.shared.max_error;
        match form {
            Form::Line(a, b) => {
                let line = shorten_line(*a, *b, ends, pen);
                line.map(|(a, b)| Track::Line(a, b)).into_iter().collect()
            }
            Form::Circle { center, radius } => {
                let start = *center + pt(*radius, 0);
                let radius = *radius as f64;
                vec![Track::Arc { center: *center, start, end: start, radius }]
            }
            Form::Arc(r) => arc_track(r, ends, pen).into_iter().collect(),
            Form::Curve(c) => {
                let Some(short) = shorten_curve(*c, ends, pen) else { return Vec::new() };
                let place = if short == *c { Vec2::round } else { cut };
                let points = ecad_poly::bezier(short, error);
                vec![Track::Chain(points.into_iter().map(place).collect())]
            }
            Form::Box { corners, radius: 0, .. } => closed(corners),
            Form::Box { bounds, radius, .. } => {
                let Some(outline) = Rounded::new(*bounds, *radius) else { return Vec::new() };
                let mut arcs = outline.arcs.iter().peekable();
                let n = outline.points.len();
                (0..n)
                    .map(|i| {
                        let (start, end) = (outline.points[i], outline.points[(i + 1) % n]);
                        let Some(&(_, mid)) = arcs.next_if(|a| a.0 as usize == i) else {
                            return Track::Line(start, end);
                        };
                        let center = ecad_poly::arc_center(start, mid, end);
                        Track::Arc { center, start, end, radius: *radius as f64 }
                    })
                    .collect()
            }
            Form::Polygon(chain) => closed(&flat(chain)),
            Form::Ellipse(e) => vec![Track::Ellipse {
                center: e.center,
                major: e.major,
                minor: e.minor,
                rotation: e.rotation,
                part: e.part,
            }],
        }
    }

    /// Draws the figures at both ends of a line.
    fn line_ends(&mut self, form: &Form, ends: &Ends, pen: Nm, meta: &Meta) {
        let tips = match form {
            Form::Line(a, b) => {
                let along = angle::of((*b - *a).vec());
                [(*a, along + 180.0), (*b, along)]
            }
            Form::Arc(r) => {
                let to = r.from + r.sweep;
                [(r.arc.start, r.from - 90.0), (r.arc.end, to + 90.0)]
            }
            Form::Curve(c) => {
                let [a, b] = curve_directions(*c, ends, pen);
                [(c[0].round(), a), (c[3].round(), b)]
            }
            Form::Ellipse(e) => {
                let Some((from, to)) = e.part else { return };
                let points = e.points(self.shared.max_error);
                let (sin, cos) = e.rotation.to_radians().sin_cos();
                let out = |a: f64, sign: f64| {
                    let (s, c) = a.to_radians().sin_cos();
                    let (dx, dy) = (-(e.major as f64) * s * sign, e.minor as f64 * c * sign);
                    angle::of(Vec2::new(dx * cos - dy * sin, dx * sin + dy * cos))
                };
                [(points[0], out(from, -1.0)), (points[points.len() - 1], out(to, 1.0))]
            }
            Form::Polygon(_) | Form::Box { .. } | Form::Circle { .. } => return,
        };
        for (end, (tip, direction)) in ends.iter().zip(tips) {
            let Some(end) = end else { continue };
            let points = figure(end, tip, direction, pen);
            if end.shape == EndShape::OpenArrow {
                let width = if end.pen > 0 { end.pen } else { pen };
                self.writer.outline(Path::open(&points), width, meta);
                continue;
            }
            self.writer.area(Path::closed(&points), meta);
            if end.pen > 0 {
                self.writer.outline(Path::closed(&points), end.pen, meta);
            }
        }
    }
}

fn arc_track(r: &Round, ends: &Ends, pen: Nm) -> Option<Track> {
    let radius = r.radius as f64;
    let (from, sweep) = shorten_arc(r.from, r.sweep, radius, ends, pen)?;
    let turned = |p: Pt, a: f64| angle::rotated(p - r.center, -a) + r.center;
    let start = turned(r.arc.start, from - r.from);
    let end = turned(start, sweep);
    Some(Track::Arc { center: r.center, start, end, radius })
}
