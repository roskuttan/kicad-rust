//! The best free place for one part, found by looking at all of them.

use crate::problem::{Place, Problem, shifted};
use crate::state::State;
use ecad_geom::{Nm, Pt, pt};

/// Places are looked at in steps of at least this, and at most so many along the longer side.
const STEP: Nm = 100_000;
const MOST: Nm = 500;
/// So many of the best are looked at more closely.
const CLOSER: usize = 24;

/// Finds places where a part is in nobody's way, the best ones for its short connections. `rate`
/// says what a place costs.
fn free_places(state: &mut State, i: usize, poses: &[u8], rate: impl Fn(&State, Place) -> f64) -> Vec<(f64, Place)> {
    let problem = state.problem;
    let bounds = problem.region.bounds;
    let (w, h) = bounds.size();
    let step = ((w.max(h) as Nm / MOST) / STEP + 1) * STEP;
    let mut best: Vec<(f64, Place)> = Vec::new();
    for &pose in poses {
        let shape = &problem.parts[i].shapes[pose as usize];
        let round = |v: Nm| v.div_euclid(step) * step;
        for y in (round(bounds.min.y)..=bounds.max.y).step_by(step as usize) {
            for x in (round(bounds.min.x)..=bounds.max.x).step_by(step as usize) {
                let place = Place { at: pt(x, y), pose };
                let is_inside = shape.inside.iter().all(|(side, r)| problem.region.outside(*side as usize, &shifted(r, place.at)) == 0);
                if !is_inside || !state.is_free(i, place) {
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

/// The best free place of a part among all others, or `None` if there is no room for it.
pub fn best_spot(state: &mut State, i: usize, both_sides: bool) -> Option<Place> {
    let own = state.places[i].pose & 4;
    let poses: Vec<u8> = (0..8).filter(|p| both_sides || p & 4 == own).collect();
    let rate = |s: &State, place: Place| s.pulls_at(i, place) + wires(s, i, place);
    let near = free_places(state, i, &poses, rate);
    let mut best = None;
    for (_, place) in near {
        let cost = state.try_places(&[(i as u32, place)]);
        let cost = cost.wires + cost.pulls;
        state.undo();
        if best.is_none_or(|(b, _)| cost < b) {
            best = Some((cost, place));
        }
    }
    best.map(|b| b.1)
}

/// The free place where a pin of a part is nearest to a point.
pub fn spot_near(state: &mut State, i: usize, pin: usize, target: Pt, both_sides: bool) -> Option<Place> {
    let own = state.places[i].pose & 4;
    let poses: Vec<u8> = (0..8).filter(|p| both_sides || p & 4 == own).collect();
    let shapes = &state.problem.parts[i].shapes;
    let rate = |s: &State, place: Place| {
        let at = shapes[place.pose as usize].pins[pin].at + place.at;
        // Of places as near, the one with the shorter wires.
        at.distance(target) / 1e6 + 0.1 * wires(s, i, place)
    };
    free_places(state, i, &poses, rate).first().map(|b| b.1)
}

/// Finds free places for the parts that are in the way or not on the board, the large ones first.
/// Those that find none stay.
pub fn make_legal(problem: &Problem, state: &mut State, both_sides: bool) {
    for _ in 0..3 {
        if state.cost.is_legal() {
            return;
        }
        let is_bad = |s: &mut State, i: usize| s.outside_of(i) > 0.0 || !s.in_the_way(i).is_empty();
        let mut bad: Vec<usize> = (0..problem.parts.len()).filter(|&i| !problem.parts[i].is_fixed && is_bad(state, i)).collect();
        // The small ones find other places more easily.
        bad.sort_by(|&a, &b| problem.parts[a].area.total_cmp(&problem.parts[b].area));
        for i in bad {
            if is_bad(state, i) && let Some(place) = best_spot(state, i, both_sides) {
                state.try_places(&[(i as u32, place)]);
                state.keep();
            }
        }
    }
    state.refresh();
}
