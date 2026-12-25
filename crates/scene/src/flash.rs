//! Which copper layers a plated hole has a ring on.

use ecad_board::{Board, Layer, LayerSet, NetId, Pad, PadKind, PadShape, Unconnected, Via};
use ecad_sexpr::NodeId;
use ecad_geom::{MM, Pt};
use std::collections::HashMap;

const CELL: i32 = 2 * MM;

/// Tells on which layers pads and vias have copper.
///
/// Knows the ends of all tracks by net, layer and place, and all plated holes by net and place.
#[derive(Default)]
pub struct Copper {
    tracks: HashMap<(NetId, Layer, i32, i32), Vec<Pt>>,
    holes: HashMap<(NetId, i32, i32), Vec<Hole>>,
    /// Half the size of the largest hole's copper.
    reach: i32,
}

struct Hole {
    node: NodeId,
    at: Pt,
    radius: i32,
    drill: i32,
    rule: Unconnected,
    ends: (Layer, Layer),
    layers: LayerSet,
    footprint: Option<u32>,
}

/// A plated hole that may lose its copper on some layers.
struct Ring<'a> {
    node: NodeId,
    rule: &'a Unconnected,
    /// Layers where a zone joins it.
    zones: LayerSet,
    /// Its first and last layer.
    ends: (Layer, Layer),
    net: NetId,
    at: Pt,
    size: i32,
    drill: i32,
    footprint: Option<u32>,
}

impl Hole {
    /// Whether its copper on `layer` depends on what touches it there.
    fn may_go(&self, layer: Layer) -> bool {
        match self.rule {
            Unconnected::Keep => false,
            Unconnected::KeepEnds | Unconnected::EndsOnly => layer != self.ends.0 && layer != self.ends.1,
            _ => true,
        }
    }
}

impl Copper {
    pub fn new(board: &Board) -> Copper {
        let any = board.vias.iter().any(|v| v.unconnected != Unconnected::Keep)
            || board
                .footprints
                .iter()
                .any(|f| f.pads.iter().any(|p| p.unconnected != Unconnected::Keep));
        let mut ends = Copper::default();
        if !any {
            return ends;
        }
        for t in &board.tracks {
            for p in [t.start, t.end] {
                let key = (t.net, t.layer, p.x.div_euclid(CELL), p.y.div_euclid(CELL));
                ends.tracks.entry(key).or_default().push(p);
            }
        }
        let vias = board.vias.iter().map(|v| {
            let hole = Hole {
                node: v.node,
                at: v.position,
                radius: v.size_on(v.top) / 2,
                drill: v.drill / 2,
                rule: v.unconnected.clone(),
                ends: (v.top, v.bottom),
                layers: v.layers(),
                footprint: None,
            };
            (v.net, hole)
        });
        let pads = board.footprints.iter().enumerate().flat_map(|(f, fp)| {
            fp.pads.iter().filter(|p| p.kind == PadKind::ThroughHole).map(move |p| {
                let size = p.stack.on(Layer::F_CU).size;
                let hole = Hole {
                    node: p.node,
                    at: p.position,
                    radius: size.x.min(size.y) / 2,
                    drill: p.drill.map_or(0, |d| d.size.x.min(d.size.y) / 2),
                    rule: p.unconnected.clone(),
                    ends: (Layer::F_CU, Layer::B_CU),
                    layers: p.layers,
                    footprint: Some(f as u32),
                };
                (p.net, hole)
            })
        });
        for (net, hole) in vias.chain(pads) {
            ends.reach = ends.reach.max(hole.radius);
            let key = (net, hole.at.x.div_euclid(CELL), hole.at.y.div_euclid(CELL));
            ends.holes.entry(key).or_default().push(hole);
        }
        ends
    }

    pub fn has_via(&self, v: &Via, layer: Layer) -> bool {
        let ring = Ring {
            node: v.node,
            rule: &v.unconnected,
            zones: v.zone_layers.unwrap_or(LayerSet::EMPTY),
            ends: (v.top, v.bottom),
            net: v.net,
            at: v.position,
            size: v.size_on(layer),
            drill: v.drill,
            footprint: None,
        };
        self.has_copper(&ring, layer)
    }

    /// `footprint` is the index of the pad's footprint.
    pub fn has_pad(&self, footprint: u32, p: &Pad, layer: Layer) -> bool {
        let copper = p.stack.on(layer);
        match (p.kind, p.drill) {
            // A mechanical hole as large as its pad has no copper left.
            (PadKind::Mechanical, Some(d)) => {
                let covered = d.size.x >= copper.size.x
                    && copper.offset == Pt::default()
                    && match copper.shape {
                        PadShape::Circle => !d.slot,
                        PadShape::Oval => d.size.y >= copper.size.y,
                        _ => false,
                    };
                !covered
            }
            (PadKind::ThroughHole, _) => {
                let ring = Ring {
                    node: p.node,
                    rule: &p.unconnected,
                    zones: p.zone_layers.unwrap_or(LayerSet::EMPTY),
                    ends: (Layer::F_CU, Layer::B_CU),
                    net: p.net,
                    at: p.position,
                    size: copper.size.x.max(copper.size.y),
                    drill: p.drill.map_or(0, |d| d.size.x.min(d.size.y)),
                    footprint: Some(footprint),
                };
                self.has_copper(&ring, layer)
            }
            _ => true,
        }
    }

    fn has_copper(&self, r: &Ring, layer: Layer) -> bool {
        let is_end = layer == r.ends.0 || layer == r.ends.1;
        match r.rule {
            Unconnected::Keep => true,
            Unconnected::EndsOnly => is_end,
            Unconnected::KeepEnds if is_end => true,
            _ => r.zones.contains(layer) || self.touches(r, layer),
        }
    }

    fn touches(&self, r: &Ring, layer: Layer) -> bool {
        let radius = r.size / 2;
        let track = cells(r.at, radius).any(|(x, y)| {
            self.tracks
                .get(&(r.net, layer, x, y))
                .is_some_and(|ends| ends.iter().any(|&p| p.distance(r.at) <= radius as f64))
        });
        // A hole of the same net that reaches this one keeps the ring. Rings that may go do not
        // count, only their holes do. "No net" connects nothing.
        track
            || (r.net != NetId::NONE
                && cells(r.at, radius + self.reach).any(|(x, y)| {
                    self.holes.get(&(r.net, x, y)).is_some_and(|holes| {
                        holes.iter().any(|h| {
                            h.node != r.node
                                && h.layers.contains(layer)
                                && (h.footprint.is_none() || h.footprint != r.footprint)
                                && !(h.footprint.is_some() && r.footprint.is_some() && h.may_go(layer))
                                && h.at.distance(r.at)
                                    < (if h.may_go(layer) { h.drill } else { h.radius } + r.drill / 2) as f64
                        })
                    })
                }))
    }
}

fn cells(at: Pt, radius: i32) -> impl Iterator<Item = (i32, i32)> {
    let range = move |v: i32| (v - radius).div_euclid(CELL)..=(v + radius).div_euclid(CELL);
    range(at.x).flat_map(move |x| range(at.y).map(move |y| (x, y)))
}
