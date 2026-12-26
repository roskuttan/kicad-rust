//! A flat piece of copper as a web of squares, small at its edges and large inside.
//!
//! Between two squares flows what fits through the side that they share. Of sides that the edge of
//! the copper cuts, only the part inside counts, so that copper at any angle has the resistance
//! that it should have.

use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_poly::{PolySet, edges};
use ecad_shape::Shape;

/// A square of a mesh. Its place and side are counted in the smallest squares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Square {
    pub x: u32,
    pub y: u32,
    pub side: u32,
}

#[derive(Clone, Debug)]
pub struct Mesh {
    /// Of the first of the smallest squares, in nanometres.
    corner: (f64, f64),
    /// The side of the smallest squares, in nanometres.
    step: f64,
    wide: usize,
    high: usize,
    /// Which square each of the smallest squares belongs to.
    owner: Vec<u32>,
    pub squares: Vec<Square>,
    /// What flows between two squares at one volt, if the resistance of a sheet's square is 1 ohm.
    pub links: Vec<(u32, u32, f64)>,
}

/// A mesh with contacts on it.
#[derive(Clone, Debug)]
pub struct Joined {
    /// As in [`Mesh::links`]. Squares keep their numbers, those from their count upwards are the
    /// contacts. Squares under contacts have no links.
    pub links: Vec<(u32, u32, f64)>,
    /// The contact that each square lies under, or [`NONE`].
    pub under: Vec<u32>,
}

pub const NONE: u32 = u32::MAX;
/// The largest squares have two to the power of this as many small ones along their side.
const LEVELS: usize = 5;
/// A contact this close to a square, in ohms, is as good as the square itself.
const NEAR: f64 = 0.02;
/// A side counts as open if at least this part is copper.
const OPEN: f32 = 0.999;

/// Where lines `x = 0, 1, ..` cross the outlines, as pairs of ways into the copper and out of it.
/// Gives the open part of the side of each small square on those lines.
fn sides(rings: &[Vec<(f64, f64)>], lines: usize, along: usize) -> Vec<f32> {
    let mut crossings: Vec<Vec<f64>> = vec![Vec::new(); lines];
    for ring in rings {
        for (i, &a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
            let first = a.0.ceil().max(0.0) as usize;
            for (line, found) in crossings.iter_mut().enumerate().skip(first) {
                let x = line as f64;
                if x >= b.0 {
                    break;
                }
                found.push(a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0));
            }
        }
    }
    let mut open = vec![0_f32; lines * along];
    for (found, open) in crossings.iter_mut().zip(open.chunks_mut(along)) {
        found.sort_by(f64::total_cmp);
        for pair in found.as_chunks::<2>().0 {
            let (from, to) = (pair[0].max(0.0), pair[1].min(along as f64));
            let mut at = from;
            while at < to {
                let place = at as usize;
                let end = to.min(place as f64 + 1.0);
                if let Some(open) = open.get_mut(place) {
                    *open += (end - at) as f32;
                }
                at = place as f64 + 1.0;
            }
        }
    }
    open
}

/// Whether each block of two by two is all true, for a grid of a width.
fn halved(full: &[bool], wide: usize, high: usize) -> (Vec<bool>, usize, usize) {
    let (w, h) = (wide / 2, high / 2);
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let at = |dx: usize, dy: usize| full[(2 * y + dy) * wide + 2 * x + dx];
            out[y * w + x] = at(0, 0) && at(1, 0) && at(0, 1) && at(1, 1);
        }
    }
    (out, w, h)
}

/// How much of the way from a point under a shape to another is under it.
fn part_inside(shape: &Shape, from: Pt, to: Pt) -> f64 {
    let (mut inside, mut outside) = (0.0, 1.0);
    for _ in 0..6 {
        let middle = (inside + outside) / 2.0;
        let at = |a: Nm, b: Nm| (f64::from(a) + (f64::from(b) - f64::from(a)) * middle) as Nm;
        if shape.contains(pt(at(from.x, to.x), at(from.y, to.y))) {
            inside = middle;
        } else {
            outside = middle;
        }
    }
    (inside + outside) / 2.0
}

