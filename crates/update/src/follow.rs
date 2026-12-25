//! Lets tracks, vias, drawings and zones follow the pads that they are connected to.

use crate::report::{Change, Note, NoteKind, What};
use crate::run::Nets;
use ecad_board::{Board, Edit, EditError, Layer, LayerSet, NetId, Zone};
use ecad_geom::Rect;
use ecad_rules::Item;
use ecad_sexpr::NodeId;
use ecad_shape::item::Outlines;
use ecad_shape::{Shape, Tree};
use std::collections::HashSet;

const MAX_ERROR: ecad_geom::Nm = 5_000;

/// What is connected with what, as it was before the update. New footprints are not on the board
/// itself, and replaced ones keep their pads where they were, so this still holds after it.
pub struct Joined {
    clusters: Vec<Cluster>,
    zones: Vec<Poured>,
}

struct Wire {
    node: NodeId,
    kind: &'static str,
    net: String,
}

#[derive(Default)]
struct Cluster {
    pads: Vec<NodeId>,
    wires: Vec<Wire>,
}

struct Poured {
    node: NodeId,
    net: String,
    /// The pads on the same net that its copper touches.
    pads: Vec<NodeId>,
}

struct Part<'a> {
    item: Item<'a>,
    node: NodeId,
    net: NetId,
    layers: LayerSet,
}

impl Joined {
    pub fn new(board: &Board) -> Joined {
        let copper =
            |layers: LayerSet| -> LayerSet { layers.iter().filter(|l| l.is_copper()).collect() };
        let mut parts: Vec<Part> = Vec::new();
        for f in &board.footprints {
            for p in &f.pads {
                parts.push(Part {
                    item: Item::Pad(f, p),
                    node: p.node,
                    net: p.net,
                    layers: copper(p.layers),
                });
            }
        }
        let pads = parts.len();
        parts.extend(board.tracks.iter().map(|t| {
            let layers = LayerSet::of(&[t.layer]);
            Part { item: Item::Track(t), node: t.node, net: t.net, layers }
        }));
        parts.extend(board.vias.iter().map(|v| Part {
            item: Item::Via(v),
            node: v.node,
            net: v.net,
            layers: v.layers(),
        }));
        parts.extend(board.shapes.iter().map(|s| Part {
            item: Item::Shape(None, s),
            node: s.node,
            net: s.net,
            layers: copper(s.layers),
        }));
        parts.retain(|p| !p.layers.is_empty());
        let pads = parts.iter().take(pads).filter(|p| matches!(p.item, Item::Pad(..))).count();

        let outlines = Outlines::without_rules(board, MAX_ERROR);
        let boxes: Vec<Rect> = parts.iter().map(|p| bounds(&outlines, p)).collect();
        let tree = Tree::new(&boxes);
        let mut groups = Groups::new(parts.len());
        for (i, a) in parts.iter().enumerate() {
            for j in tree.find(&boxes[i]) {
                let b = &parts[j];
                // Pads do not take a net from each other.
                if j <= i || (j < pads && a.net != b.net) || groups.top(i) == groups.top(j) {
                    continue;
                }
                let touch = (a.layers & b.layers)
                    .iter()
                    .any(|l| outlines.shape(a.item, l).touches(&outlines.shape(b.item, l), 0));
                if touch {
                    groups.join(i, j);
                }
            }
        }
        let name = |net: NetId| board.nets[net.0 as usize].clone();
        let mut clusters: Vec<Cluster> = Vec::new();
        let mut number = vec![usize::MAX; parts.len()];
        for (i, p) in parts.iter().enumerate() {
            let top = groups.top(i);
            if number[top] == usize::MAX {
                number[top] = clusters.len();
                clusters.push(Cluster::default());
            }
            let cluster = &mut clusters[number[top]];
            let kind = match p.item {
                Item::Pad(..) => {
                    cluster.pads.push(p.node);
                    continue;
                }
                Item::Track(_) => "track",
                Item::Via(_) => "via",
                _ => "drawing",
            };
            cluster.wires.push(Wire { node: p.node, kind, net: name(p.net) });
        }

        let touched = |z: &Zone| -> Vec<NodeId> {
            let mut out = Vec::new();
            for layer in z.layers.iter().filter(|l| l.is_copper()) {
                let area = outlines.shape(Item::Zone(None, z), layer);
                for i in tree.find(&area.bounds()) {
                    let p = &parts[i];
                    if i < pads
                        && p.net == z.net
                        && p.layers.contains(layer)
                        && !out.contains(&p.node)
                        && area.touches(&outlines.shape(p.item, layer), 0)
                    {
                        out.push(p.node);
                    }
                }
            }
            out
        };
        let zones = board.zones.iter().filter(|z| {
            z.keepout.is_none() && z.net != NetId::NONE && z.layers.iter().any(Layer::is_copper)
        });
        let zones =
            zones.map(|z| Poured { node: z.node, net: name(z.net), pads: touched(z) }).collect();
        Joined { clusters, zones }
    }

