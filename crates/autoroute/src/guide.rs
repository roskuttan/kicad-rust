//! A rough look at a search from its end, on squares of a few points each. It tells the search on
//! the points how far it still is to the end from everywhere, around all that is in the way.

use crate::grid::{SQUARE, STEPS};
use crate::price::Steps;
use crate::search::{Query, Queue, Window};

/// How many steps the distances may be too long, as they are from the middle of squares.
const ROUGH: f32 = 4.0;
fn env(n: &str, d: f32) -> f32 { std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }
static SA: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| env("SA", 1.0));
static SB: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| env("SB", 1.0));
pub static WG: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| env("WG", 1.0));
static SMOOTH: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| std::env::var("SM").ok().and_then(|v| v.parse().ok()).unwrap_or(3.0));
static RO: std::sync::LazyLock<f32> = std::sync::LazyLock::new(|| std::env::var("RO").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0));
/// How much more than the first way it looks at, as a factor and in steps.
const MORE: (f32, f32) = (1.15, 40.0);

#[derive(Clone, Copy, Default)]
struct Square {
    /// Twice the number of the search that it is from, and one more if it is done.
    round: u32,
    /// What it costs to the end.
    left: f32,
}

/// Room for the squares, kept from one search to the next.
#[derive(Default)]
pub struct Guide {
    squares: Vec<Square>,
    /// For each place, the last search in which vias from there were looked at, and the least that
    /// any layer costs there.
    hubs: Vec<(u32, f32)>,
    heap: Queue,
    round: u32,
    columns: usize,
    rows: usize,
    /// Ways to the starts over squares that were not reached cost at least this.
    pub front: f32,
    /// So far it goes.
    enough: f32,
    /// Squares of the window with starts, and the least that these cost by themselves.
    starts: Vec<(u32, f32)>,
    goal: Goal,
    /// Squares of the whole grid with starts on planes.
    pub on_planes: Vec<u32>,
    pub visited: u64,
}

/// Where the starts are, and what it costs at least to get there with nothing in the way.
#[derive(Clone, Copy, Default)]
struct Goal {
    /// The first and last column and row of squares.
    x: (u32, u32),
    y: (u32, u32),
    /// Across, down and diagonally over one square.
    costs: [f32; 3],
}

impl Goal {
    fn new(q: &Query<'_>, columns: usize, rows: usize, starts: &[(u32, f32)]) -> Goal {
        let least = |axis: usize| q.costs.layers.iter().map(|l| l[axis]).fold(f32::INFINITY, f32::min) * SQUARE as f32;
        let (across, down) = (least(0), least(1));
        let costs = [across, down, (least(2) * std::f32::consts::SQRT_2).min(across + down)];
        let has_planes = q.planes.as_ref().is_some_and(|p| p.starts.contains(&true));
        if has_planes || starts.is_empty() {
            return Goal { x: (0, u32::MAX), y: (0, u32::MAX), costs };
        }
        let mut goal = Goal { x: (u32::MAX, 0), y: (u32::MAX, 0), costs };
        for (i, _) in starts {
            let (x, y) = (i % columns as u32, i / columns as u32 % rows as u32);
            goal.x = (goal.x.0.min(x), goal.x.1.max(x));
            goal.y = (goal.y.0.min(y), goal.y.1.max(y));
        }
        goal
    }

    #[inline]
    fn far(&self, x: usize, y: usize) -> f32 {
        let far = |v: usize, side: (u32, u32)| (side.0.saturating_sub(v as u32) + (v as u32).saturating_sub(side.1)) as f32;
        let (x, y) = (far(x, self.x), far(y, self.y));
        x.min(y) * self.costs[2] + (x - y).max(0.0) * self.costs[0] + (y - x).max(0.0) * self.costs[1]
    }
}

impl Guide {
    #[inline]
    fn at(&self, layer: usize, x: usize, y: usize) -> Square {
        self.squares[(layer * self.rows + y / SQUARE) * self.columns + x / SQUARE]
    }

    /// The least that it costs from a point of the window to the end, more or less.
    #[inline]
    pub fn left(&self, layer: usize, x: usize, y: usize) -> f32 {
        let (column, row) = (x / SQUARE, y / SQUARE);
        let of = |column: usize, row: usize| {
            let s = self.squares[(layer * self.rows + row) * self.columns + column];
            if s.round == self.round + 1 { s.left } else { self.front - self.goal.far(column, row) }
        };
        let own = of(column, row);
        if *SMOOTH == 0.0 { return (own - *RO).max(0.0); }
        // Between the middle of this square and those next to it.
        let next = |i: usize, square: usize, count: usize| {
            let off = (i % SQUARE) as f32 / SQUARE as f32 - 0.375;
            let other = if off < 0.0 { square.saturating_sub(1) } else { (square + 1).min(count - 1) };
            (other, off.abs())
        };
        let ((c, fx), (r, fy)) = (next(x, column, self.columns), next(y, row, self.rows));
        let near = own + (of(c, row) - own) * fx;
        let far = of(column, r);
        let far = far + (of(c, r) - far) * fx;
        let left = near + (far - near) * fy;
        ((left.clamp(own - *SMOOTH, own + *SMOOTH) - *RO) * *WG).max(0.0)
    }