/// All links between the same two squares as one.
fn merged(mut links: Vec<(u32, u32, f64)>) -> Vec<(u32, u32, f64)> {
    links.iter_mut().for_each(|l| (l.0, l.1) = (l.0.min(l.1), l.0.max(l.1)));
    links.sort_unstable_by_key(|l| (l.0, l.1));
    links.dedup_by(|next, kept| {
        let is_same = (next.0, next.1) == (kept.0, kept.1);
        kept.2 += if is_same { next.2 } else { 0.0 };
        is_same
    });
    links
}

impl Mesh {
    /// `step` is the side of the smallest squares. Squares are small around `marks`, where something
    /// else touches the copper. Polygons must not overlap.
    pub fn new(copper: &PolySet, step: Nm, marks: &[Pt]) -> Mesh {
        let bounds = copper.bounds();
        let step = f64::from(step.max(1000));
        if bounds.is_empty() {
            let (owner, squares, links) = Default::default();
            return Mesh { corner: (0.0, 0.0), step, wide: 0, high: 0, owner, squares, links };
        }
        // An odd place, so that edges on a round grid don't lie on the sides of squares.
        let corner =
            (f64::from(bounds.min.x) - 0.387 * step, f64::from(bounds.min.y) - 0.371 * step);
        let count = |from: f64, to: Nm| ((f64::from(to) - from) / step).ceil() as usize + 1;
        let (wide, high) = (count(corner.0, bounds.max.x), count(corner.1, bounds.max.y));
        let place =
            |p: &Pt| ((f64::from(p.x) - corner.0) / step, (f64::from(p.y) - corner.1) / step);
        let rings: Vec<Vec<(f64, f64)>> =
            copper.rings().map(|r| r.iter().map(place).collect()).collect();
        let turned: Vec<Vec<(f64, f64)>> =
            rings.iter().map(|r| r.iter().map(|p| (p.1, p.0)).collect()).collect();
        // The left side of each square, then the upper one.
        let left = sides(&rings, wide + 1, high);
        let upper = sides(&turned, high + 1, wide);
        let left = |x: usize, y: usize| left[x * high + y];
        let upper = |x: usize, y: usize| upper[y * wide + x];

        let mut has = vec![false; wide * high];
        let mut full = vec![false; wide * high];
        for y in 0..high {
            for x in 0..wide {
                let around = [left(x, y), left(x + 1, y), upper(x, y), upper(x, y + 1)];
                has[y * wide + x] = around.iter().any(|&o| o > 1e-6);
                full[y * wide + x] = around.iter().all(|&o| o >= OPEN);
            }
        }
        let mut levels = vec![(full, wide, high)];
        for level in 1..=LEVELS {
            let (full, w, h) = &levels[level - 1];
            let (mut next, w, h) = halved(full, *w, *h);
            // Those around stay small as well, and grow with the distance.
            for p in marks.iter().map(place) {
                let side = f64::from(1 << level);
                let (x, y) = ((p.0 / side) as i64, (p.1 / side) as i64);
                for y in (y - 1).max(0)..=(y + 1).min(h as i64 - 1) {
                    for x in (x - 1).max(0)..=(x + 1).min(w as i64 - 1) {
                        next[y as usize * w + x as usize] = false;
                    }
                }
            }
            levels.push((next, w, h));
        }

        let mut owner = vec![NONE; wide * high];
        let mut squares: Vec<Square> = Vec::new();
        for level in (0..=LEVELS).rev() {
            let (full, w, h) = &levels[level];
            let side = 1 << level;
            for y in 0..*h {
                for x in 0..*w {
                    // Only where all around is copper too, so that sizes change step by step.
                    let is_deep = || {
                        (1..w - 1).contains(&x)
                            && (1..h - 1).contains(&y)
                            && (y - 1..=y + 1)
                                .all(|y| full[y * w + x - 1..=y * w + x + 1].iter().all(|f| *f))
                    };
                    let (left, top) = (x * side, y * side);
                    let is_one =
                        if level == 0 { has[y * w + x] } else { *w > 2 && *h > 2 && is_deep() };
                    if !is_one || owner[top * wide + left] != NONE {
                        continue;
                    }
                    let number = squares.len() as u32;
                    squares.push(Square { x: left as u32, y: top as u32, side: side as u32 });
                    for row in owner.chunks_mut(wide).skip(top).take(side) {
                        row[left..left + side].fill(number);
                    }
                }
            }
        }

        // What is close together gets numbers that are close, which makes solving faster.
        let block = 1 << LEVELS;
        let mut order: Vec<u32> = (0..squares.len() as u32).collect();
        order.sort_by_cached_key(|&n| {
            let s = squares[n as usize];
            (s.y / block, s.x / block, s.y, s.x)
        });
        let mut number = vec![0; squares.len()];
        order.iter().zip(0..).for_each(|(&n, new)| number[n as usize] = new);
        squares = order.iter().map(|&n| squares[n as usize]).collect();
        owner.iter_mut().filter(|n| **n != NONE).for_each(|n| *n = number[*n as usize]);

        let mut links = Vec::with_capacity(2 * squares.len());
        for (i, s) in squares.iter().enumerate() {
            let (x, y, side) = (s.x as usize, s.y as usize, s.side as usize);
            for is_right in [true, false] {
                let mut done = 0;
                while done < side {
                    let (nx, ny) =
                        if is_right { (x + side, y + done) } else { (x + done, y + side) };
                    let other = if nx < wide && ny < high { owner[ny * wide + nx] } else { NONE };
                    let Some(o) = squares.get(other as usize) else {
                        done += 1;
                        continue;
                    };
                    let shared = side.min(o.side as usize);
                    let open = if shared > 1 {
                        1.0
                    } else if is_right {
                        left(nx, ny)
                    } else {
                        upper(nx, ny)
                    };
                    if open > 1e-6 {
                        let apart = (side + o.side as usize) as f64 / 2.0;
                        links.push((i as u32, other, f64::from(open) * shared as f64 / apart));
                    }
                    done += shared;
                }
            }
        }
        // Where two small squares share the side of a large one, only the mean of the two counts for
        // the flow across. Otherwise what flows along that side would take a short cut through the
        // large one. In links that is a bit less between the two small ones.
        let at = |x: usize, y: usize| (x < wide && y < high).then(|| owner[y * wide + x]);
        for s in squares.iter().filter(|s| s.side > 1) {
            let (x, y, side) = (s.x as usize, s.y as usize, s.side as usize);
            let half = side / 2;
            let beside = [
                [(x.wrapping_sub(1), y), (x.wrapping_sub(1), y + half)],
                [(x + side, y), (x + side, y + half)],
                [(x, y.wrapping_sub(1)), (x + half, y.wrapping_sub(1))],
                [(x, y + side), (x + half, y + side)],
            ];
            for [a, b] in beside {
                let (Some(a), Some(b)) = (at(a.0, a.1), at(b.0, b.1)) else { continue };
                let is_half = |n: u32| {
                    squares.get(n as usize).is_some_and(|small| small.side as usize == half)
                };
                if a != b && is_half(a) && is_half(b) {
                    links.push((a.min(b), a.max(b), -1.0 / 3.0));
                }
            }
        }
        let links = merged(links);
        Mesh { corner, step, wide, high, owner, squares, links }
    }

