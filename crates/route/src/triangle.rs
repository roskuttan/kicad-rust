//! Cuts areas into triangles, because the way around a shape is only worked out for convex ones.
//! Picks the same triangles as KiCad for areas without holes, so that tracks take the same way.

use ecad_geom::Pt;
use ecad_poly::PolySet;

/// Points closer to each other than this count as one.
const TOLERANCE: f64 = 50.0;
/// Sides of a triangle whose square is smaller than this are too short.
const SHORTEST_SQ: f64 = 1000.0;

pub fn triangles(area: &PolySet) -> Vec<[Pt; 3]> {
    let mut out = Vec::new();
    for polygon in &area.polygons {
        let own = if polygon.holes.is_empty() { Ring::new(&polygon.outline).cut() } else { None };
        out.extend(own.unwrap_or_else(|| {
            let points: Vec<Pt> = polygon.rings().flatten().copied().collect();
            let mut starts = Vec::new();
            let mut at = polygon.outline.len();
            for hole in &polygon.holes {
                starts.push(at as u32);
                at += hole.len();
            }
            let mut corners: Vec<u32> = Vec::new();
            let flat = points.iter().map(|p| [p.x as f64, p.y as f64]);
            earcut::Earcut::new().earcut(flat, &starts, &mut corners);
            corners
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| [0, 1, 2].map(|i| points[t[i] as usize]))
                .collect()
        }));
    }
    out
}

/// The corners that are left, as a ring in which each one knows its neighbors.
struct Ring<'a> {
    points: &'a [Pt],
    next: Vec<usize>,
    prev: Vec<usize>,
    /// One of the corners that are left.
    at: usize,
    count: usize,
}

type Flat = (f64, f64);

/// Twice the area to the right of a turn: more than 0 where the corner points inwards.
fn turn(p: Flat, q: Flat, r: Flat) -> f64 {
    (q.1 - p.1) * (r.0 - q.0) - (q.0 - p.0) * (r.1 - q.1)
}

fn is_inside(p: Flat, a: Flat, b: Flat, c: Flat) -> bool {
    (c.0 - p.0) * (a.1 - p.1) - (a.0 - p.0) * (c.1 - p.1) >= 0.0
        && (a.0 - p.0) * (b.1 - p.1) - (b.0 - p.0) * (a.1 - p.1) >= 0.0
        && (b.0 - p.0) * (c.1 - p.1) - (c.0 - p.0) * (b.1 - p.1) >= 0.0
}

fn distance_sq(a: Flat, b: Flat) -> f64 {
    (a.0 - b.0) * (a.0 - b.0) + (a.1 - b.1) * (a.1 - b.1)
}

impl<'a> Ring<'a> {
    fn new(points: &'a [Pt]) -> Ring<'a> {
        let sides = points.iter().zip(points.iter().cycle().skip(1));
        let sum: f64 =
            sides.map(|(a, b)| (b.x as f64 - a.x as f64) * (b.y as f64 + a.y as f64)).sum();
        let mut order: Vec<usize> = (0..points.len()).collect();
        if sum > 0.0 {
            order.reverse();
        }
        let mut kept: Vec<usize> = Vec::new();
        for i in order {
            let far = |&last: &usize| {
                let by = points[i].x as i64 - points[last].x as i64;
                let up = points[i].y as i64 - points[last].y as i64;
                by * by + up * up > TOLERANCE as i64
            };
            if kept.last().is_none_or(far) {
                kept.push(i);
            }
        }
        if kept.len() > 1 && points[kept[0]] == points[kept[kept.len() - 1]] {
            kept.remove(0);
        }
        let mut ring = Ring {
            points,
            next: vec![usize::MAX; points.len()],
            prev: vec![usize::MAX; points.len()],
            at: kept.last().copied().unwrap_or(0),
            count: kept.len(),
        };
        for (i, &k) in kept.iter().enumerate() {
            let next = kept[(i + 1) % kept.len()];
            ring.next[k] = next;
            ring.prev[next] = k;
        }
        ring
    }

    fn p(&self, i: usize) -> Flat {
        (self.points[i].x as f64, self.points[i].y as f64)
    }

    fn turn(&self, a: usize, b: usize, c: usize) -> f64 {
        turn(self.p(a), self.p(b), self.p(c))
    }

    fn remove(&mut self, i: usize) {
        let (prev, next) = (self.prev[i], self.next[i]);
        self.next[prev] = next;
        self.prev[next] = prev;
        self.count -= 1;
        if self.at == i {
            self.at = prev;
        }
    }

    fn others(&self, from: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(self.next[from]), |&i| Some(self.next[i]))
            .take_while(move |&i| i != from)
    }

