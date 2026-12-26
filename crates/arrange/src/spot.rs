//! The best free place for one part, found by looking at all of them.

use crate::alike::along;
use crate::problem::{Place, Problem, Shape, shifted};
use crate::state::{SLACK, State};
use ecad_geom::{Nm, Pt, Rect, pt};

/// Places are looked at in steps of at least this, and at most so many along the longer side.
const STEP: Nm = 100_000;
const MOST: Nm = 500;
/// So many of the best are looked at more closely.
const CLOSER: usize = 24;

/// The cells that other parts cover as a whole. They rule out most places at once.
struct Taken {
    from: Pt,
    cell: Nm,
    columns: usize,
    rows: usize,
    /// How many cells are taken left of and above each corner, for both sides.
    sums: [Vec<u32>; 2],
}

impl Taken {
    /// Without some parts.
    fn new(state: &State, except: &[(usize, u8)], from: Pt, cell: Nm, columns: usize, rows: usize) -> Taken {
        let mut taken = Taken { from, cell, columns, rows, sums: Default::default() };
        let problem = state.problem;
        for side in 0..2 {
            let mut cells = vec![false; columns * rows];
            for (j, &place) in state.places.iter().enumerate().filter(|(j, _)| except.iter().all(|e| e.0 != *j)) {
                for r in &problem.shape(j, place).boxes[side] {
                    // From the first whole cell to the last one.
                    let r = shifted(r, place.at);
                    let [x0, y0] = [taken.column(r.min.x + cell - 1), taken.row(r.min.y + cell - 1)];
                    let [x1, y1] = [taken.column(r.max.x), taken.row(r.max.y)];
                    for y in y0..y1 {
                        cells[y * columns + x0.min(x1)..y * columns + x1].fill(true);
                    }
                }
            }
            let mut sums = vec![0; (columns + 1) * (rows + 1)];
            for y in 0..rows {
                let mut line = 0;
                for x in 0..columns {
                    line += u32::from(cells[y * columns + x]);
                    sums[(y + 1) * (columns + 1) + x + 1] = sums[y * (columns + 1) + x + 1] + line;
                }
            }
            taken.sums[side] = sums;
        }
        taken
    }

    fn column(&self, x: Nm) -> usize {
        ((x - self.from.x).div_euclid(self.cell)).clamp(0, self.columns as Nm) as usize
    }

    fn row(&self, y: Nm) -> usize {
        ((y - self.from.y).div_euclid(self.cell)).clamp(0, self.rows as Nm) as usize
    }

    /// Whether a box surely shares area with a part.
    fn hits(&self, side: usize, r: &Rect) -> bool {
        let r = r.grown(-SLACK);
        let (x0, y0) = (self.column(r.min.x), self.row(r.min.y));
        let (x1, y1) = (self.column(r.max.x + self.cell - 1), self.row(r.max.y + self.cell - 1));
        let at = |x: usize, y: usize| self.sums[side][y * (self.columns + 1) + x];
        x0 < x1 && y0 < y1 && at(x1, y1) + at(x0, y0) > at(x0, y1) + at(x1, y0)
    }
}

/// Finds places where a part is in nobody's way, the best ones for its short connections. `rate`
/// says what a place costs. `mates` move along, each one in its
/// own channel, which may be turned.
fn free_places(state: &mut State, i: usize, mates: &[(u32, u8)], poses: &[u8], rate: impl Fn(&State, Place) -> f64) -> Vec<(f64, Place)> {
    let problem = state.problem;
    let bounds = problem.region.bounds;
    let (w, h) = bounds.size();
    let step = ((w.max(h) as Nm / MOST) / STEP + 1) * STEP;
    let mut best: Vec<(f64, Place)> = Vec::new();
    let own = state.places[i].at;
    let all: Vec<(usize, u8)> = std::iter::once((i, 0)).chain(mates.iter().map(|&(j, q)| (j as usize, q))).collect();
    let start: Vec<Place> = all.iter().map(|a| state.places[a.0]).collect();
    let round = |v: Nm| v.div_euclid(step) * step;
    let from = pt(round(bounds.min.x), round(bounds.min.y));
    let taken = Taken::new(state, &all, from, step, (w as Nm / step) as usize + 2, (h as Nm / step) as usize + 2);
    for &pose in poses {
        // Copies have the same drawing.
        let shapes: Vec<&Shape> = all.iter().map(|&(_, q)| &problem.parts[i].shapes[usize::from((pose & 4) | ((pose + q) & 3))]).collect();
        for y in (from.y..=bounds.max.y).step_by(step as usize) {
            for x in (from.x..=bounds.max.x).step_by(step as usize) {
                let place = Place { at: pt(x, y), pose };
                let is_inside = |k: usize, at: Pt| {
                    shapes[k].inside.iter().all(|(side, r)| problem.outside(all[k].0, place, *side as usize, &shifted(r, at)) == 0)
                };
                let is_taken = |shape: &Shape, at: Pt| {
                    (0..2).any(|side| shape.boxes[side].iter().any(|r| taken.hits(side, &shifted(r, at))))
                };
                let by = place.at - own;
                let there = |k: usize| along(start[k], by, pose, all[k].1);
                let is_good = (0..all.len()).all(|k| is_inside(k, there(k).at) && !is_taken(shapes[k], there(k).at));
                if !is_good || !(0..all.len()).all(|k| state.is_free(all[k].0, there(k))) {
                    continue;
                }
                let cost = rate(state, place);
                if best.len() < CLOSER || cost < best[best.len() - 1].0 {
                    let at = best.partition_point(|b| b.0 <= cost);
                    best.insert(at, (cost, place));
                    best.truncate(CLOSER);
                }
            }
        }
    }
    best
}

