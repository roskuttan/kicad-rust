//! Holes that are drilled too close to each other.

use crate::Kind;
use crate::report::Broken;
use crate::site::{EPSILON, Site};
use crate::sizes::wide_hole;
use ecad_board::ViaKind;
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::Segment;
use ecad_rules::{self as rules, Item};
use ecad_shape::{Shape, Tree, item::hole};

struct Hole<'a> {
    item: Item<'a>,
    /// Vias burnt by a laser do not disturb each other.
    is_micro: bool,
    /// As it is drilled at first.
    plain: Shape,
    line: Segment,
    width: Nm,
}

impl Hole<'_> {
    fn center(&self) -> Pt {
        let Segment { a, b } = self.line;
        a + pt((b.x - a.x) / 2, (b.y - a.y) / 2)
    }
}

pub(crate) fn near_holes(site: &Site) -> Vec<Finding<Kind>> {
    let Some(largest) = site.rules.worst(rules::Kind::HoleToHole) else { return Vec::new() };
    let vias = site.tracks.iter().copied().filter(|t| matches!(t, Item::Via(_)));
    let holes = vias.chain(site.pads()).filter_map(|item| {
        let (line, width) = hole(item)?;
        let plain = Shape::Track { line, width };
        let (line, width) = wide_hole(site, item, None)?;
        let is_micro = matches!(item, Item::Via(v) if v.kind == ViaKind::Micro);
        Some(Hole { item, is_micro, plain, line, width })
    });
    let holes: Vec<Hole> = holes.collect();
    let boxes: Vec<Rect> = holes.iter().map(|h| h.plain.bounds()).collect();
    let tree = Tree::new(&boxes);
    let order: Vec<usize> = (0..holes.len()).filter(|&i| !holes[i].is_micro).collect();
    site.each(&order, |report, &i| {
        let one = &holes[i];
        for j in tree.find(&boxes[i].grown(largest)) {
            // Each pair only once.
            let is_later = if holes[j].is_micro { true } else { j > i };
            if is_later && one.plain.touches(&holes[j].plain, largest) {
                pair(report, one, &holes[j]);
            }
        }
    })
}

fn pair<'a>(report: &mut crate::report::Report<'_, 'a>, one: &Hole<'a>, other: &Hole<'a>) {
    let site = report.site;
    if let (Item::Via(a), Item::Via(b)) = (one.item, other.item)
        && (a.layers() & b.layers()).is_empty()
    {
        // They are drilled into different sheets of the board.
        return;
    }
    let mut items = [one.item, other.item];
    if site.id(items[0]) > site.id(items[1]) {
        items.reverse();
    }
    let at = one.center();
    if at.distance_sq(other.center()) < (EPSILON as i128).pow(2) {
        report.add(Kind::HolesCoLocated, None, "", at, None, &items);
        return;
    }
    let distance = one.line.distance_sq(&other.line).isqrt() as Nm;
    let actual = (distance - one.width / 2 - other.width / 2).max(0);
    let Some(limit) = site.check.eval(rules::Kind::HoleToHole, one.item, Some(other.item), None) else { return };
    let wanted = limit.range.min.unwrap_or(0);
    if limit.severity() != rules::Severity::Ignore && wanted >= 0 && actual < (wanted - EPSILON).max(0) {
        let size = Broken { source: &limit.title(), name: "min", wanted, actual, more: "" };
        report.add_size(Kind::HoleToHole, &limit, size, at, None, &items);
    }
}
