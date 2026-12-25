//! Guesses from the way of the mouse whether a track should start straight or diagonal.

use crate::chain::Chain;
use crate::dir::{CornerMode, Dir, Turn};
use crate::seg::{distance, seg};
use ecad_geom::{Nm, Pt};

#[derive(Clone, Debug, Default)]
pub struct Trail {
    path: Chain,
    /// The width of the track being routed.
    tolerance: Nm,
    dir: Dir,
    /// The direction of the track that this one goes on from.
    last_side: Dir,
    /// The guess stays as it is, because the mouse is far away.
    is_fixed: bool,
    is_chosen: bool,
    ignores_mouse: bool,
}

impl Trail {
    pub fn clear(&mut self) {
        self.is_fixed = false;
        self.is_chosen = false;
        self.path.clear();
    }

    pub fn set_tolerance(&mut self, tolerance: Nm) {
        self.tolerance = tolerance;
    }

    pub fn set_dirs(&mut self, dir: Dir, last_side: Dir) {
        self.dir = dir;
        self.last_side = last_side;
    }

    pub fn ignore_mouse(&mut self, ignore: bool) {
        self.ignores_mouse = ignore;
    }

    /// Whether the user has chosen the direction.
    pub fn is_chosen(&self) -> bool {
        self.is_chosen
    }

    pub fn flip(&mut self) {
        self.dir = self.dir.right();
        self.is_fixed = true;
        self.is_chosen = true;
    }

    pub fn add(&mut self, p: Pt) {
        let sides = self.path.sides();
        if sides > 2 {
            // Where the mouse comes back to its trail, the loop is left out.
            let new = seg(self.path.last(), p);
            let limit = self.tolerance as i64 * self.tolerance as i64;
            let met = (0..sides - 2).find(|&i| self.path.side(i).distance_sq(&new) <= limit);
            if let Some(i) = met {
                self.path = self.path.slice(0, i);
            }
        }
        self.path.push(p);
        self.path.simplify(0);
    }

    /// From the start of the trail to where the mouse is.
    pub fn lead(&self) -> Pt {
        match self.path.points() {
            [first, .., last] => *last - *first,
            _ => Pt::default(),
        }
    }

    /// The direction to start in for a track to `to`.
    pub fn dir_to(&mut self, to: Pt) -> Dir {
        const CLEAR: f64 = 1.3;
        const SPREAD: f64 = 0.25;
        const NEAR: f64 = 6.0;
        const FAR: f64 = 30.0;
        const BACK: f64 = 10.0;
        if self.path.len() < 2 || self.is_chosen {
            if !self.is_chosen && self.last_side.is_some() {
                self.dir = if self.ignores_mouse { self.last_side.right() } else { self.last_side };
            }
            return self.dir;
        }
        let start = self.path.first();
        let far = distance(start, to) as f64;
        let tolerance = self.tolerance as f64;
        let back = self.path.reversed();
        // The area between the trail and each of the two ways.
        let compare = |diagonal: bool| {
            let mut way = Dir::NONE.trace(start, to, diagonal, CornerMode::Mitered45);
            way.append(&back);
            way.set_closed(true);
            way.simplify(0);
            let dir = if way.sides() > 0 { Dir::along(&way.side(0)) } else { Dir::NONE };
            (dir, way.area())
        };
        let (straight, area_straight) = compare(false);
        let (diagonal, area_diagonal) = compare(true);
        let ratio = area_straight / (area_diagonal + 1.0);
        if self.is_fixed && far < BACK * tolerance {
            self.is_fixed = false;
            self.path.clear();
            self.path.push(start);
        }
        let is_clear = !self.is_fixed && far > NEAR * tolerance && {
            let mut trail = self.path.clone();
            trail.set_closed(true);
            trail.area() > tolerance * far
        };
        let same = |dir: Dir| if dir.is_diagonal() { diagonal } else { straight };
        let other = |dir: Dir| if dir.is_diagonal() { straight } else { diagonal };
        if !self.ignores_mouse {
            self.dir = match () {
                _ if is_clear && ratio > CLEAR + SPREAD => diagonal,
                _ if is_clear && ratio < 1.0 / CLEAR - SPREAD => straight,
                _ => same(self.dir),
            };
        }
        if !self.ignores_mouse && self.last_side.is_some() {
            let candidate = other(self.dir);
            if [straight, diagonal].contains(&self.last_side) {
                self.dir = self.last_side;
            } else {
                let turn = candidate.turn(self.last_side);
                let is_better = match self.dir.turn(self.last_side) {
                    Turn::Back => true,
                    Turn::Acute => turn == Turn::Right,
                    Turn::Right => turn == Turn::Obtuse,
                    _ => false,
                };
                if is_better {
                    self.dir = candidate;
                }
            }
        }
        self.is_fixed |= far > FAR * tolerance;
        self.dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    #[test]
    fn follows_the_mouse() {
        let mm = 1_000_000;
        let run = |points: &[Pt]| {
            let mut trail = Trail::default();
            trail.set_tolerance(mm / 4);
            trail.set_dirs(Dir::of(pt(0, -1)), Dir::NONE);
            points.iter().for_each(|&p| trail.add(p));
            trail.dir_to(points[points.len() - 1])
        };
        let end = pt(10 * mm, 4 * mm);
        assert_eq!(run(&[pt(0, 0), pt(6 * mm, 0), end]), Dir::of(pt(1, 0)));
        assert_eq!(run(&[pt(0, 0), pt(4 * mm, 4 * mm), end]), Dir::of(pt(1, 1)));
    }
}
