//! What the advice needs to know of the copper on a board, ready for quick questions.

use crate::mm;
use crate::sheet::Sheet;
use ecad_board::{Board, Layer, LayerSet, NetId, PadKind, Track, Via};
use ecad_geom::{MM, Nm, Pt, Rect};
use ecad_roles::{Kind, NetKind, Roles};
use ecad_shape::Tree;
use ecad_shape::item::poured;
use std::collections::HashMap;

/// A plated hole: a via or a pad.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hole {
    pub at: Pt,
    pub net: NetId,
    /// Places of the first and last layer it joins.
    pub first: usize,
    pub last: usize,
    pub drill: Nm,
}

impl Hole {
    pub fn joins(&self, a: usize, b: usize) -> bool {
        self.first <= a.min(b) && a.max(b) <= self.last
    }
}

/// A straight piece of a track.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Piece {
    pub net: NetId,
    /// Its place in [`Picture::layers`].
    pub layer: usize,
    pub a: Pt,
    pub b: Pt,
    pub width: Nm,
}

impl Piece {
    /// The place on its middle line that is nearest to a point.
    pub fn nearest(&self, p: Pt) -> Pt {
        let (dx, dy) = (f64::from(self.b.x - self.a.x), f64::from(self.b.y - self.a.y));
        let along = f64::from(p.x - self.a.x) * dx + f64::from(p.y - self.a.y) * dy;
        let t = along / (dx * dx + dy * dy).max(1.0);
        crate::sheet::between(self.a, self.b, t.clamp(0.0, 1.0))
    }

    /// From its middle line to a point, in nanometres.
    pub fn distance(&self, p: Pt) -> f64 {
        crate::sheet::distance_to_line(p, self.a, self.b)
    }
}

/// A capacitor between two nets that hold their voltage.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cap {
    pub at: Pt,
    pub nets: (NetId, NetId),
    /// Its footprint, by its place on the board.
    pub part: u32,
}

/// Points that can be asked for the nearest one.
#[derive(Default)]
pub struct Near<T> {
    pub all: Vec<T>,
    tree: Tree,
}

impl<T> Near<T> {
    pub fn new(all: Vec<T>, at: impl Fn(&T) -> Pt) -> Near<T> {
        let boxes: Vec<Rect> = all.iter().map(|t| Rect::of([at(t)])).collect();
        Near { tree: Tree::new(&boxes), all }
    }

    /// The nearest one that `fits`, up to `limit` millimetres away.
    pub fn nearest(
        &self,
        p: Pt,
        limit: f64,
        at: impl Fn(&T) -> Pt,
        fits: impl Fn(&T) -> bool,
    ) -> Option<(f64, &T)> {
        let mut reach = limit.min(1.0);
        loop {
            let mut best: Option<(f64, &T)> = None;
            self.tree.visit(&Rect::of([p]).grown((reach * f64::from(MM)) as Nm), |i| {
                let one = &self.all[i];
                let d = mm(at(one), p);
                if d <= reach && best.is_none_or(|b| d < b.0) && fits(one) {
                    best = Some((d, one));
                }
                true
            });
            if best.is_some() || reach >= limit {
                return best;
            }
            reach = (reach * 2.5).min(limit);
        }
    }
}

pub struct Picture {
    /// Copper layers from the front to the back.
    pub layers: Vec<Layer>,
    pub sheets: Vec<Sheet>,
    /// Layers that are mostly ground or supply.
    pub is_plane: Vec<bool>,
    pub holes: Near<Hole>,
    pub caps: Near<Cap>,
    /// Tracks by net.
    pub tracks: Vec<Vec<Track>>,
    /// The same tracks with curves made straight, by net.
    pub pieces: Vec<Vec<Piece>>,
    /// Vias by net.
    pub vias: Vec<Vec<Hole>>,
}

/// The part of the board that a layer of copper has to cover to count as a plane.
const PLANE: f64 = 0.5;

