//! What a track leads to, as a teardrop sees it.

use ecad_board::{Footprint, Layer, Pad, PadCopper, PadShape, PadStack, Track, Via};
use ecad_geom::{Arc, Nm, Pt, round};
use ecad_poly::{Fit, PolySet, Segment, angle, length, pad_circle};
use ecad_rules::Item;
use ecad_shape::ArcLine;
use ecad_shape::item::hole;
use ecad_shape::polygon::Curves;

/// A pad, a via, or a wider track that goes on at a point.
#[derive(Clone)]
pub(crate) struct Aim<'a> {
    pub item: Item<'a>,
    pub center: Pt,
    /// The smaller one of its sizes on the layer.
    pub width: Nm,
    /// Its copper on the layer. Curves are made of lines that lie inside.
    pub outline: PolySet,
    pub pad: Option<PadAim<'a>>,
}

/// What matters only for pads.
#[derive(Clone)]
pub(crate) struct PadAim<'a> {
    pub pad: &'a Pad,
    pub copper: &'a PadCopper,
    pub is_on_layer: bool,
    /// No part of it is further from its middle.
    pub reach: Nm,
    /// Its true copper on the layer, which may lie beside its middle.
    own: PolySet,
    /// Its copper on other layers, if that differs.
    others: Vec<PolySet>,
}

