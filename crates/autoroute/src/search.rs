//! Finds the cheapest way for one connection through the grid.

use crate::grid::{BLOCKED, FREE, Maps, STEP_BITS, STEPS, USE_BITS};
use crate::plane::Islands;

/// What things cost, in steps of the grid.
#[derive(Clone, Debug)]
pub struct Costs {
    pub via: f32,
    /// For each layer, a step across, down, and diagonally.
    pub layers: Vec<[f32; 3]>,
    /// How much worse a track is that is thinner than wanted.
    pub neck: f32,
    /// How much worse each net in the way makes a point. Infinite if nets must not be crossed.
    pub conflict: f32,
}

/// Where a search may start or end, with what it costs to get there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Port {
    /// Counts through all layers.
    pub node: u32,
    pub cost: f32,
}

/// The part of the grid to look at: first column and row, and the ones after the last.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Window {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Way {
    /// From start to end. Two nodes at the same point on different layers are a via.
    pub nodes: Vec<u32>,
    pub cost: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Node {
    cost: f32,
    /// The search it was reached in, and in the lowest bits how: a step in one of eight
    /// directions, [`START`], or a via from layer `how - VIA`.
    mark: u32,
}

const HOW: u32 = 0x3f;
const START: u32 = 8;
const VIA: u32 = 16;
/// Extra cost for turning by 0, 45, 90, 135 and 180 degrees.
const TURN: [f32; 5] = [0.0, 0.2, 1.5, 8.0, f32::INFINITY];

/// Room for searches, kept from one to the next.
#[derive(Default)]
pub struct Scratch {
    nodes: Vec<Node>,
    /// The search in which a node is an end, and its cost.
    ends: Vec<(u32, f32)>,
    heap: Heap,
    round: u32,
    pub visited: u64,
}

/// A heap with the least first. Four children for each node, as that is kinder to the cache.
#[derive(Default)]
struct Heap(Vec<(f32, u32)>);

impl Heap {
    #[inline]
    fn push(&mut self, item: (f32, u32)) {
        let mut i = self.0.len();
        self.0.push(item);
        while i > 0 {
            let up = (i - 1) / 4;
            if self.0[up].0 <= item.0 {
                break;
            }
            self.0[i] = self.0[up];
            i = up;
        }
        self.0[i] = item;
    }

    #[inline]
    fn pop(&mut self) -> Option<(f32, u32)> {
        let last = self.0.pop()?;
        let Some(&first) = self.0.first() else { return Some(last) };
        let len = self.0.len();
        let mut i = 0;
        loop {
            let child = 4 * i + 1;
            if child >= len {
                break;
            }
            let mut least = child;
            for c in child + 1..(child + 4).min(len) {
                if self.0[c].0 < self.0[least].0 {
                    least = c;
                }
            }
            if self.0[least].0 >= last.0 {
                break;
            }
            self.0[i] = self.0[least];
            i = least;
        }
        self.0[i] = last;
        Some(first)
    }
}

#[inline]
fn octile(dx: i32, dy: i32) -> f32 {
    let (dx, dy) = (dx.abs() as f32, dy.abs() as f32);
    dx.max(dy) + 0.414_213_56 * dx.min(dy)
}

/// The factor for a track of a net through a cell, or infinity.
#[inline]
fn factor(cell: u32, net: u32, conflict: f32) -> f32 {
    let owner = cell & BLOCKED;
    if owner != FREE && owner != net {
        return f32::INFINITY;
    }
    let others = cell >> USE_BITS;
    if others == 0 { 1.0 } else { 1.0 + conflict * others as f32 }
}

/// The factor for a step of a net between two neighbours, and whether the track has to be thin.
/// `d` is the direction in [`STEPS`], and the nodes count through all layers.
#[inline]
fn step_factor(cells: (&[u32], &[u32]), net: u32, costs: &Costs, here: usize, there: usize, d: usize) -> (f32, bool) {
    let step = 1u32 << (STEP_BITS + (d as u32 & 3));
    let wall = if d < 4 { here } else { there };
    let mut f = f32::INFINITY;
    // Where it comes from there may only have been room for a thin track.
    if cells.0[wall] & step == 0 {
        f = factor(cells.0[there], net, costs.conflict).max(factor(cells.0[here], net, costs.conflict));
    }
    if f > costs.neck && cells.1[wall] & step == 0 {
        let thin = costs.neck * factor(cells.1[there], net, costs.conflict);
        if thin < f {
            return (thin, true);
        }
    }
    (f, false)
}

