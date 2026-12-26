//! What comes out at each receiver when a chip switches its line once. From that follows what any ones and zeros
//! become, such as those of a board that runs in the simulation: a line only adds up what goes in.

use crate::eye::{Signal, lasts};
use crate::traffic::Traffic;
use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_wave::{Clocking, STEPS};

/// The chip that switches a line.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Drive {
    pub ohms: f64,
    /// From 10 % to 90 %, in seconds.
    pub edge: f64,
    /// What each pin of the line holds, in farads.
    pub farads: f64,
}

impl Default for Drive {
    /// A usual output of a small chip.
    fn default() -> Drive {
        Drive { ohms: 45.0, edge: 2e-9, farads: 5e-12 }
    }
}

/// What one receiver gets of a step of 1 V behind the ohms of the chip that sends it.
#[derive(Clone, PartialEq, Debug)]
pub struct Step {
    /// One net, or the two of a pair with the positive one first, where the signal is received.
    pub nets: Vec<NetId>,
    /// The parts that send and receive, by their place among the parts of the board.
    pub from: u32,
    pub to: u32,
    /// From one value to the next, in seconds.
    pub every: f64,
    /// In volts. The first value is when the middle of the edge leaves the chip that sends.
    pub volts: Vec<f64>,
    /// How much of the way could not be worked out, in millimetres.
    pub unknown: f64,
}

/// How well an edge arrives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shape {
    /// When half of it is there, in seconds.
    pub late: f64,
    /// How far it goes past where it ends, as a part of the whole step.
    pub over: f64,
    /// How far it falls back after that, as a part of the whole step.
    pub back: f64,
    /// Whether it goes back over the middle, which a receiver may count as another edge.
    pub is_twice: bool,
    /// From when on it stays within a tenth of where it ends, in seconds.
    pub calm: f64,
}

/// Follows an edge from each chip on the line of a net to all others. `drive` says what a chip does, where that is
/// known. `None` stands for what is usual for such a line.
pub fn steps(advisor: &Advisor, board: &Board, net: NetId, drive: Option<Drive>) -> Vec<Step> {
    let own = advisor.intent.line(net);
    let partner = advisor.intent.net(net).partner.map_or(own, |p| advisor.intent.line(p));
    let traffic = |n: NetId, duty| {
        if !own.contains(&n) && !partner.contains(&n) {
            return None;
        }
        let usual = own.iter().find_map(|&n| Traffic::of(advisor.intent.net(n).bus, duty));
        let drive = drive.or(if usual.is_none() { Some(Drive::default()) } else { None });
        let plain = Traffic { speed: 0.0, edge: 0.0, ohms: 0.0, volts: 1.0, again: 1.0, end: None, pin: (0.0, 30e-12), limit: None };
        let t = Traffic { volts: 1.0, ..usual.unwrap_or(plain) };
        Some(match drive {
            Some(d) => Traffic { edge: d.edge, ohms: d.ohms, pin: (d.farads, t.pin.1), ..t },
            None => t,
        })
    };
    let mut out = Vec::new();
    for s in Signal::all(advisor, board, &traffic) {
        // Long enough that all is calm before the next one, so that one edge is seen alone.
        let bit = (8.0 * s.traffic.edge).max(lasts(&s) / 16.0);
        let clocking = Clocking::new(bit, s.traffic.edge, lasts(&s) + 16.0 * bit);
        for w in &s.ways {
            let Some(through) = s.steady(w, &clocking.hertz()) else { continue };
            let pulse = clocking.pulse(&through);
            // A bit is an edge up and, a bit later, one down. The first edge comes one bit after the start.
            let mut volts = pulse;
            for i in STEPS..volts.len() {
                volts[i] += volts[i - STEPS];
            }
            let first: f64 = volts[..STEPS / 2].iter().sum::<f64>() / (STEPS / 2) as f64;
            volts.drain(..STEPS);
            volts.iter_mut().for_each(|v| *v -= first);
            let every = bit / STEPS as f64;
            out.push(Step { nets: w.nets.clone(), from: w.from, to: w.to, every, volts, unknown: s.channel.unknown });
        }
    }
    out
}

