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

/// The copper of a board at one frequency, ready for tracks and cables.
pub struct Ground<'a> {
    pub hertz: f64,
    sheet: &'a Sheet,
    directions: &'a [Direction],
    reach: Reach,
    /// What holds a charge, by the numbers of the rectangles.
    nodes: Vec<Piece>,
    cells: Vec<Option<usize>>,
    ways: Vec<Way>,
    factors: Factors,
    /// What waves of one volt per metre do to each way, by direction.
    waves: Vec<Complex>,
}

/// What tracks do to the copper under them.
pub struct Push {
    /// By way.
    on: Vec<(usize, Complex)>,
    /// By cell: what a charge there does to the tracks.
    charges: Vec<(usize, Complex)>,
    /// What they send by themselves, by direction.
    free: Vec<Complex>,
}

/// A cable at one frequency.
pub struct Wire {
    nodes: Vec<Piece>,
    ways: Vec<Way>,
    /// The cell that it hangs on.
    cell: usize,
    /// How much of the current in each of its pieces flows in each way of the copper, with the other sign.
    in_copper: Vec<Complex>,
    /// What waves do to it, with what they do to the copper, by piece and direction.
    waves: Vec<Complex>,
}

/// Cables that can be plugged in together.
pub struct Harness {
    wires: Vec<Wire>,
    /// Where each of them begins in the matrix, and where the last one ends.
    first: Vec<usize>,
    /// The voltage along each piece that a current in each other one makes, also by way of the board.
    matrix: Vec<Complex>,
}

