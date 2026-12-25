//! What a board is made of, from the front to the back.

use crate::machining::length;
use ecad_board::{Board, Layer};
use ecad_geom::Nm;

const COPPER: Nm = 35_000;
const MASK: Nm = 10_000;

/// Copper and what lies between.
#[derive(Clone, Debug)]
pub struct Stack {
    pub levels: Vec<Level>,
}

#[derive(Clone, Copy, Debug)]
pub struct Level {
    /// `None` between copper layers.
    pub layer: Option<Layer>,
    pub thickness: Nm,
    /// Insulation with glass, which was hard before the board was pressed.
    pub is_core: bool,
}

impl Stack {
    pub fn new(board: &Board) -> Stack {
        let doc = &board.doc;
        let setup = doc.find(doc.root(), "setup");
        if let Some(stackup) = setup.and_then(|n| doc.find(n, "stackup")) {
            let mut levels: Vec<Level> = Vec::new();
            for n in doc.find_all(stackup, "layer") {
                let Some(name) = doc.arg(n, 0) else { continue };
                let layer = Layer::from_name(&doc.text(name));
                if layer.is_some() && levels.iter().any(|l| l.layer == layer) {
                    // Old versions wrote some stacks twice.
                    break;
                }
                let thickness = doc.find_all(n, "thickness").filter_map(|t| length(doc, t)).sum();
                let kind = doc.find(n, "type").and_then(|t| doc.arg(t, 0));
                let is_core = layer.is_none() && kind.is_some_and(|k| doc.text(k) == "core");
                if layer.is_none_or(Layer::is_copper) {
                    levels.push(Level { layer, thickness, is_core });
                }
            }
            return Stack { levels };
        }
        let mut copper: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
        copper.sort_by_key(|l| l.copper_depth());
        let masks = board.layers.iter().filter(|l| matches!(l.layer, Layer::F_MASK | Layer::B_MASK));
        let solid = COPPER * copper.len() as Nm + MASK * masks.count() as Nm;
        let thickness = (board.thickness - solid) / (copper.len() as Nm - 1).max(1);
        let levels = copper.into_iter().enumerate().flat_map(|(i, l)| {
            // Every other one is a core.
            let between = Level { layer: None, thickness, is_core: i % 2 == 1 };
            [between, Level { layer: Some(l), thickness: COPPER, is_core: false }]
        });
        Stack { levels: levels.skip(1).collect() }
    }

    pub fn copper(&self) -> impl Iterator<Item = Layer> {
        self.levels.iter().filter_map(|l| l.layer)
    }

    /// From one copper layer to another: from the middle of inner layers and from the outside of
    /// the others.
    pub fn distance(&self, from: Layer, to: Layer) -> Nm {
        let place = |l| self.levels.iter().position(|level| level.layer == Some(l));
        let (Some(a), Some(b)) = (place(from), place(to)) else { return Nm::MAX };
        if a == b {
            return 0;
        }
        let part = |l: &Level| match l.layer {
            Some(l2) if (l2 == from || l2 == to) && !l2.is_outer_copper() => l.thickness / 2,
            _ => l.thickness,
        };
        self.levels[a.min(b)..=a.max(b)].iter().map(part).sum()
    }
}
