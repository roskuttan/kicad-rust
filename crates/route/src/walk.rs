//! Finds a way around everything in the way of a line.

use crate::chain::Chain;
use crate::cluster::{Cluster, Grouping};
use crate::hash::FastSet;
use crate::item::Kinds;
use crate::line::{Line, MOST_CORNERS, is_clear_of, walk_around};
use crate::world::{Filter, ItemId, NodeId, Override, Search, World};
use std::time::{Duration, Instant};

/// Tracks may intrude this much on each other, because outlines around round shapes are only
/// nearly round.
pub const ROUNDING: i32 = 5;

/// Give up on a group of things after this time.
const PATIENCE: Duration = Duration::from_millis(100);
const MOST_IN_CLUSTER: usize = 2048;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    InProgress,
    /// There is a way, but it does not lead to the end or there is still something in it.
    Almost,
    Done,
    Stuck,
}

/// Which side to pass on.
pub const CLOCKWISE: usize = 0;
pub const COUNTERCLOCKWISE: usize = 1;
pub const SHORTEST: usize = 2;

#[derive(Clone)]
pub struct Walk<'a> {
    pub world: &'a World<'a>,
    pub node: NodeId,
    pub kinds: Kinds,
    pub steps: usize,
    pub ways: [bool; 3],
    /// Stop as soon as one of the ways is complete.
    pub one_is_enough: bool,
    /// How many times as long as before the line may get.
    pub longest: Option<f64>,
    /// Only go around these.
    pub only: Option<&'a FastSet<ItemId>>,
    pub filter: Option<Filter<'a>>,
    pub clearance: Option<Override<'a>>,
    /// Go around groups of things at once.
    pub in_groups: bool,
    /// Groups of more things than this are not gone around at once.
    pub largest_group: usize,
    /// Groups may have tracks of one net side by side.
    pub with_same_net: bool,
    /// Gives up after this.
    pub until: Option<Instant>,
}

/// What came out on one side.
#[derive(Clone, Debug)]
pub struct Way {
    pub status: Status,
    pub line: Line,
}

struct State {
    passed: Vec<ItemId>,
    /// Groups that are too large, by the thing in the way and the margin.
    too_large: FastSet<(ItemId, i32)>,
}

impl<'a> Walk<'a> {
    pub fn new(world: &'a World, node: NodeId, steps: usize, ways: &[usize]) -> Walk<'a> {
        Walk {
            world,
            node,
            kinds: Kinds::ANY,
            steps,
            ways: [0, 1, 2].map(|w| ways.contains(&w)),
            one_is_enough: false,
            longest: Some(10.0),
            only: None,
            filter: None,
            clearance: None,
            in_groups: true,
            largest_group: MOST_IN_CLUSTER,
            with_same_net: false,
            until: None,
        }
    }

    fn is_late(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() > until)
    }

    pub fn route(&self, line: &Line) -> [Way; 3] {
        let start = Line { links: Vec::new(), ..line.clone() };
        let way = || Way { status: Status::InProgress, line: start.clone() };
        let mut ways = [way(), way(), way()];
        let start_length = line.chain.length() as f64;
        let mut state = State { passed: Vec::new(), too_large: FastSet::default() };
        for _ in 0..self.steps {
            if self.is_late() {
                break;
            }
            for (i, way) in ways.iter_mut().enumerate() {
                if self.ways[i] && way.status == Status::InProgress {
                    self.step(i, way, &mut state);
                }
            }
            let mut goes_on = false;
            for (i, way) in ways.iter_mut().enumerate().filter(|(i, _)| self.ways[*i]) {
                debug_assert!(self.ways[i]);
                if way.status == Status::Done {
                    if self.one_is_enough {
                        goes_on = false;
                        break;
                    }
                    continue;
                }
                let factor = way.line.chain.length() as f64 / start_length;
                if self.longest.is_some_and(|longest| factor > longest) {
                    way.status = Status::Almost;
                }
                goes_on |= way.status == Status::InProgress;
            }
            if !goes_on {
                break;
            }
        }
        for way in &mut ways {
            let chain = &way.line.chain;
            if way.status == Status::InProgress {
                way.status = Status::Almost;
            }
            if chain.sides() < 1 || chain.first() != line.chain.first() {
                way.status = Status::Stuck;
            }
            if !chain.is_empty() && chain.last() != line.chain.last() {
                way.status = Status::Almost;
            }
        }
        ways
    }

