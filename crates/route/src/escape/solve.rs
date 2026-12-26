//! Finds ways for many tracks at once. Each takes the cheapest one at first, also through others.
//! Places that several want get dearer with each round, until everyone has a place of their own.

use super::lattice::Lattice;
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::Segment;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet, VecDeque};
use std::time::Instant;

/// Nothing is near.
pub const FREE: u32 = u32::MAX;
/// Nobody may go there.
pub const WALL: u32 = u32::MAX - 1;

/// So many ways lead on from a place, each of which also leads back.
pub const DIRS: usize = 4;

/// Nets with the same sizes and distances.
#[derive(Clone, PartialEq, Debug)]
pub struct Kind {
    /// On each layer. 0 where there can be no tracks.
    pub widths: Vec<Nm>,
    pub via: Nm,
    pub drill: Nm,
}

/// How far the outlines of two kinds have to be from each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Gaps {
    pub copper: Nm,
    /// From the hole of a via to copper.
    pub hole: Nm,
    pub holes: Nm,
}

/// What is on the board, as seen by one kind.
#[derive(Clone, Debug)]
pub struct Fixed {
    /// For each step on each layer: the net that may go there, [`FREE`] or [`WALL`].
    pub steps: Vec<u32>,
    /// The same for vias at each place.
    pub vias: Vec<u32>,
}

/// Which net's copper fills a place.
pub type Fills = Vec<Vec<u32>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    /// Copper of its net that fills a layer.
    Fill,
    /// Past the last pads.
    Out,
    /// Only what is joined to the net already.
    Net,
}

/// Something that wants a way.
#[derive(Clone, Debug)]
pub struct Job {
    pub net: u32,
    pub kind: usize,
    /// The places of its pads on the first and last layer they have. The first one leads out,
    /// the others may also end at what the first has laid.
    pub pads: Vec<(usize, usize)>,
    pub goal: Goal,
    /// Where the net goes on.
    pub target: Option<Pt>,
    /// Pads of other parts that are joined to the net.
    pub ends: Vec<(usize, usize)>,
    /// The other line of the pair.
    pub mate: Option<usize>,
}

/// A way from a pad: places with their layers, one after the other. Two at the same place are
/// joined by a via.
pub type Way = Vec<(usize, usize)>;

#[derive(Clone, Debug, Default)]
pub struct Route {
    /// One for each pad. Empty if there is none.
    pub ways: Vec<Way>,
    /// What it takes away from each kind: steps and places of vias.
    stamps: Vec<(Vec<u32>, Vec<u32>)>,
    /// How many of its pads have no way.
    pub missing: usize,
}

impl Route {
    pub fn vias(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for way in &self.ways {
            out.extend(way.windows(2).filter(|w| w[0].0 == w[1].0).map(|w| w[0].0));
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

pub struct Field<'a> {
    pub lattice: &'a Lattice,
    pub layers: usize,
    pub kinds: &'a [Kind],
    pub gaps: &'a [Vec<Gaps>],
    pub fixed: Vec<Fixed>,
    pub fills: &'a Fills,
    /// What a via at each place costs on top, so that they stand in rows.
    pub via_extra: &'a [f32],
    /// How much a step costs on each layer. 0: no tracks.
    pub prices: Vec<f32>,
}

/// What others have taken.
struct Taken {
    steps: Vec<u16>,
    vias: Vec<u16>,
    old_steps: Vec<f32>,
    old_vias: Vec<f32>,
}

struct Node {
    cost: f32,
    from: u32,
    /// The direction one came from, or [`NO_DIR`].
    dir: u8,
    round: u32,
}

const NO_DIR: u8 = 8;
const NONE: u32 = u32::MAX;

pub struct Solver<'a> {
    pub field: Field<'a>,
    pub jobs: &'a [Job],
    pub routes: Vec<Route>,
    /// Where each leaves the chip, and on which layer.
    exits: Vec<Option<(usize, usize)>>,
    taken: Vec<Taken>,
    nodes: Vec<Node>,
    round: u32,
    /// How much a place costs that somebody has.
    press: f32,
    /// Others are walls.
    is_strict: bool,
}

/// What a via costs, in pitches.
const VIA: f32 = 1.5;
/// How much more one costs that is nearer to the middle of the chip than its pad, for each axis.
const INWARD: f32 = 1.0;
/// How much is lost in a corner of 45° and of 90°, in pitches.
const TURNS: [f32; 5] = [0.0, 0.08, 0.6, 3.0, 9.0];

/// How much more a step costs through copper that fills an inner layer.
const CUT: f32 = 2.0;

struct Goals<'j> {
    job: &'j Job,
    /// Steps beside the other line of the pair, and the layer it takes.
    beside: HashSet<u32>,
    /// What is laid already.
    tree: HashSet<u32>,
    ends: HashSet<u32>,
    own_vias: Vec<usize>,
    /// Must not end at the tree.
    is_first: bool,
}

