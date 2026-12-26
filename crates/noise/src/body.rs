//! The ground of a board, with the cables that are plugged in, as one antenna.
//!
//! A track and the plane under it send out next to nothing by themselves. What is measured comes from the
//! whole board and its cables, which each track drives a little: by its voltage, and by its current. How much
//! is easiest seen the other way around. A wave from far away makes currents and charges on the board and its
//! cables, and those make a voltage in each track. An antenna sends as well as it receives, so that tells what
//! the track sends into this direction.
//!
//! The copper is a sheet of small rectangles. Between two neighbours flows a current, and each holds a charge.
//! Every current and every charge acts on every other one, with the delay of the way between them (the method of
//! moments, as a circuit of partial elements).

use ecad_sim::Complex;
use rayon::prelude::*;
use std::f64::consts::{PI, TAU};

pub const LIGHT: f64 = 2.997_924_58e8;
/// Of empty space, in henries and farads per metre.
pub const HENRIES: f64 = 4e-7 * PI;
pub const FARADS: f64 = 1.0 / (HENRIES * LIGHT * LIGHT);

const ZERO: Complex = Complex::new(0.0, 0.0);
const J: Complex = Complex::new(0.0, 1.0);

type Vector = [f64; 3];

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn minus(a: Vector, b: Vector) -> Vector {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(crate) fn cis(angle: f64) -> Complex {
    Complex::new(angle.cos(), angle.sin())
}

fn scaled(v: Complex, by: f64) -> Complex {
    Complex::new(v.re * by, v.im * by)
}

/// The copper of a board as rectangles of the same size, seen from the front. All in metres.
#[derive(Clone, Debug)]
pub struct Sheet {
    /// The corner with the smallest coordinates.
    pub corner: [f64; 2],
    pub cell: [f64; 2],
    pub count: [usize; 2],
    /// Row by row, along x first.
    pub is_copper: Vec<bool>,
    /// Whether the copper goes on to the next one along x, and along y.
    pub goes_on: Vec<[bool; 2]>,
}

impl Sheet {
    /// A whole rectangle.
    pub fn plain(corner: [f64; 2], size: [f64; 2], count: [usize; 2]) -> Sheet {
        let cell = [size[0] / count[0] as f64, size[1] / count[1] as f64];
        let all = count[0] * count[1];
        Sheet { corner, cell, count, is_copper: vec![true; all], goes_on: vec![[true; 2]; all] }
    }

    pub fn middle(&self, x: usize, y: usize) -> [f64; 2] {
        let at = |d: usize, i: usize| self.corner[d] + (i as f64 + 0.5) * self.cell[d];
        [at(0, x), at(1, y)]
    }
}

/// A straight cable that begins at the edge of the board.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cable {
    /// In metres.
    pub from: [f64; 2],
    pub to: Vector,
    pub radius: f64,
    /// Of a ferrite around it, right at the board.
    pub ohms: f64,
}

/// A piece of copper that holds a charge or carries a current.
#[derive(Clone, Copy, Debug)]
enum Piece {
    /// Flat, by the numbers of half cells of its middle.
    Flat([i32; 2]),
    /// Of a cable: from, to, radius.
    Round(Vector, Vector, f64),
}

/// A current from one place that holds a charge to the next.
#[derive(Clone, Copy, Debug)]
struct Way {
    ends: [usize; 2],
    piece: Piece,
    middle: Vector,
    /// As a vector with its length.
    along: Vector,
    ohms: f64,
}

/// How things act on each other over a distance, at one frequency.
struct Reach {
    /// In radians per metre.
    k: f64,
    /// By half cells in both directions, for flat pieces.
    flat: Vec<Complex>,
    size: [usize; 2],
    corner: [f64; 2],
    half: [f64; 2],
}

const POINTS: [f64; 4] = [-0.430_568_155_797, -0.169_990_521_792, 0.169_990_521_792, 0.430_568_155_797];
const WEIGHTS: [f64; 4] = [0.173_927_422_569, 0.326_072_577_431, 0.326_072_577_431, 0.173_927_422_569];

