//! Flat coils that are small against the wave, such as those for NFC.
//!
//! Each straight piece of track is cut into strips side by side, and the current finds its own way among
//! them. Copper nearby carries whirls of current, one around each crossing of a grid. What one strip
//! induces in another is Neumann's integral, which has a formula for parallel strips.

use crate::area::{Area, inside, is_within};
use ecad_sim::Complex;
use rayon::prelude::*;
use std::f64::consts::PI;

/// A straight piece of the coil. The current goes from one bar to the next. All in millimetres.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar {
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub height: f64,
    pub width: f64,
}

/// Other copper at one height.
#[derive(Clone, Debug)]
pub struct Near {
    pub height: f64,
    pub areas: Vec<Area>,
}

#[derive(Clone, Debug, Default)]
pub struct Coil {
    pub bars: Vec<Bar>,
    /// Of the copper, in millimetres.
    pub thickness: f64,
    pub near: Vec<Near>,
}

/// Of the magnetic field in air, divided by 4 pi, in henries a millimetre.
const FIELD: f64 = 1e-10;
/// Of copper, in ohms times millimetres.
const RESISTANCE: f64 = 1.72e-5;
/// Strips side by side in each track. They are narrower at its edges, where the current crowds.
const STRIPS: usize = 6;
/// Whirls in the other copper, at most about so many.
const WHIRLS: f64 = 1500.0;

#[derive(Clone, Copy)]
struct Strip {
    from: [f64; 3],
    along: [f64; 2],
    length: f64,
    width: f64,
}

impl Strip {
    fn at(&self, s: f64) -> [f64; 3] {
        [self.from[0] + s * self.along[0], self.from[1] + s * self.along[1], self.from[2]]
    }
}

/// Twice integrated, one through the distance of two points on parallel lines.
fn along(z: f64, apart: f64) -> f64 {
    z * (z / apart).asinh() - z.hypot(apart)
}

/// Two parallel lines. The second begins `ahead` of the first.
fn parallel(first: f64, second: f64, ahead: f64, apart: f64) -> f64 {
    let g = |z| along(z, apart);
    g(ahead + second) - g(ahead) - g(ahead + second - first) + g(ahead - first)
}

/// The mean distance of all points of two strips in one plane, in the sense of logarithms.
fn mean_distance(apart: f64, first: f64, second: f64) -> f64 {
    let h = |u: f64| if u.abs() < 1e-12 { 0.0 } else { 0.5 * u * u * u.abs().ln() - 0.75 * u * u };
    let (sum, less) = (0.5 * (first + second), 0.5 * (first - second));
    let all = h(apart + sum) - h(apart + less) - h(apart - less) + h(apart - sum);
    (all / (first * second)).exp()
}

const GAUSS: [[f64; 2]; 4] = [
    [0.069_431_844_202_973_7, 0.173_927_422_568_727],
    [0.330_009_478_207_572, 0.326_072_577_431_273],
    [0.669_990_521_792_428, 0.326_072_577_431_273],
    [0.930_568_155_797_026, 0.173_927_422_568_727],
];

/// What a line does at a point: one through the distance, summed along it.
fn seen_from(line: &Strip, p: [f64; 3]) -> f64 {
    let end = line.at(line.length);
    let far = |q: [f64; 3]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
    let sum = far(line.from) + far(end);
    let near = (sum - line.length).max(1e-6 * line.length + 1e-9);
    ((sum + line.length) / near).ln()
}

/// How much of a current in one strip comes to the other, in henries.
fn mutual(a: &Strip, b: &Strip, thickness: f64) -> f64 {
    let cos = a.along[0] * b.along[0] + a.along[1] * b.along[1];
    if cos.abs() < 1e-9 {
        return 0.0;
    }
    let way = [b.from[0] - a.from[0], b.from[1] - a.from[1]];
    if cos.abs() > 1.0 - 1e-9 {
        let ahead = way[0] * a.along[0] + way[1] * a.along[1];
        let aside = (way[0] * a.along[1] - way[1] * a.along[0]).abs();
        let up = b.from[2] - a.from[2];
        let ahead = if cos > 0.0 { ahead } else { ahead - b.length };
        let apart = if aside < 1e-6 && (a.width - b.width).abs() < 1e-9 && up == 0.0 {
            0.2235 * (a.width + thickness)
        } else {
            mean_distance(aside, a.width, b.width).hypot(up)
        };
        return FIELD * cos.signum() * parallel(a.length, b.length, ahead, apart);
    }
    // In halves towards both ends, as they may meet there.
    let cuts = [0.0, 0.1, 0.5, 0.9, 1.0];
    let sum: f64 = cuts
        .windows(2)
        .flat_map(|c| GAUSS.map(|[x, w]| [c[0] + x * (c[1] - c[0]), w * (c[1] - c[0])]))
        .map(|[x, w]| w * seen_from(a, b.at(x * b.length)))
        .sum();
    FIELD * cos * sum * b.length
}

