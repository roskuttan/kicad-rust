//! How several lines get from pads, vias or tracks into lanes side by side, and out of them again.
//!
//! All lines leave in one direction, and then turn into their lanes together. Lines never change
//! places on the way, so who is beside whom is known as soon as the first direction is.

use crate::dir::Dir;
use ecad_geom::{Pt, Vec2};
use std::f64::consts::SQRT_2;

/// Something that one of the lines starts at or goes to.
#[derive(Clone, Debug)]
pub struct End {
    pub at: Pt,
    /// The direction to go on in, if a track ends here.
    pub dir: Dir,
    /// How far its copper goes to each side.
    pub half: Vec2,
}

/// One way into the lanes.
#[derive(Clone, Debug)]
pub struct Fan {
    /// Which line has which lane. The first one is on the left, looking along `dir` with the y axis
    /// going down.
    pub order: Vec<usize>,
    /// The corners of each line, up to its lane.
    pub ways: Vec<Vec<Pt>>,
    /// Where the middle of the lanes starts.
    pub middle: Pt,
    /// Where the lanes go to.
    pub dir: Dir,
    pub cost: i64,
}

/// What lanes are like.
pub trait Lanes {
    /// The least distance between the middles of two lines.
    fn apart(&self, a: usize, b: usize) -> f64;

    /// How far each lane is from the middle of all of them, if the lines lie in this order.
    fn offsets(&self, order: &[usize]) -> Vec<f64> {
        let mut at = 0.0;
        let mut out = vec![0.0];
        for w in order.windows(2) {
            at += self.apart(w[0], w[1]);
            out.push(at);
        }
        out.iter().map(|o| o - at / 2.0).collect()
    }
}

/// How far things may be off because of rounding.
const NEAR: f64 = 20.0;

/// Places along a direction and across it.
#[derive(Clone, Copy)]
struct Frame {
    along: Vec2,
    across: Vec2,
}

impl Frame {
    fn of(dir: Dir) -> Frame {
        let v = dir.vector().vec();
        let along = v.scaled(1.0 / v.length());
        Frame { along, across: Vec2 { x: -along.y, y: along.x } }
    }

    fn see(&self, p: Pt) -> Vec2 {
        Vec2 { x: self.along.dot(p.vec()), y: self.across.dot(p.vec()) }
    }

    fn put(&self, x: f64, y: f64) -> Pt {
        let (a, b) = (self.along, self.across);
        Vec2 { x: a.x * x + b.x * y, y: a.y * x + b.y * y }.round()
    }

    /// How far a box goes in the direction.
    fn reach(&self, half: Vec2) -> f64 {
        // Along a diagonal, a line leaves a box at a side and not at a corner.
        let (x, y) = (self.along.x.abs(), self.along.y.abs());
        let to = |half: f64, part: f64| if part < 1e-6 { f64::INFINITY } else { half / part };
        to(half.x, x).min(to(half.y, y))
    }
}

/// Ways of all lines into lanes that go to `dir`, leaving their ends in the direction `out`. Each
/// one takes more room than the one before, so the first that nothing is in the way of is the best.
pub fn fans(
    ends: &[End],
    out: Dir,
    dir: Dir,
    lanes: &dyn Lanes,
) -> impl Iterator<Item = Fan> + use<> {
    /// So many times the lanes are moved on.
    const STEPS: usize = 12;
    let plan = Plan::new(ends, out, dir, lanes);
    plan.into_iter().flat_map(|plan| (0..STEPS).map(move |step| plan.fan(step)))
}

struct Plan {
    order: Vec<usize>,
    /// In the order of the lanes from here on. The ends, as seen along the lanes.
    ends: Vec<Vec2>,
    points: Vec<Pt>,
    /// How far the lines go before they turn.
    stubs: Vec<f64>,
    offsets: Vec<f64>,
    /// Between each line and the next one.
    apart: Vec<f64>,
    /// The turn between the first direction and the lanes in parts of 45 degrees. Negative ones go
    /// to where the numbers across get smaller.
    turn: i32,
    frame: Frame,
    dir: Dir,
    /// The size of one step.
    step: f64,
}

impl Plan {
    fn new(ends: &[End], out: Dir, dir: Dir, lanes: &dyn Lanes) -> Option<Plan> {
        let turn = (out.number()? as i32 - dir.number()? as i32 + 12) % 8 - 4;
        if turn.abs() > 2 || ends.iter().any(|e| e.dir.is_some() && !goes_on(e.dir, out)) {
            return None;
        }
        let (first, frame) = (Frame::of(out), Frame::of(dir));
        let mut order: Vec<usize> = (0..ends.len()).collect();
        let place = |i: usize| first.see(ends[i].at).y;
        order.sort_by(|&a, &b| place(a).total_cmp(&place(b)));
        let apart: Vec<f64> = order.windows(2).map(|w| lanes.apart(w[0], w[1])).collect();
        // Beside each other they need room from the start.
        let is_tight = |(w, apart): (&[usize], &f64)| place(w[1]) - place(w[0]) < apart - NEAR;
        if order.windows(2).zip(&apart).any(is_tight) {
            return None;
        }
        let widest = apart.iter().copied().fold(0.0, f64::max);
        Some(Plan {
            ends: order.iter().map(|&i| frame.see(ends[i].at)).collect(),
            points: order.iter().map(|&i| ends[i].at).collect(),
            // A track goes on at once.
            stubs: order
                .iter()
                .map(|&i| if ends[i].dir.is_some() { 0.0 } else { first.reach(ends[i].half) })
                .collect(),
            offsets: lanes.offsets(&order),
            order,
            apart,
            turn,
            frame,
            dir,
            step: widest / 2.0,
        })
    }

