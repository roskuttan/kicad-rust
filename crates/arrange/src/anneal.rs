//! The search: many random changes, of which bad ones are kept less and less often.
//!
//! The temperature falls from a share of what typical changes cost on this board, so there is
//! nothing to set up. How far parts jump follows from how many changes are kept.

use crate::Progress;
use crate::moves::{Moves, on_grid};
use crate::problem::{Place, Problem};
use crate::random::Random;
use crate::spot::make_legal;
use crate::state::{Cost, State};
use ecad_geom::{Nm, pt};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// The first and the last temperature, compared with what a typical change costs.
const HOT: f64 = 0.25;
const COLD: f64 = 0.0005;

/// The share of the lines that give up at each stop.
const DROPPED: f64 = 0.25;

#[derive(Clone, Debug)]
pub struct Plan {
    pub seed: u64,
    /// How many layouts are worked on at once.
    pub starts: usize,
    /// How many changes to try for each.
    pub tries: u64,
}

/// What came out of a search.
#[derive(Clone, Debug)]
pub struct Found {
    pub places: Vec<Place>,
    pub cost: Cost,
}

/// Puts all parts that move at random places.
pub fn scatter(problem: &Problem, random: &mut Random) -> Vec<Place> {
    let bounds = problem.region.bounds;
    let (w, h) = bounds.size();
    let place = |p: &crate::problem::Part| {
        if p.is_fixed {
            return p.home;
        }
        let at = bounds.min + pt((random.part() * w as f64) as Nm, (random.part() * h as f64) as Nm);
        Place { at: on_grid(at), pose: (p.start.pose & 4) | random.below(4) as u8 }
    };
    let mut places: Vec<Place> = problem.parts.iter().map(place).collect();
    problem.alike.scatter(&bounds, random, &mut places);
    places
}

/// Where a search begins.
#[derive(Clone, Debug)]
pub enum Start {
    /// At random places.
    Anywhere,
    /// At these places, and not hot enough to forget them.
    From(Vec<Place>),
}

/// Where the temperature curve begins if there are places already.
const WARM: f64 = 0.5;

/// Gives the best layout of each line of the search, the best first, or `None` if `goes_on` ended it.
pub fn search(problem: &Problem, moves: &Moves, plan: &Plan, start: &Start, goes_on: Progress) -> Option<Vec<Found>> {
    let (first, places) = match start {
        Start::Anywhere => (0.0, None),
        Start::From(places) => (WARM, Some(places)),
    };
    let start = |i: usize| {
        let mut random = Random::new(plan.seed.wrapping_mul(1_000_003).wrapping_add(i as u64));
        let places = places.cloned().unwrap_or_else(|| scatter(problem, &mut random));
        Chain::new(problem, moves, places, random)
    };
    let mut chains: Vec<Chain> = (0..plan.starts.max(1)).into_par_iter().map(start).collect();
    let is_stopped = AtomicBool::new(false);
    if !moves.movable.is_empty() && plan.tries > 0 {
        let mut from = first;
        if first > 0.0 {
            chains.iter_mut().for_each(|c| c.window *= 0.1);
        }
        for to in [0.3, 0.4, 0.5, 0.6, 0.7, 1.0].into_iter().filter(|&t| t > first) {
            chains.par_iter_mut().for_each(|c| {
                c.run(moves, from, to, plan.tries, &|done| {
                    if !is_stopped.load(Relaxed) && !goes_on((done - first) / (1.0 - first)) {
                        is_stopped.store(true, Relaxed);
                    }
                    !is_stopped.load(Relaxed)
                });
            });
            if is_stopped.load(Relaxed) {
                return None;
            }
            if to < 1.0 {
                drop_the_worst(&mut chains);
            }
            from = to;
        }
    }
    let mut found: Vec<Found> = chains.into_iter().map(Chain::finish).collect();
    found.sort_by(Found::compare);
    Some(found)
}

/// Lines that fell behind go on from where better ones are.
fn drop_the_worst(chains: &mut [Chain]) {
    chains.sort_by(|a, b| a.level.total_cmp(&b.level));
    let count = (chains.len() as f64 * DROPPED) as usize;
    let (good, bad) = chains.split_at_mut(chains.len() - count);
    for (new, old) in bad.iter_mut().zip(good.iter()) {
        let random = new.random.clone();
        *new = Chain { random, ..old.clone() };
    }
}