impl<'j> Goals<'j> {
    fn new(job: &'j Job) -> Goals<'j> {
        Goals {
            job,
            beside: HashSet::new(),
            tree: HashSet::new(),
            ends: HashSet::new(),
            own_vias: Vec::new(),
            is_first: true,
        }
    }
}

impl<'a> Solver<'a> {
    pub fn new(field: Field<'a>, jobs: &'a [Job]) -> Solver<'a> {
        let places = field.lattice.len();
        let steps = places * field.layers * DIRS;
        let taken = || Taken {
            steps: vec![0; steps],
            vias: vec![0; places],
            old_steps: vec![0.0; steps],
            old_vias: vec![0.0; places],
        };
        let node = || Node { cost: 0.0, from: NONE, dir: NO_DIR, round: 0 };
        Solver {
            routes: vec![Route::default(); jobs.len()],
            exits: vec![None; jobs.len()],
            taken: field.kinds.iter().map(|_| taken()).collect(),
            nodes: (0..places * field.layers).map(|_| node()).collect(),
            round: 0,
            press: 0.0,
            is_strict: false,
            field,
            jobs,
        }
    }

    /// Gives a way to as many as possible.
    pub fn run(&mut self, until: Instant) {
        const ROUNDS: usize = 200;
        /// It stops after so many rounds without getting better.
        const STUCK: usize = 40;
        const START: f32 = 0.5;
        self.is_strict = false;
        self.press = START;
        let mut order: Vec<usize> = (0..self.jobs.len()).collect();
        // Those deep inside have the fewest ways out.
        let edge = |j: &Job| {
            let l = self.field.lattice;
            let at = l.at(j.pads[0].0);
            let sides = [at.x - l.xs[0], l.xs[l.xs.len() - 1] - at.x, at.y - l.ys[0], l.ys[l.ys.len() - 1] - at.y];
            sides.into_iter().min().unwrap_or(0)
        };
        order.sort_by_key(|&i| (Reverse(edge(&self.jobs[i])), i));
        let mut best = (usize::MAX, 0);
        for round in 0..ROUNDS {
            let mut any = false;
            for &i in &order {
                if round > 0 && !self.is_in_conflict(i) {
                    continue;
                }
                any = true;
                self.take_up(i);
                self.lead(i);
                if Instant::now() > until {
                    break;
                }
            }
            let bad = order.iter().filter(|&&i| self.is_in_conflict(i)).count();
            if bad < best.0 {
                best = (bad, round);
            }
            if !any || round > best.1 + STUCK || Instant::now() > until {
                break;
            }
            self.remember();
            self.press = (self.press * 1.5).min(1000.0);
        }
        self.settle(&order);
        self.get_all_out(&order, until);
        self.polish(&order, until);
    }

    /// Everyone looks once more for the best way between the others, now that nothing has to give
    /// way any more.
    fn polish(&mut self, order: &[usize], until: Instant) {
        const TIMES: usize = 3;
        for taken in &mut self.taken {
            taken.old_steps.fill(0.0);
            taken.old_vias.fill(0.0);
        }
        for _ in 0..TIMES {
            for &i in order {
                if self.jobs[i].goal != Goal::Out || self.routes[i].missing > 0 {
                    continue;
                }
                if Instant::now() > until {
                    return;
                }
                let old = self.routes[i].clone();
                self.take_up(i);
                self.lead_strictly(i);
                if self.routes[i].missing > 0 {
                    self.take_up(i);
                    self.routes[i] = old;
                    self.mark(i);
                }
            }
        }
    }

