//! Where the items of the router are on the board.

use crate::item::Layers;
use ecad_board::{Board, Layer, LayerSet};
use ecad_rules::Item;

/// One thing on a board, by its place in the board's lists. Parts of footprints come with the
/// number of the footprint.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Place {
    Track(u32),
    Via(u32),
    Pad(u32, u32),
    Zone(Option<u32>, u32),
    Shape(Option<u32>, u32),
    Text(Option<u32>, u32),
    TextBox(Option<u32>, u32),
    Table(Option<u32>, u32),
    Dimension(Option<u32>, u32),
    Barcode(Option<u32>, u32),
}

impl Place {
    pub fn on(self, board: &Board) -> Item<'_> {
        /// A list of the board or of one of its footprints.
        macro_rules! part {
            ($kind:ident, $list:ident, $of:expr, $i:expr) => {
                match $of {
                    None => Item::$kind(None, &board.$list[$i as usize]),
                    Some(f) => {
                        let f = &board.footprints[f as usize];
                        Item::$kind(Some(f), &f.$list[$i as usize])
                    }
                }
            };
        }
        match self {
            Place::Track(i) => Item::Track(&board.tracks[i as usize]),
            Place::Via(i) => Item::Via(&board.vias[i as usize]),
            Place::Pad(f, i) => {
                let f = &board.footprints[f as usize];
                Item::Pad(f, &f.pads[i as usize])
            }
            Place::Zone(f, i) => part!(Zone, zones, f, i),
            Place::Shape(f, i) => part!(Shape, shapes, f, i),
            Place::Text(f, i) => part!(Text, texts, f, i),
            Place::TextBox(f, i) => part!(TextBox, text_boxes, f, i),
            Place::Table(f, i) => part!(Table, tables, f, i),
            Place::Dimension(f, i) => part!(Dimension, dimensions, f, i),
            Place::Barcode(f, i) => part!(Barcode, barcodes, f, i),
        }
    }
}

/// The copper layers of a board from front to back. The router counts them from 0.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CopperLayers(Vec<Layer>);

impl CopperLayers {
    pub fn of(board: &Board) -> CopperLayers {
        let mut all: Vec<Layer> =
            board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
        if all.is_empty() {
            all = vec![Layer::F_CU, Layer::B_CU];
        }
        all.sort_by_key(|l| l.copper_depth());
        CopperLayers(all)
    }

    pub fn count(&self) -> i16 {
        self.0.len() as i16
    }

    pub fn all(&self) -> Layers {
        Layers::new(0, self.count() - 1)
    }

    pub fn layer(&self, number: i16) -> Option<Layer> {
        self.0.get(usize::try_from(number).ok()?).copied()
    }

    pub fn number(&self, layer: Layer) -> Option<i16> {
        self.0.iter().position(|&l| l == layer).map(|i| i as i16)
    }

    /// The numbers of the copper layers in a set, from front to back.
    pub fn numbers(&self, layers: LayerSet) -> impl Iterator<Item = i16> + '_ {
        (0..self.count()).filter(move |&i| layers.contains(self.0[i as usize]))
    }

    pub fn between(&self, a: Layer, b: Layer) -> Layers {
        Layers::new(self.number(a).unwrap_or(0), self.number(b).unwrap_or(self.count() - 1))
    }
}
