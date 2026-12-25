//! Sparse linear equations, solved again and again with the same pattern.
//!
//! The first solution finds an order that keeps the factors sparse and the pivots large. Later
//! ones keep that order as long as it gives usable pivots.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

/// The numbers a matrix can hold.
pub trait Scalar:
    Copy
    + Default
    + PartialEq
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
    + AddAssign
    + SubAssign
{
    /// The magnitude, or something close to it.
    fn size(self) -> f64;
}

impl Scalar for f64 {
    fn size(self) -> f64 {
        self.abs()
    }
}

/// A complex number.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

impl Complex {
    pub const fn new(re: f64, im: f64) -> Complex {
        Complex { re, im }
    }

    /// From a magnitude and an angle in degrees.
    pub fn polar(magnitude: f64, degrees: f64) -> Complex {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Complex::new(magnitude * cos, magnitude * sin)
    }

    pub fn magnitude(self) -> f64 {
        self.re.hypot(self.im)
    }

    /// The angle in degrees.
    pub fn phase(self) -> f64 {
        self.im.atan2(self.re).to_degrees()
    }
}

impl From<f64> for Complex {
    fn from(re: f64) -> Complex {
        Complex::new(re, 0.0)
    }
}

impl Add for Complex {
    type Output = Complex;
    fn add(self, other: Complex) -> Complex {
        Complex::new(self.re + other.re, self.im + other.im)
    }
}

impl Sub for Complex {
    type Output = Complex;
    fn sub(self, other: Complex) -> Complex {
        Complex::new(self.re - other.re, self.im - other.im)
    }
}

impl Mul for Complex {
    type Output = Complex;
    fn mul(self, other: Complex) -> Complex {
        Complex::new(
            self.re * other.re - self.im * other.im,
            self.re * other.im + self.im * other.re,
        )
    }
}

impl Div for Complex {
    type Output = Complex;
    fn div(self, other: Complex) -> Complex {
        // Scaled first, so that squares do not overflow.
        let scale = 1.0 / other.size();
        let (c, d) = (other.re * scale, other.im * scale);
        let square = scale / (c * c + d * d);
        Complex::new((self.re * c + self.im * d) * square, (self.im * c - self.re * d) * square)
    }
}

impl Neg for Complex {
    type Output = Complex;
    fn neg(self) -> Complex {
        Complex::new(-self.re, -self.im)
    }
}

impl AddAssign for Complex {
    fn add_assign(&mut self, other: Complex) {
        *self = *self + other;
    }
}

impl SubAssign for Complex {
    fn sub_assign(&mut self, other: Complex) {
        *self = *self - other;
    }
}

impl Scalar for Complex {
    fn size(self) -> f64 {
        self.re.abs() + self.im.abs()
    }
}

/// The place of an entry among the values of a matrix. Place 0 is for entries of ground, which
/// nobody reads.
pub type Entry = usize;

/// Collects the entries that devices will write.
#[derive(Default)]
pub struct Entries {
    places: HashMap<(usize, usize), Entry>,
}

impl Entries {
    /// The entry at a row and a column. These count from 1; 0 is ground.
    pub fn at(&mut self, row: usize, column: usize) -> Entry {
        if row == 0 || column == 0 {
            return 0;
        }
        let next = self.places.len() + 1;
        *self.places.entry((row, column)).or_insert(next)
    }

    /// How many values the matrix has, with the one for ground.
    pub fn count(&self) -> usize {
        self.places.len() + 1
    }

    /// The entry at a row and a column, if there is one.
    pub fn find(&self, row: usize, column: usize) -> Option<Entry> {
        self.places.get(&(row, column)).copied()
    }

    /// The entries of a row with their columns.
    pub fn row(&self, row: usize) -> Vec<(usize, Entry)> {
        let mut entries: Vec<_> =
            self.places.iter().filter(|(at, _)| at.0 == row).map(|(at, e)| (at.1, *e)).collect();
        entries.sort_unstable();
        entries
    }

