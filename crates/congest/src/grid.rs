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
    /// One over the size.
    scale: f32,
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
            scale: 1.0 / size as f32,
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
    /// What lies beyond the board counts for the cell at the edge.
    #[inline]
    fn parts(&self, from: i32, to: i32, corner: i32, count: usize, parts: &mut Parts) {
        let last = count as i32 - 1;
        // Not more than one cell off where a cell ends, which does no harm.
        let cell = |v: i32| ((v - corner) as f32 * self.scale) as i32;
        let first = cell(from).clamp(0, last);
        let end = cell(to).clamp(first, last);
        (parts.first, parts.count) = (first as usize, (end - first) as usize + 1);
        if first == end {
            parts.share[0] = 1.0;
            return;
        }
        let scale = 1.0 / (to - from).max(1) as f32;
        let inside = self.size as f32 * scale;
        parts.share[..parts.count].fill(inside);
        parts.share[0] = (corner + (first + 1) * self.size - from) as f32 * scale;
        parts.share[parts.count - 1] = (to - corner - end * self.size) as f32 * scale;
    }
}

struct Parts {
    first: usize,
    count: usize,
    share: [f32; CELLS as usize + 1],
}

impl Parts {
    const EMPTY: Parts = Parts { first: 0, count: 0, share: [0.0; CELLS as usize + 1] };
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

/// Areas are kept in units of this many square micrometres, so that they fit.
const UNIT: i64 = 16;

/// What takes room in the cells.
#[derive(Clone, Debug)]
pub struct Load {
    /// Pads and tracks beyond the room that there is, in units.
    beyond: Vec<i32>,
    /// Micrometres of track across and down.
    across: Vec<i32>,
    down: Vec<i32>,
    room: Vec<i64>,
    columns: usize,
    sum: Sum,
    /// 1024 over the area of a cell.
    crossing_scale: f32,
    /// Rows of cells as they were before they changed, and the sums before that.
    old: Vec<Row>,
    values: Vec<i32>,
    old_sum: Option<Sum>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Sum {
    over: i64,
    /// In 1024ths.
    crossings: i64,
}

#[derive(Clone, Copy, Debug)]
struct Row {
    start: u32,
    count: u32,
    /// Only pads changed.
    is_pad: bool,
}

impl Load {
    pub fn new(grid: &Grid) -> Load {
        let count = grid.room.len();
        Load {
            beyond: grid.room.iter().map(|&room| -((room / UNIT) as i32)).collect(),
            across: vec![0; count],
            down: vec![0; count],
            room: grid.room.clone(),
            columns: grid.columns,
            sum: Sum::default(),
            crossing_scale: (1024.0 / (grid.size as f64).powi(2)) as f32,
            old: Vec::new(),
            values: Vec::new(),
            old_sum: None,
        }
    }

    pub fn keep(&mut self) {
        self.old.clear();
        self.values.clear();
        self.old_sum = None;
    }

    pub fn undo(&mut self) {
        while let Some(row) = self.old.pop() {
            let (start, count) = (row.start as usize, row.count as usize);
            let mut back = |cells: &mut [i32]| {
                let from = self.values.len() - count;
                cells[start..start + count].copy_from_slice(&self.values[from..]);
                self.values.truncate(from);
            };
            if !row.is_pad {
                back(&mut self.down);
                back(&mut self.across);
            }
            back(&mut self.beyond);
        }
        self.sum = self.old_sum.take().unwrap_or(self.sum);
    }

    pub fn over(&self) -> i64 {
        self.sum.over * UNIT
    }

    pub fn over_in(&self, cell: usize) -> i64 {
        i64::from(self.beyond[cell].max(0)) * UNIT
    }

    pub fn density(&self, cell: usize) -> f64 {
        let room = self.room[cell];
        (i64::from(self.beyond[cell]) * UNIT + room) as f64 / room.max(1) as f64
    }

    pub fn crossings(&self) -> f64 {
        self.sum.crossings as f64 / 1024.0
    }

