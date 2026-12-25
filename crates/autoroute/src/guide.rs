//! A rough look at a search from its end, on squares of a few points each. It tells the search on
//! the points how far it still is to the end from everywhere, around all that is in the way.

use crate::grid::{Rough, SQUARE, STEPS};
use crate::search::{Queue, Query, SMALL_VIA, Window};

/// How many steps the distances may be too long, as they are from the middle of squares.
const ROUGH: f32 = 4.0;

#[derive(Clone, Copy, Default)]
struct Square {
    /// The search that the rest is from.
    round: u32,
    is_done: bool,
    /// What it costs to the end.
    left: f32,
    /// What a step costs that goes across, and one down.
    factors: [f32; 2],
}

/// Room for the squares, kept from one search to the next.
#[derive(Default)]
pub struct Guide {
    squares: Vec<Square>,
    heap: Queue,
    round: u32,
    columns: usize,
    rows: usize,
    /// Ways to the starts over squares that were not reached cost at least this.
    front: f32,
    goal: Goal,
    /// Squares of the whole grid with starts on planes.
    pub on_planes: Vec<u32>,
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
        let s = self.at(layer, x, y);
        let left = if s.round == self.round && s.is_done { s.left } else { self.front - self.goal.far(x / SQUARE, y / SQUARE) };
        (left - ROUGH).max(0.0)
    }

    /// Whether a start is so far away that it need not be looked at.
    #[inline]
    pub fn is_far(&self, layer: usize, x: usize, y: usize) -> bool {
        let s = self.at(layer, x, y);
        s.round != self.round || !s.is_done
    }

    /// The room of a square, if there is any and it still may get closer.
    #[inline]
    fn open(&mut self, look: &Look<'_>, i: usize) -> Option<&mut Square> {
        let s = &mut self.squares[i];
        if s.round != self.round {
            *s = Square { round: self.round, is_done: false, left: f32::INFINITY, factors: look.factors(i) };
        }
        (!s.is_done && s.factors[0] < f32::INFINITY).then_some(s)
    }

    fn reach(&mut self, look: &Look<'_>, i: usize, cost: f32) {
        if let Some(s) = self.open(look, i).filter(|s| cost < s.left) {
            s.left = cost;
            let (x, y) = (i % self.columns, i / self.columns % self.rows);
            self.heap.push((cost + self.goal.far(x, y), i as u32));
        }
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
        self.round = self.round.wrapping_add(1);
        if self.round == 0 {
            self.squares.fill(Square::default());
            self.round = 1;
        }
        self.heap.clear();
        let square = |layer: usize, x: usize, y: usize| (layer * rows + (y - y0) / SQUARE) * columns + (x - x0) / SQUARE;
        let of_node = |node: u32| {
            let (layer, i) = (node as usize / grid.sheet, node as usize % grid.sheet);
            let (x, y) = (i % grid.columns, i / grid.columns);
            ((x0..x1).contains(&x) && (y0..y1).contains(&y)).then(|| square(layer, x, y))
        };
        // What the starts cost by themselves.
        let mut starts: Vec<(u32, f32)> = Vec::new();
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

        // It goes on for a bit after the first start, as the search looks around as well.
        let mut enough = f32::INFINITY;
        self.front = f32::INFINITY;
        self.on_planes.clear();
        while let Some((total, i)) = self.heap.pop() {
            let i = i as usize;
            if self.squares[i].is_done {
                continue;
            }
            if total > enough {
                self.front = total;
                break;
            }
            self.squares[i].is_done = true;
            let cost = self.squares[i].left;
            if let Ok(s) = starts.binary_search_by_key(&(i as u32), |s| s.0) {
                enough = enough.min((cost + starts[s].1) * 1.15 + 40.0);
            }
            let (layer, x, y) = (i / sheet, i % columns, i / columns % rows);
            if let Some(planes) = &q.planes {
                let all = layer * grid.square_rows * grid.square_columns + look.whole(i);
                if planes.islands.is_in_square(grid, all, planes.starts) {
                    self.on_planes.push(all as u32);
                    enough = enough.min(cost * 1.15 + 40.0);
                }
            }
            let own = self.squares[i].factors;
            for (d, (dx, dy)) in STEPS.iter().enumerate() {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx < 0 || ny < 0 || nx as usize >= columns || ny as usize >= rows {
                    continue;
                }
                let n = (layer * rows + ny as usize) * columns + nx as usize;
                let axis = [0, 2, 1, 2][d & 3];
                let long = if axis == 2 { std::f32::consts::SQRT_2 } else { 1.0 } * SQUARE as f32;
                let Some(s) = self.open(&look, n) else { continue };
                let along = |f: [f32; 2]| if axis == 2 { f[0].max(f[1]) } else { f[axis] };
                let cost = cost + long * q.costs.layers[layer][axis] * (along(s.factors) + along(own)) / 2.0;
                if cost < s.left {
                    s.left = cost;
                    let total = cost + self.goal.far(nx as usize, ny as usize);
                    self.heap.push((total, n as u32));
                }
            }
            let via = look.via_cost(i % sheet);
            if via < f32::INFINITY {
                (0..grid.layers).filter(|&l| l != layer).for_each(|l| self.reach(&look, l * sheet + i % sheet, cost + via));
            }
        }
        enough < f32::INFINITY
    }
}

