use ecad_board::{Board, Layer};
use ecad_geom::{Nm, parse_mm};

const COPPER: f32 = 0.035;

/// How high each copper layer lies.
#[derive(Clone, Debug)]
pub struct Stack {
    pub thickness: f32,
    /// The middle of each layer, from the front to the back.
    heights: Vec<(Layer, f32)>,
}

impl Stack {
    pub fn new(board: &Board) -> Stack {
        let mm = |v: Nm| (v as f64 * 1e-6) as f32;
        let thickness = Some(mm(board.thickness)).filter(|t| *t > 0.0).unwrap_or(1.6);
        let levels = listed(board).unwrap_or_default();
        let mut depth = 0.0;
        let mut heights = Vec::new();
        for (layer, thick) in levels {
            if let Some(l) = layer {
                heights.push((l, depth + thick / 2.0));
            }
            depth += thick;
        }
        let mut copper: Vec<Layer> =
            board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
        copper.sort_by_key(|l| l.copper_depth());
        if heights.len() != copper.len() {
            // Not described, or not up to date. Takes the layers as evenly spaced.
            let step = (thickness - COPPER) / (copper.len().max(2) - 1) as f32;
            let height = |(i, l): (usize, &Layer)| (*l, COPPER / 2.0 + i as f32 * step);
            heights = copper.iter().enumerate().map(height).collect();
            depth = thickness;
        }
        // The masks count for the thickness, but not here.
        heights.iter_mut().for_each(|h| h.1 = (0.5 - h.1 / depth) * thickness);
        Stack { thickness, heights }
    }

    /// Above the middle of the board.
    pub fn height(&self, layer: Layer) -> Option<f32> {
        self.heights.iter().find(|h| h.0 == layer).map(|h| h.1)
    }
}

/// The copper and what lies between, with the thickness of each.
fn listed(board: &Board) -> Option<Vec<(Option<Layer>, f32)>> {
    let doc = &board.doc;
    let stackup = doc.find(doc.find(doc.root(), "setup")?, "stackup")?;
    let levels = doc.find_all(stackup, "layer").filter_map(|n| {
        let layer = Layer::from_name(&doc.text(doc.arg(n, 0)?));
        let sheets = doc.find_all(n, "thickness");
        let sheets = sheets.filter_map(|t| parse_mm(doc.raw(doc.arg(t, 0)?)));
        let thick: i64 = sheets.map(i64::from).sum();
        layer.is_none_or(Layer::is_copper).then_some((layer, (thick as f64 * 1e-6) as f32))
    });
    Some(levels.collect())
}
