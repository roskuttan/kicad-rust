//! The electric field around tracks, seen in a cut across them. From it follow capacitance and
//! inductance, and from those everything else about a line.
//!
//! This is the boundary element method. The unknowns are the charges on the surface of the
//! copper and those that the field draws to the faces between two materials. All planes are
//! perfect mirrors, so they need no unknowns of their own.

use std::f64::consts::{FRAC_PI_2, PI};

/// Permittivity of empty space, in farads per metre.
pub const EPSILON_0: f64 = 8.854_187_812_8e-12;
/// The speed of light, in metres per second.
pub const LIGHT: f64 = 299_792_458.0;

/// A layer of one insulating material.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sheet {
    /// How much more charge it takes than empty space, such as 4.4.
    pub permittivity: f64,
    /// The loss tangent, such as 0.02: the part of the energy that turns to heat.
    pub loss: f64,
    pub height: f64,
}

/// Solder mask over the copper and beside it. It follows the shape of the copper.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Coat {
    pub permittivity: f64,
    pub loss: f64,
    pub height: f64,
}

/// The cut through one track, or through copper beside it that belongs to the ground.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Strip {
    pub left: f64,
    pub right: f64,
    pub is_ground: bool,
}

/// A cut across tracks that lie on the same layer. All lengths are in one unit, whichever it is.
#[derive(Clone, PartialEq, Debug)]
pub struct Section {
    /// Between the plane below and the tracks, from bottom to top.
    pub below: Vec<Sheet>,
    /// From the underside of the tracks up. The first sheets also fill the room beside them.
    pub above: Vec<Sheet>,
    /// Whether a plane covers `above`. Otherwise there is air.
    pub is_covered: bool,
    /// Only for tracks in the open, with nothing in `above`.
    pub coat: Option<Coat>,
    /// How thick the tracks are.
    pub copper: f64,
    /// From left to right.
    pub strips: Vec<Strip>,
}

impl Section {
    /// The same numbers for the same cut, to a picometre.
    pub(crate) fn key(&self) -> Vec<i64> {
        let whole = |v: f64| (v * 1e9).round() as i64;
        let sheets = |s: &[Sheet]| s.iter().flat_map(|s| [whole(s.permittivity), whole(s.loss), whole(s.height)]).collect::<Vec<_>>();
        let mut out = vec![self.below.len() as i64, i64::from(self.is_covered), whole(self.copper)];
        out.extend(self.coat.iter().flat_map(|c| [whole(c.permittivity), whole(c.loss), whole(c.height)]));
        // Tells the coat, the sheets and the strips apart.
        for part in [sheets(&self.below), sheets(&self.above)] {
            out.push(-1);
            out.extend(part);
        }
        out.push(-1);
        out.extend(self.strips.iter().flat_map(|s| [whole(s.left), whole(s.right), i64::from(s.is_ground)]));
        out
    }
}

/// What each metre of line has, for all tracks that are not ground: charge drawn by a voltage on
/// each, and voltage made by a change of current in each.
#[derive(Clone, PartialEq, Debug)]
pub struct PerMetre {
    /// Row by row, in farads per metre. Values beside the diagonal are negative.
    pub capacitance: Vec<Vec<f64>>,
    /// In henries per metre.
    pub inductance: Vec<Vec<f64>>,
}

/// How finely surfaces are divided. More takes more time, with its third power.
const PIECES: usize = 12;

/// A straight piece of a surface with the same charge everywhere on it.
#[derive(Clone, Copy, Debug)]
struct Piece {
    from: [f64; 2],
    to: [f64; 2],
    /// Away from the copper, or up.
    normal: [f64; 2],
    on: On,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum On {
    /// The number of the strip and the material around it.
    Copper { strip: usize, around: f64 },
    /// Between two materials.
    Face { under: f64, over: f64 },
}

impl Piece {
    fn middle(&self) -> [f64; 2] {
        [(self.from[0] + self.to[0]) / 2.0, (self.from[1] + self.to[1]) / 2.0]
    }