    fn nearest(&self, line: &Line) -> Option<crate::world::Obstacle> {
        let is_one =
            |id: ItemId, _: &crate::item::Thing| self.only.is_some_and(|o| o.contains(&id));
        let mut search = Search {
            kinds: self.kinds,
            with_epsilon: false,
            rounding: ROUNDING,
            ..Search::default()
        };
        if self.only.is_some() {
            search.filter = Some(&is_one);
        } else {
            search.filter = self.filter;
            search.clearance = self.clearance;
        }
        self.world.nearest_hit(self.node, line, &search)
    }

    fn group(&self, first: ItemId, margin: i32, line: &Line, state: &mut State) -> Cluster {
        if !self.in_groups {
            return Cluster { items: vec![first], is_cut: false };
        }
        let mut by = Grouping {
            layer: line.layer(),
            skip: line.net,
            clearance: Some(margin),
            most: Some(self.largest_group),
            with_exempt: self.with_same_net,
            growth: None,
        };
        if !state.too_large.contains(&(first, margin)) {
            let cluster = self.world.cluster(self.node, first, &by);
            if !cluster.is_cut {
                return cluster;
            }
            state.too_large.insert((first, margin));
        }
        by.clearance = None;
        by.most = None;
        self.world.cluster(self.node, first, &by)
    }

    /// Goes around all things of a cluster, one after the other.
    fn around(&self, cluster: &Cluster, line: &mut Line, clockwise: bool) -> bool {
        let start = Instant::now();
        let search = Search { with_epsilon: false, clearance: self.clearance, ..Search::default() };
        // Set while things far from the line would not change it.
        let mut is_settled = false;
        for &id in &cluster.items {
            if start.elapsed() > PATIENCE || self.is_late() {
                return false;
            }
            let thing = self.world.thing(id);
            let clearance = self.world.clearance(&thing, &(&line.as_item()).into(), &search);
            let hull = self.world.walk_hull(id, clearance, line.width, line.layer());
            if !is_settled {
                line.chain.tidy();
                let chain = &line.chain;
                is_settled = chain.len() <= MOST_CORNERS
                    && chain.self_crossing().is_none()
                    && chain.clone().tidied() == *chain;
            }
            if is_settled && is_clear_of(&line.chain, &hull) {
                continue;
            }
            is_settled = false;
            match walk_around(&line.chain, &hull, clockwise) {
                Some(chain) => line.chain = chain,
                None => return false,
            }
        }
        true
    }

    fn step(&self, which: usize, way: &mut Way, state: &mut State) {
        let Some(obstacle) = self.nearest(&way.line) else {
            way.status = Status::Done;
            return;
        };
        let margin = 2 * obstacle.clearance + way.line.width;
        let cluster = self.group(obstacle.item, margin, &way.line, state);
        if which != SHORTEST {
            if !self.around(&cluster, &mut way.line, which == CLOCKWISE) {
                way.status = Status::Stuck;
            }
            return;
        }
        let try_side = |clockwise: bool| {
            let mut line = way.line.clone();
            self.around(&cluster, &mut line, clockwise).then_some(line)
        };
        let sides = (try_side(true), try_side(false));
        let search = Search {
            limit: Some(1),
            filter: self.filter,
            clearance: self.clearance,
            ..Search::default()
        };
        let is_blocked = |line: &Line| self.world.line_hit(self.node, line, &search).is_some();
        let (best, other) = match sides {
            (Some(cw), Some(ccw)) => match (is_blocked(&cw), is_blocked(&ccw)) {
                (false, true) => (Some(cw), None),
                (true, false) => (Some(ccw), None),
                _ if cw.chain.length() > ccw.chain.length() => (Some(ccw), Some(cw)),
                _ => (Some(cw), Some(ccw)),
            },
            (cw, ccw) => (ccw.or(cw), None),
        };
        let meets_passed = best.as_ref().is_some_and(|line| {
            let mut passed = state.passed.iter().map(|&id| self.world.thing(id));
            passed.any(|thing| self.world.line_meets(line, &thing, &search))
        });
        match if meets_passed { other } else { best } {
            Some(line) => way.line = line,
            None => way.status = Status::Stuck,
        }
        for id in cluster.items {
            if !state.passed.contains(&id) {
                state.passed.push(id);
            }
        }
    }
}

/// The box around an outline, for tracks that only turn by 90 degrees.
pub fn boxed(hull: &Chain) -> Chain {
    use ecad_geom::pt;
    let r = hull.bounds();
    Chain::ring([r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)])
}
