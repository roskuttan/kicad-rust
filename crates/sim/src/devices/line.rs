//! Lines without losses: what goes in at one end comes out at the other after a delay.

use super::{Device, Setup};
use crate::matrix::{Complex, Entry};
use crate::state::{Goal, Phase, Sim, SmallSignal};
use ecad_spice::Element;
use std::collections::VecDeque;

/// Two pairs of nodes with a wave in each direction. A wave is the voltage at an end plus the
/// current into it times the impedance.
pub struct Line {
    /// Both nodes of the first end, then of the second one.
    nodes: [usize; 4],
    /// The currents into both ends among the unknowns.
    currents: [usize; 2],
    impedance: f64,
    delay: f64,
    /// Where the slope of a wave changes more than this, the time is a break at the other end.
    allowed: [f64; 2],
    /// Voltage and current at each end at the start.
    start: [f64; 4],
    /// Entries of the currents in the equations of the nodes.
    inflow: [(Entry, Entry); 2],
    /// Entries of the two equations by the nodes and the currents.
    own: [[Entry; 6]; 2],
    /// The waves that left the ends, by time.
    past: VecDeque<(f64, [f64; 2])>,
    /// The waves that arrive at the ends now.
    arriving: [f64; 2],
}

impl Line {
    pub fn new(setup: &mut Setup, element: &Element) -> Result<Line, String> {
        let settings = &element.settings;
        let any = |names: &[&str]| settings.any(names);
        let impedance = any(&["z0", "zo"]).unwrap_or(0.0);
        if impedance <= 0.0 {
            return Err("a line needs an impedance above zero (z0)".to_string());
        }
        let delay = settings
            .get("td")
            .unwrap_or_else(|| settings.or("nl", 0.25) / settings.or("f", 1e9));
        if delay <= 0.0 {
            return Err("a line needs a delay above zero (td)".to_string());
        }
        let nodes: [usize; 4] = element.nodes[..4].try_into().expect("a line has four nodes");
        let currents = ["i1", "i2"].map(|name| setup.inner_current(element, name));
        let mut at = |row, column| setup.entries.at(row, column);
        let inflow = std::array::from_fn(|end| {
            (at(nodes[2 * end], currents[end]), at(nodes[2 * end + 1], currents[end]))
        });
        let columns = [nodes[0], nodes[1], nodes[2], nodes[3], currents[0], currents[1]];
        let own = currents.map(|row| columns.map(|column| at(row, column)));
        let list = settings.list("ic").unwrap_or_default();
        let start = ["v1", "i1", "v2", "i2"];
        let start = std::array::from_fn(|at| {
            settings.get(start[at]).or(list.get(at).copied()).unwrap_or(0.0)
        });
        Ok(Line {
            nodes,
            currents,
            impedance,
            delay,
            allowed: [settings.or("rel", 1.0), settings.or("abs", 1.0)],
            start,
            inflow,
            own,
            past: VecDeque::new(),
            arriving: [0.0; 2],
        })
    }

    /// The waves that leave the ends now.
    fn leaving(&self, sim: &Sim) -> [f64; 2] {
        [0, 1].map(|end| {
            sim.voltage(self.nodes[2 * end], self.nodes[2 * end + 1])
                + self.impedance * sim.x[self.currents[end]]
        })
    }

    /// The waves at an earlier moment, from a parabola through three points.
    fn at(&self, time: f64) -> [f64; 2] {
        let last = self.past.len() - 1;
        let third = (2..last).find(|&at| self.past[at].0 > time).unwrap_or(last);
        let [(t1, a), (t2, b), (t3, c)] =
            [self.past[third - 2], self.past[third - 1], self.past[third]];
        let f1 = (time - t2) * (time - t3) / ((t1 - t2) * (t1 - t3));
        let f2 = (time - t1) * (time - t3) / ((t2 - t1) * (t2 - t3));
        let f3 = (time - t1) * (time - t2) / ((t3 - t1) * (t3 - t2));
        [0, 1].map(|wave| f1 * a[wave] + f2 * b[wave] + f3 * c[wave])
    }

    /// Whether the slope of a wave changes from the second to the third point.
    fn bends(&self, points: [(f64, [f64; 2]); 3]) -> bool {
        let [(t1, a), (t2, b), (t3, c)] = points;
        let [relative, absolute] = self.allowed;
        (0..2).any(|wave| {
            let before = (b[wave] - a[wave]) / (t2 - t1);
            let after = (c[wave] - b[wave]) / (t3 - t2);
            let size = before.abs().max(after.abs());
            (after - before).abs() >= relative * size + absolute
        })
    }

