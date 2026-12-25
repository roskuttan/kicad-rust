//! What zones leave free: gaps around pads that spokes join, and distances to everything else.
//!
//! The parts are collected in KiCad's order, because the points of the result depend on it.

use crate::plot::Plot;
use crate::site::Site;
use crate::{EXTRA_CLEARANCE, Fills};
use ecad_board::{Layer, NetId, Pad, PadCopper, PadKind, PadShape, Pour, Unconnected, Via};
use ecad_connect::Joins;
use ecad_geom::{Nm, Pt};
use ecad_poly::{Corners, Fit, PolySet, circle};
use ecad_rules::{Item, Kind, ZoneConnection};
use ecad_shape::polygon::Curves;
use ecad_shape::{Area, closed};
use std::collections::{HashMap, HashSet};

/// The kind of an item, its ends and its net.
type Place = (u8, Pt, Pt, NetId);

/// Collects what items take away. Where items lie on each other and take the same away, only the
/// first one counts.
struct Knockouts {
    set: PolySet,
    /// Where the parts of items start, and how many there are.
    runs: HashMap<Place, Vec<(usize, usize)>>,
}

impl Knockouts {
    fn new() -> Knockouts {
        Knockouts { set: PolySet::new(), runs: HashMap::new() }
    }

    /// Returns where the same parts were added first, or `None` if the item takes nothing away.
    fn add(&mut self, item: Item, parts: PolySet) -> Option<usize> {
        let count = parts.polygons.len();
        if count == 0 {
            return None;
        }
        let key = match item {
            Item::Track(t) => {
                let (a, b) = ((t.start.x, t.start.y), (t.end.x, t.end.y));
                let (a, b) = if b < a { (t.end, t.start) } else { (t.start, t.end) };
                (t.mid.is_some() as u8, a, b, t.net)
            }
            Item::Via(v) => (2, v.position, v.position, v.net),
            Item::Pad(_, p) => (3, p.position, p.position, p.net),
            _ => (4, Pt::default(), Pt::default(), NetId::NONE),
        };
        let runs = self.runs.entry(key).or_default();
        let same = |&&(start, n): &&(usize, usize)| {
            n == count && self.set.polygons[start..start + n] == parts.polygons
        };
        if let Some(&(first, _)) = runs.iter().find(same) {
            return Some(first);
        }
        let first = self.set.polygons.len();
        runs.push((first, count));
        self.set.append(parts);
        Some(first)
    }
}

/// How the pads and vias of a zone's net are joined.
#[derive(Default)]
pub(crate) struct Reliefs<'a> {
    /// By spokes, across a gap.
    pub spoked: Vec<Item<'a>>,
    /// Not at all.
    pub apart: Vec<Item<'a>>,
    /// By solid copper. Only for vias in hatched zones.
    pub solid: Vec<&'a Via>,
}

/// Pads and vias with the same look share their spokes.
#[derive(PartialEq, Eq, Hash)]
struct Look {
    run: Option<usize>,
    position: Pt,
    size: Pt,
    shape: u8,
    angle: u64,
    net: NetId,
}

impl Look {
    /// Custom pads may have spokes of their own.
    fn of(item: Item, layer: Layer, run: Option<usize>) -> Option<Look> {
        match item {
            Item::Pad(_, p) => {
                let copper = p.stack.on(layer);
                let shape = match copper.shape {
                    PadShape::Circle => 0,
                    PadShape::Rect => 1,
                    PadShape::Oval => 2,
                    PadShape::Trapezoid { .. } => 3,
                    PadShape::RoundRect { .. } => 4,
                    PadShape::ChamferedRect { .. } => 5,
                    PadShape::Custom { .. } => return None,
                };
                let mut size = copper.size;
                if shape == 0 {
                    let drill = p.drill.map_or(0, |d| d.size.x);
                    let widest = size.x.max(size.y).max(drill);
                    size = Pt { x: widest, y: widest };
                }
                let angle = p.angle.0.to_bits();
                Some(Look { run, position: p.position, size, shape, angle, net: p.net })
            }
            Item::Via(v) => {
                let widest = v.drill.max(v.size_on(layer));
                let size = Pt { x: widest, y: widest };
                Some(Look { run, position: v.position, size, shape: 6, angle: 0, net: v.net })
            }
            _ => None,
        }
    }
}