impl<'a> Aim<'a> {
    pub fn pad(f: &'a Footprint, pad: &'a Pad, layer: Layer, max_error: Nm) -> Aim<'a> {
        let copper = pad.stack.on(layer);
        let all: Vec<&PadCopper> = match &pad.stack {
            PadStack::Same(c) => vec![c],
            PadStack::FrontInnerBack { front, inner, back } => vec![front, inner, back],
            PadStack::Custom(all) => all.iter().map(|(_, c)| c).collect(),
        };
        let outline = |c: &PadCopper, fit| Curves { max_error, fit }.pad(pad, c, 0);
        let far = |c: &PadCopper| outline(c, Fit::Outside).rings().flatten().map(|&p| length(p - pad.position)).max();
        let drill = pad.drill.map_or(0, |d| round(d.size.x.max(d.size.y) as f64 / 2.0));
        let reach = all.iter().filter_map(|c| far(c)).max().unwrap_or(0).max(drill);
        let others = all.iter().filter(|&&c| !std::ptr::eq(c, copper)).map(|c| outline(c, Fit::Inside)).collect();
        let own = outline(copper, Fit::Inside);
        let is_on_layer = pad.layers.contains(layer);
        let width = copper.size.x.min(copper.size.y);
        let outline = if is_round(copper) { circle(pad.position, width, max_error) } else { own.clone() };
        let info = PadAim { pad, copper, is_on_layer, reach, own, others };
        Aim { item: Item::Pad(f, pad), center: pad.position, width, outline, pad: Some(info) }
    }

    pub fn via(v: &'a Via, layer: Layer, max_error: Nm) -> Aim<'a> {
        Aim::circle(Item::Via(v), v.position, v.size_on(layer), max_error)
    }

    pub fn track(t: &'a Track, end: Pt, max_error: Nm) -> Aim<'a> {
        Aim::circle(Item::Track(t), end, t.width, max_error)
    }

    fn circle(item: Item<'a>, center: Pt, width: Nm, max_error: Nm) -> Aim<'a> {
        Aim { item, center, width, outline: circle(center, width, max_error), pad: None }
    }

    pub fn is_round(&self) -> bool {
        self.pad.as_ref().is_none_or(|p| is_round(p.copper))
    }

    /// Whether a point is on it, on any layer.
    pub fn holds(&self, p: Pt) -> bool {
        match (self.item, &self.pad) {
            (_, Some(pad)) => {
                let mut copper = std::iter::once(&pad.own).chain(&pad.others);
                pad.is_near(p) && (copper.any(|o| o.contains(p)) || self.is_in_hole(p))
            }
            (Item::Via(v), _) => distance_sq(p, v.position) <= ((v.largest_size() / 2) as i64).pow(2),
            (Item::Track(t), _) => holds(t, p),
            _ => false,
        }
    }

    fn is_in_hole(&self, p: Pt) -> bool {
        hole(self.item).is_some_and(|(line, width)| {
            let (d, half) = (line.distance_sq_to(p), (width as i64 + 1) / 2);
            d == 0 || d < half * half
        })
    }
}

impl PadAim<'_> {
    fn is_near(&self, p: Pt) -> bool {
        distance_sq(p, self.pad.position) <= (self.reach as i64).pow(2)
    }

    /// Whether a point is on its copper on the layer.
    pub fn holds_on_layer(&self, p: Pt) -> bool {
        self.is_on_layer && self.is_near(p) && self.own.contains(p)
    }
}

/// Whether the copper is a circle around the pad's middle, or meant to be one.
fn is_round(c: &PadCopper) -> bool {
    match c.shape {
        PadShape::Circle => true,
        PadShape::Oval => c.size.x == c.size.y,
        _ => false,
    }
}

fn circle(center: Pt, width: Nm, max_error: Nm) -> PolySet {
    pad_circle(center, width / 2, max_error, Fit::Inside).into()
}

pub(crate) fn distance_sq(a: Pt, b: Pt) -> i64 {
    let (dx, dy) = (a.x as i64 - b.x as i64, a.y as i64 - b.y as i64);
    dx * dx + dy * dy
}

/// The distance with its fraction.
pub(crate) fn distance(a: Pt, b: Pt) -> f64 {
    norm((b.x - a.x) as f64, (b.y - a.y) as f64)
}

/// The length of a vector, with KiCad's shortcuts.
pub(crate) fn norm(x: f64, y: f64) -> f64 {
    match (x.abs(), y.abs()) {
        (x, y) if x == y => x * std::f64::consts::SQRT_2,
        (x, 0.0) => x,
        (0.0, y) => y,
        _ => x.hypot(y),
    }
}

/// Whether a point is on a track.
pub(crate) fn holds(t: &Track, p: Pt) -> bool {
    let Some(arc) = t.arc() else {
        let (a, b, reach) = (t.start, t.end, t.width / 2);
        let outside = |p: Nm, a: Nm, b: Nm| a.min(b) - p > reach || p - a.max(b) > reach;
        let between = |p: Nm, a: Nm, b: Nm| p > a.min(b) && p < a.max(b);
        return match () {
            _ if outside(p.y, a.y, b.y) || outside(p.x, a.x, b.x) => false,
            _ if a.x == b.x && between(p.y, a.y, b.y) => (a.x - p.x).abs() <= reach,
            _ if a.y == b.y && between(p.x, a.x, b.x) => (a.y - p.y).abs() <= reach,
            _ => Segment { a, b }.distance_sq_to(p) < (reach as i64 + 1).pow(2),
        };
    };
    let reach = t.width as f64 / 2.0;
    if distance(t.start, p) <= reach || distance(t.end, p) <= reach {
        return true;
    }
    let line = ArcLine::new(arc, t.width);
    if (length(p - line.center) as f64 - line.radius).abs() > reach {
        return false;
    }
    let [at, start] = [p, t.start].map(|p| angle::of(p.vec() - line.center.vec()));
    let from_start = angle::normalized(at - angle::normalized(start));
    let turn = turn(&line);
    if turn < 0.0 { from_start >= 360.0 + turn } else { from_start <= turn }
}

/// How far a curved track turns, by way of its middle point. That is less than its sweep if the
/// middle point lies beyond an end, which only broken files have.
fn turn(line: &ArcLine) -> f64 {
    let Arc { start, mid, end } = line.arc;
    let [start, mid, end] = [start, mid, end].map(|p| angle::of(p.vec() - line.center.vec()));
    let half = |a: f64| match angle::normalized(a) {
        a if a > 180.0 => a - 360.0,
        a => a,
    };
    half(mid - start) + half(end - mid)
}

/// The length of a track. It has no fraction, except for curved ones.
pub(crate) fn track_length(t: &Track) -> f64 {
    match t.arc().map(|a| ArcLine::new(a, 0)) {
        Some(arc) => arc.radius * turn(&arc).abs().to_radians(),
        None => distance(t.start, t.end),
    }
}
