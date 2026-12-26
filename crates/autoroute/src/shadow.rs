//! Where slots make a wide gap needless, for all points of a grid near something.

use crate::cuts::Cuts;
use crate::grid::Grid;
use crate::task::Thing;
use ecad_geom::{Nm, Rect, Vec2};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Is {
    /// Close enough along the surface.
    Near,
    /// Only close in a straight line.
    Behind,
    /// So close to a slot or to the limit that the exact place matters.
    Unsure,
}

pub struct Shadow {
    first: [usize; 2],
    columns: usize,
    is: Vec<Is>,
}

/// Points of the grid are moved by less than this, in steps.
const MOVED: f64 = 0.75;

struct Look<'a, F> {
    grid: &'a Grid,
    cuts: &'a Cuts,
    need: f64,
    is_near: F,
    end: [usize; 2],
}

impl Shadow {
    /// `is_near` says whether a place is closer than a distance along the surface.
    pub fn new(grid: &Grid, cuts: &Cuts, bounds: &Rect, need: f64, is_near: impl Fn(Vec2, f64) -> bool) -> Shadow {
        /// Whole squares are looked at first, then quarters of them.
        const LARGEST: usize = 32;
        let [x0, y0, x1, y1] = grid.around(bounds, need + 2.0 * grid.step);
        let columns = x1 - x0;
        let mut out = Shadow { first: [x0, y0], columns, is: vec![Is::Unsure; columns * (y1 - y0)] };
        let look = Look { grid, cuts, need, is_near, end: [x1, y1] };
        for y in (y0..y1).step_by(LARGEST) {
            for x in (x0..x1).step_by(LARGEST) {
                out.look_at(&look, [x, y], LARGEST);
            }
        }
        out
    }

    fn look_at<F: Fn(Vec2, f64) -> bool>(&mut self, look: &Look<'_, F>, [x, y]: [usize; 2], size: usize) {
        if x >= look.end[0] || y >= look.end[1] {
            return;
        }
        let step = look.grid.step;
        let half = (size - 1) as f64 / 2.0;
        let middle = look.grid.corner + Vec2::new(x as f64 + half, y as f64 + half).scaled(step);
        let bounds = Rect::of([middle.round()]).grown(((half + MOVED) * step) as Nm + 1);
        // Without a slot in it, no two places in it are further apart than in a straight line.
        if !look.cuts.has_wall(&bounds) {
            let round = (half * std::f64::consts::SQRT_2 + MOVED) * step;
            let is = if (look.is_near)(middle, look.need - round) {
                Is::Near
            } else if !(look.is_near)(middle, look.need + round) {
                Is::Behind
            } else {
                Is::Unsure
            };
            if is != Is::Unsure {
                for row in y..(y + size).min(look.end[1]) {
                    let start = (row - self.first[1]) * self.columns;
                    let [from, to] = [x, (x + size).min(look.end[0])].map(|x| start + x - self.first[0]);
                    self.is[from..to].fill(is);
                }
                return;
            }
        }
        if size > 1 {
            let half = size / 2;
            for (dx, dy) in [(0, 0), (half, 0), (0, half), (half, half)] {
                self.look_at(look, [x + dx, y + dy], half);
            }
        }
    }

    pub fn at(&self, x: usize, y: usize) -> Is {
        let place = |v: usize, first: usize| v.checked_sub(first);
        let at = place(x, self.first[0]).filter(|&x| x < self.columns).zip(place(y, self.first[1]));
        // Nothing asks about what is further away.
        at.and_then(|(x, y)| self.is.get(y * self.columns + x)).copied().unwrap_or(Is::Unsure)
    }

    /// Whether the slots are why something at a point of the grid, moved to `p`, is so near to a thing.
    pub fn hides(&self, thing: &Thing, [x, y]: [usize; 2], p: Vec2, need: f64) -> bool {
        match self.at(x, y) {
            Is::Near => false,
            Is::Behind => true,
            Is::Unsure => thing.is_behind_slot(p, p, 0.0, need, 0.0),
        }
    }
}

/// The shadows of things, each worked out once.
pub struct Shadows<'a> {
    pub grid: &'a Grid,
    /// By the address of the shape.
    known: Mutex<HashMap<(usize, u64), Arc<Shadow>>>,
}

impl<'a> Shadows<'a> {
    pub fn new(grid: &'a Grid) -> Shadows<'a> {
        Shadows { grid, known: Mutex::default() }
    }

    /// None if no slot brings anything closer than `need`.
    pub fn of(&self, thing: &Thing, need: f64, air: f64) -> Option<Arc<Shadow>> {
        let around = thing.around.as_ref().filter(|a| air < need && a.cuts.has_wall(&thing.solid.bounds.grown(need as Nm + 1)))?;
        let key = (Arc::as_ptr(&thing.solid) as usize, need.to_bits());
        if let Some(known) = self.known.lock().unwrap().get(&key) {
            return Some(known.clone());
        }
        let is_near = |p: Vec2, need: f64| around.cuts.is_near(p, p, &thing.solid, &around.corners, need);
        let new = Arc::new(Shadow::new(self.grid, &around.cuts, &thing.solid.bounds, need, is_near));
        self.known.lock().unwrap().insert(key, new.clone());
        Some(new)
    }
}