/// The other copper as a grid. A whirl goes around each crossing of its lines.
struct Whirls {
    step: f64,
    from: [f64; 2],
    count: [usize; 2],
    /// The unknown of each crossing, and which height it has.
    owner: Vec<Option<(usize, usize)>>,
    unknowns: usize,
    heights: Vec<f64>,
}

impl Whirls {
    fn new(near: &[Near], region: [[f64; 2]; 2], coil: f64) -> Option<Whirls> {
        let size = [0, 1].map(|d| region[1][d] - region[0][d]);
        let step = (size[0] * size[1] / WHIRLS).sqrt();
        let count = size.map(|s| (s / step).ceil() as usize + 2);
        let mut near: Vec<&Near> = near.iter().collect();
        near.sort_by(|a, b| (a.height - coil).abs().total_cmp(&(b.height - coil).abs()));
        let all: Vec<Area> = near.iter().flat_map(|n| n.areas.iter().cloned()).collect();
        // Middles of the cells. The crossing (i, j) lies between the cells (i, j) and (i + 1, j + 1).
        let middle = |d: usize, i: usize| region[0][d] + (i as f64 - 0.5) * step;
        let [nx, ny] = count;
        let rows: Vec<_> = (0..=ny).map(|j| inside(&all, 0, middle(1, j))).collect();
        let columns: Vec<_> = (0..=nx).map(|i| inside(&all, 1, middle(0, i))).collect();
        let is_joined = |i: usize, j: usize, d: usize| {
            let line = if d == 0 { &rows[j] } else { &columns[i] };
            let k = if d == 0 { i } else { j };
            is_within(line, middle(d, k), middle(d, k + 1))
        };
        // The current between two crossings goes over the copper between two cells. Where there is none, both
        // whirls are the same.
        let mut root: Vec<usize> = (0..=nx * ny).collect();
        fn top(root: &mut [usize], mut i: usize) -> usize {
            while root[i] != i {
                root[i] = root[root[i]];
                i = root[i];
            }
            i
        }
        let outside = nx * ny;
        let at = |i: usize, j: usize| j * nx + i;
        let mut join = |a: usize, b: usize| {
            let (a, b) = (top(&mut root, a), top(&mut root, b));
            root[a.min(b)] = a.max(b);
        };
        for j in 0..ny {
            for i in 0..nx {
                if i + 1 < nx && !is_joined(i + 1, j, 1) {
                    join(at(i, j), at(i + 1, j));
                }
                if j + 1 < ny && !is_joined(i, j + 1, 0) {
                    join(at(i, j), at(i, j + 1));
                }
                if i == 0 || j == 0 || i + 1 == nx || j + 1 == ny {
                    join(at(i, j), outside);
                }
            }
        }
        let mut number = vec![None; nx * ny + 1];
        let mut unknowns = 0;
        let mut owner = vec![None; nx * ny];
        for j in 0..ny {
            for i in 0..nx {
                let r = top(&mut root, at(i, j));
                if r == outside {
                    continue;
                }
                let n = *number[r].get_or_insert_with(|| {
                    unknowns += 1;
                    unknowns - 1
                });
                let p = [0, 1].map(|d| region[0][d] + [i, j][d] as f64 * step);
                let height = near.iter().position(|n| n.areas.iter().any(|a| a.holds(p[0], p[1])));
                owner[at(i, j)] = Some((n, height.unwrap_or(0)));
            }
        }
        let heights = near.iter().map(|n| n.height).collect();
        (unknowns > 0).then_some(Whirls { step, from: region[0], count, owner, unknowns, heights })
    }

