//! Large webs of conductances: which voltage each node gets from the currents that flow in.
//!
//! Conjugate gradients, helped by coarser and coarser copies of the same web in which nodes that
//! hang together strongly are one (Y. Notay, An aggregation-based algebraic multigrid method,
//! 2010). The time grows with the number of nodes only.

use rayon::prelude::*;

/// Conductances between numbered nodes, and from nodes to a common ground.
#[derive(Clone, Default, Debug)]
pub struct Web {
    /// Where the links of each node start in the lists below, with one more at the end.
    start: Vec<u32>,
    to: Vec<u32>,
    value: Vec<f64>,
    ground: Vec<f64>,
    /// All that a node lets through.
    sum: Vec<f64>,
    /// The first link of each node to one in the same block of work, the first of these to one after
    /// it, and the end of these. Links are sorted by where they lead.
    parts: Vec<[u32; 3]>,
    /// What a node lets through to other blocks.
    outside: Vec<f64>,
}

impl Web {
    /// Links between the same nodes add up, those from a node to itself don't count.
    pub fn new(count: usize, links: &[(u32, u32, f64)], ground: Vec<f64>) -> Web {
        assert_eq!(ground.len(), count);
        let mut start = vec![0_u32; count + 1];
        let real = || links.iter().filter(|l| l.0 != l.1 && l.2 > 0.0);
        for l in real() {
            start[l.0 as usize + 1] += 1;
            start[l.1 as usize + 1] += 1;
        }
        for i in 0..count {
            start[i + 1] += start[i];
        }
        let mut next = start.clone();
        let mut to = vec![0; start[count] as usize];
        let mut value = vec![0.0; to.len()];
        for &(a, b, g) in real() {
            for (a, b) in [(a, b), (b, a)] {
                let at = next[a as usize] as usize;
                (to[at], value[at]) = (b, g);
                next[a as usize] += 1;
            }
        }
        // Put links between the same nodes together.
        let mut seen = vec![u32::MAX; count];
        let (mut kept, mut from) = (0, 0);
        for i in 0..count {
            let (first, end) = (kept, start[i + 1] as usize);
            for at in from..end {
                let node = to[at] as usize;
                let place = seen[node] as usize;
                if seen[node] != u32::MAX && place >= first && to[place] == to[at] {
                    value[place] += value[at];
                } else {
                    seen[node] = kept as u32;
                    (to[kept], value[kept]) = (to[at], value[at]);
                    kept += 1;
                }
            }
            for &node in &to[first..kept] {
                seen[node as usize] = u32::MAX;
            }
            from = end;
            start[i + 1] = kept as u32;
        }
        to.truncate(kept);
        value.truncate(kept);
        let mut web = Web { start, to, value, ground, ..Web::default() };
        web.sort();
        web.sum =
            (0..count).map(|i| web.ground[i] + web.links(i).map(|l| l.1).sum::<f64>()).collect();
        web
    }

    fn set_ground(&mut self, ground: Vec<f64>) {
        let change = ground.iter().zip(&self.ground).map(|(new, old)| new - old);
        self.sum.iter_mut().zip(change).for_each(|(sum, change)| *sum += change);
        self.ground = ground;
    }

    /// Sorts the links of each node, and finds those to its own block.
    fn sort(&mut self) {
        let mut own: Vec<(u32, f64)> = Vec::new();
        for i in 0..self.ground.len() {
            let first = self.start[i];
            let range = first as usize..self.start[i + 1] as usize;
            let (to, value) = (&mut self.to[range.clone()], &mut self.value[range]);
            own.clear();
            own.extend(to.iter().copied().zip(value.iter().copied()));
            own.sort_unstable_by_key(|l| l.0);
            for ((to, value), l) in to.iter_mut().zip(value).zip(&own) {
                (*to, *value) = *l;
            }
            let block = i - i % BLOCK;
            let before =
                |node: usize| first + own.partition_point(|l| (l.0 as usize) < node) as u32;
            let parts = [block, i, block + BLOCK].map(before);
            self.parts.push(parts);
            let inside = (parts[0] - first) as usize..(parts[2] - first) as usize;
            let outside = own.iter().enumerate().filter(|(i, _)| !inside.contains(i));
            self.outside.push(outside.map(|(_, l)| l.1).sum());
        }
    }

