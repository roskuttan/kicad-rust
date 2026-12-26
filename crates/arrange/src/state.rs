//! Where all parts are during the search, and what that costs. Moves are tried, then kept or taken
//! back.

use crate::apart::Apart;
use crate::heat::Warming;
use crate::shield::Cover;
use crate::problem::{Place, Problem, Pull, shifted};
use crate::random::Random;
use ecad_congest::{Estimate, Move};
use ecad_geom::{Nm, Pt, Rect, pt};

/// Boxes as four lists of numbers, to be compared with one box all at once.
#[derive(Clone, Debug)]
pub(crate) struct Bounds {
    min_x: Vec<Nm>,
    min_y: Vec<Nm>,
    max_x: Vec<Nm>,
    max_y: Vec<Nm>,
}

impl Bounds {
    pub fn new(count: usize) -> Bounds {
        let empty = Rect::EMPTY;
        Bounds {
            min_x: vec![empty.min.x; count],
            min_y: vec![empty.min.y; count],
            max_x: vec![empty.max.x; count],
            max_y: vec![empty.max.y; count],
        }
    }

    pub fn set(&mut self, i: usize, r: Rect) {
        (self.min_x[i], self.min_y[i], self.max_x[i], self.max_y[i]) = (r.min.x, r.min.y, r.max.x, r.max.y);
    }

    /// Collects the boxes that share area with one.
    pub fn find(&self, r: &Rect, out: &mut Vec<u32>) {
        const STEP: usize = 32;
        let mut start = 0;
        while start < self.min_x.len() {
            let end = (start + STEP).min(self.min_x.len());
            let lists = (&self.min_x[start..end], &self.min_y[start..end], &self.max_x[start..end], &self.max_y[start..end]);
            let mut any = false;
            let mut hits = [false; STEP];
            for i in 0..lists.0.len() {
                let hit = (lists.0[i] < r.max.x) & (lists.2[i] > r.min.x) & (lists.1[i] < r.max.y) & (lists.3[i] > r.min.y);
                hits[i] = hit;
                any |= hit;
            }
            if any {
                out.extend((0..end - start).filter(|&i| hits[i]).map(|i| (start + i) as u32));
            }
            start = end;
        }
    }
}

/// What a state costs, in millimetres of track.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Cost {
    /// Tracks, vias and missing room for them.
    pub wires: f64,
    /// Parts that should be near each other.
    pub pulls: f64,
    /// Parts in each other's way, in square millimetres, with a little extra for each case.
    pub overlap: f64,
    /// The same for parts that reach over the board's edge or into a blocked area.
    pub outside: f64,
}

impl Cost {
    pub fn is_legal(&self) -> bool {
        self.overlap < 1e-9 && self.outside < 1e-9
    }

    /// `pressure`: what a square millimetre of overlap costs.
    pub fn total(&self, pressure: f64) -> f64 {
        self.wires + self.pulls + pressure * (self.overlap + self.outside)
    }
}

#[derive(Clone)]
pub struct State<'a> {
    pub problem: &'a Problem,
    pub places: Vec<Place>,
    pub cost: Cost,
    bounds: [Bounds; 2],
    estimate: Estimate,
    pull_costs: Vec<f64>,
    row_costs: Vec<f64>,
    warm_costs: Vec<f64>,
    cover_costs: Vec<f64>,
    /// That sides which have to be far apart are mixed.
    mixed_cost: f64,
    // What it takes to go back.
    old_places: Vec<(u32, Place)>,
    old_pulls: Vec<(u32, f64)>,
    old_rows: Vec<(u32, f64)>,
    old_warm: Vec<(u32, f64)>,
    old_covers: Vec<(u32, f64)>,
    old_mixed: f64,
    old_cost: Cost,
    // Kept to not ask for memory again and again.
    found: Vec<u32>,
    moves: Vec<Move>,
}

const MM: f64 = 1e6;

/// Parts may overlap by this much, as numbers in files are rounded.
pub const SLACK: Nm = 1_000;

/// Whether they share area.
#[inline]
fn touch(a: &Rect, b: &Rect) -> bool {
    let a = a.grown(-SLACK);
    (a.min.x < b.max.x) & (a.max.x > b.min.x) & (a.min.y < b.max.y) & (a.max.y > b.min.y)
}