    fn length(&self) -> f64 {
        (self.to[0] - self.from[0]).hypot(self.to[1] - self.from[1])
    }

    /// Upside down below the plane.
    fn mirrored(&self) -> Piece {
        let down = |p: [f64; 2]| [p[0], -p[1]];
        Piece { from: down(self.from), to: down(self.to), normal: down(self.normal), on: self.on }
    }
}

/// The potential of a piece at a point and its slope, both without the factor `-1 / 2 pi e0`.
fn log_potential(piece: &Piece, at: [f64; 2]) -> (f64, [f64; 2]) {
    let length = piece.length();
    let along = [(piece.to[0] - piece.from[0]) / length, (piece.to[1] - piece.from[1]) / length];
    let across = [-along[1], along[0]];
    let d = [at[0] - piece.from[0], at[1] - piece.from[1]];
    // Seen along the piece, which goes from `a` to `b` below the point.
    let u = d[0] * along[0] + d[1] * along[1];
    let v = d[0] * across[0] + d[1] * across[1];
    let (a, b) = (-u, length - u);
    let (ra, rb) = (a * a + v * v, b * b + v * v);
    let ln = |r: f64| if r > 0.0 { r.ln() } else { 0.0 };
    // On the piece itself the angle jumps. Its mean is 0, and the caller adds the jump.
    let angle = if v.abs() < 1e-12 * length { 0.0 } else { (b / v).atan() - (a / v).atan() };
    let value = 0.5 * (b * ln(rb) - a * ln(ra)) - length + v * angle;
    let slope = [0.5 * (ln(ra) - ln(rb)), angle];
    let turned = |i: usize| slope[0] * along[i] + slope[1] * across[i];
    (value, [turned(0), turned(1)])
}

/// `ln |sinh w / w|` and the slope `coth w - 1 / w`, for the images that a second plane adds.
fn far_images(re: f64, im: f64) -> (f64, [f64; 2]) {
    let size = re * re + im * im;
    if size < 1e-4 {
        // The first terms of the series, w^2 / 6 and w / 3.
        return ((re * re - im * im) / 6.0, [re / 3.0, im / 3.0]);
    }
    let value = if re.abs() > 20.0 {
        re.abs() - 2f64.ln()
    } else {
        0.5 * (re.sinh().powi(2) + im.sin().powi(2)).ln()
    } - 0.5 * size.ln();
    let (coth_re, coth_im) = if re.abs() > 20.0 {
        (re.signum(), 0.0)
    } else {
        let down = (2.0 * re).cosh() - (2.0 * im).cos();
        ((2.0 * re).sinh() / down, -(2.0 * im).sin() / down)
    };
    (value, [coth_re - re / size, coth_im + im / size])
}

/// The potential of a piece between two planes, `height` apart. A zero height means one plane.
struct Kernel {
    height: Option<f64>,
}

impl Kernel {
    /// The potential at a point and the field there, for a charge of 1 per length on the piece, in
    /// units of `1 / (2 pi e0)`.
    fn at(&self, piece: &Piece, p: [f64; 2]) -> (f64, [f64; 2]) {
        let own = self.one(piece, p, false);
        let image = self.one(&piece.mirrored(), p, true);
        let value = image.0 - own.0;
        (value, [own.1[0] - image.1[0], own.1[1] - image.1[1]])
    }

