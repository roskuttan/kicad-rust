//! Holes that are drilled again or widened from one side. That takes away the copper around them.

use ecad_board::{Board, Layer, LayerSet};
use ecad_geom::{Nm, parse_mm};
use ecad_sexpr::{Doc, NodeId};
use std::collections::HashMap;

const COPPER: Nm = 35_000;
const MASK: Nm = 10_000;

/// Knows the later drilling of every hole on a board.
#[derive(Clone, Debug, Default)]
pub struct Machining {
    holes: HashMap<NodeId, Vec<Cut>>,
}

#[derive(Clone, Debug)]
struct Cut {
    /// The copper layers it goes through, with the width it has there.
    layers: Vec<(Layer, Nm)>,
    size: Nm,
}

impl Machining {
    pub fn new(board: &Board) -> Machining {
        let pads = board.footprints.iter().flat_map(|f| &f.pads).map(|p| p.node);
        let nodes = board.vias.iter().map(|v| v.node).chain(pads);
        let mut stack = None;
        let mut holes = HashMap::new();
        for n in nodes {
            let cuts = cuts(board, n, &mut stack);
            if !cuts.is_empty() {
                holes.insert(n, cuts);
            }
        }
        Machining { holes }
    }

    /// The width around a hole that has no copper left on a layer. 0 if the copper is untouched.
    pub fn width(&self, hole: NodeId, layer: Layer) -> Nm {
        let cuts = self.holes.get(&hole).into_iter().flatten();
        let widths = cuts.flat_map(|c| &c.layers).filter(|(l, _)| *l == layer);
        widths.map(|w| w.1).max().unwrap_or(0)
    }

    /// The widest part of a hole that is drilled as wide as `drill` at first.
    pub fn widest(&self, hole: NodeId, drill: Nm) -> Nm {
        self.holes.get(&hole).into_iter().flatten().fold(drill, |w, c| w.max(c.size))
    }
}

fn cuts(board: &Board, node: NodeId, stack: &mut Option<Stack>) -> Vec<Cut> {
    let doc = &board.doc;
    let mut cuts = Vec::new();
    for n in doc.args(node) {
        let length = |name| doc.find(n, name).and_then(|v| length(doc, v)).unwrap_or(0);
        match doc.head(n) {
            Some("backdrill" | "tertiary_drill") => {
                let ends = doc.find(n, "layers");
                let end = |i| Layer::from_name(&doc.text(doc.arg(ends?, i)?));
                let (Some(from), Some(to), size) = (end(0), end(1), length("size")) else { continue };
                let has = |l| board.layers.iter().any(|d| d.layer == l);
                let layers = if has(from) && has(to) { LayerSet::copper_span(from, to) } else { LayerSet::EMPTY };
                cuts.push(Cut { layers: layers.iter().map(|l| (l, size)).collect(), size });
            }
            Some(side @ ("front_post_machining" | "back_post_machining")) => {
                let kind = doc.arg(n, 0).map_or("", |k| doc.raw(k));
                let size = length("size");
                if !matches!(kind, "counterbore" | "countersink") || size <= 0 {
                    continue;
                }
                let angle = doc.find(n, "angle").and_then(|a| doc.raw(doc.arg(a, 0)?).parse().ok());
                let angle = angle.filter(|&a: &f64| kind == "countersink" && a > 0.0).unwrap_or(0.0);
                let taper = (angle * std::f64::consts::PI / 360.0).tan();
                let mut depth = length("depth");
                if depth <= 0 && taper > 0.0 {
                    // A cone without a depth ends in a point.
                    depth = (size as f64 / 2.0 / taper) as Nm;
                }
                let surface = if side.starts_with('f') { Layer::F_CU } else { Layer::B_CU };
                let stack = stack.get_or_insert_with(|| Stack::new(board));
                let reached = stack.copper().map(|l| (l, stack.distance(surface, l)));
                let reached = reached.filter(|&(_, d)| d < depth);
                let layers = reached.map(|(l, d)| (l, (size - (2.0 * d as f64 * taper) as Nm).max(0)));
                cuts.push(Cut { layers: layers.collect(), size });
            }
            _ => {}
        }
    }
    cuts
}

fn length(doc: &Doc, node: NodeId) -> Option<Nm> {
    parse_mm(doc.raw(doc.arg(node, 0)?))
}

/// How thick the copper is and what lies between, from the front to the back.
struct Stack {
    levels: Vec<(Option<Layer>, Nm)>,
}

impl Stack {
    fn new(board: &Board) -> Stack {
        let doc = &board.doc;
        let setup = doc.find(doc.root(), "setup");
        if let Some(stackup) = setup.and_then(|n| doc.find(n, "stackup")) {
            let levels = doc.find_all(stackup, "layer").filter_map(|n| {
                let layer = Layer::from_name(&doc.text(doc.arg(n, 0)?));
                let sheets = doc.find_all(n, "thickness").filter_map(|t| length(doc, t));
                layer.is_none_or(Layer::is_copper).then(|| (layer, sheets.sum()))
            });
            return Stack { levels: levels.collect() };
        }
        let mut copper: Vec<Layer> = board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
        copper.sort_by_key(|l| l.copper_depth());
        let masks = board.layers.iter().filter(|l| matches!(l.layer, Layer::F_MASK | Layer::B_MASK));
        let solid = COPPER * copper.len() as Nm + MASK * masks.count() as Nm;
        let between = (board.thickness - solid) / (copper.len() as Nm - 1).max(1);
        let levels = copper.into_iter().flat_map(|l| [(None, between), (Some(l), COPPER)]).skip(1);
        Stack { levels: levels.collect() }
    }

    fn copper(&self) -> impl Iterator<Item = Layer> {
        self.levels.iter().filter_map(|l| l.0)
    }

    /// From the outside of the surface to the middle of an inner layer.
    fn distance(&self, surface: Layer, layer: Layer) -> Nm {
        let place = |l| self.levels.iter().position(|level| level.0 == Some(l));
        let (Some(a), Some(b)) = (place(surface), place(layer)) else { return Nm::MAX };
        if a == b {
            return 0;
        }
        let part = |&(l, thick): &(Option<Layer>, Nm)| match l {
            Some(l) if l == layer && !l.is_outer_copper() => thick / 2,
            _ => thick,
        };
        self.levels[a.min(b)..=a.max(b)].iter().map(part).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_copper_away_as_deep_as_it_goes() {
        let board = Board::parse(
            r#"(kicad_pcb (version 20260206) (general (thickness 1.6))
            (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
            (via (at 0 0) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu") (backdrill (size 0.6) (layers "B.Cu" "In2.Cu")))
            (via (at 5 0) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu")
              (front_post_machining countersink (size 2) (depth 0.6) (angle 90)))
            (via (at 9 0) (size 0.8) (drill 0.4) (layers "F.Cu" "B.Cu")))"#,
        )
        .unwrap();
        let m = Machining::new(&board);
        let widths = |i: usize| {
            let layers = [Layer::F_CU, Layer::inner(1).unwrap(), Layer::inner(2).unwrap(), Layer::B_CU];
            layers.map(|l| m.width(board.vias[i].node, l))
        };
        assert_eq!(widths(0), [0, 0, 600_000, 600_000]);
        // Through 35 µm of copper, 486 µm of board and half of the inner copper.
        assert_eq!(widths(1), [2_000_000, 921_669, 0, 0]);
        assert_eq!(widths(2), [0; 4]);
        assert_eq!(m.widest(board.vias[1].node, 400_000), 2_000_000);
    }
}