    fn get_all_out(&mut self, order: &[usize], until: Instant) {
        // Each of these prices for places that others have gets some out that no other one does.
        for press in [2.0, 10.0, 4.0, 1.5, 6.0, 3.0] {
            if self.open(order).is_empty() {
                return;
            }
            self.rescue(order, press, until);
            let old = self.routes.clone();
            self.share(order);
            if self.open(order).is_empty() || Instant::now() > until {
                return;
            }
            // Whoever shares needs the other to stay, so that comes last.
            self.put_back(old);
        }
        self.share(order);
    }

    fn open(&self, order: &[usize]) -> Vec<usize> {
        order.iter().copied().filter(|&i| self.routes[i].missing > 0 || self.routes[i].ways.is_empty()).collect()
    }

    fn put_back(&mut self, routes: Vec<Route>) {
        for taken in &mut self.taken {
            taken.steps.fill(0);
            taken.vias.fill(0);
        }
        self.routes = routes;
        (0..self.routes.len()).for_each(|i| self.mark(i));
    }

    /// Those without a way take the one they like best, and whoever is in it looks for another
    /// between the rest. At most one may be left without a way for that, and is next.
    fn rescue(&mut self, order: &[usize], press: f32, until: Instant) {
        let mut left: VecDeque<usize> = self.open(order).into();
        left.retain(|&i| self.has_way_alone(i));
        let mut tries = 40 * left.len();
        self.press = press;
        while let Some(i) = left.pop_front() {
            if tries == 0 || Instant::now() > until {
                break;
            }
            tries -= 1;
            let own = self.routes[i].clone();
            self.take_up(i);
            self.lead(i);
            self.remember();
            let others: Vec<usize> = order.iter().copied().filter(|&o| o != i && self.conflicts(o) > 0).collect();
            let old: Vec<Route> = others.iter().map(|&o| self.routes[o].clone()).collect();
            others.iter().for_each(|&o| self.take_up(o));
            others.iter().for_each(|&o| self.lead_strictly(o));
            let lost: Vec<usize> = others.iter().copied().filter(|&o| self.routes[o].missing > 0).collect();
            if lost.len() <= 1 && self.routes[i].missing == 0 {
                left.extend(lost);
                continue;
            }
            others.iter().chain([&i]).for_each(|&o| self.take_up(o));
            for (&o, route) in others.iter().zip(old) {
                self.routes[o] = route;
                self.mark(o);
            }
            self.routes[i] = own;
            self.mark(i);
            left.push_back(i);
        }
    }

    fn mark(&mut self, i: usize) {
        let end = self.routes[i].ways.first().and_then(|w| w.last()).copied();
        self.exits[i] = end.filter(|&(at, _)| self.jobs[i].goal == Goal::Out && self.field.lattice.is_edge(at));
        for ((steps, vias), taken) in self.routes[i].stamps.iter().zip(&mut self.taken) {
            steps.iter().for_each(|&s| taken.steps[s as usize] += 1);
            vias.iter().for_each(|&v| taken.vias[v as usize] += 1);
        }
    }

    /// Joins supplies that have no room for a via of their own to one of their net.
    fn share(&mut self, order: &[usize]) {
        let places = self.field.lattice.len();
        for i in self.open(order) {
            let job = &self.jobs[i];
            if job.goal != Goal::Fill {
                continue;
            }
            // Their net may be as near as it likes.
            let same: Vec<usize> = order.iter().copied().filter(|&o| o != i && self.jobs[o].net == job.net && self.routes[o].missing == 0).collect();
            let old: Vec<(usize, Route)> = same.iter().map(|&o| (o, self.routes[o].clone())).collect();
            same.iter().for_each(|&o| self.take_up(o));
            let mut goals = Goals::new(job);
            for (_, route) in &old {
                for v in route.vias() {
                    goals.tree.extend((0..self.field.layers).map(|l| (l * places + v) as u32));
                    goals.own_vias.push(v);
                }
                goals.tree.extend(route.ways.iter().flatten().map(|&(at, l)| (l * places + at) as u32));
            }
            goals.is_first = false;
            self.is_strict = true;
            let way = self.search(&goals, job.pads[0].0, job.pads[0].1);
            self.is_strict = false;
            for (o, route) in old {
                self.routes[o] = route;
                self.mark(o);
            }
            if !way.is_empty() {
                self.take_up(i);
                self.put(i, vec![way]);
            }
        }
    }

