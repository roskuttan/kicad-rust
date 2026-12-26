//! Exact distances between everything on the board, for the last word on what fits.

use crate::task::{Gap, SLACK, Task, ViaSize};
use ecad_geom::{Nm, Rect, Vec2};
use ecad_shape::Tree;
use crate::solid::{closest, side_to_side};

/// A straight track, or a via.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Piece {
    pub net: u32,
    pub layers: u32,
    pub a: Vec2,
    pub b: Vec2,
    pub half: f64,
    /// Of a via. 0 for tracks.
    pub drill: f64,
}

/// The point of a track that is closest to something convex.
fn closest_place(p: &Piece, distance: impl Fn(Vec2) -> f64) -> Vec2 {
    let at = |t: f64| p.a + (p.b - p.a).scaled(t);
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let (l, h) = (low + (high - low) * 0.4, low + (high - low) * 0.6);
        if distance(at(l)) <= distance(at(h)) { high = h } else { low = l }
    }
    at((low + high) / 2.0)
}

impl Piece {
    fn bounds(&self) -> Rect {
        Rect::of([self.a.round(), self.b.round()])
    }
}

pub type Handle = u32;

pub struct World<'a> {
    task: &'a Task,
    things: Tree,
    holes: Tree,
    /// Pads that vias stay out of, although they are of the same net.
    pads: Tree,
    pad_pins: Vec<u32>,
    pieces: Vec<Option<Piece>>,
    unused: Vec<Handle>,
    /// The pieces near each square of the board.
    squares: Vec<Vec<Handle>>,
    columns: usize,
    rows: usize,
    reach: f64,
    widest_wall: f64,
}

const SQUARE: f64 = 1e6;

