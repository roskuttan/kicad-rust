//! The copper of one net as a web of resistors.

use crate::flow::Web;
use crate::run::points;
use crate::sheet::between;
use crate::{Advisor, mm};
use ecad_board::{Board, Layer, LayerSet, NetId};
use ecad_connect::{Piece, pieces_touch};
use ecad_geom::{MM, Nm, Pt, Rect};
use ecad_poly::PolySet;
use ecad_roles::PadRef;
use ecad_sexpr::NodeId;
use ecad_shape::item::{pad_copper, poured};
use ecad_shape::{Shape, Tree};
use ecad_signal::current::{Bar, Barrel, PLATING};
use std::collections::HashMap;
use std::sync::Arc;

/// A stretch of a track between two places where something else touches it.
#[derive(Clone, Debug)]
pub struct Stretch {
    pub track: NodeId,
    pub layer: Layer,
    pub bar: Bar,
    pub points: Vec<Pt>,
    /// In millimetres.
    pub length: f64,
    /// Its place in [`Web::bars`].
    pub number: usize,
}

pub struct Copper {
    pub web: Web,
    pub pads: HashMap<PadRef, u32>,
    /// The pieces of poured copper.
    pub areas: Vec<u32>,
    pub stretches: Vec<Stretch>,
    /// Where each track starts, in the order of the picture.
    pub starts: Vec<u32>,
    /// The vias with their resistors, one from each layer to the next.
    pub vias: Vec<(Pt, Barrel, usize)>,
}

/// Copper is this warm when it matters, in degrees Celsius.
const WARM: f64 = 50.0;
/// How far a curve may be off.
const ERROR: Nm = 5000;
/// How often a track is asked whether it lies in poured copper, in millimetres.
const STEP: f64 = 0.4;
/// Places on a track that are closer than this are one, in millimetres.
const SAME: f64 = 0.01;

/// The nearest place on a path: how far away it is, and how far along the path, in millimetres.
fn nearest(path: &[Pt], p: Pt) -> (f64, f64) {
    let mut best = (f64::MAX, 0.0);
    let mut done = 0.0;
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        let length = mm(a, b);
        let (dx, dy) = (f64::from(b.x - a.x), f64::from(b.y - a.y));
        let along = f64::from(p.x - a.x) * dx + f64::from(p.y - a.y) * dy;
        let t = (along / (dx * dx + dy * dy).max(1.0)).clamp(0.0, 1.0);
        let d = mm(p, between(a, b, t));
        if d < best.0 {
            best = (d, done + t * length);
        }
        done += length;
    }
    best
}