    /// Takes up those that are still in conflict, the worst first, and lets them look for a way
    /// between the others.
    fn settle(&mut self, order: &[usize]) {
        let mut left = Vec::new();
        loop {
            let worst = order.iter().copied().max_by_key(|&i| (self.conflicts(i), Reverse(i)));
            let Some(i) = worst.filter(|&i| self.conflicts(i) > 0) else { break };
            self.take_up(i);
            left.push(i);
        }
        self.is_strict = true;
        for &i in left.iter().rev() {
            self.lead(i);
        }
        // Some may have found nothing because of what was in the way before.
        for &i in order {
            if self.routes[i].missing > 0 || self.routes[i].ways.is_empty() {
                self.take_up(i);
                self.lead(i);
            }
        }
        self.is_strict = false;
    }

    /// Whether there is a way at all if nobody else is there.
    pub fn has_way_alone(&mut self, i: usize) -> bool {
        let old = std::mem::take(&mut self.routes[i]);
        let press = std::mem::replace(&mut self.press, 0.0);
        self.is_strict = false;
        let found = self.search_all(i);
        self.press = press;
        self.routes[i] = old;
        found.iter().all(|w| !w.is_empty())
    }

    fn conflicts(&self, i: usize) -> usize {
        let job = &self.jobs[i];
        let taken = &self.taken[job.kind];
        let own = self.steps_of(&self.routes[i]);
        let steps = own.iter().filter(|&&s| taken.steps[s as usize] > 1).count();
        let vias = self.routes[i].vias();
        steps + 4 * vias.iter().filter(|&&v| taken.vias[v] > 1).count()
    }

    fn is_in_conflict(&self, i: usize) -> bool {
        self.routes[i].ways.is_empty() || self.conflicts(i) > 0
    }

    /// Places where it is crowded now will cost more from now on.
    fn remember(&mut self) {
        const MORE: f32 = 0.4;
        for i in 0..self.jobs.len() {
            let kind = self.jobs[i].kind;
            let (steps, vias) = (self.steps_of(&self.routes[i]), self.routes[i].vias());
            let taken = &mut self.taken[kind];
            for s in steps {
                if taken.steps[s as usize] > 1 {
                    taken.old_steps[s as usize] += MORE;
                }
            }
            for v in vias {
                if taken.vias[v] > 1 {
                    taken.old_vias[v] += MORE;
                }
            }
        }
    }

    /// Forbids what the board does not allow after all.
    pub fn forbid(&mut self, i: usize, steps: &[u32], vias: &[usize]) {
        let fixed = &mut self.field.fixed[self.jobs[i].kind];
        steps.iter().for_each(|&s| fixed.steps[s as usize] = WALL);
        vias.iter().for_each(|&v| fixed.vias[v] = WALL);
    }

    pub fn steps_of(&self, route: &Route) -> Vec<u32> {
        let steps = route.ways.iter().flat_map(|w| w.windows(2)).filter(|w| w[0].0 != w[1].0);
        steps.filter_map(|w| self.step_between(w[0].0, w[1].0, w[0].1)).collect()
    }

    fn step_between(&self, a: usize, b: usize, layer: usize) -> Option<u32> {
        let l = self.field.lattice;
        let from = |a: usize, b: usize| {
            let dir = (0..DIRS).find(|&d| l.next(a, d) == Some(b))?;
            Some(((layer * l.len() + a) * DIRS + dir) as u32)
        };
        from(a, b).or_else(|| from(b, a))
    }

