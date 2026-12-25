//! Which copper layers a plated hole has a ring on.

use ecad_board::{Board, Layer, LayerSet, NetId, Unconnected};
use ecad_geom::{MM, Pt};
use std::collections::HashMap;

const CELL: i32 = 2 * MM;

/// Ends of all tracks, by net, layer and place.
pub(crate) struct Ends(HashMap<(NetId, Layer, i32, i32), Vec<Pt>>);

impl Ends {
    pub fn new(board: &Board) -> Ends {
        let any = board.vias.iter().any(|v| v.unconnected != Unconnected::Keep)
            || board
                .footprints
                .iter()
                .any(|f| f.pads.iter().any(|p| p.unconnected != Unconnected::Keep));
        let mut map: HashMap<_, Vec<Pt>> = HashMap::new();
        if any {
            for t in &board.tracks {
                for p in [t.start, t.end] {
                    let key = (t.net, t.layer, p.x.div_euclid(CELL), p.y.div_euclid(CELL));
                    map.entry(key).or_default().push(p);
                }
            }
        }
        Ends(map)
    }

    fn near(&self, net: NetId, layer: Layer, at: Pt, radius: i32) -> bool {
        let cells = |v: i32| (v - radius).div_euclid(CELL)..=(v + radius).div_euclid(CELL);
        cells(at.x).any(|x| {
            cells(at.y).any(|y| {
                self.0
                    .get(&(net, layer, x, y))
                    .is_some_and(|ends| ends.iter().any(|&p| p.distance(at) <= radius as f64))
            })
        })
    }

    /// Whether there is copper on `layer`. `ends` are the hole's first and last layers.
    pub fn has_copper(
        &self,
        rule: &Unconnected,
        zones: LayerSet,
        ends: (Layer, Layer),
        layer: Layer,
        net: NetId,
        at: Pt,
        size: i32,
    ) -> bool {
        let is_end = layer == ends.0 || layer == ends.1;
        match rule {
            Unconnected::Keep => true,
            Unconnected::EndsOnly => is_end,
            Unconnected::KeepEnds if is_end => true,
            _ => zones.contains(layer) || self.near(net, layer, at, size / 2),
        }
    }
}
