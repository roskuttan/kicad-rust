//! Places that other tracks stay out of if there is another way, on all layers: crystals with their
//! capacitors. Their signals are so weak that tracks under them make a clock jump.

use crate::grid::Maps;
use crate::solid::point_to_side;
use crate::task::Task;
use ecad_board::{Board, Layer};
use ecad_geom::{Rect, Vec2};
use ecad_intent::{Bus, Intent};
use ecad_roles::{BondKind, Kind, Roles};
use ecad_shape::closed;

/// So many times longer another way may be, less one, before a track goes through.
const PRICE: f64 = 10.0;

#[derive(Clone, Debug)]
pub struct Quiet {
    /// The corners of the area, counterclockwise.
    corners: Vec<Vec2>,
    bounds: Rect,
    /// The nets that belong there.
    nets: Vec<u32>,
    /// Straight ways that these need, and their layers.
    own: Vec<(u32, [Vec2; 2])>,
}

fn cross(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// The corners of the smallest area without dents around some points.
fn hull(mut points: Vec<Vec2>) -> Vec<Vec2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    let mut out: Vec<Vec2> = Vec::new();
    let back: Vec<Vec2> = points.iter().rev().copied().collect();
    for half in [points, back] {
        let first = out.len();
        for p in half {
            while out.len() >= first + 2 && cross(out[out.len() - 1] - out[out.len() - 2], p - out[out.len() - 1]) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        // The last one of a half is the first one of the other.
        out.pop();
    }
    out
}

fn corners(r: Rect) -> [Vec2; 4] {
    let (a, b) = (r.min.vec(), r.max.vec());
    [a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)]
}

impl Quiet {
    /// The crystals of a board.
    pub(crate) fn find(board: &Board, task: &Task, roles: &Roles, intent: &Intent) -> Vec<Quiet> {
        let is_weak = |p: &ecad_roles::Pad| intent.nets.get(p.net.0 as usize).is_some_and(|n| n.bus == Bus::Crystal);
        let crystals = roles.parts.iter().enumerate().filter(|(_, p)| p.kind == Kind::Crystal && p.pads.iter().any(is_weak));
        crystals.filter_map(|(i, _)| Quiet::around(board, task, roles, i as u32)).collect()
    }

    fn around(board: &Board, task: &Task, roles: &Roles, crystal: u32) -> Option<Quiet> {
        /// Capacitors further away do their work badly anyway.
        const FAR: f64 = 8e6;
        let at = |r: &ecad_roles::PadRef| board.footprints[r.part as usize].pads[r.pad as usize].position.vec();
        let loads = roles.bonds.iter().filter(|b| b.kind == BondKind::ClockLoad && b.to.part == crystal && (at(&b.from) - at(&b.to)).length() < FAR);
        let mut parts: Vec<u32> = loads.map(|b| b.from.part).chain([crystal]).collect();
        parts.sort_unstable();
        parts.dedup();
        let nodes: Vec<_> = parts.iter().flat_map(|&p| board.footprints[p as usize].pads.iter().map(|p| p.node)).collect();
        let pins: Vec<u32> = (0..task.pins.len() as u32).filter(|&p| task.pins[p as usize].node.is_some_and(|n| nodes.contains(&n))).collect();
        let boxes = pins.iter().flat_map(|&p| task.pins[p as usize].copper.iter().map(|c| c.1.bounds));
        let mut points: Vec<Vec2> = boxes.flat_map(corners).collect();
        for layer in [Layer::F_COURTYARD, Layer::B_COURTYARD] {
            let yard = closed::courtyard(&board.footprints[crystal as usize], layer).area.bounds();
            if yard.min.x < yard.max.x {
                points.extend(corners(yard));
            }
        }
        let corners = hull(points);
        if corners.len() < 3 {
            return None;
        }
        let mut nets: Vec<u32> = pins.iter().map(|&p| task.pins[p as usize].net).collect();
        nets.sort_unstable();
        nets.dedup();
        let own = nets.iter().filter(|&&n| !task.nets[n as usize].is_ground).flat_map(|&n| ways(task, n)).collect();
        Some(Quiet { bounds: Rect::of(corners.iter().map(|c| c.round())), corners, nets, own })
    }

