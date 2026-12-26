//! Second bridges for pads that hang on too few spokes of a plane.
//!
//! Where others are in the way, a plane reaches a pad on fewer sides than the rules want. A short
//! track across the gap helps, wherever the plane has copper on the other side of it.

use crate::solid::{Outline, Solid};
use crate::task::{Joint, Pin, Task};
use crate::tidy::Tidy;
use crate::world::Piece;
use ecad_board::{Board, NetId};
use ecad_geom::{Angle, Vec2};
use ecad_poly::{Polygon, PolySet};
use rayon::prelude::*;
use std::collections::HashMap;

/// A track may go this far into a plane to find room for its end.
const FAR: f64 = 600_000.0;
const STEP: f64 = 20_000.0;
/// The largest step along the line around a pad on which spokes are looked for.
const FINE: f64 = 30_000.0;

/// The filled copper of planes, by zone and layer.
type Fills = HashMap<(usize, usize), Outline>;

/// Tracks that are to be added to a board whose planes are filled.
pub fn bridges(task: &Task, board: &Board, tidy: &Tidy<'_>) -> Vec<Piece> {
    let is_wanted = |p: &&Pin| !task.nets[p.net as usize].pins.is_empty();
    let all = task.pins.iter().filter(is_wanted).flat_map(|p| p.joints.iter().map(move |j| (p, j)));
    let joints: Vec<(&Pin, &Joint)> = all.filter(|(p, j)| j.wanted > 0 && !j.spokes.is_empty() && j.gap > 0.0 && task.nets[p.net as usize].barred >> j.layer & 1 == 0).collect();
    let mut places: Vec<(usize, usize)> = (0..task.planes.len()).flat_map(|p| (0..task.layers.len()).map(move |l| (p, l))).collect();
    places.retain(|&(p, l)| task.planes[p].layers >> l & 1 == 1);
    let fills: Fills = places.into_par_iter().map(|(p, l)| ((p, l), fill_of(task, board, p, l))).collect();
    let mut lines: HashMap<(NetId, usize), Vec<(Vec2, Vec2)>> = HashMap::new();
    for t in &board.tracks {
        if let Some(l) = task.layers.iter().position(|l| *l == t.layer) {
            lines.entry((t.net, l)).or_default().push((t.start.vec(), t.end.vec()));
        }
    }
    let found = joints.par_iter().map(|(pin, joint)| {
        let lines = lines.get(&(NetId(pin.net), joint.layer)).map_or(&[][..], |l| l);
        Site { task, tidy, pin, joint, fills: &fills }.bridges(lines)
    });
    found.collect::<Vec<_>>().into_iter().flatten().collect()
}

fn fill_of(task: &Task, board: &Board, plane: usize, layer: usize) -> Outline {
    let fills = board.zones[task.planes[plane].zone].fills.iter().filter(|f| f.layer == task.layers[layer]);
    let polygons = fills.map(|f| Polygon { outline: ecad_shape::item::ring_of(&f.outline), holes: Vec::new() });
    let mut set = PolySet { polygons: polygons.collect() };
    // Cuts that lead to holes would look like edges.
    set.unfracture();
    Outline::new(&set)
}

/// A pad in a plane.
struct Site<'a> {
    task: &'a Task,
    tidy: &'a Tidy<'a>,
    pin: &'a Pin,
    joint: &'a Joint,
    fills: &'a Fills,
}

