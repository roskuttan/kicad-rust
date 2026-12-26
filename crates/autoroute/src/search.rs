//! Finds the cheapest way for one connection through the grid.

use crate::grid::{BLOCKED, FREE, Maps, STEP_BITS, STEPS};
use crate::guide::Guide;
use crate::own::Own;
use crate::plane::Islands;
use crate::price::Prices;

/// What things cost, in steps of the grid.
#[derive(Clone, Debug)]
pub struct Costs {
    pub via: f32,
    /// For each layer, a step across, down, and diagonally.
    pub layers: Vec<[f32; 3]>,
    /// How much worse each net in the way makes a point. Infinite if nets must not be crossed.
    pub conflict: f32,
}

/// Where a search may start or end, with what it costs to get there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Port {
    /// Counts through all layers.
    pub node: u32,
    pub cost: f32,
    /// For a pair, on which side its positive line is, seen from the pads there.
    pub side: bool,
}

/// The part of the grid to look at: first column and row, and the ones after the last. It starts
/// with a whole [`SQUARE`](crate::grid::SQUARE).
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
    /// directions, [`START`], or a via from level `how - VIA`.
    mark: u32,
}

/// Of a mark, how a node was reached, whether it is done, and where the number of the search starts.
const HOW: u32 = 0xff;
const DONE: u32 = 1 << 8;
const ROUND: u32 = 9;
const START: u32 = 8;
const VIA: u32 = 16;
/// In the queue, stands for all vias from a node.
const VIAS: u32 = 1 << 31;
/// Extra cost for turning by 0, 45, 90, 135 and 180 degrees.
const TURN: [f32; 5] = [0.0, 0.2, 1.5, 8.0, f32::INFINITY];
/// The same for pairs that turn at their vias.
const TURN_AT_VIAS: [f32; 5] = [0.0, 0.5, 3.0, 12.0, 20.0];

static EA: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| std::env::var("EA").ok().and_then(|v| v.parse().ok()).unwrap_or(1.02));
static EB: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| std::env::var("EB").ok().and_then(|v| v.parse().ok()).unwrap_or(2.0));
/// How much worse a small via is than the usual one.
pub const SMALL_VIA: f32 = 1.3;

/// Room for searches, kept from one to the next.
#[derive(Default)]
pub struct Scratch {
    nodes: Vec<Node>,
    /// The search in which a node is an end, and its cost.
    ends: Vec<(u32, f32)>,
    /// For each place, the least cost with which vias from there were looked at, and in which search.
    hubs: Vec<(u32, f32)>,
    heap: Queue,
    pub guide: Guide,
    round: u32,
    pub visited: u64,
    pub searches: u64,
    pub path: u64,
    pub t_guide: u64,
    pub t_search: u64,
}

/// Gives the least first, or nearly: things are sorted into buckets by cost. What is added while it
/// is running should not cost less than what came out last, or else it comes next.
pub struct Queue {
    buckets: Vec<Vec<(f32, u32)>>,
    /// The bucket that is being emptied, and the cost that it starts with.
    now: usize,
    floor: f32,
    /// What costs more than the last bucket has.
    far: Vec<(f32, u32)>,
    left: usize,
}

impl Default for Queue {
    fn default() -> Queue {
        Queue { buckets: vec![Vec::new(); Queue::COUNT], now: 0, floor: 0.0, far: Vec::new(), left: 0 }
    }
}

impl Queue {
    const COUNT: usize = 1024;
    /// How much of the cost goes into one bucket.
    const WIDTH: f32 = 0.25;

    pub fn clear(&mut self) {
        if self.left > 0 {
            self.buckets.iter_mut().for_each(Vec::clear);
        }
        self.far.clear();
        (self.now, self.floor, self.left) = (0, 0.0, 0);
    }

    #[inline]
    pub fn push(&mut self, item: (f32, u32)) {
        let i = ((item.0 - self.floor) * (1.0 / Queue::WIDTH)) as usize;
        if i >= Queue::COUNT {
            self.far.push(item);
            return;
        }
        self.left += 1;
        self.buckets[i.max(self.now)].push(item);
    }

    fn extend(&mut self, items: Option<(f32, u32)>) {
        items.into_iter().for_each(|i| self.push(i));
    }