impl<'a> Ground<'a> {
    pub fn new(sheet: &'a Sheet, hertz: f64, directions: &'a [Direction]) -> Ground<'a> {
        let s = sheet;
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
                let own = y * s.count[0] + x;
                let Some(a) = cells[own] else { continue };
                let middle = s.middle(x, y);
                for (d, step) in [(0, 1), (1, s.count[0])] {
                    let is_last = [x, y][d] + 1 == s.count[d];
                    if is_last || !s.goes_on[own][d] {
                        continue;
                    }
                    let Some(b) = cells[own + step] else { continue };
                    let mut half = [2 * x as i32 + 1, 2 * y as i32 + 1];
                    let mut at = [middle[0], middle[1], 0.0];
                    let mut along = [0.0; 3];
                    half[d] += 1;
                    at[d] += s.cell[d] / 2.0;
                    along[d] = s.cell[d];
                    ways.push(Way { ends: [a, b], piece: Piece::Flat(half), middle: at, along });
                }
            }
        }
        let k = TAU * hertz / LIGHT;
        let reach = Reach::new(s, k);
        let matrix = voltages(&reach, TAU * hertz, (&nodes, &ways), (&nodes, &ways));
        let factors = Factors::new(ways.len(), matrix);
        let waves = lit(k, &ways, directions);
        Ground { hertz, sheet, directions, reach, nodes, cells, ways, factors, waves }
    }

    /// The cells around a point, with how much each counts.
    fn around(&self, at: [f64; 2]) -> Vec<(usize, f64)> {
        let s = self.sheet;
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
        // Over a gap, the next copper there is.
        out.extend(if out.is_empty() { self.nearest(at).map(|c| (c, 1.0)) } else { None });
        let sum: f64 = out.iter().map(|o| o.1).sum();
        out.iter_mut().for_each(|o| o.1 /= sum);
        out
    }

    fn nearest(&self, at: [f64; 2]) -> Option<usize> {
        let far = |i: usize| {
            let m = self.sheet.middle(i % self.sheet.count[0], i / self.sheet.count[0]);
            (m[0] - at[0]).hypot(m[1] - at[1])
        };
        let all = (0..self.cells.len()).filter_map(|i| Some((self.cells[i]?, far(i))));
        all.min_by(|a, b| a.1.total_cmp(&b.1)).map(|n| n.0)
    }

    pub fn push(&self, drivers: &[Driver]) -> Push {
        let omega = TAU * self.hertz;
        let k = omega / LIGHT;
        let s = self.sheet;
        // What charges and currents of each cell do to the tracks.
        let mut on = vec![[ZERO; 3]; self.nodes.len()];
        let mut free = vec![ZERO; self.directions.len()];
        for d in drivers {
            let middle = [0, 1].map(|i| (d.ends[0][i] + d.ends[1][i]) / 2.0);
            let along = [d.ends[1][0] - d.ends[0][0], d.ends[1][1] - d.ends[0][1], 0.0];
            let up = if d.is_front { 1.0 } else { -1.0 };
            let side = cross([0.0, 0.0, up], along);
            let turn = J * Complex::from(omega);
            // By the field that goes straight out of the copper, and by the one along it, across the track.
            let (electric, magnetic) =
                (turn * scaled(d.charge, d.height / d.permittivity), turn * scaled(d.current, HENRIES * d.height));
            for (cell, w) in self.around(middle) {
                // Half of all charges and currents are on each side of the copper.
                on[cell][0] += scaled(electric, 0.5 * w / FARADS);
                on[cell][1] += scaled(magnetic, 0.5 * w * along[0]);
                on[cell][2] += scaled(magnetic, 0.5 * w * along[1]);
            }
            for (to, wave) in free.iter_mut().zip(self.directions) {
                let phase = cis(k * dot(wave.from, [middle[0], middle[1], 0.0]));
                // The magnetic field of a wave is across its way and its electric field.
                let own = cross(wave.field, wave.from).map(|v| v / (HENRIES * LIGHT));
                *to += phase * (scaled(electric, up * wave.field[2]) - scaled(magnetic, dot(own, side)));
            }
        }
        let per = Complex::new(0.0, -1.0 / (omega * s.cell[0] * s.cell[1]));
        let of = |w: &Way| {
            // Each cell has half of what flows at both of its sides.
            let d = usize::from(w.along[0] == 0.0);
            let by = 0.5 / s.cell[1 - d];
            let [a, b] = w.ends;
            (on[b][0] - on[a][0]) * per + scaled(on[a][1 + d] + on[b][1 + d], by)
        };
        let ways = self.ways.iter().enumerate().map(|(i, w)| (i, of(w))).filter(|w| w.1 != ZERO).collect();
        let charges = on.iter().enumerate().filter(|c| c.1[0] != ZERO).map(|(i, c)| (i, c[0] * per)).collect();
        Push { on: ways, charges, free }
    }

    /// The field far away that each of them makes on the board without cables, by direction, in volts: divided by
    /// the distance it is the field there.
    pub fn alone(&self, pushes: &[Push]) -> Vec<Vec<Complex>> {
        let (n, m, dirs) = (self.ways.len(), pushes.len(), self.directions.len());
        // The same comes out if waves come from there, so the way with fewer questions is taken.
        let mut right = vec![ZERO; n * m];
        if m < dirs {
            for (j, p) in pushes.iter().enumerate() {
                p.on.iter().for_each(|&(i, v)| right[i * m + j] = v);
            }
            right = self.factors.solve(&right, m);
        } else {
            right = self.factors.solve(&self.waves, dirs);
        }
        let one = |(j, p): (usize, &Push)| {
            let mut out = p.free.clone();
            if m < dirs {
                for i in 0..n {
                    add(&mut out, right[i * m + j], &self.waves[i * dirs..(i + 1) * dirs]);
                }
            } else {
                p.on.iter().for_each(|&(i, v)| add(&mut out, v, &right[i * dirs..(i + 1) * dirs]));
            }
            out
        };
        pushes.iter().enumerate().map(one).collect()
    }

    pub fn wire(&self, cable: &Cable) -> Option<Wire> {
        let cell = self.nearest(cable.from)?;
        let start = self.reach.middle(&self.nodes[cell]);
        let way = minus(cable.to, start);
        let length = dot(way, way).sqrt();
        let count = (length * self.hertz / LIGHT * PIECES).max(20.0).min(length / (4.0 * cable.radius)).ceil();
        let on = |part: f64| [0, 1, 2].map(|d| start[d] + part * way[d]);
        let (mut nodes, mut ways) = (Vec::new(), Vec::new());
        for i in 1..=count as usize {
            // The charge around each point, half a step to both sides. The first place is the cell.
            let at = i as f64;
            nodes.push(Piece::Round(on((at - 0.5) / count), on(((at + 0.5) / count).min(1.0)), cable.radius));
            let (a, b) = (on((at - 1.0) / count), on(at / count));
            let piece = Piece::Round(a, b, cable.radius);
            ways.push(Way { ends: [i - 1, i], piece, middle: on((at - 0.5) / count), along: minus(b, a) });
        }
        nodes.insert(0, self.nodes[cell]);
        let omega = TAU * self.hertz;
        let across = voltages(&self.reach, omega, (&self.nodes, &self.ways), (&nodes, &ways));
        let in_copper = self.factors.solve(&across, ways.len());
        let mut waves = lit(omega / LIGHT, &ways, self.directions);
        let (n, dirs) = (ways.len(), self.directions.len());
        for (i, by) in in_copper.chunks_exact(n).enumerate() {
            for (j, &v) in by.iter().enumerate() {
                add(&mut waves[j * dirs..(j + 1) * dirs], -v, &self.waves[i * dirs..(i + 1) * dirs]);
            }
        }
        Some(Wire { nodes, ways, cell, in_copper, waves })
    }

    /// Some cables together, of which any can be plugged in.
    pub fn harness(&self, wires: Vec<Wire>) -> Harness {
        let omega = TAU * self.hertz;
        let mut first = vec![0];
        wires.iter().for_each(|w| first.push(first[first.len() - 1] + w.ways.len()));
        let n = first[wires.len()];
        let mut matrix = vec![ZERO; n * n];
        for (i, a) in wires.iter().enumerate() {
            let back = voltages(&self.reach, omega, (&a.nodes, &a.ways), (&self.nodes, &self.ways));
            for (j, b) in wires.iter().enumerate() {
                let own = voltages(&self.reach, omega, (&a.nodes, &a.ways), (&b.nodes, &b.ways));
                let columns = b.ways.len();
                for r in 0..a.ways.len() {
                    let to = (first[i] + r) * n + first[j];
                    let to = &mut matrix[to..to + columns];
                    to.copy_from_slice(&own[r * columns..(r + 1) * columns]);
                    let through = &back[r * self.ways.len()..(r + 1) * self.ways.len()];
                    for (&v, by) in through.iter().zip(b.in_copper.chunks_exact(columns)) {
                        add(to, -v, by);
                    }
                }
            }
        }
        Harness { wires, first, matrix }
    }

    /// The same as [`Ground::alone`], which it needs, with some of the cables of a harness. Each of them has a
    /// ferrite of so many ohms around it, right at the board.
    pub fn wired(
        &self,
        harness: &Harness,
        plugged: &[usize],
        ohms: f64,
        pushes: &[Push],
        alone: &[Vec<Complex>],
    ) -> Vec<Vec<Complex>> {
        let all = harness.first[harness.wires.len()];
        let own: Vec<usize> = plugged.iter().flat_map(|&w| harness.first[w]..harness.first[w + 1]).collect();
        let (n, m) = (own.len(), pushes.len());
        let mut matrix: Vec<Complex> = Vec::with_capacity(n * n);
        own.iter().for_each(|&r| matrix.extend(own.iter().map(|&c| harness.matrix[r * all + c])));
        let mut right = Vec::with_capacity(n * m);
        for &w in plugged {
            let wire = &harness.wires[w];
            let columns = wire.ways.len();
            let begins = right.len() / m.max(1);
            matrix[begins * (n + 1)] += Complex::from(ohms);
            right.resize(right.len() + columns * m, ZERO);
            for (j, p) in pushes.iter().enumerate() {
                // What flows away over the cable is missing where it begins.
                let own = p.charges.iter().find(|c| c.0 == wire.cell).map_or(ZERO, |c| -c.1);
                right[begins * m + j] += own;
                for &(i, v) in &p.on {
                    let by = &wire.in_copper[i * columns..(i + 1) * columns];
                    by.iter().enumerate().for_each(|(r, &b)| right[(begins + r) * m + j] -= v * b);
                }
            }
        }
        let amps = Factors::new(n, matrix).solve(&right, m);
        let dirs = self.directions.len();
        let one = |(j, alone): (usize, &Vec<Complex>)| {
            let mut out = alone.clone();
            let waves = plugged.iter().flat_map(|&w| harness.wires[w].waves.chunks_exact(dirs));
            waves.enumerate().for_each(|(r, waves)| add(&mut out, amps[r * m + j], waves));
            out
        };
        alone.iter().enumerate().map(one).collect()
    }

    /// The strongest field of all directions, in volts, of what [`Ground::alone`] or [`Ground::wired`] gave.
    pub fn most(&self, sent: &[Complex]) -> f64 {
        TAU * self.hertz * HENRIES / (4.0 * PI) * sent.iter().map(|v| v.magnitude()).fold(0.0, f64::max)
    }
}

