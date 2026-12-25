//! How much free room there is on both sides of a straight piece of track.

use crate::item::Thing;
use crate::hull::{hull, track_hull};
use crate::seg::seg;
use ecad_geom::{Nm, Pt, Vec2};
use ecad_poly::Segment;
use ecad_shape::Shape;

/// Keeps rounding from bringing anything too close.
const SPARE: f64 = 100.0;

/// A straight line that places are measured along. To its left, which is up when it runs to the
/// right, `y` is positive.
#[derive(Clone, Copy, Debug)]
pub struct Base {
    pub from: Vec2,
    pub along: Vec2,
    pub length: f64,
}

impl Base {
    pub fn new(line: &Segment) -> Base {
        let (from, to) = (line.a.vec(), line.b.vec());
        let length = (to - from).length();
        Base { from, along: (to - from).scaled(1.0 / length.max(1.0)), length }
    }

    /// From the board to places along the line.
    pub fn place(&self, p: Vec2) -> Vec2 {
        let v = p - self.from;
        Vec2::new(v.dot(self.along), -self.along.cross(v))
    }

    pub fn point(&self, p: Vec2) -> Vec2 {
        let left = Vec2::new(self.along.y, -self.along.x);
        self.from + self.along.scaled(p.x) + left.scaled(p.y)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub const BOTH: [Side; 2] = [Side::Left, Side::Right];

    pub fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    pub fn sign(self) -> f64 {
        if self == Side::Left { 1.0 } else { -1.0 }
    }
}

/// The room is kept for short pieces of the line, one after another.
#[derive(Clone, Debug)]
pub struct Room {
    pub base: Base,
    pub step: f64,
    free: [Vec<f64>; 2],
}

impl Room {
    /// Everything is free up to `most`.
    pub fn new(base: Base, step: f64, most: f64) -> Room {
        let count = (base.length / step).floor().max(0.0) as usize;
        Room { base, step, free: [vec![most; count], vec![most; count]] }
    }

    pub fn count(&self) -> usize {
        self.free[0].len()
    }

    /// Nothing may go through the inside of an outline, which can have holes.
    pub fn block(&mut self, outline: &[Vec<Pt>]) {
        let mut is_inside = vec![false; self.count()];
        let mut touched = (usize::MAX, 0);
        for ring in outline {
            let Some(last) = ring.last() else { continue };
            let mut from = self.base.place(last.vec());
            for to in ring {
                let to = self.base.place(to.vec());
                self.edge(from, to, &mut is_inside, &mut touched);
                from = to;
            }
        }
        for i in touched.0..touched.1 {
            if is_inside[i] {
                self.close(i, i + 1);
            }
        }
    }

    /// `is_inside` turns with each edge that is above the middle of a piece.
    fn edge(
        &mut self,
        a: Vec2,
        b: Vec2,
        is_inside: &mut [bool],
        touched: &mut (usize, usize),
    ) {
        let (a, b) = if a.x <= b.x { (a, b) } else { (b, a) };
        let count = self.count();
        if b.x < 0.0 || count == 0 {
            return;
        }
        let first = (a.x / self.step).floor().max(0.0) as usize;
        let end = ((b.x / self.step).floor() as usize + 1).min(count);
        *touched = (touched.0.min(first), touched.1.max(end));
        let at = |x: f64| match b.x - a.x {
            w if w < 1e-6 => a.y,
            w => a.y + (b.y - a.y) * ((x - a.x) / w).clamp(0.0, 1.0),
        };
        for i in first..end {
            let (from, to) = (i as f64 * self.step, (i + 1) as f64 * self.step);
            let (y, z) = if b.x - a.x < 1e-6 { (a.y, b.y) } else { (at(from), at(to)) };
            let (low, high) = (y.min(z), y.max(z));
            if low > 0.0 {
                self.lower(0, i, low);
            } else if high < 0.0 {
                self.lower(1, i, -high);
            } else {
                self.close(i, i + 1);
            }
            let middle = (from + to) / 2.0;
            if a.x <= middle && middle < b.x && at(middle) > 0.0 {
                is_inside[i] ^= true;
            }
        }
    }

    fn lower(&mut self, side: usize, i: usize, to: f64) {
        let free = &mut self.free[side][i];
        *free = free.min((to - SPARE).max(0.0));
    }

    pub fn close(&mut self, from: usize, to: usize) {
        for free in &mut self.free {
            let end = to.min(free.len());
            free[from.min(end)..end].fill(0.0);
        }
    }

    /// Closes the part of the line that runs along a side.
    pub fn close_along(&mut self, side: &Segment) {
        let [a, b] = [side.a, side.b].map(|p| self.base.place(p.vec()));
        if a.y.abs().max(b.y.abs()) > 100.0 {
            return;
        }
        let (from, to) = (a.x.min(b.x).max(0.0), a.x.max(b.x));
        if to > from {
            self.close((from / self.step) as usize, (to / self.step).ceil() as usize);
        }
    }

    /// Closes everything outside of a stretch of the line.
    pub fn keep_only(&mut self, from: f64, to: f64) {
        self.close(0, (from / self.step).ceil().max(0.0) as usize);
        self.close((to / self.step).floor().max(0.0) as usize, self.count());
    }

