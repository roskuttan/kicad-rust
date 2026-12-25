//! Decides which holes zones join, for those that only have copper where something is connected.

use crate::Fills;
use crate::site::Site;
use ecad_board::{Layer, NetId, Unconnected};
use ecad_connect::{Join, Joins, may_lose_copper};
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::edges;
use ecad_rules::Item;
use ecad_shape::Area;
use rayon::prelude::*;
use std::collections::HashMap;

/// Whether a point is in a zone's outline or at most this far outside.
fn is_within(site: &Site, plot: usize, p: Pt, distance: Nm) -> bool {
    let limit = (distance as i64 + 1).pow(2);
    site.plots[plot].outline.polygons.iter().any(|poly| {
        let on_edge = || distance > 1 && edges(&poly.outline).any(|e| e.distance_sq_to(p) <= limit);
        (ecad_poly::ring_contains(&poly.outline, p) || on_edge())
            && !poly.holes.iter().any(|h| ecad_poly::ring_contains(h, p))
    })
}

/// The holes that may lose copper, and where they are.
fn holes<'a>(site: &Site<'a>) -> Vec<(Item<'a>, Rect)> {
    let is_open = |i: Item| match i {
        Item::Pad(_, p) => p.unconnected != Unconnected::Keep,
        Item::Via(v) => v.unconnected != Unconnected::Keep,
        _ => false,
    };
    site.tracks.all().chain(site.pads.all()).filter(|h| is_open(h.0)).collect()
}

/// What zones will do before they are filled: they join holes of their net that lie in them.
pub(crate) fn plan(site: &Site) -> Joins {
    let own = site.board.zones.len();
    let decide = |&(item, bounds): &(Item, Rect)| {
        let (center, net, margin) = match item {
            Item::Pad(_, p) => (p.position, p.net, 0),
            Item::Via(v) => (v.position, v.net, v.drill / 2 + 1),
            _ => return None,
        };
        let mut join = Join::default();
        for layer in (item.layers(site.board) & site.copper).iter().filter(|&l| may_lose_copper(item, l)) {
            let near: Vec<usize> = (0..own)
                .filter(|&i| {
                    let p = &site.plots[i];
                    p.layers.contains(layer) && !p.is_broken && p.bounds.touches(&bounds)
                })
                .collect();
            let is_forbidden =
                near.iter().any(|&i| site.plots[i].forbids_copper() && site.plots[i].outline.contains(center));
            let mut own_zones = near.iter().filter(|&&i| !site.plots[i].is_area() && site.plots[i].zone.net == net);
            let is_joined = !is_forbidden
                && item_may_have(item, layer)
                && own_zones.any(|&i| is_within(site, i, center, margin));
            let layers = if is_joined { &mut join.copper } else { &mut join.none };
            layers.insert(layer);
        }
        Some((item.node()?, join))
    };
    let mut joins = Joins::default();
    let found: Vec<_> = holes(site).par_iter().filter_map(decide).collect();
    found.into_iter().for_each(|(node, join)| joins.set(node, join));
    joins
}

/// Vias with copper only at their ends get none in between.
fn item_may_have(item: Item, layer: Layer) -> bool {
    !matches!(item, Item::Via(v) if v.unconnected == Unconnected::EndsOnly && layer != v.top && layer != v.bottom)
}

/// Takes back joins that no copper reached.
pub(crate) fn settle(site: &Site, fills: &Fills, joins: &mut Joins) {
    let mut poured: HashMap<(NetId, Layer), Vec<Area>> = HashMap::new();
    for (&(zone, layer), copper) in fills.iter().filter(|(_, copper)| !copper.is_empty()) {
        if let Some(zone) = site.board.zones.get(zone) {
            poured.entry((zone.net, layer)).or_default().push(Area::from(copper.clone()));
        }
    }
    let reaches = |net: NetId, layer: Layer, p: Pt, distance: Nm| {
        poured.get(&(net, layer)).into_iter().flatten().any(|a| {
            let near = Rect::of([p]);
            a.contains(p) || distance > 1 && {
                let limit = distance as i64 * distance as i64;
                a.edges_near(&near, distance).any(|e| e.distance_sq_to(p) <= limit)
            }
        })
    };
    for (item, _) in holes(site) {
        let Some(node) = item.node() else { continue };
        let mut join = joins.of_hole(node);
        let planned = join.copper;
        for layer in planned.iter() {
            let (net, center, reach) = match item {
                Item::Pad(_, p) => {
                    let hole = p.drill.filter(|_| item.has_hole()).map_or(0, |d| d.size.x.min(d.size.y) / 2);
                    let size = p.stack.on(layer).size;
                    (p.net, p.position, hole.max(size.x.min(size.y) / 2))
                }
                Item::Via(v) => (v.net, v.position, (v.drill / 2).max(v.size_on(layer) / 2)),
                _ => continue,
            };
            if !reaches(net, layer, center, reach) {
                join.copper = join.copper.iter().filter(|&l| l != layer).collect();
                join.none.insert(layer);
            }
        }
        joins.set(node, join);
    }
}
