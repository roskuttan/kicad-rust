//! Makes tracks out of the steps on the grid: straight and diagonal, as short as they get, and
//! with the exact clearance to everything else.

use crate::route::{Router, Wire};
use crate::task::Task;
use crate::world::{Handle, Piece, World};
use ecad_geom::Vec2;
use std::collections::{BTreeMap, HashMap};

/// A track with corners, between places that do not move.
#[derive(Clone, Debug)]
pub struct Strand {
    pub net: u32,
    pub layer: usize,
    pub half: f64,
    pub points: Vec<Vec2>,
    handles: Vec<Handle>,
}

#[derive(Clone, Debug)]
pub struct PlacedVia {
    pub net: u32,
    pub at: Vec2,
    pub half: f64,
    pub drill: f64,
}

pub struct Tidy<'a> {
    task: &'a Task,
    pub world: World<'a>,
    pub strands: Vec<Strand>,
    pub vias: Vec<PlacedVia>,
}

const NEARLY: f64 = 2.0;

fn is_octilinear(d: Vec2) -> bool {
    let (x, y) = (d.x.abs(), d.y.abs());
    x < NEARLY || y < NEARLY || (x - y).abs() < NEARLY
}

/// What a corner is worth in length, by how far it turns.
fn corner(a: Vec2, b: Vec2, c: Vec2, half: f64) -> f64 {
    let (d, e) = (b - a, c - b);
    let long = d.length() * e.length();
    if long == 0.0 {
        return 0.0;
    }
    let cos = d.dot(e) / long;
    let width = 2.0 * half;
    // 45 degrees, 90, and more.
    if cos > 0.999_999 {
        0.0
    } else if cos > 0.70 {
        0.1 * width
    } else if cos > -0.01 {
        0.5 * width
    } else {
        4.0 * width
    }
}

/// The length of a track, with something added for corners and odd angles.
fn cost(points: &[Vec2], half: f64) -> f64 {
    let sides = points.windows(2).map(|w| {
        let d = w[1] - w[0];
        if is_octilinear(d) { d.length() } else { 1.1 * d.length() + 0.1 * half }
    });
    sides.sum::<f64>() + points.windows(3).map(|w| corner(w[0], w[1], w[2], half)).sum::<f64>()
}

/// Two ways of going from one point to another with at most one corner.
fn elbows(a: Vec2, b: Vec2) -> [Vec2; 2] {
    let d = b - a;
    let diagonal = d.x.abs().min(d.y.abs());
    let step = Vec2::new(diagonal * d.x.signum(), diagonal * d.y.signum());
    [a + step, b - step]
}

