//! Ways to change a layout: small shifts for the end of the search, and larger steps that people
//! would think of, such as a capacitor to its pin or a chip with all that belongs to it.

use crate::problem::{Place, Problem};
use crate::random::Random;
use crate::state::{State, middle};
use ecad_geom::{Angle, Nm, Pt, pt};
use ecad_roles::BondKind;

/// Parts lie on this grid.
pub const GRID: Nm = 50_000;

pub fn on_grid(p: Pt) -> Pt {
    let round = |v: Nm| (f64::from(v) / f64::from(GRID)).round() as Nm * GRID;
    pt(round(p.x), round(p.y))
}

/// A part's place after quarter turns about a point.
pub fn turned(place: Place, about: Pt, quarters: u8) -> Place {
    let by = place.at - about;
    let at = about + by.rotated(Angle(90.0 * f64::from(quarters)));
    Place { at, pose: (place.pose & 4) | ((place.pose + quarters) & 3) }
}

/// A part's place after it was turned over about a level line.
pub fn turned_over(place: Place, y: Nm) -> Place {
    let at = pt(place.at.x, y + (y - place.at.y));
    Place { at, pose: (4 - (place.pose & 4)) | ((4 - (place.pose & 3)) & 3) }
}

/// What can be moved, and what moves together.
#[derive(Debug)]
pub struct Moves {
    /// Of channels that repeat only the first one, which the others follow.
    pub movable: Vec<u32>,
    /// For each part, the ones that belong to it, and what belongs to those.
    pub groups: Vec<Vec<u32>>,
    /// The parts that others belong to.
    heads: Vec<u32>,
    /// Movable parts that should be near others.
    pulled: Vec<u32>,
    /// Movable parts that should be at the edge.
    edged: Vec<u32>,
    /// How often each kind of change is tried.
    shares: [f64; 11],
}

impl Moves {
    pub fn new(problem: &Problem) -> Moves {
        let count = problem.parts.len();
        let movable: Vec<u32> = (0..count as u32).filter(|&i| {
            !problem.parts[i as usize].is_fixed && problem.alike.leads(i as usize)
        }).collect();
        // Each part belongs to the one it is pulled to the most.
        let mut head: Vec<Option<(f64, u32)>> = vec![None; count];
        for p in problem.pulls.iter().filter(|p| p.kind != BondKind::Bulk) {
            let [a, b] = p.parts;
            let size = |i: u32| problem.parts[i as usize].pads.len();
            let (small, large) = if size(a) <= size(b) { (a, b) } else { (b, a) };
            let own = &mut head[small as usize];
            if !problem.parts[small as usize].is_fixed && own.is_none_or(|o| o.0 < p.weight) {
                *own = Some((p.weight, large));
            }
        }
        let mut groups = vec![Vec::new(); count];
        for &i in &movable {
            // Up to the top. A ring of parts that belong to each other ends after a few steps.
            let mut at = i;
            for _ in 0..6 {
                let Some((_, up)) = head[at as usize] else { break };
                if up == i || groups[up as usize].contains(&i) {
                    break;
                }
                groups[up as usize].push(i);
                at = up;
            }
        }
        // What is under a shield goes with it.
        for c in &problem.covers {
            let [shield, part] = c.parts;
            if movable.contains(&part) {
                groups[shield as usize].push(part);
            }
        }
        let heads: Vec<u32> = movable.iter().copied().filter(|&i| !groups[i as usize].is_empty()).collect();
        let pulled: Vec<u32> = movable.iter().copied().filter(|&i| !problem.pulls_of[i as usize].is_empty()).collect();
        // In the order of `pick`. The search is not sensitive to these.
        let mut shares = [40.0, 10.0, 10.0, 12.0, 10.0, 8.0, 5.0, 2.0, 5.0, 0.0, 0.0];
        let edged: Vec<u32> = movable.iter().copied().filter(|&i| problem.parts[i as usize].edge.is_some()).collect();
        shares[9] = (200.0 * edged.len() as f64 / movable.len().max(1) as f64).min(15.0);
        if !problem.alike.teams.is_empty() {
            shares[10] = 10.0;
        }
        if heads.is_empty() {
            (shares[6], shares[7]) = (0.0, 0.0);
        }
        if pulled.is_empty() {
            shares[4] = 0.0;
        }
        Moves { movable, groups, heads, pulled, edged, shares }
    }