/// Adds so much of one to the other.
fn add(to: &mut [Complex], by: Complex, from: &[Complex]) {
    for (v, a) in to.iter_mut().zip(from) {
        v.re += by.re * a.re - by.im * a.im;
        v.im += by.re * a.im + by.im * a.re;
    }
}

/// What waves of one volt per metre do to each way, by way and direction.
fn lit(k: f64, ways: &[Way], directions: &[Direction]) -> Vec<Complex> {
    let one = |w: &Way, d: &Direction| scaled(cis(k * dot(d.from, w.middle)), dot(d.field, w.along));
    ways.iter().flat_map(|w| directions.iter().map(move |d| one(w, d))).collect()
}

/// The voltage along each way of the first ones that a current in each way of the others makes.
fn voltages(reach: &Reach, omega: f64, first: (&[Piece], &[Way]), other: (&[Piece], &[Way])) -> Vec<Complex> {
    let n = other.0.len();
    let mut acts = Vec::with_capacity(first.0.len() * n);
    first.0.iter().for_each(|a| acts.extend(other.0.iter().map(|b| reach.between(a, b))));
    let per_charge = J * Complex::from(-1.0 / (omega * 4.0 * PI * FARADS));
    let per_current = J * Complex::from(omega * HENRIES / (4.0 * PI));
    let mut out = Vec::with_capacity(first.1.len() * other.1.len());
    for a in first.1 {
        let [from, to] = a.ends.map(|e| &acts[e * n..(e + 1) * n]);
        out.extend(other.1.iter().map(|b| {
            let [p, q] = b.ends;
            let charges = per_charge * (to[q] - to[p] - from[q] + from[p]);
            let same = dot(a.along, b.along);
            if same == 0.0 { charges } else { charges + per_current * scaled(reach.between(&a.piece, &b.piece), same) }
        }));
    }
    out
}
