//! Barcodes with the text under them.

use crate::Surface;
use crate::knockout::{Ring, letters, ring};
use crate::sink::Sink;
use ecad_board::Barcode;
use ecad_geom::{MM, Pt, Rect, pt, round};

/// Room between the code and its text.
const TEXT_GAP: i32 = MM;
/// A cut out code has a dark border at least this wide, in parts of its size.
const BORDER: i32 = 10;

fn corners(r: Rect) -> [Pt; 4] {
    [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
}

fn bounds(rings: &[Ring]) -> Rect {
    Rect::of(rings.iter().flatten().map(|p| pt(p.x as i32, p.y as i32)))
}

impl Sink {
    /// Draws nothing if this kind of barcode cannot hold `text`.
    pub fn barcode(&mut self, s: Surface, b: &Barcode, text: &str) {
        let Some(code) = ecad_barcode::encode(b.kind, text) else {
            return;
        };
        let origin = b.position - pt(b.size.x / 2, b.size.y / 2);
        let edge =
            |cell: usize, cells: usize, size: i32| round(size as f64 * cell as f64 / cells as f64);
        let mut shapes: Vec<Ring> = Vec::new();
        for block in code.blocks() {
            let at = |x, y| {
                origin
                    + pt(
                        edge(x, code.width, b.size.x),
                        edge(y, code.height(), b.size.y),
                    )
            };
            let r = Rect {
                min: at(block.x.0, block.y.0),
                max: at(block.x.1, block.y.1),
            };
            shapes.push(ring(corners(r)));
        }
        if b.text.visible {
            let symbol = bounds(&shapes);
            let mut strokes: Vec<Ring> = letters(&b.text, text).into_iter().flatten().collect();
            let area = bounds(&strokes);
            if !area.is_empty() {
                let by = pt(
                    (symbol.min.x + symbol.max.x) / 2 - (area.min.x + area.max.x) / 2,
                    symbol.max.y - area.min.y + TEXT_GAP,
                );
                for p in strokes.iter_mut().flatten() {
                    (p.x, p.y) = (p.x + by.x as i64, p.y + by.y as i64);
                }
                shapes.append(&mut strokes);
            }
        }
        // On the back everything is mirrored, then all is turned.
        let place = |p: Pt| {
            let d = p - b.position;
            let d = if b.layer.is_back() { pt(-d.x, d.y) } else { d };
            d.rotated(b.angle) + b.position
        };
        let area = bounds(&shapes);
        let placed = |r: &Ring| {
            r.iter()
                .map(|p| place(pt(p.x as i32, p.y as i32)))
                .collect::<Vec<_>>()
        };
        if !b.knockout {
            for r in &shapes {
                self.polygon(s, placed(r));
            }
            return;
        }
        let step = MM / 10;
        let least = (b.size.x.min(b.size.y) / BORDER + step - 1) / step * step;
        let border = pt(b.margin.x.max(least), b.margin.y.max(least));
        let frame = Rect {
            min: area.min - border,
            max: area.max + border,
        };
        let holes = shapes.iter().map(|r| vec![ring(placed(r))]).collect();
        self.cut_out(s, corners(frame).map(place), holes);
    }
}
