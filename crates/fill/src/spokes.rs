//! Spokes that join a pad to the zone around it, across a gap that keeps the heat in the pad.

use crate::plot::Plot;
use crate::site::Site;
use ecad_board::{Layer, Pad, PadCopper, PadShape, Pour};
use ecad_geom::{Angle, Nm, Pt, pt, round};
use ecad_poly::angle::{cos, rotated, sin};
use ecad_poly::{PolySet, Ring, Segment, edges, length, resized, ring_contains};
use ecad_rules::{Item, Kind};
use ecad_sexpr::NodeId;
use ecad_shape::{Tree, crossing};

/// The point of a spoke that must lie in the copper of the zone.
pub(crate) const TIP: usize = 3;

/// Until this version of the file format, round anchors of custom pads had upright spokes.
const UPRIGHT_ANCHORS: u32 = 20211014;

/// A spoke from `side` left and right of `center` to a square end.
fn spoke(center: Pt, side: Pt, left: Pt, tip: Pt, right: Pt) -> Ring {
    vec![center + side, center - side, left, tip, right]
}

fn across(v: Pt) -> Pt {
    pt(-v.y, v.x)
}

/// Where a line crosses an outline, the nearest to its start first.
fn crossings(ring: &[Pt], line: &Segment) -> Vec<Pt> {
    let mut found: Vec<Pt> = edges(ring).filter_map(|e| crossing(&e, line)).collect();
    found.sort_by_key(|&p| length(p - line.a));
    found
}

impl<'a> Site<'a> {
    /// The spokes for these pads and vias. Whether they reach the zone is not known yet.
    pub fn spokes(&self, plot: &Plot<'a>, layer: Layer, items: &[Item<'a>]) -> Vec<Ring> {
        let zone = plot.zone;
        let hatch = if let Pour::Hatch(h) = &zone.pour { Some(h.line_width) } else { None };
        let overlap = hatch.unwrap_or(zone.min_thickness) / 2;
        let near = plot.bounds.grown(self.worst_clearance.max(zone.clearance));
        let mut out = Vec::new();
        for &item in items {
            if !item.layers(self.board).contains(layer) {
                continue;
            }
            let gap = self.relief_gap(plot, item, layer) + self.max_error;
            let Some(width) = self.spoke_width(plot, item, layer) else { continue };
            let place = self.place(item);
            if !place.grown(gap).touches(&near) {
                continue;
            }
            match item {
                Item::Pad(f, p) => {
                    let copper = p.stack.on(layer);
                    let own = self.own_spokes(p, layer);
                    let center = ecad_shape::item::pad_center(p, copper);
                    if !own.is_empty() {
                        out.extend(self.drawn_spokes(plot, p, copper, gap, width, &own));
                        continue;
                    }
                    // KiCad moves a copy of the pad here, and rounds its place in the footprint.
                    let position = f.transform.apply(f.transform.invert(pt(0, 0)));
                    let upright = Pad { position, angle: Angle::ZERO, ..p.clone() };
                    let copper = PadCopper { offset: pt(0, 0), ..copper.clone() };
                    let around = self.pad_area(&upright, &copper, gap);
                    let is_round = is_round(&copper);
                    let spokes = cross(&around, is_round, self.spoke_angle(p, layer), width, overlap);
                    out.extend(spokes.into_iter().map(|s| {
                        s.into_iter().map(|q| rotated(q, p.angle.0) + center).collect::<Ring>()
                    }));
                }
                Item::Via(v) => {
                    let around = self.curves().circle(pt(0, 0), v.size_on(layer) / 2 + gap);
                    let spokes = cross(&around, true, 0.0, width, overlap);
                    out.extend(spokes.into_iter().map(|s| s.into_iter().map(|q| q + v.position).collect::<Ring>()));
                }
                _ => {}
            }
        }
        out
    }

    /// `None` if the spokes would be thinner than the zone allows.
    pub fn spoke_width(&self, plot: &Plot<'a>, item: Item<'a>, layer: Layer) -> Option<Nm> {
        let ruled = self.check.eval(Kind::ThermalSpokeWidth, item, Some(plot.item), Some(layer));
        let range = ruled.map(|l| l.range).unwrap_or_default();
        let least = range.min.unwrap_or(0);
        let wish = range.opt.unwrap_or(least);
        let within = wish.max(least).min(range.max.unwrap_or(Nm::MAX).max(least));
        self.at_most_as_wide(plot, item, layer, if matches!(item, Item::Pad(..)) { within } else { wish })
    }

    /// The width of the ring that spokes end on in a hatched zone.
    pub fn ring_width(&self, plot: &Plot<'a>, item: Item<'a>, layer: Layer) -> Option<Nm> {
        let ruled = self.check.eval(Kind::ThermalSpokeWidth, item, Some(plot.item), Some(layer));
        let range = ruled.map(|l| l.range).unwrap_or_default();
        self.at_most_as_wide(plot, item, layer, range.opt.or(range.min).unwrap_or(0))
    }

    fn at_most_as_wide(&self, plot: &Plot<'a>, item: Item<'a>, layer: Layer, width: Nm) -> Option<Nm> {
        let size = match item {
            Item::Pad(_, p) => p.stack.on(layer).size,
            Item::Via(v) => pt(v.size_on(layer), v.size_on(layer)),
            _ => return None,
        };
        let width = width.min(size.x).min(size.y);
        (width >= plot.zone.min_thickness).then_some(width)
    }

    /// The direction of the first spoke.
    fn spoke_angle(&self, p: &Pad, layer: Layer) -> f64 {
        let doc = &self.board.doc;
        let node = self.copper_node(p, layer);
        let given = node.and_then(|n| doc.find(n, "thermal_bridge_angle"));
        if let Some(angle) = given.and_then(|a| doc.raw(doc.arg(a, 0)?).parse().ok()) {
            return angle;
        }
        match p.stack.on(layer).shape {
            PadShape::Circle => 45.0,
            PadShape::Custom { round_anchor: true, .. } => {
                let is_old = self.board.version <= UPRIGHT_ANCHORS && node == Some(p.node);
                if is_old { 90.0 } else { 45.0 }
            }
            _ => 90.0,
        }
    }

    /// The part of the file that describes a pad's copper on a layer.
    fn copper_node(&self, p: &Pad, layer: Layer) -> Option<NodeId> {
        let doc = &self.board.doc;
        if layer == Layer::F_CU {
            return Some(p.node);
        }
        let Some(stack) = doc.find(p.node, "padstack") else { return Some(p.node) };
        let is_layer = |name: &str| name == layer.name() || name == "Inner" && !layer.is_outer_copper();
        doc.find_all(stack, "layer").find(|&n| doc.arg(n, 0).is_some_and(|a| is_layer(&doc.text(a))))
    }

    /// The spokes that are drawn in a custom pad.
    fn own_spokes(&self, p: &Pad, layer: Layer) -> Vec<Segment> {
        let doc = &self.board.doc;
        if !matches!(p.stack.on(layer).shape, PadShape::Custom { .. }) {
            return Vec::new();
        }
        let Some(parts) = self.copper_node(p, layer).and_then(|n| doc.find(n, "primitives")) else {
            return Vec::new();
        };
        let point = |n: NodeId, name| {
            let at = doc.find(n, name)?;
            let number = |i| ecad_geom::parse_mm(doc.raw(doc.arg(at, i)?));
            Some(pt(number(0)?, number(1)?))
        };
        let lines = doc.find_all(parts, "gr_vector");
        lines.filter_map(|n| Some(Segment { a: point(n, "start")?, b: point(n, "end")? })).collect()
    }

    fn drawn_spokes(
        &self,
        plot: &Plot,
        p: &Pad,
        copper: &PadCopper,
        gap: Nm,
        width: Nm,
        lines: &[Segment],
    ) -> Vec<Ring> {
        let center = ecad_shape::item::pad_center(p, copper);
        let around = self.curves().pad(p, copper, gap);
        let own = self.curves().pad(p, copper, 0);
        let (Some(around), Some(edge)) = (around.polygons.first(), own.polygons.first()) else { return Vec::new() };
        let trim = |s: Segment| {
            let end = *crossings(&around.outline, &s).first()?;
            (!crossings(&edge.outline, &s).is_empty()).then_some(Segment { a: s.a, b: end })
        };
        let spoke = |line: &Segment| {
            let [mut a, mut b] = [line.a, line.b].map(|q| rotated(q, p.angle.0) + center);
            if !own.contains(a) {
                if !own.contains(b) {
                    return None;
                }
                (a, b) = (b, a);
            }
            let middle = trim(Segment { a, b })?;
            let along = resized(middle.b - middle.a, width / 2);
            let side = resized(across(along), width / 2);
            let left = trim(Segment { a: middle.a - along - side, b: middle.b + along - side })?;
            let right = trim(Segment { a: middle.a - along + side, b: middle.b + along + side })?;
            let further = resized(along, plot.zone.min_thickness);
            Some(spoke(middle.a, side, left.b + further, middle.b + further, right.b + further))
        };
        lines.iter().filter_map(spoke).collect()
    }
}

