//! Design rules and net classes as rules of ours.

use crate::board::{Classes, Converted};
use crate::rules::Distances;
use ecad_geom::Nm;
use ecad_import::board::PadKind;
use ecad_import::rules::{Constraint, Minimum, RuleLayer};
use ecad_import::{NetClass, Rule, Rules};

/// The distances with what they are between, as conditions about two items.
fn pairs(d: &Distances) -> [(&'static str, Nm, &'static str, &'static str); 9] {
    const WIRE: &str = "#.Type == 'Track'";
    const VIA: &str = "#.Type == 'Via'";
    const PAD: &str = "#.Type == 'Pad' && #.Pad_Type != 'SMD'";
    const SMD: &str = "#.Type == 'Pad' && #.Pad_Type == 'SMD'";
    [
        ("Wire to wire", d.wire_wire, WIRE, WIRE),
        ("Wire to pad", d.wire_pad, WIRE, PAD),
        ("Wire to via", d.wire_via, WIRE, VIA),
        ("Pad to pad", d.pad_pad, PAD, PAD),
        ("Pad to via", d.pad_via, PAD, VIA),
        ("Via to via", d.via_via, VIA, VIA),
        ("Smd to pad", d.smd_pad, SMD, PAD),
        ("Smd to via", d.smd_via, SMD, VIA),
        ("Smd to smd", d.smd_smd, SMD, SMD),
    ]
}

fn rule(name: String, condition: String, kind: &str, min: Nm) -> Rule {
    Rule {
        name,
        condition,
        layer: RuleLayer::All,
        constraints: vec![Constraint::min(kind, min)],
        comments: Vec::new(),
    }
}

pub fn rules(c: &Converted) -> Rules {
    let r = &c.rules;
    let all = pairs(&r.distances);
    let base = all.iter().map(|p| p.1).filter(|v| *v > 0).min();
    let ring = r.pad_ring.iter().chain(&r.via_ring).map(|s| s.min).min().unwrap_or(0);
    let hole = r.hole.filter(|h| *h > 0);
    // Holes in pads and vias have their ring and the distance around that.
    let around = ring + base.unwrap_or(0);
    let mut out = Rules {
        minimum: Minimum {
            clearance: base.or(Some(0)),
            track_width: r.track_width,
            hole,
            annular_ring: Some(ring),
            via_diameter: hole.map(|h| h + 2 * r.via_ring[0].of(h)),
            hole_to_hole: Some(r.holes),
            hole_clearance: Some(r.edge.min(around)),
            edge_clearance: Some(r.edge),
            microvia_hole: r.micro_hole,
            ..Minimum::default()
        },
        ..Rules::default()
    };
    if r.edge > around && has_holes(c) {
        let condition = "A.Pad_Type == 'NPTH, mechanical'".to_owned();
        let name = "Copper to holes without copper".to_owned();
        out.custom.push(rule(name, condition, "hole_clearance", r.edge));
    }
    for (name, min, a, b) in all {
        if base.is_some_and(|base| min > base) {
            let condition = format!("{} && {}", a.replace('#', "A"), b.replace('#', "B"));
            out.custom.push(rule(name.to_owned(), condition, "clearance", min));
        }
    }
    out.classes = classes(c, base);
    let has = |o: char, class: &NetClass| {
        format!("{o}.hasNetclass('{}')", class.name.replace('\\', "\\\\").replace('\'', "\\'"))
    };
    for (a, b, min) in &c.classes.between {
        let (a, b) = (&out.classes[*a], &out.classes[*b]);
        // The distance to all others comes from the class itself.
        if a.name == b.name && a.name == out.classes[0].name || base.is_some_and(|v| *min <= v) {
            continue;
        }
        let name = format!("{} to {}", a.name, b.name);
        out.custom.push(rule(
            name,
            format!("{} && {}", has('A', a), has('B', b)),
            "clearance",
            *min,
        ));
    }
    out
}

fn has_holes(c: &Converted) -> bool {
    c.board.footprints.iter().flat_map(|f| &f.pads).any(|p| p.kind == PadKind::Mechanical)
}

/// The classes of a schematic without its board. The first one is for all nets.
pub fn plain_classes(classes: Classes) -> Vec<NetClass> {
    let mut all = classes.all;
    if all.is_empty() {
        all.push(NetClass::default());
    }
    "Default".clone_into(&mut all[0].name);
    all[0].nets.clear();
    for (i, class) in all.iter_mut().enumerate() {
        let own = classes.between.iter().find(|(a, b, _)| (*a, *b) == (i, i)).map(|(_, _, v)| *v);
        class.clearance = class.clearance.or(own);
    }
    all
}

/// The first class is the one for all nets.
fn classes(c: &Converted, base: Option<Nm>) -> Vec<NetClass> {
    let mut all = c.classes.all.clone();
    if all.is_empty() {
        all.push(NetClass::default());
    }
    "Default".clone_into(&mut all[0].name);
    let r = &c.rules;
    for (i, class) in all.iter_mut().enumerate() {
        let own = c.classes.between.iter().find(|(a, b, _)| (*a, *b) == (i, i)).map(|(_, _, v)| *v);
        if i == 0 {
            class.nets.clear();
            class.clearance = own.into_iter().chain(base).max().or(Some(0));
            class.track_width = class.track_width.or_else(|| usual_width(c)).or(r.track_width);
            class.via_hole = class.via_hole.or_else(|| usual_via(c)).or(r.hole);
        }
        class.via_diameter = class.via_hole.map(|h| h + 2 * r.via_ring[0].of(h));
    }
    all
}

/// What most of the length of the tracks has.
fn usual_width(c: &Converted) -> Option<Nm> {
    let mut lengths = std::collections::BTreeMap::new();
    for t in &c.board.tracks {
        *lengths.entry(t.width).or_insert(0.0) += t.start.distance(t.end);
    }
    lengths.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|(w, _)| w)
}

fn usual_via(c: &Converted) -> Option<Nm> {
    let mut count = std::collections::BTreeMap::new();
    c.board.vias.iter().for_each(|v| *count.entry(v.hole).or_insert(0) += 1);
    count.into_iter().max_by_key(|(_, n)| *n).map(|(hole, _)| hole)
}