    /// Picks one change. `window` is how far a part may go, in nanometres.
    pub fn pick(&self, state: &State, random: &mut Random, window: f64, out: &mut Vec<(u32, Place)>) {
        out.clear();
        let i = self.movable[random.below(self.movable.len())];
        let old = state.places[i as usize];
        let mut dice = random.part() * self.shares.iter().sum::<f64>();
        let kind = self.shares.iter().position(|&s| {
            dice -= s;
            dice < 0.0
        });
        match kind.unwrap_or(0) {
            0 => {
                let by = pt(random.around(window) as Nm, random.around(window) as Nm);
                out.push((i, Place { at: on_grid(old.at + by), ..old }));
            }
            1 => {
                // One direction only, so that what is in line stays in line.
                let by = random.around(window) as Nm;
                let by = if random.below(2) == 0 { pt(by, 0) } else { pt(0, by) };
                out.push((i, Place { at: on_grid(old.at + by), ..old }));
            }
            2 => self.turn(state, random, i, out),
            3 => self.swap(state, random, i, window, out),
            4 => self.go_to_partner(state, random, out),
            5 => self.lay_against(state, random, i, window, false, out),
            6 => self.move_group(state, random, window, out),
            7 => self.swap_groups(state, random, out),
            8 => self.go_to_wires(state, random, i, out),
            9 => self.go_to_edge(state, random, window, out),
            _ => {
                let problem = state.problem;
                return problem.alike.move_channels(&state.places, &problem.region.bounds, random, window, out);
            }
        }
        if state.problem.parts[i as usize].flip.is_some() && random.below(20) == 0 {
            out.clear();
            let y = state.middle(i as usize).y;
            out.push((i, turned_over(old, y)));
        }
        let bounds = state.problem.region.bounds;
        for (_, place) in out.iter_mut() {
            place.at = pt(place.at.x.clamp(bounds.min.x, bounds.max.x), place.at.y.clamp(bounds.min.y, bounds.max.y));
        }
        state.problem.alike.follow(&state.places, &bounds, out);
    }

    /// Picks one change that may make a layout tidier.
    pub fn pick_tidy(&self, state: &State, random: &mut Random, window: f64, out: &mut Vec<(u32, Place)>) {
        out.clear();
        let i = self.movable[random.below(self.movable.len())];
        let old = state.places[i as usize];
        let (alike, bounds) = (&state.problem.alike, state.problem.region.bounds);
        if !alike.teams.is_empty() && random.below(8) == 0 {
            return alike.move_channels(&state.places, &bounds, random, window * 0.3, out);
        }
        match random.below(20) {
            0..=11 => self.lay_against(state, random, i, window, true, out),
            12 | 13 => self.turn(state, random, i, out),
            14 | 15 => self.swap(state, random, i, window, out),
            16 if !self.heads.is_empty() => self.move_group(state, random, window * 0.2, out),
            _ => {
                let by = pt(random.around(window * 0.3) as Nm, random.around(window * 0.3) as Nm);
                let by = [pt(by.x, 0), pt(0, by.y), by][random.below(3)];
                out.push((i, Place { at: old.at + by, ..old }));
            }
        }
        alike.follow(&state.places, &bounds, out);
    }

    fn turn(&self, state: &State, random: &mut Random, i: u32, out: &mut Vec<(u32, Place)>) {
        let quarters = 1 + random.below(3) as u8;
        let place = turned(state.places[i as usize], state.middle(i as usize), quarters);
        out.push((i, Place { at: on_grid(place.at), ..place }));
    }