/// What squares cost to one net, in a window.
struct Look<'q> {
    q: &'q Query<'q>,
    /// The first square of the window.
    left: usize,
    top: usize,
    columns: usize,
    rows: usize,
    wide: &'q [Rough],
    neck: &'q [Rough],
    vias: [&'q [Rough]; 2],
    /// Each net in the way.
    conflict: f32,
}

impl<'q> Look<'q> {
    fn new(q: &'q Query<'q>) -> Look<'q> {
        let Window { x0, y0, x1, y1 } = q.window;
        let (left, top) = (x0 / SQUARE, y0 / SQUARE);
        let (wide, neck) = q.maps.of_net[q.net as usize];
        Look {
            q,
            left,
            top,
            columns: (x1 - 1) / SQUARE + 1 - left,
            rows: (y1 - 1) / SQUARE + 1 - top,
            wide: &q.maps.tracks[wide as usize].rough,
            neck: &q.maps.tracks[neck as usize].rough,
            vias: q.maps.via_of[q.class].map(|v| &q.maps.vias[v as usize].rough[..]),
            conflict: q.costs.conflict,
        }
    }

    /// The place in the whole grid of a square on some layer of the window.
    fn whole(&self, i: usize) -> usize {
        (i / self.columns % self.rows + self.top) * self.q.maps.grid.square_columns + i % self.columns + self.left
    }

    fn factors(&self, i: usize) -> [f32; 2] {
        /// Of nets in part of a square, if nets must not cross each other.
        const PARTLY: f32 = 20.0;
        let grid = &self.q.maps.grid;
        let (layer, i) = (i / (self.columns * self.rows), self.whole(i));
        let all = layer * grid.square_rows * grid.square_columns + i;
        let own = self.q.own;
        let cost = |r: Rough, times: f32| {
            if r == Rough::SHUT || r.least > 0 && self.conflict == f32::INFINITY {
                return [f32::INFINITY; 2];
            }
            let each = self.conflict.min(if self.conflict == f32::INFINITY { PARTLY } else { f32::MAX }) / SQUARE as f32;
            [times * (1.0 + each * r.across as f32), times * (1.0 + each * r.down as f32)]
        };
        let wide = cost(own.in_square(0, all, self.wide), 1.0);
        let neck = cost(own.in_square(1, all, self.neck), self.q.maps.narrow[self.q.net as usize]);
        let history = 1.0 + self.q.maps.least_history(layer, i);
        [wide[0].min(neck[0]) * history, wide[1].min(neck[1]) * history]
    }

    fn via_cost(&self, i: usize) -> f32 {
        let i = self.whole(i);
        let cost = |k: usize| {
            let r = self.q.own.in_square(2 + k, i, self.vias[k]);
            if r == Rough::SHUT || r.least > 0 && self.conflict == f32::INFINITY {
                return f32::INFINITY;
            }
            1.0 + if r.least == 0 { 0.0 } else { self.conflict * r.least as f32 }
        };
        let f = cost(0).min(SMALL_VIA * cost(1));
        if f == f32::INFINITY {
            return f;
        }
        let via = self.q.costs.via;
        (via + (f - 1.0) * via.max(4.0)) * (1.0 + self.q.maps.least_history(self.q.maps.grid.layers, i))
    }
}