impl<'a> Site<'a> {
    pub fn curves(&self) -> Curves {
        Curves { max_error: self.max_error, fit: Fit::Outside }
    }

    /// A pad, grown by `gap`. Some custom pads ask to be kept clear of as if they had no notches.
    pub fn pad_area(&self, p: &Pad, copper: &PadCopper, gap: Nm) -> PolySet {
        let area = self.curves().pad(p, copper, gap);
        if !matches!(copper.shape, PadShape::Custom { .. }) {
            return area;
        }
        let doc = &self.board.doc;
        let option = doc.find(p.node, "options").and_then(|o| doc.find(o, "clearance"));
        if option.and_then(|o| doc.arg(o, 0)).is_some_and(|o| doc.raw(o) == "convexhull") { hull(&area) } else { area }
    }

    fn disc(&self, center: Pt, radius: Nm) -> PolySet {
        circle(center, radius, self.max_error, Fit::Outside).into()
    }

    pub fn hole_area(&self, item: Item, gap: Nm) -> PolySet {
        let hole = ecad_shape::item::hole(item);
        hole.map_or_else(PolySet::new, |(s, width)| self.curves().track(s.a, s.b, width + 2 * gap))
    }

    /// The gap that spokes cross.
    pub fn relief_gap(&self, plot: &Plot<'a>, item: Item<'a>, layer: Layer) -> Nm {
        self.check.eval(Kind::ThermalGap, item, Some(plot.item), Some(layer)).map_or(0, |l| l.min())
    }