    /// Gives everything its new net after those of the pads have changed.
    pub fn follow(
        &self,
        e: &mut Edit,
        nets: &Nets,
        changes: &mut Vec<Change>,
        notes: &mut Vec<Note>,
    ) -> Result<(), EditError> {
        let mut rewire = |e: &mut Edit, node, item, from: &str, to: &str| {
            let what = What::Rewired { item, from: from.to_owned(), to: to.to_owned() };
            changes.push(Change {
                component: None,
                node: Some(node),
                reference: String::new(),
                what,
            });
            e.set_net(node, to)
        };
        let mut done = HashSet::new();
        for c in &self.clusters {
            if !c.pads.iter().any(|p| nets.changed(*p)) {
                continue;
            }
            let mut names = c.pads.iter().filter_map(|&p| nets.of_pad(p)).filter(|n| !n.is_empty());
            let Some(first) = names.next() else { continue };
            // Where pads of several nets are joined, only the user knows which one is meant.
            if names.any(|n| n != first) {
                continue;
            }
            for w in &c.wires {
                done.insert(w.node);
                if w.net != first {
                    rewire(e, w.node, w.kind, &w.net, first)?;
                }
            }
        }
        let mut unknown = |node, item, net: &str| {
            let kind = NoteKind::UnknownNet { item, net: net.to_owned() };
            notes.push(Note { component: None, node: Some(node), reference: String::new(), kind });
        };
        for w in self.clusters.iter().flat_map(|c| &c.wires) {
            if w.net.is_empty() || done.contains(&w.node) || nets.in_schematic(&w.net) {
                continue;
            }
            match nets.renamed(&w.net) {
                Some(to) => rewire(e, w.node, w.kind, &w.net, to)?,
                None if w.kind == "via" => unknown(w.node, w.kind, &w.net),
                None => {}
            }
        }
        for z in &self.zones {
            if nets.in_schematic(&z.net) || nets.is_part_of_known(&z.net) {
                continue;
            }
            let of_pad = z
                .pads
                .iter()
                .filter_map(|&p| nets.of_pad(p))
                .find(|n| !n.is_empty() && *n != z.net);
            match of_pad.or_else(|| nets.renamed(&z.net)) {
                Some(to) => rewire(e, z.node, "zone", &z.net, to)?,
                None => unknown(z.node, "zone", &z.net),
            }
        }
        Ok(())
    }
}

fn bounds(outlines: &Outlines, p: &Part) -> Rect {
    let of = |l| -> Rect { Shape::bounds(&outlines.shape(p.item, l)) };
    match p.item {
        // Can have another shape on each layer.
        Item::Pad(..) | Item::Via(_) => p.layers.iter().map(of).fold(Rect::EMPTY, Rect::union),
        _ => p.layers.iter().next().map_or(Rect::EMPTY, of),
    }
}

/// Which items belong together.
struct Groups(Vec<usize>);

impl Groups {
    fn new(count: usize) -> Groups {
        Groups((0..count).collect())
    }

    fn top(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.top(a), self.top(b));
        self.0[a.max(b)] = a.min(b);
    }
}