    fn fan(&self, step: usize) -> Fan {
        let more = step as f64 * self.step;
        let (ways, x, middle) =
            if self.turn == 0 { self.straight(more) } else { self.turned(more) };
        let count = self.order.len();
        let mut out = vec![Vec::new(); count];
        let mut cost = 0.0;
        for (k, corners) in ways.into_iter().enumerate() {
            let mut way = vec![self.points[k]];
            way.extend(corners.into_iter().map(|p| self.frame.put(p.x, p.y)));
            way.dedup();
            cost += way.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>();
            out[self.order[k]] = way;
        }
        Fan {
            order: self.order.clone(),
            ways: out,
            middle: self.frame.put(x, middle),
            dir: self.dir,
            cost: (cost / count as f64) as i64,
        }
    }

    /// Straight on, but nearer together or further apart. The corners after the ends, how far it
    /// goes, and where the middle is.
    fn straight(&self, more: f64) -> (Vec<Vec<Vec2>>, f64, f64) {
        let last = self.ends.len() - 1;
        let middle =
            (self.ends[0].y - self.offsets[0] + self.ends[last].y - self.offsets[last]) / 2.0;
        let shift: Vec<f64> =
            self.ends.iter().zip(&self.offsets).map(|(e, o)| middle + o - e.y).collect();
        // Where each line starts to go sideways. It must stay away from the one that it goes
        // towards, if that goes the same way.
        let mut turns: Vec<f64> =
            self.ends.iter().zip(&self.stubs).map(|(e, stub)| e.x + stub + more).collect();
        let after = |turns: &mut [f64], k: usize, other: usize, apart: f64| {
            if shift[k] * shift[other] > 0.0 && shift[other].abs() > NEAR {
                let off = (self.ends[k].y - self.ends[other].y).abs();
                turns[k] = turns[k].max(turns[other] + SQRT_2 * apart - off);
            }
        };
        for k in 1..=last {
            if shift[k] < 0.0 {
                after(&mut turns, k, k - 1, self.apart[k - 1]);
            }
        }
        for k in (0..last).rev() {
            if shift[k] > 0.0 {
                after(&mut turns, k, k + 1, self.apart[k]);
            }
        }
        let is_level = |k: usize| shift[k].abs() <= NEAR;
        let end = |k: usize| if is_level(k) { self.ends[k].x } else { turns[k] + shift[k].abs() };
        let x = (0..=last).map(end).fold(f64::NEG_INFINITY, f64::max);
        let way = |k: usize| {
            let y = middle + self.offsets[k];
            if is_level(k) {
                return vec![Vec2 { x, y }];
            }
            let turn = Vec2 { x: turns[k], y: self.ends[k].y };
            vec![turn, Vec2 { x: end(k), y }, Vec2 { x, y }]
        };
        ((0..=last).map(way).collect(), x, middle)
    }

    /// To the side, all lines one after another into their lanes.
    fn turned(&self, more: f64) -> (Vec<Vec<Vec2>>, f64, f64) {
        let side = f64::from(self.turn.signum());
        let is_square = self.turn.abs() == 2;
        // The corner of a right angle is cut.
        let cut = if is_square { 2.0 * self.step } else { 0.0 };
        let part = if is_square { 1.0 } else { 1.0 / SQRT_2 };
        // The nearest place for the lanes where every line has left its end.
        let least = |k: usize| (self.ends[k].y + side * (self.stubs[k] * part + cut)) * side;
        let middle = (0..self.ends.len()).map(|k| least(k) - self.offsets[k] * side);
        let middle = (middle.fold(f64::NEG_INFINITY, f64::max) + more) * side;
        let corners = |k: usize| {
            let (e, y) = (self.ends[k], middle + self.offsets[k]);
            match is_square {
                true => vec![Vec2 { x: e.x, y: y - side * cut }, Vec2 { x: e.x + cut, y }],
                false => vec![Vec2 { x: e.x + (y - e.y).abs(), y }],
            }
        };
        let mut ways: Vec<Vec<Vec2>> = (0..self.ends.len()).map(corners).collect();
        let x = ways.iter().filter_map(|w| Some(w.last()?.x)).fold(f64::NEG_INFINITY, f64::max);
        for (k, way) in ways.iter_mut().enumerate() {
            way.push(Vec2 { x, y: middle + self.offsets[k] });
        }
        (ways, x, middle)
    }
}

/// Whether a line can go on in a direction without a sharp turn.
fn goes_on(from: Dir, to: Dir) -> bool {
    from == to || from.is_obtuse(to)
}
