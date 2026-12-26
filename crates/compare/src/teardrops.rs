//! Compares boards after a refill of all zones, which makes teardrops anew.
//!
//! `ecad-compare --teardrops [--saved DIR] BOARD...` needs a KiCad with
//! `crates/compare/kicad-probe.patch`, as `--rules` does.

use crate::probe::{Failure, Tallies, ask, count};
use ecad_board::{Board, Layer, Teardrop, Zone};
use ecad_geom::{Pt, Rect, format_mm};
use ecad_poly::ring_area;
use ecad_rules::Item;
use std::collections::BTreeMap;
use std::path::Path;

/// Which teardrop it is, apart from its points.
type Place = (Layer, String, bool);

pub fn compare(file: &Path, saved: Option<&Path>) -> Result<Tallies, Failure> {
    let theirs = Board::parse(ask(file, saved, "ECAD_REFILL", &[])?)?;
    let mut ours = Board::open(file)?;
    let refill = ecad_fill::refill(ours.clone());
    ours.edit("Fill", |e| refill.store(e))?;
    let mut all = Tallies::new();

    let (mut mine, mut kicads) = (teardrops(&ours), teardrops(&theirs));
    let mut pairs = Vec::new();
    for (place, zones) in &mut mine {
        let Some(others) = kicads.get_mut(place) else { continue };
        zones.retain(|z| {
            let same = others.iter().position(|o| o.outline == z.outline);
            same.map(|i| pairs.push((*z, others.remove(i)))).is_none()
        });
    }
    for (place, zones) in mine {
        for z in zones {
            // The one that KiCad has in its place.
            let near = kicads.get_mut(&place).and_then(|others| {
                let (i, _) = others.iter().enumerate().find(|(_, o)| bounds(o).touches(&bounds(z)))?;
                Some(others.swap_remove(i))
            });
            count(&mut all, topic(z), &describe(z), &near.map_or("none".to_owned(), describe), || name(&place));
        }
    }
    for (place, zones) in kicads {
        for z in zones {
            count(&mut all, topic(z), "none", &describe(z), || name(&place));
        }
    }
    for (z, other) in pairs {
        count(&mut all, topic(z), "", "", String::new);
        let at = || describe(z);
        count(&mut all, "order of teardrops", &z.priority.to_string(), &other.priority.to_string(), at);
        let thin = |z: &Zone| format!("{} / {}", format_mm(z.min_thickness), format_mm(z.clearance));
        count(&mut all, "settings of teardrops", &thin(z), &thin(other), at);
        compare_copper(&mut all, "copper of teardrops", z, other);
    }

    // Zones without an id got a new one from KiCad.
    let id = |board: &Board, z: &Zone| Item::Zone(None, z).id(board).map(|id| id.to_lowercase());
    let others = || theirs.zones.iter().filter(|z| z.teardrop.is_none());
    for z in ours.zones.iter().filter(|z| z.teardrop.is_none()) {
        // Some old boards have the same id twice.
        let net = |b: &Board, z: &Zone| b.nets[z.net.0 as usize].clone();
        let has_id = |o: &Zone| id(&ours, z).is_some_and(|i| Some(i) == id(&theirs, o));
        let is_same = |o: &&Zone| has_id(o) && net(&ours, z) == net(&theirs, o);
        let same_id = others().find(is_same);
        let same = same_id.or_else(|| others().find(|o| o.outline == z.outline && o.layers == z.layers));
        match same {
            Some(other) => compare_copper(&mut all, "copper of other zones", z, other),
            None => count(&mut all, "other zones", "here", "none", || describe(z)),
        }
    }
    let joined = |board: &Board| {
        let vias = board.vias.iter().map(|v| (Item::Via(v).id(board), v.zone_layers));
        let pads = board.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| (f, p)));
        let pads = pads.map(|(f, p)| (Item::Pad(f, p).id(board), p.zone_layers));
        let all = vias.chain(pads).filter_map(|(id, layers)| Some((id?.to_lowercase(), layers?)));
        all.collect::<BTreeMap<_, _>>()
    };
    let (ours, theirs) = (joined(&ours), joined(&theirs));
    for (id, layers) in ours {
        if let Some(other) = theirs.get(&id) {
            count(&mut all, "joined holes", &format!("{layers:?}"), &format!("{other:?}"), || id);
        }
    }
    Ok(all)
}

fn teardrops(board: &Board) -> BTreeMap<Place, Vec<&Zone>> {
    let mut out: BTreeMap<Place, Vec<&Zone>> = BTreeMap::new();
    for z in &board.zones {
        if let (Some(kind), Some(layer)) = (z.teardrop, z.layers.iter().next()) {
            let place = (layer, board.nets[z.net.0 as usize].clone(), kind == Teardrop::Track);
            out.entry(place).or_default().push(z);
        }
    }
    out.values_mut().for_each(|all| all.sort_by_key(|z| z.priority));
    out
}

fn topic(z: &Zone) -> &'static str {
    match z.teardrop {
        _ if !z.layers.iter().any(Layer::is_copper) => "mask openings of teardrops",
        Some(Teardrop::Track) => "teardrops at tracks",
        _ => "teardrops at pads and vias",
    }
}

fn name((layer, net, _): &Place) -> String {
    format!("on {} of {net}", layer.name())
}

fn points(z: &Zone) -> &[Pt] {
    z.outline.first().map_or(&[], |c| c.points())
}

fn bounds(z: &Zone) -> Rect {
    Rect::of(points(z).iter().copied())
}

fn describe(z: &Zone) -> String {
    let all = points(z);
    let shown: Vec<String> = all.iter().take(9).map(|p| format!("{} {}", format_mm(p.x), format_mm(p.y))).collect();
    format!("{} points, {:.6} mm²: {}", all.len(), ring_area(all).abs() / 1e12, shown.join(", "))
}

fn compare_copper(all: &mut Tallies, topic: &str, ours: &Zone, theirs: &Zone) {
    let is_same = ours.fills == theirs.fills;
    let copper = |z: &Zone| match is_same {
        true => String::new(),
        false => {
            let area: f64 = z.fills.iter().map(|f| ring_area(f.outline.points()).abs()).sum();
            let points: usize = z.fills.iter().map(|f| f.outline.points().len()).sum();
            format!("{} pieces, {points} points, {:.6} mm²", z.fills.len(), area / 1e12)
        }
    };
    let (mine, kicads) = (copper(ours), copper(theirs));
    let kicads = if is_same || mine != kicads { kicads } else { format!("{kicads} ") };
    count(all, topic, &mine, &kicads, || format!("zone {} on {:?}, {}", ours.name, ours.layers, describe(ours)));
}