    fn swap(&self, state: &State, random: &mut Random, i: u32, window: f64, out: &mut Vec<(u32, Place)>) {
        let own = state.middle(i as usize);
        for _ in 0..8 {
            let j = self.movable[random.below(self.movable.len())];
            let other = state.middle(j as usize);
            let by = other - own;
            let is_near = f64::from(by.x).abs() <= window * 2.0 && f64::from(by.y).abs() <= window * 2.0;
            if j == i || !is_near {
                continue;
            }
            let (a, b) = (state.places[i as usize], state.places[j as usize]);
            let may_flip = |k: u32| state.problem.parts[k as usize].flip.is_some();
            if (a.pose ^ b.pose) & 4 != 0 && !(may_flip(i) && may_flip(j)) {
                continue;
            }
            out.push((i, Place { at: on_grid(a.at + by), ..a }));
            out.push((j, Place { at: on_grid(b.at - by), ..b }));
            return;
        }
        self.turn(state, random, i, out);
    }

    /// Puts a part right beside the pin that it belongs to.
    fn go_to_partner(&self, state: &State, random: &mut Random, out: &mut Vec<(u32, Place)>) {
        let i = self.pulled[random.below(self.pulled.len())];
        let problem = state.problem;
        let pulls = &problem.pulls_of[i as usize];
        let pull = &problem.pulls[pulls[random.below(pulls.len())] as usize];
        let own = usize::from(pull.parts[1] == i);
        let target = state.pin(pull.parts[1 - own] as usize, pull.pins[1 - own] as usize);
        let old = state.places[i as usize];
        let part = &problem.parts[i as usize];
        let side = if part.flip.is_some() { 4 * random.below(2) as u8 } else { old.pose & 4 };
        let pose = side | random.below(4) as u8;
        let shape = &part.shapes[pose as usize];
        let pin = shape.pins[pull.pins[own] as usize].at;
        let (w, h) = shape.extent.size();
        let around = (w.max(h) as f64 * 0.6 + 600_000.0).min(6e6);
        // Right under it, if they are on different sides.
        let is_under = (pose ^ state.places[pull.parts[1 - own] as usize].pose) & 4 != 0 && random.below(2) == 0;
        let by = if is_under { pt(0, 0) } else { pt(random.around(around) as Nm, random.around(around) as Nm) };
        out.push((i, Place { at: on_grid(target - pin + by), pose }));
    }

    /// Puts a part flush against another, in line with it.
    /// With `slides` it keeps its place along the other part or gets in line only.
    fn lay_against(&self, state: &State, random: &mut Random, i: u32, window: f64, slides: bool, out: &mut Vec<(u32, Place)>) {
        let problem = state.problem;
        let place = state.places[i as usize];
        let own = problem.shape(i as usize, place).extent;
        if own.is_empty() {
            return self.turn(state, random, i, out);
        }
        for _ in 0..8 {
            let j = random.below(problem.parts.len());
            let there = problem.shape(j, state.places[j]);
            if j == i as usize || there.extent.is_empty() {
                continue;
            }
            let (other, at) = (there.extent, state.places[j].at);
            let by = state.middle(j) - state.middle(i as usize);
            let far = |by: Nm, a: i64, b: i64| f64::from(by).abs() > window * 2.0 + (a + b) as f64 / 2.0;
            if far(by.x, other.size().0, own.size().0) || far(by.y, other.size().1, own.size().1) {
                continue;
            }
            // Along the side: pads in line at one end, in the middle or at the other end.
            let mine = &problem.shape(i as usize, place).copper;
            let along = |random: &mut Random, on: fn(Pt) -> Nm| match random.below(4) {
                0 => on(there.copper.min) - on(mine.min),
                1 => on(there.copper.max) - on(mine.max),
                _ => on(middle(&there.copper)) - on(middle(mine)),
            };
            let side = random.below(4);
            // Only in line, and as far from it as before.
            let keeps = slides && random.below(2) == 0;
            let at = if side < 2 {
                let across = if side == 0 { other.max.x - own.min.x } else { other.min.x - own.max.x };
                pt(if keeps { place.at.x } else { at.x + across }, at.y + along(random, |p| p.y))
            } else {
                let across = if side == 2 { other.max.y - own.min.y } else { other.min.y - own.max.y };
                pt(at.x + along(random, |p| p.x), if keeps { place.at.y } else { at.y + across })
            };
            out.push((i, Place { at, ..place }));
            return;
        }
        self.turn(state, random, i, out);
    }

