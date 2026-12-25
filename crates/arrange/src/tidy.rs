//! The last touch: parts in line with their neighbours, as people like them, wherever that costs
//! next to nothing.

use crate::anneal::Found;
use crate::moves::Moves;
use crate::problem::{Problem, shifted};
use crate::random::Random;
use crate::state::{Bounds, State};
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
    fn of(&self, all: &mut Bodies, change: &[u32]) -> f64 {
        let mut sum = 0.0;
        for (k, &i) in change.iter().enumerate() {
            let own = &all.list[i as usize];
            if own.is_empty {
                continue;
            }
            all.near.clear();
            all.bounds.find(&own.extent.grown(self.near + SAME + 1), &mut all.near);
            for &j in &all.near {
                let other = &all.list[j as usize];
                if j == i || other.is_empty || own.side != other.side || change[..k].contains(&j) {
                    continue;
                }
                sum += self.pair((&own.extent, &own.copper), (&other.extent, &other.copper));
            }
        }
        sum
    }
}

/// What of a part can be in line, where it is now.
#[derive(Clone)]
struct Body {
    is_empty: bool,
    side: usize,
    extent: Rect,
    copper: Rect,
}

/// All parts, and which of them are near a place.
struct Bodies {
    list: Vec<Body>,
    bounds: Bounds,
    near: Vec<u32>,
}

impl Bodies {
    fn new(state: &State) -> Bodies {
        let count = state.places.len();
        let list = (0..count).map(|i| Body::of(state, i)).collect();
        let mut all = Bodies { list, bounds: Bounds::new(count), near: Vec::new() };
        (0..count as u32).for_each(|i| all.set(state, i));
        all
    }

    fn set(&mut self, state: &State, i: u32) {
        let body = Body::of(state, i as usize);
        if !body.is_empty {
            self.bounds.set(i as usize, body.extent);
        }
        self.list[i as usize] = body;
    }
}

impl Body {
    fn of(state: &State, i: usize) -> Body {
        let (problem, place) = (state.problem, state.places[i]);
        let shape = problem.shape(i, place);
        let side = problem.parts[i].side ^ usize::from(place.pose & 4 != 0);
        let (extent, copper) = (shifted(&shape.extent, place.at), shifted(&shape.copper, place.at));
        Body { is_empty: shape.extent.is_empty(), side, extent, copper }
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
    let mut all = Bodies::new(&state);
    let (mut change, mut parts) = (Vec::new(), Vec::new());
    let window = f64::from(lines.near) * 3.0;
    for k in 0..tries {
        let done = k as f64 / tries as f64;
        let heat = lines.worth * 0.4 * (1.0 - done).powi(2);
        moves.pick_tidy(&state, &mut random, window, &mut change);
        parts.clear();
        parts.extend(change.iter().map(|c| c.0));
        let limit = -heat * random.part().max(1e-300).ln();
        let (before, lines_before) = (state.cost.total(OVERLAP), lines.of(&mut all, &parts));
        let shape = state.try_shape(&change).total(OVERLAP);
        parts.iter().for_each(|&i| all.set(&state, i));
        let gain = (lines.of(&mut all, &parts) - lines_before) * lines.worth;
        let hopeless = shape - before - gain > limit + 20.0 * lines.worth;
        if !hopeless && state.try_wires().total(OVERLAP) - before - gain <= limit {
            state.keep();
        } else {
            state.undo();
            parts.iter().for_each(|&i| all.set(&state, i));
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
