//! Which copper layers a plated hole has a ring on.

use ecad_board::{Board, Layer, LayerSet, NetId, PadKind, Unconnected};
use ecad_sexpr::NodeId;
use ecad_geom::{MM, Pt};
use std::collections::HashMap;

const CELL: i32 = 2 * MM;

/// Ends of all tracks by net, layer and place, and all plated holes by net and place.
#[derive(Default)]
pub(crate) struct Ends {
    tracks: HashMap<(NetId, Layer, i32, i32), Vec<Pt>>,
    holes: HashMap<(NetId, i32, i32), Vec<Hole>>,
    /// Half the size of the largest hole's copper.
    reach: i32,
}

struct Hole {
    node: NodeId,
    at: Pt,
    radius: i32,
    layers: LayerSet,
    footprint: Option<u32>,
}

/// A plated hole that may lose its copper on some layers.
pub(crate) struct Ring<'a> {
    pub node: NodeId,
    pub rule: &'a Unconnected,
    /// Layers where a zone joins it.
    pub zones: LayerSet,
    /// Its first and last layer.
    pub ends: (Layer, Layer),
    pub net: NetId,
    pub at: Pt,
    pub size: i32,
    pub footprint: Option<u32>,
}

impl Ends {
    pub fn new(board: &Board) -> Ends {
        let any = board.vias.iter().any(|v| v.unconnected != Unconnected::Keep)
            || board
                .footprints
                .iter()
                .any(|f| f.pads.iter().any(|p| p.unconnected != Unconnected::Keep));
        let mut ends = Ends::default();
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

    pub fn has_copper(&self, r: &Ring, layer: Layer) -> bool {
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
        // Rings of the same net that touch keep each other. "No net" connects nothing.
        track
            || (r.net != NetId::NONE
                && cells(r.at, radius + self.reach).any(|(x, y)| {
                    self.holes.get(&(r.net, x, y)).is_some_and(|holes| {
                        holes.iter().any(|h| {
                            h.node != r.node
                                && h.layers.contains(layer)
                                && (h.footprint.is_none() || h.footprint != r.footprint)
                                && h.at.distance(r.at) < (h.radius + radius) as f64
                        })
                    })
                }))
    }
}

fn cells(at: Pt, radius: i32) -> impl Iterator<Item = (i32, i32)> {
    let range = move |v: i32| (v - radius).div_euclid(CELL)..=(v + radius).div_euclid(CELL);
    range(at.x).flat_map(move |x| range(at.y).map(move |y| (x, y)))
}