/// The integral of 1/r over a rectangle around the origin, for a point somewhere.
fn over_rectangle(half: [f64; 2], at: Vector) -> f64 {
    let mut sum = 0.0;
    let z = at[2].abs();
    for (x, sx) in [(at[0] + half[0], 1.0), (at[0] - half[0], -1.0)] {
        for (y, sy) in [(at[1] + half[1], 1.0), (at[1] - half[1], -1.0)] {
            let r = (x * x + y * y + z * z).sqrt();
            let log = |a: f64, b: f64| if a.abs() < 1e-15 { 0.0 } else { a * (b + r).max(1e-18).ln() };
            let bent = if z < 1e-12 { 0.0 } else { z * (x * y / (z * r)).atan() };
            sum += sx * sy * (log(x, y) + log(y, x) - bent);
        }
    }
    sum
}

/// The integral of 1/r along a round piece, for a point somewhere.
fn along_line(from: Vector, to: Vector, radius: f64, at: Vector) -> f64 {
    let way = minus(to, from);
    let length = dot(way, way).sqrt();
    let own = minus(at, from);
    let s = dot(own, way) / length;
    let aside = (dot(own, own) - s * s).max(0.0) + radius * radius;
    let (a, b) = (length - s, -s);
    // Both ends on the same side would take a small number from a large one.
    let part = |v: f64| (v + (v * v + aside).sqrt()).ln();
    if a > 0.0 && b < 0.0 || b >= 0.0 { part(a) - part(b) } else { part(-b) - part(-a) }
}

/// What the delay adds to 1/r.
fn late(k: f64, r: f64) -> Complex {
    let turn = k * r;
    if turn < 1e-3 {
        return Complex::new(-k * turn / 2.0, -k);
    }
    scaled(cis(-turn) - Complex::from(1.0), 1.0 / r)
}

impl Reach {
    fn new(sheet: &Sheet, k: f64) -> Reach {
        let half = sheet.cell.map(|c| c / 2.0);
        let size = sheet.count.map(|c| 2 * c + 1);
        let area = sheet.cell[0] * sheet.cell[1];
        let own = 0.52 * (half[0] + half[1]);
        let one = |n: usize| {
            let at = [(n % size[0]) as f64 * half[0], (n / size[0]) as f64 * half[1]];
            let mut still = 0.0;
            for (&px, &wx) in POINTS.iter().zip(&WEIGHTS) {
                for (&py, &wy) in POINTS.iter().zip(&WEIGHTS) {
                    let p = [at[0] + px * sheet.cell[0], at[1] + py * sheet.cell[1], 0.0];
                    still += wx * wy * over_rectangle(half, p);
                }
            }
            Complex::from(still / area) + late(k, at[0].hypot(at[1]).max(own))
        };
        Reach { k, flat: (0..size[0] * size[1]).map(one).collect(), size, corner: sheet.corner, half }
    }

    fn middle(&self, p: &Piece) -> Vector {
        match p {
            Piece::Flat(i) => {
                let at = |d: usize| self.corner[d] + f64::from(i[d]) * self.half[d];
                [at(0), at(1), 0.0]
            }
            Piece::Round(a, b, _) => [0, 1, 2].map(|d| (a[d] + b[d]) / 2.0),
        }
    }

    /// The mean of what one does to the other: a wave from a point, over the distance.
    fn between(&self, a: &Piece, b: &Piece) -> Complex {
        let (still, near) = match (a, b) {
            (Piece::Flat(i), Piece::Flat(j)) => {
                let [x, y] = [0, 1].map(|d| (i[d] - j[d]).unsigned_abs() as usize);
                return self.flat[y * self.size[0] + x];
            }
            (Piece::Flat(_), Piece::Round(from, to, _)) | (Piece::Round(from, to, _), Piece::Flat(_)) => {
                let flat = if matches!(a, Piece::Flat(_)) { a } else { b };
                let at = self.middle(flat);
                let area = 4.0 * self.half[0] * self.half[1];
                let one = |(&p, &w): (&f64, &f64)| {
                    let on = [0, 1, 2].map(|d| (from[d] + to[d]) / 2.0 + p * (to[d] - from[d]));
                    w * over_rectangle(self.half, minus(on, at)) / area
                };
                (POINTS.iter().zip(&WEIGHTS).map(one).sum::<f64>(), 0.5 * (self.half[0] + self.half[1]))
            }
            (Piece::Round(from, to, _), Piece::Round(c, d, radius)) => {
                let long = minus(*d, *c);
                let length = dot(long, long).sqrt();
                let one = |(&p, &w): (&f64, &f64)| {
                    let on = [0, 1, 2].map(|d| (from[d] + to[d]) / 2.0 + p * (to[d] - from[d]));
                    w * along_line(*c, *d, *radius, on) / length
                };
                (POINTS.iter().zip(&WEIGHTS).map(one).sum::<f64>(), 0.3 * length)
            }
        };
        let way = minus(self.middle(a), self.middle(b));
        Complex::from(still) + late(self.k, dot(way, way).sqrt().max(near))
    }
}

