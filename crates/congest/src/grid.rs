//! Cells of the board, the room in them, and what takes it.

use crate::tree::length;
use crate::{Layout, Pin};
use ecad_geom::{Nm, Pt, Rect, pt};

/// Part of a cell's copper that tracks can fill. The rest is lost between them.
const USABLE: f64 = 0.6;
/// Cells along the longer side of the board.
const CELLS: i32 = 64;
const SMALLEST: i32 = 1_000;

/// Square cells over the board.
#[derive(Clone, Debug)]
pub struct Grid {
    /// The corner of the first cell and the size of all cells, in micrometres.
    corner: (i32, i32),
    size: i32,
    pub columns: usize,
    pub rows: usize,
    /// Room for tracks with their clearance on all layers, in square micrometres.
    room: Vec<i64>,
}

impl Grid {
    pub(crate) fn new(layout: &Layout) -> Grid {
        let mut bounds = Rect::of(layout.outline.iter().flatten().copied());
        if bounds.is_empty() {
            bounds = Rect::of(layout.pins.iter().map(|p| p.at));
        }
        if bounds.is_empty() {
            bounds = Rect::of([pt(0, 0)]);
        }
        let (min, max) = (bounds.min, bounds.max);
        let (min, max) = ((min.x / 1000, min.y / 1000), (max.x / 1000, max.y / 1000));
        let (w, h) = (max.0 - min.0 + 1, max.1 - min.1 + 1);
        let size = (w.max(h) / CELLS + 1).max(SMALLEST);
        let columns = (w + size - 1) / size;
        let rows = (h + size - 1) / size;
        let mut grid = Grid {
            corner: (min.0, min.1),
            size,
            columns: columns as usize,
            rows: rows as usize,
            room: vec![0; (columns * rows) as usize],
        };
        grid.make_room(layout);
        grid
    }

    /// Looks at some points of each cell, which is good enough for round corners and cutouts.
    fn make_room(&mut self, layout: &Layout) {
        const STEPS: i32 = 5;
        let all = if layout.layers >= 32 { u32::MAX } else { (1 << layout.layers) - 1 };
        let share = (self.size as f64).powi(2) * USABLE / (STEPS * STEPS) as f64;
        for row in 0..self.rows {
            for column in 0..self.columns {
                let cell = self.cell(column, row);
                for i in 0..STEPS * STEPS {
                    let along = |k: i32| (self.size as i64 * (2 * k as i64 + 1) / (2 * STEPS as i64)) as i32;
                    let x = self.corner.0 + column as i32 * self.size + along(i % STEPS);
                    let y = self.corner.1 + row as i32 * self.size + along(i / STEPS);
                    let p = pt(x.saturating_mul(1000), y.saturating_mul(1000));
                    if !on_board(&layout.outline, p) {
                        continue;
                    }
                    let blocked = layout.blocks.iter().filter(|b| b.area.contains(p));
                    let blocked = blocked.fold(0, |l, b| l | b.layers) & all;
                    let free = layout.layers.saturating_sub(blocked.count_ones());
                    self.room[cell] += (share * free as f64) as i64;
                }
            }
        }
    }

    pub(crate) fn cell(&self, column: usize, row: usize) -> usize {
        row * self.columns + column
    }

    /// The area of a cell on the board.
    pub fn area(&self, column: usize, row: usize) -> Rect {
        let x = self.corner.0 + column as i32 * self.size;
        let y = self.corner.1 + row as i32 * self.size;
        let nm = |v: i32| v.saturating_mul(1000);
        Rect { min: pt(nm(x), nm(y)), max: pt(nm(x + self.size), nm(y + self.size)) }
    }

    /// The column and row of the cell with this point, or of the nearest one.
    pub fn at(&self, p: Pt) -> (usize, usize) {
        let place = |v: i32, corner: i32, count: usize| {
            ((v / 1000 - corner).div_euclid(self.size).max(0) as usize).min(count - 1)
        };
        (place(p.x, self.corner.0, self.columns), place(p.y, self.corner.1, self.rows))
    }

    /// The cells from `from` to `to` along one axis, each with the part of the way that is in it.
    #[inline]
    fn parts(&self, from: i32, to: i32, corner: i32, count: usize) -> Parts {
        let last = count as i32 - 1;
        let first = ((from - corner).div_euclid(self.size)).clamp(0, last);
        let end = ((to - corner).div_euclid(self.size)).clamp(first, last);
        let scale = 1.0 / (to - from).max(1) as f32;
        Parts { from, to, first, end, corner, size: self.size, scale }
    }
}

#[derive(Clone, Copy)]
struct Parts {
    from: i32,
    to: i32,
    first: i32,
    end: i32,
    corner: i32,
    size: i32,
    scale: f32,
}

impl Parts {
    /// The part in a cell. What lies beyond the board counts for the cell at the edge.
    #[inline]
    fn part(&self, i: i32) -> f32 {
        let from = if i == self.first { self.from } else { self.corner + i * self.size };
        let to = if i == self.end { self.to } else { self.corner + (i + 1) * self.size };
        (to - from) as f32 * self.scale
    }
}

