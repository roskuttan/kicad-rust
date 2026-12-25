//! What is too close to the board's edge, crosses it, or lies outside.

use crate::Kind;
use crate::describe::place;
use crate::report::{Broken, Report};
use crate::sheet::{Thing, id_of};
use crate::site::{EPSILON, Site, middle};
use crate::sizes::is_ignored;
use ecad_board::{Fill, Geometry, Layer, PadKind};
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::edges;
use ecad_rules::{self as rules, Item, Limit};
use ecad_sexpr::NodeId;
use ecad_shape::{Hit, Shape, Tree, item::hole};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// A drawing on the board's edge or margin, or one side of a frame there.
struct Side<'a> {
    item: Item<'a>,
    layer: Layer,
    shape: Shape,
}

struct Sides<'a> {
    all: Vec<Side<'a>>,
    tree: Tree,
}

/// Something that is too close to a side.
struct Near<'a> {
    item: Item<'a>,
    layer: Layer,
    side: usize,
    hit: Hit,
    limit: Limit<'a>,
}

impl<'a> Sides<'a> {
    fn new(site: &Site<'a>) -> Sides<'a> {
        let mut all = Vec::new();
        for item in Item::all(site.board) {
            let Item::Shape(f, s) = item else { continue };
            for layer in [Layer::EDGE, Layer::MARGIN].into_iter().filter(|l| s.layers.contains(*l)) {
                // The middle of the line is where the board ends.
                let width = if layer == Layer::EDGE { 0 } else { s.width };
                let shape = site.outlines.shape(Item::Shape(f, &ecad_board::Shape { width, ..s.clone() }), layer);
                let has_sides = matches!(s.geometry, Geometry::Rect { .. } | Geometry::Polygon(_));
                let parts = match shape {
                    Shape::Group(parts) if has_sides && s.fill != Fill::Solid => parts,
                    whole => vec![whole],
                };
                all.extend(parts.into_iter().map(|shape| Side { item, layer, shape }));
            }
        }
        let boxes: Vec<Rect> = all.iter().map(|s| s.shape.bounds()).collect();
        Sides { all, tree: Tree::new(&boxes) }
    }

    /// The sides that an item is closer to than a rule allows. `hit` measures how close it is.
    fn near(
        &self,
        site: &Site<'a>,
        rule: rules::Kind,
        (item, layer): (Item<'a>, Layer),
        bounds: &Rect,
        hit: impl Fn(&Shape, Nm) -> Option<Hit>,
    ) -> Vec<Near<'a>> {
        let reach = site.rules.worst(rule).unwrap_or(0).max(0);
        let near = self.tree.find(&bounds.grown(reach)).into_iter().filter_map(|side| {
            let one = &self.all[side];
            if !site.matter(one.item, item) {
                return None;
            }
            hit(&one.shape, reach)?;
            let limit = site.check.eval(rule, one.item, Some(item), None)?;
            if is_ignored(&limit) || limit.min() < 0 {
                return None;
            }
            let hit = hit(&one.shape, (limit.min() - EPSILON).max(0))?;
            Some(Near { item, layer, side, hit, limit })
        });
        near.collect()
    }

    /// Reports one finding for an item, where it is closest. Tracks can be moved away from one side
    /// and still be too close to another, so they have one for each.
    fn report(&self, report: &mut Report<'_, 'a>, kind: Kind, mut near: Vec<Near<'a>>) {
        let key = |n: &Near| {
            let side = if matches!(n.item, Item::Track(_)) { n.side } else { 0 };
            (n.item.node(), self.all[n.side].layer, side)
        };
        near.sort_by_key(|n| (key(n), n.hit.distance));
        near.dedup_by_key(|n| key(n));
        near.sort_by_key(|n| (n.item.node(), n.hit.distance));
        let mut seen = HashSet::new();
        for n in near {
            let edge = self.all[n.side].item;
            // The end of a track can be too close to two sides of a frame.
            if seen.insert((n.item.node(), edge.node(), n.hit.at)) {
                add(report, kind, &n.limit, n.hit, n.layer, [edge, n.item]);
            }
        }
    }
}

fn add<'a>(report: &mut Report<'_, 'a>, kind: Kind, limit: &Limit, hit: Hit, layer: Layer, items: [Item<'a>; 2]) {
    if limit.min() <= 0 {
        report.add(kind, Some(limit), "", hit.at, Some(layer), &items);
        return;
    }
    let (wanted, actual) = (limit.min(), hit.distance);
    let size = Broken { source: &limit.title(), name: "clearance", wanted, actual, more: "" };
    report.add_size(kind, limit, size, hit.at, Some(layer), &items);
}

/// Pads that are meant to be at the edge.
fn is_edge_pad(site: &Site, item: Item) -> bool {
    matches!(item, Item::Pad(_, p) if p.kind == PadKind::Connector) || is_castellated(site, item)
}

fn is_castellated(site: &Site, item: Item) -> bool {
    site.purpose(item).as_deref() == Some("pad_prop_castellated")
}

