//! What warms a board, and how warm it gets.

use crate::Air;
use crate::body::{Body, NONE};
use crate::package::Paths;
use ecad_board::{Footprint, Layer};
use ecad_copper::solve::{Solver, Web};
use ecad_geom::Pt;
use std::collections::HashMap;

/// Temperatures that change by less than this, in degrees, are settled.
const SETTLED: f64 = 0.3;
const ROUNDS: usize = 8;
/// The part of all power that may be missing.
const GOOD: f64 = 1e-5;

/// A part that gets warm.
#[derive(Clone, PartialEq, Debug)]
pub struct Source {
    /// Its place among the footprints of the board.
    pub part: u32,
    pub watts: f64,
    pub paths: Paths,
}

/// A place in the copper that gets warm.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    pub at: Pt,
    pub layer: Layer,
    pub watts: f64,
}

/// How warm a board is.
#[derive(Clone, Debug)]
pub struct Warmth {
    /// Of each place, floor by floor.
    celsius: Vec<f64>,
    floors: usize,
    /// Inside of each part that gets warm.
    pub parts: HashMap<u32, f64>,
    /// What goes in, in watts.
    pub watts: f64,
}

impl Source {
    pub fn new(part: u32, footprint: &Footprint, watts: f64) -> Source {
        Source { part, watts, paths: Paths::of(footprint) }
    }
}

impl Body<'_> {
    /// How warm everything gets in the end.
    pub fn warmth(&self, air: Air, parts: &[Source], spots: &[Spot]) -> Warmth {
        self.warmth_from(air, parts, spots, None)
    }

    /// The same, faster if it was nearly like `before`.
    pub fn warmth_from(
        &self,
        air: Air,
        parts: &[Source],
        spots: &[Spot],
        before: Option<&Warmth>,
    ) -> Warmth {
        let count = self.len();
        let floors = self.floors.len();
        let mut links = self.links.clone();
        let mut watts = vec![0.0; count + parts.len()];
        let mut open = vec![0.0; parts.len()];
        for (i, s) in parts.iter().enumerate() {
            let own = (count + i) as u32;
            watts[own as usize] = s.watts;
            open[i] = s.paths.air.map_or(0.0, |a| 1.0 / a);
            self.join(own, s, &mut links);
            if !links.last().is_some_and(|l| l.0 == own) {
                // It touches the board nowhere.
                open[i] += 1.0 / (s.paths.leads + 100.0);
            }
        }
        for s in spots {
            let floor = self.floors.iter().position(|f| f.layer == Some(s.layer));
            if let (Some(place), Some(floor)) = (self.place(s.at), floor) {
                watts[self.node(place, floor) as usize] += s.watts;
            }
        }
        let all: f64 = watts.iter().sum();

        // Sizes in metres, as the formulas for air have them.
        let area = self.areas.iter().map(|a| a.0).sum::<f64>() * 1e-6;
        let edge = self.areas.iter().map(|a| a.1).sum::<f64>() * 1e-3;
        let size = 4.0 * area / edge.max(1e-3);
        let mut rise = vec![0.0; count + parts.len()];
        rise[..count].fill(all / (20.0 * area));
        if let Some(before) = before.filter(|b| b.celsius.len() == count) {
            let own = |s: &Source| before.parts.get(&s.part).copied().unwrap_or(air.celsius);
            let known = before.celsius.iter().copied().chain(parts.iter().map(own));
            rise.iter_mut().zip(known).for_each(|(r, k)| *r = k - air.celsius);
        }
        let mut solver: Option<Solver> = None;
        for _ in 0..ROUNDS {
            let mean = |floor: usize| {
                let own = self.areas.iter().enumerate();
                own.map(|(i, a)| a.0 * rise[i * floors + floor]).sum::<f64>() * 1e-6 / area
            };
            let front = air.flows(size, mean(0))[0];
            let back = air.flows(size, mean(floors - 1))[1];
            let mut ground = vec![0.0; count];
            for (i, &(area, edge)) in self.areas.iter().enumerate() {
                for (floor, f) in self.floors.iter().enumerate() {
                    let node = i * floors + floor;
                    let glow = air.radiates(air.celsius + rise[node]);
                    let mut value = edge * f.height * ((front + back) / 2.0 + glow);
                    if floor == 0 {
                        value += area * (front + glow);
                    }
                    if floor == floors - 1 {
                        value += area * (back + glow);
                    }
                    ground[node] = value * 1e-6;
                }
            }
            ground.extend(&open);
            let solver = match &mut solver {
                Some(solver) => {
                    solver.set_ground(ground);
                    solver
                }
                None => solver.insert(Solver::new(Web::new(ground.len(), &links, ground))),
            };
            let next = solver.solve_until(rise.clone(), &watts, GOOD);
            let change = next.iter().zip(&rise).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
            rise = next;
            if change < SETTLED {
                break;
            }
        }
        let own = parts.iter().zip(&rise[count..]);
        Warmth {
            parts: own.map(|(s, r)| (s.part, air.celsius + r)).collect(),
            celsius: rise[..count].iter().map(|r| air.celsius + r).collect(),
            floors,
            watts: all,
        }
    }

    /// Joins the inside of a part to the cells under its pads.
    fn join(&self, own: u32, source: &Source, links: &mut Vec<(u32, u32, f64)>) {
        let f = &self.board.footprints[source.part as usize];
        let bed = source.paths.bed.as_ref();
        let touching: Vec<(usize, Vec<_>)> = f
            .pads
            .iter()
            .enumerate()
            .map(|(i, p)| (i, self.touches(f, p)))
            .filter(|t| !t.1.is_empty())
            .collect();
        let is_bed = |i: usize| bed.is_some_and(|b| b.1.contains(&i));
        let leads = touching.iter().filter(|t| !is_bed(t.0)).count();
        for (i, on) in &touching {
            let (way, count) = match bed {
                Some((way, pads)) if is_bed(*i) => (*way, pads.len()),
                _ => (source.paths.leads, leads),
            };
            let value = 1.0 / (way * count as f64 * on.len() as f64);
            for &(floor, layer) in on {
                for (place, part) in self.under(f, &f.pads[*i], layer) {
                    links.push((own, self.node(place, floor), value * part));
                }
            }
        }
    }
}

impl Warmth {
    fn of(&self, body: &Body, place: u32, layer: Layer) -> Option<f64> {
        let floor = body.floors.iter().position(|f| f.layer == Some(layer))?;
        Some(self.celsius[place as usize * self.floors + floor])
    }

    /// The temperature at a place on a layer. `None` outside of the board.
    pub fn at(&self, body: &Body, at: Pt, layer: Layer) -> Option<f64> {
        self.of(body, body.place(at)?, layer)
    }

    /// The temperature of the cells of a layer, row by row.
    pub fn cells(&self, body: &Body, layer: Layer) -> Vec<Option<f64>> {
        let own = body.places.iter();
        own.map(|&p| if p == NONE { None } else { self.of(body, p, layer) }).collect()
    }

    /// The warmest place on a layer.
    pub fn warmest(&self, body: &Body, layer: Layer) -> Option<(Pt, f64)> {
        let cells = self.cells(body, layer).into_iter().enumerate();
        let warmest = cells.filter_map(|(i, c)| Some((i, c?))).max_by(|a, b| a.1.total_cmp(&b.1));
        warmest.map(|(i, c)| (body.middle(i % body.across, i / body.across), c))
    }

    /// The mean of the whole board.
    pub fn mean(&self) -> f64 {
        self.celsius.iter().sum::<f64>() / self.celsius.len().max(1) as f64
    }
}