    /// Takes out corners that are nearly at the same place as the one before.
    fn drop_close(&mut self) {
        let start = self.at;
        let mut at = start;
        loop {
            let next = self.next[at];
            if self.count > 2 && distance_sq(self.p(at), self.p(next)) < TOLERANCE * TOLERANCE {
                self.remove(next);
                self.at = at;
                if next == start {
                    return;
                }
            } else {
                at = next;
                if at == start {
                    return;
                }
            }
        }
    }

    /// Takes out corners where the outline goes back over itself.
    fn drop_spikes(&mut self) {
        let mut at = self.at;
        for _ in 0..2 * self.points.len() {
            if self.count < 3 {
                return;
            }
            let (prev, next) = (self.prev[at], self.next[at]);
            if self.points[prev] == self.points[next] {
                self.remove(next);
                self.remove(at);
                self.at = prev;
                at = prev;
            } else {
                at = next;
            }
        }
    }

    /// Takes out corners that hardly change the outline.
    fn drop_flat(&mut self) {
        if self.count < 8 {
            return;
        }
        let from = self.at;
        let start =
            self.others(from).fold(from, |best, i| if self.p(i) > self.p(best) { i } else { best });
        let sides = std::iter::once(start).chain(self.others(start));
        let area: f64 = sides
            .map(|i| (self.p(i), self.p(self.next[i])))
            .map(|(a, b)| (a.0 + b.0) * (b.1 - a.1))
            .sum();
        let most = ((area / 2.0).abs() * 2e-4).min(2.5e8);
        let mut lost = 0.0;
        let mut dropped = Vec::new();
        let mut anchor = start;
        loop {
            let mut end = self.next[anchor];
            dropped.clear();
            while end != start && dropped.len() < 256 && self.count >= 4 {
                let next = self.next[end];
                if self.points[anchor] == self.points[next] || !self.is_empty(anchor, end, next) {
                    break;
                }
                let change = 0.5 * self.turn(anchor, end, next);
                let is_near = |&i: &usize| self.is_near_line(i, anchor, next);
                if (lost + change).abs() > most || !is_near(&end) || !dropped.iter().all(is_near) {
                    break;
                }
                lost += change;
                dropped.push(end);
                self.remove(end);
                self.at = start;
                end = next;
            }
            anchor = end;
            if anchor == start {
                return;
            }
        }
    }

    fn is_near_line(&self, p: usize, a: usize, b: usize) -> bool {
        let (p, a, b) = (self.p(p), self.p(a), self.p(b));
        let (d, v) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
        let length_sq = d.0 * d.0 + d.1 * d.1;
        let along = d.0 * v.0 + d.1 * v.1;
        if length_sq <= 0.0 {
            return v.0 * v.0 + v.1 * v.1 <= TOLERANCE * TOLERANCE;
        }
        let across = d.0 * v.1 - d.1 * v.0;
        (0.0..=length_sq).contains(&along) && across * across <= TOLERANCE * TOLERANCE * length_sq
    }

