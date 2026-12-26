//! Pads that hang on too few spokes of a filled area once all tracks are there.

use crate::doubts::CURVES;
use ecad_board::{Board, EditError, Layer, Pad};
use ecad_connect::{Contacts, Joins, Piece, missing};
use ecad_drc::{Finding, Kind, Severity};
use ecad_geom::{Nm, format_mm};
use ecad_poly::Corners;
use ecad_sexpr::NodeId;
use ecad_shape::Shape;
use ecad_shape::item::Outlines;

/// Something else to try for the pads that have too few.
#[derive(Clone, Copy)]
enum Way {
    /// Leaves the area alone, if it is a small piece there that leads nowhere. A track joins the pad.
    Apart,
    /// Between the directions of the tracks.
    Aslant,
    /// Without spokes, where there is only room for one, such as at the edge of the board.
    Whole,
}

/// Changes how such pads join the areas around them, where that helps. The areas have to be filled,
/// and are again after it.
pub(crate) fn mend(board: &mut Board) -> Result<(), EditError> {
    let mut starved = starved(board);
    for way in [Way::Apart, Way::Aslant] {
        join(board, &mut starved, way)?;
    }
    if starved.is_empty() {
        return Ok(());
    }
    drop_dead_ends(board)?;
    starved = self::starved(board);
    join(board, &mut starved, Way::Whole)
}

/// Joins the starved pads that it suits in another way, if fewer of them are left then.
fn join(board: &mut Board, starved: &mut Vec<NodeId>, way: Way) -> Result<(), EditError> {
    let pads = board.footprints.iter().flat_map(|f| &f.pads);
    let chosen: Vec<NodeId> = pads.filter(|p| starved.contains(&p.node) && suits(p, way)).map(|p| p.node).collect();
    if chosen.is_empty() {
        return Ok(());
    }
    let mut tried = board.clone();
    tried.edit("Join pads to areas", |e| {
        for &pad in &chosen {
            let (name, value) = match way {
                Way::Apart => ("zone_connect", "0"),
                Way::Aslant => ("thermal_bridge_angle", "45"),
                Way::Whole => ("zone_connect", "2"),
            };
            e.change(pad, |doc| ecad_edit::values::set_value(doc, pad, name, value))??;
        }
        Ok::<_, EditError>(())
    })?;
    let poured = ecad_fill::refill(tried.clone());
    tried.edit("Fill zones", |e| poured.store(e))?;
    let left = self::starved(&tried);
    if left.len() < starved.len() && open(&tried) <= open(board) {
        (*board, *starved) = (tried, left);
    }
    Ok(())
}

/// How far an area without copper goes beyond the piece it is for, which has a gap around it.
const BEYOND: Nm = 50_000;

/// A piece is at most this far from where the check found that it leads nowhere.
const NEAR: Nm = 500_000;

/// Takes copper away that hangs on one pad only and leads nowhere, by an area that no zone fills.
fn drop_dead_ends(board: &mut Board) -> Result<(), EditError> {
    let checked = ecad_drc::check(board.clone(), false);
    let pieces = ecad_connect::pieces(board);
    let outlines = Outlines::without_rules(board, CURVES);
    let (contacts, joins) = (Contacts::new(&outlines), Joins::of(board));
    let mut areas: Vec<String> = Vec::new();
    for f in checked.findings.iter().filter(|f| is_starved(f)) {
        let nodes: Vec<NodeId> = f.items.iter().map(|i| i.node).collect();
        let own = pieces.iter().filter(|p| nodes.contains(&board.zones[p.zone].node) && Some(p.layer.name()) == f.layer);
        let is_dead_end = |p: &&Piece| {
            p.copper.touches(&Shape::Circle { center: f.at, radius: 0 }, NEAR) && contacts.touched_by(p, &joins).len() == 1
        };
        for piece in own.filter(is_dead_end) {
            let mut around = piece.copper.polygons().clone();
            around.inflate_joined(BEYOND, Corners::ChamferAll, 5_000);
            let Some(ring) = around.polygons.first().map(|p| ecad_poly::simplify_ring(&p.outline, 2_000)) else { continue };
            let points: String = ring.iter().map(|p| format!(" (xy {} {})", format_mm(p.x), format_mm(p.y))).collect();
            areas.push(format!(
                "(zone (layer \"{}\") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25)
                (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
                (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts{points})))",
                piece.layer.name(),
            ));
        }
    }
    let mut before = (checked.findings.iter().filter(|f| is_starved(f)).count(), open(board));
    for area in areas {
        let mut tried = board.clone();
        tried.edit("Leave out copper", |e| e.add(&area).map(|_| ()))?;
        let poured = ecad_fill::refill(tried.clone());
        tried.edit("Fill zones", |e| poured.store(e))?;
        let left = ecad_drc::check(tried.clone(), false).findings.iter().filter(|f| is_starved(f)).count();
        let after = (left, open(&tried));
        if after.0 < before.0 && after.1 <= before.1 {
            (*board, before) = (tried, after);
        }
    }
    Ok(())
}