pub(crate) fn copper(site: &Site) -> Vec<Finding<Kind>> {
    let sides = Sides::new(site);
    if sides.all.is_empty() {
        return Vec::new();
    }
    let rule = rules::Kind::EdgeClearance;
    let holes = site.pads().into_iter().filter(|p| is_castellated(site, *p)).filter_map(hole);
    let holes: Vec<Shape> = holes.map(|(line, width)| Shape::Track { line, width }).collect();
    let mut near = Vec::new();
    for sheet in &site.sheets {
        let things = sheet.things.par_iter().filter(|t| t.has_copper && !is_edge_pad(site, t.item));
        near.par_extend(things.flat_map_iter(|t| {
            sides.near(site, rule, (t.item, sheet.layer), &t.bounds, |side, reach| t.shape.hit(side, reach))
        }));
        near.par_extend(sheet.pours.par_iter().flat_map_iter(|p| {
            sides.near(site, rule, (p.zone, sheet.layer), &p.bounds, |side, reach| p.hit(side, reach))
        }));
    }
    // Tracks reach pads that are cut through by the edge.
    near.retain(|n| !matches!(n.item, Item::Track(_)) || !holes.iter().any(|h| h.contains(n.hit.at)));
    let mut report = Report::new(site);
    sides.report(&mut report, Kind::CopperEdgeClearance, near);
    report.found
}

/// Copper that would be cut away.
pub(crate) fn outside(site: &Site) -> Vec<Finding<Kind>> {
    let Some(area) = site.good_area() else { return Vec::new() };
    let mut order = Vec::new();
    let mut outside: HashMap<NodeId, bool> = HashMap::new();
    for sheet in &site.sheets {
        let things = sheet.things.par_iter().filter(|t| t.has_copper);
        let tested: Vec<(&Thing, bool)> = things.map(|t| (t, !area.touches(&t.shape, 0))).collect();
        for (thing, is_out) in tested {
            let Some(node) = thing.item.node() else { continue };
            let is_new = !outside.contains_key(&node);
            *outside.entry(node).or_insert(true) &= is_out;
            if is_new && is_out {
                order.push((node, thing.item, sheet.layer));
            }
        }
    }
    let mut report = Report::new(site);
    for (node, item, layer) in order {
        if outside[&node] && !is_edge_pad(site, item) {
            report.add(Kind::CopperOutsideBoard, None, "", place(item), Some(layer), &[item]);
        }
    }
    report.found
}

pub(crate) fn silk(site: &Site) -> Vec<Finding<Kind>> {
    let sides = Sides::new(site);
    let mut report = Report::new(site);
    let rule = rules::Kind::SilkClearance;
    let mut all = Vec::new();
    for layer in [Layer::F_SILK, Layer::B_SILK] {
        let near = site.prints(layer).par_iter().map(|t| {
            sides.near(site, rule, (t.item, layer), &t.bounds, |side, reach| t.shape.hit(side, reach))
        });
        for (thing, near) in site.prints(layer).iter().zip(near.collect::<Vec<_>>()) {
            if near.is_empty()
                && let Some((edge, at)) = cut_through(site, &sides, thing)
                && let Some(limit) = site.check.eval(rule, edge, Some(thing.item), None)
                && limit.min() >= 0
            {
                add(&mut report, Kind::SilkEdgeClearance, &limit, Hit { distance: 0, at }, layer, [edge, thing.item]);
            }
            all.extend(near);
        }
    }
    sides.report(&mut report, Kind::SilkEdgeClearance, all);
    report.found
}

/// Whether the edge runs between the strokes of something. Returns the nearest drawing of the edge.
fn cut_through<'a>(site: &Site<'a>, sides: &Sides<'a>, thing: &Thing<'a>) -> Option<(Item<'a>, Pt)> {
    let area = site.board_area();
    let mut parts = Vec::new();
    strokes(&thing.shape, &mut parts);
    let mut is_in = parts.iter().filter(|_| !area.is_empty()).map(|p| area.contains(middle(&p.bounds())));
    let first = is_in.next()?;
    if is_in.all(|i| i == first) {
        return None;
    }
    let center = middle(&thing.shape.bounds());
    let outline = area.polygons().rings().flat_map(|r| edges(r)).map(|e| e.nearest(center));
    let at = outline.min_by_key(|p| p.distance_sq(center))?;
    let spot = Shape::Circle { center: at, radius: 0 };
    let near = sides.tree.find(&Rect::of([at]).grown(EPSILON)).into_iter().map(|i| &sides.all[i]);
    let near = near.filter(|s| s.layer == Layer::EDGE && s.shape.touches(&spot, EPSILON));
    let first = near.map(|s| s.item).min_by_key(|i| id_of(site.board, *i))?;
    Some((first, at))
}

fn strokes<'s>(shape: &'s Shape, out: &mut Vec<&'s Shape>) {
    match shape {
        Shape::Group(parts) => parts.iter().for_each(|p| strokes(p, out)),
        _ => out.push(shape),
    }
}

