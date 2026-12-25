//! Copper as lines drawn with round pens, ready to find what is nearest to what.

use ecad_geom::{Nm, Pt, Rect, Vec2, pt};
use ecad_poly::{Segment, edges};
use ecad_shape::Shape;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

const FANOUT: usize = 16;

/// A line drawn with a round pen. A round pad is a line without length.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Piece {
    pub a: Vec2,
    pub b: Vec2,
    /// Half the width of the pen.
    pub half: f64,
    /// The number of the item that it belongs to.
    pub owner: u32,
}

/// Pieces and the boxes around them.
#[derive(Default)]
pub(crate) struct Pile {
    pub pieces: Vec<Piece>,
    /// Boxes of the pieces first, then of each group of 16, up to a single level of 16 or less.
    levels: Vec<Vec<Rect>>,
}

/// Two points on the copper that are close to each other.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Gap {
    pub distance: f64,
    /// Where it starts and ends, and the numbers of the items there.
    pub ends: [(Pt, u32); 2],
}

/// Takes a shape apart. Curves are as exact as `max_error`.
pub(crate) fn pieces_of(shape: &Shape, max_error: Nm, owner: u32, out: &mut Vec<Piece>) {
    let mut line = |a: Pt, b: Pt, width: Nm| {
        out.push(Piece { a: a.vec(), b: b.vec(), half: f64::from(width / 2), owner });
    };
    match shape {
        Shape::Circle { center, radius } => line(*center, *center, radius * 2),
        Shape::Track { line: s, width } => line(s.a, s.b, *width),
        Shape::Arc(arc) => arc.points(max_error).windows(2).for_each(|w| line(w[0], w[1], arc.width)),
        Shape::Rect(r) => {
            let ring = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
            edges(&ring).for_each(|s| line(s.a, s.b, 0));
        }
        Shape::Polygon(ring) => edges(ring).for_each(|s| line(s.a, s.b, 0)),
        Shape::Area(area) => {
            let sides = area.polygons().rings().flat_map(|r| edges(r));
            sides.for_each(|Segment { a, b }| line(a, b, 0));
        }
        Shape::Group(parts) => parts.iter().for_each(|p| pieces_of(p, max_error, owner, out)),
    }
}

/// The nearest point on a line.
fn nearest(p: Vec2, a: Vec2, b: Vec2) -> Vec2 {
    let along = b - a;
    let square = along.dot(along);
    if square == 0.0 {
        return a;
    }
    a + along.scaled(((p - a).dot(along) / square).clamp(0.0, 1.0))
}

/// Where two lines meet that are not parallel.
fn meeting(p: &Piece, q: &Piece) -> Option<Vec2> {
    let (u, v, w) = (p.b - p.a, q.b - q.a, q.a - p.a);
    let square = u.cross(v);
    let (s, t) = (w.cross(v) / square, w.cross(u) / square);
    let is_on = |k: f64| (0.0..=1.0).contains(&k);
    (square != 0.0 && is_on(s) && is_on(t)).then(|| p.a + u.scaled(s))
}

impl Piece {
    fn bounds(&self) -> Rect {
        Rect::of([self.a.round(), self.b.round()]).grown(self.half.ceil() as Nm + 1)
    }

    /// How far it is to a point, and the nearest point of its edge.
    pub fn from(&self, p: Vec2) -> (f64, Pt) {
        let on = nearest(p, self.a, self.b);
        let way = p - on;
        let far = way.length();
        if far <= self.half { (0.0, p.round()) } else { (far - self.half, (on + way.scaled(self.half / far)).round()) }
    }

    /// How far it is to another one, and the nearest points of both edges.
    fn to(&self, o: &Piece) -> (f64, Pt, Pt) {
        if let Some(at) = meeting(self, o) {
            return (0.0, at.round(), at.round());
        }
        let own = |p: Vec2| (nearest(p, self.a, self.b), p);
        let other = |p: Vec2| (p, nearest(p, o.a, o.b));
        let ways = [other(self.a), other(self.b), own(o.a), own(o.b)];
        let mut best = (f64::MAX, ways[0]);
        for way in ways {
            let far = (way.1 - way.0).length();
            if far < best.0 {
                best = (far, way);
            }
        }
        let (far, (p, q)) = best;
        if far <= self.half + o.half {
            let at = p + (q - p).scaled(0.5);
            return (0.0, at.round(), at.round());
        }
        let step = (q - p).scaled(1.0 / far);
        let ends = (p + step.scaled(self.half), q - step.scaled(o.half));
        (far - self.half - o.half, ends.0.round(), ends.1.round())
    }
}