    /// `ln |r - r'|`, or with a second plane `ln |sinh|`, summed over the piece, with its slope.
    fn one(&self, piece: &Piece, p: [f64; 2], is_image: bool) -> (f64, [f64; 2]) {
        let Some(height) = self.height else { return log_potential(piece, p) };
        let k = FRAC_PI_2 / height;
        // An image can be nearer in the upper mirror. The function repeats there.
        let up = if is_image && p[1] - piece.middle()[1] > height { 2.0 * height } else { 0.0 };
        let from = [p[0], p[1] - up];
        let length = piece.length();
        let (mut value, mut slope) = log_potential(piece, from);
        value += length * k.ln();
        // The rest is smooth, so a few points are enough.
        const AT: [f64; 3] = [-0.774_596_669_241_483_4, 0.0, 0.774_596_669_241_483_4];
        const WEIGHT: [f64; 3] = [5.0 / 18.0, 8.0 / 18.0, 5.0 / 18.0];
        let middle = piece.middle();
        for (t, weight) in AT.into_iter().zip(WEIGHT) {
            let half = [(piece.to[0] - piece.from[0]) / 2.0, (piece.to[1] - piece.from[1]) / 2.0];
            let q = [middle[0] + t * half[0], middle[1] + t * half[1]];
            let (v, s) = far_images(k * (from[0] - q[0]), k * (from[1] - q[1]));
            value += weight * length * v;
            // The slope of the real part of f is (Re f', -Im f').
            slope[0] += weight * length * k * s[0];
            slope[1] -= weight * length * k * s[1];
        }
        (value, slope)
    }
}

/// How much smaller than others the pieces at the ends are. The charge there grows beyond limits.
const CROWDING: f64 = 4.0;

fn toward_ends(t: f64) -> f64 {
    let (a, b) = (t.powf(CROWDING), (1.0 - t).powf(CROWDING));
    a / (a + b)
}

/// Divides the stretch from 0 to 1 so that pieces get smaller towards both ends.
fn graded(count: usize) -> Vec<f64> {
    (0..=count).map(|i| toward_ends(i as f64 / count as f64)).collect()
}

/// Divides a stretch that starts at a strip and leads away from all others.
fn leading_away(first: f64, reach: f64) -> Vec<f64> {
    let mut at = vec![0.0];
    let mut step = first;
    while let Some(&last) = at.last()
        && last < reach
    {
        at.push(if last + 1.5 * step > reach { reach } else { last + step });
        step *= 1.6;
    }
    at
}

impl Section {
    /// Where the underside of the tracks is.
    fn base(&self) -> f64 {
        self.below.iter().map(|s| s.height).sum()
    }

    fn height(&self) -> Option<f64> {
        let above: f64 = self.above.iter().map(|s| s.height).sum();
        self.is_covered.then(|| self.base() + above)
    }

    /// The top of the mask at a place, if there is one.
    fn mask_top(&self, x: f64) -> Option<f64> {
        let coat = self.coat?;
        let over = |s: &Strip| x > s.left - coat.height && x < s.right + coat.height;
        let copper = if self.strips.iter().any(over) { self.copper } else { 0.0 };
        Some(self.base() + copper + coat.height)
    }

    /// The material at a point that is not in copper.
    fn material(&self, [x, y]: [f64; 2]) -> f64 {
        let base = self.base();
        let (mut top, sheets) = if y < base { (0.0, &self.below) } else { (base, &self.above) };
        for s in sheets {
            top += s.height;
            if y < top {
                return s.permittivity;
            }
        }
        match (self.mask_top(x), self.coat) {
            (Some(top), Some(coat)) if y >= base && y < top => coat.permittivity,
            _ => 1.0,
        }
    }

    /// The size that decides how far the field reaches.
    fn scale(&self) -> f64 {
        let base = self.base();
        self.height().map_or(base, |h| base.min(h - base).max(h / 4.0)) + self.copper
    }

    fn smallest(&self) -> f64 {
        let width = self.strips.iter().map(|s| s.right - s.left).fold(f64::MAX, f64::min);
        let step = toward_ends(1.0 / PIECES as f64);
        width.min(4.0 * self.scale()) * step
    }