impl Picture {
    /// `area` is that of the board, in square millimetres.
    pub fn of(board: &Board, roles: &Roles, area: f64) -> Picture {
        let mut layers: Vec<Layer> =
            board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
        layers.sort_by_key(|l| l.copper_depth());
        let place: HashMap<Layer, usize> =
            layers.iter().enumerate().map(|(i, &l)| (l, i)).collect();
        let holds = |net: NetId| matches!(roles.kind(net), NetKind::Ground | NetKind::Supply);
        let sheets: Vec<Sheet> = layers
            .iter()
            .map(|&layer| {
                let zones = board.zones.iter().filter(|z| z.layers.contains(layer) && holds(z.net));
                Sheet::new(zones.map(|z| (z.net, poured(z, layer))))
            })
            .collect();
        let is_plane = sheets.iter().map(|s| s.area() > PLANE * area && !s.is_empty()).collect();

        let mut tracks: Vec<Vec<Track>> = vec![Vec::new(); board.nets.len()];
        for t in &board.tracks {
            tracks[t.net.0 as usize].push(t.clone());
        }
        let pieces = tracks.iter().map(|all| pieces(all, &layers)).collect();
        let mut vias: Vec<Vec<Hole>> = vec![Vec::new(); board.nets.len()];
        let mut holes = Vec::new();
        for v in &board.vias {
            let ends = (place.get(&v.top), place.get(&v.bottom));
            let (Some(&a), Some(&b)) = ends else { continue };
            let hole = Hole {
                at: v.position,
                net: v.net,
                first: a.min(b),
                last: a.max(b),
                drill: v.drill,
            };
            vias[v.net.0 as usize].push(hole);
            holes.push(hole);
        }
        let last = layers.len().saturating_sub(1);
        for p in board.footprints.iter().flat_map(|f| &f.pads) {
            let is_plated =
                p.kind != PadKind::Mechanical && (p.layers & LayerSet::ALL_COPPER).len() > 1;
            if let Some(drill) = p.drill.filter(|_| is_plated) {
                holes.push(Hole {
                    at: p.position,
                    net: p.net,
                    first: 0,
                    last,
                    drill: drill.size.x.min(drill.size.y),
                });
            }
        }
        let caps =
            roles.parts.iter().enumerate().filter(|(_, p)| p.kind == Kind::Capacitor).filter_map(
                |(i, part)| {
                    let pads = &board.footprints[i].pads;
                    let [a, b] = part.pads.as_slice() else { return None };
                    let at = middle(pads[0].position, pads[1].position);
                    (holds(a.net) && holds(b.net) && a.net != b.net).then_some(Cap {
                        at,
                        nets: (a.net, b.net),
                        part: i as u32,
                    })
                },
            );
        let caps = Near::new(caps.collect(), |c: &Cap| c.at);
        Picture {
            layers,
            sheets,
            is_plane,
            holes: Near::new(holes, |h| h.at),
            caps,
            tracks,
            pieces,
            vias,
        }
    }

    /// A via as a hole, unless it is on layers that the board does not have.
    pub fn via(&self, v: &Via) -> Option<Hole> {
        let (a, b) = (self.place(v.top)?, self.place(v.bottom)?);
        Some(Hole { at: v.position, net: v.net, first: a.min(b), last: a.max(b), drill: v.drill })
    }

    pub fn place(&self, layer: Layer) -> Option<usize> {
        self.layers.iter().position(|&l| l == layer)
    }

    /// The nearest hole of a net that joins two layers.
    pub fn hole(
        &self,
        near: Pt,
        net: NetId,
        layers: (usize, usize),
        limit: f64,
    ) -> Option<(f64, &Hole)> {
        self.holes.nearest(near, limit, |h| h.at, |h| h.net == net && h.joins(layers.0, layers.1))
    }

    /// The nearest capacitor between two nets.
    pub fn cap(&self, near: Pt, a: NetId, b: NetId, limit: f64) -> Option<(f64, &Cap)> {
        self.caps.nearest(near, limit, |c| c.at, |c| c.nets == (a, b) || c.nets == (b, a))
    }
}

pub fn pieces(tracks: &[Track], layers: &[Layer]) -> Vec<Piece> {
    let each = tracks.iter().filter_map(|t| Some((t, layers.iter().position(|&l| l == t.layer)?)));
    let cut = |(t, layer): (&Track, usize)| {
        let points = crate::run::points(t);
        let (net, width) = (t.net, t.width);
        points.windows(2).map(|p| Piece { net, layer, a: p[0], b: p[1], width }).collect::<Vec<_>>()
    };
    each.flat_map(cut).collect()
}

pub fn middle(a: Pt, b: Pt) -> Pt {
    crate::sheet::between(a, b, 0.5)
}
