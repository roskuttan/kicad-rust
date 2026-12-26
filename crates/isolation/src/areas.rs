//! Areas without copper, where the mains and isolated circuits need them on all layers.
//!
//! Rules keep copper apart that is on one layer. A ground area on the back could still lie under the mains
//! on the front, or under the part that isolates both. So rule areas forbid it there.

use crate::circuits::pad_shapes;
use crate::{Barrier, Circuits, circuits, rules::OWN};
use ecad_board::{Board, EditError, Footprint, Layer, NetId};
use ecad_geom::{MM, Nm, format_mm};
use ecad_poly::{Corners, Fit, PolySet, simplify_ring};
use ecad_roles::Roles;
use ecad_rules::Item;
use ecad_sexpr::NodeId;

use ecad_shape::closed::board_area;
use ecad_shape::item::Outlines;

const CURVES: Nm = 20_000;
/// Tracks get at least this far around the pads of each side of an isolating part.
const AROUND: Nm = MM / 2;

struct Area {
    name: String,
    /// Whether tracks and vias may be there.
    has_tracks: bool,
    room: PolySet,
}

/// What lies between the two sides of a part that isolates.
fn between(f: &Footprint, b: &Barrier) -> PolySet {
    let mut sides = b.sides.each_ref().map(|pads| {
        let mut all = PolySet::new();
        for shape in pads.iter().flat_map(|&i| pad_shapes(f, i)) {
            let r = shape.bounds();
            all.push(vec![r.min, ecad_geom::pt(r.max.x, r.min.y), r.max, ecad_geom::pt(r.min.x, r.max.y)]);
        }
        all.hull()
    });
    // As at relays whose contact is between the ends of the coil: the way from one end to the other has to
    // go somewhere in there, and the rules keep it far enough from the contacts.
    let mut both = sides[0].clone();
    both.intersect(&sides[1]);
    if !both.is_empty() {
        return PolySet::new();
    }
    // Pads stay open to the outside, so only what is between them counts and not all of the part.
    let mut room = sides[0].clone();
    room.append(sides[1].clone());
    let mut room = room.hull();
    for s in &mut sides {
        s.inflate(AROUND, Corners::ChamferAll, CURVES);
        room.subtract(s);
    }
    room
}

/// The copper of circuits that are far from all that is poured, grown by the gap that they need.
fn around(board: &Board, circuits: &Circuits, edge: &PolySet) -> Vec<Area> {
    let mut poured: Vec<NetId> = board.zones.iter().filter(|z| z.keepout.is_none() && z.net != NetId::NONE).map(|z| z.net).collect();
    poured.dedup();
    let outlines = Outlines::without_rules(board, CURVES);
    let layers: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
    let mut out: Vec<Area> = Vec::new();
    for circuit in &circuits.all {
        let Some(&one) = circuit.nets.first() else { continue };
        if poured.iter().any(|p| circuit.nets.contains(p)) {
            continue;
        }
        let gap = poured.iter().filter_map(|&p| circuits.need(one, p)).map(|n| n.creepage).max();
        let Some(gap) = gap else { continue };
        let mut room = PolySet::new();
        for &layer in &layers {
            for i in outlines.on(layer) {
                let net = match i {
                    Item::Track(t) => t.net,
                    Item::Via(v) => v.net,
                    Item::Pad(_, p) => p.net,
                    _ => continue,
                };
                if circuit.nets.contains(&net) {
                    room.append(outlines.polygons(i, layer, gap, Fit::Outside));
                }
            }
        }
        room.simplify();
        room.intersect(edge);
        let name = if circuits.is_mains(one) { format!("{OWN}around the mains") } else { format!("{OWN}around {}", board.nets[one.0 as usize]) };
        out.push(Area { name, has_tracks: true, room });
    }
    out
}

/// Makes these areas anew: under the parts that isolate, and around isolated circuits on all layers. To be
/// called once the parts have their places, and again once there are tracks. Says whether there are any.
pub fn free_areas(board: &mut Board) -> Result<bool, EditError> {
    let circuits = circuits(board, &Roles::of(board));
    let old: Vec<NodeId> = board.zones.iter().filter(|z| z.keepout.is_some() && z.name.starts_with(OWN)).map(|z| z.node).collect();
    let mut areas: Vec<Area> = Vec::new();
    for b in circuits.barriers.iter().filter(|b| circuits.need(b.nets[0], b.nets[1]).is_some()) {
        let room = between(&board.footprints[b.part as usize], b);
        if room.is_empty() {
            continue;
        }
        areas.push(Area { name: format!("{OWN}of {}", b.reference), has_tracks: false, room });
    }
    areas.extend(around(board, &circuits, &board_area(board, CURVES).area));
    if areas.is_empty() && old.is_empty() {
        return Ok(false);
    }
    let layers: String = board.layers.iter().filter(|l| l.layer.is_copper()).map(|l| format!(" \"{}\"", l.layer.name())).collect();
    let text = |a: &Area, ring: &[ecad_geom::Pt]| {
        let points: String = ring.iter().map(|p| format!(" (xy {} {})", format_mm(p.x), format_mm(p.y))).collect();
        let tracks = if a.has_tracks { "allowed" } else { "not_allowed" };
        let name = a.name.replace(['"', '\\'], "");
        format!(
            "(zone (net 0) (net_name \"\") (layers{layers}) (name \"{name}\") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25)
            (keepout (tracks {tracks}) (vias {tracks}) (pads allowed) (copperpour not_allowed) (footprints allowed))
            (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts{points})))"
        )
    };
    let mut texts = Vec::new();
    for a in &areas {
        // Holes in them would be islands of copper, which nobody needs.
        let rings = a.room.polygons.iter().map(|p| simplify_ring(&p.outline, CURVES / 2)).filter(|r| r.len() > 2);
        texts.extend(rings.map(|r| text(a, &r)));
    }
    board.edit("Isolation", |e| -> Result<(), EditError> {
        e.delete(&old)?;
        texts.iter().try_for_each(|t| e.add(t).map(|_| ()))
    })?;
    Ok(!texts.is_empty())
}
