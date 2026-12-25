//! Triangles between points, for finding which of them are neighbours.
//!
//! After delaunator-cpp in the version that comes with KiCad. Points on a common circle can be
//! split into triangles in several ways, so every step is the same as there. Its licence:
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this software
//! and associated documentation files (the "Software"), to deal in the Software without
//! restriction, including without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
//! Software is furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all copies or
//! substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
//! BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
//! NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
//! DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

use crate::sort::sort_as_kicad;
use ecad_geom::{Pt, Vec2};

/// Stands for a side without a triangle behind it, and for a point that is not there.
const NONE: usize = usize::MAX;

/// The sides of all triangles between points that differ and do not lie on one line, each once.
pub(crate) fn sides(points: &[Pt]) -> Vec<(usize, usize)> {
    let Some(mesh) = Mesh::new(points.iter().map(|p| p.vec()).collect()) else { return Vec::new() };
    let is_first = |&s: &usize| mesh.behind[s] == NONE || mesh.behind[s] >= s;
    let next = |s: usize| if s % 3 == 2 { s - 2 } else { s + 1 };
    (0..mesh.corners.len()).filter(is_first).map(|s| (mesh.corners[s], mesh.corners[next(s)])).collect()
}

struct Mesh {
    points: Vec<Vec2>,
    /// The points of the triangles, three for each. A side goes from its corner to the next.
    corners: Vec<usize>,
    /// The same side as seen from the triangle behind it.
    behind: Vec<usize>,
    /// The points around everything so far, in both directions.
    previous: Vec<usize>,
    next: Vec<usize>,
    /// The side that starts at each point of the hull.
    side: Vec<usize>,
    start: usize,
    /// Points of the hull by their direction from the middle.
    by_angle: Vec<usize>,
    middle: Vec2,
}

fn square(v: Vec2) -> f64 {
    v.x * v.x + v.y * v.y
}

/// The squared radius of the circle through three points.
fn circle(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    let (d, e) = (b - a, c - a);
    let (bl, cl, det) = (square(d), square(e), d.x * e.y - d.y * e.x);
    if bl == 0.0 || cl == 0.0 || det == 0.0 {
        return f64::MAX;
    }
    square(Vec2::new((e.y * bl - d.y * cl) * 0.5 / det, (d.x * cl - e.x * bl) * 0.5 / det))
}

fn middle_of_circle(a: Vec2, b: Vec2, c: Vec2) -> Vec2 {
    let (d, e) = (b - a, c - a);
    let (bl, cl, det) = (square(d), square(e), d.x * e.y - d.y * e.x);
    Vec2::new(a.x + (e.y * bl - d.y * cl) * 0.5 / det, a.y + (d.x * cl - e.x * bl) * 0.5 / det)
}

fn turns_left(a: Vec2, b: Vec2, c: Vec2) -> bool {
    let (v, w) = (b - a, c - a);
    let det = v.x * w.y - v.y * w.x;
    det > 0.0 && ((square(v) + square(w)) / det).abs() <= 1e14
}

/// Whether `p` lies in the circle around a triangle.
fn in_circle(a: Vec2, b: Vec2, c: Vec2, p: Vec2) -> bool {
    let (d, e, f) = (a - p, b - p, c - p);
    let (ap, bp, cp) = (square(d), square(e), square(f));
    d.x * (e.y * cp - bp * f.y) - d.y * (e.x * cp - bp * f.x) + ap * (e.x * f.y - e.y * f.x) < 0.0
}

/// The first of the smallest values, and which one it is.
fn smallest(values: impl Iterator<Item = (usize, f64)>) -> (usize, f64) {
    values.fold((NONE, f64::MAX), |best, v| if v.1 < best.1 { v } else { best })
}