/// One line of the search.
#[derive(Clone)]
struct Chain<'a> {
    state: State<'a>,
    random: Random,
    /// What a typical change costs.
    typical: f64,
    /// How far parts jump, in nanometres.
    window: f64,
    widest: f64,
    /// The share of changes that were kept lately.
    rate: f64,
    /// The most that wires gained lately.
    gain: f64,
    /// The mean cost of late.
    level: f64,
    best: Option<Found>,
}

impl<'a> Chain<'a> {
    fn new(problem: &'a Problem, moves: &Moves, places: Vec<Place>, mut random: Random) -> Chain<'a> {
        let mut state = State::new(problem, places);
        let bounds = problem.region.bounds.size();
        let widest = bounds.0.max(bounds.1) as f64;
        let mut change = Vec::new();
        let mut sum = 0.0;
        const SAMPLES: usize = 200;
        for _ in 0..if moves.movable.is_empty() { 0 } else { SAMPLES } {
            moves.pick(&state, &mut random, widest * 0.3, &mut change);
            let old = state.cost;
            let cost = state.try_places(&change);
            sum += (cost.wires + cost.pulls - old.wires - old.pulls).abs();
            state.undo();
        }
        let typical = (sum / SAMPLES as f64).max(1e-3);
        Chain { state, random, typical, window: widest, widest, rate: 0.5, gain: typical, level: 0.0, best: None }
    }

    /// Goes from one point of the search to another. `tries` are for all of it.
    fn run(&mut self, moves: &Moves, from: f64, to: f64, tries: u64, goes_on: &dyn Fn(f64) -> bool) {
        let count = ((to - from) * tries as f64) as u64;
        let step = (tries / 1000).clamp(32, 512);
        let mut change = Vec::new();
        let (mut heat, mut pressure) = (0.0, 0.0);
        self.level = 0.0;
        for k in 0..count {
            if k % step == 0 {
                let done = from + (to - from) * k as f64 / count as f64;
                if k % (step * 8) == 0 && !goes_on(done) {
                    break;
                }
                heat = self.typical * HOT * (COLD / HOT).powf(done);
                pressure = pressure_at(done);
                self.window = (self.window * (0.56 + self.rate).clamp(0.8, 1.1)).clamp(200_000.0, self.widest);
                let cost = self.state.cost;
                self.level += ((cost.wires + cost.pulls + pressure * cost.overlap) - self.level) / (k / step + 1).min(40) as f64;
                if done > 0.9 {
                    remember(&mut self.best, &self.state);
                }
            }
            let state = &mut self.state;
            moves.pick(state, &mut self.random, self.window, &mut change);
            let before = state.cost.total(pressure);
            // The most a change may cost to be kept.
            let limit = -heat * self.random.part().max(1e-300).ln();
            let shape = state.try_shape(&change);
            // Wires take the most time, so changes that they can hardly save are not looked at.
            let hopeless = shape.total(pressure) - before > limit + 1.5 * self.gain;
            let is_kept = !hopeless && state.try_wires().total(pressure) - before <= limit;
            if !hopeless {
                self.gain = (self.gain * 0.9995).max(shape.wires - state.cost.wires);
            }
            if is_kept {
                state.keep();
            } else {
                state.undo();
            }
            self.rate += (f64::from(u8::from(is_kept)) - self.rate) / 500.0;
        }
        self.state.refresh();
        if to == 1.0 && !self.state.cost.is_legal() {
            make_legal(self.state.problem, &mut self.state, moves.both_sides, &|| goes_on(1.0));
        }
        remember(&mut self.best, &self.state);
        if to < 1.0 {
            self.best = None;
        }
    }

    fn finish(self) -> Found {
        self.best.unwrap_or(Found { cost: self.state.cost, places: self.state.places })
    }
}

/// What a square millimetre of overlap costs: little at first, and more than any wire in the end.
fn pressure_at(done: f64) -> f64 {
    2.0 * 5000f64.powf(done * done)
}

fn remember(best: &mut Option<Found>, state: &State) {
    let new = Found { places: Vec::new(), cost: state.cost };
    if best.as_ref().is_none_or(|b| new.compare(b).is_lt()) {
        *best = Some(Found { places: state.places.clone(), ..new });
    }
}

impl Found {
    /// What the layout costs, with parts in each other's way counted so that legal ones win.
    pub fn total(&self) -> f64 {
        self.cost.total(1e3)
    }

    /// Legal layouts first, then by cost.
    pub fn compare(&self, other: &Found) -> std::cmp::Ordering {
        let key = |f: &Found| !f.cost.is_legal();
        key(self).cmp(&key(other)).then(self.total().total_cmp(&other.total()))
    }
}