    fn pieces(&self) -> Vec<Piece> {
        let mut out = Vec::new();
        let base = self.base();
        let top = base + self.copper;
        for (i, s) in self.strips.iter().enumerate() {
            let width = s.right - s.left;
            let wide = (width / (3.0 * self.scale())).clamp(1.0, 2.0);
            let steps = graded((PIECES as f64 * wide) as usize);
            for w in steps.windows(2) {
                let x = |t: f64| s.left + width * t;
                self.copper_piece(&mut out, i, [[x(w[0]), base], [x(w[1]), base]], [0.0, -1.0]);
                self.copper_piece(&mut out, i, [[x(w[0]), top], [x(w[1]), top]], [0.0, 1.0]);
            }
            if self.copper > 0.0 {
                let tall =
                    (self.copper / self.smallest()).sqrt().clamp(3.0, PIECES as f64) as usize;
                for w in graded(tall).windows(2) {
                    let y = |t: f64| base + self.copper * t;
                    let side = |x: f64| [[x, y(w[0])], [x, y(w[1])]];
                    self.copper_piece(&mut out, i, side(s.left), [-1.0, 0.0]);
                    self.copper_piece(&mut out, i, side(s.right), [1.0, 0.0]);
                }
            }
        }
        self.faces(&mut out);
        out
    }

    fn copper_piece(
        &self,
        out: &mut Vec<Piece>,
        strip: usize,
        [from, to]: [[f64; 2]; 2],
        normal: [f64; 2],
    ) {
        let mut piece = Piece { from, to, normal, on: On::Copper { strip, around: 1.0 } };
        let around = self.material(self.beside(&piece, 1.0));
        piece.on = On::Copper { strip, around };
        out.push(piece);
    }

    /// A point just off a piece.
    fn beside(&self, piece: &Piece, way: f64) -> [f64; 2] {
        let (m, off) = (piece.middle(), way * 1e-6 * self.scale());
        [m[0] + off * piece.normal[0], m[1] + off * piece.normal[1]]
    }

    fn face_piece(&self, out: &mut Vec<Piece>, [from, to]: [[f64; 2]; 2], normal: [f64; 2]) {
        let mut piece = Piece { from, to, normal, on: On::Face { under: 1.0, over: 1.0 } };
        let under = self.material(self.beside(&piece, -1.0));
        let over = self.material(self.beside(&piece, 1.0));
        if (under - over).abs() > 1e-9 && piece.length() > 0.0 {
            piece.on = On::Face { under, over };
            out.push(piece);
        }
    }

    /// The faces between materials, as far as the field matters.
    fn faces(&self, out: &mut Vec<Piece>) {
        let (base, top) = (self.base(), self.base() + self.copper);
        let mut levels: Vec<f64> = Vec::new();
        let mut y = 0.0;
        for s in self.below.iter().chain(&self.above) {
            y += s.height;
            levels.push(y);
        }
        if self.is_covered {
            levels.pop();
        }
        if self.below.is_empty() || self.above.is_empty() {
            levels.push(base);
        }
        levels.sort_by(f64::total_cmp);
        levels.dedup_by(|a, b| (*a - *b).abs() < 1e-9 * self.scale());
        let around = self.scale();
        for y in levels {
            let near = 1e-9 * around;
            // Copper is in the way of faces at its own height.
            let cut = y > base - near && y < top + near;
            let far = if y < base { base - y } else { (y - top).max(0.0) };
            let first = if cut { self.smallest() } else { (far / 2.0).max(self.smallest()) };
            for steps in self.stretches(cut.then_some(0.0), first) {
                for w in steps.windows(2) {
                    self.face_piece(out, [[w[0], y], [w[1], y]], [0.0, 1.0]);
                }
            }
        }
        if let Some(coat) = self.coat {
            self.mask_faces(out, coat);
        }
    }

    /// Splits a level line where there is no copper. `grown` says how far to stay away from it,
    /// `None` that there is none at this level.
    fn stretches(&self, grown: Option<f64>, first: f64) -> Vec<Vec<f64>> {
        let (Some(a), Some(z)) = (self.strips.first(), self.strips.last()) else {
            return Vec::new();
        };
        let grow = grown.unwrap_or(0.0);
        let reach = if self.is_covered { 5.0 } else { 25.0 } * self.scale() + (z.right - a.left);
        let mut out = Vec::new();
        let away = leading_away(first, reach);
        out.push(away.iter().rev().map(|d| a.left - grow - d).collect());
        if grown.is_none() {
            // The field is smooth here, but not at places over the edges of the copper.
            let width = z.right - a.left;
            let count = ((width / first).ceil() as usize).clamp(4, 5 * PIECES);
            let even = (0..=count).map(|i| a.left + width * i as f64 / count as f64);
            out.push(even.collect());
        }
        for w in self.strips.windows(2).filter(|_| grown.is_some()) {
            let (from, to) = (w[0].right + grow, w[1].left - grow);
            if to > from {
                let steps = graded(PIECES).into_iter().map(|t| from + (to - from) * t);
                out.push(steps.collect());
            }
        }
        out.push(away.iter().map(|d| z.right + grow + d).collect());
        out
    }

