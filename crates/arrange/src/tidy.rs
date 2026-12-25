//! The last touch: parts in line with their neighbours, as people like them, wherever that costs
//! next to nothing.

use crate::anneal::Found;
use crate::moves::Moves;
use crate::problem::{Problem, shifted};
use crate::random::Random;
use crate::state::State;
use ecad_geom::{Nm, Rect};

/// Neighbours are at most this far apart, compared with the size of a typical part.
const NEAR: f64 = 1.0;
/// Closer than this is in line.
const SAME: Nm = 1_000;
/// What a pair in line is worth in track, compared with the size of a typical part.
const WORTH: f64 = 0.35;
const OVERLAP: f64 = 1e5;

struct Lines {
    near: Nm,
    /// In millimetres of track.
    worth: f64,
}

impl Lines {
    fn new(problem: &Problem) -> Lines {
        let mut sizes: Vec<f64> = problem.parts.iter().filter(|p| !p.is_fixed).map(|p| p.area.sqrt()).collect();
        sizes.sort_unstable_by(f64::total_cmp);
        let typical = sizes.get(sizes.len() / 2).copied().unwrap_or(1.0).clamp(0.5, 10.0);
        Lines { near: (typical * NEAR * 1e6) as Nm, worth: typical * WORTH }
    }

    /// How well two neighbours are in line, and 0 for parts that are no neighbours.
    fn pair(&self, a: (&Rect, &Rect), b: (&Rect, &Rect)) -> f64 {
        let gap = |a_min: Nm, a_max: Nm, b_min: Nm, b_max: Nm| (b_min - a_max).max(a_min - b_max);
        let gaps = (
            gap(a.0.min.x, a.0.max.x, b.0.min.x, b.0.max.x),
            gap(a.0.min.y, a.0.max.y, b.0.min.y, b.0.max.y),
        );
        let same = |a: Nm, b: Nm| (a - b).abs() <= SAME;
        let line = |a_min: Nm, a_max: Nm, b_min: Nm, b_max: Nm| {
            if (a_min - b_min + a_max - b_max).abs() <= 2 * SAME {
                1.0
            } else if same(a_min, b_min) || same(a_max, b_max) {
                0.6
            } else {
                0.0
            }
        };
        // Side by side, or one above the other.
        if gaps.0 >= -SAME && gaps.0 <= self.near && gaps.1 < 0 {
            line(a.1.min.y, a.1.max.y, b.1.min.y, b.1.max.y)
        } else if gaps.1 >= -SAME && gaps.1 <= self.near && gaps.0 < 0 {
            line(a.1.min.x, a.1.max.x, b.1.min.x, b.1.max.x)
        } else {
            0.0
        }
    }

    /// Pairs in line between the parts of a change and all others, and within the change.
    fn of(&self, state: &State, change: &[u32]) -> f64 {
        let problem = state.problem;
        let boxes = |i: usize| {
            let (place, shape) = (state.places[i], problem.shape(i, state.places[i]));
            let side = problem.parts[i].side ^ usize::from(place.pose & 4 != 0);
            (shape.extent.is_empty(), side, shifted(&shape.extent, place.at), shifted(&shape.copper, place.at))
        };
        let mut sum = 0.0;
        for (k, &i) in change.iter().enumerate() {
            let own = boxes(i as usize);
            for j in 0..problem.parts.len() {
                let counts = j != i as usize && !change[..k].contains(&(j as u32));
                let other = boxes(j);
                if counts && !own.0 && !other.0 && own.1 == other.1 {
                    sum += self.pair((&own.2, &own.3), (&other.2, &other.3));
                }
            }
        }
        sum
    }
}

/// Puts parts in line. Wires and bonds may get a little worse for it.
pub fn tidy(problem: &Problem, moves: &Moves, found: &Found, tries: u64, seed: u64) -> Found {
    let mut state = State::new(problem, found.places.clone());
    if moves.movable.is_empty() {
        return found.clone();
    }
    let lines = Lines::new(problem);
    let mut random = Random::new(seed);
    let (mut change, mut parts) = (Vec::new(), Vec::new());
    let window = f64::from(lines.near) * 3.0;
    for k in 0..tries {
        let done = k as f64 / tries as f64;
        let heat = lines.worth * 0.4 * (1.0 - done).powi(2);
        moves.pick_tidy(&state, &mut random, window, &mut change);
        parts.clear();
        parts.extend(change.iter().map(|c| c.0));
        let limit = -heat * random.part().max(1e-300).ln();
        let (before, lines_before) = (state.cost.total(OVERLAP), lines.of(&state, &parts));
        let shape = state.try_shape(&change).total(OVERLAP);
        let gain = (lines.of(&state, &parts) - lines_before) * lines.worth;
        let hopeless = shape - before - gain > limit + 20.0 * lines.worth;
        if !hopeless && state.try_wires().total(OVERLAP) - before - gain <= limit {
            state.keep();
        } else {
            state.undo();
        }
    }
    to_the_edge(&mut state, moves);
    state.refresh();
    Found { cost: state.cost, places: state.places }
}

/// Parts that look off the board stand on its edge exactly if they are nearly there.
fn to_the_edge(state: &mut State, moves: &Moves) {
    let problem = state.problem;
    for &i in &moves.movable {
        let place = state.places[i as usize];
        let Some(edge) = problem.parts[i as usize].edge.as_ref().filter(|e| e.is_facing) else { continue };
        if edge.cost(&problem.region, place) > edge.weight * 1.5 {
            continue;
        }
        let before = state.cost;
        let mut change = vec![(i, edge.at_edge(&problem.region, place, 0))];
        problem.alike.follow(&state.places, &problem.region.bounds, &mut change);
        let after = state.try_places(&change);
        if after.overlap <= before.overlap + 1e-9 && after.outside <= before.outside + 1e-9 {
            state.keep();
        } else {
            state.undo();
        }
    }
}