    /// The least that it costs to the end from any layer at a point of the window.
    #[inline]
    pub fn least(&self, x: usize, y: usize) -> f32 {
        let (x, y) = (x / SQUARE, y / SQUARE);
        let hub = self.hubs[y * self.columns + x];
        let least = if hub.0 == self.round { hub.1 } else { self.front - self.goal.far(x, y) };
        (least - *SMOOTH).max(0.0)
    }

    /// Whether a start is so far away that it need not be looked at.
    #[inline]
    pub fn is_far(&self, layer: usize, x: usize, y: usize) -> bool {
        self.at(layer, x, y).round != self.round + 1
    }

    /// Notes a way to a square of the window, if it is shorter than others and there is any room.
    #[inline]
    fn reach(&mut self, look: &Look<'_>, i: usize, cost: f32) {
        let s = &mut self.squares[i];
        if s.round > self.round || s.round == self.round && s.left <= cost || look.steps(look.whole(i))[0] == f32::INFINITY {
            return;
        }
        *s = Square { round: self.round, left: cost };
        let (x, y) = (i % self.columns, i / self.columns % self.rows);
        self.heap.push((cost + self.goal.far(x, y), i as u32));
    }

    /// Finds the distances for a search. Says whether there can be a way at all.
    pub fn find(&mut self, q: &Query<'_>) -> bool {
        let grid = &q.maps.grid;
        let Window { x0, y0, x1, y1 } = q.window;
        let look = Look::new(q);
        let (columns, rows) = (look.columns, look.rows);
        let sheet = columns * rows;
        (self.columns, self.rows) = (columns, rows);
        if self.squares.len() < sheet * grid.layers {
            self.squares.resize(sheet * grid.layers, Square::default());
        }
        if self.hubs.len() < sheet {
            self.hubs.resize(sheet, (0, 0.0));
        }
        self.round = self.round.wrapping_add(2);
        if self.round == 0 {
            self.squares.fill(Square::default());
            self.hubs.fill((0, 0.0));
            self.round = 2;
        }
        self.heap.clear();
        let square = |layer: usize, x: usize, y: usize| (layer * rows + (y - y0) / SQUARE) * columns + (x - x0) / SQUARE;
        let of_node = |node: u32| {
            let (layer, i) = (node as usize / grid.sheet, node as usize % grid.sheet);
            let (x, y) = (i % grid.columns, i / grid.columns);
            ((x0..x1).contains(&x) && (y0..y1).contains(&y)).then(|| square(layer, x, y))
        };
        // What the starts cost by themselves.
        let mut starts = std::mem::take(&mut self.starts);
        starts.clear();
        for p in q.starts {
            if let Some(i) = of_node(p.node) {
                match starts.last_mut() {
                    Some(last) if last.0 == i as u32 => last.1 = last.1.min(p.cost),
                    _ => starts.push((i as u32, p.cost)),
                }
            }
        }
        starts.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        starts.dedup_by_key(|s| s.0);

        self.goal = Goal::new(q, columns, rows, &starts);
        self.starts = starts;
        for e in q.ends {
            if let Some(i) = of_node(e.node) {
                self.reach(&look, i, e.cost);
            }
        }
        if let Some(planes) = &q.planes {
            for (layer, y, from, to) in planes.islands.runs(planes.ends) {
                let (from, to) = (from.max(x0), to.min(x1));
                if from < to && (y0..y1).contains(&y) {
                    (square(layer, from, y)..=square(layer, to - 1, y)).for_each(|i| self.reach(&look, i, 0.0));
                }
            }
        }

        self.on_planes.clear();
        self.enough = f32::INFINITY;
        self.spread(&look);
        self.enough < f32::INFINITY
    }

    /// Goes on until ways that cost so much.
    pub fn extend(&mut self, q: &Query<'_>, to: f32) {
        self.enough = to;
        self.spread(&Look::new(q));
    }

