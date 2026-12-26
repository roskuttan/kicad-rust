//! Writes the files a board house needs, in the same form as KiCad: layers, holes, part positions and parts.

mod assembly;
mod bom;
mod drill;
mod excellon;
mod gerber;
mod place;
mod sorting;
mod stamp;
mod tester;
mod zip;

pub use assembly::{Assembly, assembly};
pub use bom::{parts_list, without_order_number};
pub use drill::{DrillRun, DrillTool, Zeros, drill_runs, report};
pub use excellon::{ExcellonOptions, excellon};
pub use gerber::{
    GerberDrillOptions, GerberOptions, GerberPlaceOptions, between_copper, gerber_drills,
    gerber_places, gerbers,
};
pub use place::{PlaceOptions, Side, place};
pub use stamp::Stamp;
pub use tester::test_points;
pub use zip::zip;

use ecad_board::{Board, Layer};
use ecad_geom::{Pt, parse_mm, pt};

/// One finished file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct File {
    pub name: String,
    pub text: String,
}

/// A board with what the files say about where it came from.
#[derive(Clone, Copy)]
pub struct Job<'a> {
    pub board: &'a Board,
    /// The board file's name without its folder and ending.
    pub name: &'a str,
    pub stamp: &'a Stamp,
}

/// The drill and place origin, which is also the origin for Gerber files if the board says so.
pub fn origin(board: &Board) -> Pt {
    let doc = &board.doc;
    let mm = |n, i| doc.arg(n, i).and_then(|a| parse_mm(doc.raw(a))).unwrap_or(0);
    doc.find(doc.root(), "setup")
        .and_then(|setup| doc.find(setup, "aux_axis_origin"))
        .map_or(Pt::default(), |n| pt(mm(n, 0), mm(n, 1)))
}

fn copper_layers(board: &Board) -> impl Iterator<Item = Layer> {
    let mut layers: Vec<_> =
        board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
    layers.sort_by_key(|l| l.copper_depth());
    layers.into_iter()
}

/// The number board houses know a copper layer by, counted from 1 at the front.
fn copper_number(board: &Board, layer: Layer) -> usize {
    match layer.copper_depth() {
        Some(31) => copper_layers(board).count(),
        depth => depth.unwrap_or(0) as usize + 1,
    }
}