    /// The pattern for a number of unknowns.
    pub fn pattern(&self, size: usize) -> Pattern {
        let mut entries: Vec<(usize, usize, Entry)> =
            self.places.iter().map(|(&(row, column), &e)| (column - 1, row - 1, e)).collect();
        entries.sort_unstable();
        let mut starts = vec![0; size + 1];
        for (column, ..) in &entries {
            starts[column + 1] += 1;
        }
        for column in 0..size {
            starts[column + 1] += starts[column];
        }
        let rows = entries.iter().map(|entry| entry.1).collect();
        let places = entries.iter().map(|entry| entry.2).collect();
        Pattern { size, starts, rows, places }
    }
}

/// Which entries of a matrix are not zero, column by column.
#[derive(Clone, Debug)]
pub struct Pattern {
    size: usize,
    starts: Vec<usize>,
    rows: Vec<usize>,
    places: Vec<Entry>,
}

/// The unknown for which there is no solution, counted from 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Singular(pub usize);

/// Pivots smaller than this are taken as zero.
const TINY_PIVOT: f64 = 1e-13;
/// How large a pivot must be against the largest entry of its column, to be chosen for its place.
const GOOD_PIVOT: f64 = 1e-3;
/// How large it must stay, for the order to be kept.
const USABLE_PIVOT: f64 = 1e-7;

impl Pattern {
    fn column(&self, column: usize) -> impl Iterator<Item = (usize, Entry)> + '_ {
        let range = self.starts[column]..self.starts[column + 1];
        range.map(|at| (self.rows[at], self.places[at]))
    }

    /// Finds a row for each column such that the entries there are not zero.
    fn matching(&self) -> Result<Vec<usize>, Singular> {
        const NONE: usize = usize::MAX;
        let mut column_of = vec![NONE; self.size];
        let mut row_of = vec![NONE; self.size];
        for column in 0..self.size {
            if self.column(column).any(|(row, _)| row == column) {
                column_of[column] = column;
                row_of[column] = column;
            }
        }
        let mut seen = vec![NONE; self.size];
        for start in 0..self.size {
            if row_of[start] != NONE {
                continue;
            }
            // Searches a chain of exchanges that ends at a free row.
            let mut path = vec![(start, self.starts[start], NONE)];
            loop {
                let Some((column, next, _)) = path.last_mut() else {
                    return Err(Singular(start + 1));
                };
                if *next == self.starts[*column + 1] {
                    path.pop();
                    continue;
                }
                let row = self.rows[*next];
                *next += 1;
                if seen[row] == start {
                    continue;
                }
                seen[row] = start;
                path.last_mut().expect("the path has a column").2 = row;
                if column_of[row] == NONE {
                    for (column, _, row) in path {
                        column_of[row] = column;
                        row_of[column] = row;
                    }
                    break;
                }
                let column = column_of[row];
                path.push((column, self.starts[column], NONE));
            }
        }
        Ok(row_of)
    }

    /// An order of the columns that keeps the factors sparse: always the one that has the fewest
    /// neighbours left. `row_of` pairs rows with columns.
    fn order(&self, row_of: &[usize]) -> Vec<usize> {
        let size = self.size;
        let mut column_of = vec![0; size];
        for (column, &row) in row_of.iter().enumerate() {
            column_of[row] = column;
        }
        let mut near = vec![Vec::new(); size];
        for column in 0..size {
            for (row, _) in self.column(column) {
                let other = column_of[row];
                if other != column {
                    near[column].push(other);
                    near[other].push(column);
                }
            }
        }
        for list in &mut near {
            list.sort_unstable();
            list.dedup();
        }
        // Groups of columns that became neighbours of each other when one was taken out.
        let mut groups: Vec<Vec<usize>> = vec![Vec::new(); size];
        let mut member: Vec<Vec<usize>> = vec![Vec::new(); size];
        let mut done = vec![false; size];
        let mut absorbed = vec![false; size];
        let mut degree: Vec<usize> = near.iter().map(Vec::len).collect();
        let mut queue: BinaryHeap<_> =
            degree.iter().enumerate().map(|(column, &d)| Reverse((d, column))).collect();
        let mut mark = vec![usize::MAX; size];
        let mut outside = vec![0; size];
        let mut counted = vec![usize::MAX; size];
        let mut order = Vec::with_capacity(size);
        while let Some(Reverse((d, column))) = queue.pop() {
            if done[column] || d != degree[column] {
                continue;
            }
            done[column] = true;
            order.push(column);
            mark[column] = column;
            let mut group = Vec::new();
            let mut add = |others: &[usize]| {
                for &other in others {
                    if !done[other] && mark[other] != column {
                        mark[other] = column;
                        group.push(other);
                    }
                }
            };
            add(&near[column]);
            for &old in &member[column] {
                add(&groups[old]);
                absorbed[old] = true;
            }
            for old in std::mem::take(&mut member[column]) {
                groups[old] = Vec::new();
            }
            near[column] = Vec::new();
            for &other in &group {
                member[other].retain(|&old| !absorbed[old]);
                near[other].retain(|&n| !done[n] && mark[n] != column);
            }
            // How much each older group reaches beyond this one.
            for &other in &group {
                for &old in &member[other] {
                    if counted[old] != column {
                        counted[old] = column;
                        groups[old].retain(|&n| !done[n]);
                        outside[old] = groups[old].len();
                    }
                    outside[old] -= 1;
                }
            }
            for &other in &group {
                let beyond: usize = member[other].iter().map(|&old| outside[old]).sum();
                degree[other] = near[other].len() + group.len() - 1 + beyond;
                queue.push(Reverse((degree[other], other)));
                member[other].push(column);
            }
            groups[column] = group;
        }
        order
    }
}