/// For each step of a way, whether the track has to be thin there. Its own net must not be counted
/// in the maps.
pub fn thin_steps(maps: &Maps, net: u32, costs: &Costs, nodes: &[u32]) -> Vec<bool> {
    let grid = &maps.grid;
    let (wide, neck) = maps.of_net[net as usize];
    let cells = (&maps.tracks[wide as usize].cells[..], &maps.tracks[neck as usize].cells[..]);
    let thin = nodes.windows(2).map(|w| {
        let (a, b) = (w[0] as usize, w[1] as usize);
        if a / grid.sheet != b / grid.sheet {
            return false;
        }
        let place = |i: usize| ((i % grid.sheet % grid.columns) as i32, (i % grid.sheet / grid.columns) as i32);
        let ((ax, ay), (bx, by)) = (place(a), place(b));
        let d = STEPS.iter().position(|&s| s == (bx - ax, by - ay));
        d.is_some_and(|d| step_factor(cells, net, costs, a, b, d).1)
    });
    thin.collect()
}

pub struct Query<'a> {
    pub maps: &'a Maps,
    pub net: u32,
    pub class: usize,
    pub costs: &'a Costs,
    pub starts: &'a [Port],
    pub ends: &'a [Port],
    pub window: Window,
    /// Own vias. Others must not be too close to them.
    pub vias: &'a [u32],
    pub via_distance: f64,
    /// The copper of planes, and which pieces of it are an end.
    pub islands: Option<(&'a Islands, &'a [bool])>,
}