    /// The side of the smallest squares, in millimetres.
    pub fn step(&self) -> f64 {
        self.step / f64::from(MM)
    }

    /// The square at a point.
    pub fn at(&self, p: Pt) -> Option<u32> {
        let x = (f64::from(p.x) - self.corner.0) / self.step;
        let y = (f64::from(p.y) - self.corner.1) / self.step;
        if x < 0.0 || y < 0.0 || x >= self.wide as f64 || y >= self.high as f64 {
            return None;
        }
        Some(self.owner[y as usize * self.wide + x as usize]).filter(|&n| n != NONE)
    }

    pub fn center(&self, square: u32) -> Pt {
        let s = self.squares[square as usize];
        let at = |from: f64, n: u32| from + (f64::from(n) + f64::from(s.side) / 2.0) * self.step;
        pt(at(self.corner.0, s.x) as Nm, at(self.corner.1, s.y) as Nm)
    }

    /// The side of a square, in millimetres.
    pub fn side(&self, square: u32) -> f64 {
        f64::from(self.squares[square as usize].side) * self.step / f64::from(MM)
    }

    /// How wide the copper is around each square, in millimetres, up to about `most`.
    pub fn widths(&self, most: f64) -> Vec<f32> {
        // How much of the way across and down through each square is copper. What its neighbours
        // share with it tells that.
        let mut parts = vec![[0_f32; 2]; self.squares.len()];
        let mut counts = vec![[0_u8; 2]; self.squares.len()];
        for &(a, b, value) in self.links.iter().filter(|l| l.2 > 0.0) {
            let (one, other) = (self.squares[a as usize], self.squares[b as usize]);
            let is_beside = other.x >= one.x + one.side || one.x >= other.x + other.side;
            for (n, s) in [(a, one), (b, other)] {
                if s.side == 1 && one.side == other.side {
                    parts[n as usize][usize::from(is_beside)] += value as f32;
                    counts[n as usize][usize::from(is_beside)] += 1;
                }
            }
        }
        for ((part, count), s) in parts.iter_mut().zip(&counts).zip(&self.squares) {
            for way in 0..2 {
                // With nothing beside it, copper goes all the way through.
                let is_full = s.side > 1 || count[way] == 0;
                part[way] = if is_full { 1.0 } else { part[way] / f32::from(count[way]) };
            }
        }
        let limit = (most / self.step()) as f32;
        let ways = [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(x, y)| self.runs(&parts, x, y, limit));
        let own = |n: usize| {
            let s = self.squares[n];
            let middle = (s.y + s.side / 2) as usize * self.wide + (s.x + s.side / 2) as usize;
            let [across, down] = [0, 1]
                .map(|w| ways[2 * w][middle] + ways[2 * w + 1][middle] - parts[n][w])
                .map(|cells| f64::from(cells.max(0.05)) * self.step());
            // Of a strip at any angle, seen across and down.
            (across * down / across.hypot(down)) as f32
        };
        (0..self.squares.len()).map(own).collect()
    }

