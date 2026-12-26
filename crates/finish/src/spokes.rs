//! Pads that hang on too few spokes of a filled area once all tracks are there.

use crate::doubts::CURVES;
use ecad_board::{Board, EditError, Layer, Pad};
use ecad_connect::missing;
use ecad_drc::{Kind, Severity};
use ecad_sexpr::NodeId;

/// Something else to try for the pads that have too few.
#[derive(Clone, Copy)]
enum Way {
    /// Leaves the area alone, if it is a small piece there that leads nowhere. A track joins the pad.
    Apart,
    /// Between the directions of the tracks.
    Aslant,
}

/// Changes how such pads join the areas around them, where that helps. The areas have to be filled,
/// and are again after it.
pub(crate) fn mend(board: &mut Board) -> Result<(), EditError> {
    let mut starved = starved(board);
    for way in [Way::Apart, Way::Aslant] {
        let pads = board.footprints.iter().flat_map(|f| &f.pads);
        let chosen: Vec<NodeId> = pads.filter(|p| starved.contains(&p.node) && suits(p, way)).map(|p| p.node).collect();
        if chosen.is_empty() {
            continue;
        }
        let mut tried = board.clone();
        tried.edit("Join pads to areas", |e| {
            for &pad in &chosen {
                let (name, value) = match way {
                    Way::Apart => ("zone_connect", "0"),
                    Way::Aslant => ("thermal_bridge_angle", "45"),
                };
                e.change(pad, |doc| ecad_edit::values::set_value(doc, pad, name, value))??;
            }
            Ok::<_, EditError>(())
        })?;
        let poured = ecad_fill::refill(tried.clone());
        tried.edit("Fill zones", |e| poured.store(e))?;
        let left = self::starved(&tried);
        if left.len() < starved.len() && open(&tried) <= open(board) {
            (*board, starved) = (tried, left);
        }
    }
    Ok(())
}

fn suits(p: &Pad, way: Way) -> bool {
    let on_both = p.layers.contains(Layer::F_CU) && p.layers.contains(Layer::B_CU);
    match way {
        Way::Apart => p.drill.is_none() && !on_both,
        Way::Aslant => true,
    }
}

fn starved(board: &Board) -> Vec<NodeId> {
    let checked = ecad_drc::check(board.clone(), false);
    let own = checked.findings.iter().filter(|f| f.kind == Kind::StarvedThermal && f.severity == Severity::Error && f.excluded.is_none());
    own.flat_map(|f| f.items.iter().map(|i| i.node)).collect()
}

fn open(board: &Board) -> usize {
    let nets = ecad_connect::anchors(board, CURVES, None);
    nets.iter().map(|(_, all)| missing(&all.iter().map(|a| a.place()).collect::<Vec<_>>()).len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small pad in a corner of ground that a track of another net cuts off.
    #[test]
    fn a_pad_does_not_hang_on_a_piece_that_leads_nowhere() {
        let pad = |number: &str, at: &str, net: &str| format!(
            r#"(footprint "X:Y" (layer "F.Cu") (at {at}) (pad "{number}" smd rect (at 0 0) (size 1 0.5) (layers "F.Cu") (net "{net}")))"#
        );
        let line = |a: &str, b: &str, layer: &str, net: &str| format!(
            r#"(segment (start {a}) (end {b}) (width 0.2) (layer "{layer}") (net "{net}"))"#
        );
        let text = [
            r#"(gr_rect (start 0 0) (end 30 20) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#.to_owned(),
            pad("1", "2 0.9", "GND"), pad("2", "20 10", "GND"), pad("3", "3.6 0.8", "A"), pad("4", "0.8 3", "A"),
            // Around the first pad, so close that only one spoke reaches the piece in the corner.
            line("3 0.8", "3 1.75", "F.Cu", "A"), line("3 1.75", "0.8 1.75", "F.Cu", "A"), line("0.8 1.75", "0.8 3", "F.Cu", "A"),
            r#"(zone (net "GND") (layer "F.Cu") (hatch edge 0.5) (connect_pads (clearance 0.25)) (min_thickness 0.25)
               (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy 0 0) (xy 30 0) (xy 30 20) (xy 0 20))))"#.to_owned(),
        ];
        let mut board = Board::parse(format!(
            r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {})"#,
            text.concat()
        )).unwrap();
        let poured = ecad_fill::refill(board.clone());
        board.edit("Fill zones", |e| poured.store(e)).unwrap();
        let (before, was_open) = (starved(&board).len(), open(&board));
        assert!(before > 0);
        mend(&mut board).unwrap();
        assert!(starved(&board).len() < before);
        assert!(open(&board) <= was_open);
    }
}
