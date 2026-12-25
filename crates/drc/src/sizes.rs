//! Widths of tracks, sizes of vias and holes, and the rings of copper around holes.

use crate::Kind;
use crate::report::{Broken, Report};
use crate::site::{Section, Site, halfway};
use ecad_board::{Layer, Pad, PadCopper, PadKind, PadShape, ViaKind};
use ecad_finding::{Finding, Severity};
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::angle::rotated;
use ecad_poly::{Fit, PolySet, Segment, edges, length, oval, resized};
use ecad_rules::{self as rules, Item, Limit, Range};
use ecad_shape::item::hole;
use ecad_shape::nearest_points;

/// How messages name the source of a minimum that was only given in the board's setup.
const SETUP: &str = "board setup constraints";

pub(crate) fn is_ignored(limit: &Limit) -> bool {
    limit.severity() == rules::Severity::Ignore
}

/// What a number breaks: the word for it and the limit. The minimum counts first.
pub(crate) fn broken(range: &Range, smallest: Nm, largest: Nm) -> Option<(bool, Nm, Nm)> {
    let min = range.min.filter(|&m| smallest < m).map(|m| (true, m, smallest));
    min.or_else(|| range.max.filter(|&m| largest > m).map(|m| (false, m, largest)))
}

/// The source of a limit in messages.
pub(crate) fn source(limit: &Limit, is_min: bool, from_setup: bool) -> String {
    if is_min && from_setup { SETUP.to_owned() } else { limit.title() }
}

pub(crate) fn track_widths(site: &Site) -> Vec<Finding<Kind>> {
    site.each(&site.tracks, |report, &item| {
        let Item::Track(t) = item else { return };
        let Some(limit) = site.check.eval(rules::Kind::TrackWidth, item, None, Some(t.layer)) else { return };
        if is_ignored(&limit) {
            return;
        }
        let Some((is_min, wanted, actual)) = broken(&limit.range, t.width, t.width) else { return };
        let at = if t.arc().is_some() { t.start } else { halfway(t) };
        let source = source(&limit, is_min, limit.is_implicit);
        let name = if is_min { "min width" } else { "max width" };
        let size = Broken { source: &source, name, wanted, actual, more: "" };
        report.add_size(Kind::TrackWidth, &limit, size, at, Some(t.layer), &[item]);
    })
}

pub(crate) fn via_diameters(site: &Site) -> Vec<Finding<Kind>> {
    site.each(&site.tracks, |report, &item| {
        let Item::Via(v) = item else { return };
        for section in site.stack(item) {
            let actual = v.size_on(section.shape);
            let more = on_layer(site, &section, section.shape);
            worst(report, Kind::ViaDiameter, rules::Kind::ViaDiameter, item, &section.layers, |report, limit, layer| {
                let Some((is_min, wanted, actual)) = broken(&limit.range, actual, actual) else { return };
                let source = source(limit, is_min, limit.is_implicit);
                let name = if is_min { "min diameter" } else { "max diameter" };
                let size = Broken { source: &source, name, wanted, actual, more: &more };
                report.add_size(Kind::ViaDiameter, limit, size, v.position, Some(layer), &[item]);
            });
        }
    })
}

/// Says on which layer a size is, unless it is the same on all of them.
fn on_layer(site: &Site, section: &Section, layer: Layer) -> String {
    match section {
        Section { is_same: true, .. } => String::new(),
        Section { is_inner: true, .. } => " on Inner Layers".to_owned(),
        _ => format!(" on {}", site.rules.layer_name(layer)),
    }
}