    /// The four sides of a whirl.
    fn sides(&self, i: usize, j: usize, height: f64) -> [Strip; 4] {
        let h = self.step;
        let [x, y] = [0, 1].map(|d| self.from[d] + [i, j][d] as f64 * h);
        let (a, b) = (0.5 * h, height);
        let strip = |x: f64, y: f64, along: [f64; 2]| Strip { from: [x, y, b], along, length: h, width: h };
        [
            strip(x - a, y - a, [1.0, 0.0]),
            strip(x + a, y - a, [0.0, 1.0]),
            strip(x + a, y + a, [-1.0, 0.0]),
            strip(x - a, y + a, [0.0, -1.0]),
        ]
    }

    /// What two whirls do to each other, by how far they are apart: for each pair of heights a table.
    fn tables(&self, thickness: f64) -> Vec<Vec<f64>> {
        let ([nx, ny], n) = (self.count, self.heights.len());
        let wide = nx.max(ny) + 1;
        let h = self.step;
        (0..n * n)
            .map(|k| {
                let up = (self.heights[k / n] - self.heights[k % n]).abs();
                let side = |ahead: usize, aside: usize| {
                    let apart = if ahead == 0 && aside == 0 && up == 0.0 {
                        0.2235 * (h + thickness)
                    } else if up == 0.0 {
                        mean_distance(aside as f64 * h, h, h)
                    } else {
                        // Strips above each other: the mean over their width.
                        let at = |i: usize| (i as f64 + 0.5) / 8.0 - 0.5;
                        let all = (0..64).map(|i| (aside as f64 * h + (at(i / 8) - at(i % 8)) * h).hypot(up).ln());
                        (all.sum::<f64>() / 64.0).exp()
                    };
                    FIELD * parallel(h, h, ahead as f64 * h, apart)
                };
                let one: Vec<f64> = (0..wide * wide).map(|k| side(k / wide, k % wide)).collect();
                let one = |i: usize, j: usize| one[i * wide + j];
                let beside = |ahead: usize, aside: usize| {
                    2.0 * one(ahead, aside) - one(ahead, aside + 1) - one(ahead, aside.abs_diff(1))
                };
                (0..nx * ny).map(|k| beside(k % nx, k / nx) + beside(k / nx, k % nx)).collect()
            })
            .collect()
    }
}

/// How the current goes in copper this thick: ohms for a square of it, both faces used.
fn sheet(hertz: f64, thickness: f64) -> f64 {
    let deep = (RESISTANCE * 1e-3 / (PI * hertz * 4e-7 * PI)).sqrt() * 1e3;
    let x = thickness / deep;
    // The real part of (1 + j) coth((1 + j) x / 2) / 2, divided by the depth.
    let real = if x < 1e-3 { 1.0 / x } else { 0.5 * (x.sinh() + x.sin()) / (x.cosh() - x.cos()) };
    RESISTANCE / deep * if x > 50.0 { 0.5 } else { real }
}

impl Coil {
    pub fn length(&self) -> f64 {
        self.bars.iter().map(|b| (b.to[0] - b.from[0]).hypot(b.to[1] - b.from[1])).sum()
    }