impl Mesh {
    fn new(points: Vec<Vec2>) -> Option<Mesh> {
        let n = points.len();
        let least = |f: fn(&Vec2) -> f64| points.iter().map(f).fold(f64::MAX, f64::min);
        let most = |f: fn(&Vec2) -> f64| points.iter().map(f).fold(f64::MIN, f64::max);
        let (min, max) = (Vec2::new(least(|p| p.x), least(|p| p.y)), Vec2::new(most(|p| p.x), most(|p| p.y)));
        let span = square(max - min);
        let center = Vec2::new((min.x + max.x) / 2.0, (min.y + max.y) / 2.0);

        // Begin with a small triangle near the middle.
        let distance = |from: Vec2| points.iter().map(move |&p| square(p - from)).enumerate();
        let a = smallest(distance(center)).0;
        let pa = *points.get(a)?;
        let mut b = smallest(distance(pa).filter(|&(i, d)| i != a && d > 0.0)).0;
        let pb = *points.get(b)?;
        let others = points.iter().enumerate().filter(|&(i, _)| i != a && i != b);
        let mut c = smallest(others.map(|(i, &p)| (i, circle(pa, pb, p)))).0;
        if turns_left(pa, pb, *points.get(c)?) {
            (b, c) = (c, b);
        }
        let middle = middle_of_circle(pa, points[b], points[c]);
        let distances: Vec<f64> = distance(middle).map(|d| d.1).collect();
        let mut order: Vec<usize> = (0..n).collect();
        sort_as_kicad(&mut order, |&i, &j| distances[i] < distances[j]);

        let mut mesh = Mesh {
            corners: Vec::with_capacity(6 * n),
            behind: Vec::with_capacity(6 * n),
            previous: vec![0; n],
            next: vec![0; n],
            side: vec![0; n],
            start: a,
            by_angle: vec![NONE; (n as f64).sqrt().ceil() as usize],
            middle,
            points,
        };
        for (i, (from, to)) in [(a, b), (b, c), (c, a)].into_iter().enumerate() {
            mesh.next[from] = to;
            mesh.previous[to] = from;
            mesh.side[from] = i;
            let key = mesh.key(mesh.points[from]);
            mesh.by_angle[key] = from;
        }
        mesh.triangle([a, b, c], [NONE; 3]);
        for i in order {
            if i != a && i != b && i != c {
                mesh.add(i, span);
            }
        }
        Some(mesh)
    }

    /// Joins a point outside to all points of the hull that it sees.
    fn add(&mut self, i: usize, span: f64) {
        let p = self.points[i];
        let (key, size) = (self.key(p), self.by_angle.len());
        let mut known = (0..size).map(|j| self.by_angle[(key + j) % size]);
        let Some(near) = known.find(|&s| s != NONE && s != self.next[s]) else { return };
        let start = self.previous[near];
        let is_same = |q: usize| square(self.points[q] - p) / span < 1e-20;
        let sees = |m: &Mesh, from: usize, to: usize| turns_left(p, m.points[from], m.points[to]);
        let mut e = start;
        loop {
            let q = self.next[e];
            if is_same(e) || is_same(q) {
                return;
            }
            if sees(self, e, q) {
                break;
            }
            e = q;
            if e == start {
                return;
            }
        }
        let t = self.triangle([e, i, self.next[e]], [NONE, NONE, self.side[e]]);
        self.side[i] = self.settle(t + 2);
        self.side[e] = t;

        let mut next = self.next[e];
        loop {
            let q = self.next[next];
            if !sees(self, next, q) {
                break;
            }
            let t = self.triangle([next, i, q], [self.side[i], NONE, self.side[next]]);
            self.side[i] = self.settle(t + 2);
            // No longer part of the hull.
            self.next[next] = next;
            next = q;
        }
        if e == start {
            loop {
                let q = self.previous[e];
                if !sees(self, q, e) {
                    break;
                }
                let t = self.triangle([q, i, e], [NONE, self.side[e], self.side[q]]);
                self.settle(t + 2);
                self.side[q] = t;
                self.next[e] = e;
                e = q;
            }
        }
        self.previous[i] = e;
        self.start = e;
        self.previous[next] = i;
        self.next[e] = i;
        self.next[i] = next;
        self.by_angle[key] = i;
        let key = self.key(self.points[e]);
        self.by_angle[key] = e;
    }