    /// What some links bring from these voltages.
    fn bring(&self, from: u32, to: u32, volts: &[f64], first: usize) -> f64 {
        let range = from as usize..to as usize;
        let links = self.to[range.clone()].iter().zip(&self.value[range]);
        links.map(|(&n, &g)| g * volts[n as usize - first]).sum()
    }

    pub fn len(&self) -> usize {
        self.ground.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ground.is_empty()
    }

    fn links(&self, node: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
        let range = self.start[node] as usize..self.start[node + 1] as usize;
        self.to[range.clone()].iter().map(|&n| n as usize).zip(self.value[range].iter().copied())
    }

    /// The currents that these voltages make.
    fn currents(&self, volts: &[f64], out: &mut [f64]) {
        out.par_chunks_mut(BLOCK).enumerate().for_each(|(block, out)| {
            for (i, out) in (block * BLOCK..).zip(out) {
                let around: f64 = self.links(i).map(|(n, g)| g * volts[n]).sum();
                *out = self.sum[i] * volts[i] - around;
            }
        });
    }

    /// Sets each node to what its neighbours want, one after the other in each block. All voltages
    /// are zero before.
    fn relax(&self, rest: &[f64], volts: &mut [f64]) {
        volts.par_chunks_mut(BLOCK).enumerate().for_each(|(block, volts)| {
            let first = block * BLOCK;
            for i in 0..volts.len() {
                let node = first + i;
                let [own, after, _] = self.parts[node];
                let around = self.bring(own, after, volts, first);
                // What other blocks do at the same time must not add up to too much.
                volts[i] = (rest[node] + around) / (self.sum[node] + self.outside[node]);
            }
        });
    }

    /// The currents that are missing after [`Web::relax`]. What came before a node in its block is
    /// in its voltage already.
    fn missing(&self, volts: &[f64], out: &mut [f64]) {
        out.par_chunks_mut(BLOCK).enumerate().for_each(|(block, out)| {
            for (i, out) in (block * BLOCK..).zip(out) {
                let [own, after, _] = self.parts[i];
                *out = self.outside[i] * volts[i]
                    + self.bring(self.start[i], own, volts, 0)
                    + self.bring(after, self.start[i + 1], volts, 0);
            }
        });
    }

    /// Like [`Web::relax`], but backwards and from any voltages.
    fn relax_back(&self, rest: &[f64], volts: &mut [f64]) {
        let before = volts.to_vec();
        volts.par_chunks_mut(BLOCK).enumerate().for_each(|(block, volts)| {
            let first = block * BLOCK;
            for i in (0..volts.len()).rev() {
                let node = first + i;
                let [own, _, end] = self.parts[node];
                let around = self.bring(self.start[node], own, &before, 0)
                    + self.bring(own, end, volts, first)
                    + self.bring(end, self.start[node + 1], &before, 0);
                let outside = self.outside[node];
                volts[i] = (rest[node] + around + outside * volts[i]) / (self.sum[node] + outside);
            }
        });
    }