    #[inline]
    pub fn pop(&mut self) -> Option<(f32, u32)> {
        if self.left == 0 {
            // Starts again with what was too far away.
            if self.far.is_empty() {
                return None;
            }
            self.now = 0;
            self.floor = self.far.iter().fold(f32::INFINITY, |m, i| m.min(i.0));
            for item in std::mem::take(&mut self.far) {
                self.push(item);
            }
        }
        while self.buckets[self.now].is_empty() {
            self.now += 1;
        }
        self.left -= 1;
        self.buckets[self.now].pop()
    }
}

/// The cells of a map as one net sees them, to which its own copper is no obstacle.
#[derive(Clone, Copy)]
struct View<'a> {
    cells: &'a [u32],
    own: &'a Own,
    /// Where the bits of the map start in `own`.
    bits: usize,
    net: u32,
    conflict: f32,
}

impl<'a> View<'a> {
    fn of_tracks(q: &Query<'a>, map: u16) -> View<'a> {
        let (own, bits) = (q.own, q.own.of_tracks(map as usize));
        View { cells: &q.maps.tracks[map as usize].cells, own, bits, net: q.net, conflict: q.costs.conflict }
    }

    /// The factor for a track of the net through a cell, or infinity.
    #[inline]
    fn factor(&self, i: usize) -> f32 {
        let cell = self.cells[i];
        let owner = cell & BLOCKED;
        if owner != FREE && owner != self.net {
            return f32::INFINITY;
        }
        let others = self.own.others(cell, self.bits + i);
        if others == 0 { 1.0 } else { 1.0 + self.conflict * others as f32 }
    }

    /// Whether something that does not move is in the way of a step between two cells that are free.
    #[inline]
    fn is_shut(&self, here: usize, there: usize, d: usize) -> bool {
        self.cells[if d < 4 { here } else { there }] & 1 << (STEP_BITS + (d as u32 & 3)) != 0
    }
}

/// The factor for a step of a net between two neighbours, and whether the track has to be thin.
/// `d` is the direction in [`STEPS`], and the nodes count through all layers.
#[inline]
fn step_factor((wide, neck): (View<'_>, View<'_>), thinner: f32, here: usize, there: usize, d: usize) -> (f32, bool) {
    let mut f = f32::INFINITY;
    // Where it comes from there may only have been room for a thin track.
    if !wide.is_shut(here, there, d) {
        f = wide.factor(there).max(wide.factor(here));
    }
    if f > thinner && !neck.is_shut(here, there, d) {
        let thin = thinner * neck.factor(there);
        if thin < f {
            return (thin, true);
        }
    }
    (f, false)
}

#[derive(Clone, Copy)]
pub struct Query<'a> {
    pub maps: &'a Maps,
    pub own: &'a Own,
    pub net: u32,
    pub class: usize,
    pub costs: &'a Costs,
    pub prices: &'a Prices,
    pub starts: &'a [Port],
    pub ends: &'a [Port],
    pub window: Window,
    /// Own vias. Others must not be too close to them.
    pub vias: &'a [u32],
    pub via_distance: f64,
    pub planes: Option<Planes<'a>>,
    /// Whether this is for two lines side by side, which cannot easily turn at vias. They must not
    /// cross, so the positive one leaves on one side and arrives on the other, seen from the pads
    /// there, or they change sides at a via. For that, there is a copy of all layers for each side at
    /// the start, and two more for what comes after a via.
    pub is_pair: bool,
    /// Layers that must not be used.
    pub barred: u32,
}

/// The copper of a net's planes, and which pieces of it are a start or an end.
#[derive(Clone, Copy)]
pub struct Planes<'a> {
    pub islands: &'a Islands,
    pub starts: &'a [bool],
    pub ends: &'a [bool],
}

