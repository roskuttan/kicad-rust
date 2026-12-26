//! Nets between digital pins, with their resistors and capacitors. Between two edges their voltages
//! follow a formula that is exact, so nothing has to be solved step by step. That is what lets
//! displays and memories run at the pace of the real ones.

use std::sync::Arc;

/// What a pin and a centimetre of track add to a net, in farads.
pub(super) const PIN: f64 = 5e-12;
pub(super) const TRACK: f64 = 1e-12;
/// The least that a net has.
const LEAST: f64 = 2e-12;
/// Moments at which a net with several capacitors is looked at for a crossing.
const LOOKS: i32 = 40;

/// Where a resistor of a web leads to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Far {
    /// Another net of the same web, by its place.
    Own(usize),
    /// A node of the circuit around it, and what is lost on the way, in volts.
    Node(usize, f64),
}

/// A resistor from a net of the web.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Link {
    pub from: usize,
    pub to: Far,
    pub ohms: f64,
}

/// How fast a web settles, which only depends on what is switched on.
#[derive(Debug)]
struct Modes {
    /// Which links are closed.
    key: Vec<bool>,
    /// The conductances, as rows.
    web: Vec<f64>,
    /// How fast each part dies out, per second, and how it is spread over the nets.
    rates: Vec<f64>,
    shapes: Vec<f64>,
}

#[derive(Clone, Debug)]
pub(super) struct Web {
    farads: Arc<Vec<f64>>,
    /// Links that are always there, then those that are switched.
    fixed: Arc<Vec<Link>>,
    begun: f64,
    /// The voltages that it goes to, and how much of each part is left at the start.
    rest: Vec<f64>,
    parts: Vec<f64>,
    now: Arc<Modes>,
    known: Arc<Vec<Arc<Modes>>>,
}

/// Solves a symmetric matrix for its directions, which are the columns of the second. By turns
/// (Jacobi), as webs are small.
fn directions(a: &mut [f64], n: usize) -> Vec<f64> {
    let mut v = vec![0.0; n * n];
    (0..n).for_each(|i| v[i * n + i] = 1.0);
    for _ in 0..60 {
        let mut most = 0.0_f64;
        for p in 0..n {
            for q in p + 1..n {
                let scale = (a[p * n + p] * a[q * n + q]).abs().sqrt();
                if a[p * n + q].abs() <= 1e-15 * scale {
                    continue;
                }
                most = most.max(a[p * n + q].abs() / scale.max(1e-300));
                let turn = (a[q * n + q] - a[p * n + p]) / (2.0 * a[p * n + q]);
                let t = turn.signum() / (turn.abs() + (turn * turn + 1.0).sqrt());
                let t = if turn == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (x, y) = (a[k * n + p], a[k * n + q]);
                    (a[k * n + p], a[k * n + q]) = (c * x - s * y, s * x + c * y);
                }
                for k in 0..n {
                    let (x, y) = (a[p * n + k], a[q * n + k]);
                    (a[p * n + k], a[q * n + k]) = (c * x - s * y, s * x + c * y);
                    let (x, y) = (v[k * n + p], v[k * n + q]);
                    (v[k * n + p], v[k * n + q]) = (c * x - s * y, s * x + c * y);
                }
            }
        }
        if most < 1e-13 {
            break;
        }
    }
    v
}

/// Solves `web * x = right`, for a matrix with a strong diagonal.
fn solve(web: &[f64], right: &[f64]) -> Vec<f64> {
    let n = right.len();
    if let ([g], [i]) = (web, right) {
        return vec![i / g];
    }
    let (mut a, mut x) = (web.to_vec(), right.to_vec());
    for i in 0..n {
        for k in i + 1..n {
            let f = a[k * n + i] / a[i * n + i];
            if f != 0.0 {
                (i..n).for_each(|j| a[k * n + j] -= f * a[i * n + j]);
                x[k] -= f * x[i];
            }
        }
    }
    for i in (0..n).rev() {
        let sum: f64 = (i + 1..n).map(|j| a[i * n + j] * x[j]).sum();
        x[i] = (x[i] - sum) / a[i * n + i];
    }
    x
}

impl Modes {
    fn new(farads: &[f64], links: &[Link], key: Vec<bool>) -> Modes {
        let n = farads.len();
        let mut web = vec![0.0; n * n];
        // So that nothing is ever left hanging in the air.
        (0..n).for_each(|i| web[i * n + i] = 1e-12);
        for l in links.iter().zip(&key).filter(|(_, on)| **on).map(|(l, _)| l) {
            let g = 1.0 / l.ohms;
            web[l.from * n + l.from] += g;
            if let Far::Own(to) = l.to {
                web[to * n + to] += g;
                web[l.from * n + to] -= g;
                web[to * n + l.from] -= g;
            }
        }
        if n == 1 {
            return Modes { key, rates: vec![web[0] / farads[0]], shapes: vec![1.0], web };
        }
        let root: Vec<f64> = farads.iter().map(|c| c.sqrt()).collect();
        let mut even: Vec<f64> =
            (0..n * n).map(|k| web[k] / (root[k / n] * root[k % n])).collect();
        let shapes = directions(&mut even, n);
        let rates = (0..n).map(|k| even[k * n + k].max(1e-9)).collect();
        Modes { key, web, rates, shapes }
    }
}