    /// Puts nodes together with those that they hang on most, two at a time, if they fit well enough.
    /// Nodes without links are [`ALONE`]: nothing is left to do for them.
    fn pairs(&self, least: f64) -> (Vec<u32>, usize) {
        const FREE: u32 = u32::MAX - 1;
        let mut group = vec![FREE; self.len()];
        let stronger = |a: (usize, f64), b: (usize, f64)| if b.1 > a.1 { b } else { a };
        let strongest: Vec<(usize, f64)> =
            (0..self.len()).map(|i| self.links(i).fold((i, 0.0), stronger)).collect();
        let mut count = 0;
        for i in 0..self.len() {
            if group[i] != FREE {
                continue;
            }
            let mut links = self.links(i);
            match (links.next(), links.next()) {
                (None, _) => {
                    group[i] = ALONE;
                    continue;
                }
                // Ends go along with what they hang on, even if that is a pair already.
                (Some((n, _)), None) if group[n] != FREE => {
                    group[i] = group[n];
                    continue;
                }
                _ => {}
            }
            // How well one voltage can stand for both. What hangs on something else much more than
            // on this one has to go along with that.
            let mut best: Option<(usize, f64)> = None;
            for (n, g) in self.links(i) {
                let fits = g * (1.0 / self.sum[i] + 1.0 / self.sum[n]);
                let is_good = fits >= least && g >= least * strongest[i].1.max(strongest[n].1);
                if group[n] == FREE && is_good && best.is_none_or(|b| fits > b.1) {
                    best = Some((n, fits));
                }
            }
            // Many can hang on the same node, such as all squares around a pad.
            let hub = strongest[i].0;
            let is_hub = least == 0.0 || self.start[hub + 1] - self.start[hub] >= HUB;
            if best.is_none()
                && is_hub
                && group[hub] != FREE
                && (least == 0.0 || strongest[i].1 >= HANGS * self.sum[i])
            {
                group[i] = group[hub];
                continue;
            }
            group[i] = count;
            if let Some((n, _)) = best {
                group[n] = count;
            }
            count += 1;
        }
        (group, count as usize)
    }

    fn joined(&self, group: &[u32], count: usize) -> Web {
        let mut ground = vec![0.0; count];
        for (i, &g) in group.iter().enumerate().filter(|g| *g.1 != ALONE) {
            ground[g as usize] += self.ground[i];
        }
        let mut links = Vec::with_capacity(self.to.len() / 2);
        for i in 0..self.len() {
            let own = |(n, g)| (group[i], group[n], g);
            links.extend(self.links(i).filter(|l| l.0 > i).map(own).filter(|l| l.0 != l.1));
        }
        Web::new(count, &links, ground)
    }
}

/// How well two nodes have to fit to become one: 0.5 in a sheet, 2 if they have no other links.
const FITS: f64 = 0.25;
/// A node with this part of its links going to a single other one hangs on it.
const HANGS: f64 = 0.3;
/// From so many links on, others may hang on a node.
const HUB: u32 = 8;
/// A coarser web with more than this part of the nodes is not worth its time. Heat has such webs:
/// copper passes it on so much better than what is below it that few nodes fit.
const POOR: f64 = 0.45;

/// The group of a node without links.
const ALONE: u32 = u32::MAX;

/// A small web, solved at once.
#[derive(Debug)]
struct Small {
    count: usize,
    /// The lower half of the matrix whose square is the web.
    root: Vec<f64>,
}

impl Small {
    fn new(web: &Web) -> Small {
        let count = web.len();
        let mut root = vec![0.0; count * count];
        for i in 0..count {
            root[i * count + i] = web.sum[i] * (1.0 + 1e-13);
            for (n, g) in web.links(i) {
                root[i * count + n] = -g;
            }
        }
        for j in 0..count {
            for k in 0..j {
                let factor = root[j * count + k];
                if factor != 0.0 {
                    for i in j..count {
                        root[i * count + j] -= factor * root[i * count + k];
                    }
                }
            }
            let own = root[j * count + j].max(f64::MIN_POSITIVE).sqrt();
            for i in j..count {
                root[i * count + j] /= own;
            }
        }
        Small { count, root }
    }

    fn solve(&self, rest: &[f64], volts: &mut [f64]) {
        let (n, root) = (self.count, &self.root);
        for i in 0..n {
            let done: f64 = (0..i).map(|k| root[i * n + k] * volts[k]).sum();
            volts[i] = (rest[i] - done) / root[i * n + i];
        }
        for i in (0..n).rev() {
            let done: f64 = (i + 1..n).map(|k| root[k * n + i] * volts[k]).sum();
            volts[i] = (volts[i] - done) / root[i * n + i];
        }
    }
}

/// The part of the currents that may be left over.
const GOOD: f64 = 1e-9;
/// Up to so many nodes are solved at once.
const SMALL: usize = 120;

/// Which node of the next coarser web each node belongs to.
#[derive(Debug)]
struct Groups {
    of: Vec<u32>,
    /// All nodes of the groups, one group after the other, and where each of them starts.
    nodes: Vec<u32>,
    start: Vec<u32>,
}