pub(crate) fn is_round(copper: &PadCopper) -> bool {
    match copper.shape {
        PadShape::Circle => true,
        PadShape::Oval => copper.size.x == copper.size.y,
        _ => false,
    }
}

/// Four spokes from the middle of an outline to a bit outside of it.
fn cross(around: &PolySet, is_round: bool, first: f64, width: Nm, overlap: Nm) -> Vec<Ring> {
    // KiCad's circles end where they began. Lines cross this edge of no length more easily.
    let ends = around.polygons.iter().filter(|_| is_round).map(|p| Segment { a: p.outline[0], b: p.outline[0] });
    let all: Vec<Segment> = around.polygons.iter().flat_map(|p| edges(&p.outline)).chain(ends).collect();
    let r = around.bounds();
    let size = r.max - r.min;
    let center = pt(r.min.x + size.x / 2, r.min.y + size.y / 2);
    let reach = size.x.max(size.y) as f64;
    let turns = [0.0, 90.0, 180.0, 270.0];
    let spoke = |turn: f64| {
        let ray = pt(round(reach * cos(turn + first)), round(reach * sin(turn + first)));
        let line = Segment { a: center, b: center + ray };
        let ends = all.iter().filter_map(|e| crossing(e, &line));
        let far = ends.map(|p| length(p - center)).max().filter(|&l| l > 0)?;
        let end = resized(ray, far + overlap);
        let side = resized(across(end), width / 2);
        Some(spoke(center, side, center + end - side, center + end, center + end + side))
    };
    turns.into_iter().filter_map(spoke).collect()
}

/// Whether each spoke ends on the end of another one that ends on it.
pub(crate) fn meet(spokes: &[Ring]) -> impl Fn(usize) -> bool {
    let boxes: Vec<_> = spokes.iter().map(|s| ecad_geom::Rect::of(s.iter().copied())).collect();
    let tree = Tree::new(&boxes);
    move |i| {
        let tip = spokes[i][TIP];
        let near = tree.find(&ecad_geom::Rect::of([tip]));
        near.into_iter().any(|k| {
            k != i && ring_contains(&spokes[k], tip) && ring_contains(&spokes[i], spokes[k][TIP])
        })
    }
}
