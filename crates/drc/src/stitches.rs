//! Areas that are filled with vias.

use crate::Kind;
use crate::report::Report;
use crate::site::{Site, middle};
use ecad_board::{Layer, NetId};
use ecad_finding::Finding;
use ecad_geom::{Pt, parse_mm};
use ecad_poly::PolySet;
use ecad_rules::Item;
use ecad_sexpr::NodeId;

/// Two of them for the same net at the same place, whose vias would lie on top of each other.
pub(crate) fn overlaps(site: &Site) -> Vec<Finding<Kind>> {
    let doc = &site.board.doc;
    let word = |n: NodeId, name| -> Option<String> { Some(doc.text(doc.arg(doc.find(n, name)?, 0)?).into_owned()) };
    let generated = site.board.others.iter().filter(|(kind, _)| *kind == "generated");
    let stitches = generated.filter(|(_, n)| word(*n, "type").as_deref() == Some("via_stitch"));
    let areas = stitches.filter_map(|(kind, n)| {
        let name = word(*n, "net_name");
        let net = site.board.nets.iter().position(|n| !n.is_empty() && Some(n) == name.as_ref())?;
        let points = doc.find_all(doc.find(doc.find(*n, "outline")?, "pts")?, "xy");
        let number = |p: NodeId, i| parse_mm(doc.raw(doc.arg(p, i)?));
        let ring: Vec<Pt> = points.filter_map(|p| Some(ecad_geom::pt(number(p, 0)?, number(p, 1)?))).collect();
        Some((Item::Other(None, kind, *n), NetId(net as u32), PolySet::from(ring)))
    });
    let areas: Vec<(Item, NetId, PolySet)> = areas.collect();
    let mut report = Report::new(site);
    for (i, (a, net, area)) in areas.iter().enumerate() {
        for (b, _, other) in areas[i + 1..].iter().filter(|b| b.1 == *net) {
            let mut shared = area.clone();
            shared.intersect(other);
            if !shared.is_empty() {
                let layer = a.node().and_then(|n| Layer::from_name(&word(n, "layer")?));
                report.add(Kind::ViaStitchOverlap, None, "", middle(&shared.bounds()), layer, &[*a, *b]);
            }
        }
    }
    report.found
}
