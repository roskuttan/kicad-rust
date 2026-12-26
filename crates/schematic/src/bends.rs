//! Finds ways for wires that need new corners, so that they touch no other net.

use crate::drag::on_segment;
use ecad_geom::{Pt, pt};
use std::collections::HashMap;

/// The distance between corners of wires that lie side by side: half of the usual grid.
pub(crate) const STEP: i32 = 635_000;
/// How far a way may lead around if there is no direct one, in steps.
const AROUND: i32 = 40;

/// What was connected before, by places that share a number.
pub(crate) struct Nets {
    at: HashMap<Pt, usize>,
    up: Vec<usize>,
}

impl Nets {
    pub fn new(lines: &[[Pt; 2]], places: impl Iterator<Item = Pt>) -> Nets {
        let mut nets = Nets { at: HashMap::new(), up: Vec::new() };
        for p in lines.iter().flatten().copied().chain(places) {
            nets.of(p);
        }
        let mut all: Vec<(Pt, usize)> = nets.at.iter().map(|(p, n)| (*p, *n)).collect();
        all.sort_unstable_by_key(|(p, _)| (p.x, p.y));
        for &line in lines {
            let (first, last) = (line[0].x.min(line[1].x), line[0].x.max(line[1].x));
            let from = all.partition_point(|(p, _)| p.x < first);
            let on = all[from..].iter().take_while(|(p, _)| p.x <= last);
            let a = nets.root(nets.at[&line[0]]);
            for &(_, n) in on.filter(|(p, _)| on_segment(line, *p)) {
                let b = nets.root(n);
                nets.up[b] = a;
            }
        }
        nets
    }

    fn root(&self, mut n: usize) -> usize {
        while self.up[n] != n {
            n = self.up[n];
        }
        n
    }

    /// The number of what is connected at a place.
    pub fn of(&mut self, p: Pt) -> usize {
        let next = self.up.len();
        let n = *self.at.entry(p).or_insert(next);
        if n == next {
            self.up.push(next);
        }
        self.root(n)
    }
}

/// Whether two wires would be joined. They can cross.
pub(crate) fn touch(one: [Pt; 2], other: [Pt; 2]) -> bool {
    other.iter().any(|&p| on_segment(one, p)) || one.iter().any(|&p| on_segment(other, p))
}

/// The wires and places that have found their position.
#[derive(Default)]
pub(crate) struct Taken {
    lines: Vec<(usize, [Pt; 2])>,
    places: Vec<(usize, Pt)>,
}

impl Taken {
    pub fn line(&mut self, net: usize, line: [Pt; 2]) {
        self.lines.push((net, line));
    }

    pub fn forget(&mut self, line: [Pt; 2]) {
        self.lines.retain(|(_, l)| *l != line);
    }

    pub fn place(&mut self, net: usize, at: Pt) {
        self.places.push((net, at));
    }

    /// Whether wires along these points would connect to no other net.
    pub fn is_free(&self, net: usize, way: &[Pt]) -> bool {
        way.windows(2).map(|w| [w[0], w[1]]).all(|part| {
            !self.lines.iter().any(|&(n, other)| n != net && touch(part, other))
                && !self.places.iter().any(|&(n, p)| n != net && on_segment(part, p))
        })
    }

    /// The points of a wire from `a`, which stays, to `b`, which has moved. The first and the
    /// last part run level or upright, and the part between them is as close to `b` as it can be.
    /// `fits` can refuse ways. Where others leave no such way, it leads around them, and there is
    /// none if they leave no way at all.
    pub fn way(
        &mut self,
        net: usize,
        [a, b]: [Pt; 2],
        level: bool,
        around: bool,
        fits: impl Fn(&Taken, &[Pt]) -> bool,
    ) -> Option<Vec<Pt>> {
        let bend = |at: i32| match level {
            true => joined([a, pt(at, a.y), pt(at, b.y), b]),
            false => joined([a, pt(a.x, at), pt(b.x, at), b]),
        };
        let (from, to) = if level { (b.x, a.x) } else { (b.y, a.y) };
        let (steps, side) = ((to - from).abs() / STEP, (to - from).signum());
        // Corners on the grid look better than those between.
        let mut offsets: Vec<i32> = (0..=steps).step_by(2).map(|k| k * side).collect();
        offsets.extend((1..=steps).step_by(2).map(|k| k * side));
        if around {
            offsets.extend((2..AROUND).step_by(2).flat_map(|k| [k, -k]));
        }
        let mut ways = offsets.into_iter().map(|k| bend(from + k * STEP));
        let simple = ways.find(|w| self.is_free(net, w) && fits(self, w));
        let way = simple.or_else(|| {
            let lines = self.lines.iter().filter(|(n, _)| *n != net).map(|(_, l)| *l);
            let places = self.places.iter().filter(|(n, _)| *n != net).map(|(_, p)| *p);
            crate::maze::find([a, b], STEP, lines, places, &[]).filter(|w| fits(self, w))
        })?;
        for w in way.windows(2) {
            self.line(net, [w[0], w[1]]);
        }
        Some(way)
    }

    /// Two parts from `a` to `b`, whatever they touch.
    pub fn bend(&mut self, net: usize, [a, b]: [Pt; 2], level: bool) -> Vec<Pt> {
        let corner = if level { pt(b.x, a.y) } else { pt(a.x, b.y) };
        let way = joined([a, corner, corner, b]);
        for w in way.windows(2) {
            self.line(net, [w[0], w[1]]);
        }
        way
    }
}

/// Without points that do nothing.
fn joined(points: [Pt; 4]) -> Vec<Pt> {
    let mut way: Vec<Pt> = Vec::with_capacity(4);
    for p in points {
        if way.last() == Some(&p) {
            continue;
        }
        if let [.., a, b] = way[..]
            && (a.x == b.x && b.x == p.x || a.y == b.y && b.y == p.y)
            && on_segment([a, p], b)
        {
            way.pop();
        }
        way.push(p);
    }
    way
}