    /// How much copper there is in a row, from each of the smallest squares on in a direction, up to
    /// a limit. `parts` is what each square has of it across and down.
    fn runs(&self, parts: &[[f32; 2]], dx: i32, dy: i32, limit: f32) -> Vec<f32> {
        let (wide, high) = (self.wide as i32, self.high as i32);
        let way = usize::from(dy != 0);
        let mut out = vec![0_f32; self.owner.len()];
        let mut row = |y: i32| {
            let mut square = |x: i32| {
                let at = (y * wide + x) as usize;
                let Some(part) = parts.get(self.owner[at] as usize) else { return };
                let (nx, ny) = (x + dx, y + dy);
                let is_inside = (0..wide).contains(&nx) && (0..high).contains(&ny);
                let next = if is_inside { out[(ny * wide + nx) as usize] } else { 0.0 };
                out[at] = (next + part[way]).min(limit);
            };
            // Those that are looked at must be done already.
            if dx > 0 {
                (0..wide).rev().for_each(&mut square);
            } else {
                (0..wide).for_each(&mut square);
            }
        };
        if dy > 0 {
            (0..high).rev().for_each(&mut row);
        } else {
            (0..high).for_each(&mut row);
        }
        out
    }

    /// The squares whose middle lies under a shape.
    pub fn under(&self, shape: &Shape) -> Vec<u32> {
        let Rect { min, max } = shape.bounds();
        let place = |at: Nm, from: f64, count: usize| {
            ((f64::from(at) - from) / self.step).clamp(0.0, count as f64) as usize
        };
        let columns = place(min.x, self.corner.0, self.wide)
            ..(place(max.x, self.corner.0, self.wide) + 1).min(self.wide);
        let rows = place(min.y, self.corner.1, self.high)
            ..(place(max.y, self.corner.1, self.high) + 1).min(self.high);
        let mut out: Vec<u32> = Vec::new();
        for y in rows {
            let row = &self.owner[y * self.wide..][columns.clone()];
            for &n in row.iter().filter(|&&n| n != NONE) {
                if out.last() != Some(&n) {
                    out.push(n);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out.retain(|&n| shape.contains(self.center(n)));
        out
    }

    /// Puts something at the same voltage all over in place of the squares under each of `contacts`,
    /// which must not touch each other.
    pub fn with_contacts(&self, contacts: &[Shape]) -> Joined {
        let count = self.squares.len() as u32;
        let mut under = vec![NONE; self.squares.len()];
        let mut links = Vec::with_capacity(self.links.len() + contacts.len());
        let mut small = Vec::new();
        for (i, shape) in contacts.iter().enumerate() {
            let own = self.under(shape);
            own.iter().for_each(|&n| under[n as usize] = i as u32);
            small.extend(own.is_empty().then(|| Some((i as u32, self.point(shape)?))).flatten());
        }
        for (i, (square, ohms)) in small {
            let place = &mut under[square as usize];
            if *place != NONE {
                links.push((count + *place, count + i, 1.0 / NEAR));
            } else if ohms > NEAR {
                links.push((square, count + i, 1.0 / ohms));
            } else {
                *place = i;
            }
        }
        for &(a, b, value) in &self.links {
            let (at_a, at_b) = (under[a as usize], under[b as usize]);
            if at_a == NONE && at_b == NONE {
                links.push((a, b, value));
                continue;
            }
            if at_a == at_b {
                continue;
            }
            // Only the way outside of the contacts resists.
            let ends = [self.center(a), self.center(b)];
            let inside = |contact: u32, from: Pt, to: Pt| match contacts.get(contact as usize) {
                Some(shape) => part_inside(shape, from, to),
                None => 0.0,
            };
            let outside = 1.0 - inside(at_a, ends[0], ends[1]) - inside(at_b, ends[1], ends[0]);
            let node = |square: u32, at: u32| if at == NONE { square } else { count + at };
            links.push((node(a, at_a), node(b, at_b), value / outside.max(0.1)));
        }
        Joined { links, under }
    }

    /// The square with a contact that is too small to have squares of its own, and the resistance
    /// between them.
    fn point(&self, shape: &Shape) -> Option<(u32, f64)> {
        let bounds = shape.bounds();
        let middle = |a: Nm, b: Nm| ((i64::from(a) + i64::from(b)) / 2) as Nm;
        let (min, max) = (bounds.min, bounds.max);
        let square = self.at(pt(middle(min.x, max.x), middle(min.y, max.y)))?;
        // What a square stands for is a circle with a fifth of its side as radius (Peaceman, 1978).
        let across = (f64::from(max.x) - f64::from(min.x)).min(f64::from(max.y) - f64::from(min.y));
        let radius = across.max(1.0) / 2.0;
        let side = f64::from(self.squares[square as usize].side) * self.step;
        let ohms = (0.2 * side / radius).ln() / std::f64::consts::TAU;
        Some((square, ohms))
    }
}

/// The length of all outlines in millimetres.
pub fn outline(copper: &PolySet) -> f64 {
    let sides = copper.rings().flat_map(|r| edges(r));
    sides.map(|e| f64::from(e.b.x - e.a.x).hypot(f64::from(e.b.y - e.a.y))).sum::<f64>()
        / f64::from(MM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solve::{Solver, Web};
    use std::f64::consts::PI;

    /// The resistance between two contacts, for a sheet of 1 ohm per square.
    fn ohms(mesh: &Mesh, contacts: &[Shape; 2]) -> f64 {
        let links = mesh.with_contacts(contacts).links;
        let (a, b) = (mesh.squares.len(), mesh.squares.len() + 1);
        // Squares below the contacts are left without links.
        let mut ground = vec![0.0; b + 1];
        let mut is_linked = vec![false; b + 1];
        links
            .iter()
            .for_each(|l| (is_linked[l.0 as usize], is_linked[l.1 as usize]) = (true, true));
        for (ground, _) in ground.iter_mut().zip(&is_linked).filter(|(_, is_linked)| !**is_linked) {
            *ground = 1.0;
        }
        ground[b] = 1.0;
        let mut amps = vec![0.0; b + 1];
        amps[a] = 1.0;
        let volts = Solver::new(Web::new(b + 1, &links, ground)).solve(&amps);
        volts[a] - volts[b]
    }

    fn mm(x: f64, y: f64) -> Pt {
        pt((x * 1e6).round() as Nm, (y * 1e6).round() as Nm)
    }

    fn sheet(outline: &[(f64, f64)]) -> PolySet {
        let mut out = PolySet::new();
        out.push(outline.iter().map(|p| mm(p.0, p.1)).collect());
        out
    }

    /// Places all along a line, so that squares are small there.
    fn along(a: (f64, f64), b: (f64, f64)) -> Vec<Pt> {
        let at = |i: i32| f64::from(i) / 400.0;
        (0..=400).map(|i| mm(a.0 + (b.0 - a.0) * at(i), a.1 + (b.1 - a.1) * at(i))).collect()
    }

    fn near(a: f64, b: f64, part: f64) {
        assert!((a - b).abs() <= part * b.abs(), "{a} is not near {b}");
    }

    /// A strip at any angle, with contacts over its whole width.
    fn strip(width: f64, length: f64, degrees: f64, step: Nm) -> f64 {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let at = |x: f64, y: f64| (x * cos - y * sin, x * sin + y * cos);
        let over = 2.0;
        let half = width / 2.0;
        let ends = (-over, length + over);
        let copper =
            sheet(&[at(ends.0, -half), at(ends.1, -half), at(ends.1, half), at(ends.0, half)]);
        let contact = |from: f64, to: f64| {
            let corners = [at(from, -9.0), at(to, -9.0), at(to, 9.0), at(from, 9.0)];
            Shape::Polygon(corners.iter().map(|p| mm(p.0, p.1)).collect())
        };
        let mut marks = along(at(0.0, -half), at(0.0, half));
        marks.extend(along(at(length, -half), at(length, half)));
        let mesh = Mesh::new(&copper, step, &marks);
        ohms(&mesh, &[contact(-9.0, 0.0), contact(length, length + 9.0)])
    }

    /// Strips narrower and wider than the squares.
    #[test]
    fn widths_of_strips() {
        for width in [0.12, 0.3, 0.5, 1.3] {
            for degrees in [0.0_f64, 30.0, 45.0, 80.0] {
                let (sin, cos) = degrees.to_radians().sin_cos();
                let turned = |x: f64, y: f64| (x * cos - y * sin, x * sin + y * cos);
                let half = width / 2.0;
                let corners = [(0.0, -half), (30.0, -half), (30.0, half), (0.0, half)];
                let mesh = Mesh::new(&sheet(&corners.map(|c| turned(c.0, c.1))), 250_000, &[]);
                let widths = mesh.widths(12.0);
                // As currents flow: by how much of them each square carries.
                let all: f64 = mesh.links.iter().map(|l| l.2).sum();
                let sum = mesh.links.iter().map(|l| {
                    let mean = f64::from(widths[l.0 as usize] + widths[l.1 as usize]) / 2.0;
                    l.2 * mean
                });
                let found = sum.sum::<f64>() / all;
                // Slanted ones that are narrower than the squares seem wider than they are.
                assert!((0.98..1.5).contains(&(found / width)), "{width} {degrees}: {found}");
            }
        }
    }

    #[test]
    fn strips_at_any_angle() {
        for (width, step) in [(5.0, 100_000), (0.4, 100_000), (0.25, 100_000), (1.0, 300_000)] {
            for degrees in [0.0, 10.0, 45.0, 60.0, 90.0] {
                near(strip(width, 30.0, degrees, step), 30.0 / width, 0.02);
            }
        }
    }

    #[test]
    fn rings() {
        // From a hole in the middle to the rim: ln(b / a) / 2 pi.
        let circle = |r: f64| -> Vec<(f64, f64)> {
            (0..180)
                .map(|i| (f64::from(i) * PI / 90.0).sin_cos())
                .map(|p| (r * p.0, r * p.1))
                .collect()
        };
        let copper = sheet(&circle(20.0));
        let round = [1.0, 19.0].map(|r| -> Vec<Pt> {
            let at = |i: i32| (f64::from(i) * PI / 500.0).sin_cos();
            (0..1000).map(at).map(|p| mm(r * p.0, r * p.1)).collect()
        });
        let mesh = Mesh::new(&copper, 100_000, &round.concat());
        let inner = Shape::Circle { center: pt(0, 0), radius: 1_000_000 };
        let rim = Shape::Polygon(
            circle(30.0)
                .iter()
                .chain(&[circle(30.0)[0]])
                .copied()
                .chain(circle(19.0).iter().rev().copied())
                .chain([circle(19.0)[179]])
                .map(|p| mm(p.0, p.1))
                .collect(),
        );
        near(ohms(&mesh, &[inner, rim]), 19_f64.ln() / (2.0 * PI), 0.02);
    }

    #[test]
    fn corners() {
        // A track around a corner: the square there counts 0.5587 (Hall, 1968).
        let copper =
            sheet(&[(0.0, 0.0), (22.0, 0.0), (22.0, 2.0), (2.0, 2.0), (2.0, 22.0), (0.0, 22.0)]);
        let marks = [along((21.0, 0.0), (21.0, 2.0)), along((0.0, 21.0), (2.0, 21.0))].concat();
        let mesh = Mesh::new(&copper, 100_000, &marks);
        let ends = [
            Shape::Rect(Rect { min: mm(21.0, -1.0), max: mm(23.0, 3.0) }),
            Shape::Rect(Rect { min: mm(-1.0, 21.0), max: mm(3.0, 23.0) }),
        ];
        near(ohms(&mesh, &ends), 2.0 * 19.0 / 2.0 + 0.5587, 0.01);
    }

    #[test]
    fn two_vias_in_a_plane() {
        // Two round contacts in a sheet without end: acosh(d / 2r) / pi. The last are smaller than
        // the squares around them.
        let copper = sheet(&[(-150.0, -150.0), (150.0, -150.0), (150.0, 150.0), (-150.0, 150.0)]);
        let at = [mm(-5.0, 0.0), mm(5.0, 0.0)];
        for (radius, step) in [(0.3, 100_000), (0.15, 100_000), (0.6, 200_000), (0.1, 500_000)] {
            let mesh = Mesh::new(&copper, step, &at);
            assert!(mesh.squares.len() < 100_000, "{}", mesh.squares.len());
            let radius_nm = (radius * f64::from(MM)) as Nm;
            let contacts = at.map(|center| Shape::Circle { center, radius: radius_nm });
            near(ohms(&mesh, &contacts), (5.0 / radius).acosh() / PI, 0.06);
        }
    }

    #[test]
    fn slits_keep_currents_apart() {
        // A slit through half of a strip, narrower than two squares, and a hole of the same size.
        let slit = sheet(&[
            (0.0, 0.0),
            (9.9, 0.0),
            (9.9, 5.0),
            (10.1, 5.0),
            (10.1, 0.0),
            (20.0, 0.0),
            (20.0, 10.0),
            (0.0, 10.0),
        ]);
        let ends = [
            Shape::Rect(Rect { min: mm(-1.0, -1.0), max: mm(0.5, 11.0) }),
            Shape::Rect(Rect { min: mm(19.5, -1.0), max: mm(21.0, 11.0) }),
        ];
        let [fine, coarse] = [50_000, 150_000].map(|step| {
            let marks = [along((0.5, 0.0), (0.5, 10.0)), along((19.5, 0.0), (19.5, 10.0))].concat();
            ohms(&Mesh::new(&slit, step, &marks), &ends)
        });
        assert!(fine > 2.2, "{fine}");
        near(coarse, fine, 0.02);
    }
}