    /// Ohms between its two ends: the losses, and what the field does.
    pub fn impedance(&self, hertz: f64) -> Complex {
        let strips: Vec<Strip> = self.bars.iter().flat_map(cut).collect();
        if strips.is_empty() {
            return Complex::from(0.0);
        }
        let turn = 2.0 * PI * hertz;
        let ohms = sheet(hertz, self.thickness);
        // A current through all bars, spread evenly, and next to it currents that go over from one strip of a bar
        // to the next.
        let share = |k: usize| strips[k].width / self.bars[k / STRIPS].width;
        let wide = |k: usize| self.bars[k / STRIPS].width;
        let field = |a: usize, b: usize| {
            let (x, y) = (&strips[a / STRIPS * STRIPS], &strips[b / STRIPS * STRIPS]);
            let far = (x.from[0] - y.from[0]).hypot(x.from[1] - y.from[1]) - x.length - y.length;
            if far > 3.0 * (wide(a) + wide(b)) { None } else { Some(mutual(&strips[a], &strips[b], self.thickness)) }
        };
        let n = strips.len();
        let middle: Vec<Strip> = self.bars.iter().filter_map(line).collect();
        let rows: Vec<Vec<f64>> = (0..n)
            .into_par_iter()
            .map(|a| {
                let mut row = vec![0.0; n];
                for bar in 0..n / STRIPS {
                    let at = bar * STRIPS;
                    match field(a, at) {
                        Some(_) => (at..at + STRIPS).for_each(|b| row[b] = field(a, b).unwrap_or_default()),
                        None => row[at..at + STRIPS].fill(mutual(&middle[a / STRIPS], &middle[bar], self.thickness)),
                    }
                }
                row
            })
            .collect();
        let near = self.near.iter().any(|n| !n.areas.is_empty()).then(|| self.whirls()).flatten();
        let steps = n / STRIPS * (STRIPS - 1);
        let whirls = near.as_ref().map_or(0, |w| w.unknowns);
        let size = steps + whirls;
        // The first strip of each step.
        let first = |s: usize| s / (STRIPS - 1) * STRIPS + s % (STRIPS - 1);
        let loss = |a: usize| ohms * strips[a].length / strips[a].width;
        // To all strips together.
        let all: Vec<f64> = rows.iter().map(|r| r.iter().enumerate().map(|(b, v)| v * share(b)).sum()).collect();
        let mut matrix = vec![Complex::from(0.0); size * size];
        let mut right = vec![Complex::from(0.0); size];
        matrix.par_chunks_mut(size.max(1)).take(steps).enumerate().for_each(|(s, row)| {
            let a = first(s);
            for (t, v) in row[..steps].iter_mut().enumerate() {
                let b = first(t);
                let field = rows[a][b] - rows[a + 1][b] - rows[a][b + 1] + rows[a + 1][b + 1];
                let is = |x: usize, y: usize| if x == y { loss(x) } else { 0.0 };
                *v = Complex::new(is(a, b) - is(a + 1, b) - is(a, b + 1) + is(a + 1, b + 1), turn * field);
            }
        });
        for (s, v) in right[..steps].iter_mut().enumerate() {
            let a = first(s);
            let lost = loss(a) * share(a) - loss(a + 1) * share(a + 1);
            *v = Complex::new(-lost, -turn * (all[a] - all[a + 1]));
        }
        if let Some(w) = &near {
            self.add_whirls(w, &strips, &share, [steps, size], turn, ohms, &mut matrix, &mut right);
        }
        let own: f64 = (0..n).map(|a| loss(a) * share(a).powi(2)).sum();
        let alone = Complex::new(own, turn * all.iter().enumerate().map(|(a, v)| v * share(a)).sum::<f64>());
        let wanted = right.clone();
        solve(&mut matrix, &mut right);
        wanted.iter().zip(&right).fold(alone, |sum, (&w, &x)| sum - w * x)
    }

    fn whirls(&self) -> Option<Whirls> {
        let ends = || self.bars.iter().flat_map(|b| [b.from, b.to]);
        let of = |d: usize, f: fn(f64, f64) -> f64, start: f64| ends().map(|p| p[d]).fold(start, f);
        let from = [0, 1].map(|d| of(d, f64::min, f64::MAX));
        let to = [0, 1].map(|d| of(d, f64::max, f64::MIN));
        let more = 0.4 * (to[0] - from[0]).max(to[1] - from[1]);
        let height = self.bars.iter().map(|b| b.height).sum::<f64>() / self.bars.len() as f64;
        Whirls::new(&self.near, [from.map(|v| v - more), to.map(|v| v + more)], height)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_whirls(
        &self,
        w: &Whirls,
        strips: &[Strip],
        share: &dyn Fn(usize) -> f64,
        [steps, size]: [usize; 2],
        turn: f64,
        ohms: f64,
        matrix: &mut [Complex],
        right: &mut [Complex],
    ) {
        let nx = w.count[0];
        let tables = w.tables(self.thickness);
        let taken: Vec<(usize, usize, usize, usize)> =
            w.owner.iter().enumerate().filter_map(|(k, o)| o.map(|(u, h)| (k % nx, k / nx, u, h))).collect();
        let mut of: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); w.unknowns];
        taken.iter().for_each(|&(i, j, u, h)| of[u].push((i, j, h)));
        // From each strip to each whirl.
        let to_strips: Vec<Vec<f64>> = of
            .par_iter()
            .map(|all| {
                let mut row = vec![0.0; strips.len()];
                for &(i, j, h) in all {
                    for side in w.sides(i, j, w.heights[h]) {
                        for (v, s) in row.iter_mut().zip(strips) {
                            let cos = side.along[0] * s.along[0] + side.along[1] * s.along[1];
                            if cos.abs() > 1e-9 {
                                let sum: f64 = GAUSS.iter().map(|[x, g]| g * seen_from(s, side.at(x * side.length))).sum();
                                *v += FIELD * cos * sum * side.length;
                            }
                        }
                    }
                }
                row
            })
            .collect();
        let (upper, lower) = matrix.split_at_mut(steps * size);
        lower.par_chunks_mut(size).enumerate().for_each(|(u, row)| {
            for (s, v) in row[..steps].iter_mut().enumerate() {
                let a = s / (STRIPS - 1) * STRIPS + s % (STRIPS - 1);
                *v = Complex::new(0.0, turn * (to_strips[u][a] - to_strips[u][a + 1]));
            }
            for &(i, j, h) in &of[u] {
                for &(k, l, v, g) in &taken {
                    let (x, y) = (i.abs_diff(k), j.abs_diff(l));
                    // Two whirls beside each other share a side, and the losses in it.
                    let lost = match x + y {
                        0 => 4.0 * ohms,
                        1 => -ohms,
                        _ => 0.0,
                    };
                    row[steps + v] += Complex::new(lost, turn * tables[h * w.heights.len() + g][y * nx + x]);
                }
            }
        });
        for (s, row) in upper.chunks_exact_mut(size).enumerate() {
            for u in 0..w.unknowns {
                row[steps + u] = lower[u * size + s];
            }
        }
        for (u, v) in right[steps..].iter_mut().enumerate() {
            let sum: f64 = to_strips[u].iter().enumerate().map(|(a, m)| m * share(a)).sum();
            *v = Complex::new(0.0, -turn * sum);
        }
    }
}