/// How far apart two boxes are at least.
pub(crate) fn between(a: &Rect, b: &Rect) -> f64 {
    let apart = |a: (Nm, Nm), b: (Nm, Nm)| (i64::from(b.0) - i64::from(a.1)).max(i64::from(a.0) - i64::from(b.1));
    let x = apart((a.min.x, a.max.x), (b.min.x, b.max.x)).max(0);
    let y = apart((a.min.y, a.max.y), (b.min.y, b.max.y)).max(0);
    (x as f64).hypot(y as f64)
}

/// A box on some level of a pile. On the lowest level it is that of one piece.
type Place = (u8, u32);

impl Pile {
    pub fn new(mut pieces: Vec<Piece>) -> Pile {
        // Columns of about as many groups as there are columns, each sorted from top to bottom.
        let groups = pieces.len().div_ceil(FANOUT);
        let column = (groups as f64).sqrt().ceil().max(1.0) as usize * FANOUT;
        pieces.sort_by(|p, q| (p.a.x + p.b.x).total_cmp(&(q.a.x + q.b.x)));
        for column in pieces.chunks_mut(column) {
            column.sort_by(|p, q| (p.a.y + p.b.y).total_cmp(&(q.a.y + q.b.y)));
        }
        let mut levels = vec![pieces.iter().map(Piece::bounds).collect::<Vec<_>>()];
        while let Some(below) = levels.last()
            && below.len() > FANOUT
        {
            let groups = below.chunks(FANOUT);
            levels.push(groups.map(|g| g.iter().copied().fold(Rect::EMPTY, Rect::union)).collect());
        }
        Pile { pieces, levels }
    }

    pub fn bounds(&self) -> Rect {
        self.levels.last().into_iter().flatten().copied().fold(Rect::EMPTY, Rect::union)
    }

    fn top(&self) -> impl Iterator<Item = Place> {
        let level = self.levels.len() - 1;
        (0..self.levels[level].len()).map(move |i| (level as u8, i as u32))
    }

    fn below(&self, (level, i): Place) -> impl Iterator<Item = Place> {
        let (level, first) = (level - 1, i as usize * FANOUT);
        let end = (first + FANOUT).min(self.levels[level as usize].len());
        (first..end).map(move |i| (level, i as u32))
    }

    fn area(&self, (level, i): Place) -> &Rect {
        &self.levels[level as usize][i as usize]
    }

    /// The shortest gap to another pile that is below `limit` and that `counts`.
    pub fn gap(&self, other: &Pile, limit: f64, counts: impl Fn(Pt, Pt) -> bool) -> Option<Gap> {
        if self.pieces.is_empty() || other.pieces.is_empty() {
            return None;
        }
        // The nearest boxes come first. Positive numbers have the same order as their bits.
        let mut queue = BinaryHeap::new();
        let push = |queue: &mut BinaryHeap<_>, p: Place, q: Place| {
            let least = between(self.area(p), other.area(q));
            if least < limit {
                queue.push(Reverse((least.to_bits(), None, p, q)));
            }
        };
        for p in self.top() {
            other.top().for_each(|q| push(&mut queue, p, q));
        }
        while let Some(Reverse((bits, ends, p, q))) = queue.pop() {
            if let Some((from, to)) = ends {
                if counts(from, to) {
                    let owners = [self.pieces[p.1 as usize].owner, other.pieces[q.1 as usize].owner];
                    let ends = [(from, owners[0]), (to, owners[1])];
                    return Some(Gap { distance: f64::from_bits(bits), ends });
                }
            } else if p.0 == 0 && q.0 == 0 {
                let (distance, from, to) = self.pieces[p.1 as usize].to(&other.pieces[q.1 as usize]);
                if distance < limit {
                    queue.push(Reverse((distance.to_bits(), Some((from, to)), p, q)));
                }
            } else if p.0 >= q.0 {
                self.below(p).for_each(|p| push(&mut queue, p, q));
            } else {
                other.below(q).for_each(|q| push(&mut queue, p, q));
            }
        }
        None
    }

    /// Calls `f` with each piece whose box and all boxes around it are `wanted`.
    pub fn visit(&self, wanted: &impl Fn(&Rect) -> bool, f: &mut impl FnMut(&Piece)) {
        if !self.pieces.is_empty() {
            self.top().for_each(|p| self.search(p, wanted, f));
        }
    }

    fn search(&self, p: Place, wanted: &impl Fn(&Rect) -> bool, f: &mut impl FnMut(&Piece)) {
        if !wanted(self.area(p)) {
            return;
        }
        match p.0 {
            0 => f(&self.pieces[p.1 as usize]),
            _ => self.below(p).for_each(|p| self.search(p, wanted, f)),
        }
    }
}
