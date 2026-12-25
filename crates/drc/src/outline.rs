//! What is wrong with the outline of the board.

use crate::Kind;
use crate::courtyards::words;
use crate::describe::place;
use crate::numbers::distance;
use crate::report::Report;
use crate::site::{Site, middle};
use ecad_board::{Geometry, Layer};
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect, round};
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::closed::{Fault, FaultKind, board_outline, touching_outlines};
use std::collections::HashMap;

/// Drawings that are not larger than this are there by mistake.
const TINY: Nm = 1000;
/// How far straight pieces may be off from arcs. The area itself does not matter here.
const ROUGH: Nm = 50_000;

pub(crate) fn outline(site: &Site) -> Vec<Finding<Kind>> {
    let mut report = Report::new(site);
    let drawings = Item::all(site.board).filter(|i| matches!(i, Item::Shape(_, s) if s.layers.contains(Layer::EDGE)));
    let drawings: Vec<Item> = drawings.collect();
    for &item in &drawings {
        if let Some(detail) = too_small(item) {
            report.add(Kind::InvalidOutline, None, &detail, place(item), Some(Layer::EDGE), &[item]);
        }
    }
    let by_node: HashMap<NodeId, Item> = drawings.iter().filter_map(|&i| Some((i.node()?, i))).collect();
    let closed = board_outline(site.board, ROUGH);
    for fault in touching_outlines(site.board, site.setup.max_error).iter().chain(&closed.faults) {
        let items: Vec<Item> = fault.drawings.iter().flatten().filter_map(|n| by_node.get(n).copied()).collect();
        let detail = words(fault.kind).to_owned() + &gap(site, fault, &items);
        report.add(Kind::InvalidOutline, None, &detail, fault.at, Some(Layer::EDGE), &items);
    }
    if !closed.is_good && report.found.is_empty() {
        let detail = "(no edges found on Edge.Cuts layer)";
        report.add(Kind::InvalidOutline, None, detail, center(site), Some(Layer::EDGE), &[Item::Board]);
    }
    report.found
}

fn too_small(item: Item) -> Option<String> {
    let Item::Shape(_, s) = item else { return None };
    let length = |a: Pt, b: Pt| round(a.distance(b));
    let (what, size) = match &s.geometry {
        Geometry::Rect { a, b, .. } => ("rectangle has null or very small size", length(*a, *b)),
        Geometry::Circle { radius, .. } => ("circle has null or very small radius", *radius),
        Geometry::Line(a, b) => ("segment has null or very small length", length(*a, *b)),
        Geometry::Arc(a) => {
            ("arc has null or very small size", length(a.start, a.mid).saturating_add(length(a.mid, a.end)))
        }
        Geometry::Ellipse { major, minor, .. } if major.min(minor) <= &TINY => {
            return Some(format!("(ellipse has null or very small radii: major={major} nm, minor={minor} nm)"));
        }
        _ => return None,
    };
    (size <= TINY).then(|| format!("({what}: {size} nm)"))
}

/// Says how far two drawings are apart, if that can be seen.
fn gap(site: &Site, fault: &Fault, items: &[Item]) -> String {
    let &[a, b] = items else { return String::new() };
    let [a, b] = [a, b].map(|i| site.outlines.shape(i, Layer::EDGE));
    let (r, s) = (a.bounds(), b.bounds());
    let overlaps = r.min.x.max(s.min.x) < r.max.x.min(s.max.x) && r.min.y.max(s.min.y) < r.max.y.min(s.max.y);
    let (width, height) = r.union(s).size();
    let reach = (width + height).min(i64::from(Nm::MAX / 4)) as Nm;
    match a.hit(&b, reach).filter(|_| !overlaps && fault.kind != FaultKind::Several) {
        Some(hit) => format!(" (gap {})", distance(hit.distance.into())),
        None => String::new(),
    }
}

/// The middle of all that there is.
fn center(site: &Site) -> Pt {
    let bounds = |i: Item| site.outlines.shape(i, i.layers(site.board).iter().next().unwrap_or(Layer::F_CU)).bounds();
    middle(&Item::all(site.board).map(bounds).fold(Rect::EMPTY, Rect::union))
}
