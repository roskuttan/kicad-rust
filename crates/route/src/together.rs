//! Finds ways for several lines at once, each for itself, so that none is in the way of another.
//!
//! At first each line takes its best way, whatever the others do. Where two of them are too close,
//! that place gets more expensive for both with each round, until one of them goes elsewhere. So
//! it does not matter which one comes first. Routers for chips call this negotiation.

use crate::chain::Chain;
use crate::item::Kinds;
use crate::line::Line;
use crate::maze::{Fineness, Links, Maze, Port};
use crate::world::{Filter, NodeId, Search, World};
use ecad_geom::{Nm, Pt};
use std::time::Instant;

pub struct Together<'a> {
    pub world: &'a World<'a>,
    pub node: NodeId,
    /// Tells what to go around.
    pub filter: Filter<'a>,
    /// Each with its net, and without a way.
    pub lines: &'a [Line],
    /// How far apart their middles are.
    pub pitch: Nm,
    /// When to give up.
    pub until: Instant,
}

/// A way of one line: which of its starts and ends it connects.
#[derive(Clone, Debug)]
pub struct Tie {
    pub end: usize,
    pub chain: Chain,
}

const ROUNDS: usize = 40;
/// A place costs at most this much more than a step, so that the sum stays a number.
const MOST_EXTRA: u32 = 20_000_000;

impl Together<'_> {
    /// The steps of the grid are not finer than this part of the pitch.
    pub const FINE: Nm = 4;

    /// `ports` has the places where each line can start, and those where it can end.
    pub fn find(&self, ports: &[[Vec<Port>; 2]]) -> Option<Vec<Tie>> {
        /// How many steps a side of the grid may have.
        const MOST: Nm = 400;
        let width = self.lines[0].width;
        let all: Vec<Pt> = ports.iter().flatten().flatten().map(|p| p.at).collect();
        let fineness = Fineness {
            finest: self.pitch / Together::FINE,
            most: MOST,
            margin: 6 * self.pitch,
            run: width / 2,
        };
        let search = Search { filter: Some(self.filter), ..Search::any(Kinds::ANY) };
        let maze = |line| {
            Maze::new(self.world, self.node, search, line, all.iter().copied(), fineness)
        };
        let mut mazes: Vec<Maze> = self.lines.iter().map(maze).collect();
        let links: Option<Vec<Links>> =
            mazes.iter().zip(ports).map(|(m, [from, into])| m.prepare(from, into)).collect();
        let links = links?;
        let size = mazes[0].size();
        let step = i64::from(mazes[0].step());
        let reach = self.pitch - 20;

        let mut ways: Vec<Option<Tie>> = vec![None; ports.len()];
        let mut near: Vec<Vec<usize>> = vec![Vec::new(); ports.len()];
        // How many lines each place is too close to, and how often it was fought for.
        let mut taken = vec![0u32; size];
        let mut history = vec![0u32; size];
        let mut extra = vec![0u32; size];
        let mut is_last = false;
        for round in 0..ROUNDS {
            let price = match round {
                0 => 0,
                _ => (step * (1 << round.min(8)) / 4) as u32,
            };
            let mut has_changed = false;
            for i in 0..ports.len() {
                near[i].iter().for_each(|&c| taken[c] -= 1);
                let old = ways[i].as_ref();
                let is_fine = old.is_some_and(|w| {
                    mazes[i].along(&w.chain).into_iter().all(|c| taken[c] == 0)
                });
                if !is_fine || is_last {
                    if Instant::now() > self.until {
                        return None;
                    }
                    for ((e, &t), &h) in extra.iter_mut().zip(&taken).zip(&history) {
                        *e = match (t, is_last) {
                            (0, true) => 0,
                            (_, true) => u32::MAX,
                            _ => t.saturating_mul(price).saturating_add(h).min(MOST_EXTRA),
                        };
                    }
                    mazes[i].set_extra(&extra);
                    let to = ports[i][1].first()?.at;
                    let path = mazes[i].find_between(&links[i], to)?;
                    let tie = Tie { end: path.end?, chain: path.chain };
                    near[i] = mazes[i].near(&tie.chain, reach);
                    ways[i] = Some(tie);
                    has_changed = true;
                }
                near[i].iter().for_each(|&c| taken[c] += 1);
            }
            let mut is_sound = true;
            for (way, near) in ways.iter().zip(&near) {
                near.iter().for_each(|&c| taken[c] -= 1);
                for c in mazes[0].along(&way.as_ref()?.chain).into_iter().filter(|&c| taken[c] > 0) {
                    is_sound = false;
                    history[c] += (step / 2) as u32;
                }
                near.iter().for_each(|&c| taken[c] += 1);
            }
            if is_sound && (is_last || !has_changed) {
                break;
            }
            if is_last && !is_sound {
                return None;
            }
            is_last = is_sound;
        }
        if !is_last {
            return None;
        }
        ways.into_iter().collect()
    }
}

/// Whether two ways keep a distance.
pub fn are_apart(a: &Chain, b: &Chain, least: Nm) -> bool {
    use crate::seg::Line as _;
    !a.iter().any(|s| b.iter().any(|t| t.distance_between(&s) < least))
}
