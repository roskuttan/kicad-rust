//! How far things are apart along the board's surface, where slots and notches make the way longer.
//!
//! Rules for creepage ask for this distance. All that is worked out here is never more than what
//! KiCad finds, since ways may lead through things and curves are cut short.

use crate::solid::{Part, Solid, closest, point_to_side, side_to_side};
use ecad_geom::{Nm, Rect, Vec2};
use ecad_poly::{Fit, Segment};
use ecad_shape::Tree;
use ecad_shape::polygon::Curves;
use ecad_shape::surface::Surface;
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

/// Slots have this error, so that their round ends have few corners.
pub const CURVES: Curves = Curves { max_error: 20_000, fit: Fit::Inside };

/// Ways around corners have to be so much longer, since places are rounded.
const ROUNDED: f64 = 200.0;

/// The slots near a thing.
pub struct Around {
    pub cuts: Arc<Cuts>,
    /// Corners, and how far they are from the thing along the surface.
    pub corners: Vec<(u32, f64)>,
}

impl std::fmt::Debug for Around {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} corners", self.corners.len())
    }
}

impl std::fmt::Debug for Cuts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} corners", self.corners.len())
    }
}

pub struct Cuts {
    surface: Surface,
    /// Its walls that can be between two places on the board.
    walls: Tree,
    corners: Vec<Vec2>,
    /// From each corner to the others, as far as `reach`.
    ways: Vec<Vec<(u32, f64)>>,
    reach: f64,
}

impl Cuts {
    /// None if there is nothing to go around, or nothing that asks for it.
    pub fn new(surface: Surface, reach: f64) -> Option<Cuts> {
        if reach <= 0.0 || surface.corners.is_empty() {
            return None;
        }
        let corners: Vec<Vec2> = surface.corners.iter().map(|c| c.at.vec()).collect();
        let next = surface.ways(reach);
        let from = |start: usize| {
            let mut far = HashMap::from([(start as u32, 0.0f64)]);
            let mut heap = BinaryHeap::from([Reverse((0u64, start as u32))]);
            while let Some(Reverse((_, i))) = heap.pop() {
                let so_far = far[&i];
                for &(j, long) in &next[i as usize] {
                    let to = so_far + long;
                    if to < reach && far.get(&j).is_none_or(|&f| to < f) {
                        far.insert(j, to);
                        heap.push(Reverse((to as u64, j)));
                    }
                }
            }
            let mut far: Vec<(u32, f64)> = far.into_iter().collect();
            far.sort_unstable_by_key(|f| f.0);
            far
        };
        let ways = (0..corners.len()).into_par_iter().map(from).collect();
        let walls = Tree::new(&inner_walls(&surface.walls));
        Some(Cuts { surface, walls, corners, ways, reach })
    }

    /// For each corner that is near enough, how far a thing is from there.
    pub fn around(&self, thing: &Solid) -> Vec<(u32, f64)> {
        let near = thing.bounds.grown(self.reach as Nm);
        let first: Vec<(u32, f64)> = (0..).zip(&self.corners).filter(|(_, c)| near.contains(c.round())).map(|(i, c)| (i, thing.distance(*c, self.reach))).collect();
        self.further(&first)
    }

    fn further(&self, first: &[(u32, f64)]) -> Vec<(u32, f64)> {
        let mut far = vec![f64::INFINITY; self.corners.len()];
        for &(i, d) in first.iter().filter(|f| f.1 < self.reach) {
            self.ways[i as usize].iter().for_each(|w| far[w.0 as usize] = far[w.0 as usize].min(d + w.1));
        }
        (0..).zip(far).filter(|f| f.1 < self.reach).collect()
    }

    fn is_open(&self, a: Vec2, b: Vec2) -> bool {
        let (a, b) = (a.round(), b.round());
        !self.has_wall(&Rect::of([a, b])) || self.surface.is_open(a, b)
    }

    /// Whether a line comes closer than `need` to a thing along the surface. `around` belongs to the thing.
    pub fn is_near(&self, a: Vec2, b: Vec2, thing: &Solid, around: &[(u32, f64)], need: f64) -> bool {
        // The shortest straight way is between the closest points of two sides, or else it passes a corner.
        let is_open = |p: Vec2, q: Vec2, far: f64| far < need && self.is_open(p, q);
        let sees = |part: &Part| match part {
            Part::Bar { a: c, b: d, radius } => {
                let (p, q) = closest_places(a, b, *c, *d);
                is_open(p, q, (p - q).length() - radius)
            }
            Part::Filled(outline) => outline.sides().iter().any(|s| {
                let (p, q) = closest_places(a, b, s.0, s.1);
                is_open(p, q, (p - q).length())
            }),
        };
        let boxed = Rect::of([a.round(), b.round()]).grown(need as Nm + 1);
        let parts = thing.parts.iter().zip(&thing.boxes).filter(|p| p.1.touches(&boxed));
        need > self.reach || parts.into_iter().any(|p| sees(p.0)) || self.is_near_around(a, b, around, need)
    }