    fn mask_faces(&self, out: &mut Vec<Piece>, coat: Coat) {
        let low = self.base() + coat.height;
        let high = low + self.copper;
        let first = self.smallest().max(coat.height / 3.0);
        for steps in self.stretches(Some(coat.height), first) {
            for w in steps.windows(2) {
                self.face_piece(out, [[w[0], low], [w[1], low]], [0.0, 1.0]);
            }
        }
        // Strips close to each other are under one bump.
        let mut bumps: Vec<[f64; 2]> = Vec::new();
        for s in &self.strips {
            let [from, to] = [s.left - coat.height, s.right + coat.height];
            match bumps.last_mut() {
                Some(b) if from <= b[1] => b[1] = to,
                _ => bumps.push([from, to]),
            }
        }
        for [from, to] in bumps {
            let count = (((to - from) / first).ceil() as usize).clamp(PIECES, 3 * PIECES);
            for w in graded(count).windows(2) {
                let x = |t: f64| from + (to - from) * t;
                self.face_piece(out, [[x(w[0]), high], [x(w[1]), high]], [0.0, 1.0]);
            }
            let tall = ((self.copper / first).ceil() as usize).clamp(3, PIECES);
            for w in graded(tall).windows(2) {
                let y = |t: f64| low + self.copper * t;
                self.face_piece(out, [[from, y(w[0])], [from, y(w[1])]], [-1.0, 0.0]);
                self.face_piece(out, [[to, y(w[0])], [to, y(w[1])]], [1.0, 0.0]);
            }
        }
    }

    /// Works out the field for a voltage on each track in turn. `None` if there is nothing to work
    /// out: no track, or tracks that overlap.
    pub fn solve(&self) -> Option<PerMetre> {
        let is_good = |s: &Strip| s.right > s.left;
        let apart = self.strips.windows(2).all(|w| w[1].left > w[0].right);
        let room = self.base() > 0.0 && self.height().is_none_or(|h| h > self.base() + self.copper);
        if !self.strips.iter().all(is_good) || !apart || !room {
            return None;
        }
        Some(PerMetre { capacitance: self.capacitance()?, inductance: self.bare_inductance()? })
    }

    pub(crate) fn capacitance(&self) -> Option<Vec<Vec<f64>>> {
        self.charges(&self.pieces())
    }

    /// Magnetic fields do not notice the materials, and in empty space waves go at the speed of
    /// light, so L C0 = 1 / c^2.
    pub(crate) fn bare_inductance(&self) -> Option<Vec<Vec<f64>>> {
        let mut inductance = inverse(self.charges(&self.bare_pieces())?)?;
        inductance.iter_mut().flatten().for_each(|v| *v /= LIGHT * LIGHT);
        Some(inductance)
    }

    /// The surface of the copper alone, in empty space.
    fn bare_pieces(&self) -> Vec<Piece> {
        let copper = self.pieces().into_iter().filter_map(|p| match p.on {
            On::Copper { strip, .. } => Some(Piece { on: On::Copper { strip, around: 1.0 }, ..p }),
            On::Face { .. } => None,
        });
        copper.collect()
    }