/// What the wires of a part would be about, each to the nearest pin of its net.
fn wires(state: &State, i: usize, place: Place) -> f64 {
    let problem = state.problem;
    let part = &problem.parts[i];
    let shape = &part.shapes[place.pose as usize];
    let mut sum = 0.0;
    for (k, pin) in shape.pins.iter().enumerate() {
        let Some(net) = problem.layout.pins[part.first_pin as usize + k].net else { continue };
        let others = problem.pins_of[net as usize].iter().map(|&p| problem.owner[p as usize]);
        let others = others.filter(|o| o.0 as usize != i);
        let far = |o: (u32, u32)| state.pin(o.0 as usize, o.1 as usize).distance(pin.at + place.at);
        let near = others.map(far).fold(f64::INFINITY, f64::min);
        sum += if near.is_finite() { near / 1e6 } else { 0.0 };
    }
    sum
}

/// The best free place of a part among all others, or `None` if there is no room for it. `mates` move
/// along. Gives the whole change.
pub fn best_spot(state: &mut State, i: usize, mates: &[(u32, u8)]) -> Option<Vec<(u32, Place)>> {
    let own = state.places[i].pose & 4;
    let may_flip = state.problem.parts[i].flip.is_some();
    let poses: Vec<u8> = (0..8).filter(|p| may_flip || p & 4 == own).collect();
    let rate = |s: &State, place: Place| s.pulls_at(i, place) + wires(s, i, place);
    let near = free_places(state, i, mates, &poses, rate);
    let (old, overlap) = (state.places[i].at, state.cost.overlap);
    let mut best: Option<(f64, Vec<(u32, Place)>)> = None;
    for (_, place) in near {
        let follow = |&(j, q): &(u32, u8)| (j, along(state.places[j as usize], place.at - old, place.pose, q));
        let change: Vec<(u32, Place)> = std::iter::once((i as u32, place)).chain(mates.iter().map(follow)).collect();
        let cost = state.try_places(&change);
        // Copies of the part may be in each other's way.
        let is_free = mates.is_empty() || cost.overlap <= overlap;
        let cost = cost.wires + cost.pulls;
        state.undo();
        if is_free && best.as_ref().is_none_or(|b| cost < b.0) {
            best = Some((cost, change));
        }
    }
    best.map(|b| b.1)
}

/// The free place where a pin of a part is nearest to a point.
pub fn spot_near(state: &mut State, i: usize, pin: usize, target: Pt) -> Option<Place> {
    let own = state.places[i].pose & 4;
    let poses: Vec<u8> = (0..8).filter(|p| p & 4 == own).collect();
    let shapes = &state.problem.parts[i].shapes;
    let rate = |s: &State, place: Place| {
        let at = shapes[place.pose as usize].pins[pin].at + place.at;
        // Of places as near, the one with the shorter wires.
        at.distance(target) / 1e6 + 0.1 * wires(s, i, place)
    };
    free_places(state, i, &[], &poses, rate).first().map(|b| b.1)
}

/// Finds free places for the parts that are in the way or not on the board, the large ones first.
/// Those that find none stay. Ends early when `goes_on` says so.
pub fn make_legal(problem: &Problem, state: &mut State, goes_on: &dyn Fn() -> bool) {
    for _ in 0..3 {
        if state.cost.is_legal() {
            return;
        }
        let is_bad = |s: &mut State, i: usize| s.outside_of(i) > 0.0 || !s.in_the_way(i).is_empty();
        let mut bad: Vec<usize> = (0..problem.parts.len()).filter(|&i| !problem.parts[i].is_fixed && is_bad(state, i)).collect();
        // The small ones find other places more easily.
        bad.sort_by(|&a, &b| problem.parts[a].area.total_cmp(&problem.parts[b].area));
        for i in bad {
            if !goes_on() {
                return;
            }
            if !is_bad(state, i) {
                continue;
            }
            let mates: Vec<(u32, u8)> = problem.alike.mates(i, &state.places).collect();
            let mut change = best_spot(state, i, &mates);
            if change.is_none() && !mates.is_empty() {
                // Rather not alike than in the way.
                change = best_spot(state, i, &[]);
            }
            if let Some(change) = change {
                state.try_places(&change);
                state.keep();
            }
        }
    }
    state.refresh();
}