/// Factors of a matrix: `P A Q = L U`.
#[derive(Clone, Debug, Default)]
pub struct Factors<T> {
    size: usize,
    /// The column of the matrix that is taken at each step, and the row its pivot is in.
    columns: Vec<usize>,
    pivots: Vec<usize>,
    /// Entries of the matrix with the step of their row, for each step.
    input: Lists<Entry>,
    lower: Lists<T>,
    upper: Lists<T>,
    diagonal: Vec<T>,
    work: Vec<T>,
}

/// Lists of numbered values, one after the other.
#[derive(Clone, Debug, Default)]
struct Lists<T> {
    starts: Vec<usize>,
    items: Vec<(u32, T)>,
}

impl<T> Lists<T> {
    fn new() -> Lists<T> {
        Lists { starts: vec![0], items: Vec::new() }
    }

    fn close(&mut self) {
        self.starts.push(self.items.len());
    }

    fn list(&self, at: usize) -> &[(u32, T)] {
        &self.items[self.starts[at]..self.starts[at + 1]]
    }

    fn range(&self, at: usize) -> std::ops::Range<usize> {
        self.starts[at]..self.starts[at + 1]
    }
}

impl<T: Scalar> Factors<T> {
    /// Factors a matrix, and chooses the order for it.
    pub fn new(pattern: &Pattern, values: &[T]) -> Result<Factors<T>, Singular> {
        let size = pattern.size;
        let row_of = pattern.matching()?;
        let columns = pattern.order(&row_of);
        const NONE: usize = usize::MAX;
        let mut step_of = vec![NONE; size];
        let mut pivots = Vec::with_capacity(size);
        let (mut lower, mut upper) = (Lists::new(), Lists::new());
        let mut diagonal = Vec::with_capacity(size);
        let mut work = vec![T::default(); size];
        let mut seen = vec![NONE; size];
        for (step, &column) in columns.iter().enumerate() {
            // The rows that this column fills, in an order in which they can be worked off.
            let mut rows = Vec::new();
            for (row, _) in pattern.column(column) {
                if seen[row] == step {
                    continue;
                }
                seen[row] = step;
                let mut path = vec![(row, 0)];
                while let Some((row, next)) = path.last_mut() {
                    let below: &[(u32, T)] = match step_of[*row] {
                        NONE => &[],
                        done => lower.list(done),
                    };
                    let Some(&(child, _)) = below.get(*next) else {
                        rows.push(*row);
                        path.pop();
                        continue;
                    };
                    *next += 1;
                    let child = child as usize;
                    if seen[child] != step {
                        seen[child] = step;
                        path.push((child, 0));
                    }
                }
            }
            for (row, place) in pattern.column(column) {
                work[row] = values[place];
            }
            let mut largest = (0.0, NONE);
            for &row in rows.iter().rev() {
                let value = work[row];
                let done = step_of[row];
                if done == NONE {
                    if value.size() > largest.0 {
                        largest = (value.size(), row);
                    }
                    continue;
                }
                work[row] = T::default();
                upper.items.push((done as u32, value));
                if value != T::default() {
                    for &(other, factor) in lower.list(done) {
                        work[other as usize] -= factor * value;
                    }
                }
            }
            // The sizes above were taken before all rows were worked off.
            for &row in &rows {
                if step_of[row] == NONE && work[row].size() > largest.0 {
                    largest = (work[row].size(), row);
                }
            }
            let own = row_of[column];
            let own_size = if step_of[own] == NONE { work[own].size() } else { 0.0 };
            let pivot = if own_size > TINY_PIVOT && own_size >= GOOD_PIVOT * largest.0 {
                own
            } else {
                largest.1
            };
            // Written this way to catch numbers that are not finite.
            if pivot == NONE || !(work[pivot].size() > 0.0 && work[pivot].size() < f64::MAX) {
                return Err(Singular(column + 1));
            }
            let value = work[pivot];
            step_of[pivot] = step;
            pivots.push(pivot);
            diagonal.push(value);
            for &row in &rows {
                if step_of[row] == NONE {
                    lower.items.push((row as u32, work[row] / value));
                }
                work[row] = T::default();
            }
            lower.close();
            upper.close();
        }
        // From now on rows are named by their steps, and worked off in ascending order.
        for item in &mut lower.items {
            item.0 = step_of[item.0 as usize] as u32;
        }
        for step in 0..size {
            let range = upper.range(step);
            upper.items[range].sort_unstable_by_key(|item| item.0);
        }
        let mut input = Lists::new();
        for &column in &columns {
            let entries = pattern.column(column);
            input.items.extend(entries.map(|(row, place)| (step_of[row] as u32, place)));
            input.close();
        }
        Ok(Factors { size, columns, pivots, input, lower, upper, diagonal, work })
    }

