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
        let mut web = Web { start, to, value, ground, sum: Vec::new() };
        web.sum =
            (0..count).map(|i| web.ground[i] + web.links(i).map(|l| l.1).sum::<f64>()).collect();
        web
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
                let (mut around, mut outside) = (0.0, 0.0);
                for (n, g) in self.links(first + i) {
                    match n.checked_sub(first).filter(|n| *n < volts.len()) {
                        Some(n) => around += if n < i { g * volts[n] } else { 0.0 },
                        None => outside += g,
                    }
                }
                // What other blocks do at the same time must not add up to too much.
                volts[i] = (rest[first + i] + around) / (self.sum[first + i] + outside);
            }
        });
    }

    /// The same backwards, from any voltages.
    fn relax_back(&self, rest: &[f64], volts: &mut [f64]) {
        let before = volts.to_vec();
        volts.par_chunks_mut(BLOCK).enumerate().for_each(|(block, volts)| {
            let first = block * BLOCK;
            for i in (0..volts.len()).rev() {
                let (mut around, mut outside) = (0.0, 0.0);
                for (n, g) in self.links(first + i) {
                    match n.checked_sub(first).filter(|n| *n < volts.len()) {
                        Some(n) => around += g * volts[n],
                        None => {
                            around += g * before[n];
                            outside += g;
                        }
                    }
                }
                let own = self.sum[first + i];
                volts[i] = (rest[first + i] + around + outside * volts[i]) / (own + outside);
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
            let is_hub = self.start[hub + 1] - self.start[hub] >= HUB || least == 0.0;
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

/// A web with its coarser copies, ready to be solved for any currents.
#[derive(Debug)]
pub struct Solver {
    /// From fine to coarse, each with the node of the next one that each node belongs to.
    levels: Vec<(Web, Vec<u32>)>,
    last: Small,
}

/// Work is shared in blocks of so many nodes. Their size doesn't depend on the computer, so that
/// results don't either.
const BLOCK: usize = 32_768;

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
        let mut levels: Vec<(Web, Vec<u32>)> = Vec::new();
        let mut here = web;
        while here.len() > SMALL {
            let half = |web: &Web, fits: f64| {
                let (group, count) = web.pairs(fits);
                let next = web.joined(&group, count);
                (group, next)
            };
            let (mut first, mut middle) = half(&here, FITS);
            let (mut second, mut next) = half(&middle, FITS);
            if next.len() * 10 > here.len() * 8 {
                (first, middle) = half(&here, 0.0);
                (second, next) = half(&middle, 0.0);
            }
            let of = |&g: &u32| if g == ALONE { ALONE } else { second[g as usize] };
            let group = first.iter().map(of).collect();
            levels.push((here, group));
            here = next;
        }
        let last = Small::new(&here);
        Solver { levels, last }
    }

    /// A good guess of the voltages, always the same for the same currents.
    fn guess(&self, level: usize, rest: &[f64], volts: &mut [f64]) {
        let Some((web, group)) = self.levels.get(level) else {
            return self.last.solve(rest, volts);
        };
        volts.fill(0.0);
        web.relax(rest, volts);
        let mut left = vec![0.0; web.len()];
        web.currents(volts, &mut left);
        let count = self.levels.get(level + 1).map_or(self.last.count, |l| l.0.len());
        let mut wanted = vec![0.0; count];
        for ((&g, r), l) in group.iter().zip(rest).zip(&left).filter(|g| *g.0.0 != ALONE) {
            wanted[g as usize] += r - l;
        }
        let coarse = self.coarse(level + 1, wanted);
        for (v, &g) in volts.iter_mut().zip(group).filter(|v| *v.1 != ALONE) {
            *v += coarse[g as usize];
        }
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
    pub fn solve_until(&self, mut volts: Vec<f64>, amps: &[f64], good: f64) -> Vec<f64> {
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
            for (w, b) in way.iter_mut().zip(&better) {
                *w = b - back * *w;
            }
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

    #[test]
    fn links_add_up() {
        let links = [(0, 1, 1.0), (1, 0, 2.0), (1, 1, 5.0), (1, 2, 1.0), (0, 1, 3.0)];
        let web = Web::new(3, &links, vec![1.0, 0.0, 0.0]);
        assert_eq!(web.links(1).collect::<Vec<_>>(), [(0, 6.0), (2, 1.0)]);
        assert_eq!(web.sum, [7.0, 7.0, 1.0]);
    }
}