    /// Shifts or turns a part with all that belongs to it.
    fn move_group(&self, state: &State, random: &mut Random, window: f64, out: &mut Vec<(u32, Place)>) {
        let head = self.heads[random.below(self.heads.len())];
        let all = std::iter::once(head).chain(self.groups[head as usize].iter().copied());
        let about = state.middle(head as usize);
        let turns = random.below(3) == 0;
        let quarters = 1 + random.below(3) as u8;
        let by = pt(random.around(window) as Nm, random.around(window) as Nm);
        for i in all.take(60) {
            let old = state.places[i as usize];
            let new = if turns { turned(old, about, quarters) } else { Place { at: old.at + by, ..old } };
            out.push((i, Place { at: on_grid(new.at), ..new }));
        }
    }

    /// Exchanges two parts with all that belongs to them.
    fn swap_groups(&self, state: &State, random: &mut Random, out: &mut Vec<(u32, Place)>) {
        let a = self.heads[random.below(self.heads.len())];
        // The other one needs no followers.
        let b = if random.below(3) == 0 {
            self.movable[random.below(self.movable.len())]
        } else {
            self.heads[random.below(self.heads.len())]
        };
        let (of_a, of_b) = (&self.groups[a as usize], &self.groups[b as usize]);
        if a == b || of_a.contains(&b) || of_b.contains(&a) {
            return self.turn(state, random, a, out);
        }
        let by = state.middle(b as usize) - state.middle(a as usize);
        for (head, group, by) in [(a, of_a, by), (b, of_b, pt(-by.x, -by.y))] {
            for &i in std::iter::once(&head).chain(group).take(40) {
                let old = state.places[i as usize];
                out.push((i, Place { at: on_grid(old.at + by), ..old }));
            }
        }
    }

    /// Puts a part at an edge, turned so that it looks off the board.
    fn go_to_edge(&self, state: &State, random: &mut Random, window: f64, out: &mut Vec<(u32, Place)>) {
        let i = self.edged[random.below(self.edged.len())];
        let problem = state.problem;
        let Some(wish) = &problem.parts[i as usize].edge else { return };
        let (old, bounds) = (state.places[i as usize], problem.region.bounds);
        let place = if random.below(2) == 0 {
            // Along the edge where it is.
            let by = pt(random.around(window) as Nm, random.around(window) as Nm);
            Place { at: on_grid(old.at + by), ..old }
        } else {
            let (w, h) = bounds.size();
            let at = match random.below(3) {
                0 => bounds.min + pt((random.part() * w as f64) as Nm, (random.part() * h as f64) as Nm),
                _ => old.at,
            };
            Place { at: on_grid(at), pose: (old.pose & 4) | random.below(4) as u8 }
        };
        let front = random.below(wish.fronts[usize::from(place.pose)].len());
        out.push((i, wish.at_edge(&problem.region, place, front)));
    }

    /// Puts a part where one of its wires leads.
    fn go_to_wires(&self, state: &State, random: &mut Random, i: u32, out: &mut Vec<(u32, Place)>) {
        let part = &state.problem.parts[i as usize];
        let old = state.places[i as usize];
        if part.pads.is_empty() {
            return self.turn(state, random, i, out);
        }
        let pin = random.below(part.pads.len());
        let own = state.pin(i as usize, pin);
        let Some(target) = state.near_on_net(part.first_pin + pin as u32, random) else {
            return self.turn(state, random, i, out);
        };
        let around = 2_000_000.0 + part.shapes[0].extent.size().0.min(8_000_000) as f64 * 0.6;
        let by = pt(random.around(around) as Nm, random.around(around) as Nm);
        out.push((i, Place { at: on_grid(old.at + (target - own) + by), ..old }));
    }
}
