//! Silkscreen that runs into something else, or is cut away by an opening in the solder mask.

use crate::Kind;
use crate::mask::openings;
use crate::report::{Broken, Report};
use crate::sheet::Thing;
use crate::site::Site;
use crate::sizes::{is_ignored, wide_hole};
use ecad_board::Layer;
use ecad_finding::Finding;
use ecad_geom::{Nm, Rect};
use ecad_rules::{self as rules, Item, Limit};
use ecad_sexpr::NodeId;
use ecad_shape::{Hit, Shape, Tree};
use rayon::prelude::*;
use std::collections::HashSet;

/// Silkscreen layers, their mask, and what else they are compared with, in this order.
const SIDES: [[Layer; 9]; 2] = [
    [
        Layer::F_SILK,
        Layer::F_MASK,
        Layer::F_ADHES,
        Layer::F_PASTE,
        Layer::F_COURTYARD,
        Layer::F_FAB,
        Layer::F_CU,
        Layer::EDGE,
        Layer::MARGIN,
    ],
    [
        Layer::B_SILK,
        Layer::B_MASK,
        Layer::B_ADHES,
        Layer::B_PASTE,
        Layer::B_COURTYARD,
        Layer::B_FAB,
        Layer::B_CU,
        Layer::EDGE,
        Layer::MARGIN,
    ],
];

/// Two things that are too close.
struct Clash<'a> {
    items: [Item<'a>; 2],
    layer: Layer,
    kind: Kind,
    limit: Option<Limit<'a>>,
    /// The distance that counted.
    wanted: Nm,
    hit: Hit,
}

pub(crate) fn overlaps(site: &Site) -> Vec<Finding<Kind>> {
    let mut report = Report::new(site);
    let mut seen: HashSet<[Option<NodeId>; 2]> = HashSet::new();
    let has_custom = site.rules.has_custom(rules::Kind::SilkClearance);
    let reach = site.rules.worst(rules::Kind::SilkClearance).unwrap_or(0).max(0);
    for layers in SIDES {
        let silk = site.prints(layers[0]);
        let is_on_board: Vec<bool> = silk.par_iter().map(|t| site.is_on_board(&t.shape)).collect();
        for layer in layers {
            let is_silk = layer == layers[0];
            // Only rules that somebody wrote are about the other layers.
            if !is_silk && !has_custom && (layer != layers[1] || are_joined(site)) {
                continue;
            }
            let sheet = site.sheets.iter().find(|s| s.layer == layer);
            let pours: Vec<Thing> = sheet.iter().flat_map(|s| &s.pours).map(|p| p.thing(site.board)).collect();
            let own = if layer.is_copper() { &[][..] } else { site.prints(layer) };
            let targets = own.iter().chain(sheet.iter().flat_map(|s| &s.things)).chain(&pours);
            let targets: Vec<&Thing> = targets.collect();
            let boxes: Vec<Rect> = targets.iter().map(|t| t.bounds).collect();
            let tree = Tree::new(&boxes);
            let clashes = (0..silk.len()).into_par_iter().filter(|&i| is_on_board[i]).flat_map_iter(|i| {
                let near = tree.find(&silk[i].bounds.grown(reach)).into_iter();
                // The other one finds this pair, too.
                let near = near.filter(|&j| !is_silk || !is_on_board[j] || i < j);
                let mut found = Vec::new();
                found.extend(near.filter_map(|j| Clash::of(site, [&silk[i], targets[j]], layer, reach)));
                found
            });
            for clash in clashes.collect::<Vec<_>>() {
                let mut both = clash.items.map(|i| i.node());
                both.sort_unstable();
                // One finding is enough for two things that also meet on other layers.
                if seen.insert(both) {
                    clash.report(&mut report);
                }
            }
        }
    }
    report.found
}

/// Whether openings in the solder mask are joined, so that they count as a whole.
fn are_joined(site: &Site) -> bool {
    site.board.mask_min_width > 0
}