/// A square matrix with what it takes to solve it, row by row.
struct Factors {
    size: usize,
    values: Vec<Complex>,
    order: Vec<usize>,
}

impl Factors {
    fn new(size: usize, mut values: Vec<Complex>) -> Factors {
        let n = size;
        let mut order: Vec<usize> = (0..n).collect();
        for k in 0..n {
            let size = |r: usize| {
                let v = values[r * n + k];
                v.re * v.re + v.im * v.im
            };
            let best = (k..n).max_by(|&a, &b| size(a).total_cmp(&size(b))).unwrap_or(k);
            if best != k {
                order.swap(k, best);
                let (a, b) = values.split_at_mut(best * n);
                a[k * n..(k + 1) * n].swap_with_slice(&mut b[..n]);
            }
            let (done, rest) = values.split_at_mut((k + 1) * n);
            let row = &done[k * n + k..];
            let by = Complex::from(1.0) / row[0];
            for r in rest.chunks_exact_mut(n) {
                let factor = r[k] * by;
                r[k] = factor;
                for (v, a) in r[k + 1..].iter_mut().zip(&row[1..]) {
                    v.re -= factor.re * a.re - factor.im * a.im;
                    v.im -= factor.re * a.im + factor.im * a.re;
                }
            }
        }
        Factors { size, values, order }
    }

    /// `right` has a row for each unknown and a column for each question.
    fn solve(&self, right: &[Complex], columns: usize) -> Vec<Complex> {
        let n = self.size;
        let mut out: Vec<Complex> = Vec::with_capacity(right.len());
        self.order.iter().for_each(|&r| out.extend_from_slice(&right[r * columns..(r + 1) * columns]));
        let less = |to: &mut [Complex], factor: Complex, from: &[Complex]| {
            for (v, a) in to.iter_mut().zip(from) {
                v.re -= factor.re * a.re - factor.im * a.im;
                v.im -= factor.re * a.im + factor.im * a.re;
            }
        };
        for i in 1..n {
            let (done, rest) = out.split_at_mut(i * columns);
            for j in 0..i {
                less(&mut rest[..columns], self.values[i * n + j], &done[j * columns..(j + 1) * columns]);
            }
        }
        for i in (0..n).rev() {
            let (rest, done) = out.split_at_mut((i + 1) * columns);
            let own = &mut rest[i * columns..];
            for j in i + 1..n {
                less(own, self.values[i * n + j], &done[(j - i - 1) * columns..(j - i) * columns]);
            }
            let by = Complex::from(1.0) / self.values[i * n + i];
            own.iter_mut().for_each(|v| *v = *v * by);
        }
        out
    }
}

/// A wave from far away.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Direction {
    /// Where it comes from.
    pub from: Vector,
    /// Of its electric field.
    pub field: Vector,
}

/// Directions all around, `down` steps from straight up to straight down, with both fields for each.
pub fn all_around(down: usize) -> Vec<Direction> {
    let mut out = Vec::new();
    for i in 0..=down {
        let theta = PI * i as f64 / down as f64;
        let turns = if i == 0 || i == down { 1 } else { ((2 * down) as f64 * theta.sin()).ceil().max(4.0) as usize };
        for j in 0..turns {
            let phi = TAU * j as f64 / turns as f64;
            let from = [theta.sin() * phi.cos(), theta.sin() * phi.sin(), theta.cos()];
            out.push(Direction { from, field: [theta.cos() * phi.cos(), theta.cos() * phi.sin(), -theta.sin()] });
            out.push(Direction { from, field: [-phi.sin(), phi.cos(), 0.0] });
        }
    }
    out
}