fn on_board(outline: &[Vec<Pt>], p: Pt) -> bool {
    let mut inside = outline.is_empty();
    for ring in outline {
        for (i, &a) in ring.iter().enumerate() {
            let b = ring[(i + 1) % ring.len()];
            if (a.y > p.y) != (b.y > p.y) {
                let (a, b, p) = (a.vec(), b.vec(), p.vec());
                inside ^= p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y);
            }
        }
    }
    inside
}

/// What is in a cell.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Cell {
    /// Square micrometres of pads and tracks beyond the room that there is.
    beyond: i64,
    /// Micrometres of track across and down.
    across: i64,
    down: i64,
}

/// What takes room in the cells.
#[derive(Clone, Debug)]
pub struct Load {
    cells: Vec<Cell>,
    room: Vec<i64>,
    over: i64,
    /// In 1024ths.
    crossings: i64,
    /// 1024 over the area of a cell.
    crossing_scale: f64,
    /// Cells as they were before they changed.
    old: Vec<(u32, Cell)>,
}

impl Load {
    pub fn new(grid: &Grid) -> Load {
        let cells = grid.room.iter().map(|&room| Cell { beyond: -room, ..Cell::default() });
        Load {
            cells: cells.collect(),
            room: grid.room.clone(),
            over: 0,
            crossings: 0,
            crossing_scale: 1024.0 / (grid.size as f64).powi(2),
            old: Vec::new(),
        }
    }

    pub fn keep(&mut self) {
        self.old.clear();
    }

    pub fn undo(&mut self) {
        while let Some((i, old)) = self.old.pop() {
            self.put(i as usize, old);
        }
    }

    #[inline]
    fn put(&mut self, i: usize, new: Cell) {
        let old = std::mem::replace(&mut self.cells[i], new);
        self.over += new.beyond.max(0) - old.beyond.max(0);
        self.crossings += self.crossed(&new) - self.crossed(&old);
    }

    #[inline]
    fn crossed(&self, c: &Cell) -> i64 {
        ((c.across * c.down) as f64 * self.crossing_scale) as i64
    }

    pub fn over(&self) -> i64 {
        self.over
    }

    pub fn over_in(&self, cell: usize) -> i64 {
        self.cells[cell].beyond.max(0)
    }

    pub fn density(&self, cell: usize) -> f64 {
        let room = self.room[cell];
        (self.cells[cell].beyond + room) as f64 / room.max(1) as f64
    }

    pub fn crossings(&self) -> f64 {
        self.crossings as f64 / 1024.0
    }

    /// Spreads a track over the cells it may pass, or takes it away with a `sign` of -1. Gives its
    /// length in micrometres.
    pub fn track(&mut self, grid: &Grid, a: Pt, b: Pt, pitch: Nm, sign: i64) -> i64 {
        let (a, b, pitch) = ((a.x / 1000, a.y / 1000), (b.x / 1000, b.y / 1000), pitch / 1000);
        let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        let long = length(dx, dy);
        let half = pitch / 2 + 1;
        let across = (a.0.min(b.0) - half, a.0.max(b.0) + half);
        let down = (a.1.min(b.1) - half, a.1.max(b.1) + half);
        let amount = (long as f32 * pitch as f32, dx as f32, dy as f32);
        self.spread(grid, across, down, amount, sign);
        long as i64
    }

    /// A pad and the clearance around it.
    pub fn pad(&mut self, grid: &Grid, pin: &Pin, sign: i64) {
        let (x, y) = (pin.at.x / 1000, pin.at.y / 1000);
        // Tracks next to pads keep about this distance.
        let (w, h) = (pin.half.0 / 1000 + 100, pin.half.1 / 1000 + 100);
        let area = 4.0 * w as f32 * h as f32 * pin.layers.count_ones() as f32;
        // There is room for tracks between pads only when they do not stand close.
        self.spread(grid, (x - w, x + w), (y - h, y + h), (area * 0.6, 0.0, 0.0), sign);
    }

    fn spread(&mut self, grid: &Grid, x: (i32, i32), y: (i32, i32), amount: (f32, f32, f32), sign: i64) {
        let columns = grid.parts(x.0, x.1, grid.corner.0, grid.columns);
        let rows = grid.parts(y.0, y.1, grid.corner.1, grid.rows);
        for row in rows.first..=rows.end {
            let part = rows.part(row);
            let start = grid.cell(0, row as usize);
            for column in columns.first..=columns.end {
                let part = part * columns.part(column);
                let i = start + column as usize;
                let old = self.cells[i];
                self.old.push((i as u32, old));
                let new = Cell {
                    beyond: old.beyond + sign * (amount.0 * part) as i64,
                    across: old.across + sign * (amount.1 * part) as i64,
                    down: old.down + sign * (amount.2 * part) as i64,
                };
                self.put(i, new);
            }
        }
    }
}