pub fn common(a: &Rect, b: &Rect) -> f64 {
    let x = i64::from(a.max.x.min(b.max.x)) - i64::from(a.min.x.max(b.min.x)) - i64::from(SLACK);
    let y = i64::from(a.max.y.min(b.max.y)) - i64::from(a.min.y.max(b.min.y)) - i64::from(SLACK);
    if x <= 0 || y <= 0 {
        return 0.0;
    }
    let (x, y) = (x as f64 / MM, y as f64 / MM);
    x * y + 0.25 * x.min(y) + 0.02
}

fn reach(a: Pt, b: Pt) -> f64 {
    let (x, y) = (f64::from(a.x) - f64::from(b.x), f64::from(a.y) - f64::from(b.y));
    (x * x + y * y).sqrt() / MM
}

impl<'a> State<'a> {
    pub fn new(problem: &'a Problem, places: Vec<Place>) -> State<'a> {
        let mut layout = problem.layout.clone();
        for (i, part) in problem.parts.iter().enumerate() {
            for (k, p) in problem.shape(i, places[i]).pins.iter().enumerate() {
                let pin = &mut layout.pins[part.first_pin as usize + k];
                (pin.at, pin.half, pin.layers) = (p.at + places[i].at, p.half, p.layers);
            }
        }
        let count = problem.parts.len();
        let mut s = State {
            problem,
            places,
            cost: Cost::default(),
            bounds: [Bounds::new(count), Bounds::new(count)],
            estimate: Estimate::new(&layout),
            pull_costs: vec![0.0; problem.pulls.len()],
            row_costs: Vec::new(),
            warm_costs: Vec::new(),
            cover_costs: Vec::new(),
            mixed_cost: 0.0,
            old_places: Vec::new(),
            old_pulls: Vec::new(),
            old_rows: Vec::new(),
            old_warm: Vec::new(),
            old_covers: Vec::new(),
            old_mixed: 0.0,
            old_cost: Cost::default(),
            found: Vec::new(),
            moves: Vec::new(),
        };
        // Each part is compared with those before it only, so no pair counts twice.
        for i in 0..count {
            s.cost.overlap += s.overlap_of(i);
            s.cost.outside += s.outside_of(i);
            s.set_bounds(i);
        }
        for i in 0..problem.pulls.len() {
            s.pull_costs[i] = s.pull_cost(&problem.pulls[i]);
        }
        s.cost.pulls = s.pull_costs.iter().sum();
        s.cost.pulls += (0..count).map(|i| s.alone(i, s.places[i])).sum::<f64>();
        s.row_costs = (0..problem.alike.row_count()).map(|r| problem.alike.row_cost(r, &s.places)).collect();
        s.cost.pulls += s.row_costs.iter().sum::<f64>();
        s.warm_costs = problem.warmings.iter().map(|w| s.warm_cost(w)).collect();
        s.cost.pulls += s.warm_costs.iter().sum::<f64>();
        s.cover_costs = problem.covers.iter().map(|c| s.cover_cost(c)).collect();
        s.cost.pulls += s.cover_costs.iter().sum::<f64>();
        s.mixed_cost = problem.apart.as_ref().map_or(0.0, |a| a.mixed(&s.places));
        s.old_mixed = s.mixed_cost;
        s.cost.pulls += s.mixed_cost;
        s.cost.wires = s.estimate.score().total;
        s.old_cost = s.cost;
        s
    }

    /// The cost before the changes that are being tried.
    pub fn last_cost(&self) -> &Cost {
        &self.old_cost
    }

    pub fn estimate(&self) -> &Estimate {
        &self.estimate
    }

    fn set_bounds(&mut self, i: usize) {
        let place = self.places[i];
        let shape = self.problem.shape(i, place);
        for side in 0..2 {
            let r = shape.bounds[side];
            self.bounds[side].set(i, if r.is_empty() { r } else { shifted(&r, place.at) });
        }
    }

    /// How much a part is in the way of all others.
    fn overlap_of(&mut self, i: usize) -> f64 {
        let place = self.places[i];
        let shape = self.problem.shape(i, place);
        let mut sum = 0.0;
        for side in 0..2 {
            if shape.bounds[side].is_empty() {
                continue;
            }
            self.found.clear();
            self.bounds[side].find(&shifted(&shape.bounds[side], place.at), &mut self.found);
            for &other in &self.found {
                let j = other as usize;
                if i != j && !(self.problem.parts[i].is_fixed && self.problem.parts[j].is_fixed) {
                    sum += self.overlap_between(i, j, side);
                }
            }
        }
        sum + self.too_close(i)
    }

    /// How much its pins are in the wide gaps that others need, and the other way round.
    fn too_close(&self, i: usize) -> f64 {
        let Some(apart) = &self.problem.apart else { return 0.0 };
        let is_fixed = |i: usize| self.problem.parts[i].is_fixed;
        let others = apart.others(i).filter(|&j| !(is_fixed(i) && is_fixed(j)));
        others.map(|j| apart.between(i, self.places[i], j, self.places[j])).sum()
    }

    fn overlap_between(&self, i: usize, j: usize, side: usize) -> f64 {
        let (a, b) = (self.places[i], self.places[j]);
        let (sa, sb) = (self.problem.shape(i, a), self.problem.shape(j, b));
        // Most parts have one box, and of the others only a few boxes come near.
        let by = a.at - b.at;
        let mut sum = 0.0;
        for x in &sa.boxes[side] {
            let x = shifted(x, by);
            if touch(&x, &sb.bounds[side]) {
                let near = sb.boxes[side].iter().filter(|y| touch(&x, y));
                sum += near.map(|y| common(&x, y)).sum::<f64>();
            }
        }
        sum
    }

    /// The other parts that are in the way of one.
    pub fn in_the_way(&mut self, i: usize) -> Vec<usize> {
        let place = self.places[i];
        let mut out = Vec::new();
        for side in 0..2 {
            let bounds = self.problem.shape(i, place).bounds[side];
            if bounds.is_empty() {
                continue;
            }
            self.found.clear();
            self.bounds[side].find(&shifted(&bounds, place.at), &mut self.found);
            let hit = |&j: &usize| j != i && self.overlap_between(i, j, side) > 0.0;
            out.extend(self.found.iter().map(|&j| j as usize).filter(hit));
        }
        if let Some(apart) = &self.problem.apart {
            out.extend(apart.others(i).filter(|&j| apart.between(i, place, j, self.places[j]) > 0.0));
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether a part would be in nobody's way at a place.
    pub fn is_free(&mut self, i: usize, place: Place) -> bool {
        let shape = self.problem.shape(i, place);
        for side in 0..2 {
            if shape.bounds[side].is_empty() {
                continue;
            }
            self.found.clear();
            self.bounds[side].find(&shifted(&shape.bounds[side], place.at), &mut self.found);
            for &j in self.found.iter().filter(|&&j| j as usize != i) {
                let (other, at) = (self.problem.shape(j as usize, self.places[j as usize]), self.places[j as usize].at);
                let by = place.at - at;
                let hit = |x: &Rect| other.boxes[side].iter().any(|y| touch(&shifted(x, by), y));
                if shape.boxes[side].iter().any(hit) {
                    return false;
                }
            }
        }
        let is_near = |a: &Apart| a.others(i).any(|j| a.between(i, place, j, self.places[j]) > 0.0);
        !self.problem.apart.as_ref().is_some_and(is_near)
    }

    pub fn outside_of(&self, i: usize) -> f64 {
        if self.problem.parts[i].is_fixed {
            return 0.0;
        }
        let place = self.places[i];
        let mut cells = 0;
        for (side, r) in &self.problem.shape(i, place).inside {
            cells += self.problem.outside(i, place, *side as usize, &shifted(r, place.at));
        }
        if cells == 0 { 0.0 } else { cells as f64 * self.problem.region.cell_area * 2.0 + 0.1 }
    }

    /// Where a pin of a part is, by its place in the part's list.
    pub fn pin(&self, part: usize, pin: usize) -> Pt {
        let place = self.places[part];
        self.problem.shape(part, place).pins[pin].at + place.at
    }

    /// Where another pin of the same net is that belongs to another part.
    pub fn near_on_net(&self, pin: u32, random: &mut Random) -> Option<Pt> {
        let net = self.problem.layout.pins[pin as usize].net?;
        let all = &self.problem.pins_of[net as usize];
        let own = self.problem.owner[pin as usize].0;
        (0..if all.len() < 2 { 0 } else { 4 }).find_map(|_| {
            let (part, k) = self.problem.owner[all[random.below(all.len())] as usize];
            (part != own).then(|| self.pin(part as usize, k as usize))
        })
    }

    /// How far apart the pins of a pair are, and those where the current comes back.
    pub fn pull_reach(&self, p: &Pull) -> (f64, f64) {
        let [a, b] = p.parts.map(|p| p as usize);
        let own = reach(self.pin(a, p.pins[0] as usize), self.pin(b, p.pins[1] as usize));
        let back = p.back.map_or(0.0, |q| reach(self.pin(a, q[0] as usize), self.pin(b, q[1] as usize)));
        (own, back)
    }

    /// What the bonds of a part would cost at a place.
    pub fn pulls_at(&self, i: usize, place: Place) -> f64 {
        let problem = self.problem;
        let shape = problem.shape(i, place);
        let own = |pin: u32| shape.pins[pin as usize].at + place.at;
        let mut sum = 0.0;
        for &k in &problem.pulls_of[i] {
            let p = &problem.pulls[k as usize];
            let mine = usize::from(p.parts[1] as usize == i);
            let other = |pin: u32| self.pin(p.parts[1 - mine] as usize, pin as usize);
            let back = p.back.map_or(0.0, |q| reach(own(q[mine]), other(q[1 - mine])));
            sum += p.weight * (reach(own(p.pins[mine]), other(p.pins[1 - mine])) + 0.4 * back);
        }
        sum += problem.covers_of[i].iter().map(|&k| {
            let c = &problem.covers[k as usize];
            let at = c.parts.map(|p| if p as usize == i { place } else { self.places[p as usize] });
            c.cost(&problem.parts[c.parts[1] as usize], at[0], at[1])
        }).sum::<f64>();
        sum + self.warm_at(i, place) + problem.parts[i].edge.as_ref().map_or(0.0, |e| e.cost(&problem.region, place))
    }

    /// What a place costs a part by itself, wherever the others are.
    fn alone(&self, i: usize, place: Place) -> f64 {
        let edge = self.problem.parts[i].edge.as_ref().map_or(0.0, |e| e.cost(&self.problem.region, place));
        let is_flipped = (place.pose ^ self.problem.parts[i].start.pose) & 4 != 0;
        let flipped = self.problem.parts[i].flip.filter(|_| is_flipped).unwrap_or(0.0);
        edge + flipped + if self.problem.staying > 0.0 { self.away(i, place) } else { 0.0 }
    }

    /// What it costs a part to leave its first place.
    fn away(&self, i: usize, place: Place) -> f64 {
        let start = self.problem.parts[i].start;
        let turned = if place.pose == start.pose { 0.0 } else { 2.0 };
        // Once a part has to go, a longer way is not much worse.
        self.problem.staying * ((reach(place.at, start.at) + turned) * 4.0 + 1.0).ln() * 3.0
    }

    /// What it costs that a part is not under its shield.
    fn cover_cost(&self, c: &Cover) -> f64 {
        let [shield, part] = c.parts.map(|p| self.places[p as usize]);
        c.cost(&self.problem.parts[c.parts[1] as usize], shield, part)
    }

    /// What it costs that one part warms another.
    fn warm_cost(&self, w: &Warming) -> f64 {
        let [a, b] = w.parts.map(|p| self.middle(p as usize));
        w.cost(reach(a, b))
    }

    /// What warmth would cost a part at a place, its own and that of others.
    fn warm_at(&self, i: usize, place: Place) -> f64 {
        let problem = self.problem;
        let own = middle(&problem.shape(i, place).extent) + place.at;
        problem.warmings_of[i].iter().map(|&k| {
            let w = &problem.warmings[k as usize];
            let other = w.parts[usize::from(w.parts[0] as usize == i)];
            w.cost(reach(own, self.middle(other as usize)))
        }).sum()
    }

    fn pull_cost(&self, p: &Pull) -> f64 {
        let (own, back) = self.pull_reach(p);
        p.weight * (own + 0.4 * back)
    }

    /// Moves parts, and says what the board costs then. Follow with [`State::keep`] or
    /// [`State::undo`].
    pub fn try_places(&mut self, new: &[(u32, Place)]) -> Cost {
        self.try_shape(new);
        self.try_wires()
    }

    /// The first half of [`State::try_places`]: everything but the wires, which take the most time.
    pub fn try_shape(&mut self, new: &[(u32, Place)]) -> Cost {
        for &(part, place) in new {
            let i = part as usize;
            self.old_places.push((part, self.places[i]));
            self.cost.overlap -= self.overlap_of(i);
            self.cost.outside -= self.outside_of(i);
            self.places[i] = place;
            self.set_bounds(i);
            self.cost.overlap += self.overlap_of(i);
            self.cost.outside += self.outside_of(i);
        }
        for k in self.old_places.len() - new.len()..self.old_places.len() {
            let (part, old) = self.old_places[k];
            let new = self.places[part as usize];
            if self.problem.staying > 0.0 || (new.pose ^ old.pose) & 4 != 0 || self.problem.parts[part as usize].edge.is_some() {
                self.cost.pulls += self.alone(part as usize, self.places[part as usize]) - self.alone(part as usize, old);
            }
        }
        for &(part, _) in new {
            let problem = self.problem;
            for &k in &problem.pulls_of[part as usize] {
                let cost = self.pull_cost(&problem.pulls[k as usize]);
                let old = std::mem::replace(&mut self.pull_costs[k as usize], cost);
                self.old_pulls.push((k, old));
                self.cost.pulls += cost - old;
            }
        }
        for &(part, _) in new {
            let problem = self.problem;
            for &k in &problem.warmings_of[part as usize] {
                let cost = self.warm_cost(&problem.warmings[k as usize]);
                let old = std::mem::replace(&mut self.warm_costs[k as usize], cost);
                self.old_warm.push((k, old));
                self.cost.pulls += cost - old;
            }
        }
        for &(part, _) in new {
            let problem = self.problem;
            for &k in &problem.covers_of[part as usize] {
                let cost = self.cover_cost(&problem.covers[k as usize]);
                let old = std::mem::replace(&mut self.cover_costs[k as usize], cost);
                self.old_covers.push((k, old));
                self.cost.pulls += cost - old;
            }
        }
        let (alike, from) = (&self.problem.alike, self.old_rows.len());
        for &r in new.iter().flat_map(|&(part, _)| alike.rows_of(part as usize)) {
            if !self.old_rows[from..].iter().any(|o| o.0 == r) {
                let cost = alike.row_cost(r as usize, &self.places);
                let old = std::mem::replace(&mut self.row_costs[r as usize], cost);
                self.old_rows.push((r, old));
                self.cost.pulls += cost - old;
            }
        }
        if let Some(apart) = &self.problem.apart {
            let mixed = apart.mixed(&self.places);
            self.cost.pulls += mixed - self.mixed_cost;
            self.mixed_cost = mixed;
        }
        self.cost
    }

    /// The other half: the wires for the places that were tried.
    pub fn try_wires(&mut self) -> Cost {
        self.moves.clear();
        for &(part, _) in &self.old_places {
            let i = part as usize;
            let (place, first) = (self.places[i], self.problem.parts[i].first_pin);
            let pins = self.problem.shape(i, place).pins.iter().enumerate();
            self.moves.extend(pins.map(|(k, p)| Move {
                pin: first + k as u32,
                at: p.at + place.at,
                half: p.half,
                layers: p.layers,
            }));
        }
        self.cost.wires = self.estimate.try_move(&self.moves).total;
        self.cost
    }

    pub fn keep(&mut self) {
        self.estimate.keep();
        self.old_places.clear();
        self.old_pulls.clear();
        self.old_rows.clear();
        self.old_warm.clear();
        self.old_covers.clear();
        self.old_mixed = self.mixed_cost;
        self.old_cost = self.cost;
    }

    pub fn undo(&mut self) {
        self.estimate.undo();
        while let Some((part, place)) = self.old_places.pop() {
            self.places[part as usize] = place;
            self.set_bounds(part as usize);
        }
        while let Some((k, old)) = self.old_pulls.pop() {
            self.pull_costs[k as usize] = old;
        }
        while let Some((k, old)) = self.old_covers.pop() {
            self.cover_costs[k as usize] = old;
        }
        while let Some((k, old)) = self.old_warm.pop() {
            self.warm_costs[k as usize] = old;
        }
        while let Some((r, old)) = self.old_rows.pop() {
            self.row_costs[r as usize] = old;
        }
        self.mixed_cost = self.old_mixed;
        self.cost = self.old_cost;
    }

    /// Adds the costs up anew, because many small sums drift.
    pub fn refresh(&mut self) {
        let fresh = State::new(self.problem, std::mem::take(&mut self.places));
        *self = fresh;
    }

    /// The middle of a part's room.
    pub fn middle(&self, i: usize) -> Pt {
        let place = self.places[i];
        middle(&self.problem.shape(i, place).extent) + place.at
    }
}

pub fn middle(r: &Rect) -> Pt {
    if r.is_empty() { pt(0, 0) } else { pt(r.min.x / 2 + r.max.x / 2, r.min.y / 2 + r.max.y / 2) }
}