impl Web {
    /// Capacitors to somewhere steady, by the nets of the web, and links that are always there. All
    /// starts at zero volts.
    pub fn new(farads: Vec<f64>, fixed: Vec<Link>) -> Web {
        let farads: Vec<f64> = farads.into_iter().map(|c| c.max(LEAST)).collect();
        let n = farads.len();
        let now = Arc::new(Modes::new(&farads, &[], Vec::new()));
        let (farads, fixed) = (Arc::new(farads), Arc::new(fixed));
        let (rest, parts) = (vec![0.0; n], vec![0.0; n]);
        Web { farads, fixed, begun: 0.0, rest, parts, now, known: Arc::default() }
    }

    /// The nodes of the circuit that its own resistors lead to.
    pub fn hangs_on(&self) -> impl Iterator<Item = usize> + '_ {
        self.fixed.iter().filter_map(|l| match l.to {
            Far::Node(node, _) => Some(node),
            Far::Own(_) => None,
        })
    }

    /// The voltage of one of its nets.
    pub fn volts(&self, spot: usize, time: f64) -> f64 {
        let n = self.rest.len();
        let past = (time - self.begun).max(0.0);
        if n == 1 {
            return self.rest[0] + self.parts[0] * (-self.now.rates[0] * past).exp();
        }
        let left = |k: usize| {
            self.now.shapes[spot * n + k] * self.parts[k] * (-self.now.rates[k] * past).exp()
        };
        self.rest[spot] + (0..n).map(left).sum::<f64>() / self.farads[spot].sqrt()
    }

    /// Finds how fast it settles with these links.
    fn switch(&mut self, links: &[(Link, bool)]) {
        let fixed = self.fixed.len();
        let is_same = |m: &Modes| {
            m.key.len() == fixed + links.len()
                && m.key[fixed..].iter().zip(links).all(|(a, b)| *a == b.1)
        };
        if is_same(&self.now) {
            return;
        }
        let known = self.known.iter().find(|m| is_same(m)).cloned();
        self.now = known.unwrap_or_else(|| {
            let all: Vec<Link> =
                self.fixed.iter().copied().chain(links.iter().map(|l| l.0)).collect();
            let key = self.fixed.iter().map(|_| true).chain(links.iter().map(|l| l.1));
            let new = Arc::new(Modes::new(&self.farads, &all, key.collect()));
            Arc::make_mut(&mut self.known).push(new.clone());
            new
        });
    }

    /// The same for a single net, which most are.
    fn change_one(&mut self, time: f64, links: &[(Link, bool)], around: &[f64]) {
        let before = self.volts(0, time);
        self.switch(links);
        let on = links.iter().filter(|l| l.1).map(|l| &l.0);
        let into = self.fixed.iter().chain(on).map(|l| match l.to {
            Far::Node(node, lost) => (around[node] - lost) / l.ohms,
            Far::Own(_) => 0.0,
        });
        self.rest[0] = into.sum::<f64>() / self.now.web[0];
        self.parts[0] = before - self.rest[0];
        self.begun = time;
    }

    /// Something was switched, or the voltages around it have changed. `links`: all that can be
    /// switched, and whether they are on. `around` has the voltages of the nodes.
    pub fn change(&mut self, time: f64, links: &[(Link, bool)], around: &[f64]) {
        let n = self.rest.len();
        if n == 1 {
            return self.change_one(time, links, around);
        }
        let before: Vec<f64> = (0..n).map(|i| self.volts(i, time)).collect();
        self.switch(links);
        let mut into = vec![0.0; n];
        let on = links.iter().filter(|l| l.1).map(|l| &l.0);
        for l in self.fixed.iter().chain(on) {
            if let Far::Node(node, lost) = l.to {
                into[l.from] += (around[node] - lost) / l.ohms;
            }
        }
        self.rest = solve(&self.now.web, &into);
        self.begun = time;
        for k in 0..n {
            let part = |i: usize| {
                self.now.shapes[i * n + k] * self.farads[i].sqrt() * (before[i] - self.rest[i])
            };
            self.parts[k] = (0..n).map(part).sum();
        }
    }

    /// When a net next gets above a level, or below it, if nothing changes. From a moment on.
    pub fn crosses(&self, spot: usize, level: f64, rises: bool, from: f64) -> f64 {
        let is_past = |v: f64| if rises { v > level } else { v < level };
        if is_past(self.volts(spot, from)) {
            return from;
        }
        if self.rest.len() == 1 {
            if !is_past(self.rest[0]) {
                return f64::INFINITY;
            }
            let part = (level - self.rest[0]) / self.parts[0];
            return (self.begun - part.ln() / self.now.rates[0]).max(from);
        }
        let rates = &self.now.rates;
        let (slow, fast) = rates.iter().fold((f64::MAX, 0.0_f64), |(s, f), &r| (s.min(r), f.max(r)));
        let (first, last) = (0.02 / fast, 40.0 / slow);
        let growth = (last / first).powf(1.0 / f64::from(LOOKS));
        let mut before = from;
        for k in 0..=LOOKS {
            let at = (self.begun + first * growth.powi(k)).max(from);
            if !is_past(self.volts(spot, at)) {
                before = at;
                continue;
            }
            let mut ends = [before, at];
            for _ in 0..50 {
                let middle = 0.5 * (ends[0] + ends[1]);
                ends[usize::from(is_past(self.volts(spot, middle)))] = middle;
                if ends[1] - ends[0] < 1e-12 {
                    break;
                }
            }
            return ends[1];
        }
        f64::INFINITY
    }

    /// Moments between two others that draw its curves well.
    pub fn moments(&self, until: f64) -> impl Iterator<Item = f64> + '_ {
        let rates = self.now.rates.iter();
        let mut all: Vec<f64> = rates
            .flat_map(|r| [0.0, 0.1, 0.25, 0.45, 0.7, 1.0, 1.4, 2.0, 3.0, 5.0].map(|k| k / r))
            .map(|t| self.begun + t)
            .filter(|t| *t < until)
            .collect();
        all.sort_by(f64::total_cmp);
        all.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, part: f64) {
        assert!((a - b).abs() <= part * b.abs().max(1e-12), "{a} instead of {b}");
    }

    /// An I²C line: pulled up by 4.7 kΩ, with 50 pF, and pulled low by 25 Ω.
    #[test]
    fn a_line_rises_slowly_and_falls_quickly() {
        let up = Link { from: 0, to: Far::Node(1, 0.0), ohms: 4700.0 };
        let mut web = Web::new(vec![50e-12], vec![up]);
        let pin = Link { from: 0, to: Far::Node(0, 0.0), ohms: 25.0 };
        let around = [0.0, 3.3];
        web.change(0.0, &[(pin, false)], &around);
        let at = web.crosses(0, 0.7 * 3.3, true, 0.0);
        close(at, 4700.0 * 50e-12 * (1.0_f64 / 0.3).ln(), 1e-6);
        close(web.volts(0, at), 0.7 * 3.3, 1e-9);
        web.change(1e-3, &[(pin, true)], &around);
        close(web.crosses(0, 0.99, false, 1e-3) - 1e-3, 25.0 * 50e-12 * (3.3_f64 / 0.99).ln(), 0.02);
        close(web.volts(0, 1.0), 3.3 * 25.0 / 4725.0, 1e-6);
        assert_eq!(web.crosses(0, 2.0, true, 2e-3), f64::INFINITY);
    }

    /// Two nets with a resistor between them, against many tiny steps.
    #[test]
    fn a_web_of_three_is_as_if_solved_step_by_step() {
        let farads = [20e-12, 47e-12, 5e-12];
        let fixed = [
            Link { from: 0, to: Far::Own(1), ohms: 330.0 },
            Link { from: 1, to: Far::Own(2), ohms: 1000.0 },
            Link { from: 1, to: Far::Node(1, 0.0), ohms: 10e3 },
        ];
        let pin = Link { from: 0, to: Far::Node(1, 0.7), ohms: 40.0 };
        let mut web = Web::new(farads.to_vec(), fixed.to_vec());
        let around = [0.0, 5.0];
        web.change(0.0, &[(pin, true)], &around);
        let mut v = [0.0_f64; 3];
        let step = 1e-13;
        for _ in 0..400_000 {
            let into = [
                (4.3 - v[0]) / 40.0 + (v[1] - v[0]) / 330.0,
                (v[0] - v[1]) / 330.0 + (v[2] - v[1]) / 1000.0 + (5.0 - v[1]) / 10e3,
                (v[1] - v[2]) / 1000.0,
            ];
            (0..3).for_each(|i| v[i] += step * into[i] / farads[i]);
        }
        (0..3).for_each(|i| close(web.volts(i, 4e-8), v[i], 1e-4));
        let at = web.crosses(2, 2.5, true, 0.0);
        close(web.volts(2, at), 2.5, 1e-3);
        assert!(web.volts(2, at - 1e-10) < 2.5);
    }
}