    /// The factors of both equations at rest or for a sine, where `half` is half of the angle that
    /// passes during the delay. They are the sum and the difference of the equations of the ends,
    /// so they still hold where both ends are the same.
    fn factors(&self, half: f64) -> ([f64; 2], [f64; 2]) {
        let (sin, cos) = half.sin_cos();
        ([sin, self.impedance * cos], [cos, self.impedance * sin])
    }
}

impl Device for Line {
    fn load(&mut self, sim: &mut Sim) {
        for (plus, minus) in self.inflow {
            sim.matrix[plus] += 1.0;
            sim.matrix[minus] -= 1.0;
        }
        if sim.goal != Goal::Transient {
            // Both ends are the same, with a tiny resistance between them.
            let small = sim.gmin.max(1e-15) * self.impedance;
            let by_first = [1.0, -1.0, -1.0, 1.0, -small, 0.0];
            let by_second = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0];
            for (entries, factors) in self.own.iter().zip([by_first, by_second]) {
                for (&entry, factor) in entries.iter().zip(factors) {
                    sim.matrix[entry] += factor;
                }
            }
            return;
        }
        match sim.phase {
            Phase::First => {
                let mut leaving = self.leaving(sim);
                if sim.use_initial {
                    let [v1, i1, v2, i2] = self.start;
                    leaving = [v1 + self.impedance * i1, v2 + self.impedance * i2];
                }
                let times = [-2.0 * self.delay, -self.delay, 0.0];
                self.past = times.into_iter().map(|time| (time, leaving)).collect();
                self.arriving = [leaving[1], leaving[0]];
            }
            Phase::Predict => {
                let [first, second] = self.at(sim.time - self.delay);
                self.arriving = [second, first];
            }
            _ => {}
        }
        for end in 0..2 {
            let entries = &self.own[end];
            sim.matrix[entries[2 * end]] += 1.0;
            sim.matrix[entries[2 * end + 1]] -= 1.0;
            sim.matrix[entries[4 + end]] -= self.impedance;
            sim.right[self.currents[end]] += self.arriving[end];
        }
    }

    fn load_small(&self, _: &Sim, small: &mut SmallSignal) {
        for (plus, minus) in self.inflow {
            small.matrix[plus] += Complex::from(1.0);
            small.matrix[minus] -= Complex::from(1.0);
        }
        let ([sum_v, sum_i], [difference_v, difference_i]) =
            self.factors(0.5 * small.omega * self.delay);
        let voltages = Complex::new(0.0, sum_v);
        let currents = Complex::from(-sum_i);
        for (at, factor) in [voltages, -voltages, voltages, -voltages, currents, currents]
            .into_iter()
            .enumerate()
        {
            small.matrix[self.own[1][at]] += factor;
        }
        let voltages = Complex::from(difference_v);
        let currents = Complex::new(0.0, -difference_i);
        for (at, factor) in [voltages, -voltages, -voltages, voltages, currents, -currents]
            .into_iter()
            .enumerate()
        {
            small.matrix[self.own[0][at]] += factor;
        }
    }

    fn accept(&mut self, sim: &mut Sim) {
        let (time, count) = (sim.time, self.past.len());
        if sim.goal != Goal::Transient || count < 3 {
            return;
        }
        if time - self.past[count - 1].0 <= sim.breaks.near {
            return;
        }
        self.past.push_back((time, self.leaving(sim)));
        let points = [self.past[count - 2], self.past[count - 1], self.past[count]];
        if self.bends(points) {
            sim.breaks.add(points[1].0 + self.delay, time);
        }
        // Keep two points before the oldest time that may still be asked for.
        while self.past.len() > 3 && self.past[2].0 < time - self.delay {
            self.past.pop_front();
        }
    }

    fn limit_step(&self, sim: &Sim, step: &mut f64) {
        let count = self.past.len();
        if count < 3 {
            return;
        }
        let points =
            [self.past[count - 2], self.past[count - 1], (sim.time, self.leaving(sim))];
        if points[1].0 < sim.time && self.bends(points) {
            *step = step.min(points[1].0 + self.delay - sim.time);
        }
    }

    fn current(&self, sim: &Sim, terminal: usize) -> f64 {
        let current = sim.x[self.currents[terminal / 2 % 2]];
        if terminal % 2 == 0 { current } else { -current }
    }

    fn small_current(&self, _: &Sim, _: &SmallSignal, x: &[Complex], terminal: usize) -> Complex {
        let current = x[self.currents[terminal / 2 % 2]];
        if terminal % 2 == 0 { current } else { -current }
    }
}