impl Advisor {
    /// Puts the copper of a net together. `None` if an area of it was never filled.
    pub(crate) fn copper(&self, board: &Board, net: NetId) -> Option<Copper> {
        let stack = &self.lines.stack;
        let mut web = Web::default();
        let tracks = &self.picture.tracks[net.0 as usize];
        let paths: Vec<(Vec<Pt>, f64)> = tracks
            .iter()
            .map(points)
            .map(|p| {
                let length = crate::run::length(&p);
                (p, length)
            })
            .collect();
        // Where each track is touched: how far along, and by which node.
        let mut touches: Vec<Vec<(f64, u32)>> =
            paths.iter().map(|p| vec![(0.0, web.node()), (p.1, web.node())]).collect();
        let starts: Vec<u32> = touches.iter().map(|t| t[0].1).collect();
        let boxes: Vec<Rect> = tracks
            .iter()
            .zip(&paths)
            .map(|(t, p)| Rect::of(p.0.iter().copied()).grown(t.width / 2))
            .collect();
        let tree = Tree::new(&boxes);

        for (i, t) in tracks.iter().enumerate() {
            for (end, p) in [t.start, t.end].into_iter().enumerate() {
                let node = touches[i][end].1;
                tree.visit(&Rect::of([p]).grown(t.width / 2), |j| {
                    if j != i && tracks[j].layer == t.layer {
                        let (away, along) = nearest(&paths[j].0, p);
                        // Their edges touch.
                        if away * f64::from(MM) < f64::from((t.width + tracks[j].width) / 2) {
                            touches[j].push((along, node));
                        }
                    }
                    true
                });
            }
        }

        let mut zones: Vec<(Piece, u32)> = Vec::new();
        for (zone, z) in board.zones.iter().enumerate().filter(|(_, z)| z.net == net) {
            let before = zones.len();
            for layer in z.layers.iter().filter(|l| l.is_copper()) {
                let fill = poured(z, layer).polygons;
                for (index, p) in fill.into_iter().enumerate() {
                    let copper = Arc::new(PolySet { polygons: vec![p] }.into());
                    zones.push((Piece { zone, net, layer, index, copper }, web.node()));
                }
            }
            if zones.len() == before {
                return None;
            }
        }
        for (i, a) in zones.iter().enumerate() {
            for b in zones[..i].iter().filter(|b| pieces_touch(&a.0, &b.0)) {
                web.join(a.1, b.1);
            }
        }
        for (piece, node) in &zones {
            tree.visit(&piece.copper.bounds(), |i| {
                if tracks[i].layer == piece.layer {
                    let (path, length) = &paths[i];
                    let count = (length / STEP).ceil().max(1.0);
                    for k in 0..=count as usize {
                        let along = length * k as f64 / count;
                        let at = crate::around::at_place(path, along).map_or(path[0], |a| a.0);
                        if piece.copper.contains(at) {
                            touches[i].push((along, *node));
                        }
                    }
                }
                true
            });
        }

        let mut vias = Vec::new();
        // What a via has on each layer, to find the pads that it is in.
        let mut rings: Vec<(Layer, Shape, u32)> = Vec::new();
        for v in board.vias.iter().filter(|v| v.net == net) {
            let Some(hole) = self.picture.via(v) else { continue };
            let mut last: Option<(Layer, u32)> = None;
            for &layer in &self.picture.layers[hole.first..=hole.last] {
                let node = web.node();
                let radius = v.size_on(layer) / 2;
                let shape = Shape::Circle { center: v.position, radius };
                tree.visit(&shape.bounds(), |i| {
                    let (away, along) = nearest(&paths[i].0, v.position);
                    // Their edges touch.
                    let reach = f64::from(radius + tracks[i].width / 2);
                    if tracks[i].layer == layer && away * f64::from(MM) < reach {
                        touches[i].push((along, node));
                    }
                    true
                });
                for (piece, other) in zones.iter().filter(|z| z.0.layer == layer) {
                    if piece.copper.touches(&shape, 0) {
                        web.join(node, *other);
                    }
                }
                rings.push((layer, shape, node));
                if let Some((above, other)) = last {
                    let barrel = Barrel {
                        hole: f64::from(v.drill) / f64::from(MM) - 2.0 * PLATING,
                        plating: PLATING,
                        length: stack.distance(above, layer).unwrap_or(0.2),
                    };
                    let number = web.bar(other, node, barrel.ohms(WARM));
                    vias.push((v.position, barrel, number));
                }
                last = Some((layer, node));
            }
        }

        let ring_boxes: Vec<Rect> = rings.iter().map(|r| r.1.bounds()).collect();
        let ring_tree = Tree::new(&ring_boxes);
        let mut pads = HashMap::new();
        for &r in &self.roles.nets[net.0 as usize].pads {
            let p = &board.footprints[r.part as usize].pads[r.pad as usize];
            let node = web.node();
            pads.insert(r, node);
            let layers = if p.drill.is_some() { LayerSet::ALL_COPPER } else { p.layers };
            let mut last: Option<*const _> = None;
            let mut shape = Shape::Group(Vec::new());
            for &layer in self.picture.layers.iter().filter(|&&l| layers.contains(l)) {
                let copper = p.stack.on(layer);
                if last != Some(std::ptr::from_ref(copper)) {
                    shape = Shape::Group(pad_copper(p, copper, ERROR));
                    last = Some(std::ptr::from_ref(copper));
                }
                ring_tree.visit(&shape.bounds(), |i| {
                    let (on, ring, other) = &rings[i];
                    if *on == layer && shape.touches(ring, 0) {
                        web.join(node, *other);
                    }
                    true
                });
                tree.visit(&shape.bounds(), |i| {
                    let path = &paths[i];
                    if tracks[i].layer != layer {
                        return true;
                    }
                    let (start, end) = (path.0[0], path.0[path.0.len() - 1]);
                    let (starts, ends) = (shape.contains(start), shape.contains(end));
                    if starts {
                        touches[i].push((0.0, node));
                    }
                    if ends {
                        touches[i].push((path.1, node));
                    }
                    if !starts && !ends {
                        let along = nearest(&path.0, p.position).1;
                        let at = crate::around::at_place(&path.0, along).map_or(start, |a| a.0);
                        let here = Shape::Circle { center: at, radius: tracks[i].width / 2 };
                        if shape.touches(&here, 0) {
                            touches[i].push((along, node));
                        }
                    }
                    true
                });
                for (piece, other) in zones.iter().filter(|z| z.0.layer == layer) {
                    if piece.copper.touches(&shape, 0) {
                        web.join(node, *other);
                    }
                }
            }
        }

        let mut stretches = Vec::new();
        for (i, t) in tracks.iter().enumerate() {
            let bar = Bar {
                width: f64::from(t.width) / f64::from(MM),
                thickness: stack.thickness(t.layer),
                is_inner: !matches!(t.layer, Layer::F_CU | Layer::B_CU),
            };
            touches[i].sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in touches[i].windows(2) {
                let length = w[1].0 - w[0].0;
                if length < SAME {
                    web.join(w[0].1, w[1].1);
                    continue;
                }
                let number = web.bar(w[0].1, w[1].1, length * bar.ohms_per_mm(WARM));
                stretches.push(Stretch {
                    track: t.node,
                    layer: t.layer,
                    bar,
                    points: crate::run::part(&paths[i].0, w[0].0, w[1].0),
                    length,
                    number,
                });
            }
        }
        let areas = zones.iter().map(|z| z.1).collect();
        Some(Copper { web, pads, areas, stretches, starts, vias })
    }
}
