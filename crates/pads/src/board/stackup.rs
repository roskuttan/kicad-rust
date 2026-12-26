//! What the board is made of, from front to back.

use super::Converter;
use ecad_import::board::{Layer, StackKind, StackLayer};

/// What the program writes if nobody said anything: insulation, copper and its constant.
const USUAL: (f64, f64, f64) = (254_000.0, 51_435.0, 4.3);

fn near(a: Option<f64>, b: f64) -> bool {
    a.is_none_or(|a| (a - b).abs() <= b / 500.0)
}

impl Converter<'_> {
    /// Takes over the thickness of all layers, if somebody has set them.
    pub fn stackup(&mut self) {
        let d = self.design;
        let count = d.copper;
        if count < 2 || count % 2 != 0 {
            return;
        }
        let all: Option<Vec<_>> = (1..=count).map(|n| d.layers.get(&n)).collect();
        let Some(all) = all else { return };
        let inside = &all[..all.len() - 1];
        let is_usual = inside.iter().all(|l| near(l.thickness, USUAL.0) && near(l.epsilon, USUAL.2))
            && all.iter().all(|l| near(l.copper, USUAL.1));
        let has_all = inside.iter().all(|l| l.thickness.is_some_and(|t| t >= 1_000.0));
        if is_usual || !has_all {
            return;
        }
        let nm = |v: f64| v.round().clamp(0.0, 1e8) as i32;
        let coat = |n: i32, layer: Layer| {
            let l = d.layers.get(&n);
            let thickness = l.and_then(|l| l.thickness).filter(|t| *t > 0.0);
            StackLayer {
                kind: StackKind::Outer(layer),
                thickness: thickness.map_or(10_000, nm),
                epsilon: l.and_then(|l| l.epsilon).filter(|e| *e > 1.0),
                ..StackLayer::empty()
            }
        };
        let mut out = vec![coat(0, Layer::F_MASK)];
        for (i, l) in all.iter().enumerate() {
            let Some(layer) = self.layers.copper(i as i32 + 1) else { return };
            out.push(StackLayer {
                kind: StackKind::Copper(layer),
                thickness: l.copper.filter(|c| *c > 0.0).map_or(35_000, nm),
                ..StackLayer::empty()
            });
            if i + 1 < all.len() {
                let is_core = count == 2 || i % 2 == 1;
                out.push(StackLayer {
                    kind: if is_core { StackKind::Core } else { StackKind::Prepreg },
                    thickness: l.thickness.map_or(0, nm),
                    epsilon: l.epsilon.filter(|e| *e > 1.0),
                    ..StackLayer::empty()
                });
            }
        }
        // The one for the back is that below the last copper.
        out.push(coat(count, Layer::B_MASK));
        let inside = out.iter().filter(|l| !matches!(l.kind, StackKind::Outer(_)));
        self.board.thickness = inside.map(|l| l.thickness).sum();
        self.board.stackup = out;
    }
}
