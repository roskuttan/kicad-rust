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
