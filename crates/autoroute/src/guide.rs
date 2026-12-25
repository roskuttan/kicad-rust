//! A rough look at a search from its end, on squares of a few points each. It tells the search on
//! the points how far it still is to the end from everywhere, around all that is in the way.

use crate::grid::STEPS;
use crate::search::{Heap, Query, Window, factor};

/// Points along each side of a square.
const SQUARE: usize = 4;
/// How many steps the distances may be too long, as they are from the middle of squares.
const ROUGH: f32 = 4.0;

/// Room for the squares, kept from one search to the next.
#[derive(Default)]
pub struct Guide {
    /// What a step costs in each square, layer by layer, and then what a via costs.
    factors: Vec<f32>,
    vias: Vec<f32>,
    /// What it costs from each square to the end.
    left: Vec<f32>,
    is_done: Vec<bool>,
    heap: Heap,
    columns: usize,
    rows: usize,
    /// Squares that were not reached cost at least this.
    front: f32,
}

impl Guide {
    /// The least that it costs from a point of the window to the end, more or less.
    #[inline]
    pub fn left(&self, layer: usize, x: usize, y: usize) -> f32 {
        let i = (layer * self.rows + y / SQUARE) * self.columns + x / SQUARE;
        let left = if self.is_done[i] { self.left[i] } else { self.front };
        (left - ROUGH).max(0.0)
    }

    /// Whether a start is so far away that it need not be looked at.
    #[inline]
    pub fn is_far(&self, layer: usize, x: usize, y: usize) -> bool {
        !self.is_done[(layer * self.rows + y / SQUARE) * self.columns + x / SQUARE]
    }

    fn look(&mut self, q: &Query<'_>) {
        let (maps, grid) = (q.maps, &q.maps.grid);
        let Window { x0, y0, x1, y1 } = q.window;
        self.columns = (x1 - x0).div_ceil(SQUARE);
        self.rows = (y1 - y0).div_ceil(SQUARE);
        let sheet = self.columns * self.rows;
        let size = sheet * grid.layers;
        for list in [&mut self.factors, &mut self.left] {
            list.clear();
            list.resize(size, f32::INFINITY);
        }
        self.is_done.clear();
        self.is_done.resize(size, false);
        self.vias.clear();
        self.vias.resize(sheet, f32::INFINITY);
        let (wide, neck) = maps.of_net[q.net as usize];
        let (wide, neck) = (&maps.tracks[wide as usize].cells[..], &maps.tracks[neck as usize].cells[..]);
        let conflict = q.costs.conflict;
        for layer in 0..grid.layers {
            for y in y0..y1 {
                let start = layer * grid.sheet + y * grid.columns;
                let row = (layer * self.rows + (y - y0) / SQUARE) * self.columns;
                let history = &maps.history[maps.history_at(layer, 0, y)..];
                let cells = neck[start + x0..start + x1].iter().zip(&wide[start + x0..start + x1]);
                for (i, (&n, &w)) in cells.enumerate() {
                    let f = (q.costs.neck * factor(n, q.net, conflict)).min(factor(w, q.net, conflict));
                    if f < f32::INFINITY {
                        let f = f * (1.0 + history[maps.history_column(x0 + i)]);
                        let least = &mut self.factors[row + i / SQUARE];
                        *least = least.min(f);
                    }
                }
            }
        }
        let cells = &maps.vias[maps.via_of[q.class] as usize].cells;
        for y in y0..y1 {
            let row = (y - y0) / SQUARE * self.columns;
            let history = &maps.history[maps.history_at(grid.layers, 0, y)..];
            for x in x0..x1 {
                let f = factor(cells[y * grid.columns + x], q.net, conflict);
                if f < f32::INFINITY {
                    let cost = q.costs.via * (1.0 + history[maps.history_column(x)]) + (f - 1.0) * q.costs.via.max(4.0);
                    let least = &mut self.vias[row + (x - x0) / SQUARE];
                    *least = least.min(cost);
                }
            }
        }
    }

    fn reach(&mut self, i: usize, cost: f32) {
        if cost < self.left[i] {
            self.left[i] = cost;
            self.heap.push((cost, i as u32));
        }
    }

    /// Finds the distances for a search. Says whether there can be a way at all.
    pub fn find(&mut self, q: &Query<'_>) -> bool {
        self.look(q);
        let grid = &q.maps.grid;
        let Window { x0, y0, x1, y1 } = q.window;
        let (columns, rows) = (self.columns, self.rows);
        let sheet = columns * rows;
        let square = |layer: usize, x: usize, y: usize| {
            let is_in = (x0..x1).contains(&x) && (y0..y1).contains(&y);
            is_in.then(|| (layer * rows + (y - y0) / SQUARE) * columns + (x - x0) / SQUARE)
        };
        let of_node = |node: u32| {
            let (layer, i) = (node as usize / grid.sheet, node as usize % grid.sheet);
            square(layer, i % grid.columns, i / grid.columns)
        };
        self.heap.0.clear();
        for e in q.ends {
            if let Some(i) = of_node(e.node) {
                self.reach(i, e.cost);
            }
        }
        if let Some((islands, ends)) = q.islands {
            for (layer, y, from, to) in islands.runs(ends) {
                for x in (from.max(x0) / SQUARE * SQUARE..to.min(x1)).step_by(SQUARE) {
                    if let Some(i) = square(layer, x.max(x0).max(from), y) {
                        self.reach(i, 0.0);
                    }
                }
                if to > x0 && let Some(i) = square(layer, to.min(x1) - 1, y) {
                    self.reach(i, 0.0);
                }
            }
        }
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

        // It goes on for a bit after the first start, as the search looks around as well.
        let mut enough = f32::INFINITY;
        self.front = f32::INFINITY;
        while let Some((cost, i)) = self.heap.pop() {
            let i = i as usize;
            if self.is_done[i] {
                continue;
            }
            if cost > enough {
                self.front = cost;
                break;
            }
            self.is_done[i] = true;
            if let Ok(s) = starts.binary_search_by_key(&(i as u32), |s| s.0) {
                enough = enough.min((cost + starts[s].1) * 1.15 + 40.0);
            }
            let (layer, x, y) = (i / sheet, i % columns, i / columns % rows);
            let own = self.factors[i];
            for (d, (dx, dy)) in STEPS.iter().enumerate() {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx < 0 || ny < 0 || nx as usize >= columns || ny as usize >= rows {
                    continue;
                }
                let n = (layer * rows + ny as usize) * columns + nx as usize;
                let f = self.factors[n];
                if self.is_done[n] || f == f32::INFINITY {
                    continue;
                }
                let axis = [0, 2, 1, 2][d & 3];
                let long = if axis == 2 { std::f32::consts::SQRT_2 } else { 1.0 } * SQUARE as f32;
                let f = if own < f32::INFINITY { (f + own) / 2.0 } else { f };
                self.reach(n, cost + long * q.costs.layers[layer][axis] * f);
            }
            let via = self.vias[i % sheet];
            if via < f32::INFINITY {
                for l in (0..grid.layers).filter(|&l| l != layer) {
                    let n = l * sheet + i % sheet;
                    if self.factors[n] < f32::INFINITY {
                        self.reach(n, cost + via);
                    }
                }
            }
        }
        enough < f32::INFINITY
    }
}