    /// Grows with the angle, but is not proportional to it.
    fn key(&self, p: Vec2) -> usize {
        let d = p - self.middle;
        let part = d.x / (d.x.abs() + d.y.abs());
        let turn = (if d.y > 0.0 { 3.0 - part } else { 1.0 + part }) / 4.0;
        let size = self.by_angle.len();
        (turn * size as f64).floor() as usize % size
    }

    fn triangle(&mut self, corners: [usize; 3], behind: [usize; 3]) -> usize {
        let t = self.corners.len();
        self.corners.extend(corners);
        self.behind.extend([NONE; 3]);
        (0..3).for_each(|i| self.link(t + i, behind[i]));
        t
    }

    fn link(&mut self, a: usize, b: usize) {
        self.behind[a] = b;
        if b != NONE {
            self.behind[b] = a;
        }
    }

    /// Swaps the diagonals of neighbours until no point lies in the circle of another triangle.
    fn settle(&mut self, side: usize) -> usize {
        let turn = |s: usize, by: usize| s - s % 3 + (s + by) % 3;
        let mut waiting = Vec::new();
        let mut a = side;
        loop {
            let b = self.behind[a];
            let ar = turn(a, 2);
            if b != NONE {
                let (al, bl) = (turn(a, 1), turn(b, 2));
                let at = |s: usize| self.points[self.corners[s]];
                if in_circle(at(ar), at(a), at(al), at(bl)) {
                    (self.corners[a], self.corners[b]) = (self.corners[bl], self.corners[ar]);
                    let far = self.behind[bl];
                    if far == NONE {
                        self.move_hull_side(bl, a);
                    }
                    self.link(a, far);
                    self.link(b, self.behind[ar]);
                    self.link(ar, bl);
                    waiting.push(turn(b, 1));
                    continue;
                }
            }
            match waiting.pop() {
                Some(next) => a = next,
                None => return ar,
            }
        }
    }

    fn move_hull_side(&mut self, from: usize, to: usize) {
        let mut e = self.start;
        loop {
            if self.side[e] == from {
                self.side[e] = to;
                return;
            }
            e = self.previous[e];
            if e == self.start {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Groups;

    /// How long the shortest set of lines is that joins all points, of these that are allowed.
    fn shortest(points: &[Pt], mut lines: Vec<(usize, usize)>) -> f64 {
        let far = |&(a, b): &(usize, usize)| points[a].distance_sq(points[b]);
        lines.sort_by_key(far);
        let mut groups = Groups::new(points.len());
        let (mut total, mut count) = (0.0, 1);
        for l in lines {
            if groups.of(l.0) != groups.of(l.1) {
                groups.join(l.0, l.1);
                total += (far(&l) as f64).sqrt();
                count += 1;
            }
        }
        assert_eq!(count, points.len());
        total
    }

    #[test]
    fn sides_hold_the_shortest_way_to_join_all_points() {
        let mut x = 7u32;
        let mut random = |most: u32| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            ((x >> 16) % most) as i32
        };
        // Few places make many points on common lines and circles.
        for (count, places) in [(3, 1000), (10, 5), (60, 9), (200, 20), (300, 30_000)] {
            let mut points: Vec<Pt> =
                (0..count).map(|_| Pt { x: random(places) * 1000, y: random(places) * 1000 }).collect();
            points.sort_unstable_by_key(|p| (p.x, p.y));
            points.dedup();
            let n = points.len();
            let some = sides(&points);
            let all = (0..n).flat_map(|a| (a + 1..n).map(move |b| (a, b))).collect();
            assert!(some.len() <= 3 * n - 6 + usize::from(n < 4), "{} sides of {n} points", some.len());
            assert!((shortest(&points, some) - shortest(&points, all)).abs() < 1.0, "{n} points");
        }
    }

    #[test]
    fn points_on_one_line_have_no_triangles() {
        assert!(sides(&[]).is_empty());
        assert!(sides(&[0, 1, 2].map(|i| Pt { x: i * 10, y: i * 20 })).is_empty());
    }
}
