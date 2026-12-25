//! Where to cut a net so that some of its ends are on one side and the others on the other, at
//! the least cost.

use std::collections::VecDeque;

/// Costs more than all cuts that are possible.
pub const NEVER: u32 = 1 << 24;

#[derive(Default)]
pub struct Network {
    /// Where each edge leads, and what can still flow. Edge `i ^ 1` is the way back.
    edges: Vec<(usize, u32)>,
    from: Vec<Vec<usize>>,
}

impl Network {
    pub fn node(&mut self) -> usize {
        self.from.push(Vec::new());
        self.from.len() - 1
    }

    pub fn join(&mut self, a: usize, b: usize, cost: u32) {
        for (from, to) in [(a, b), (b, a)] {
            self.from[from].push(self.edges.len());
            self.edges.push((to, cost));
        }
    }

    /// Which nodes stay with `source` in the cheapest cut that parts it from `sink`. If there are
    /// several such cuts, the one that keeps the least.
    pub fn cut(mut self, source: usize, sink: usize) -> Vec<bool> {
        loop {
            let mut came: Vec<Option<usize>> = vec![None; self.from.len()];
            let mut seen = vec![false; self.from.len()];
            seen[source] = true;
            let mut queue = VecDeque::from([source]);
            while let Some(n) = queue.pop_front() {
                for &e in &self.from[n] {
                    let (to, left) = self.edges[e];
                    if left > 0 && !seen[to] {
                        seen[to] = true;
                        came[to] = Some(e);
                        queue.push_back(to);
                    }
                }
            }
            if !seen[sink] {
                return seen;
            }
            let way: Vec<usize> =
                std::iter::successors(came[sink], |e| came[self.edges[e ^ 1].0]).collect();
            let least = way.iter().map(|e| self.edges[*e].1).min().unwrap_or(0);
            for e in way {
                self.edges[e].1 -= least;
                self.edges[e ^ 1].1 += least;
            }
        }
    }
}