    /// The charge on each track for one volt on each in turn.
    fn charges(&self, pieces: &[Piece]) -> Option<Vec<Vec<f64>>> {
        let kernel = Kernel { height: self.height() };
        let signals: Vec<usize> =
            (0..self.strips.len()).filter(|&i| !self.strips[i].is_ground).collect();
        let n = pieces.len();
        let mut rows = vec![0.0; n * n];
        // Copper has the wanted potential all around. On top the same is said in another way, with
        // no field inside, because the potential there is nearly that of the underside, which
        // would leave open how the charge is shared between the two.
        for (row, p) in rows.chunks_exact_mut(n).zip(pieces) {
            let at = p.middle();
            for (value, q) in row.iter_mut().zip(pieces) {
                let (potential, field) = kernel.at(q, at);
                let through = || field[0] * p.normal[0] + field[1] * p.normal[1];
                let own = if std::ptr::eq(p, q) { PI } else { 0.0 };
                *value = match p.on {
                    On::Copper { .. } if p.normal[1] > 0.0 => through() - own,
                    On::Copper { .. } => potential,
                    On::Face { under, over } => (over - under) * through() + (over + under) * own,
                };
            }
        }
        let mut wanted = vec![0.0; n * signals.len()];
        for (i, p) in pieces.iter().enumerate() {
            if let On::Copper { strip, .. } = p.on
                && p.normal[1] <= 0.0
                && let Some(k) = signals.iter().position(|&s| s == strip)
            {
                wanted[i * signals.len() + k] = 1.0;
            }
        }
        solve(&mut rows, &mut wanted, n, signals.len())?;
        let mut out = vec![vec![0.0; signals.len()]; signals.len()];
        for (p, charge) in pieces.iter().zip(wanted.chunks_exact(signals.len())) {
            if let On::Copper { strip, around } = p.on
                && let Some(k) = signals.iter().position(|&s| s == strip)
            {
                for (to, c) in out[k].iter_mut().zip(charge) {
                    *to += 2.0 * PI * EPSILON_0 * around * c * p.length();
                }
            }
        }
        // Both halves should be the same. What is left of a difference is error.
        for i in 0..out.len() {
            for j in 0..i {
                let mean = (out[i][j] + out[j][i]) / 2.0;
                (out[i][j], out[j][i]) = (mean, mean);
            }
        }
        Some(out)
    }
}

/// Solves `a x = b` for several `b` at once, leaving `x` in `b`. Rows are swapped as needed.
fn solve(a: &mut [f64], b: &mut [f64], n: usize, m: usize) -> Option<()> {
    for k in 0..n {
        let pivot = (k..n).max_by(|&i, &j| a[i * n + k].abs().total_cmp(&a[j * n + k].abs()))?;
        if a[pivot * n + k].abs() < 1e-300 {
            return None;
        }
        if pivot != k {
            (0..n).for_each(|j| a.swap(k * n + j, pivot * n + j));
            (0..m).for_each(|j| b.swap(k * m + j, pivot * m + j));
        }
        let (above, below) = a.split_at_mut((k + 1) * n);
        let row = &above[k * n..];
        let (b_above, b_below) = b.split_at_mut((k + 1) * m);
        let b_row = &b_above[k * m..];
        for (line, line_b) in below.chunks_exact_mut(n).zip(b_below.chunks_exact_mut(m)) {
            let factor = line[k] / row[k];
            if factor != 0.0 {
                line[k + 1..].iter_mut().zip(&row[k + 1..n]).for_each(|(x, y)| *x -= factor * y);
                line_b.iter_mut().zip(b_row).for_each(|(x, y)| *x -= factor * y);
            }
        }
    }
    for k in (0..n).rev() {
        for j in 0..m {
            let known: f64 = (k + 1..n).map(|i| a[k * n + i] * b[i * m + j]).sum();
            b[k * m + j] = (b[k * m + j] - known) / a[k * n + k];
        }
    }
    Some(())
}

fn inverse(a: Vec<Vec<f64>>) -> Option<Vec<Vec<f64>>> {
    let n = a.len();
    if n == 0 {
        return None;
    }
    let mut b: Vec<f64> = (0..n * n).map(|i| if i % (n + 1) == 0 { 1.0 } else { 0.0 }).collect();
    solve(&mut a.concat(), &mut b, n, n)?;
    Some(b.chunks_exact(n).map(<[f64]>::to_vec).collect())
}
