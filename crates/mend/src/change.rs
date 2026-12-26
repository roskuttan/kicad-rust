//! What copper differs between two states of a board.

use ecad_board::{Board, Layer, NetId};
use ecad_geom::{Nm, Pt};
use ecad_sexpr::NodeId;
use std::collections::{BTreeMap, BTreeSet};

/// A via is worth this much track, in nanometres, when repairs are compared.
const VIA: f64 = 3e6;
/// A way around that is this much longer is no repair any more, in nanometres and as a factor.
const LONGEST: (f64, f64) = (30e6, 4.0);
/// Tracks shorter than this are only a rest of something.
const TINY: f64 = 100_000.0;

/// Tracks and vias by what they look like.
#[derive(Clone, Copy, PartialEq)]
struct Copper {
    ends: [Pt; 2],
    width: Nm,
    /// Of vias.
    drill: Nm,
    layers: [Layer; 2],
    net: NetId,
    is_via: bool,
}

#[derive(Clone, Copy, Default)]
struct Size {
    length: f64,
    tracks: usize,
    vias: usize,
}

impl Size {
    fn is_none(self) -> bool {
        self.tracks + self.vias == 0
    }

    fn cost(self) -> f64 {
        self.length + VIA * self.vias as f64
    }

    fn words(self) -> String {
        let vias = if self.vias == 1 { "1 via".to_owned() } else { format!("{} vias", self.vias) };
        let track = format!("{:.1} mm of track", self.length / 1e6);
        match (self.tracks, self.vias) {
            (0, _) => vias,
            (_, 0) => track,
            _ => format!("{track} and {vias}"),
        }
    }
}

pub(crate) struct Change {
    /// On the old board.
    pub gone: Vec<NodeId>,
    /// On the new one.
    pub new: Vec<NodeId>,
    sizes: [Size; 2],
    nets: BTreeSet<String>,
    /// The new size, if only one track or via changed it.
    sized: Option<Copper>,
}

fn copper(board: &Board) -> BTreeMap<NodeId, Copper> {
    let tracks = board.tracks.iter().map(|t| {
        let (ends, layers) = ([t.start, t.end], [t.layer; 2]);
        (t.node, Copper { ends, width: t.width, drill: 0, layers, net: t.net, is_via: false })
    });
    let vias = board.vias.iter().map(|v| {
        let (ends, layers) = ([v.position; 2], [v.top, v.bottom]);
        (
            v.node,
            Copper {
                ends,
                width: v.largest_size(),
                drill: v.drill,
                layers,
                net: v.net,
                is_via: true,
            },
        )
    });
    tracks.chain(vias).collect()
}

fn size<'a>(all: impl Iterator<Item = &'a Copper>) -> Size {
    all.fold(Size::default(), |mut sum, c| {
        sum.length += c.ends[0].distance(c.ends[1]);
        *if c.is_via { &mut sum.vias } else { &mut sum.tracks } += 1;
        sum
    })
}

impl Change {
    pub fn between(old_board: &Board, new_board: &Board) -> Change {
        let [old, new] = [old_board, new_board].map(copper);
        let gone: BTreeMap<_, _> = old.iter().filter(|(n, c)| new.get(n) != Some(c)).collect();
        let come: BTreeMap<_, _> = new.iter().filter(|(n, c)| old.get(n) != Some(c)).collect();
        let name = |board: &Board, c: &Copper| {
            let name = board.nets.get(c.net.0 as usize).map_or("", String::as_str);
            let short = name.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(name);
            short.replace("{slash}", "/")
        };
        let of_old = gone.values().map(|c| name(old_board, c));
        let nets = of_old.chain(come.values().map(|c| name(new_board, c))).collect();
        let sized = match (gone.iter().next(), come.iter().next()) {
            (Some((a, _)), Some((b, c))) if a == b && gone.len() == 1 && come.len() == 1 => {
                Some(**c)
            }
            _ => None,
        };
        Change {
            sizes: [size(gone.values().copied()), size(come.values().copied())],
            gone: gone.into_keys().copied().collect(),
            new: come.into_keys().copied().collect(),
            nets,
            sized,
        }
    }

    pub fn cost(&self) -> f64 {
        self.sizes[1].cost() - self.sizes[0].cost()
    }

    /// Whether the new way is so long that nobody would call it a repair.
    pub fn is_detour(&self) -> bool {
        let [old, new] = self.sizes;
        !old.is_none() && new.cost() > old.cost() * LONGEST.1 + LONGEST.0
    }

    /// A sentence with the numbers.
    pub fn words(&self) -> String {
        let [old, new] = self.sizes;
        let nets: Vec<&str> = self.nets.iter().map(String::as_str).collect();
        let nets = match &nets[..] {
            [many @ .., last] if !many.is_empty() => format!("{} and {last}", many.join(", ")),
            _ => nets.concat(),
        };
        let mm = |v: Nm| f64::from(v) / 1e6;
        match self.sized {
            Some(c) if c.is_via => {
                let (size, hole) = (mm(c.width), mm(c.drill));
                return format!("Makes the via {size} mm wide, with a hole of {hole} mm.");
            }
            Some(c) => return format!("Makes the track {} mm wide.", mm(c.width)),
            None => {}
        }
        match (old.is_none(), new.is_none()) {
            (_, true) if old.vias == 0 && old.length < TINY => {
                "Takes away a tiny rest of a track, which nothing needs.".to_owned()
            }
            (_, true) => format!("Takes away {}, which nothing needs.", old.words()),
            (true, _) => format!("Joins {nets} with {}.", new.words()),
            _ => format!("Lays {nets} anew here: {} instead of {}.", new.words(), old.words()),
        }
    }
}