    /// Finds out how a zone joins the pads of its net and takes the gaps around them from `fill`.
    pub fn cut_reliefs(&self, plot: &Plot<'a>, layer: Layer, joins: &Joins, fill: &mut PolySet) -> Reliefs<'a> {
        let zone = plot.zone;
        let is_hatched = matches!(zone.pour, Pour::Hatch(_));
        let mut out = Reliefs::default();
        let mut cuts = Knockouts::new();
        let mut looks: HashSet<Look> = HashSet::new();
        let poured = Area::from(fill.clone());
        let near = plot.bounds.grown(self.worst_clearance);
        let is_kept_away = |node| joins.of_hole(node).none.contains(layer);
        for item in self.pads.near(&near) {
            let Item::Pad(f, p) = item else { continue };
            let bare_hole = p.kind == PadKind::Mechanical && p.drill.is_some_and(|d| d.size.x > 0);
            if !p.layers.contains(layer) && !bare_hole {
                continue;
            }
            let is_joined = p.net == zone.net
                && (plot.is_teardrop() || zone.net != NetId::NONE && !is_kept_away(p.node))
                && self.machining().width(p.node, layer) == 0;
            if !is_joined {
                out.apart.push(item);
                continue;
            }
            let mut connection = ZoneConnection::Solid;
            if !plot.is_teardrop() || is_hatched {
                let ruled = self.check.zone_connection(f, p, plot.item, layer).zone_connection;
                connection = ruled.unwrap_or(connection);
            }
            if connection == ZoneConnection::Thermal && !self.can_have_copper(item, layer) {
                connection = ZoneConnection::None;
            }
            let copper = p.stack.on(layer);
            match connection {
                ZoneConnection::Thermal => {
                    let shape = self.outlines.shape_with(item, layer, true);
                    if poured.touches(&shape, 0) {
                        let gap = self.relief_gap(plot, item, layer);
                        let run = cuts.add(item, self.pad_area(p, copper, gap));
                        if Look::of(item, layer, run).is_none_or(|l| looks.insert(l)) {
                            out.spoked.push(item);
                        }
                    }
                }
                ZoneConnection::None if is_hatched => out.apart.push(item),
                ZoneConnection::None => {
                    let least = |kind| {
                        let limit = self.check.eval(kind, item, Some(plot.item), Some(layer));
                        limit.map_or(0, |l| l.min())
                    };
                    let gap = least(Kind::PhysicalClearance).max(zone.clearance);
                    if self.has_copper(item, layer, joins) {
                        cuts.add(item, self.pad_area(p, copper, gap));
                    } else if p.drill.is_some_and(|d| d.size.x > 0) {
                        let gap = least(Kind::PhysicalHoleClearance).max(gap);
                        cuts.add(item, self.hole_area(item, gap));
                    }
                }
                _ => {}
            }
        }
        if is_hatched {
            self.cut_via_reliefs(plot, layer, joins, &mut cuts, &mut looks, &mut out);
        }
        fill.subtract(&cuts.set);
        out
    }

    /// Vias could end up alone in a hole of a hatched zone, so they get spokes too.
    fn cut_via_reliefs(
        &self,
        plot: &Plot<'a>,
        layer: Layer,
        joins: &Joins,
        cuts: &mut Knockouts,
        looks: &mut HashSet<Look>,
        out: &mut Reliefs<'a>,
    ) {
        let near = plot.bounds.grown(self.worst_clearance);
        for item in self.tracks.near(&near) {
            let Item::Via(v) = item else { continue };
            if !v.layers().contains(layer) {
                continue;
            }
            let mut parts = PolySet::new();
            let ends_only = v.unconnected == Unconnected::EndsOnly && layer != v.top && layer != v.bottom;
            let mut is_joined =
                v.net == plot.zone.net && !ends_only && !joins.of_hole(v.node).none.contains(layer);
            if self.machining().width(v.node, layer) > 0 {
                is_joined = false;
                let widest = self.machining().widest(v.node, v.drill);
                parts.append(self.disc(v.position, widest / 2 + plot.zone.clearance));
            }
            let mut is_spoked = false;
            if is_joined {
                let ruled = self.check.eval(Kind::ZoneConnection, item, Some(plot.item), Some(layer));
                match ruled.and_then(|l| l.zone_connection) {
                    Some(ZoneConnection::Thermal) => {
                        let gap = self.relief_gap(plot, item, layer);
                        if gap > 0 {
                            is_spoked = true;
                            parts.append(self.disc(v.position, v.size_on(layer) / 2 + gap));
                        }
                    }
                    Some(ZoneConnection::None) => {}
                    _ => out.solid.push(v),
                }
            }
            let run = cuts.add(item, parts);
            if is_spoked && Look::of(item, layer, run).is_none_or(|l| looks.insert(l)) {
                out.spoked.push(item);
            }
        }
    }

    /// What a zone must keep clear of, other than zones of other nets. `apart` are pads near it
    /// that it does not join.
    pub fn clearances(
        &self,
        plot: &Plot<'a>,
        layer: Layer,
        joins: &Joins,
        apart: &[Item<'a>],
        fills: &Fills,
    ) -> PolySet {
        let mut cuts = Knockouts::new();
        for &item in apart {
            cuts.add(item, self.around_pad(plot, layer, joins, item));
        }
        let near = plot.bounds.grown(self.worst_clearance + EXTRA_CLEARANCE);
        for item in self.tracks.near(&near) {
            let is_there = match item {
                Item::Track(t) => t.layer == layer,
                Item::Via(v) => v.layers().contains(layer),
                _ => false,
            };
            if is_there {
                cuts.add(item, self.around_track(plot, layer, joins, item));
            }
        }
        let mut cuts = cuts.set;
        let mut tied: HashMap<_, Vec<Item<'a>>> = HashMap::new();
        for item in self.drawings.near(&near) {
            let owner = match item {
                Item::Footprint(f) => {
                    let gap = self.gap(Kind::PhysicalClearance, plot, item, layer);
                    if gap >= 0 {
                        let side = if layer.is_outer_copper() { layer } else { f.side };
                        let yard = if side.is_back() { Layer::B_COURTYARD } else { Layer::F_COURTYARD };
                        let mut yard = closed::courtyard(f, yard).area;
                        if gap > 0 {
                            yard.inflate(gap, Corners::RoundAll, self.max_error);
                        }
                        cuts.append(yard);
                    }
                    continue;
                }
                Item::Text(_, t) if t.field.is_some() => None,
                Item::Shape(f, _)
                | Item::Text(f, _)
                | Item::TextBox(f, _)
                | Item::Dimension(f, _)
                | Item::Barcode(f, _) => f,
                _ => None,
            };
            let layers = item.layers(self.board);
            if let Some(f) = owner.filter(|_| layers.contains(layer)) {
                let tied = tied.entry(f.node).or_insert_with(|| {
                    if !f.pads.iter().any(|p| !self.rules.tied_pads(f, p).is_empty()) {
                        return Vec::new();
                    }
                    let own = f.pads.iter().filter(|p| self.is_own_net(plot, p.net));
                    let pads = own.flat_map(|p| [vec![p], self.rules.tied_pads(f, p)].concat());
                    pads.filter(|p| p.layers.contains(layer)).map(|p| Item::Pad(f, p)).collect()
                });
                let shape = || self.outlines.shape(item, layer);
                let touches = |pad: &Item<'a>, shape| {
                    let copper = self.has_copper(*pad, layer, joins);
                    self.outlines.shape_with(*pad, layer, copper).touches(shape, 0)
                };
                if !tied.is_empty() {
                    let shape = shape();
                    if tied.iter().any(|p| touches(p, &shape)) {
                        continue;
                    }
                }
            }
            cuts.append(self.around_drawing(plot, layer, item));
        }
        // Teardrops do not change any more, so they count here and not with the other zones.
        for (i, other) in self.neighbours(plot, layer) {
            if other.is_teardrop() && !other.is_area() {
                self.add_zone_gap(plot, layer, i, fills, &mut cuts);
            }
        }
        cuts.simplify();
        if !plot.is_teardrop() {
            let areas = self.plots.iter().filter(|p| p.forbids_copper() && p.layers.contains(layer));
            let mut areas = areas.filter(|p| p.bounds.touches(&plot.bounds)).peekable();
            if areas.peek().is_some() {
                for area in areas {
                    let mut outline = area.outline.clone();
                    outline.fracture();
                    cuts.append(outline);
                }
                cuts.simplify();
            }
        }
        cuts
    }

    fn around_pad(&self, plot: &Plot<'a>, layer: Layer, joins: &Joins, item: Item<'a>) -> PolySet {
        let Item::Pad(_, p) = item else { return PolySet::new() };
        let mut out = PolySet::new();
        let physical = self.gap(Kind::PhysicalClearance, plot, item, layer);
        let mut gap = physical;
        let has_hole = p.drill.is_some_and(|d| d.size.x > 0);
        let has_copper = self.has_copper(item, layer, joins);
        if has_copper || has_hole && p.kind == PadKind::ThroughHole {
            gap = gap.max(self.gap(Kind::Clearance, plot, item, layer));
        }
        if has_copper && gap >= 0 {
            out.append(self.pad_area(p, p.stack.on(layer), gap + EXTRA_CLEARANCE));
        }
        if has_hole {
            if p.kind == PadKind::Mechanical {
                gap = physical;
            }
            for kind in [Kind::PhysicalHoleClearance, Kind::HoleClearance] {
                gap = gap.max(self.gap(kind, plot, item, layer));
            }
            if gap >= 0 {
                out.append(self.hole_area(item, gap + EXTRA_CLEARANCE));
            }
        }
        if self.machining().width(p.node, layer) > 0 {
            let widest = self.machining().widest(p.node, p.drill.map_or(0, |d| d.size.x));
            if widest > 0 {
                out.append(self.disc(p.position, widest / 2 + gap.max(0) + EXTRA_CLEARANCE));
            }
        }
        out
    }

    fn around_track(&self, plot: &Plot<'a>, layer: Layer, joins: &Joins, item: Item<'a>) -> PolySet {
        let mut gap = self.gap(Kind::PhysicalClearance, plot, item, layer);
        let clearance = || self.gap(Kind::Clearance, plot, item, layer);
        let curves = self.curves();
        let v = match item {
            Item::Track(t) => {
                if !self.is_own_net(plot, t.net) {
                    gap = gap.max(clearance());
                }
                if gap < 0 {
                    return PolySet::new();
                }
                let width = t.width + 2 * (gap + EXTRA_CLEARANCE);
                return t.arc().map_or_else(|| curves.track(t.start, t.end, width), |a| curves.arc(&a, width));
            }
            Item::Via(v) => v,
            _ => return PolySet::new(),
        };
        let mut out = PolySet::new();
        let is_own = self.is_own_net(plot, v.net) && !joins.of_hole(v.node).none.contains(layer);
        if !is_own {
            gap = gap.max(clearance());
        }
        if gap > 0 && self.has_copper(item, layer, joins) {
            out.append(self.disc(v.position, v.size_on(layer) / 2 + gap + EXTRA_CLEARANCE));
        }
        gap = gap.max(self.gap(Kind::PhysicalHoleClearance, plot, item, layer));
        if !is_own {
            gap = gap.max(self.gap(Kind::HoleClearance, plot, item, layer));
        }
        if gap >= 0 {
            out.append(self.disc(v.position, v.drill / 2 + gap + EXTRA_CLEARANCE));
        }
        if self.machining().width(v.node, layer) > 0 {
            let widest = self.machining().widest(v.node, v.drill);
            out.append(self.disc(v.position, widest / 2 + gap.max(0) + EXTRA_CLEARANCE));
        }
        out
    }

    fn around_drawing(&self, plot: &Plot<'a>, layer: Layer, item: Item<'a>) -> PolySet {
        let layers = item.layers(self.board);
        let is_there = layers.contains(layer);
        let is_own = matches!(item, Item::Shape(_, s) if self.is_own_net(plot, s.net));
        let (is_edge, is_margin) = (layers.contains(Layer::EDGE), layers.contains(Layer::MARGIN));
        if !is_there && !is_edge && !is_margin {
            return PolySet::new();
        }
        let mut gap = self.gap(Kind::PhysicalClearance, plot, item, layer);
        let mut is_thin = false;
        if is_there && !is_own {
            gap = gap.max(self.gap(Kind::Clearance, plot, item, layer));
        } else if is_edge || is_margin {
            gap = gap.max(self.gap(Kind::EdgeClearance, plot, item, layer));
            is_thin = is_edge;
        }
        if gap < 0 {
            return PolySet::new();
        }
        self.outlines.moat(item, layer, gap + EXTRA_CLEARANCE, is_thin)
    }

    /// The zones that may be near enough to matter, with their places in the list.
    pub fn neighbours<'s>(&'s self, plot: &'s Plot<'a>, layer: Layer) -> impl Iterator<Item = (usize, &'s Plot<'a>)> {
        self.plots_near(plot.bounds.grown(self.widest_reach(plot)), layer)
    }