    /// Factors another matrix with the same pattern in the same order. Fails if that order does
    /// not suit it.
    pub fn again(&mut self, values: &[T]) -> Result<(), Singular> {
        let work = &mut self.work;
        for step in 0..self.size {
            for &(row, place) in self.input.list(step) {
                work[row as usize] = values[place];
            }
            for at in self.upper.range(step) {
                let done = self.upper.items[at].0 as usize;
                let value = std::mem::take(&mut work[done]);
                self.upper.items[at].1 = value;
                if value != T::default() {
                    for &(row, factor) in self.lower.list(done) {
                        work[row as usize] -= factor * value;
                    }
                }
            }
            let pivot = std::mem::take(&mut work[step]);
            let inverse_size = 1.0 / pivot.size();
            let mut largest = 0.0f64;
            for at in self.lower.range(step) {
                let item = &mut self.lower.items[at];
                let value = std::mem::take(&mut work[item.0 as usize]);
                largest = largest.max(value.size());
                item.1 = value / pivot;
            }
            let usable = inverse_size.is_finite() && largest * inverse_size <= 1.0 / USABLE_PIVOT;
            if !usable || !pivot.size().is_finite() {
                work.fill(T::default());
                return Err(Singular(self.columns[step] + 1));
            }
            self.diagonal[step] = pivot;
        }
        Ok(())
    }

    /// Solves the equations. `right` has the right side from place 1 on and gets the solution.
    pub fn solve(&mut self, right: &mut [T]) {
        let work = &mut self.work;
        for step in 0..self.size {
            work[step] = right[self.pivots[step] + 1];
        }
        for step in 0..self.size {
            let value = work[step];
            if value != T::default() {
                for &(row, factor) in self.lower.list(step) {
                    work[row as usize] -= factor * value;
                }
            }
        }
        for step in (0..self.size).rev() {
            let value = work[step] / self.diagonal[step];
            work[step] = value;
            if value != T::default() {
                for &(row, factor) in self.upper.list(step) {
                    work[row as usize] -= factor * value;
                }
            }
        }
        right[0] = T::default();
        for step in 0..self.size {
            right[self.columns[step] + 1] = std::mem::take(&mut work[step]);
        }
    }

