//! Lays new footprints out below the board, sheet by sheet, so that none covers another.

use ecad_board::{Board, Footprint, Layer};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_project::Paper;
use ecad_shape::item::{drawing, pad_copper};

const BELOW: Nm = 10 * MM;
const GAP: Nm = 2 * MM;
const BETWEEN_SHEETS: Nm = 5 * MM;
const GRID: Nm = MM / 10;
const MAX_ERROR: Nm = MM / 10;

/// Around everything of a footprint but its texts.
pub fn extent(f: &Footprint) -> Rect {
    let shapes = f.shapes.iter().flat_map(|s| drawing(&s.geometry, s.width, false, MAX_ERROR));
    let copper = f.pads.iter().flat_map(|p| {
        let front = if f.side == Layer::B_CU { Layer::B_CU } else { Layer::F_CU };
        pad_copper(p, p.stack.on(front), MAX_ERROR)
    });
    let all = shapes.chain(copper).fold(Rect::EMPTY, |r, s| r.union(s.bounds()));
    if all.is_empty() { Rect::of([f.transform.translate]) } else { all }
}

/// Where new parts go.
pub struct Yard {
    /// The middle of the top edge.
    top: Pt,
    width: Nm,
}

impl Yard {
    pub fn of(board: &Board) -> Yard {
        let own = board.shapes.iter().map(|s| (None, s));
        let parts =
            board.footprints.iter().flat_map(|f| f.shapes.iter().map(move |s| (Some(f), s)));
        let edges = own.chain(parts).filter(|(_, s)| s.layers.contains(Layer::EDGE));
        let shapes = edges.flat_map(|(_, s)| drawing(&s.geometry, 0, false, MAX_ERROR));
        let outline = shapes.fold(Rect::EMPTY, |r, s| r.union(s.bounds()));
        // What an earlier update left below the board stays free too.
        let pads = Rect::of(board.footprints.iter().flat_map(|f| &f.pads).map(|p| p.position));
        let around = if outline.is_empty() { pads } else { outline };
        if around.is_empty() {
            let doc = &board.doc;
            let paper = ["paper", "page"].into_iter().find_map(|n| doc.find(doc.root(), n));
            let size = paper.map_or_else(Paper::default, |n| Paper::read(doc, n)).size;
            let middle = size.scaled(0.5 * MM as f64).round();
            return Yard { top: middle, width: 0 };
        }
        let middle = (around.min.x / 2) + (around.max.x / 2);
        let bottom = around.max.y.max(pads.max.y);
        Yard { top: pt(middle, bottom + BELOW), width: around.max.x - around.min.x }
    }

    /// The places for parts with these extents, each on a sheet given by number.
    pub fn places(&self, parts: &[(usize, Rect)]) -> Vec<Pt> {
        let sizes: Vec<(i64, i64)> = parts.iter().map(|(_, r)| r.size()).collect();
        let area: f64 =
            sizes.iter().map(|(w, h)| (w + GAP as i64) as f64 * (h + GAP as i64) as f64).sum();
        let widest = sizes.iter().map(|s| s.0).max().unwrap_or(0);
        let width = i64::from(self.width).max((area.sqrt() * 1.3) as i64).max(widest);
        let left = i64::from(self.top.x) - width / 2;

        let mut order: Vec<usize> = (0..parts.len()).collect();
        // Tall ones first, so that the rows are filled well.
        order.sort_by_key(|&i| (parts[i].0, -sizes[i].1));
        let mut places = vec![Pt::default(); parts.len()];
        let (mut x, mut y, mut row, mut sheet) = (0, i64::from(self.top.y), 0, None);
        for i in order {
            let (w, h) = sizes[i];
            let new_sheet = sheet.is_some_and(|s| s != parts[i].0);
            if new_sheet || (x > 0 && x + w > width) {
                y += row + i64::from(if new_sheet { BETWEEN_SHEETS } else { GAP });
                (x, row) = (0, 0);
            }
            sheet = Some(parts[i].0);
            let min = parts[i].1.min;
            let on_grid = |v: i64| (v.div_euclid(GRID as i64) * GRID as i64) as Nm;
            places[i] = pt(on_grid(left + x - i64::from(min.x)), on_grid(y - i64::from(min.y)));
            x += w + i64::from(GAP);
            row = row.max(h);
        }
        places
    }
}

/// Whether the parts of a board still stand in rows as [`Yard`] leaves them, so that nobody has
/// given them a place yet.
pub fn wait(board: &Board) -> bool {
    let parts: Vec<Rect> = board.footprints.iter().filter(|f| !f.locked).map(extent).collect();
    // One alone is not a row.
    if parts.len() < 2 {
        return false;
    }
    let is_near = |a: i64, b: i64| (a - b).abs() <= 2 * i64::from(GRID);
    let left = parts.iter().map(|r| r.min.x).min().unwrap_or(0);
    let is_in_row = |r: &&Rect| {
        let is_before = |o: &Rect| {
            is_near(i64::from(o.min.y), i64::from(r.min.y))
                && is_near(i64::from(o.max.x) + i64::from(GAP), i64::from(r.min.x))
        };
        is_near(i64::from(r.min.x), i64::from(left)) || parts.iter().any(is_before)
    };
    // A few may have been moved or turned meanwhile.
    parts.iter().filter(is_in_row).count() * 10 >= parts.len() * 9
}