/// A board with its cables, ready for any frequency.
pub struct Body {
    sheet: Sheet,
    cables: Vec<Cable>,
}

/// What waves from many directions do to the board, at one frequency.
pub struct Lit {
    pub hertz: f64,
    pub directions: Vec<Direction>,
    sheet: Sheet,
    /// By cell and direction, in coulombs per square metre: on both sides together.
    charges: Vec<Complex>,
    /// By cell, direction, and x or y, in amperes per metre: on both sides together.
    currents: Vec<[Complex; 2]>,
    cells: Vec<Option<usize>>,
}

/// A piece of a track over the board, with what it carries.
#[derive(Clone, Copy, Debug)]
pub struct Driver {
    pub ends: [[f64; 2]; 2],
    /// Over the plane, in metres.
    pub height: f64,
    pub permittivity: f64,
    pub is_front: bool,
    /// From the first to the second end, in amperes.
    pub current: Complex,
    /// On all of it, in coulombs.
    pub charge: Complex,
}

/// Pieces of a cable, for each wavelength.
const PIECES: f64 = 24.0;

impl Body {
    pub fn new(sheet: Sheet, cables: Vec<Cable>) -> Body {
        Body { sheet, cables }
    }

    /// All that holds a charge and all currents, the sheet first: the cells, their places in the list of
    /// charges, the ways, and how many of those are flat.
    fn pieces(&self, hertz: f64) -> (Vec<Piece>, Vec<Option<usize>>, Vec<Way>, usize) {
        let s = &self.sheet;
        let mut nodes = Vec::new();
        let mut cells = vec![None; s.is_copper.len()];
        for (i, _) in s.is_copper.iter().enumerate().filter(|c| *c.1) {
            let (x, y) = ((i % s.count[0]) as i32, (i / s.count[0]) as i32);
            cells[i] = Some(nodes.len());
            nodes.push(Piece::Flat([2 * x + 1, 2 * y + 1]));
        }
        let mut ways = Vec::new();
        for y in 0..s.count[1] {
            for x in 0..s.count[0] {
                let Some(a) = cells[y * s.count[0] + x] else { continue };
                let middle = s.middle(x, y);
                let (i, j) = (2 * x as i32 + 1, 2 * y as i32 + 1);
                let goes_on = s.goes_on[y * s.count[0] + x];
                if let Some(b) = (goes_on[0] && x + 1 < s.count[0]).then(|| cells[y * s.count[0] + x + 1]).flatten() {
                    ways.push(Way {
                        ends: [a, b],
                        piece: Piece::Flat([i + 1, j]),
                        middle: [middle[0] + s.cell[0] / 2.0, middle[1], 0.0],
                        along: [s.cell[0], 0.0, 0.0],
                        ohms: 0.0,
                    });
                }
                if let Some(b) = (goes_on[1] && y + 1 < s.count[1]).then(|| cells[(y + 1) * s.count[0] + x]).flatten() {
                    ways.push(Way {
                        ends: [a, b],
                        piece: Piece::Flat([i, j + 1]),
                        middle: [middle[0], middle[1] + s.cell[1] / 2.0, 0.0],
                        along: [0.0, s.cell[1], 0.0],
                        ohms: 0.0,
                    });
                }
            }
        }
        let flat = ways.len();
        for c in &self.cables {
            // It hangs on the nearest copper.
            let far = |i: usize| {
                let m = s.middle(i % s.count[0], i / s.count[0]);
                (m[0] - c.from[0]).hypot(m[1] - c.from[1])
            };
            let nearest = (0..cells.len()).filter(|&i| cells[i].is_some()).min_by(|&a, &b| far(a).total_cmp(&far(b)));
            let Some(cell) = nearest else { continue };
            let at = s.middle(cell % s.count[0], cell / s.count[0]);
            let start = [at[0], at[1], 0.0];
            let way = minus(c.to, start);
            let length = dot(way, way).sqrt();
            let count = (length * hertz / LIGHT * PIECES).max(20.0).min(length / (4.0 * c.radius)).ceil();
            let on = |part: f64| [0, 1, 2].map(|d| start[d] + part * way[d]);
            let mut before = cells[cell].unwrap_or_default();
            for i in 1..=count as usize {
                let i = i as f64;
                // The charge around each point, half a step to both sides.
                nodes.push(Piece::Round(on((i - 0.5) / count), on(((i + 0.5) / count).min(1.0)), c.radius));
                let (a, b) = (on((i - 1.0) / count), on(i / count));
                ways.push(Way {
                    ends: [before, nodes.len() - 1],
                    piece: Piece::Round(a, b, c.radius),
                    middle: on((i - 0.5) / count),
                    along: minus(b, a),
                    ohms: if i == 1.0 { c.ohms } else { 0.0 },
                });
                before = nodes.len() - 1;
            }
        }
        (nodes, cells, ways, flat)
    }