    /// Adds the room that a zone leaves around another one that is filled before it.
    fn add_zone_gap(&self, plot: &Plot<'a>, layer: Layer, other: usize, fills: &Fills, cuts: &mut PolySet) {
        let around = &self.plots[other];
        if !around.goes_before(plot) || around.is_same_net(plot) || !self.may_interact(plot, around) {
            return;
        }
        let gap = self.gap(Kind::PhysicalClearance, plot, around.item, layer);
        let gap = gap.max(self.gap(Kind::Clearance, plot, around.item, layer));
        // Without any clearance the zones may touch.
        if gap >= 0
            && let Some(copper) = fills.get(&(other, layer))
        {
            let mut copper = copper.clone();
            copper.inflate_fractured(gap + EXTRA_CLEARANCE + self.max_error, Corners::RoundAll, self.max_error);
            cuts.append(copper);
        }
    }

    /// The room that a zone leaves around zones of other nets that are filled before it.
    pub fn zone_clearances(&self, plot: &Plot<'a>, layer: Layer, fills: &Fills) -> PolySet {
        let mut cuts = PolySet::new();
        for (i, other) in self.neighbours(plot, layer) {
            if !other.is_area() && !other.is_teardrop() {
                self.add_zone_gap(plot, layer, i, fills, &mut cuts);
            }
        }
        cuts.simplify();
        cuts
    }
}

/// The smallest outline without notches around everything.
fn hull(set: &PolySet) -> PolySet {
    let mut points: Vec<Pt> = set.polygons.iter().flat_map(|p| p.outline.iter().copied()).collect();
    points.sort_by_key(|p| (p.x, p.y));
    let turns_right = |a: Pt, b: Pt, c: Pt| {
        let d = |v: Nm, w: Nm| v as i64 - w as i64;
        d(b.x, a.x) * d(c.y, a.y) - d(b.y, a.y) * d(c.x, a.x) <= 0
    };
    let mut out: Vec<Pt> = Vec::new();
    let mut add = |p: Pt, least: usize| {
        while out.len() >= least && turns_right(out[out.len() - 2], out[out.len() - 1], p) {
            out.pop();
        }
        out.push(p);
        out.len()
    };
    let mut count = 0;
    for &p in &points {
        count = add(p, 2);
    }
    for &p in points.iter().rev().skip(1) {
        add(p, count + 1);
    }
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out.into()
}