    /// How many entries the factors have.
    pub fn entries(&self) -> usize {
        self.lower.items.len() + self.upper.items.len() + self.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look random but are the same each time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % sides
        }
    }

    fn check<T: Scalar + std::fmt::Debug>(size: usize, seed: u64, make: impl Fn(f64) -> T) {
        let mut dice = Dice(seed);
        let mut entries = Entries::default();
        let mut cells = Vec::new();
        // A chain of nodes with some connections across, and some rows without a diagonal.
        for at in 1..=size {
            let other = 1 + dice.roll(size);
            for (row, column) in [(at, at % size + 1), (at % size + 1, at), (at, other)] {
                cells.push((row, column));
            }
            if at % 5 != 0 {
                cells.push((at, at));
            }
        }
        for &(row, column) in &cells {
            entries.at(row, column);
        }
        let pattern = entries.pattern(size);
        let mut factors = None;
        for round in 0..3 {
            let mut values = vec![T::default(); entries.count()];
            for value in &mut values[1..] {
                *value = make(dice.roll(2000) as f64 / 100.0 - 10.0 + 1e-3);
            }
            if round == 0 {
                factors = Some(Factors::new(&pattern, &values).unwrap());
            } else if factors.as_mut().unwrap().again(&values).is_err() {
                factors = Some(Factors::new(&pattern, &values).unwrap());
            }
            let solution: Vec<T> = (0..=size).map(|at| make(at as f64 / 7.0 - 3.0)).collect();
            let mut right = vec![T::default(); size + 1];
            for column in 0..size {
                for (row, place) in pattern.column(column) {
                    right[row + 1] += values[place] * solution[column + 1];
                }
            }
            factors.as_mut().unwrap().solve(&mut right);
            for at in 1..=size {
                let error = (right[at] - solution[at]).size();
                assert!(error < 1e-6, "{size}, {seed}, {round}: {at} is off by {error}");
            }
        }
    }

    #[test]
    fn solves() {
        for seed in 1..40 {
            check(2 + seed as usize * 3, seed, |value| value);
            check(3 + seed as usize, seed, |value| Complex::new(value, 1.0 - value * 0.3));
        }
    }

    #[test]
    fn keeps_a_grid_sparse() {
        let side = 40;
        let mut entries = Entries::default();
        let node = |x: usize, y: usize| 1 + x + y * side;
        for x in 0..side {
            for y in 0..side {
                entries.at(node(x, y), node(x, y));
                for (a, b) in [(x + 1, y), (x, y + 1)] {
                    if a < side && b < side {
                        entries.at(node(x, y), node(a, b));
                        entries.at(node(a, b), node(x, y));
                    }
                }
            }
        }
        let pattern = entries.pattern(side * side);
        let mut values = vec![-1.0; entries.count()];
        for at in 1..=side * side {
            values[entries.find(at, at).unwrap()] = 4.1;
        }
        let factors = Factors::new(&pattern, &values).unwrap();
        // Without a good order it would be about 2 * 1600 * 40.
        assert!(factors.entries() < 50_000, "{}", factors.entries());
    }

    #[test]
    fn names_what_has_no_solution() {
        let mut entries = Entries::default();
        for (row, column) in [(1, 1), (1, 2), (2, 1), (2, 2), (3, 3)] {
            entries.at(row, column);
        }
        let pattern = entries.pattern(3);
        let singular = Factors::new(&pattern, &[0.0, 1.0, 2.0, 2.0, 4.0, 1.0]).unwrap_err();
        assert!(singular.0 == 1 || singular.0 == 2);
        let mut entries = Entries::default();
        entries.at(1, 1);
        entries.at(1, 2);
        assert_eq!(Factors::new(&entries.pattern(2), &[0.0, 1.0, 2.0]).unwrap_err(), Singular(2));
    }
}