impl<'a> World<'a> {
    pub fn new(task: &'a Task) -> World<'a> {
        let boxes: Vec<Rect> = task.things.iter().map(|t| t.solid.bounds).collect();
        let holes: Vec<Rect> = task.holes.iter().map(|h| Rect::of([h.a.round(), h.b.round()]).grown(h.radius as Nm + 1)).collect();
        let pad_pins: Vec<u32> = (0..task.pins.len() as u32).filter(|&p| task.pins[p as usize].is_pad).collect();
        let pads: Vec<Rect> = pad_pins.iter().map(|&p| {
            let copper = &task.pins[p as usize].copper;
            copper.iter().map(|c| c.1.bounds).fold(Rect::EMPTY, Rect::union)
        }).collect();
        let size = task.bounds.size();
        let count = |s: i64| (s as f64 / SQUARE) as usize + 3;
        let (columns, rows) = (count(size.0), count(size.1));
        let widest = |f: fn(&Gap) -> f64| task.between.iter().flatten().map(f).fold(0.0, f64::max);
        let wall = task.gaps.iter().flatten().map(|g| g.track.max(g.via)).fold(0.0, f64::max);
        World {
            things: Tree::new(&boxes),
            holes: Tree::new(&holes),
            pads: Tree::new(&pads),
            pad_pins,
            pieces: Vec::new(),
            unused: Vec::new(),
            squares: vec![Vec::new(); columns * rows],
            columns,
            rows,
            reach: widest(|g| g.track.max(g.via)).max(task.hole_to_copper).max(task.hole_gap),
            widest_wall: wall,
            task,
        }
    }

    fn squares_of(&self, b: &Rect, grow: f64) -> (std::ops::RangeInclusive<usize>, std::ops::RangeInclusive<usize>) {
        let min = self.task.bounds.min;
        let place = |v: f64, min: i32, count: usize| ((v - min as f64) / SQUARE + 1.0).clamp(0.0, count as f64 - 1.0) as usize;
        let x = place(b.min.x as f64 - grow, min.x, self.columns)..=place(b.max.x as f64 + grow, min.x, self.columns);
        let y = place(b.min.y as f64 - grow, min.y, self.rows)..=place(b.max.y as f64 + grow, min.y, self.rows);
        (x, y)
    }

    pub fn add(&mut self, p: Piece) -> Handle {
        let handle = self.unused.pop().unwrap_or(self.pieces.len() as Handle);
        if handle as usize == self.pieces.len() {
            self.pieces.push(None);
        }
        self.pieces[handle as usize] = Some(p);
        let (xs, ys) = self.squares_of(&p.bounds(), p.half);
        for y in ys {
            for x in xs.clone() {
                self.squares[y * self.columns + x].push(handle);
            }
        }
        handle
    }

    pub fn remove(&mut self, handle: Handle) {
        let Some(p) = self.pieces[handle as usize].take() else { return };
        let (xs, ys) = self.squares_of(&p.bounds(), p.half);
        for y in ys {
            for x in xs.clone() {
                self.squares[y * self.columns + x].retain(|&h| h != handle);
            }
        }
        self.unused.push(handle);
    }

    pub fn fits(&self, p: &Piece) -> bool {
        self.missing(p, false) <= SLACK
    }

    /// Where a track is most too close to something, and the way from there that leads away from it.
    pub fn worst_place(&self, p: &Piece) -> Option<(Vec2, Vec2)> {
        let task = self.task;
        let class = task.nets[p.net as usize].class;
        let mut worst: Option<(f64, Vec2, Vec2)> = None;
        let near = p.bounds();
        self.things.visit(&near.grown((p.half + self.widest_wall) as Nm + 1), |i| {
            let t = &task.things[i];
            if (t.net != p.net || t.net == 0) && t.layers & p.layers != 0 && t.stops(p.half) {
                let gap = task.gap(t, class);
                let need = p.half + gap.track.min(self.partly(p.net, t));
                let far = t.solid.distance_to_line(p.a, p.b, need);
                let missing = need - far;
                let is_worst = missing > SLACK && worst.is_none_or(|w| missing > w.0);
                if is_worst && !t.is_behind_slot(p.a, p.b, far, need - SLACK, p.half + gap.air) {
                    let at = closest_place(p, |q| t.solid.distance(q, need));
                    worst = Some((missing, at, t.solid.away(at, need).0));
                }
            }
            true
        });
        let (xs, ys) = self.squares_of(&near, p.half + self.reach);
        for h in ys.flat_map(|y| xs.clone().flat_map(move |x| &self.squares[y * self.columns + x])) {
            let Some(o) = self.pieces[*h as usize].as_ref().filter(|o| o.net != p.net && self.meet(p, o)) else { continue };
            let gap = task.between[class][task.nets[o.net as usize].class];
            let mut need = p.half + o.half + if o.drill > 0.0 { gap.via } else { self.between(p.net, o.net) };
            if o.drill > 0.0 {
                need = need.max(o.drill / 2.0 + task.hole_to_copper + p.half);
            }
            let far = side_to_side(p.a, p.b, o.a, o.b);
            let missing = need - far;
            if missing > SLACK && worst.is_none_or(|w| missing > w.0) && !self.are_behind_slot(p, o, far, need, gap) {
                let at = closest_place(p, |q| side_to_side(q, q, o.a, o.b));
                let from = at - closest(at, o.a, o.b);
                let far = from.length();
                worst = Some((missing, at, if far > 0.0 { from.scaled(1.0 / far) } else { from }));
            }
        }
        worst.map(|w| (w.1, w.2)).filter(|w| w.1 != Vec2::default())
    }

    /// How close a track may come to copper of its partner, if that is what it is.
    fn partly(&self, net: u32, t: &crate::task::Thing) -> f64 {
        let is_one_layer = t.is_copper && t.layers.is_power_of_two();
        self.task.nets[net as usize].partner.filter(|p| p.net == t.net && is_one_layer).map_or(f64::INFINITY, |p| p.pad)
    }

    /// Whether two pieces of different nets have to keep their distance.
    fn meet(&self, a: &Piece, b: &Piece) -> bool {
        let class = |p: &Piece| self.task.nets[p.net as usize].class;
        a.layers & b.layers != 0 || self.task.is_apart(class(a), class(b))
    }

    /// Whether two pieces are so near only because a slot is between them.
    fn are_behind_slot(&self, p: &Piece, o: &Piece, far: f64, need: f64, gap: Gap) -> bool {
        let is_far = far >= p.half + o.half + gap.air - SLACK;
        is_far && self.task.cuts.as_ref().is_some_and(|c| !c.are_near([p.a, p.b], [o.a, o.b], need - SLACK))
    }

    /// How far a track must be from that of another net.
    fn between(&self, net: u32, other: u32) -> f64 {
        let nets = &self.task.nets;
        let usual = self.task.between[nets[net as usize].class][nets[other as usize].class].track;
        nets[net as usize].partner.filter(|p| p.net == other).map_or(usual, |p| p.track.min(usual))
    }

    /// How many nanometres are missing to the clearance of what is closest. 0 or less if all is
    /// well. Without `all`, it stops at the first that is too close.
    pub fn missing(&self, p: &Piece, all: bool) -> f64 {
        let task = self.task;
        let class = task.nets[p.net as usize].class;
        let is_via = p.drill > 0.0;
        let mut worst = f64::NEG_INFINITY;
        let near = p.bounds();
        self.things.visit(&near.grown((p.half + self.widest_wall) as Nm + 1), |i| {
            let t = &task.things[i];
            if t.net == p.net && t.net != 0 || t.layers & p.layers == 0 {
                return true;
            }
            if !(if is_via { t.stops_vias } else { t.stops(p.half) }) {
                return true;
            }
            let gap = task.gap(t, class);
            let mut need = p.half + if is_via { gap.via } else { gap.track.min(self.partly(p.net, t)) };
            if is_via && t.is_copper {
                need = need.max(p.drill / 2.0 + task.hole_to_copper);
            }
            let far = t.solid.distance_to_line(p.a, p.b, need);
            if need - far > SLACK.max(worst) && t.is_behind_slot(p.a, p.b, far, need - SLACK, p.half + gap.air) {
                return true;
            }
            worst = worst.max(need - far);
            all || worst <= SLACK
        });
        if worst > SLACK && !all {
            return worst;
        }
        if is_via {
            self.holes.visit(&near.grown((p.drill / 2.0 + task.hole_gap + 1e6) as Nm), |i| {
                let h = &task.holes[i];
                let need = h.radius + p.drill / 2.0 + h.gap;
                worst = worst.max(need - side_to_side(p.a, p.b, h.a, h.b));
                all || worst <= SLACK
            });
            self.pads.visit(&near.grown(p.half as Nm + 1), |i| {
                let pin = &task.pins[self.pad_pins[i] as usize];
                if pin.net == p.net {
                    worst = worst.max(pin.misses(p.a, ViaSize { width: 2.0 * p.half, drill: p.drill }));
                }
                all || worst <= SLACK
            });
        }
        let (xs, ys) = self.squares_of(&near, p.half + self.reach);
        for y in ys {
            for x in xs.clone() {
                for &h in &self.squares[y * self.columns + x] {
                    let Some(o) = &self.pieces[h as usize] else { continue };
                    let gap = task.between[class][task.nets[o.net as usize].class];
                    let need = if o.net == p.net {
                        if !is_via || o.drill == 0.0 {
                            continue;
                        }
                        (p.drill + o.drill) / 2.0 + task.hole_gap
                    } else {
                        let mut need = 0.0f64;
                        if self.meet(p, o) {
                            need = p.half + o.half + if is_via || o.drill > 0.0 { gap.via } else { self.between(p.net, o.net) };
                        }
                        if is_via {
                            need = need.max(p.drill / 2.0 + task.hole_to_copper + o.half);
                        }
                        if o.drill > 0.0 {
                            need = need.max(o.drill / 2.0 + task.hole_to_copper + p.half);
                        }
                        if is_via && o.drill > 0.0 {
                            need = need.max((p.drill + o.drill) / 2.0 + task.hole_gap);
                        }
                        need
                    };
                    if need > 0.0 {
                        let far = side_to_side(p.a, p.b, o.a, o.b);
                        if need - far > SLACK.max(worst) && self.are_behind_slot(p, o, far, need, gap) {
                            continue;
                        }
                        worst = worst.max(need - far);
                        if !all && worst > SLACK {
                            return worst;
                        }
                    }
                }
            }
        }
        worst
    }
}