    pub fn take_up(&mut self, i: usize) {
        self.exits[i] = None;
        let route = std::mem::take(&mut self.routes[i]);
        for ((steps, vias), taken) in route.stamps.iter().zip(&mut self.taken) {
            steps.iter().for_each(|&s| taken.steps[s as usize] -= 1);
            vias.iter().for_each(|&v| taken.vias[v as usize] -= 1);
        }
    }

    pub fn lead(&mut self, i: usize) {
        let ways = self.search_all(i);
        self.put(i, ways);
    }

    fn put(&mut self, i: usize, ways: Vec<Way>) {
        let missing = ways.iter().filter(|w| w.is_empty()).count();
        let mut route = Route { ways, stamps: Vec::new(), missing };
        route.stamps = self.stamps(self.jobs[i].kind, &route);
        self.routes[i] = route;
        self.mark(i);
    }

    /// The same, but only where nobody else is.
    pub fn lead_strictly(&mut self, i: usize) {
        self.is_strict = true;
        self.lead(i);
        self.is_strict = false;
    }

    /// Leaves all pads of a job without a way.
    pub fn give_up(&mut self, i: usize) {
        self.take_up(i);
        self.routes[i].missing = self.jobs[i].pads.len();
    }

    /// Everything that is too near to a route for others.
    fn stamps(&self, kind: usize, route: &Route) -> Vec<(Vec<u32>, Vec<u32>)> {
        let l = self.field.lattice;
        let own = &self.field.kinds[kind];
        // Long straight pieces instead of single steps.
        let mut pieces: Vec<(usize, Segment)> = Vec::new();
        for way in &route.ways {
            let mut start = 0;
            for i in 1..way.len() {
                let turns = way.get(i + 1).is_none_or(|n| {
                    let (a, b, c) = (l.at(way[i - 1].0), l.at(way[i].0), l.at(n.0));
                    let ((ax, ay), (bx, by)) = ((b.x - a.x, b.y - a.y), (c.x - b.x, c.y - b.y));
                    n.0 == way[i].0
                        || way[i].0 == way[i - 1].0
                        || (ax.signum(), ay.signum()) != (bx.signum(), by.signum())
                });
                if turns {
                    if way[start].0 != way[i].0 {
                        pieces.push((way[i].1, Segment { a: l.at(way[start].0), b: l.at(way[i].0) }));
                    }
                    start = i;
                }
            }
        }
        let vias = route.vias();
        let mut out = Vec::with_capacity(self.field.kinds.len());
        for (other, gaps) in self.field.kinds.iter().zip(&self.field.gaps[kind]) {
            let (mut steps, mut places) = (Vec::new(), Vec::new());
            let ring = (other.via - other.drill) / 2;
            for &(layer, line) in &pieces {
                let half = own.widths[layer] / 2;
                if other.widths[layer] > 0 {
                    let need = half + other.widths[layer] / 2 + gaps.copper;
                    self.near_steps(layer, &line, need, &mut steps);
                }
                let need = (half + other.via / 2 + gaps.copper)
                    .max(half + other.via / 2 - ring + gaps.hole);
                self.near_places(&line, need, &mut places);
            }
            for &v in &vias {
                let line = Segment { a: l.at(v), b: l.at(v) };
                for (layer, width) in other.widths.iter().enumerate() {
                    let half = width / 2;
                    if half > 0 {
                        let need = (own.via / 2 + half + gaps.copper)
                            .max(own.drill / 2 + half + gaps.hole);
                        self.near_steps(layer, &line, need, &mut steps);
                    }
                }
                let need = (own.via / 2 + other.via / 2 + gaps.copper)
                    .max(own.drill / 2 + other.drill / 2 + gaps.holes)
                    .max(own.drill.max(other.drill) / 2 + own.via.max(other.via) / 2 + gaps.hole);
                self.near_places(&line, need, &mut places);
            }
            steps.sort_unstable();
            steps.dedup();
            places.sort_unstable();
            places.dedup();
            out.push((steps, places));
        }
        out
    }