    /// How much of a line is in it.
    fn length_in(&self, a: Vec2, b: Vec2) -> f64 {
        let (mut from, mut to) = (0.0f64, 1.0f64);
        for (i, &c) in self.corners.iter().enumerate() {
            let side = self.corners[(i + 1) % self.corners.len()] - c;
            let (at_a, at_b) = (cross(side, a - c), cross(side, b - c));
            if at_a < 0.0 && at_b < 0.0 {
                return 0.0;
            }
            if at_a < 0.0 {
                from = from.max(at_a / (at_a - at_b));
            } else if at_b < 0.0 {
                to = to.min(at_a / (at_a - at_b));
            }
        }
        (to - from).max(0.0) * (b - a).length()
    }

    /// Whether its own tracks may need a place on a layer.
    fn is_for_own(&self, layer: usize, at: Vec2) -> bool {
        const BESIDE: f64 = 400_000.0;
        self.own.iter().any(|(layers, w)| layers >> layer & 1 == 1 && point_to_side(at, w[0], w[1]) < BESIDE)
    }
}

/// The straight ways that join the pins of a net with the least length.
fn ways(task: &Task, net: u32) -> Vec<(u32, [Vec2; 2])> {
    /// Such nets have few pins. Others are supplies.
    const MOST: usize = 12;
    let pins = &task.nets[net as usize].pins;
    if pins.len() > MOST {
        return Vec::new();
    }
    let pin = |p: u32| &task.pins[p as usize];
    let mut left = pins.clone();
    let mut joined: Vec<u32> = left.pop().into_iter().collect();
    let mut out = Vec::new();
    while !left.is_empty() {
        let far = |a: u32, b: u32| (pin(a).center - pin(b).center).length();
        let pairs = joined.iter().flat_map(|&a| (0..left.len()).map(move |i| (a, i)));
        let Some((a, i)) = pairs.min_by(|x, y| far(x.0, left[x.1]).total_cmp(&far(y.0, left[y.1]))) else { break };
        let b = left.swap_remove(i);
        let (la, lb) = (pin(a).layers(), pin(b).layers());
        out.push((if la & lb != 0 { la & lb } else { la | lb }, [pin(a).center, pin(b).center]));
        joined.push(b);
    }
    out
}

/// What tracks of a net pay for being in such places, as if they were longer.
pub(crate) fn price(task: &Task, net: u32, points: &[Vec2]) -> f64 {
    if task.quiet.is_empty() {
        return 0.0;
    }
    let bounds = Rect::of(points.iter().map(|p| p.round()));
    let others = task.quiet.iter().filter(|q| q.bounds.touches(&bounds) && !q.nets.contains(&net));
    PRICE * others.map(|q| points.windows(2).map(|w| q.length_in(w[0], w[1])).sum::<f64>()).sum::<f64>()
}

/// Tells the search. It has one price for all, so the ways that a crystal needs itself stay cheap.
pub(crate) fn learn(task: &Task, maps: &mut Maps) {
    let step = maps.grid.step;
    for q in &task.quiet {
        let place = |v: f64, from: f64, count: usize| ((v - from) / step).clamp(0.0, count as f64 - 1.0);
        let (min, max) = (q.bounds.min.vec(), q.bounds.max.vec());
        let (corner, columns, rows) = (maps.grid.corner, maps.grid.columns, maps.grid.rows);
        let xs = place(min.x, corner.x, columns).ceil() as usize..=place(max.x, corner.x, columns) as usize;
        let ys = place(min.y, corner.y, rows).ceil() as usize..=place(max.y, corner.y, rows) as usize;
        for (x, y) in ys.flat_map(|y| xs.clone().map(move |x| (x, y))) {
            let at = maps.grid.point(y * columns + x);
            let far = |i: usize| cross(q.corners[(i + 1) % q.corners.len()] - q.corners[i], at - q.corners[i]);
            if (0..q.corners.len()).any(|i| far(i) < 0.0) {
                continue;
            }
            for layer in (0..task.layers.len()).filter(|&l| !q.is_for_own(l, at)) {
                let i = maps.history_at(layer, x, y);
                maps.history[i] = maps.history[i].max(PRICE as f32);
            }
        }
    }
}

/// How much of a straight track is where it does not belong.
pub fn length_inside(task: &Task, net: u32, a: Vec2, b: Vec2) -> f64 {
    task.quiet.iter().filter(|q| !q.nets.contains(&net)).map(|q| q.length_in(a, b)).sum()
}