impl Groups {
    fn new(of: Vec<u32>, count: usize) -> Groups {
        let mut start = vec![0; count + 1];
        of.iter().filter(|g| **g != ALONE).for_each(|&g| start[g as usize + 1] += 1);
        for g in 0..count {
            start[g + 1] += start[g];
        }
        let mut next = start.clone();
        let mut nodes = vec![0; start[count] as usize];
        for (node, &g) in of.iter().enumerate().filter(|g| *g.1 != ALONE) {
            let place = &mut next[g as usize];
            nodes[*place as usize] = node as u32;
            *place += 1;
        }
        Groups { of, nodes, start }
    }

    /// Adds up what the nodes of each group have.
    fn gather(&self, from: &[f64], to: &mut [f64]) {
        to.par_chunks_mut(BLOCK).enumerate().for_each(|(block, to)| {
            for (g, to) in (block * BLOCK..).zip(to) {
                let own = &self.nodes[self.start[g] as usize..self.start[g + 1] as usize];
                *to = own.iter().map(|&n| from[n as usize]).sum();
            }
        });
    }

    /// Adds what each group has to all of its nodes.
    fn spread(&self, from: &[f64], to: &mut [f64]) {
        to.par_chunks_mut(BLOCK).zip(self.of.par_chunks(BLOCK)).for_each(|(to, of)| {
            for (to, &g) in to.iter_mut().zip(of).filter(|t| *t.1 != ALONE) {
                *to += from[g as usize];
            }
        });
    }
}

/// A web with its coarser copies, ready to be solved for any currents.
#[derive(Debug)]
pub struct Solver {
    /// From fine to coarse, each with what becomes one in the next.
    levels: Vec<(Web, Groups)>,
    end: Web,
    last: Small,
}

/// Work is shared in blocks of so many nodes. Their size doesn't depend on the computer, so that
/// results don't either.
const BLOCK: usize = 8_192;

fn dot(a: &[f64], b: &[f64]) -> f64 {
    let parts = a.par_chunks(BLOCK).zip(b.par_chunks(BLOCK));
    let parts: Vec<f64> = parts.map(|(a, b)| a.iter().zip(b).map(|(a, b)| a * b).sum()).collect();
    parts.iter().sum()
}

fn add(to: &mut [f64], factor: f64, what: &[f64]) {
    to.par_chunks_mut(BLOCK).zip(what.par_chunks(BLOCK)).for_each(|(to, what)| {
        to.iter_mut().zip(what).for_each(|(t, w)| *t += factor * w);
    });
}

impl Solver {
    /// Every part of the web that hangs together needs a way to ground somewhere.
    pub fn new(web: Web) -> Solver {
        let mut levels: Vec<(Web, Groups)> = Vec::new();
        let mut here = web;
        while here.len() > SMALL {
            let half = |web: &Web, fits: f64| {
                let (group, count) = web.pairs(fits);
                let next = web.joined(&group, count);
                (group, next)
            };
            let (mut first, mut middle) = half(&here, FITS);
            let (mut second, mut next) = half(&middle, FITS);
            if next.len() as f64 > here.len() as f64 * POOR {
                (first, middle) = half(&here, 0.0);
                (second, next) = half(&middle, 0.0);
            }
            let of = |&g: &u32| if g == ALONE { ALONE } else { second[g as usize] };
            let group = first.iter().map(of).collect();
            levels.push((here, Groups::new(group, next.len())));
            here = next;
        }
        let last = Small::new(&here);
        Solver { levels, end: here, last }
    }

    /// Changes what each node has to ground, much faster than to begin anew.
    pub fn set_ground(&mut self, mut ground: Vec<f64>) {
        for (web, groups) in &mut self.levels {
            let mut next = vec![0.0; groups.start.len() - 1];
            groups.gather(&ground, &mut next);
            web.set_ground(ground);
            ground = next;
        }
        self.end.set_ground(ground);
        self.last = Small::new(&self.end);
    }

