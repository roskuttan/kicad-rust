//! Looks for a way through a crowded page, for wires that no simple bend can lead past others.

use crate::drag::on_segment;
use ecad_geom::{Pt, Rect};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// How far from the straight connection a way may lead, in steps.
const MARGIN: i32 = 40;
/// What a corner costs, in steps.
const CORNER: u32 = 4;

/// The lines of the grid across one direction, and the places on them.
struct Axis(Vec<i32>);

impl Axis {
    /// Steps from `a`, with an extra line where `b` is.
    fn new(a: i32, b: i32, step: i32) -> Axis {
        let (low, high) = (a.min(b), a.max(b));
        let first = (low - a) / step - MARGIN;
        let last = (high - a) / step + MARGIN;
        let mut all: Vec<i32> = (first..=last).map(|k| a.saturating_add(k * step)).collect();
        if let Err(at) = all.binary_search(&b) {
            all.insert(at, b);
        }
        all.dedup();
        Axis(all)
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn index(&self, v: i32) -> Option<usize> {
        self.0.binary_search(&v).ok()
    }

    /// The lines from `a` to `b`.
    fn between(&self, a: i32, b: i32) -> std::ops::Range<usize> {
        let (a, b) = (a.min(b), a.max(b));
        self.0.partition_point(|&v| v < a)..self.0.partition_point(|&v| v <= b)
    }
}

/// What other nets leave open at each crossing of the grid.
struct Maze {
    x: Axis,
    y: Axis,
    /// No wire may come here.
    closed: Vec<bool>,
    /// Wires can only cross here.
    no_corner: Vec<bool>,
    /// The step to the next place on the right, and to the one below, is closed.
    steps: Vec<[bool; 2]>,
}

impl Maze {
    fn at(&self, x: usize, y: usize) -> usize {
        y * self.x.len() + x
    }

    /// Something that wires of this net must not touch.
    fn close(&mut self, p: Pt) {
        match (self.x.index(p.x), self.y.index(p.y)) {
            (Some(x), Some(y)) => {
                let i = self.at(x, y);
                self.closed[i] = true;
            }
            (None, Some(y)) => {
                let after = self.x.0.partition_point(|&v| v < p.x);
                if (1..self.x.len()).contains(&after) {
                    let i = self.at(after - 1, y);
                    self.steps[i][0] = true;
                }
            }
            (Some(x), None) => {
                let after = self.y.0.partition_point(|&v| v < p.y);
                if (1..self.y.len()).contains(&after) {
                    let i = self.at(x, after - 1);
                    self.steps[i][1] = true;
                }
            }
            (None, None) => {}
        }
    }

    /// Nothing leads through here. The edge can be used.
    fn shut(&mut self, r: Rect) {
        for y in self.y.between(r.min.y + 1, r.max.y - 1) {
            for x in self.x.between(r.min.x + 1, r.max.x - 1) {
                let i = self.at(x, y);
                self.closed[i] = true;
            }
        }
    }