    /// All steps on a layer that come nearer to a line than allowed.
    fn near_steps(&self, layer: usize, line: &Segment, need: Nm, out: &mut Vec<u32>) {
        let l = self.field.lattice;
        let area = Rect::of([line.a, line.b]).grown(need);
        let [xs, ys] = l.span(&area);
        let need = i64::from(need) * i64::from(need);
        for y in ys {
            for x in xs.clone() {
                let i = y * l.xs.len() + x;
                for dir in 0..DIRS {
                    let Some(next) = l.next(i, dir) else { continue };
                    let step = Segment { a: l.at(i), b: l.at(next) };
                    if step.distance_sq(line) < need {
                        out.push(((layer * l.len() + i) * DIRS + dir) as u32);
                    }
                }
            }
        }
    }

    fn near_places(&self, line: &Segment, need: Nm, out: &mut Vec<u32>) {
        let l = self.field.lattice;
        let [xs, ys] = l.span(&Rect::of([line.a, line.b]).grown(need));
        let need = i64::from(need) * i64::from(need);
        for y in ys {
            for x in xs.clone() {
                let i = y * l.xs.len() + x;
                if line.distance_sq_to(l.at(i)) < need {
                    out.push(i as u32);
                }
            }
        }
    }

    /// Ways for all pads of a job.
    fn search_all(&mut self, i: usize) -> Vec<Way> {
        let places = self.field.lattice.len();
        let job = &self.jobs[i];
        let mut goals = Goals::new(job);
        goals.ends = job.ends.iter().map(|&(at, layer)| (layer * places + at) as u32).collect();
        if let Some(mate) = job.mate {
            goals.beside = self.beside(mate, job.kind);
        }
        let mut ways = Vec::with_capacity(job.pads.len());
        for &(at, layer) in &job.pads {
            let is_start = job.goal == Goal::Net && goals.is_first;
            let way = if is_start { vec![(at, layer)] } else { self.search(&goals, at, layer) };
            for w in way.windows(2) {
                if w[0].0 == w[1].0 {
                    let all = (0..self.field.layers).map(|l| (l * places + w[0].0) as u32);
                    goals.tree.extend(all);
                    goals.own_vias.push(w[0].0);
                }
            }
            goals.tree.extend(way.iter().map(|&(at, l)| (l * places + at) as u32));
            goals.is_first &= way.is_empty();
            ways.push(way);
        }
        ways
    }

    /// The steps that run just beside a route.
    fn beside(&self, mate: usize, kind: usize) -> HashSet<u32> {
        let l = self.field.lattice;
        let route = &self.routes[mate];
        let own = &self.field.kinds[kind];
        let gaps = self.field.gaps[kind][self.jobs[mate].kind];
        let mut out = Vec::new();
        for w in route.ways.iter().flat_map(|w| w.windows(2)).filter(|w| w[0].0 != w[1].0) {
            let line = Segment { a: l.at(w[0].0), b: l.at(w[1].0) };
            let reach = (own.widths[w[0].1] + gaps.copper) * 2;
            self.near_steps(w[0].1, &line, reach, &mut out);
        }
        out.into_iter().collect()
    }