/// Asks the rules for each layer, and keeps the first of the worst findings.
fn worst<'s, 'a>(
    report: &mut Report<'s, 'a>,
    kind: Kind,
    rule: rules::Kind,
    item: Item<'a>,
    layers: &[Layer],
    mut test: impl FnMut(&mut Report<'s, 'a>, &Limit<'a>, Layer),
) {
    let site = report.site;
    let mut best: Option<(Severity, Finding<Kind>)> = None;
    for &layer in layers {
        let Some(limit) = site.check.eval(rule, item, None, Some(layer)).filter(|l| !is_ignored(l)) else { continue };
        let severity = site.severity(kind, Some(&limit));
        if best.as_ref().is_some_and(|b| severity <= b.0) {
            continue;
        }
        let count = report.found.len();
        test(report, &limit, layer);
        if report.found.len() > count {
            best = report.found.pop().map(|f| (severity, f));
        }
        if best.as_ref().is_some_and(|b| b.0 == Severity::Error) {
            break;
        }
    }
    report.found.extend(best.map(|b| b.1));
}

pub(crate) fn hole_sizes(site: &Site) -> Vec<Finding<Kind>> {
    let mut found = site.each(&site.pads(), |report, &item| {
        let Item::Pad(_, p) = item else { return };
        let size = p.drill.map_or(Pt::default(), |d| d.size);
        let size = if p.drill.is_some_and(|d| d.slot) { size } else { pt(size.x, size.x) };
        let (minor, major) = (size.x.min(size.y), size.x.max(size.y));
        if minor != 0 {
            let is_setup = |l: &Limit| l.rule.is_some_and(|r| !r.is_custom());
            hole_size(report, Kind::DrillOutOfRange, item, (minor, major), p.position, is_setup);
        }
    });
    found.extend(site.each(&site.tracks, |report, &item| {
        let Item::Via(v) = item else { return };
        let kind = if v.kind == ViaKind::Micro { Kind::MicroviaDrillOutOfRange } else { Kind::DrillOutOfRange };
        hole_size(report, kind, item, (v.drill, v.drill), v.position, |l| l.is_implicit);
    }));
    found
}

fn hole_size<'a>(
    report: &mut Report<'_, 'a>,
    kind: Kind,
    item: Item<'a>,
    (minor, major): (Nm, Nm),
    at: Pt,
    is_setup: impl Fn(&Limit) -> bool,
) {
    let limit = report.site.check.eval(rules::Kind::HoleSize, item, None, None);
    let Some(limit) = limit.filter(|l| !is_ignored(l)) else { return };
    let Some((is_min, wanted, actual)) = broken(&limit.range, minor, major) else { return };
    let source = source(&limit, is_min, is_setup(&limit));
    let name = if is_min { "min hole" } else { "max hole" };
    report.add_size(kind, &limit, Broken { source: &source, name, wanted, actual, more: "" }, at, None, &[item]);
}

pub(crate) fn rings(site: &Site) -> Vec<Finding<Kind>> {
    if !site.rules.has(rules::Kind::AnnularWidth) {
        return Vec::new();
    }
    let mut found = site.each(&site.tracks, |report, &item| {
        let Item::Via(v) = item else { return };
        for section in site.stack(item) {
            let width = |_: &Limit, layer| v.size_on(layer) / 2 - v.drill / 2;
            ring(report, item, &section, &section.layers, v.position, |l, layer| width(l, layer).abs());
        }
    });
    found.extend(site.each(&site.pads(), |report, &item| {
        let Item::Pad(f, p) = item else { return };
        if p.kind != PadKind::ThroughHole || p.drill.is_none() {
            return;
        }
        let is_other = |q: &&Pad| q.number == p.number && q.node != p.node;
        let others: Vec<Item> = f.pads.iter().filter(is_other).map(|q| Item::Pad(f, q)).collect();
        for section in site.stack(item) {
            // With others of its number, only one layer is looked at.
            let layers = if others.is_empty() { &section.layers[..] } else { &[section.shape] };
            ring(report, item, &section, layers, p.position, |l, layer| pad_ring(site, item, p, &others, l, layer));
        }
    }));
    found
}

fn ring<'a>(
    report: &mut Report<'_, 'a>,
    item: Item<'a>,
    section: &Section,
    layers: &[Layer],
    at: Pt,
    width: impl Fn(&Limit, Layer) -> Nm,
) {
    worst(report, Kind::AnnularWidth, rules::Kind::AnnularWidth, item, layers, |report, limit, layer| {
        let width = width(limit, layer);
        let Range { min, max, .. } = limit.range;
        let source = limit.title();
        if let Some(wanted) = max.filter(|&m| width > m) {
            let size = Broken { source: &source, name: "max annular width", wanted, actual: width, more: "" };
            report.add_size(Kind::AnnularWidth, limit, size, at, Some(layer), &[item]);
        } else if let Some(wanted) = min.filter(|&m| width < m) {
            let more = on_layer(report.site, section, layer);
            let size = Broken { source: &source, name: "min annular width", wanted, actual: width, more: &more };
            report.add_size(Kind::AnnularWidth, limit, size, at, Some(layer), &[item]);
        }
    });
}