impl<'a> Clash<'a> {
    /// Compares something on a silkscreen layer with something on any layer.
    fn of(site: &Site<'a>, both: [&Thing<'a>; 2], layer: Layer, reach: Nm) -> Option<Clash<'a>> {
        let [mut a, mut b] = both;
        let is_mask = matches!(layer, Layer::F_MASK | Layer::B_MASK);
        let kind = if is_mask { Kind::SilkOverCopper } else { Kind::SilkOverlap };
        if a.item.node() == b.item.node() || !site.wants(kind) {
            return None;
        }
        // Drawings are often made of several pieces.
        if let (Item::Shape(f, _), Item::Shape(g, _)) = (a.item, b.item)
            && f.map(|f| f.node) == g.map(|g| g.node)
        {
            return None;
        }
        if matches!(layer, Layer::F_SILK | Layer::B_SILK) && a.id > b.id {
            (a, b) = (b, a);
        }
        let hole = |t: &Thing| {
            let (line, width) = wide_hole(site, t.item, Some(layer))?;
            Some(Shape::Track { line, width })
        };
        let only_hole = is_covered(site, b.item, layer);
        let hole = if only_hole || b.pad().is_some() { hole(b) } else { None };
        let hit = |reach: Nm| {
            let own = if only_hole { None } else { a.shape.hit(&b.shape, reach) };
            let hole = hole.as_ref().and_then(|h| a.shape.hit(h, reach));
            own.into_iter().chain(hole).min_by_key(|h| h.distance)
        };
        hit(reach)?;
        let limit = site.check.eval(rules::Kind::SilkClearance, a.item, Some(b.item), Some(layer));
        let wanted = limit.as_ref().filter(|l| !is_ignored(l)).map_or(-1, Limit::min);
        // Silkscreen is never wanted where solder will be.
        let wanted = if is_mask && !are_joined(site) { wanted.max(0) } else { wanted };
        let hit = if wanted < 0 { None } else { hit(wanted) }?;
        Some(Clash { items: [a.item, b.item], layer, kind, limit, wanted, hit })
    }

    fn report(&self, report: &mut Report<'_, 'a>) {
        add(report, self.kind, self.limit.as_ref(), (self.wanted, self.hit), self.layer, &self.items);
    }
}

/// Vias under the solder mask only have a hole that ink could fall into.
fn is_covered(site: &Site, item: Item, layer: Layer) -> bool {
    let mask = if layer == Layer::B_CU { Layer::B_MASK } else { Layer::F_MASK };
    layer.is_copper() && matches!(item, Item::Via(_)) && !item.layers(site.board).contains(mask)
}

fn add<'a>(
    report: &mut Report<'_, 'a>,
    kind: Kind,
    limit: Option<&Limit>,
    (wanted, hit): (Nm, Hit),
    layer: Layer,
    items: &[Item<'a>],
) {
    match limit {
        Some(limit) if wanted > 0 => {
            let size = Broken { source: &limit.title(), name: "clearance", wanted, actual: hit.distance, more: "" };
            report.add_size(kind, limit, size, hit.at, Some(layer), items);
        }
        _ => drop(report.add(kind, limit, "", hit.at, Some(layer), items)),
    }
}

/// Silkscreen in the openings of the solder mask, once narrow webs between them are gone.
pub(crate) fn in_openings(site: &Site) -> Vec<Finding<Kind>> {
    let mut found = Vec::new();
    for [silk, mask, ..] in SIDES.into_iter().filter(|_| are_joined(site)) {
        let open = openings(site, mask);
        found.extend(site.each(site.prints(silk), |report, thing| {
            let limit = site.check.eval(rules::Kind::SilkClearance, thing.item, None, Some(mask));
            let wanted = limit.as_ref().map_or(0, Limit::min);
            if wanted >= 0
                && let Some(hit) = open.hit(&thing.shape, wanted)
            {
                add(report, Kind::SilkOverCopper, limit.as_ref(), (wanted, hit), silk, &[thing.item]);
            }
        }));
    }
    found
}
