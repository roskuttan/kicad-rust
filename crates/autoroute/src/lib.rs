//! Routes whole boards by itself.
#![allow(dead_code)]

pub mod grid;
pub mod plane;
pub mod route;
pub mod search;
pub mod solid;
pub mod task;

use ecad_board::{Board, EditError, Layer, NetId};
use ecad_geom::{Nm, Pt, format_mm};
use ecad_sexpr::NodeId;

/// Tracks and vias to add to a board.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copper {
    pub tracks: Vec<NewTrack>,
    pub vias: Vec<NewVia>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewTrack {
    pub a: Pt,
    pub b: Pt,
    pub width: Nm,
    pub layer: Layer,
    pub net: NetId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewVia {
    pub at: Pt,
    pub width: Nm,
    pub drill: Nm,
    pub net: NetId,
}

/// Takes all tracks and vias off a board that are not locked.
pub fn strip(board: &mut Board) -> Result<(), EditError> {
    let tracks = board.tracks.iter().filter(|t| !t.locked).map(|t| t.node);
    let vias = board.vias.iter().filter(|v| !v.locked).map(|v| v.node);
    let nodes: Vec<NodeId> = tracks.chain(vias).collect();
    board.edit("Remove tracks", |e| e.delete(&nodes))
}

impl Copper {
    pub fn add_to(&self, board: &mut Board) -> Result<(), EditError> {
        let names = board.nets.clone();
        board.edit("Route", |e| {
            for t in &self.tracks {
                let at = |p: Pt| format!("{} {}", format_mm(p.x), format_mm(p.y));
                let (width, layer) = (format_mm(t.width), t.layer.name());
                let text = format!("(segment (start {}) (end {}) (width {width}) (layer \"{layer}\"))", at(t.a), at(t.b));
                let node = e.add(&text)?;
                e.set_net(node, &names[t.net.0 as usize])?;
            }
            for v in &self.vias {
                let (x, y, size, drill) = (format_mm(v.at.x), format_mm(v.at.y), format_mm(v.width), format_mm(v.drill));
                let text = format!("(via (at {x} {y}) (size {size}) (drill {drill}) (layers \"F.Cu\" \"B.Cu\"))");
                let node = e.add(&text)?;
                e.set_net(node, &names[v.net.0 as usize])?;
            }
            Ok(())
        })
    }

    /// Millimetres of track.
    pub fn length(&self) -> f64 {
        self.tracks.iter().map(|t| t.a.distance(t.b)).sum::<f64>() / 1e6
    }
}

/// The copper of a routed board.
pub fn copper(router: &route::Router<'_>) -> Copper {
    let task = router.task;
    let mut out = Copper::default();
    for (n, route) in router.routes.iter().enumerate() {
        let net = NetId(n as u32);
        let class = task.nets.get(n).map(|net| &task.classes[net.class]);
        for w in &route.wires {
            let runs = router.runs(n as u32, w);
            let (last, count) = (runs.len().saturating_sub(1), runs.len());
            for (i, run) in runs.into_iter().enumerate() {
                match run {
                    route::Run::Via { at } => {
                        let size = class.expect("a routed net has a class").via;
                        out.vias.push(NewVia { at: at.round(), width: size.width as Nm, drill: size.drill as Nm, net });
                    }
                    route::Run::Track { layer, thin, mut points } => {
                        let width = if thin { task.nets[n].neck } else { class.expect("a routed net has a class").width };
                        let center = |pin: Option<u32>| {
                            let pin = &task.pins[pin? as usize];
                            (pin.is_pad && pin.width < 3.0 * width).then_some(pin.center)
                        };
                        if i == 0 && let Some(c) = center(w.pins[0]) {
                            points.insert(0, c);
                        }
                        if i == last && let Some(c) = center(w.pins[1]) {
                            points.push(c);
                        }
                        let _ = count;
                        for p in route::straightened(points).windows(2) {
                            let (a, b) = (p[0].round(), p[1].round());
                            if a != b {
                                out.tracks.push(NewTrack { a, b, width: width as Nm, layer: task.layers[layer], net });
                            }
                        }
                    }
                }
            }
        }
    }
    out.vias.sort_by_key(|v| (v.net.0, v.at.x, v.at.y));
    out.vias.dedup();
    out
}
