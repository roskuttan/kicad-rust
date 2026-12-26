//! The shape that a board has, and putting another one in its place.

use crate::form::{Corner, Form};
use crate::path::{CURVES, Path};
use ecad_board::{Board, Edit, EditError, Footprint, Geometry, Layer, Shape};
use ecad_geom::{Angle, MM, Nm, Pt, Rect, pt, round};
use ecad_poly::{PolySet, Ring, edges, ring_area, ring_contains};
use ecad_sexpr::NodeId;
use ecad_shape::closed::{board_area, courtyard};
use std::f64::consts::PI;

/// Drawings this near to an edge belong to it.
const NEAR: Nm = 20_000;
/// A shape is another one if its area is off by more than this along its edge.
const OFF: f64 = 0.012;
/// Boards are this many times as large as their parts, which leaves room for tracks.
const ROOM: f64 = 1.6;

/// The edge of a board as it is drawn now.
#[derive(Clone, Debug)]
pub struct Found {
    /// `None` if it is one of its own.
    pub form: Option<Form>,
    pub bounds: Rect,
    /// The drawings that make it up, with those of the hole in a ring.
    pub edge: Vec<NodeId>,
}

impl Found {
    pub fn center(&self) -> Pt {
        middle(&self.bounds)
    }
}

pub(crate) fn middle(r: &Rect) -> Pt {
    pt(r.min.x / 2 + r.max.x / 2, r.min.y / 2 + r.max.y / 2)
}

fn mm(v: Nm) -> f64 {
    f64::from(v) / f64::from(MM)
}

/// To a micrometre, as nobody chose anything finer.
fn tidy(v: f64) -> Nm {
    round((v * 1000.0).round() * f64::from(MM / 1000))
}

/// Points on a drawing that say where it is.
fn points(g: &Geometry) -> Vec<Pt> {
    match g {
        Geometry::Line(a, b) => vec![*a, *b],
        Geometry::Arc(a) => vec![a.start, a.mid, a.end],
        Geometry::Circle { center, radius: r } => {
            vec![*center + pt(*r, 0), *center - pt(*r, 0), *center + pt(0, *r), *center - pt(0, *r)]
        }
        Geometry::Rect { a, b, angle, .. } => {
            let half = |v: Nm, w: Nm| v / 2 + w / 2;
            let sides = [
                pt(half(a.x, b.x), a.y),
                pt(half(a.x, b.x), b.y),
                pt(a.x, half(a.y, b.y)),
                pt(b.x, half(a.y, b.y)),
            ];
            sides.map(|p| (p - *a).rotated(*angle) + *a).to_vec()
        }
        Geometry::Polygon(chain) => chain.flat(f64::from(CURVES)),
        Geometry::Bezier(p) => vec![p[0], p[3]],
        Geometry::Ellipse { center, major, minor, rotation, .. } => {
            let axis = |x: Nm, y: Nm| *center + pt(x, y).rotated(Angle(-rotation.0));
            vec![axis(*major, 0), axis(-*major, 0), axis(0, *minor), axis(0, -*minor)]
        }
    }
}

fn is_on(ring: &[Pt], p: Pt) -> bool {
    let near = i64::from(NEAR) * i64::from(NEAR);
    edges(ring).any(|e| e.distance_sq_to(p) <= near)
}

fn on_edge(board: &Board) -> impl Iterator<Item = &Shape> {
    board.shapes.iter().filter(|s| s.layers.contains(Layer::EDGE))
}

/// Whether two areas are the same but for what curves may be off.
fn is_same(ring: &Ring, form: &Form, center: Pt) -> bool {
    let Some(path) = form.paths(center).into_iter().next() else { return false };
    let own = path.ring();
    let around: f64 = edges(&own).map(|e| mm_f(e.a.distance(e.b))).sum();
    let mut off = PolySet::from(own);
    off.xor(&PolySet::from(ring.clone()));
    let off = off.area().abs() / f64::from(MM) / f64::from(MM);
    off <= around * OFF
}

fn mm_f(v: f64) -> f64 {
    v / f64::from(MM)
}

/// Where an upright edge lies that is not one of the two at the sides.
fn between(ring: &Ring, r: &Rect, is_x: bool) -> Option<Nm> {
    let of = |p: Pt| if is_x { (p.x, p.y) } else { (p.y, p.x) };
    let (min, max) = (of(r.min).0, of(r.max).0);
    let upright = edges(ring).filter_map(|e| {
        let (a, b) = (of(e.a), of(e.b));
        let is_inside = a.0 - min > NEAR && max - a.0 > NEAR;
        ((a.0 - b.0).abs() <= 1000 && is_inside).then_some(((a.1 - b.1).abs(), a.0))
    });
    upright.max().map(|e| e.1)
}