    /// What waves of one volt per metre do to it.
    pub fn lit(&self, hertz: f64, directions: &[Direction]) -> Lit {
        let s = &self.sheet;
        let (nodes, cells, ways, _) = self.pieces(hertz);
        let omega = TAU * hertz;
        let k = omega / LIGHT;
        let reach = Reach::new(s, k);
        let count = ways.len();
        // Potentials for charges, and voltages for currents.
        let mut acts = vec![ZERO; nodes.len() * nodes.len()];
        for i in 0..nodes.len() {
            for j in 0..=i {
                let v = reach.between(&nodes[i], &nodes[j]);
                acts[i * nodes.len() + j] = v;
                acts[j * nodes.len() + i] = v;
            }
        }
        let per_charge = J * Complex::from(-1.0 / (omega * 4.0 * PI * FARADS));
        let per_current = J * Complex::from(omega * HENRIES / (4.0 * PI));
        let mut matrix = vec![ZERO; count * count];
        for (i, a) in ways.iter().enumerate() {
            for (j, b) in ways.iter().enumerate().take(i + 1) {
                let same = dot(a.along, b.along);
                let mut v = if same == 0.0 { ZERO } else { per_current * scaled(reach.between(&a.piece, &b.piece), same) };
                let act = |p: usize, q: usize| acts[a.ends[p] * nodes.len() + b.ends[q]];
                v += per_charge * (act(1, 1) - act(1, 0) - act(0, 1) + act(0, 0));
                matrix[i * count + j] = v;
                matrix[j * count + i] = v;
            }
            matrix[i * count + i] += Complex::from(a.ohms);
        }
        let n = directions.len();
        let mut right = Vec::with_capacity(count * n);
        for w in &ways {
            let one = |d: &Direction| scaled(cis(k * dot(d.from, w.middle)), dot(d.field, w.along));
            right.extend(directions.iter().map(one));
        }
        let amps = Factors::new(count, matrix).solve(&right, n);
        let flat = cells.iter().flatten().count();
        let mut charges = vec![ZERO; flat * n];
        let mut currents = vec![[ZERO; 2]; flat * n];
        let area = s.cell[0] * s.cell[1];
        let per = Complex::new(0.0, -1.0 / (omega * area));
        for (i, w) in ways.iter().enumerate() {
            let own = &amps[i * n..(i + 1) * n];
            for (end, sign) in w.ends.iter().zip([-1.0, 1.0]) {
                if *end < flat {
                    charges[end * n..(end + 1) * n].iter_mut().zip(own).for_each(|(c, &a)| *c += scaled(a, sign) * per);
                    if let Piece::Flat(_) = w.piece {
                        // Each cell has half of what flows at both of its sides.
                        let d = usize::from(w.along[0] == 0.0);
                        let by = 0.5 / s.cell[1 - d];
                        let to = &mut currents[end * n..(end + 1) * n];
                        to.iter_mut().zip(own).for_each(|(c, &a)| c[d] += scaled(a, by));
                    }
                }
            }
        }
        Lit { hertz, directions: directions.to_vec(), sheet: s.clone(), charges, currents, cells }
    }
}