impl Site<'_> {
    fn bridges(&self, lines: &[(Vec2, Vec2)]) -> Vec<Piece> {
        let (Some(pad), Some(fill)) = (self.pin.on(self.joint.layer), self.fills.get(&(self.joint.plane as usize, self.joint.layer))) else {
            return Vec::new();
        };
        let center = self.joint.spokes[0].0;
        let middle = self.joint.gap / 2.0;
        // Most pads have all their spokes, which is seen quickly.
        let is_there = |s: &&(Vec2, Vec2)| edge(pad, s.0, s.1 - s.0, middle).is_some_and(|p| fill.contains(p));
        if self.joint.spokes.iter().filter(is_there).count() >= self.joint.wanted {
            return Vec::new();
        }
        let mut spokes = spokes(pad, fill, center, middle);
        // With no spoke at all, tracks join the pad.
        if spokes.is_empty() {
            return Vec::new();
        }
        let is_in = |p: Vec2| pad.distance(p, self.joint.gap) <= middle;
        let near = pad.bounds.grown(self.joint.gap as i32);
        for &(a, b) in lines.iter().filter(|l| near.contains(l.0.round()) || near.contains(l.1.round())) {
            let (from, to) = if is_in(a) { (a, b) } else { (b, a) };
            // As with KiCad, tracks to other pads do not count.
            if is_in(from) && !is_in(to) && fill.contains(to) {
                spokes.extend(edge(pad, from, to - from, middle));
            }
        }
        let usual = self.joint.width.max(self.thinnest());
        let neck = usual.min(self.task.nets[self.pin.net as usize].neck[self.joint.layer]);
        let mut out = Vec::new();
        while spokes.len() < self.joint.wanted {
            let new = [usual, neck].iter().find_map(|&w| self.best(pad, fill, center, &spokes, w, true));
            let Some((piece, at)) = new else { break };
            spokes.push(at);
            out.push(piece);
        }
        if spokes.len() < self.joint.wanted {
            // With no room for another one, a wider one conducts as well.
            let most = self.pin.width.max(neck);
            let widths = [2.0, 1.6, 1.3, 1.0].map(|f| (f * usual).min(most));
            let wider = widths.into_iter().chain([neck]).find_map(|w| self.best(pad, fill, center, &spokes, w, false));
            out.extend(wider.map(|w| w.0));
        }
        out
    }

    fn thinnest(&self) -> f64 {
        self.task.classes[self.task.nets[self.pin.net as usize].class].thinnest[self.joint.layer]
    }

    /// The best track across the gap, and where it crosses. It is one apart from the others, or along
    /// one of them.
    fn best(&self, pad: &Solid, fill: &Outline, center: Vec2, spokes: &[Vec2], width: f64, is_apart: bool) -> Option<(Piece, Vec2)> {
        let joint = self.joint;
        let half = width / 2.0;
        let mut starts = vec![center];
        for part in [0.3, 0.6] {
            starts.extend(joint.spokes.iter().map(|s| s.0 + (s.1 - s.0).scaled(part)).filter(|&p| pad.distance(p, 1.0) == 0.0));
        }
        let mut best: Option<(f64, Piece, Vec2)> = None;
        for &from in &starts {
            for turn in 0..16 {
                let way = Vec2::new(1.0, 0.0).rotated(Angle(22.5 * turn as f64));
                let Some(across) = edge(pad, from, way, joint.gap / 2.0) else { continue };
                let apart = spokes.iter().map(|s| (*s - across).length()).fold(f64::INFINITY, f64::min);
                if (apart > half + joint.width) != is_apart {
                    continue;
                }
                let least = (across - from).length();
                let Some(to) = self.end(fill, from, way, least, half) else { continue };
                let long = (to - from).length() - least;
                let odd = if turn % 2 == 0 { 0.0 } else { 100_000.0 };
                let cost = long + odd + if is_apart { -0.3 * apart.min(1e6) } else { apart };
                if best.as_ref().is_some_and(|b| b.0 <= cost) {
                    continue;
                }
                let piece = Piece { net: self.pin.net, layers: 1 << joint.layer, a: from, b: to, half, drill: 0.0 };
                if self.tidy.world.fits(&piece) && !self.cuts_others(&piece, across) {
                    best = Some((cost, piece, across));
                }
            }
        }
        best.map(|b| (b.1, b.2))
    }

    /// Where a track is well inside of a plane.
    fn end(&self, fill: &Outline, from: Vec2, way: Vec2, least: f64, half: f64) -> Option<Vec2> {
        // In thin parts of a plane, the end may stick out a bit.
        let need = half.min(self.thinnest() / 2.0) * 0.9;
        let steps = (1..=(FAR / STEP) as usize).map(|i| from + way.scaled(least + i as f64 * STEP));
        steps.map(|p| p.round().vec()).find(|&p| fill.contains(p) && fill.distance_to_sides(p, need) >= need)
    }

    /// Whether a track would push back the plane of another net.
    fn cuts_others(&self, piece: &Piece, from: Vec2) -> bool {
        let others = self.fills.iter().filter(|(k, _)| k.1 == self.joint.layer && self.task.planes[k.0].net != piece.net);
        others.into_iter().any(|(k, fill)| {
            let need = self.task.planes[k.0].clearance + piece.half;
            fill.contains(from) || fill.distance_to_line(from, piece.b, need) < need
        })
    }
}

/// Where a line from inside of a pad has some distance to the pad.
fn edge(pad: &Solid, from: Vec2, way: Vec2, far: f64) -> Option<Vec2> {
    let long = way.length();
    if long == 0.0 {
        return None;
    }
    let size = pad.bounds.size();
    let at = |t: f64| from + way.scaled(t / long);
    let (mut low, mut high) = (0.0, size.0 as f64 + size.1 as f64 + 2.0 * far);
    while high - low > 200.0 {
        let middle = (low + high) / 2.0;
        if pad.distance(at(middle), 2.0 * far) < far { low = middle } else { high = middle }
    }
    Some(at(high))
}

/// The middles of the spokes that a plane really has, on a line around the pad.
fn spokes(pad: &Solid, fill: &Outline, center: Vec2, far: f64) -> Vec<Vec2> {
    let size = pad.bounds.size();
    let around = 2.0 * (size.0 + size.1) as f64 + 8.0 * far;
    let count = ((around / FINE) as usize).clamp(64, 2_000);
    let at = |i: usize| edge(pad, center, Vec2::new(1.0, 0.0).rotated(Angle(360.0 * i as f64 / count as f64)), far);
    let points: Vec<Vec2> = (0..count).filter_map(at).collect();
    let is_copper: Vec<bool> = points.iter().map(|&p| fill.contains(p)).collect();
    let Some(first) = is_copper.iter().position(|c| !c) else { return points };
    let mut out = Vec::new();
    let mut run: Vec<Vec2> = Vec::new();
    for i in (first..first + points.len()).map(|i| i % points.len()) {
        if is_copper[i] {
            run.push(points[i]);
        } else if !run.is_empty() {
            out.push(run[run.len() / 2]);
            run.clear();
        }
    }
    out.extend(run.get(run.len() / 2).copied());
    out
}