    fn spread(&mut self, look: &Look<'_>) {
        let q = look.q;
        let grid = &q.maps.grid;
        let (columns, rows) = (look.columns, look.rows);
        let sheet = columns * rows;
        // At first it goes on for a bit after the first start.
        let is_first = self.enough == f32::INFINITY;
        let mut enough = self.enough;
        self.front = f32::INFINITY;
        while let Some((total, i)) = self.heap.pop() {
            let i = i as usize;
            if self.squares[i].round > self.round {
                continue;
            }
            if total > enough {
                self.front = total;
                self.heap.push((total, i as u32));
                break;
            }
            self.squares[i].round += 1;
            self.visited += 1;
            let cost = self.squares[i].left;
            if is_first && let Ok(s) = self.starts.binary_search_by_key(&(i as u32), |s| s.0) {
                enough = enough.min((cost + self.starts[s].1) * *SA + *SB);
            }
            let (layer, x, y) = (i / sheet, i % columns, i / columns % rows);
            let all = look.whole(i);
            if let Some(planes) = &q.planes {
                if planes.islands.is_in_square(grid, all, planes.starts) {
                    self.on_planes.push(all as u32);
                    if is_first {
                        enough = enough.min(cost * *SA + *SB);
                    }
                }
            }
            let own = look.steps(all);
            for (d, (dx, dy)) in STEPS.iter().enumerate() {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx < 0 || ny < 0 || nx as usize >= columns || ny as usize >= rows {
                    continue;
                }
                let n = (layer * rows + ny as usize) * columns + nx as usize;
                let s = self.squares[n];
                if s.round > self.round || s.round == self.round && s.left <= cost {
                    continue;
                }
                let there = look.steps((all as i64 + *dy as i64 * grid.square_columns as i64 + *dx as i64) as usize);
                if there[0] == f32::INFINITY {
                    continue;
                }
                let axis = [0, 2, 1, 2][d & 3];
                let long = if axis == 2 { std::f32::consts::SQRT_2 } else { 1.0 } * SQUARE as f32;
                let along = |f: Steps| if axis == 2 { f[0].max(f[1]) } else { f[axis] };
                let cost = cost + long * q.costs.layers[layer][axis] * (along(there) + along(own)) / 2.0;
                if s.round < self.round || cost < s.left {
                    self.squares[n] = Square { round: self.round, left: cost };
                    self.heap.push((cost + self.goal.far(nx as usize, ny as usize), n as u32));
                }
            }
            // The first layer that is done at a place is the one with the shortest way, so vias from
            // the others lead nowhere sooner.
            if self.hubs[i % sheet].0 == self.round {
                continue;
            }
            self.hubs[i % sheet] = (self.round, cost);
            let via = look.via(all % (grid.square_rows * grid.square_columns));
            if via < f32::INFINITY {
                (0..grid.layers).filter(|&l| l != layer).for_each(|l| self.reach(look, l * sheet + i % sheet, cost + via));
            }
        }
        self.enough = enough;
    }
}

/// What squares cost to one net, and where a window is.
struct Look<'q> {
    q: &'q Query<'q>,
    /// The first square of the window.
    left: usize,
    top: usize,
    columns: usize,
    rows: usize,
    steps: &'q [Steps],
    vias: &'q [f32],
}

impl<'q> Look<'q> {
    fn new(q: &'q Query<'q>) -> Look<'q> {
        let Window { x0, y0, x1, y1 } = q.window;
        let (left, top) = (x0 / SQUARE, y0 / SQUARE);
        let (columns, rows) = ((x1 - 1) / SQUARE + 1 - left, (y1 - 1) / SQUARE + 1 - top);
        Look { q, left, top, columns, rows, steps: q.prices.steps_of(q.net), vias: q.prices.vias_of(q.class) }
    }

    /// The place in the whole grid of a square of the window. Both count through the layers.
    #[inline]
    fn whole(&self, i: usize) -> usize {
        let grid = &self.q.maps.grid;
        let (row, x) = (i / self.columns, i % self.columns);
        (row / self.rows * grid.square_rows + row % self.rows + self.top) * grid.square_columns + x + self.left
    }

    #[inline]
    fn steps(&self, i: usize) -> Steps {
        let Query { own, maps, .. } = self.q;
        if !own.is_special(false, i) {
            return self.steps[i];
        }
        let (wide, neck) = maps.of_net[self.q.net as usize];
        let rough = |slot: usize, map: u16| own.in_square(slot, i, &maps.tracks[map as usize].rough);
        self.q.prices.step_with(rough(0, wide), rough(1, neck), maps.narrow[self.q.net as usize], i)
    }

    #[inline]
    fn via(&self, i: usize) -> f32 {
        let Query { own, maps, .. } = self.q;
        if !own.is_special(true, i) {
            return self.vias[i];
        }
        let [usual, small] = maps.via_of[self.q.class];
        let rough = |slot: usize, map: u16| own.in_square(slot, i, &maps.vias[map as usize].rough);
        self.q.prices.via_with([rough(2, usual), rough(3, small)], i)
    }
}