pub(crate) fn form_of(ring: &Ring, hole: Option<&Ring>) -> Option<Form> {
    let r = Rect::of(ring.iter().copied());
    let center = middle(&r);
    let (w, h) = (r.max.x - r.min.x, r.max.y - r.min.y);
    let (width, height) = (tidy(mm(w)), tidy(mm(h)));
    let area = ring_area(ring).abs() / f64::from(MM) / f64::from(MM);
    if (w - h).abs() <= NEAR {
        // The corners of the polygon are on the circle or a little outside.
        let circle = Form::Circle { diameter: tidy((area * 4.0 / PI).sqrt()) };
        if is_same(ring, &circle, center) {
            let Form::Circle { diameter } = circle else { return None };
            let diameter = if (diameter - width).abs() <= NEAR { snapped(diameter) } else { diameter };
            return Some(match hole {
                Some(own) => {
                    let area = ring_area(own).abs() / f64::from(MM) / f64::from(MM);
                    Form::Ring { diameter, hole: snapped(tidy((area * 4.0 / PI).sqrt())) }
                }
                None => Form::Circle { diameter },
            });
        }
    }
    // Rounded corners take as much away from a rectangle as from an L.
    let radius = |missing: f64| {
        let r = (missing.max(0.0) / (4.0 - PI)).sqrt();
        if r < 0.05 { 0 } else { snapped(tidy(r)) }
    };
    let missing = mm(width) * mm(height) - area;
    let form = Form::Rectangle { width, height, radius: radius(missing) };
    if form.checked().is_ok() && is_same(ring, &form, center) {
        return Some(form);
    }
    let (x, y) = (between(ring, &r, true)?, between(ring, &r, false)?);
    let forms = Corner::ALL.into_iter().filter_map(|corner| {
        let is_right = matches!(corner, Corner::TopRight | Corner::BottomRight);
        let is_top = matches!(corner, Corner::TopRight | Corner::TopLeft);
        let cut = [
            tidy(mm(if is_right { r.max.x - x } else { x - r.min.x })),
            tidy(mm(if is_top { y - r.min.y } else { r.max.y - y })),
        ];
        let radius = radius(missing - mm(cut[0]) * mm(cut[1]));
        Form::Ell { width, height, cut, radius, corner }.checked().ok()
    });
    forms.into_iter().find(|f| is_same(ring, f, center))
}

/// What was worked out from an area is a little off: takes the round number that is meant.
fn snapped(v: Nm) -> Nm {
    let step = MM / 20;
    let near = (f64::from(v) / f64::from(step)).round() as Nm * step;
    if (near - v).abs() <= MM / 100 { near } else { v }
}

/// The shape of a board. `None` if nothing is drawn on the layer for its edge.
pub fn find(board: &Board) -> Option<Found> {
    on_edge(board).next()?;
    let closed = board_area(board, CURVES);
    let largest = closed.area.polygons.iter().max_by(|a, b| a.area().abs().total_cmp(&b.area().abs()));
    let Some(polygon) = largest.filter(|_| closed.is_good) else {
        // It is not closed yet. Holes are, by themselves.
        let is_loose = |s: &&Shape| {
            !matches!(s.geometry, Geometry::Circle { .. } | Geometry::Polygon(_))
        };
        let edge: Vec<NodeId> = on_edge(board).filter(is_loose).map(|s| s.node).collect();
        let bounds = Rect::of(on_edge(board).flat_map(|s| points(&s.geometry)));
        return Some(Found { form: None, bounds, edge });
    };
    let bounds = Rect::of(polygon.outline.iter().copied());
    let center = middle(&bounds);
    let is_central = |h: &&Ring| {
        let r = Rect::of(h.iter().copied());
        let (w, h2) = r.size();
        let area = ring_area(h).abs() / (w as f64 * h2 as f64);
        middle(&r).distance(center) < f64::from(NEAR) && (w - h2).abs() < i64::from(NEAR)
            && (area - PI / 4.0).abs() < 0.01
    };
    let hole = polygon.holes.iter().find(is_central);
    let form = form_of(&polygon.outline, hole);
    let own_hole = hole.filter(|_| matches!(form, Some(Form::Ring { .. })));
    let is_part = |s: &&Shape| {
        let all = points(&s.geometry);
        let lies = |ring: &Ring| !all.is_empty() && all.iter().all(|p| is_on(ring, *p));
        lies(&polygon.outline) || own_hole.is_some_and(lies)
    };
    let parts: Vec<&Shape> = on_edge(board).filter(is_part).collect();
    let edge = parts.iter().map(|s| s.node).collect();
    let bounds = drawn(bounds, &parts);
    Some(Found { form: form.map(|f| exact(f, &parts)), bounds, edge })
}

