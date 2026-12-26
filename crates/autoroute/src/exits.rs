//! Where tracks have to leave pads that are as close to each other as tracks may be.
//!
//! With 0.4 mm from pad to pad and tracks of 0.2 mm that stay 0.2 mm apart, each track has to leave
//! its pad straight, on the line through its middle. One that turns aside at once is in the way of
//! its neighbour, and the search only sees that when it is too late. So the first bit in front of
//! such pads belongs to them alone.

use crate::solid::{Part, Solid};
use crate::task::{Gap, Pin, SLACK, Task, Thing};
use ecad_board::{Board, Footprint};
use ecad_geom::{Angle, Rect, Vec2};
use ecad_sexpr::NodeId;
use ecad_shape::Tree;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// A way out of a pad.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Exit {
    pub net: u32,
    pub layers: u32,
    /// The middle of the pad.
    pub from: Vec2,
    /// The end of the pad.
    pub to: Vec2,
    /// Whether tracks of other nets have to stay away.
    pub is_kept: bool,
}

/// How much of it that is, in steps of the grid. Then tracks go apart.
const KEPT: f64 = 2.0;

impl Exit {
    /// The place that is so far beyond the pad.
    pub fn beyond(&self, by: f64) -> Vec2 {
        let d = self.to - self.from;
        self.to + d.scaled(by / d.length())
    }
}

/// The direction in which a pad is longer.
fn along(pin: &Pin) -> Option<(Vec2, f64)> {
    let m = pin.middle?;
    let (x, y) = (m.half.x > 0.0, m.half.y > 0.0);
    let way = if x { Vec2::new(1.0, 0.0) } else { Vec2::new(0.0, 1.0) };
    (pin.is_pad && x != y).then(|| (way.rotated(Angle(m.turn.0)), m.half.x.max(m.half.y) + pin.width / 2.0))
}

impl Task {
    /// Finds the ways out of all pads that are so close to others, and what is kept free of them.
    pub(crate) fn find_exits(&mut self, board: &Board) {
        let step = self.grid_step();
        let boxes: Vec<Rect> = self.things.iter().map(|t| if t.is_copper { t.solid.bounds } else { Rect::EMPTY }).collect();
        let tree = Tree::new(&boxes);
        // What has a track already needs no other way out.
        let is_joined: HashSet<u32> = self.pins.iter().filter(|p| !p.is_pad).map(|p| p.group).collect();
        let middle = |f: &Footprint| {
            let sum = f.pads.iter().fold(Vec2::default(), |sum, p| sum + p.position.vec());
            sum.scaled(1.0 / f.pads.len() as f64)
        };
        let middles = board.footprints.iter().flat_map(|f| {
            let middle = middle(f);
            f.pads.iter().map(move |p| (p.node, middle))
        });
        let middles: HashMap<NodeId, Vec2> = middles.collect();
        for pin in &self.pins {
            let net = &self.nets[pin.net as usize];
            let Some((way, half)) = along(pin).filter(|_| net.pins.len() > 1) else { continue };
            let layers = pin.layers();
            let neck = net.neck_on(layers);
            let center = pin.middle.map_or(pin.center, |m| m.center);
            let mut is_tight = false;
            tree.visit(&Rect::of([center.round()]).grown(1_000_000), |i| {
                let t = &self.things[i];
                if t.net != pin.net && t.layers & layers != 0 {
                    // With less than a step to spare, tracks next to each other cannot be on the grid.
                    let gap = self.gap(t, net.class);
                    let need = neck / 2.0 + gap.track;
                    let far = t.solid.distance(center, need + step);
                    is_tight |= (-SLACK..step).contains(&(far - need)) && !t.is_behind_slot(center, center, far, need + step, neck / 2.0 + gap.air);
                }
                !is_tight
            });
            if !is_tight {
                continue;
            }
            // Chips have their pads around them, and rows of pads can be left on both sides.
            let middle = pin.node.and_then(|n| middles.get(&n)).map_or(center, |&m| m);
            let outward = (center - middle).dot(way);
            let is_kept = net.partner.is_none() && pin.joints.is_empty() && !is_joined.contains(&pin.group);
            for side in [1.0, -1.0] {
                let is_kept = is_kept && (outward * side > 0.0 || outward.abs() < half);
                self.exits.push(Exit { net: pin.net, layers, from: center, to: center + way.scaled(half * side), is_kept });
            }
        }
        let long = KEPT * step;
        // Tracks have to turn aside at once if there is something in front of the pad.
        let is_free = |e: &Exit| {
            let net = &self.nets[e.net as usize];
            let neck = net.neck_on(e.layers);
            let end = e.beyond(long + 2.0 * (neck + self.between[net.class][net.class].track));
            let mut is_free = true;
            tree.visit(&Rect::of([e.to.round(), end.round()]).grown(1_000_000), |i| {
                let t = &self.things[i];
                if t.net != e.net && t.layers & e.layers != 0 {
                    let gap = self.gap(t, net.class);
                    let need = neck / 2.0 + gap.track - SLACK;
                    let far = t.solid.distance_to_line(e.to, end, need);
                    is_free = far >= need || t.is_behind_slot(e.to, end, far, need, neck / 2.0 + gap.air);
                }
                is_free
            });
            is_free
        };
        let free: Vec<bool> = self.exits.iter().map(is_free).collect();
        let ends: Vec<Rect> = self.exits.iter().map(|e| Rect::of([e.to.round()])).collect();
        let near = Tree::new(&ends);
        let is_kept = |(i, e): (usize, &Exit)| {
            // It is only for neighbours that have to get out, too, and can do so in the same way.
            let net = &self.nets[e.net as usize];
            let (mut has_neighbour, mut are_free) = (false, free[i]);
            near.visit(&ends[i].grown(1_000_000), |j| {
                let o = &self.exits[j];
                let need = net.neck_on(e.layers) + self.between[net.class][self.nets[o.net as usize].class].track + step;
                if o.is_kept && o.net != e.net && o.layers & e.layers != 0 && (o.to - e.to).length() < need {
                    has_neighbour = true;
                    are_free &= free[j];
                }
                are_free
            });
            e.is_kept && has_neighbour && are_free
        };
        let keeps: Vec<bool> = self.exits.iter().enumerate().map(is_kept).collect();
        for (e, is_kept) in self.exits.iter_mut().zip(keeps) {
            e.is_kept = is_kept;
        }
        for e in self.exits.iter().filter(|e| e.is_kept) {
            let net = &self.nets[e.net as usize];
            let gaps: Vec<Gap> = self.between.iter().map(|b| b[net.class]).collect();
            let known = self.gaps.iter().position(|g| *g == gaps);
            let gaps = known.unwrap_or_else(|| {
                self.gaps.push(gaps);
                self.gaps.len() - 1
            }) as u32;
            let solid = Arc::new(Solid::new(vec![Part::Bar { a: e.to, b: e.beyond(long), radius: net.neck_on(e.layers) / 2.0 }]));
            // Planes need not stay away from it, like from areas.
            self.kept.push(Thing { solid, layers: e.layers, net: e.net, gaps, stops_tracks: true, stops_vias: true, is_copper: true, is_area: true, around: None, spares: 0.0 });
        }
    }
}