impl Query<'_> {
    fn views(&self) -> (View<'_>, View<'_>) {
        let (wide, neck) = self.maps.of_net[self.net as usize];
        (View::of_tracks(self, wide), View::of_tracks(self, neck))
    }

    /// Of the usual and the small vias.
    fn via_views(&self) -> [View<'_>; 2] {
        let view = |k: usize| {
            let map = self.maps.via_of[self.class][k] as usize;
            View { cells: &self.maps.vias[map].cells, own: self.own, bits: self.own.of_vias(k == 1), net: self.net, conflict: self.costs.conflict }
        };
        [view(0), view(1)]
    }

    /// The factor for a via, and whether it has to be a small one.
    #[inline]
    fn via_factor(&self, views: &[View<'_>; 2], at: usize) -> (f32, bool) {
        let f = views[0].factor(at);
        if f <= SMALL_VIA {
            return (f, false);
        }
        let small = SMALL_VIA * views[1].factor(at);
        if small < f { (small, true) } else { (f, false) }
    }

    /// For each step of a way, whether the track has to be thin there, or the via small.
    pub fn thin_steps(&self, nodes: &[u32]) -> Vec<bool> {
        let grid = &self.maps.grid;
        let (views, vias) = (self.views(), self.via_views());
        let thin = nodes.windows(2).map(|w| {
            let (a, b) = (w[0] as usize, w[1] as usize);
            if a / grid.sheet != b / grid.sheet {
                return self.via_factor(&vias, a % grid.sheet).1;
            }
            let place = |i: usize| ((i % grid.sheet % grid.columns) as i32, (i % grid.sheet / grid.columns) as i32);
            let ((ax, ay), (bx, by)) = (place(a), place(b));
            let d = STEPS.iter().position(|&s| s == (bx - ax, by - ay));
            d.is_some_and(|d| step_factor(views, self.maps.narrow[self.net as usize], a, b, d).1)
        });
        thin.collect()
    }

    pub fn run(&self, s: &mut Scratch) -> Option<Way> {
        let mut guide = std::mem::take(&mut s.guide);
        let t0 = std::time::Instant::now();
        let is_possible = guide.find(self);
        s.t_guide += t0.elapsed().as_micros() as u64;
        let t0 = std::time::Instant::now();
        // Where nets must not cross, a way that is still not found after a long time is not worth it.
        const LONG: u64 = 400_000;
        let most = if self.costs.conflict.is_finite() { u64::MAX } else { LONG };
        let before = s.visited;
        let way = if is_possible { self.search(s, Some(&mut guide), most) } else { None };
        s.guide = guide;
        s.t_search += t0.elapsed().as_micros() as u64;
        s.searches += 1;
        if std::env::var("BIG").is_ok() {
            let best = self.starts.iter().map(|p| { let (l, i) = (p.node as usize / self.maps.grid.sheet, p.node as usize % self.maps.grid.sheet); let (x, y) = (i % self.maps.grid.columns, i / self.maps.grid.columns); if x < self.window.x0 || y < self.window.y0 || x >= self.window.x1 || y >= self.window.y1 { f32::INFINITY } else { p.cost + s.guide.left(l, x - self.window.x0, y - self.window.y0) } }).fold(f32::INFINITY, f32::min);
            if let Some(w) = &way {
                let grid = &self.maps.grid;
                let (views, vias) = (self.views(), self.via_views());
                let (mut base, mut conf, mut hist, mut via, mut turns) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
                let mut last = None;
                let mut guide_sum = 0.0f32;
                for p in w.nodes.windows(2) {
                    let (a, b) = (p[0] as usize, p[1] as usize);
                    let (la, lb) = (a / grid.sheet, b / grid.sheet);
                    let xy = |i: usize| ((i % grid.sheet % grid.columns) as i32, (i % grid.sheet / grid.columns) as i32);
                    let ((ax, ay), (bx, by)) = (xy(a), xy(b));
                    if la != lb {
                        let (f, _) = self.via_factor(&vias, a % grid.sheet);
                        let h = self.maps.history[self.maps.history_at(grid.layers, ax as usize, ay as usize)];
                        via += (self.costs.via + (f - 1.0) * self.costs.via.max(4.0)) * (1.0 + h);
                        last = None;
                        continue;
                    }
                    let d = STEPS.iter().position(|&s| s == (bx - ax, by - ay)).unwrap();
                    if let Some(l) = last { let t = (d as i32 - l as i32).unsigned_abs() as usize; turns += TURN[t.min(8 - t)]; }
                    last = Some(d);
                    let (f, _) = step_factor(views, self.maps.narrow[self.net as usize], a, b, d);
                    let h = self.maps.history[self.maps.history_at(la, bx as usize, by as usize)];
                    let axis = [0, 2, 1, 2][d & 3];
                    let long = if axis == 2 { std::f32::consts::SQRT_2 } else { 1.0 } * self.costs.layers[la][axis];
                    base += long; conf += long * (f - 1.0); hist += long * f * h;
                    let _ = &mut guide_sum;
                }
                println!("BIG net {} visited {} squares {} path {} cost {:.0} guessed {best:.0} base {base:.0} conf {conf:.0} hist {hist:.0} via {via:.0} turns {turns:.0} conflict {}", self.net, s.visited - before, s.guide.visited, w.nodes.len(), w.cost, self.costs.conflict);
            }
        }
        s.path += way.as_ref().map_or(0, |w| w.nodes.len() as u64);
        way
    }

    /// Whether not more than so many points can be reached from one of the sides, and the other
    /// side is not among them.
    pub fn is_shut_in(&self, s: &mut Scratch, few: u64) -> bool {
        let planes = self.planes.map(|p| Planes { starts: p.ends, ends: p.starts, ..p });
        let turned = Query { starts: self.ends, ends: self.starts, planes, ..*self };
        // A side with whole planes has more points than that anyway.
        let has_planes = |q: &Query<'_>| q.planes.is_some_and(|p| p.starts.contains(&true));
        [&turned, self].into_iter().filter(|q| !has_planes(q)).any(|q| {
            let before = s.visited;
            q.search(s, None, few).is_none() && s.visited - before < few
        })
    }

    /// Gives up after so many points.
    fn search(&self, s: &mut Scratch, mut guide: Option<&mut Guide>, most: u64) -> Option<Way> {
        let last = s.visited.saturating_add(most);
        let (maps, grid) = (self.maps, &self.maps.grid);
        let Window { x0, y0, x1, y1 } = self.window;
        let (w, h) = (x1 - x0, y1 - y0);
        let copies = if self.is_pair { 4 } else { 1 };
        let single = w * h * grid.layers;
        let size = copies * single;
        if s.nodes.len() < size {
            s.nodes.resize(size, Node::default());
            s.ends.resize(size, (0, 0.0));
        }
        if s.hubs.len() < w * h {
            s.hubs.resize(w * h, (0, 0.0));
        }
        s.round += 1;
        if s.round >= u32::MAX >> ROUND {
            s.nodes.fill(Node::default());
            s.ends.fill((0, 0.0));
            s.hubs.fill((0, 0.0));
            s.round = 1;
        }
        let round = s.round;
        s.heap.clear();
        let local = |node: u32| -> Option<usize> {
            let node = node as usize;
            let (layer, i) = (node / grid.sheet, node % grid.sheet);
            let (x, y) = (i % grid.columns, i / grid.columns);
            let is_in = (x0..x1).contains(&x) && (y0..y1).contains(&y);
            is_in.then(|| (layer * h + y - y0) * w + x - x0)
        };
        for e in self.ends {
            let Some(i) = local(e.node) else { continue };
            if !self.is_pair {
                s.ends[i] = (round, e.cost);
                continue;
            }
            let (same, other) = (e.side as usize, !e.side as usize);
            // Changing sides is not nice.
            for (copy, cost) in [(other, e.cost), (other + 2, e.cost), (same + 2, e.cost + self.costs.via)] {
                s.ends[i + copy * single] = (round, cost);
            }
        }
        /// What it still costs to get to the end from a point of the window.
        fn guess(guide: &Option<&mut Guide>, layer: usize, x: usize, y: usize) -> f32 {
            guide.as_ref().map_or(0.0, |g| g.left(layer, x, y))
        }
        let start = |s: &mut Scratch, guide: &Option<&mut Guide>, node: u32, cost: f32, side: bool| {
            let Some(i) = local(node) else { return true };
            let (layer, x, y) = (i / (w * h), i % w, i / w % h);
            if guide.as_ref().is_some_and(|g| g.is_far(layer, x, y)) {
                return false;
            }
            let i = if self.is_pair { i + side as usize * single } else { i };
            let node = &mut s.nodes[i];
            if node.mark >> ROUND != round || cost < node.cost {
                *node = Node { cost, mark: round << ROUND | START };
                s.heap.push((cost + guess(guide, layer, x, y), i as u32));
            }
            true
        };
        // Those that are much further away than others can wait.
        let mut waiting: Vec<&Port> = self.starts.iter().filter(|p| !start(s, &guide, p.node, p.cost, p.side)).collect();

        if let Some(planes) = &self.planes {
            for (layer, y, from, to) in planes.islands.runs(planes.starts).filter(|_| guide.is_none()) {
                (from..to).for_each(|x| _ = start(s, &guide, (layer * grid.sheet + y * grid.columns + x) as u32, 0.0, false));
            }
        }
        // The squares of the guide with starts on planes that are among the starts here.
        let mut squares = 0;
        let start_on_planes = |s: &mut Scratch, guide: &Option<&mut Guide>, squares: &mut usize| {
            let (Some(g), Some(planes)) = (guide, &self.planes) else { return };
            for &square in &g.on_planes[*squares..] {
                grid.in_square(square as usize, |cell| {
                    if planes.islands.at_cell(grid, cell).is_some_and(|k| planes.starts[k as usize]) {
                        start(s, guide, cell as u32, 0.0, false);
                    }
                });
            }
            *squares = g.on_planes.len();
        };
        start_on_planes(s, &guide, &mut squares);

        let (wide, neck) = self.views();
        let vias = self.via_views();
        let mut best = (f32::INFINITY, u32::MAX);
        let mut is_extended = false;
        loop {
            let next = s.heap.pop();
            let total = next.map_or(f32::INFINITY, |n| n.0);
            if let Some(g) = guide.as_mut().filter(|g| g.front < f32::INFINITY && total.min(best.0) > g.front * *crate::guide::WG) {
                // What is known about the rest of the way ends here.
                s.heap.extend(next);
                let to = if total < f32::INFINITY { total / *crate::guide::WG } else { g.front };
                g.extend(self, to * *EA + *EB);
                is_extended = true;
                waiting.retain(|p| !start(s, &guide, p.node, p.cost, p.side));
                start_on_planes(s, &guide, &mut squares);
                continue;
            }
            let Some((total, i)) = next else { break };
            if total >= best.0 || s.visited >= last {
                break;
            }
            if i & VIAS != 0 {
                self.look_at_vias(s, &guide, (i & !VIAS) as usize, &vias, &neck);
                continue;
            }
            let i = i as usize;
            let node = s.nodes[i];
            if node.mark & DONE != 0 {
                continue;
            }
            if is_extended {
                // It may be further than was known.
                let now = node.cost + guess(&guide, i / (w * h) % grid.layers, i % w, i / w % h);
                if now > total + 0.5 {
                    s.heap.push((now, i as u32));
                    continue;
                }
            }
            s.nodes[i].mark |= DONE;
            s.visited += 1;
            if s.ends[i].0 == round {
                let cost = node.cost + s.ends[i].1;
                if cost < best.0 {
                    best = (cost, i as u32);
                }
            }
            let (level, lx, ly) = (i / (w * h), i % w, i / w % h);
            let layer = level % grid.layers;
            let (x, y) = (lx + x0, ly + y0);
            if let Some(planes) = &self.planes
                && planes.islands.at(layer, x, y).is_some_and(|i| planes.ends[i as usize])
                && node.cost < best.0
            {
                best = (node.cost, i as u32);
            }
            let here = layer * grid.sheet + y * grid.columns + x;
            let how = node.mark & HOW;
            let costs = &self.costs.layers[layer];
            let before_via = if self.is_pair && how >= VIA { s.nodes[i % (w * h) + (how - VIA) as usize * w * h].mark & HOW } else { START };
            for (d, &(dx, dy)) in STEPS.iter().enumerate() {
                let turn = if how < 8 {
                    let t = (d as i32 - how as i32).unsigned_abs() as usize;
                    TURN[t.min(8 - t)]
                } else if before_via < 8 {
                    let t = (d as i32 - before_via as i32).unsigned_abs() as usize;
                    TURN_AT_VIAS[t.min(8 - t)]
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
                let n = (level * h + ny as usize) * w + nx as usize;
                let old = s.nodes[n];
                if old.mark >> ROUND == round && (old.mark & DONE != 0 || old.cost <= node.cost) {
                    continue;
                }
                let there = (here as i64 + dy as i64 * grid.columns as i64 + dx as i64) as usize;
                let (f, _) = step_factor((wide, neck), self.maps.narrow[self.net as usize], here, there, d);
                if f == f32::INFINITY {
                    continue;
                }
                let history = maps.history[maps.history_at(layer, (nx as usize) + x0, (ny as usize) + y0)];
                let axis = [0, 2, 1, 2][d & 3];
                let long = if axis == 2 { std::f32::consts::SQRT_2 } else { 1.0 };
                let cost = node.cost + long * costs[axis] * f * (1.0 + history) + turn;
                if old.mark >> ROUND != round || cost < old.cost {
                    s.nodes[n] = Node { cost, mark: round << ROUND | d as u32 };
                    s.heap.push((cost + guess(&guide, layer, nx as usize, ny as usize), n as u32));
                }
            }
            // Vias next to each other on the same way make no sense. And if they were looked at from
            // another layer that is cheaper to get to, the other layers are reached already.
            if how < VIA {
                if !self.is_pair {
                    let hub = &mut s.hubs[ly * w + lx];
                    if hub.0 == round && hub.1 <= node.cost {
                        continue;
                    }
                    *hub = (round, node.cost);
                }
                // Most are never worth a look, so for now it only notes the least that they may cost.
                let least = guide.as_ref().map_or(0.0, |g| g.least(lx, ly));
                s.heap.push((node.cost + self.costs.via + least, i as u32 | VIAS));
            }
        }
        if best.1 == u32::MAX {
            return None;
        }
        let mut nodes = Vec::new();
        let mut i = best.1 as usize;
        loop {
            let (layer, lx, ly) = (i / (w * h) % grid.layers, i % w, i / w % h);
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

    /// Goes on from a node to the other layers.
    fn look_at_vias(&self, s: &mut Scratch, guide: &Option<&mut Guide>, i: usize, vias: &[View<'_>; 2], neck: &View<'_>) {
        let (maps, grid, round) = (self.maps, &self.maps.grid, s.round);
        let Window { x0, y0, x1, y1 } = self.window;
        let (w, h) = (x1 - x0, y1 - y0);
        let (level, lx, ly) = (i / (w * h), i % w, i / w % h);
        let (layer, copy) = (level % grid.layers, level / grid.layers);
        let node = s.nodes[i];
        if !self.is_pair && s.hubs[ly * w + lx].1 < node.cost {
            return;
        }
        let (x, y) = (lx + x0, ly + y0);
        let at = y * grid.columns + x;
        let (f, _) = self.via_factor(vias, at);
        if f == f32::INFINITY || !self.keeps_from_own_vias(maps.via_of[self.class][0] as usize, at) {
            return;
        }
        if self.is_pair && self.has_via_near(&s.nodes, i, (w, h)) {
            return;
        }
        let history = maps.history[maps.history_at(grid.layers, x, y)];
        let cost = node.cost + (self.costs.via + (f - 1.0) * self.costs.via.max(4.0)) * (1.0 + history);
        let after = if self.is_pair { copy | 2 } else { copy };
        for l in (0..grid.layers).filter(|&l| l != layer && self.barred >> l & 1 == 0) {
            let n = i % (w * h) + (l + after * grid.layers) * w * h;
            let old = s.nodes[n];
            if old.mark >> ROUND == round && old.cost <= cost {
                continue;
            }
            let owner = neck.cells[l * grid.sheet + at] & BLOCKED;
            if owner != FREE && owner != self.net {
                continue;
            }
            s.nodes[n] = Node { cost, mark: round << ROUND | (VIA + level as u32) };
            s.heap.push((cost + guide.as_ref().map_or(0.0, |g| g.left(l, lx, ly)), n as u32));
        }
    }

    /// Whether the way to a node has a via that is too close to it for another one.
    fn has_via_near(&self, nodes: &[Node], node: usize, (w, h): (usize, usize)) -> bool {
        let step = self.maps.grid.step;
        let far = (self.via_distance / step).ceil() as usize;
        let mut i = node;
        for _ in 0..2 * far {
            let how = nodes[i].mark & HOW;
            if how >= VIA {
                let (dx, dy) = ((i % w).abs_diff(node % w) as f64, (i / w % h).abs_diff(node / w % h) as f64);
                return dx.hypot(dy) * step < self.via_distance + step;
            }
            if how == START {
                return false;
            }
            let (dx, dy) = STEPS[how as usize];
            i = (i as i64 - dx as i64 - dy as i64 * w as i64) as usize;
        }
        false
    }

    /// Whether a new via is far enough from the net's other vias. Using one again is fine.
    fn keeps_from_own_vias(&self, map: usize, at: usize) -> bool {
        let p = self.maps.via_place(map, at);
        let is_far = |d: ecad_geom::Vec2| d.x * d.x + d.y * d.y >= self.via_distance * self.via_distance;
        self.vias.iter().all(|&v| v as usize == at || is_far(self.maps.via_place(map, v as usize) - p))
    }
}
