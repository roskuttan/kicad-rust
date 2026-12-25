//! Items where rules or keepout areas do not allow them, and texts that would become part of the
//! board's outline.

use crate::Kind;
use crate::describe::place;
use crate::sheet::with_cells;
use crate::site::Site;
use crate::sizes::is_ignored;
use ecad_board::{Keepout, Layer};
use ecad_finding::Finding;
use ecad_geom::Rect;
use ecad_rules::{Disallow, Item, Source};
use ecad_sexpr::NodeId;
use ecad_shape::Shape;
use std::collections::HashMap;

pub(crate) fn disallowed(site: &Site) -> Vec<Finding<Kind>> {
    let outline = |i: Item| site.outlines.shape(i, Layer::F_CU);
    let areas = Item::all(site.board).filter(|i| matches!(i, Item::Zone(_, z) if z.keepout.is_some()));
    let areas: HashMap<NodeId, (Item, Shape)> = areas.filter_map(|i| Some((i.node()?, (i, outline(i))))).collect();
    // Areas without tracks tell every place where one comes in, not only that there is one.
    let no_tracks = areas.values().filter_map(|(item, shape)| match item {
        Item::Zone(_, z) if z.keepout.is_some_and(|k| k.tracks) => Some((z.layers, shape, shape.bounds())),
        _ => None,
    });
    let no_tracks: Vec<_> = no_tracks.collect();
    let items: Vec<Item> = Item::all(site.board).flat_map(with_cells).map(|i| i.0).collect();
    site.each(&items, |report, &item| {
        let layers = item.layers(site.board);
        let layer = layers.iter().next().filter(|_| layers.len() == 1);
        if let Item::Track(t) = item {
            let shape = site.outlines.shape(item, t.layer);
            let bounds: Rect = shape.bounds();
            let here = no_tracks.iter().filter(|a| a.0.contains(t.layer) && a.2.touches(&bounds));
            for hit in here.filter_map(|a| a.1.hit(&shape, 0)) {
                report.add(Kind::ItemsNotAllowed, None, "", hit.at, Some(t.layer), &[item]);
            }
        }
        if matches!(item, Item::Zone(_, z) if z.keepout.is_some_and(|k| k != Keepout::default())) {
            return;
        }
        let hole = item.has_hole().then(|| site.check.eval_hole(item, None)).flatten();
        let limits = site.check.eval(ecad_rules::Kind::Disallow, item, None, None).into_iter().chain(hole);
        for limit in limits.filter(|l| l.disallow != Disallow::NONE && !is_ignored(l)) {
            let Some(rule) = limit.rule else { continue };
            // Where the item comes into the area, unless its place is in there.
            let entry = || {
                let Source::Keepout(area) = &rule.source else { return None };
                let area = &areas.get(area)?.1;
                let shape = site.outlines.shape(item, layer.unwrap_or(Layer::F_CU));
                if area.contains(place(item)) { None } else { Some(area.hit(&shape, 0)?.at) }
            };
            // Tracks in areas are told above.
            if rule.is_custom() || !matches!(item, Item::Track(_)) {
                let at = entry().unwrap_or_else(|| place(item));
                let detail = format!("({})", limit.title());
                report.add(Kind::ItemsNotAllowed, Some(&limit), &detail, at, layer, &[item]);
            }
        }
    })
}

pub(crate) fn texts_on_edge(site: &Site) -> Vec<Finding<Kind>> {
    let is_print = |i: &Item| {
        matches!(i, Item::Text(..) | Item::TextBox(..) | Item::Table(..) | Item::Barcode(..) | Item::Dimension(..))
    };
    let on_edge = Item::all(site.board).filter(|i| is_print(i) && i.layers(site.board).contains(Layer::EDGE));
    let mut report = crate::report::Report::new(site);
    for item in on_edge {
        report.add(Kind::TextOnEdgeCuts, None, "", place(item), Some(Layer::EDGE), &[item]);
    }
    report.found
}