    /// A good guess of the voltages, always the same for the same currents.
    fn guess(&self, level: usize, rest: &[f64], volts: &mut [f64]) {
        let Some((web, group)) = self.levels.get(level) else {
            return self.last.solve(rest, volts);
        };
        volts.fill(0.0);
        web.relax(rest, volts);
        let mut left = vec![0.0; web.len()];
        web.missing(volts, &mut left);
        let count = self.levels.get(level + 1).map_or(self.last.count, |l| l.0.len());
        let mut wanted = vec![0.0; count];
        group.gather(&left, &mut wanted);
        let coarse = self.coarse(level + 1, wanted);
        group.spread(&coarse, volts);
        web.relax_back(rest, volts);
    }

    /// Solves a coarser web well enough: two steps of conjugate gradients.
    fn coarse(&self, level: usize, mut rest: Vec<f64>) -> Vec<f64> {
        let mut first = vec![0.0; rest.len()];
        self.guess(level, &rest, &mut first);
        let Some((web, _)) = self.levels.get(level) else { return first };
        let mut gives = vec![0.0; rest.len()];
        web.currents(&first, &mut gives);
        let (size, wanted) = (dot(&first, &gives), dot(&first, &rest));
        if size <= 0.0 {
            return first;
        }
        let before = dot(&rest, &rest);
        let step = wanted / size;
        add(&mut rest, -step, &gives);
        if dot(&rest, &rest) <= 0.0625 * before {
            first.iter_mut().for_each(|v| *v *= step);
            return first;
        }
        let mut second = vec![0.0; rest.len()];
        self.guess(level, &rest, &mut second);
        let mut also = vec![0.0; rest.len()];
        web.currents(&second, &mut also);
        let shared = dot(&second, &gives);
        let own = dot(&second, &also) - shared * shared / size;
        if own <= 0.0 {
            first.iter_mut().for_each(|v| *v *= step);
            return first;
        }
        let other = dot(&second, &rest) / own;
        let factor = step - other * shared / size;
        for (f, s) in first.iter_mut().zip(&second) {
            *f = factor * *f + other * s;
        }
        first
    }

    /// The voltages at all nodes when these currents flow into them.
    pub fn solve(&self, amps: &[f64]) -> Vec<f64> {
        self.solve_from(vec![0.0; amps.len()], amps)
    }

    /// The same, faster from voltages that are close already.
    pub fn solve_from(&self, volts: Vec<f64>, amps: &[f64]) -> Vec<f64> {
        self.solve_until(volts, amps, GOOD)
    }

    /// The same, but it ends when no more than this part of all currents is wrong.
    pub fn solve_until(&self, volts: Vec<f64>, amps: &[f64], good: f64) -> Vec<f64> {
        // Sharing work is cheaper from inside of the threads that do it.
        rayon::scope(|_| self.solve_here(volts, amps, good))
    }