/// The narrowest part of the copper around a pad's hole. `others` are the pads with the same
/// number, which can add copper or take it away with their holes.
fn pad_ring(site: &Site, item: Item, p: &Pad, others: &[Item], limit: &Limit, layer: Layer) -> Nm {
    let copper = p.stack.on(layer);
    let drill = p.drill.map_or(Pt::default(), |d| if d.slot { d.size } else { pt(d.size.x, d.size.x) });
    // The nearest side, for shapes where it is easy to know.
    let mut easy = None;
    if copper.offset == Pt::default() {
        let half = |copper: Nm, hole: Nm| ecad_geom::round((copper - hole) as f64 / 2.0);
        let is_flat = half(copper.size.y, drill.y) < half(copper.size.x, drill.x);
        let ends = if is_flat {
            [pt(0, -drill.y / 2), pt(0, -copper.size.y / 2)]
        } else {
            [pt(-drill.x / 2, 0), pt(-copper.size.x / 2, 0)]
        };
        let [a, b] = ends.map(|e| rotated(e, p.angle.0) + p.position);
        let is_simple = match &copper.shape {
            PadShape::Circle | PadShape::Oval | PadShape::Rect | PadShape::RoundRect { .. } => true,
            PadShape::ChamferedRect { chamfer_ratio, .. } => *chamfer_ratio <= 0.30,
            _ => false,
        };
        easy = is_simple.then(|| length(a - b) as Nm);
    }
    let bounds = |i: Item| site.outlines.shape_with(i, layer, true).bounds();
    let own = bounds(item);
    let is_near = |i: &&Item| i.layers(site.board).contains(layer) && own.touches(&bounds(**i));
    let near: Vec<Item> = others.iter().filter(is_near).copied().collect();
    let covers = |i: &Item| {
        let r = bounds(*i);
        r.contains(own.min) && r.contains(own.max)
    };
    let cuts = |i: &Item| {
        let hole = wide_hole(site, *i, Some(layer));
        hole.is_some_and(|(s, w)| own.touches(&Rect::of([s.a, s.b]).grown(w / 2)))
    };
    if let Some(easy) = easy {
        let only_adds = !near.iter().any(|i| covers(i) || cuts(i));
        let Range { min, max, .. } = limit.range;
        let is_enough = near.is_empty()
            || (only_adds && max.is_none() && min.is_some_and(|m| is_round(copper) || easy >= m));
        if is_enough {
            return easy;
        }
    }
    let Some((slot, width)) = wide_hole(site, item, Some(layer)) else { return 0 };
    let mut outline = site.outlines.polygons(item, layer, 0, Fit::Inside);
    if !others.is_empty() {
        if limit.range.min.is_none() {
            return easy.unwrap_or(0);
        }
        let mut holes = PolySet::new();
        for &o in others {
            outline.append(site.outlines.polygons(o, layer, 0, Fit::Outside));
            if let Some((s, w)) = hole(o).filter(|h| h.1 > 0) {
                holes.append(oval(s.a, s.b, w, site.setup.max_error, Fit::Inside));
            }
        }
        outline.subtract(&holes);
    }
    if !outline.contains(p.position) {
        return 0;
    }
    let mut best = (i128::MAX, 0);
    for side in outline.rings().flat_map(|r| edges(r)) {
        let (a, b, _) = nearest_points(&side, &slot);
        let b = b + resized(a - b, width / 2);
        if a.distance_sq(b) < best.0 {
            best = (a.distance_sq(b), length(a - b) as Nm);
        }
    }
    best.1
}

fn is_round(copper: &PadCopper) -> bool {
    let is_even = copper.size.x == copper.size.y;
    matches!(copper.shape, PadShape::Circle) || (matches!(copper.shape, PadShape::Oval) && is_even)
}

/// The hole of a pad or via with what is drilled wider later. On a layer, that only counts if the
/// layer loses copper by it.
pub(crate) fn wide_hole(site: &Site, item: Item, layer: Option<Layer>) -> Option<(Segment, Nm)> {
    let (line, width) = hole(item)?;
    let node = item.node()?;
    let counts = layer.is_none_or(|l| site.machining().width(node, l) > 0);
    let (at, drill) = match item {
        Item::Pad(_, p) => (p.position, p.drill?.size.x),
        Item::Via(v) => (v.position, v.drill),
        _ => return Some((line, width)),
    };
    let widest = site.machining().widest(node, drill);
    if counts && widest > width { Some((Segment { a: at, b: at }, widest)) } else { Some((line, width)) }
}