    /// A wire that this one may cross, but not touch with a corner or an end.
    fn cross(&mut self, line: [Pt; 2]) {
        let [a, b] = line;
        for y in self.y.between(a.y, b.y) {
            for x in self.x.between(a.x, b.x) {
                if on_segment(line, Pt { x: self.x.0[x], y: self.y.0[y] }) {
                    let i = self.at(x, y);
                    self.no_corner[i] = true;
                }
            }
        }
    }
}

/// The corners of the best way from `a` to `b` that touches none of the lines and places, which
/// belong to other nets, and leads through none of the boxes. It is short, has few corners, and
/// crosses few wires. `step` is the distance between the places where it can turn.
pub(crate) fn find(
    [a, b]: [Pt; 2],
    step: i32,
    lines: impl Iterator<Item = [Pt; 2]>,
    places: impl Iterator<Item = Pt>,
    boxes: &[Rect],
) -> Option<Vec<Pt>> {
    let (x, y) = (Axis::new(a.x, b.x, step), Axis::new(a.y, b.y, step));
    let n = x.len() * y.len();
    let mut maze = Maze {
        x,
        y,
        closed: vec![false; n],
        no_corner: vec![false; n],
        steps: vec![[false; 2]; n],
    };
    for line in lines {
        maze.cross(line);
        maze.close(line[0]);
        maze.close(line[1]);
    }
    places.for_each(|p| maze.close(p));
    boxes.iter().for_each(|r| maze.shut(*r));

    let start = maze.at(maze.x.index(a.x)?, maze.y.index(a.y)?);
    let goal = maze.at(maze.x.index(b.x)?, maze.y.index(b.y)?);
    if [start, goal].iter().any(|&i| maze.closed[i] || maze.no_corner[i]) {
        return None;
    }
    let (wide, high) = (maze.x.len(), maze.y.len());
    // Right, down, left, up.
    let next = |i: usize, way: usize| {
        let (x, y) = (i % wide, i / wide);
        match way {
            0 if x + 1 < wide && !maze.steps[i][0] => Some(i + 1),
            1 if y + 1 < high && !maze.steps[i][1] => Some(i + wide),
            2 if x > 0 && !maze.steps[i - 1][0] => Some(i - 1),
            3 if y > 0 && !maze.steps[i - wide][1] => Some(i - wide),
            _ => None,
        }
    };
    let mut best = vec![u32::MAX; n * 4];
    let mut from = vec![usize::MAX; n * 4];
    let mut open = BinaryHeap::new();
    for way in 0..4 {
        best[start * 4 + way] = 0;
        open.push(Reverse((0, start * 4 + way)));
    }
    while let Some(Reverse((cost, state))) = open.pop() {
        if cost > best[state] {
            continue;
        }
        let (i, way) = (state / 4, state % 4);
        if i == goal {
            let mut points = vec![b];
            let (mut state, mut heading) = (state, way);
            while from[state] != usize::MAX {
                state = from[state];
                if state % 4 != heading {
                    let i = state / 4;
                    points.push(Pt { x: maze.x.0[i % wide], y: maze.y.0[i / wide] });
                    heading = state % 4;
                }
            }
            if points.last() != Some(&a) {
                points.push(a);
            }
            points.reverse();
            return Some(points);
        }
        let mut reach = |to: usize, cost: u32| {
            if cost < best[to] {
                best[to] = cost;
                from[to] = state;
                open.push(Reverse((cost, to)));
            }
        };
        if let Some(to) = next(i, way).filter(|&to| !maze.closed[to]) {
            reach(to * 4 + way, cost + 1 + maze.no_corner[to] as u32);
        }
        if !maze.no_corner[i] && i != start {
            for turned in [(way + 1) % 4, (way + 3) % 4] {
                reach(i * 4 + turned, cost + CORNER);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    const G: i32 = 1_270_000;

    #[test]
    fn leads_around_ends_and_crosses_wires() {
        let [a, b] = [pt(0, 0), pt(10 * G, 0)];
        let way = |lines: &[[Pt; 2]], places: &[Pt]| {
            find([a, b], G / 2, lines.iter().copied(), places.iter().copied(), &[])
        };
        assert_eq!(way(&[], &[]), Some(vec![a, b]));
        // Another wire can be crossed, but not at its end.
        assert_eq!(way(&[[pt(5 * G, -G), pt(5 * G, G)]], &[]), Some(vec![a, b]));
        let around = way(&[[pt(5 * G, 0), pt(5 * G, 9 * G)]], &[]).unwrap();
        assert_eq!((around.len(), around[0], *around.last().unwrap()), (4, a, b));
        assert!(around.iter().all(|p| p.y <= 0));
        // A pin that is not on the grid is seen as well.
        assert!(way(&[], &[pt(5 * G + 1000, 0)]).unwrap().len() > 2);
        // Something else is where the wire has to end.
        assert_eq!(way(&[[pt(10 * G, -G), pt(10 * G, G)]], &[]), None);
    }
}
