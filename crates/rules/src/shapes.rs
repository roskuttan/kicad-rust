//! Questions about outlines that some conditions ask.

use crate::item::Item;
use ecad_board::{Footprint, Layer, LayerSet, Via};

/// Which part of an item touches something.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Part {
    Copper,
    Hole,
}

/// Answers for conditions that depend on where things are. This crate knows no outlines itself, so
/// whoever has them passes them in.
pub trait Shapes: Sync {
    /// Whether an item and an area share space on any of the layers. `poured` asks about a zone's
    /// fill instead of its outline.
    fn in_area(&self, _item: Item<'_>, _part: Part, _area: Item<'_>, _layers: LayerSet, _poured: bool) -> bool {
        false
    }

    /// Whether no part of an item is outside of an area.
    fn enclosed(&self, _item: Item<'_>, _area: Item<'_>, _layer: Option<Layer>) -> bool {
        false
    }

    /// `side` is `F.Cu` or `B.Cu`.
    fn in_courtyard(&self, _item: Item<'_>, _of: &Footprint, _side: Layer, _layer: Option<Layer>) -> bool {
        false
    }

    fn has_courtyard(&self, _of: &Footprint, _side: Layer) -> bool {
        false
    }

    /// Whether the copper of two items meets on a layer.
    fn touch(&self, _a: Item<'_>, _b: Item<'_>, _layer: Layer) -> bool {
        false
    }

    /// Whether another microvia sits right above or below.
    fn is_stacked(&self, _via: &Via) -> bool {
        false
    }

    /// Whether an item is on the way between two pads, given as `U1-3`.
    fn on_path(&self, _item: Item<'_>, _from: &str, _to: &str) -> bool {
        false
    }
}

/// Knows nothing, so conditions about outlines never hold. [`crate::Rules::needs_shapes`] tells
/// where that matters.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoShapes;

impl Shapes for NoShapes {}