impl Query<'_> {
    pub fn run(&self, s: &mut Scratch) -> Option<Way> {
        let (maps, grid) = (self.maps, &self.maps.grid);
        let Window { x0, y0, x1, y1 } = self.window;
        let (w, h) = (x1 - x0, y1 - y0);
        let size = w * h * grid.layers;
        if s.nodes.len() < size {
            s.nodes.resize(size, Node::default());
            s.ends.resize(size, (0, 0.0));
        }
        s.round += 1;
        if s.round >= u32::MAX >> 7 {
            s.nodes.fill(Node::default());
            s.ends.fill((0, 0.0));
            s.round = 1;
        }
        let round = s.round;
        s.heap.0.clear();
        let local = |node: u32| -> Option<usize> {
            let node = node as usize;
            let (layer, i) = (node / grid.sheet, node % grid.sheet);
            let (x, y) = (i % grid.columns, i / grid.columns);
            let is_in = (x0..x1).contains(&x) && (y0..y1).contains(&y);
            is_in.then(|| (layer * h + y - y0) * w + x - x0)
        };
        let (mut left, mut top, mut right, mut bottom) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for e in self.ends {
            let Some(i) = local(e.node) else { continue };
            s.ends[i] = (round, e.cost);
            let (x, y) = ((i % w) as i32, (i / w % h) as i32);
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x), bottom.max(y));
        }
        if self.islands.is_some() {
            (left, top, right, bottom) = (0, 0, w as i32, h as i32);
        }
        if left > right {
            return None;
        }
        let least = self.costs.layers.iter().flat_map(|l| [l[0], l[1], l[2]]).fold(f32::INFINITY, f32::min);
        let guess = |x: i32, y: i32| {
            let dx = (left - x).max(x - right).max(0);
            let dy = (top - y).max(y - bottom).max(0);
            least * octile(dx, dy)
        };
        for p in self.starts {
            let Some(i) = local(p.node) else { continue };
            let node = &mut s.nodes[i];
            if node.mark >> 7 != round || p.cost < node.cost {
                *node = Node { cost: p.cost, mark: round << 7 | START };
                s.heap.push((p.cost + guess((i % w) as i32, (i / w % h) as i32), i as u32));
            }
        }

        let (wide, neck) = maps.of_net[self.net as usize];
        let (wide, neck) = (&maps.tracks[wide as usize].cells[..], &maps.tracks[neck as usize].cells[..]);
        let via_map = maps.via_of[self.class] as usize;
        let via_cells = &maps.vias[via_map].cells[..];
        let conflict = self.costs.conflict;
        const DONE: u32 = 1 << 6;
        let mut best = (f32::INFINITY, u32::MAX);
        while let Some((total, i)) = s.heap.pop() {
            if total >= best.0 {
                break;
            }
            let i = i as usize;
            let node = s.nodes[i];
            if node.mark & DONE != 0 {
                continue;
            }
            s.nodes[i].mark |= DONE;
            s.visited += 1;
            if s.ends[i].0 == round {
                let cost = node.cost + s.ends[i].1;
                if cost < best.0 {
                    best = (cost, i as u32);
                }
            }
            let (layer, lx, ly) = (i / (w * h), i % w, i / w % h);
            let (x, y) = (lx + x0, ly + y0);
            if let Some((islands, ends)) = self.islands
                && islands.at(layer, x, y).is_some_and(|i| ends[i as usize])
                && node.cost < best.0
            {
                best = (node.cost, i as u32);
            }
            let here = layer * grid.sheet + y * grid.columns + x;
            let how = node.mark & HOW;
            let costs = &self.costs.layers[layer];
            for (d, &(dx, dy)) in STEPS.iter().enumerate() {
                let turn = if how < 8 {
                    let t = (d as i32 - how as i32).unsigned_abs() as usize;
                    TURN[t.min(8 - t)]
                } else {
                    0.0
                };
                if turn == f32::INFINITY {
                    continue;
                }
                let (nx, ny) = (lx as i32 + dx, ly as i32 + dy);
                if nx < 0 || ny < 0 || nx as usize >= w || ny as usize >= h {
                    continue;
                }
                let n = (layer * h + ny as usize) * w + nx as usize;
                let old = s.nodes[n];
                if old.mark >> 7 == round && (old.mark & DONE != 0 || old.cost <= node.cost) {
                    continue;
                }
                let there = (here as i64 + dy as i64 * grid.columns as i64 + dx as i64) as usize;
                let (f, _) = step_factor((wide, neck), self.net, self.costs, here, there, d);
                if f == f32::INFINITY {
                    continue;
                }
                let history = maps.history[maps.history_at(layer, (nx as usize) + x0, (ny as usize) + y0)];
                let axis = [0, 2, 1, 2][d & 3];
                let long = if axis == 2 { std::f32::consts::SQRT_2 } else { 1.0 };
                let cost = node.cost + long * costs[axis] * f * (1.0 + history) + turn;
                if old.mark >> 7 != round || cost < old.cost {
                    s.nodes[n] = Node { cost, mark: round << 7 | d as u32 };
                    s.heap.push((cost + guess(nx, ny), n as u32));
                }
            }
            // Vias next to each other on the same way make no sense.
            if how < VIA {
                let at = y * grid.columns + x;
                let f = factor(via_cells[at], self.net, conflict);
                if f == f32::INFINITY || !self.keeps_from_own_vias(via_map, at) {
                    continue;
                }
                let history = maps.history[maps.history_at(grid.layers, x, y)];
                let cost = node.cost + self.costs.via * (1.0 + history) + (f - 1.0) * self.costs.via.max(4.0);
                for l in (0..grid.layers).filter(|&l| l != layer) {
                    let n = i % (w * h) + l * w * h;
                    let old = s.nodes[n];
                    if old.mark >> 7 == round && old.cost <= cost {
                        continue;
                    }
                    let there = l * grid.sheet + at;
                    let owner = neck[there] & BLOCKED;
                    if owner != FREE && owner != self.net {
                        continue;
                    }
                    s.nodes[n] = Node { cost, mark: round << 7 | (VIA + layer as u32) };
                    s.heap.push((cost + guess(lx as i32, ly as i32), n as u32));
                }
            }
        }
        if best.1 == u32::MAX {
            return None;
        }
        let mut nodes = Vec::new();
        let mut i = best.1 as usize;
        loop {
            let (layer, lx, ly) = (i / (w * h), i % w, i / w % h);
            nodes.push((layer * grid.sheet + (ly + y0) * grid.columns + lx + x0) as u32);
            match s.nodes[i].mark & HOW {
                START => break,
                how if how >= VIA => i = i % (w * h) + (how - VIA) as usize * w * h,
                how => {
                    let (dx, dy) = STEPS[how as usize];
                    i = (i as i64 - dx as i64 - dy as i64 * w as i64) as usize;
                }
            }
        }
        nodes.reverse();
        Some(Way { nodes, cost: best.0 })
    }

    /// Whether a new via is far enough from the net's other vias. Using one again is fine.
    fn keeps_from_own_vias(&self, map: usize, at: usize) -> bool {
        let p = self.maps.via_place(map, at);
        self.vias.iter().all(|&v| v as usize == at || (self.maps.via_place(map, v as usize) - p).length() >= self.via_distance)
    }
}
