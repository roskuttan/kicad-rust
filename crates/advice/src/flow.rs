//! How a current spreads over a web of resistors.

/// Resistors between numbered nodes. Nodes that are joined without any resistance become one.
#[derive(Clone, Default, Debug)]
pub struct Web {
    /// Each node with the one that it was joined to.
    joined: Vec<u32>,
    pub bars: Vec<(u32, u32, f64)>,
}

/// Less than this is no resistance, in ohms.
const NOTHING: f64 = 1e-7;

impl Web {
    pub fn node(&mut self) -> u32 {
        self.joined.push(self.joined.len() as u32);
        self.joined.len() as u32 - 1
    }

    pub fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.root(a), self.root(b));
        self.joined[a.max(b) as usize] = a.min(b);
    }

    pub fn root(&self, mut n: u32) -> u32 {
        while self.joined[n as usize] != n {
            n = self.joined[n as usize];
        }
        n
    }

    /// Gives back the number of the new resistor.
    pub fn bar(&mut self, a: u32, b: u32, ohms: f64) -> usize {
        self.bars.push((a, b, ohms.max(NOTHING)));
        self.bars.len() - 1
    }

    /// Which nodes something else is joined to.
    pub fn is_joined(&self) -> Vec<bool> {
        let roots: Vec<u32> = (0..self.joined.len() as u32).map(|n| self.root(n)).collect();
        let mut count = vec![0; roots.len()];
        roots.iter().for_each(|&r| count[r as usize] += 1);
        roots.iter().map(|&r| count[r as usize] > 1).collect()
    }

    /// What hangs together if some of the resistors are gone: all others count as no resistance.
    pub fn joined_without(&self, gone: &[usize]) -> Web {
        let mut left = Web { joined: self.joined.clone(), bars: Vec::new() };
        let mut is_gone = vec![false; self.bars.len()];
        gone.iter().for_each(|&i| is_gone[i] = true);
        for (bar, _) in self.bars.iter().zip(is_gone).filter(|b| !b.1) {
            left.join(bar.0, bar.1);
        }
        left
    }

    /// The part of the web that hangs together with a node, ready for calculations.
    pub fn around(&self, from: u32) -> Solver {
        let ends: Vec<(u32, u32)> =
            self.bars.iter().map(|b| (self.root(b.0), self.root(b.1))).collect();
        let mut at: Vec<Vec<(u32, f64)>> = vec![Vec::new(); self.joined.len()];
        for (&(a, b), bar) in ends.iter().zip(&self.bars) {
            if a != b {
                at[a as usize].push((b, 1.0 / bar.2));
                at[b as usize].push((a, 1.0 / bar.2));
            }
        }
        let mut place = vec![None; self.joined.len()];
        let mut nodes = vec![self.root(from)];
        place[nodes[0] as usize] = Some(0);
        let mut done = 0;
        while let Some(&n) = nodes.get(done) {
            done += 1;
            for &(m, _) in &at[n as usize] {
                if place[m as usize].is_none() {
                    place[m as usize] = Some(nodes.len() as u32);
                    nodes.push(m);
                }
            }
        }
        let own = |n: u32| place[n as usize].unwrap_or(0);
        let links = nodes.iter().map(|&n| at[n as usize].iter().map(|l| (own(l.0), l.1)).collect());
        Solver {
            links: links.collect(),
            places: (0..self.joined.len() as u32).map(|n| place[self.root(n) as usize]).collect(),
        }
    }
}

pub struct Solver {
    /// For each node its neighbours, with what the resistors there let through.
    links: Vec<Vec<(u32, f64)>>,
    /// For each node of the web its place in here.
    places: Vec<Option<u32>>,
}

impl Solver {
    pub fn place(&self, node: u32) -> Option<u32> {
        self.places[node as usize]
    }

    pub fn count(&self) -> usize {
        self.links.len()
    }

    /// The voltage at each node over that at `to`, with one ampere from the first node to there.
    pub fn volts(&self, to: u32) -> Vec<f64> {
        let mut amps = vec![0.0; self.links.len()];
        amps[0] = 1.0;
        self.volts_with(amps, to)
    }

    /// The voltage at each node over that at `to`, with so much current put into each. What is put
    /// in altogether leaves at `to`.
    pub fn volts_with(&self, amps: Vec<f64>, to: u32) -> Vec<f64> {
        let (count, to) = (self.links.len(), to as usize);
        let sum: Vec<f64> = self.links.iter().map(|l| l.iter().map(|l| l.1).sum()).collect();
        let mut volts = vec![0.0; count];
        let mut rest = amps;
        rest[to] = 0.0;
        if rest.iter().all(|a| *a == 0.0) {
            return volts;
        }
        // Conjugate gradients, each node scaled by what it lets through.
        let scaled =
            |rest: &[f64]| -> Vec<f64> { rest.iter().zip(&sum).map(|(r, s)| r / s).collect() };
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let mut way = scaled(&rest);
        way[to] = 0.0;
        let mut size = dot(&rest, &way);
        let enough = size * 1e-18;
        for _ in 0..4 * count + 50 {
            let mut gives = vec![0.0; count];
            for (n, links) in self.links.iter().enumerate().filter(|(n, _)| *n != to) {
                let around: f64 = links.iter().map(|&(m, g)| g * way[m as usize]).sum();
                gives[n] = sum[n] * way[n] - around;
            }
            let step = size / dot(&way, &gives);
            for n in 0..count {
                volts[n] += step * way[n];
                rest[n] -= step * gives[n];
            }
            let next = scaled(&rest);
            let now = dot(&rest, &next);
            if now <= enough {
                break;
            }
            for (w, n) in way.iter_mut().zip(next) {
                *w = n + now / size * *w;
            }
            way[to] = 0.0;
            size = now;
        }
        volts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ladder of 1 ohm rails and 1 ohm rungs.
    fn ladder(rungs: u32) -> (Web, Vec<(u32, u32)>) {
        let mut web = Web::default();
        let ends: Vec<(u32, u32)> = (0..rungs).map(|_| (web.node(), web.node())).collect();
        for w in ends.windows(2) {
            web.bar(w[0].0, w[1].0, 1.0);
            web.bar(w[0].1, w[1].1, 1.0);
        }
        for &(a, b) in &ends {
            web.bar(a, b, 1.0);
        }
        (web, ends)
    }

    #[test]
    fn long_ladders_have_the_known_resistance() {
        let (web, ends) = ladder(200);
        let solver = web.around(ends[0].0);
        let volts = solver.volts(solver.place(ends[0].1).unwrap());
        // r = (2 + r) / (3 + r) for a ladder without end.
        assert!((volts[0] - (3f64.sqrt() - 1.0)).abs() < 1e-9, "{}", volts[0]);
    }

    #[test]
    fn current_splits_between_two_ways() {
        let mut web = Web::default();
        let n: Vec<u32> = (0..5).map(|_| web.node()).collect();
        web.join(n[1], n[4]);
        web.bar(n[0], n[1], 1.0);
        web.bar(n[0], n[2], 2.0);
        web.bar(n[2], n[4], 1.0);
        let alone = n[3];
        let solver = web.around(n[0]);
        assert_eq!(solver.place(alone), None);
        assert_eq!(solver.place(n[1]), solver.place(n[4]));
        let volts = solver.volts(solver.place(n[4]).unwrap());
        assert!((volts[0] - 0.75).abs() < 1e-12);
        let middle = volts[solver.place(n[2]).unwrap() as usize];
        assert!((volts[0] - middle - 0.5).abs() < 1e-12);
    }
}