impl<'a> Tidy<'a> {
    pub fn new(router: &Router<'a>) -> Tidy<'a> {
        let task = router.task;
        let mut t = Tidy { task, world: World::new(task), strands: Vec::new(), vias: Vec::new() };
        for (net, route) in router.routes.iter().enumerate() {
            t.take(router, net as u32, &route.wires);
        }
        for v in &t.vias {
            t.world.add(via_piece(task, v));
        }
        for s in &mut t.strands {
            s.handles = add_pieces(&mut t.world, s);
        }
        t
    }

    /// Cuts the wires of a net where others join them.
    fn take(&mut self, router: &Router<'a>, net: u32, wires: &[Wire]) {
        let task = self.task;
        let n = &task.nets[net as usize];
        let Some(class) = task.classes.get(n.class) else { return };
        let sheet = router.maps.grid.sheet;
        let via_map = router.maps.via_of[n.class] as usize;
        let mut count: HashMap<u32, u32> = HashMap::new();
        let mut vias: BTreeMap<u32, Vec2> = BTreeMap::new();
        for w in wires {
            w.nodes.iter().for_each(|&i| *count.entry(i).or_default() += 1);
            for s in w.nodes.windows(2).filter(|s| s[0] as usize / sheet != s[1] as usize / sheet) {
                let at = s[0] as usize % sheet;
                vias.insert(at as u32, router.maps.via_place(via_map, at));
            }
            // The ends hold on to what they end on.
            for end in [w.nodes[0], w.nodes[w.nodes.len() - 1]] {
                *count.entry(end).or_default() += 1;
            }
        }
        self.vias.extend(vias.values().map(|&at| PlacedVia { net, at, half: class.via.width / 2.0, drill: class.via.drill }));
        for w in wires {
            // A track that ends on a via or runs over one goes to its middle.
            let place = |i: u32| {
                let at = i as usize % sheet;
                vias.get(&(at as u32)).copied().unwrap_or_else(|| router.maps.place(i as usize / sheet, at))
            };
            let mut points = vec![place(w.nodes[0])];
            let first_layer = w.nodes[0] as usize / sheet;
            if let Some(c) = self.pin_center(w.pins[0], class.width) {
                self.link(net, first_layer, &mut points, c);
                points.reverse();
            }
            for (k, (s, &thin)) in w.nodes.windows(2).zip(&w.thin).enumerate() {
                let (from, to) = (s[0] as usize / sheet, s[1] as usize / sheet);
                let half = if thin { n.neck } else { class.width } / 2.0;
                if from != to {
                    let half = if k > 0 && w.thin[k - 1] { n.neck } else { class.width } / 2.0;
                    self.push(net, from, half, std::mem::take(&mut points));
                    points = vec![place(s[1])];
                    continue;
                }
                points.push(place(s[1]));
                let next_thin = w.thin.get(k + 1).copied().unwrap_or(thin);
                let is_joint = count[&s[1]] > 1 || vias.contains_key(&(s[1] % sheet as u32));
                if (is_joint || next_thin != thin) && k + 2 < w.nodes.len() {
                    let last = points[points.len() - 1];
                    self.push(net, from, half, std::mem::replace(&mut points, vec![last]));
                }
            }
            let last = w.nodes[w.nodes.len() - 1];
            let layer = last as usize / sheet;
            if let Some(c) = self.pin_center(w.pins[1], class.width) {
                self.link(net, layer, &mut points, c);
            }
            let half = if w.thin.last() == Some(&true) { n.neck } else { class.width } / 2.0;
            self.push(net, layer, half, points);
        }
    }

    /// Where tracks to a pin end. Large pads may be entered anywhere.
    fn pin_center(&self, pin: Option<u32>, width: f64) -> Option<Vec2> {
        let pin = &self.task.pins[pin? as usize];
        (pin.is_pad && pin.width < 4.0 * width).then_some(pin.center)
    }

    fn link(&self, _net: u32, _layer: usize, points: &mut Vec<Vec2>, center: Vec2) {
        points.push(center);
    }

    fn push(&mut self, net: u32, layer: usize, half: f64, points: Vec<Vec2>) {
        let points = crate::route::straightened(points);
        if points.len() > 1 {
            self.strands.push(Strand { net, layer, half, points, handles: Vec::new() });
        }
    }

    /// Shortens all tracks until that does not help any more.
    pub fn run(&mut self) {
        let mut busy: Vec<usize> = (0..self.strands.len()).collect();
        for _ in 0..8 {
            busy.retain(|&i| self.shorten(i));
            if busy.is_empty() {
                break;
            }
        }
    }

    /// Pieces that are too close to others, and by how much.
    pub fn faults(&self) -> Vec<(Piece, f64)> {
        let mut out = Vec::new();
        for s in &self.strands {
            out.extend(s.points.windows(2).map(|w| track_piece(s, w[0], w[1])));
        }
        out.extend(self.vias.iter().map(|v| via_piece(self.task, v)));
        let missing = out.into_iter().filter_map(|p| {
            if p.drill > 0.0 {
                // It would find itself.
                return None;
            }
            let m = self.world.missing(&p, true);
            (m > crate::task::SLACK).then_some((p, m))
        });
        missing.collect()
    }

    fn shorten(&mut self, i: usize) -> bool {
        let mut s = self.strands[i].clone();
        for h in s.handles.drain(..) {
            self.world.remove(h);
        }
        let before = s.points.clone();
        // What does not fit yet may stay, but nothing new that does not fit is added.
        for _ in 0..20 {
            let cut = self.cut_corners(&mut s);
            let slid = self.slide_sides(&mut s);
            if !cut && !slid {
                break;
            }
        }
        s.handles = add_pieces(&mut self.world, &s);
        let changed = s.points != before;
        self.strands[i] = s;
        changed
    }

    fn fits(&self, s: &Strand, points: &[Vec2]) -> bool {
        points.windows(2).all(|w| w[0] == w[1] || self.world.fits(&track_piece(s, w[0], w[1])))
    }

    /// What a part of a track costs, with a lot added where it does not fit.
    fn full_cost(&self, s: &Strand, points: &[Vec2]) -> f64 {
        cost(points, s.half)
    }

    /// Replaces parts of a track by ones with one corner.
    fn cut_corners(&self, s: &mut Strand) -> bool {
        let mut changed = false;
        let mut i = 0;
        while i + 1 < s.points.len() {
            let mut j = s.points.len() - 1;
            while j > i {
                let (a, b) = (s.points[i], s.points[j]);
                // Corners next to the part count as well.
                let from = i.saturating_sub(1);
                let to = (j + 2).min(s.points.len());
                let old = self.full_cost(s, &s.points[from..to]);
                let was_bad = !self.fits(s, &s.points[i..=j]);
                let mut best: Option<(f64, Vec<Vec2>)> = None;
                for elbow in elbows(a, b) {
                    let mut middle = vec![a];
                    if (elbow - a).length() > 1.0 && (elbow - b).length() > 1.0 {
                        middle.push(elbow);
                    }
                    middle.push(b);
                    let mut all = s.points[from..i].to_vec();
                    all.extend_from_slice(&middle);
                    all.extend_from_slice(&s.points[j + 1..to]);
                    let new = self.full_cost(s, &all);
                    if (new < old - 1.0 || was_bad) && best.as_ref().is_none_or(|b| new < b.0) && self.fits(s, &middle) {
                        best = Some((new, middle));
                    }
                }
                if let Some((_, middle)) = best {
                    s.points.splice(i..=j, middle);
                    s.points = crate::route::straightened(std::mem::take(&mut s.points));
                    changed = true;
                    j = s.points.len();
                    if i + 1 >= j {
                        break;
                    }
                }
                j -= 1;
            }
            i += 1;
        }
        changed
    }

    /// Moves sides of a track sideways as far as that makes it shorter.
    fn slide_sides(&self, s: &mut Strand) -> bool {
        let mut changed = false;
        let mut k = 0;
        while k + 3 < s.points.len() {
            let [a, b, c, d] = [s.points[k], s.points[k + 1], s.points[k + 2], s.points[k + 3]];
            k += 1;
            let side = c - b;
            let long = side.length();
            if long < 1.0 {
                continue;
            }
            let across = Vec2::new(-side.y, side.x).scaled(1.0 / long);
            let (up, down) = ((a - b).dot(across), (d - c).dot(across));
            // Both neighbours must lie on the same side, or moving only shifts length around.
            if up * down <= 0.0 {
                continue;
            }
            let far = up.abs().min(down.abs());
            let moved = |by: f64| {
                let b = b + (a - b).scaled(by / up.abs());
                let c = c + (d - c).scaled(by / down.abs());
                [a, b, c, d]
            };
            let from = (k - 1).saturating_sub(1);
            let to = (k + 4).min(s.points.len());
            let whole = |four: [Vec2; 4]| {
                let mut all = s.points[from..k - 1].to_vec();
                all.extend(four);
                all.extend_from_slice(&s.points[k + 3..to]);
                crate::route::straightened(all)
            };
            let old = self.full_cost(s, &s.points[from..to]);
            let mut good = 0.0;
            let works = |by: f64| {
                let four = moved(by);
                let turns_back = (four[2] - four[1]).dot(side) < 0.0;
                !turns_back && self.fits(s, &four)
            };
            if works(far) {
                good = far;
            } else {
                let (mut low, mut high) = (0.0, far);
                while high - low > 2_000.0 {
                    let middle = (low + high) / 2.0;
                    if works(middle) {
                        low = middle;
                        good = middle;
                    } else {
                        high = middle;
                    }
                }
            }
            if good < 1_000.0 && good < far {
                continue;
            }
            let four = moved(good);
            if self.full_cost(s, &whole(four)) < old - 10.0 {
                s.points.splice(k - 1..k + 3, four);
                s.points = crate::route::straightened(std::mem::take(&mut s.points));
                changed = true;
                k = k.saturating_sub(2);
            }
        }
        changed
    }
}

fn track_piece(s: &Strand, a: Vec2, b: Vec2) -> Piece {
    Piece { net: s.net, layers: 1 << s.layer, a, b, half: s.half, drill: 0.0 }
}

fn via_piece(task: &Task, v: &PlacedVia) -> Piece {
    let layers = (1u32 << task.layers.len()) - 1;
    Piece { net: v.net, layers, a: v.at, b: v.at, half: v.half, drill: v.drill }
}

fn add_pieces(world: &mut World<'_>, s: &Strand) -> Vec<Handle> {
    s.points.windows(2).map(|w| world.add(track_piece(s, w[0], w[1]))).collect()
}
