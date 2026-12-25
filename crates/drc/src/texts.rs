//! Whether texts and lines can be read once they are printed.

use crate::Kind;
use crate::describe::place;
use crate::report::{Broken, Report};
use crate::sheet::with_cells;
use crate::site::Site;
use crate::sizes::{broken, is_ignored};
use ecad_board::{Fill, Footprint, Layer, LayerSet, Text};
use ecad_finding::Finding;
use ecad_geom::Nm;
use ecad_poly::{Corners, PolySet, Polygon};
use ecad_rules::{self as rules, Item, Limit};
use ecad_scene::{DimensionDrawing, shown, text_pen};
use ecad_shape::item::ring_of;

const FRONT: LayerSet = LayerSet::of(&[
    Layer::F_CU,
    Layer::F_ADHES,
    Layer::F_PASTE,
    Layer::F_SILK,
    Layer::F_MASK,
    Layer::F_COURTYARD,
    Layer::F_FAB,
]);

/// How rough the corners of letters may get while their strokes are measured.
const ROUGH: Nm = 20_000;

/// The text that an item is or has, with the footprint it belongs to.
pub(crate) fn text_of<'a>(item: Item<'a>) -> Option<(&'a Text, Option<&'a Footprint>)> {
    match item {
        Item::Text(f, t) => Some((t, f)),
        Item::TextBox(f, t) => Some((&t.text, f)),
        Item::Dimension(f, d) => Some((&d.text, f)),
        _ => None,
    }
}

pub(crate) fn texts(site: &Site) -> Vec<Finding<Kind>> {
    let items: Vec<Item> = Item::all(site.board).flat_map(with_cells).map(|i| i.0).collect();
    let enabled: LayerSet = site.board.layers.iter().map(|l| l.layer).collect();
    let mut found = site.each(&items, |report, &item| line(report, item));
    found.extend(site.each(&items, |report, &item| {
        let Some((t, f)) = text_of(item).filter(|(t, _)| t.visible && enabled.contains(t.layer)) else { return };
        let layer = t.layer.name();
        let words = |t: &str| shown(t, site.board, f, &layer);
        let is_empty = match item {
            Item::Dimension(_, d) => DimensionDrawing::new(d, words).text.text.is_empty(),
            _ => words(&t.text).is_empty(),
        };
        if !is_empty && site.is_on_board(&site.outlines.shape(item, t.layer)) {
            text(report, item, t);
        }
    }));
    found
}

fn text<'a>(report: &mut Report<'_, 'a>, item: Item<'a>, t: &Text) {
    if t.font.is_none() {
        size(report, Kind::LineWidth, rules::Kind::LineWidth, item, t.layer, text_pen(t), "thickness");
    } else if let Some(limit) = limit(report.site, rules::Kind::LineWidth, item, t.layer)
        && t.drawn.iter().any(|l| is_thin(l.iter().map(ring_of).collect(), limit.min()))
    {
        let detail = "(TrueType font characters with insufficient stroke weight)";
        report.add(Kind::LineWidth, Some(&limit), detail, place(item), Some(t.layer), &[item]);
    }
    size(report, Kind::TextHeight, rules::Kind::TextHeight, item, t.layer, t.size.y, "height");
    let wrong = match t.mirror {
        true if FRONT.contains(t.layer) => Kind::MirroredTextOnFrontLayer,
        false if t.layer.is_back() => Kind::NonmirroredTextOnBackLayer,
        _ => return,
    };
    report.add(wrong, None, "", place(item), Some(t.layer), &[item]);
}

/// Drawings, and the borders of text boxes.
fn line<'a>(report: &mut Report<'_, 'a>, item: Item<'a>) {
    let (layer, width) = match item {
        // The pen does not matter where all is filled.
        Item::Shape(_, s) if s.fill != Fill::Solid => (s.layers.iter().next(), s.width),
        Item::TextBox(_, t) => match t.border {
            Some(border) => (Some(t.text.layer), border.width),
            None => return,
        },
        _ => return,
    };
    let Some(layer) = layer else { return };
    size(report, Kind::LineWidth, rules::Kind::LineWidth, item, layer, width, "width");
}

fn limit<'a>(site: &Site<'a>, kind: rules::Kind, item: Item<'a>, layer: Layer) -> Option<Limit<'a>> {
    site.check.eval(kind, item, None, Some(layer)).filter(|l| !is_ignored(l))
}

/// Compares a number with a rule that has a minimum or a maximum for it.
fn size<'a>(
    report: &mut Report<'_, 'a>,
    kind: Kind,
    rule: rules::Kind,
    item: Item<'a>,
    layer: Layer,
    actual: Nm,
    what: &str,
) {
    let Some(limit) = limit(report.site, rule, item, layer) else { return };
    let Some((is_min, wanted, actual)) = broken(&limit.range, actual, actual) else { return };
    let name = format!("{} {what}", if is_min { "min" } else { "max" });
    let size = Broken { source: &limit.title(), name: &name, wanted, actual, more: "" };
    report.add_size(kind, &limit, size, place(item), Some(layer), &[item]);
}

/// Whether a letter has strokes that are thinner than `width`: they are gone or in pieces once
/// half of that is taken off from all sides, and do not come back when it is added again.
fn is_thin(rings: Vec<ecad_poly::Ring>, width: Nm) -> bool {
    let mut rings = rings.into_iter();
    let Some(outline) = rings.next().filter(|_| width > 0) else { return false };
    let mut letter = PolySet { polygons: vec![Polygon { outline, holes: rings.collect() }] };
    let count = |p: &PolySet| (p.polygons.len(), p.polygons.iter().map(|p| p.holes.len()).sum::<usize>());
    let (before, area) = (count(&letter), letter.area());
    letter.inflate(-(width / 2), Corners::ChamferAll, ROUGH);
    letter.simplify();
    if count(&letter) != before {
        return true;
    }
    letter.inflate_joined(width / 2, Corners::ChamferAll, ROUGH);
    area > 0.0 && (letter.area() - area).abs() / area > 0.1
}
