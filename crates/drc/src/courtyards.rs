//! The room that footprints need, and what else is in it.

use crate::Kind;
use crate::numbers::pair;
use crate::report::Report;
use crate::sheet::{Id, id_of};
use crate::site::Site;
use ecad_board::{Footprint, Layer, PadKind};
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::PolySet;
use ecad_rules::{self as rules, Item, Limit};
use ecad_shape::closed::{Closed, FaultKind, courtyard};
use ecad_shape::item::hole;
use ecad_shape::{Area, Shape, Tree};
use rayon::prelude::*;

/// Each courtyard layer, and the copper layer that rules know its side by.
const SIDES: [(Layer, Layer); 2] = [(Layer::F_COURTYARD, Layer::F_CU), (Layer::B_COURTYARD, Layer::B_CU)];

struct Part<'a> {
    footprint: &'a Footprint,
    id: Id,
    /// In front and in back.
    drawn: [Closed; 2],
    rooms: [Shape; 2],
}

impl<'a> Part<'a> {
    fn new(site: &Site<'a>, footprint: &'a Footprint) -> Part<'a> {
        let drawn = SIDES.map(|(layer, _)| courtyard(footprint, layer));
        let rooms = drawn.each_ref().map(|c| Shape::Area(c.area.clone().into()));
        Part { footprint, id: id_of(site.board, Item::Footprint(footprint)), drawn, rooms }
    }

    fn item(&self) -> Item<'a> {
        Item::Footprint(self.footprint)
    }

    /// Its room on one side, if it has any.
    fn room(&self, side: usize) -> Option<&Area> {
        match &self.rooms[side] {
            Shape::Area(area) if !area.is_empty() => Some(area),
            _ => None,
        }
    }
}

pub(crate) fn courtyards(site: &Site) -> Vec<Finding<Kind>> {
    let mut parts: Vec<Part> = site.board.footprints.par_iter().map(|f| Part::new(site, f)).collect();
    parts.sort_by_key(|p| p.id);
    let mut found = site.each(&parts, drawn);
    let boxes = |side: usize| parts.iter().map(|p| p.rooms[side].bounds()).collect::<Vec<_>>();
    let trees = [0, 1].map(|side| Tree::new(&boxes(side)));
    let reach = site.rules.worst(rules::Kind::CourtyardClearance).unwrap_or(0);
    let numbers: Vec<usize> = (0..parts.len()).collect();
    found.extend(site.each(&numbers, |report, &i| {
        for side in [0, 1] {
            let Some(room) = parts[i].room(side) else { continue };
            for j in trees[side].find(&room.bounds().grown(reach)).into_iter().filter(|&j| j > i) {
                overlap(report, side, &parts[i], &parts[j]);
            }
        }
        holes(report, &parts, i, &trees);
    }));
    found
}

/// Whether there is a courtyard at all, and what is wrong with its outline.
fn drawn<'a>(report: &mut Report<'_, 'a>, part: &Part<'a>) {
    if part.drawn.iter().any(|c| !c.is_good) {
        for fault in part.drawn.iter().flat_map(|c| &c.faults) {
            report.add(Kind::MalformedCourtyard, None, words(fault.kind), fault.at, None, &[part.item()]);
        }
    } else if part.drawn.iter().all(|c| c.area.is_empty())
        && !part.footprint.has_attribute("allow_missing_courtyard")
    {
        let at = part.footprint.transform.translate;
        report.add(Kind::MissingCourtyard, None, "", at, None, &[part.item()]);
    }
}

/// What is wrong with an outline, for messages.
pub(crate) fn words(kind: FaultKind) -> &'static str {
    match kind {
        FaultKind::Open => "(not a closed shape)",
        FaultKind::Crossing => "(self-intersecting)",
        FaultKind::Several => "(multiple board outlines not supported)",
    }
}

/// The rule about the distance of two courtyards, unless it is to be ignored.
fn limit<'a>(site: &Site<'a>, side: usize, a: &Part<'a>, b: &Part<'a>) -> Option<Limit<'a>> {
    let limit = site.check.eval(rules::Kind::CourtyardClearance, a.item(), Some(b.item()), Some(SIDES[side].1))?;
    (limit.severity() != rules::Severity::Ignore && limit.min() >= 0).then_some(limit)
}

fn overlap<'a>(report: &mut Report<'_, 'a>, side: usize, a: &Part<'a>, b: &Part<'a>) {
    let Some(room) = a.room(side).filter(|_| report.site.wants(Kind::CourtyardsOverlap)) else { return };
    let Some(limit) = limit(report.site, side, a, b) else { return };
    let Some(hit) = room.hit(&b.rooms[side], limit.min()) else { return };
    let at = if hit.distance == 0 { shared(&a.drawn[side].area, &b.drawn[side].area) } else { None };
    let [wanted, actual] = pair(limit.min(), hit.distance);
    let detail = match limit.min() {
        0 => String::new(),
        _ => format!("({} clearance {wanted}; actual {actual})", limit.title()),
    };
    let (at, layer) = (at.unwrap_or(hit.at), Some(SIDES[side].0));
    if let Some(f) = report.add(Kind::CourtyardsOverlap, Some(&limit), &detail, at, layer, &[a.item(), b.item()]) {
        (f.wanted, f.actual) = (Some(limit.min()), Some(hit.distance));
    }
}

/// The middle of the largest piece that two areas have in common.
fn shared(a: &PolySet, b: &PolySet) -> Option<Pt> {
    let mut both = a.clone();
    both.intersect(b);
    let largest = both.polygons.iter().max_by(|a, b| a.area().total_cmp(&b.area()))?;
    let Rect { min, max } = Rect::of(largest.outline.iter().copied());
    let half = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2) as Nm;
    Some(pt(half(min.x, max.x), half(min.y, max.y)))
}

/// Holes of pads in the room of another part. Something goes through them, unlike through vias.
fn holes<'a>(report: &mut Report<'_, 'a>, parts: &[Part<'a>], own: usize, trees: &[Tree; 2]) {
    let (site, part) = (report.site, &parts[own]);
    for pad in &part.footprint.pads {
        let kind = match pad.kind {
            PadKind::ThroughHole => Kind::PthInsideCourtyard,
            PadKind::Mechanical => Kind::NpthInsideCourtyard,
            _ => continue,
        };
        let item = Item::Pad(part.footprint, pad);
        let Some((line, width)) = hole(item).filter(|_| site.wants(kind) && !is_heatsink(site, item)) else { continue };
        let hole = Shape::Track { line, width };
        let mut near: Vec<usize> = trees.iter().flat_map(|t| t.find(&hole.bounds())).filter(|&j| j != own).collect();
        near.sort_unstable();
        near.dedup();
        for other in near.into_iter().map(|j| &parts[j]) {
            let is_in = |&side: &usize| {
                let counts = || limit(site, side, part, other).or_else(|| limit(site, side, other, part)).is_some();
                other.room(side).is_some_and(|room| room.touches(&hole, 0)) && counts()
            };
            if let Some(side) = [0, 1].iter().find(|side| is_in(side)) {
                report.add(kind, None, "", pad.position, Some(SIDES[*side].0), &[item, other.item()]);
            }
        }
    }
}

fn is_heatsink(site: &Site, pad: Item) -> bool {
    let property = pad.node().and_then(|n| site.board.doc.find(n, "property"));
    let name = property.and_then(|n| site.board.doc.arg(n, 0)).map(|a| site.board.doc.text(a));
    name.as_deref() == Some("pad_prop_heatsink")
}
