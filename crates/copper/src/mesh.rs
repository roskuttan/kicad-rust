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

const NONE: u32 = u32::MAX;
/// The largest squares have two to the power of this as many small ones along their side.
const LEVELS: usize = 5;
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
        for pair in found.chunks_exact(2) {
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

impl Mesh {
    /// `step` is the side of the smallest squares. Around `marks`, where something else touches
    /// the copper, squares are at most twice as large. Polygons must not overlap.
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
            if level == 2 {
                for p in marks.iter().map(place) {
                    let (x, y) = (p.0 / 4.0, p.1 / 4.0);
                    if x >= 0.0 && y >= 0.0 && x < w as f64 && y < h as f64 {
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
        Mesh { corner, step, wide, high, owner, squares, links }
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

    /// The resistance between two places, for a sheet of 1 ohm per square. All squares under each
    /// of the shapes are one node.
    fn ohms(mesh: &Mesh, a: &Shape, b: &Shape) -> f64 {
        let (a, b) = (mesh.under(a), mesh.under(b));
        assert!(!a.is_empty() && !b.is_empty());
        let node = |n: u32| {
            if a.contains(&n) {
                a[0]
            } else if b.contains(&n) {
                b[0]
            } else {
                n
            }
        };
        let links: Vec<_> = mesh.links.iter().map(|l| (node(l.0), node(l.1), l.2)).collect();
        let count = mesh.squares.len();
        // Squares that belong to a contact are left without links.
        let mut ground = vec![0.0; count];
        for &n in a.iter().chain(&b) {
            ground[n as usize] = 1.0;
        }
        let (mut amps, a, b) = (vec![0.0; count], a[0] as usize, b[0] as usize);
        ground[a] = 0.0;
        amps[a] = 1.0;
        let volts = Solver::new(Web::new(count, &links, ground)).solve(&amps);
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
        ohms(&mesh, &contact(-9.0, 0.0), &contact(length, length + 9.0))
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
        near(ohms(&mesh, &inner, &rim), 19_f64.ln() / (2.0 * PI), 0.02);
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
        near(ohms(&mesh, &ends[0], &ends[1]), 2.0 * 19.0 / 2.0 + 0.5587, 0.01);
    }

    #[test]
    fn two_vias_in_a_plane() {
        // Two round contacts in a sheet without end: acosh(d / 2r) / pi.
        let copper = sheet(&[(-150.0, -150.0), (150.0, -150.0), (150.0, 150.0), (-150.0, 150.0)]);
        let at = [mm(-5.0, 0.0), mm(5.0, 0.0)];
        let mesh = Mesh::new(&copper, 100_000, &at);
        assert!(mesh.squares.len() < 100_000, "{}", mesh.squares.len());
        let [a, b] = at.map(|center| Shape::Circle { center, radius: 300_000 });
        near(ohms(&mesh, &a, &b), (10.0_f64 / 0.6).acosh() / PI, 0.03);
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
            ohms(&Mesh::new(&slit, step, &marks), &ends[0], &ends[1])
        });
        assert!(fine > 2.2, "{fine}");
        near(coarse, fine, 0.02);
    }
}

#[cfg(test)]
mod look {
    use super::*;
    #[test]
    fn look() {
        let mut c = PolySet::new();
        c.push(vec![pt(0, 0), pt(30_000_000, 0), pt(30_000_000, 5_000_000), pt(0, 5_000_000)]);
        let m = Mesh::new(&c, 100_000, &[]);
        let mut by = std::collections::BTreeMap::new();
        for s in &m.squares { *by.entry(s.side).or_insert(0) += 1; }
        println!("{by:?} {} x {}", m.wide, m.high);
        // What crosses the middle.
        let x = 151;
        let mut sum = 0.0;
        for l in &m.links {
            let (a, b) = (m.squares[l.0 as usize], m.squares[l.1 as usize]);
            if a.x < x && b.x >= x || b.x < x && a.x >= x {
                let apart = f64::from(a.side + b.side) / 2.0;
                sum += l.2 * apart;
                println!("{a:?} {b:?} {}", l.2);
            }
        }
        println!("width {sum}");
    }
}