    fn is_near_around(&self, a: Vec2, b: Vec2, around: &[(u32, f64)], need: f64) -> bool {
        around.iter().any(|&(i, far)| {
            let c = self.corners[i as usize];
            far + (closest(c, a, b) - c).length() < need + ROUNDED
        })
    }

    /// The same for two lines.
    pub fn are_near(&self, a: [Vec2; 2], b: [Vec2; 2], need: f64) -> bool {
        let (p, q) = closest_places(a[0], a[1], b[0], b[1]);
        let is_seen = (p - q).length() < need && self.is_open(p, q);
        is_seen || need > self.reach || self.is_near_around(a[0], a[1], &self.around_line(b, need), need)
    }

    /// Whether anything is nearer to a line than this that ways would have to go around.
    pub fn are_between(&self, line: [Vec2; 2], reach: f64) -> bool {
        self.has_wall(&Rect::of(line.map(|p| p.round())).grown(reach as Nm + 1))
    }

    pub fn has_wall(&self, near: &Rect) -> bool {
        let mut has_wall = false;
        self.walls.visit(near, |_| {
            has_wall = true;
            false
        });
        has_wall
    }

    /// For each corner that is near enough to a line, how far it is from there.
    pub fn around_line(&self, line: [Vec2; 2], reach: f64) -> Vec<(u32, f64)> {
        let far = |c: &Vec2| (closest(*c, line[0], line[1]) - *c).length();
        let first = (0..).zip(&self.corners).map(|(i, c)| (i, far(c))).filter(|f| f.1 < reach);
        self.further(&first.collect::<Vec<_>>())
    }

    /// Whether a point is closer than `need` to a line, for which `around` is known.
    pub fn is_near_line(&self, p: Vec2, line: [Vec2; 2], around: &[(u32, f64)], need: f64) -> bool {
        let q = closest(p, line[0], line[1]);
        let is_seen = (p - q).length() < need && self.is_open(p, q);
        is_seen || need > self.reach || self.is_near_around(p, p, around, need)
    }
}

/// The boxes of all walls but those on the outermost line around the board. No straight way
/// between two places on the board crosses these.
fn inner_walls(walls: &[Segment]) -> Vec<Rect> {
    /// How far a wall may be from that line, for rounding.
    const CLOSE: f64 = 5.0;
    let mut points: Vec<(i64, i64)> = walls.iter().flat_map(|w| [w.a, w.b]).map(|p| (p.x as i64, p.y as i64)).collect();
    points.sort_unstable();
    points.dedup();
    let half = |points: &mut dyn Iterator<Item = (i64, i64)>| {
        let mut line: Vec<(i64, i64)> = Vec::new();
        for p in points {
            let turns = |a: (i64, i64), b: (i64, i64)| (b.0 - a.0) as i128 * (p.1 - a.1) as i128 - (b.1 - a.1) as i128 * (p.0 - a.0) as i128;
            while line.len() > 1 && turns(line[line.len() - 2], line[line.len() - 1]) <= 0 {
                line.pop();
            }
            line.push(p);
        }
        line.pop();
        line
    };
    let mut around = half(&mut points.iter().copied());
    around.extend(half(&mut points.iter().rev().copied()));
    let place = |p: (i64, i64)| Vec2::new(p.0 as f64, p.1 as f64);
    let sides: Vec<(Vec2, Vec2)> = (0..around.len()).map(|i| (place(around[i]), place(around[(i + 1) % around.len()]))).collect();
    let is_outermost = |w: &&Segment| sides.iter().any(|s| [w.a, w.b].iter().all(|p| point_to_side(p.vec(), s.0, s.1) <= CLOSE));
    walls.iter().filter(|w| !is_outermost(w)).map(|w| Rect::of([w.a, w.b])).collect()
}

/// The places on two lines that are closest to each other.
fn closest_places(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> (Vec2, Vec2) {
    if a != b && c != d && side_to_side(a, b, c, d) == 0.0 {
        let (s, t) = (b - a, d - c);
        let turn = s.cross(t);
        if turn != 0.0 {
            let at = a + s.scaled((c - a).cross(t) / turn);
            return (at, at);
        }
    }
    let ends = [(a, closest(a, c, d)), (b, closest(b, c, d)), (closest(c, a, b), c), (closest(d, a, b), d)];
    ends.into_iter().min_by(|x, y| (x.0 - x.1).length().total_cmp(&(y.0 - y.1).length())).unwrap()
}
