//! Routes whole boards by itself.
#![allow(dead_code)]

pub mod grid;
pub mod plane;
pub mod route;
pub mod search;
pub mod solid;
pub mod task;
pub mod tidy;
pub mod world;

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
pub fn copper(tidy: &tidy::Tidy<'_>, task: &task::Task) -> Copper {
    let mut out = Copper::default();
    for s in &tidy.strands {
        for p in s.points.windows(2) {
            let (a, b) = (p[0].round(), p[1].round());
            if a != b {
                let width = (2.0 * s.half).round() as Nm;
                out.tracks.push(NewTrack { a, b, width, layer: task.layers[s.layer], net: NetId(s.net) });
            }
        }
    }
    let vias = tidy.vias.iter().map(|v| {
        NewVia { at: v.at.round(), width: (2.0 * v.half).round() as Nm, drill: v.drill.round() as Nm, net: NetId(v.net) }
    });
    out.vias.extend(vias);
    out
}