impl Step {
    /// Where it ends, in volts.
    pub fn end(&self) -> f64 {
        let last = &self.volts[self.volts.len() - (self.volts.len() / 8).max(1)..];
        last.iter().sum::<f64>() / last.len() as f64
    }

    /// Some seconds after the edge.
    pub fn at(&self, seconds: f64) -> f64 {
        let place = seconds / self.every;
        if place < 0.0 {
            return 0.0;
        }
        let i = place as usize;
        match (self.volts.get(i), self.volts.get(i + 1)) {
            (Some(a), Some(b)) => a + (b - a) * (place - i as f64),
            _ => self.end(),
        }
    }

    /// What the receiver sees at some times if the chip that sends goes to other volts at other times: `changes` has
    /// the seconds and the volts from then on, in order, and it was at `before` for a long time.
    pub fn follow(&self, before: f64, changes: &[(f64, f64)], at: &[f64]) -> Vec<f64> {
        let end = self.end();
        // What happened longer ago than this has come to its end.
        let long = self.every * self.volts.len() as f64;
        let mut out = Vec::with_capacity(at.len());
        for &t in at {
            let done = changes.partition_point(|c| c.0 <= t - long);
            let mut from = if done == 0 { before } else { changes[done - 1].1 };
            let mut volts = from * end;
            for &(when, to) in changes[done..].iter().take_while(|c| c.0 <= t) {
                volts += (to - from) * self.at(t - when);
                from = to;
            }
            out.push(volts);
        }
        out
    }

    pub fn shape(&self) -> Shape {
        let end = self.end();
        let part = |i: usize| self.volts[i] / end;
        let count = self.volts.len();
        let half = (0..count).find(|&i| part(i) >= 0.5).unwrap_or(0);
        // Between two values.
        let before = if half > 0 { (part(half) - 0.5) / (part(half) - part(half - 1)) } else { 0.0 };
        let top = (half..count).max_by(|&a, &b| part(a).total_cmp(&part(b))).unwrap_or(half);
        let low = (top..count).map(part).fold(1.0, f64::min);
        let calm = (0..count).rev().find(|&i| (part(i) - 1.0).abs() > 0.1).map_or(0, |i| i + 1);
        Shape {
            late: (half as f64 - before) * self.every,
            over: (part(top) - 1.0).max(0.0),
            back: 1.0 - low,
            is_twice: (half..count).any(|i| part(i) < 0.5),
            calm: calm as f64 * self.every,
        }
    }
}

impl Shape {
    /// Whether a receiver may take it for more than one edge, or gets more volts than it should.
    pub fn is_wild(&self) -> bool {
        self.is_twice || self.over > WILD || self.back > 0.3
    }
}

/// So much past the end, as a part of the step, is more than the input of a chip should get.
const WILD: f64 = 0.2;
/// Usual resistors in a line, in ohms.
const RESISTORS: [f64; 5] = [22.0, 33.0, 47.0, 68.0, 100.0];

/// The smallest resistor right at the chip that sends which makes the edge calm everywhere, and the worst that is left.
pub fn calming(advisor: &Advisor, board: &Board, net: NetId, from: u32, drive: Drive) -> Option<(f64, Shape)> {
    RESISTORS.into_iter().find_map(|ohms| {
        let all = steps(advisor, board, net, Some(Drive { ohms: drive.ohms + ohms, ..drive }));
        let shapes = all.iter().filter(|s| s.from == from).map(Step::shape);
        let worst = shapes.max_by(|a, b| (a.over.max(a.back)).total_cmp(&b.over.max(b.back)))?;
        (!worst.is_wild()).then_some((ohms, worst))
    })
}

impl Drive {
    /// What is usual for the bus of a net.
    pub fn usual(advisor: &Advisor, net: NetId) -> Drive {
        let known = advisor.intent.line(net).iter().find_map(|&n| Traffic::of(advisor.intent.net(n).bus, None));
        known.map_or(Drive::default(), |t| Drive { ohms: t.ohms, edge: t.edge, farads: t.pin.0 })
    }
}