    /// Whether no other corner is inside of a triangle.
    fn is_empty(&self, a: usize, b: usize, c: usize) -> bool {
        let (first, last) = if self.turn(a, b, c) > 0.0 { (c, a) } else { (a, c) };
        let (from, middle, to) = (self.p(first), self.p(b), self.p(last));
        self.others(b).all(|i| i == a || i == c || !is_inside(self.p(i), from, middle, to))
    }

    /// Whether the triangle at a corner can be cut off.
    fn is_ear(&self, b: usize) -> bool {
        let (a, c) = (self.prev[b], self.next[b]);
        if self.turn(a, b, c) >= 0.0 {
            return false;
        }
        let blocks = |i: usize| {
            i != a
                && i != c
                && is_inside(self.p(i), self.p(a), self.p(b), self.p(c))
                && self.turn(self.prev[i], i, self.next[i]) >= 0.0
        };
        !self.others(b).any(blocks)
    }

    /// How good a triangle is, or nothing if it is too small. Equal sides are best.
    fn score(&self, b: usize) -> Option<f64> {
        let (a, c) = (self.prev[b], self.next[b]);
        let (p, q, r) = (self.p(a), self.p(b), self.p(c));
        let sides = [distance_sq(p, q), distance_sq(q, r), distance_sq(r, p)];
        let is_small = sides.iter().any(|s| *s < SHORTEST_SQ);
        (!is_small).then(|| turn(p, q, r).abs() / sides.iter().sum::<f64>())
    }

    /// Cuts the ring into triangles, or gives up where the outline touches or crosses itself.
    fn cut(mut self) -> Option<Vec<[Pt; 3]>> {
        self.drop_close();
        self.drop_spikes();
        if self.count < 3 {
            return None;
        }
        self.drop_flat();
        let mut out: Vec<[usize; 3]> = Vec::new();
        let mut at = self.at;
        let mut stop = at;
        while self.count > 2 {
            let mut best: Option<(usize, f64)> = None;
            for ear in [at, self.next[at]] {
                if let Some(score) = self.score(ear).filter(|_| self.is_ear(ear))
                    && best.is_none_or(|(_, s)| score > s)
                {
                    best = Some((ear, score));
                }
            }
            if let Some((ear, _)) = best {
                let (prev, next) = (self.prev[ear], self.next[ear]);
                out.push([prev, ear, next]);
                self.remove(ear);
                at = self.next[next];
                stop = at;
                continue;
            }
            at = self.next[at];
            if at == stop {
                return None;
            }
        }
        refine(self.points, &mut out);
        Some(out.into_iter().map(|t| t.map(|i| self.points[i])).collect())
    }
}

const NONE: usize = usize::MAX;

/// Swaps the shared side of two triangles where that makes them less thin.
fn refine(points: &[Pt], triangles: &mut [[usize; 3]]) {
    let mut corner: Vec<usize> = triangles.iter().flatten().copied().collect();
    let next = |side: usize| side - side % 3 + (side + 1) % 3;
    let mut twin = vec![NONE; corner.len()];
    let mut waiting = vec![false; corner.len()];
    let mut to_visit = Vec::new();
    // The first triangle on each side, and whether more than two meet there.
    let mut sides = std::collections::HashMap::new();
    for side in 0..corner.len() {
        let (a, b) = (corner[side], corner[next(side)]);
        let (other, is_shared) = *sides.entry((a.min(b), a.max(b))).or_insert((side, false));
        if other == side || is_shared {
            continue;
        }
        if twin[other] == NONE {
            (twin[side], twin[other]) = (other, side);
            waiting[other] = true;
            to_visit.push(other);
        } else {
            let mate = std::mem::replace(&mut twin[other], NONE);
            twin[mate] = NONE;
            sides.insert((a.min(b), a.max(b)), (other, true));
        }
    }
    while let Some(side) = to_visit.pop() {
        waiting[side] = false;
        let other = twin[side];
        if other == NONE {
            continue;
        }
        let (side_end, side_top) = (next(side), next(next(side)));
        let (other_end, other_top) = (next(other), next(next(other)));
        let p = |i: usize| points[corner[i]];
        let (top, from, to, bottom) = (p(side_top), p(side), p(side_end), p(other_top));
        if side_of(top, from, bottom) <= 0 || side_of(top, bottom, to) <= 0 {
            continue;
        }
        let is_good = is_outside_circle(top, from, to, bottom);
        let now = is_thin(top, from, to) as u8 + is_thin(bottom, to, from) as u8;
        let swapped = is_thin(top, from, bottom) as u8 + is_thin(top, bottom, to) as u8;
        if swapped > now || swapped == now && is_good {
            continue;
        }
        (corner[side], corner[other]) = (corner[other_top], corner[side_top]);
        for (inner, outer) in [(side, other_top), (other, side_top)] {
            let far = twin[outer];
            twin[inner] = far;
            if far != NONE {
                twin[far] = inner;
            }
        }
        (twin[side_top], twin[other_top]) = (other_top, side_top);
        for outer in [side, other, side_end, other_end] {
            if twin[outer] != NONE && !waiting[outer] {
                waiting[outer] = true;
                to_visit.push(outer);
            }
        }
    }
    for (t, c) in triangles.iter_mut().zip(corner.as_chunks::<3>().0) {
        *t = *c;
    }
}