fn line(bar: &Bar) -> Option<Strip> {
    let way = [bar.to[0] - bar.from[0], bar.to[1] - bar.from[1]];
    let length = way[0].hypot(way[1]);
    let along = way.map(|v| v / length);
    (length > 0.0).then_some(Strip { from: [bar.from[0], bar.from[1], bar.height], along, length, width: bar.width })
}

fn cut(bar: &Bar) -> Vec<Strip> {
    let Some(whole) = line(bar) else { return vec![] };
    let edge = |k: usize| -0.5 * bar.width * (PI * k as f64 / STRIPS as f64).cos();
    (0..STRIPS)
        .map(|k| {
            let (a, b) = (edge(k), edge(k + 1));
            let aside = 0.5 * (a + b);
            let from = [whole.from[0] - aside * whole.along[1], whole.from[1] + aside * whole.along[0], bar.height];
            Strip { from, width: b - a, ..whole }
        })
        .collect()
}

/// Solves a symmetric system whose losses are positive, so no rows have to change places.
fn solve(matrix: &mut [Complex], right: &mut [Complex]) {
    let n = right.len();
    const BLOCK: usize = 32;
    let less = |row: &mut [Complex], by: Complex, other: &[Complex]| {
        for (v, o) in row.iter_mut().zip(other) {
            *v = Complex::new(v.re - (by.re * o.re - by.im * o.im), v.im - (by.re * o.im + by.im * o.re));
        }
    };
    for k in (0..n).step_by(BLOCK) {
        let end = (k + BLOCK).min(n);
        let (done, open) = matrix.split_at_mut(end * n);
        for i in k + 1..end {
            let (above, row) = done.split_at_mut(i * n);
            for p in k..i {
                let pivot = &above[p * n..(p + 1) * n];
                let by = row[p] / pivot[p];
                less(&mut row[p + 1..n], by, &pivot[p + 1..]);
                row[p] = by;
            }
        }
        open.par_chunks_mut(n).for_each(|row| {
            for p in k..end {
                let pivot = &done[p * n..(p + 1) * n];
                let by = row[p] / pivot[p];
                less(&mut row[p + 1..], by, &pivot[p + 1..]);
                row[p] = by;
            }
        });
    }
    for i in 0..n {
        let sum = (0..i).fold(right[i], |s, p| s - matrix[i * n + p] * right[p]);
        right[i] = sum;
    }
    for i in (0..n).rev() {
        let sum = (i + 1..n).fold(right[i], |s, p| s - matrix[i * n + p] * right[p]);
        right[i] = sum / matrix[i * n + i];
    }
}