    /// How far up something can go that takes the pieces from `from` up to before `to`.
    pub fn over(&self, side: Side, from: usize, to: usize) -> f64 {
        let free = self.free[side as usize].get(from..to).unwrap_or(&[0.0]);
        free.iter().copied().fold(f64::INFINITY, f64::min)
    }

    /// The same for all places at once: how far up something that takes `wide` pieces can go,
    /// by the first of them.
    pub fn over_all(&self, side: Side, wide: usize) -> Vec<f64> {
        let free = &self.free[side as usize];
        if wide == 0 || free.len() < wide {
            return Vec::new();
        }
        // Those that may still be the least of what is to come.
        let mut least: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        let mut out = Vec::with_capacity(free.len() + 1 - wide);
        for i in 0..free.len() {
            while least.back().is_some_and(|&j| free[j] >= free[i]) {
                least.pop_back();
            }
            least.push_back(i);
            if least[0] + wide <= i {
                least.pop_front();
            }
            if i + 1 >= wide {
                out.push(free[least[0]]);
            }
        }
        out
    }
}

/// One or more rings, the inner ones being holes.
pub type Outline = Vec<Vec<Pt>>;

/// The outlines that the middle of a track with a given width has to stay out of to keep its
/// distance from something.
pub fn outlines(thing: &Thing, clearance: Nm, width: Nm, layer: i16) -> Vec<Outline> {
    let whole = thing.hull(clearance, width, layer);
    if !whole.is_empty() {
        return vec![vec![whole.points().to_vec()]];
    }
    let mut out = Vec::new();
    of_shape(thing.shape(layer), clearance, width, &mut out);
    out
}

fn of_shape(shape: &Shape, clearance: Nm, width: Nm, out: &mut Vec<Outline>) {
    match shape {
        Shape::Group(all) => all.iter().for_each(|s| of_shape(s, clearance, width, out)),
        Shape::Area(area) => {
            let rings: Outline = area.polygons().rings().map(|r| r.to_vec()).collect();
            for ring in &rings {
                for i in 0..ring.len() {
                    let edge = seg(ring[i], ring[(i + 1) % ring.len()]);
                    out.push(vec![track_hull(&edge, 0, clearance, width).points().to_vec()]);
                }
            }
            out.push(rings);
        }
        _ => out.push(vec![hull(shape, clearance, width).points().to_vec()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    fn room() -> Room {
        Room::new(Base::new(&seg(pt(0, 0), pt(100_000, 0))), 10_000.0, 50_000.0)
    }

    #[test]
    fn left_is_up() {
        let base = Base::new(&seg(pt(10, 10), pt(110, 10)));
        assert_eq!(base.place(Vec2::new(30.0, 5.0)), Vec2::new(20.0, 5.0));
        assert_eq!(base.point(Vec2::new(20.0, 5.0)), Vec2::new(30.0, 5.0));
        let up = Base::new(&seg(pt(0, 0), pt(0, -100)));
        assert_eq!(up.place(Vec2::new(-7.0, -30.0)), Vec2::new(30.0, 7.0));
        assert_eq!(up.point(Vec2::new(30.0, 7.0)), Vec2::new(-7.0, -30.0));
    }

    #[test]
    fn things_take_room() {
        let mut room = room();
        // Above the line, so with a smaller y on the board.
        let square = |x: Nm, y: Nm, s: Nm| {
            vec![vec![pt(x, y), pt(x + s, y), pt(x + s, y + s), pt(x, y + s)]]
        };
        room.block(&square(25_000, -40_000, 20_000));
        assert_eq!(room.over(Side::Left, 0, 2), 50_000.0);
        assert_eq!(room.over(Side::Left, 2, 3), 19_900.0);
        assert_eq!(room.over(Side::Left, 0, 10), 19_900.0);
        assert_eq!(room.over(Side::Right, 0, 10), 50_000.0);
        // Over the line.
        room.block(&square(70_000, -5_000, 10_500));
        assert_eq!(room.over(Side::Right, 7, 8), 0.0);
        assert_eq!(room.over(Side::Right, 9, 10), 50_000.0);
        assert_eq!(room.over_all(Side::Right, 3), [5e4, 5e4, 5e4, 5e4, 5e4, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn inside_of_something_there_is_no_room() {
        let mut room = room();
        let box_of = |a: Pt, b: Pt| vec![a, pt(b.x, a.y), b, pt(a.x, b.y)];
        let outside = box_of(pt(-1, -90_000), pt(200_000, 90_000));
        let hole = box_of(pt(20_001, -30_000), pt(49_999, 30_000));
        room.block(&[outside, hole]);
        assert_eq!(room.over(Side::Left, 0, 1), 0.0);
        assert_eq!(room.over(Side::Right, 9, 10), 0.0);
        assert_eq!(room.over(Side::Right, 3, 4), 29_900.0);
    }

    #[test]
    fn only_a_stretch() {
        let mut room = room();
        room.keep_only(15_000.0, 45_000.0);
        let free: Vec<f64> = (0..10).map(|i| room.over(Side::Left, i, i + 1)).collect();
        assert_eq!(free, [0.0, 0.0, 5e4, 5e4, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }
}
