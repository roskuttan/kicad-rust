//! Holes that are drilled again or widened from one side. That takes away the copper around them.

use crate::stack::Stack;
use ecad_board::{Board, Layer, LayerSet};
use ecad_geom::{Nm, parse_mm};
use ecad_sexpr::{Doc, NodeId};
use std::collections::HashMap;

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

pub(crate) fn length(doc: &Doc, node: NodeId) -> Option<Nm> {
    parse_mm(doc.raw(doc.arg(node, 0)?))
}