    /// Spreads a track over the cells it may pass, or takes it away with a `sign` of -1. Gives its
    /// length in micrometres.
    pub fn track(&mut self, grid: &Grid, a: Pt, b: Pt, pitch: Nm, sign: i32) -> i64 {
        let (a, b, pitch) = ((a.x / 1000, a.y / 1000), (b.x / 1000, b.y / 1000), pitch / 1000);
        let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        let long = length(dx, dy);
        let half = pitch / 2 + 1;
        let (mut columns, mut rows) = (Parts::EMPTY, Parts::EMPTY);
        grid.parts(a.0.min(b.0) - half, a.0.max(b.0) + half, grid.corner.0, grid.columns, &mut columns);
        grid.parts(a.1.min(b.1) - half, a.1.max(b.1) + half, grid.corner.1, grid.rows, &mut rows);
        let amount = (long as f32 * pitch as f32 / UNIT as f32, dx as f32, dy as f32);
        self.old_sum.get_or_insert(self.sum);
        for (row, share) in rows.share[..rows.count].iter().enumerate() {
            self.track_row(rows.first + row, &columns, (amount.0 * share, amount.1 * share, amount.2 * share), sign);
        }
        long as i64
    }

    #[inline]
    fn track_row(&mut self, row: usize, columns: &Parts, amount: (f32, f32, f32), sign: i32) {
        let (start, count) = (row * self.columns + columns.first, columns.count);
        self.old.push(Row { start: start as u32, count: count as u32, is_pad: false });
        let share = &columns.share[..count];
        let beyond = &mut self.beyond[start..start + count];
        let across = &mut self.across[start..start + count];
        let down = &mut self.down[start..start + count];
        self.values.extend_from_slice(beyond);
        self.values.extend_from_slice(across);
        self.values.extend_from_slice(down);
        let scale = self.crossing_scale;
        let crossed = |a: i32, d: i32| (a as f32 * d as f32 * scale) as i32;
        let (mut over, mut crossings) = (0i64, 0i64);
        for i in 0..count {
            let old = beyond[i];
            beyond[i] += sign * (amount.0 * share[i]) as i32;
            over += i64::from(beyond[i].max(0) - old.max(0));
            let old = crossed(across[i], down[i]);
            across[i] += sign * (amount.1 * share[i]) as i32;
            down[i] += sign * (amount.2 * share[i]) as i32;
            crossings += i64::from(crossed(across[i], down[i]) - old);
        }
        self.sum.over += over;
        self.sum.crossings += crossings;
    }

    /// A pad and the clearance around it.
    pub fn pad(&mut self, grid: &Grid, pin: &Pin, sign: i32) {
        let (x, y) = (pin.at.x / 1000, pin.at.y / 1000);
        // Tracks next to pads keep about this distance.
        let (w, h) = (pin.half.0 / 1000 + 100, pin.half.1 / 1000 + 100);
        let area = 4.0 * w as f32 * h as f32 * pin.layers.count_ones() as f32;
        // There is room for tracks between pads only when they do not stand close.
        let amount = area * 0.6 / UNIT as f32;
        let (mut columns, mut rows) = (Parts::EMPTY, Parts::EMPTY);
        grid.parts(x - w, x + w, grid.corner.0, grid.columns, &mut columns);
        grid.parts(y - h, y + h, grid.corner.1, grid.rows, &mut rows);
        self.old_sum.get_or_insert(self.sum);
        let count = columns.count;
        for (row, share) in rows.share[..rows.count].iter().enumerate() {
            let start = (rows.first + row) * self.columns + columns.first;
            self.old.push(Row { start: start as u32, count: count as u32, is_pad: true });
            let beyond = &mut self.beyond[start..start + count];
            self.values.extend_from_slice(beyond);
            for (cell, part) in beyond.iter_mut().zip(&columns.share[..count]) {
                let old = *cell;
                *cell += sign * (amount * share * part) as i32;
                self.sum.over += i64::from((*cell).max(0) - old.max(0));
            }
        }
    }
}