    fn solve_here(&self, mut volts: Vec<f64>, amps: &[f64], good: f64) -> Vec<f64> {
        let Some((web, _)) = self.levels.first() else {
            self.last.solve(amps, &mut volts);
            return volts;
        };
        let enough = dot(amps, amps) * good * good;
        let mut rest = vec![0.0; amps.len()];
        web.currents(&volts, &mut rest);
        rest.iter_mut().zip(amps).for_each(|(r, a)| *r = a - *r);
        let mut way = vec![0.0; amps.len()];
        let mut better = vec![0.0; amps.len()];
        let mut gives = vec![0.0; amps.len()];
        let mut size = 0.0;
        for step in 0..200 {
            if dot(&rest, &rest) <= enough {
                break;
            }
            self.guess(0, &rest, &mut better);
            // The guess isn't quite linear, so make sure that ways don't disturb each other.
            let back = if step == 0 { 0.0 } else { dot(&better, &gives) / size };
            way.par_chunks_mut(BLOCK).zip(better.par_chunks(BLOCK)).for_each(|(way, better)| {
                way.iter_mut().zip(better).for_each(|(w, b)| *w = b - back * *w);
            });
            web.currents(&way, &mut gives);
            size = dot(&way, &gives);
            if size <= 0.0 {
                break;
            }
            let length = dot(&way, &rest) / size;
            add(&mut volts, length, &way);
            add(&mut rest, -length, &gives);
        }
        volts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of so many squares with a resistance of 1 ohm each.
    fn sheet(side: u32) -> Vec<(u32, u32, f64)> {
        let mut links = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let n = y * side + x;
                if x + 1 < side {
                    links.push((n, n + 1, 1.0));
                }
                if y + 1 < side {
                    links.push((n, n + side, 1.0));
                }
            }
        }
        links
    }

    fn check(web: &Web, amps: &[f64], volts: &[f64]) {
        let mut gives = vec![0.0; amps.len()];
        web.currents(volts, &mut gives);
        let worst = gives.iter().zip(amps).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        assert!(worst < 1e-8, "{worst}");
    }

    #[test]
    fn small_and_large_sheets() {
        for side in [3, 40, 300] {
            let count = (side * side) as usize;
            let mut ground = vec![0.0; count];
            ground[0] = 1.0;
            let web = Web::new(count, &sheet(side), ground);
            let mut amps = vec![0.0; count];
            amps[count - 1] = 1.0;
            let solver = Solver::new(web.clone());
            let volts = solver.solve(&amps);
            // All of it leaves through the first node.
            assert!((volts[0] - 1.0).abs() < 1e-7, "{}", volts[0]);
            check(&web, &amps, &volts);
            amps[count / 2] = 0.5;
            let more = solver.solve_from(volts, &amps);
            assert!((more[0] - 1.5).abs() < 1e-7, "{}", more[0]);
            check(&web, &amps, &more);
        }
    }

    #[test]
    fn conductances_of_all_sizes() {
        let side = 120;
        let count = (side * side) as usize;
        let mut links = sheet(side);
        for (i, l) in links.iter_mut().enumerate() {
            l.2 = 10_f64.powi((i * 7919 % 9) as i32 - 4);
        }
        let mut ground = vec![0.0; count];
        ground[count / 2] = 1e6;
        let web = Web::new(count, &links, ground);
        let mut amps = vec![0.0; count];
        (amps[5], amps[count - 7]) = (2.0, -1.5);
        check(&web, &amps, &Solver::new(web.clone()).solve(&amps));
    }

    /// Sheets with weak links between them, as heat has them, and another ground later.
    #[test]
    fn layers_and_a_new_ground() {
        let side = 60;
        let one = side * side;
        let mut links = Vec::new();
        for layer in 0..4_u32 {
            let value = [1.0, 0.02, 0.02, 1.0][layer as usize];
            let own = sheet(side).into_iter();
            links.extend(own.map(|l| (l.0 + layer * one, l.1 + layer * one, value)));
            if layer < 3 {
                links.extend((0..one).map(|i| (i + layer * one, i + (layer + 1) * one, 0.05)));
            }
        }
        let count = 4 * one as usize;
        let ground = |value: f64| (0..count).map(|i| value * (1 + i % 3) as f64).collect();
        let mut amps = vec![0.0; count];
        (amps[7], amps[count - 99]) = (1.0, 0.3);
        let web = Web::new(count, &links, ground(1e-4));
        let mut solver = Solver::new(web.clone());
        let sizes: Vec<usize> = solver.levels.iter().map(|l| l.0.len()).collect();
        assert!(sizes.windows(2).all(|s| s[1] as f64 <= 0.5 * s[0] as f64), "{sizes:?}");
        check(&web, &amps, &solver.solve(&amps));
        solver.set_ground(ground(3e-4));
        check(&Web::new(count, &links, ground(3e-4)), &amps, &solver.solve(&amps));
    }

    #[test]
    fn links_add_up() {
        let links = [(0, 1, 1.0), (1, 0, 2.0), (1, 1, 5.0), (1, 2, 1.0), (0, 1, 3.0)];
        let web = Web::new(3, &links, vec![1.0, 0.0, 0.0]);
        assert_eq!(web.links(1).collect::<Vec<_>>(), [(0, 6.0), (2, 1.0)]);
        assert_eq!(web.sum, [7.0, 7.0, 1.0]);
    }
}