/// The bounds as they are in the drawings, as those of a curve made of lines are a little off.
fn drawn(r: Rect, parts: &[&Shape]) -> Rect {
    let own = Rect::of(parts.iter().flat_map(|s| points(&s.geometry)));
    let side = |own: Nm, r: Nm| if (own - r).abs() <= NEAR { own } else { r };
    Rect {
        min: pt(side(own.min.x, r.min.x), side(own.min.y, r.min.y)),
        max: pt(side(own.max.x, r.max.x), side(own.max.y, r.max.y)),
    }
}

/// Round sizes as they are in the drawings, as those from an area are a little off.
fn exact(form: Form, parts: &[&Shape]) -> Form {
    let is_near = |a: Nm, b: Nm| (a - b).abs() <= MM / 10;
    let radii = parts.iter().filter_map(|s| match &s.geometry {
        Geometry::Circle { radius, .. } | Geometry::Rect { radius, .. } => Some(*radius),
        Geometry::Arc(a) => a.circle().map(|c| tidy(c.radius / f64::from(MM))),
        _ => None,
    });
    let radii: Vec<Nm> = radii.collect();
    let twice = |d: Nm| radii.iter().map(|r| 2 * r).find(|r| is_near(*r, d)).unwrap_or(d);
    let once = |r: Nm| radii.iter().copied().find(|o| is_near(*o, r)).unwrap_or(r);
    let exact = match form {
        Form::Circle { diameter } => Form::Circle { diameter: twice(diameter) },
        Form::Ring { diameter, hole } => {
            Form::Ring { diameter: twice(diameter), hole: twice(hole) }
        }
        Form::Rectangle { width, height, radius } => {
            Form::Rectangle { width, height, radius: once(radius) }
        }
        Form::Ell { width, height, cut, radius, corner } => {
            Form::Ell { width, height, cut, radius: once(radius), corner }
        }
    };
    exact.checked().unwrap_or(form)
}

/// Draws new edges in place of the ones there are. Of the holes that were cut into the board,
/// those stay that still lie within it, unless a drawing has them all: `is_all`. Gives the new
/// drawings, and how many old ones are gone and have nothing in their place.
pub fn put(
    e: &mut Edit,
    old: Option<&Found>,
    paths: &[Path],
    is_all: bool,
) -> Result<(Vec<NodeId>, usize), EditError> {
    let mut gone = old.map_or(Vec::new(), |o| o.edge.clone());
    let ring = paths.first().map(Path::ring).unwrap_or_default();
    let holes: Vec<Ring> = paths.iter().skip(1).map(Path::ring).collect();
    let mut count = 0;
    let mut lost = Vec::new();
    for s in on_edge(e.board()).filter(|s| !gone.contains(&s.node)) {
        let at = points(&s.geometry);
        let is_again = holes.iter().any(|h| at.iter().all(|p| is_on(h, *p)));
        let is_in_hole = |p: &Pt| holes.iter().any(|h| ring_contains(h, *p));
        let is_within = at.iter().all(|p| ring_contains(&ring, *p) && !is_in_hole(p));
        if is_again || is_all || !is_within {
            lost.push(s.node);
            count += usize::from(!is_again);
        }
    }
    gone.extend(lost);
    e.delete(&gone)?;
    let mut new = Vec::new();
    for item in paths.iter().flat_map(Path::items) {
        let node = e.add(&item)?;
        // The file may have a name of its own for the layer.
        e.set_layer(node, Layer::EDGE)?;
        new.push(node);
    }
    Ok((new, count))
}

/// How many square millimetres the parts of a board need with their tracks. 0 without parts.
pub fn room(board: &Board) -> f64 {
    let area = |f: &Footprint| {
        let layer = if f.side.is_back() { Layer::B_COURTYARD } else { Layer::F_COURTYARD };
        let own = courtyard(f, layer);
        if own.is_good && !own.area.is_empty() {
            return own.area.area().abs();
        }
        let (w, h) = Rect::of(f.pads.iter().map(|p| p.position)).grown(MM).size();
        if f.pads.is_empty() { 0.0 } else { w as f64 * h as f64 }
    };
    let side = |back: bool| -> f64 {
        board.footprints.iter().filter(|f| f.side.is_back() == back).map(area).sum()
    };
    side(false).max(side(true)) / f64::from(MM) / f64::from(MM) * ROOM
}