fn is_starved(f: &Finding<Kind>) -> bool {
    f.kind == Kind::StarvedThermal && f.severity == Severity::Error && f.excluded.is_none()
}

fn suits(p: &Pad, way: Way) -> bool {
    let on_both = p.layers.contains(Layer::F_CU) && p.layers.contains(Layer::B_CU);
    match way {
        Way::Apart => p.drill.is_none() && !on_both,
        Way::Aslant => true,
        // Small parts stand up while they are soldered if one of their ends is cold.
        Way::Whole => p.drill.is_some(),
    }
}

fn starved(board: &Board) -> Vec<NodeId> {
    let checked = ecad_drc::check(board.clone(), false);
    let own = checked.findings.iter().filter(|f| is_starved(f));
    own.flat_map(|f| f.items.iter().map(|i| i.node)).collect()
}

fn open(board: &Board) -> usize {
    let nets = ecad_connect::anchors(board, CURVES, None);
    nets.iter().map(|(_, all)| missing(&all.iter().map(|a| a.place()).collect::<Vec<_>>()).len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pad in a corner of ground that a track of another net cuts off.
    fn cut_off(at: &str, pad: &str, [x, y]: [f64; 2]) -> Board {
        let first = format!(r#"(footprint "X:Y" (layer "F.Cu") (at {at}) (pad "1" {pad} (net "GND")))"#);
        let pad = |number: &str, at: &str, net: &str| format!(
            r#"(footprint "X:Y" (layer "F.Cu") (at {at}) (pad "{number}" smd rect (at 0 0) (size 1 0.5) (layers "F.Cu") (net "{net}")))"#
        );
        let line = |a: &str, b: &str, layer: &str, net: &str| format!(
            r#"(segment (start {a}) (end {b}) (width 0.2) (layer "{layer}") (net "{net}"))"#
        );
        let text = [
            r#"(gr_rect (start 0 0) (end 30 20) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#.to_owned(),
            first, pad("2", "20 10", "GND"), pad("3", &format!("{} 0.8", x + 0.6), "A"), pad("4", &format!("0.8 {}", y + 1.25), "A"),
            // Around the first pad.
            line(&format!("{x} 0.8"), &format!("{x} {y}"), "F.Cu", "A"), line(&format!("{x} {y}"), &format!("0.8 {y}"), "F.Cu", "A"),
            line(&format!("0.8 {y}"), &format!("0.8 {}", y + 1.25), "F.Cu", "A"),
            r#"(zone (net "GND") (layer "F.Cu") (hatch edge 0.5) (connect_pads (clearance 0.25)) (min_thickness 0.25)
               (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy 0 0) (xy 30 0) (xy 30 20) (xy 0 20))))"#.to_owned(),
        ];
        let mut board = Board::parse(format!(
            r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {})"#,
            text.concat()
        )).unwrap();
        let poured = ecad_fill::refill(board.clone());
        board.edit("Fill zones", |e| poured.store(e)).unwrap();
        board
    }

    #[test]
    fn a_pad_does_not_hang_on_a_piece_that_leads_nowhere() {
        // The track is so close that only one spoke reaches the piece in the corner.
        let mut board = cut_off("2 0.9", r#"smd rect (at 0 0) (size 1 0.5) (layers "F.Cu")"#, [3.0, 1.75]);
        let (before, was_open) = (starved(&board).len(), open(&board));
        assert!(before > 0);
        mend(&mut board).unwrap();
        assert!(starved(&board).len() < before);
        assert!(open(&board) <= was_open);
    }

    #[test]
    fn copper_that_leads_nowhere_goes_if_only_a_hole_hangs_on_it() {
        let mut board = cut_off("2 2", r#"thru_hole circle (at 0 0) (size 0.8 0.8) (drill 0.4) (layers "*.Cu")"#, [4.0, 4.0]);
        // A track on the other side that ends over the piece counts as one more way into it.
        let track = r#"(segment (start 2 2) (end 1 1) (width 0.2) (layer "B.Cu") (net "GND"))"#;
        board.edit("Track", |e| e.add(track).map(|_| ())).unwrap();
        let (zones, was_open) = (board.zones.len(), open(&board));
        assert!(!starved(&board).is_empty());
        mend(&mut board).unwrap();
        assert!(starved(&board).is_empty());
        assert!(open(&board) <= was_open);
        assert_eq!(board.zones.len(), zones + 1);
        assert!(board.zones[zones].keepout.is_some_and(|k| k.copper && !k.tracks));
    }
}