    fn search(&mut self, goals: &Goals, start: usize, start_layer: usize) -> Way {
        let l = self.field.lattice;
        let places = l.len();
        let job = goals.job;
        let kind = job.kind;
        let pitch = l.pitch as f32;
        const BESIDE: f32 = 0.55;
        let has_mate = !goals.beside.is_empty();
        let least = if has_mate { BESIDE } else { 1.0 };
        self.round += 1;
        let round = self.round;
        let target = job.target;
        // The way that is left once the track has left the chip.
        let left = |at: usize| target.map_or(0.0, |t| l.at(at).distance(t) as f32);
        let is_out = job.goal == Goal::Out;
        let can_guess = is_out && goals.tree.is_empty() && goals.ends.is_empty();
        let guess = |at: usize| if can_guess { left(at) * least } else { 0.0 };
        let mut queue: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new();
        // The end, and the last place before it. Costs are tenths of micrometres in the queue.
        let key = |cost: f32| (cost / 100.0) as u32;
        let first = (start_layer * places + start) as u32;
        let mut best: Option<(f32, u32, bool)> = None;
        // Copper around the pads themselves is thin, so others count, if there are any.
        let has_copper = |layer: usize| job.goal == Goal::Fill && self.field.fills[layer].contains(&job.net);
        let mut ends_on: Vec<bool> = (0..self.field.layers).map(|l| l != start_layer && has_copper(l)).collect();
        if !ends_on.contains(&true) {
            ends_on[start_layer] = true;
        }
        self.nodes[first as usize] = Node { cost: 0.0, from: NONE, dir: NO_DIR, round };
        queue.push(Reverse((key(guess(start)), first)));
        let middle = l.at(places / 2);
        while let Some(Reverse((estimate, node))) = queue.pop() {
            if best.is_some_and(|b| key(b.0) <= estimate) {
                break;
            }
            let (at, layer) = (node as usize % places, node as usize / places);
            let (cost, came) = (self.nodes[node as usize].cost, self.nodes[node as usize].dir);
            if key(cost + guess(at)) < estimate {
                continue;
            }
            // Is this an end?
            let mut end = None;
            if goals.ends.contains(&node) && node != first {
                end = Some(cost);
            } else if goals.tree.contains(&node) && !goals.is_first {
                // Each pad of a supply should have its own via, if there is room.
                end = Some(cost + if job.goal == Goal::Fill { 6.0 * pitch } else { 0.0 });
            } else if job.goal == Goal::Fill && ends_on[layer] && self.field.fills[layer][at] == job.net {
                end = Some(cost);
            } else if is_out && l.is_edge(at) {
                let cost = cost + left(at) * least;
                // Counting the others only pays where it can still win.
                if best.is_none_or(|b| cost < b.0) {
                    end = Some(cost + self.leaving(job, at, layer));
                }
            }
            if let Some(cost) = end
                && best.is_none_or(|b| cost < b.0)
            {
                best = Some((cost, node, false));
            }
            if is_out && l.is_edge(at) {
                continue;
            }
            // On to the next place.
            let width = self.field.kinds[kind].widths[layer];
            let price = self.field.prices[layer];
            for way in 0..if width > 0 && price > 0.0 { 2 * DIRS } else { 0 } {
                let dir = way % DIRS;
                let (next, step) = if way < DIRS {
                    let Some(next) = l.next(at, dir) else { continue };
                    (next, (layer * places + at) * DIRS + dir)
                } else {
                    let Some(next) = l.before(at, dir) else { continue };
                    (next, (layer * places + next) * DIRS + dir)
                };
                let owner = self.field.fixed[kind].steps[step];
                if owner != FREE && owner != job.net {
                    continue;
                }
                let taken = &self.taken[kind];
                let others = taken.steps[step];
                if self.is_strict && others > 0 {
                    continue;
                }
                let heading = HEADINGS[way];
                let turn = match came {
                    NO_DIR => 0,
                    d => (d.abs_diff(heading)).min(8 - d.abs_diff(heading)) as usize,
                };
                let factor = if !has_mate {
                    1.0
                } else if goals.beside.contains(&(step as u32)) {
                    BESIDE
                } else {
                    1.25
                };
                // Tracks inside cut the copper that fills a part of a layer.
                let filled = self.field.fills[layer][next];
                let is_cut = filled != FREE && filled != job.net && layer > 0 && layer + 1 < self.field.layers;
                let price = if is_cut { price * CUT } else { price };
                let length = l.at(at).distance(l.at(next)) as f32;
                let crowd = (1.0 + taken.old_steps[step]) * (1.0 + self.press * f32::from(others));
                let new = cost + length * price * factor * crowd + TURNS[turn] * pitch;
                self.reach((layer * places + next) as u32, new, node, heading, round, guess(next), &mut queue);
            }
            // Or to another layer.
            let owner = self.field.fixed[kind].vias[at];
            let others = self.taken[kind].vias[at];
            if owner != FREE && owner != job.net || self.is_strict && others > 0 {
                continue;
            }
            let gaps = &self.field.gaps[kind][kind];
            let holes = f64::from(self.field.kinds[kind].drill + gaps.holes);
            let here = l.at(at);
            if goals.own_vias.iter().any(|&v| v != at && l.at(v).distance(here) < holes) {
                continue;
            }
            let from = l.at(start);
            // Vias on the outer side of their pads leave wide lanes in the middle of the chip.
            let is_inward = |a: Nm, b: Nm, m: Nm| i64::from(a - b) * i64::from(b - m) < 0;
            let inward = u8::from(is_inward(here.x, from.x, middle.x)) + u8::from(is_inward(here.y, from.y, middle.y));
            let crowd = (1.0 + self.taken[kind].old_vias[at]) * (1.0 + self.press * f32::from(others));
            let price = (VIA + INWARD * f32::from(inward)) * pitch + self.field.via_extra[at];
            let new = cost + price * crowd;
            if job.goal == Goal::Fill {
                let is_filled = |layer: usize| layer != start_layer && self.field.fills[layer][at] == job.net;
                if (0..self.field.layers).any(is_filled) {
                    if best.is_none_or(|b| new < b.0) {
                        best = Some((new, node, true));
                    }
                    continue;
                }
            }
            for other in (0..self.field.layers).filter(|&o| o != layer) {
                if self.field.prices[other] > 0.0 && self.field.kinds[kind].widths[other] > 0 {
                    self.reach((other * places + at) as u32, new, node, NO_DIR, round, guess(at), &mut queue);
                }
            }
        }
        let Some((_, mut node, with_via)) = best else { return Way::new() };
        let mut out = Way::new();
        if with_via {
            let at = node as usize % places;
            let is_filled = |&layer: &usize| layer != start_layer && self.field.fills[layer][at] == job.net;
            out.push((at, (0..self.field.layers).find(is_filled).unwrap_or(0)));
        }
        while node != NONE {
            out.push((node as usize % places, node as usize / places));
            node = self.nodes[node as usize].from;
        }
        out.reverse();
        out
    }