impl Lit {
    /// The cells around a point, with how much each counts.
    fn around(&self, at: [f64; 2]) -> Vec<(usize, f64)> {
        let s = &self.sheet;
        let place = [0, 1].map(|d| ((at[d] - s.corner[d]) / s.cell[d] - 0.5).clamp(0.0, s.count[d] as f64 - 1.0));
        let low = place.map(|p| p.floor());
        let part = [place[0] - low[0], place[1] - low[1]];
        let mut out = Vec::with_capacity(4);
        for (dx, wx) in [(0, 1.0 - part[0]), (1, part[0])] {
            for (dy, wy) in [(0, 1.0 - part[1]), (1, part[1])] {
                let (x, y) = (low[0] as usize + dx, low[1] as usize + dy);
                if x < s.count[0] && y < s.count[1] && wx * wy > 0.0 {
                    out.extend(self.cells[y * s.count[0] + x].map(|c| (c, wx * wy)));
                }
            }
        }
        if out.is_empty() {
            // Over a gap, the next copper there is.
            let far = |i: usize| {
                let m = s.middle(i % s.count[0], i / s.count[0]);
                (m[0] - at[0]).hypot(m[1] - at[1])
            };
            let all = (0..self.cells.len()).filter_map(|i| Some((self.cells[i]?, far(i))));
            out.extend(all.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(c, _)| (c, 1.0)));
        }
        let sum: f64 = out.iter().map(|o| o.1).sum();
        out.iter_mut().for_each(|o| o.1 /= sum);
        out
    }

    /// The field far away that these make together, by direction, in volts: divided by the distance it is the
    /// field there.
    pub fn sent(&self, drivers: &[Driver]) -> Vec<Complex> {
        let n = self.directions.len();
        let omega = TAU * self.hertz;
        let k = omega / LIGHT;
        let mut sum = vec![ZERO; n];
        for d in drivers {
            let middle = [0, 1].map(|i| (d.ends[0][i] + d.ends[1][i]) / 2.0);
            let along = [d.ends[1][0] - d.ends[0][0], d.ends[1][1] - d.ends[0][1], 0.0];
            let near = self.around(middle);
            if near.is_empty() {
                continue;
            }
            let up = if d.is_front { 1.0 } else { -1.0 };
            let side = cross([0.0, 0.0, up], along);
            for (i, (sum, wave)) in sum.iter_mut().zip(&self.directions).enumerate() {
                let mean = |of: &dyn Fn(usize) -> Complex| {
                    near.iter().fold(ZERO, |a, &(c, w)| a + scaled(of(c * n + i), w))
                };
                let phase = cis(k * dot(wave.from, [middle[0], middle[1], 0.0]));
                // Straight out of the copper, and along the track.
                let out = scaled(mean(&|c| self.charges[c]), 0.5 / FARADS) + scaled(phase, up * wave.field[2]);
                let flows = mean(&|c| scaled(self.currents[c][0], along[0]) + scaled(self.currents[c][1], along[1]));
                // The magnetic field of a wave is across its way and its electric field.
                let own = cross(wave.field, wave.from).map(|v| v / (HENRIES * LIGHT));
                let magnetic = scaled(flows, 0.5) - scaled(phase, dot(own, side));
                let one = d.charge * scaled(out, d.height / d.permittivity)
                    + d.current * scaled(magnetic, HENRIES * d.height);
                *sum += J * scaled(one, omega);
            }
        }
        sum.iter().map(|&v| scaled(v, omega * HENRIES / (4.0 * PI))).collect()
    }

    /// The strongest of all directions.
    pub fn most(&self, drivers: &[Driver]) -> f64 {
        self.sent(drivers).iter().map(|v| v.magnitude()).fold(0.0, f64::max)
    }
}

/// The same for many frequencies at once.
pub fn lit_at(body: &Body, hertz: &[f64], directions: &[Direction]) -> Vec<Lit> {
    hertz.par_iter().map(|&f| body.lit(f, directions)).collect()
}