fn wide(from: Pt, to: Pt) -> (i128, i128) {
    (to.x as i128 - from.x as i128, to.y as i128 - from.y as i128)
}

/// 1 if `c` is left of the way from `a` to `b` where y points up, -1 if it is right.
fn side_of(a: Pt, b: Pt, c: Pt) -> i128 {
    let (b, c) = (wide(a, b), wide(a, c));
    (b.0 * c.1 - b.1 * c.0).signum()
}

/// Whether `p` is not inside of the circle through the other points.
fn is_outside_circle(a: Pt, b: Pt, c: Pt, p: Pt) -> bool {
    let [a, b, c] = [a, b, c].map(|q| wide(p, q));
    let [a_sq, b_sq, c_sq] = [a, b, c].map(|q| q.0 * q.0 + q.1 * q.1);
    a.0 * (b.1 * c_sq - b_sq * c.1) - a.1 * (b.0 * c_sq - b_sq * c.0)
        + a_sq * (b.0 * c.1 - b.1 * c.0)
        <= 0
}

/// Whether the longest side is more than ten times as long as the shortest.
fn is_thin(a: Pt, b: Pt, c: Pt) -> bool {
    let flat = |p: Pt| (p.x as f64, p.y as f64);
    let sides = [(a, b), (b, c), (c, a)].map(|(p, q)| distance_sq(flat(p), flat(q)));
    let shortest = sides[0].min(sides[1]).min(sides[2]);
    shortest > 0.0 && sides[0].max(sides[1]).max(sides[2]) > 100.0 * shortest
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    fn doubled(t: &[Pt; 3]) -> i64 {
        let [a, b, c] = t.map(|p| (p.x as i64, p.y as i64));
        ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).abs()
    }

    #[test]
    fn covers_the_area() {
        let mm = |x: i32, y: i32| pt(x * 1_000_000, y * 1_000_000);
        let mut set = PolySet::new();
        // The letter L, with a point on a side that changes nothing.
        set.push(vec![mm(0, 0), mm(5, 0), mm(10, 0), mm(10, 4), mm(4, 4), mm(4, 10), mm(0, 10)]);
        let all = triangles(&set);
        assert_eq!(all.iter().map(doubled).sum::<i64>(), 2 * (40 + 24) * 1_000_000_000_000);
        set.polygons[0].holes.push(vec![mm(1, 1), mm(1, 2), mm(2, 2), mm(2, 1)]);
        let all = triangles(&set);
        assert_eq!(all.iter().map(doubled).sum::<i64>(), 2 * (40 + 24 - 1) * 1_000_000_000_000);
    }
}