    /// What it costs on top to leave the chip at a place: away from the other line of the pair, and
    /// on the wrong side of tracks that then have to be crossed on the way on.
    fn leaving(&self, job: &Job, at: usize, layer: usize) -> f32 {
        const CROSSING: f32 = 0.3;
        const MOST_CROSSINGS: f32 = 6.0;
        const APART: f32 = 16.0;
        let l = self.field.lattice;
        let (from, pitch) = (l.at(at), l.pitch as f32);
        let mut cost = 0.0;
        if let Some((there, other)) = job.mate.and_then(|m| self.exits[m]) {
            let far = l.at(there).distance(from) as f32 / pitch;
            cost += if other == layer { (far - 1.0).clamp(0.0, APART) } else { APART };
        }
        let Some(to) = job.target else { return cost * pitch };
        let side = |a: Pt, b: Pt, p: Pt| (b - a).vec().cross((p - a).vec()) > 0.0;
        let crosses = |(other, exit): (&Job, &Option<(usize, usize)>)| {
            let (Some((at, on)), Some(goal)) = (*exit, other.target) else { return false };
            if on != layer || other.net == job.net {
                return false;
            }
            let start = l.at(at);
            side(from, to, start) != side(from, to, goal) && side(start, goal, from) != side(start, goal, to)
        };
        let count = self.jobs.iter().zip(&self.exits).filter(|&o| crosses(o)).count();
        (cost + (CROSSING * count as f32).min(MOST_CROSSINGS)) * pitch
    }

    #[allow(clippy::too_many_arguments)]
    fn reach(
        &mut self,
        node: u32,
        cost: f32,
        from: u32,
        dir: u8,
        round: u32,
        left: f32,
        queue: &mut BinaryHeap<Reverse<(u32, u32)>>,
    ) {
        let known = &mut self.nodes[node as usize];
        if known.round == round && known.cost <= cost {
            return;
        }
        *known = Node { cost, from, dir, round };
        queue.push(Reverse((((cost + left) / 100.0) as u32, node)));
    }
}

/// The four directions and their opposites, in steps of 45°.
const HEADINGS: [u8; 2 * DIRS] = [0, 2, 1, 7, 4, 6, 5, 3];
