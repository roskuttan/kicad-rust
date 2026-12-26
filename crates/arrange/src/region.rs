//! Where on the board parts may be.

use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::{PolySet, Ring};

/// The finest raster, and the most cells there may be.
const FINEST: Nm = 50_000;
const MOST: f64 = 3e6;

/// The board as a raster of cells that are free or not, for each side. It counts the cells in a box
/// that are not free with four look-ups.
#[derive(Clone, Debug)]
pub struct Region {
    pub bounds: Rect,
    cell: Nm,
    columns: i32,
    rows: i32,
    /// For each side, how many cells above and left of a corner are free.
    free: [Vec<u32>; 2],
    /// The area of one cell in square millimetres.
    pub cell_area: f64,
    /// The outer edges of the board, without cutouts.
    outer: Vec<Ring>,
    /// Some of that edge is round or lies aslant.
    pub is_slanted: bool,
}

/// Cells of a row that lie between two places, those only touched included.
fn cells(from: f64, to: f64, count: i32) -> std::ops::Range<usize> {
    let first = from.floor().clamp(0.0, f64::from(count)) as usize;
    let last = to.ceil().clamp(0.0, f64::from(count)) as usize;
    first..last.max(first)
}

/// Whether an outline is more than a rectangle with rounded corners: some place in the middle of a side
/// is not level or upright.
fn is_slanted(outline: &Ring) -> bool {
    let sides = outline.iter().zip(outline.iter().cycle().skip(1));
    let (mut slanted, mut all) = (0.0, 0.0);
    for (a, b) in sides {
        let long = a.distance(*b);
        all += long;
        if a.x != b.x && a.y != b.y {
            slanted += long;
        }
    }
    slanted > 0.2 * all
}

impl Region {
    /// `blocked` areas cannot be used on the sides they say, front and back.
    pub fn new(area: &PolySet, blocked: &[(PolySet, [bool; 2])]) -> Region {
        let bounds = area.bounds();
        let (w, h) = bounds.size();
        let cell = ((w as f64 * h as f64 / MOST).sqrt() as Nm).max(FINEST);
        let count = |size: i64| ((size + i64::from(cell) - 1) / i64::from(cell)).max(1) as i32;
        let (columns, rows) = (count(w), count(h));
        let mut r = Region {
            bounds,
            cell,
            columns,
            rows,
            free: [Vec::new(), Vec::new()],
            cell_area: (f64::from(cell) / 1e6).powi(2),
            outer: area.polygons.iter().map(|p| p.outline.clone()).collect(),
            is_slanted: area.polygons.iter().any(|p| is_slanted(&p.outline)),
        };
        let mut board = vec![false; columns as usize * rows as usize];
        r.fill(area, &mut board, true);
        r.trace(area, &mut board, false);
        for side in 0..2 {
            let mut own = board.clone();
            for (area, _) in blocked.iter().filter(|(_, sides)| sides[side]) {
                r.fill(area, &mut own, false);
                r.trace(area, &mut own, false);
            }
            r.free[side] = r.sums(&own);
        }
        r
    }

    /// Sets the cells whose middle is in an area.
    fn fill(&self, area: &PolySet, raster: &mut [bool], to: bool) {
        let rings: Vec<&Ring> = area.rings().collect();
        for row in 0..self.rows {
            let y = f64::from(row) + 0.5;
            let mut crossings: Vec<f64> = Vec::new();
            for ring in &rings {
                for (a, b) in self.sides(ring) {
                    if (a.1 <= y) != (b.1 <= y) {
                        crossings.push(a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0));
                    }
                }
            }
            crossings.sort_unstable_by(f64::total_cmp);
            for c in crossings.as_chunks::<2>().0 {
                let inside = cells(c[0] - 0.5, c[1] - 0.5, self.columns);
                let start = row as usize * self.columns as usize;
                let first = (c[0] - 0.5).ceil().max(0.0) as usize;
                raster[start + first.min(inside.end)..start + inside.end].fill(to);
            }
        }
    }

    /// Sets the cells that an outline passes through.
    fn trace(&self, area: &PolySet, raster: &mut [bool], to: bool) {
        for (a, b) in area.rings().flat_map(|r| self.sides(r)) {
            let (a, b) = if a.1 <= b.1 { (a, b) } else { (b, a) };
            for row in cells(a.1, b.1, self.rows) {
                let at = |y: f64| match b.1 - a.1 {
                    0.0 => a.0,
                    h => a.0 + ((y - a.1) / h).clamp(0.0, 1.0) * (b.0 - a.0),
                };
                let (from, to_x) = (at(row as f64), at(row as f64 + 1.0));
                let to_x = if a.1 == b.1 { b.0 } else { to_x };
                let start = row * self.columns as usize;
                let hit = cells(from.min(to_x), from.max(to_x), self.columns);
                raster[start + hit.start..start + hit.end].fill(to);
            }
        }
    }

    fn sides<'a>(&'a self, ring: &'a Ring) -> impl Iterator<Item = ((f64, f64), (f64, f64))> + 'a {
        let at = |p: Pt| {
            let scale = |v: Nm, from: Nm| (f64::from(v) - f64::from(from)) / f64::from(self.cell);
            (scale(p.x, self.bounds.min.x), scale(p.y, self.bounds.min.y))
        };
        (0..ring.len()).map(move |i| (at(ring[i]), at(ring[(i + 1) % ring.len()])))
    }

    fn sums(&self, raster: &[bool]) -> Vec<u32> {
        let wide = self.columns as usize + 1;
        let mut out = vec![0; wide * (self.rows as usize + 1)];
        for row in 0..self.rows as usize {
            let mut line = 0;
            for column in 0..self.columns as usize {
                line += u32::from(raster[row * self.columns as usize + column]);
                out[(row + 1) * wide + column + 1] = out[row * wide + column + 1] + line;
            }
        }
        out
    }

    /// How many cells that a box touches are not free. Boxes that only touch the edge are inside.
    pub fn outside(&self, side: usize, r: &Rect) -> i64 {
        let cell = i64::from(self.cell);
        let low = |v: Nm, from: Nm| (i64::from(v) - i64::from(from)).div_euclid(cell);
        let high = |v: Nm, from: Nm| (i64::from(v) - i64::from(from) + cell - 1).div_euclid(cell);
        let (x0, y0) = (low(r.min.x, self.bounds.min.x), low(r.min.y, self.bounds.min.y));
        let (x1, y1) = (high(r.max.x, self.bounds.min.x), high(r.max.y, self.bounds.min.y));
        let all = (x1 - x0) * (y1 - y0);
        let (w, h) = (i64::from(self.columns), i64::from(self.rows));
        let (x0, x1) = (x0.clamp(0, w) as usize, x1.clamp(0, w) as usize);
        let (y0, y1) = (y0.clamp(0, h) as usize, y1.clamp(0, h) as usize);
        let wide = self.columns as usize + 1;
        let at = |x: usize, y: usize| i64::from(self.free[side][y * wide + x]);
        all - (at(x1, y1) + at(x0, y0) - at(x0, y1) - at(x1, y0))
    }

    /// How far a point has to go in a direction to be on the board's edge with the board behind it, in
    /// millimetres. The direction is in quarter turns counterclockwise from the right. Less than 0 if
    /// it has to go back. Cutouts do not count.
    pub fn to_edge(&self, p: Pt, quarter: u8) -> f64 {
        // Turned so that the direction is to the right.
        let turn = |q: Pt| {
            let (x, y) = (f64::from(q.x) - f64::from(p.x), f64::from(q.y) - f64::from(p.y));
            match quarter & 3 {
                0 => (x, y),
                1 => (-y, x),
                2 => (-x, -y),
                _ => (y, -x),
            }
        };
        // The nearest edge ahead, the one after it, and the nearest behind.
        let (mut ahead, mut next, mut behind, mut is_inside) = (f64::INFINITY, f64::INFINITY, f64::INFINITY, false);
        for ring in &self.outer {
            let Some(&last) = ring.last() else { continue };
            let mut a = turn(last);
            for &q in ring {
                let b = turn(q);
                if (a.1 > 0.0) != (b.1 > 0.0) {
                    let x = a.0 - (b.0 - a.0) * a.1 / (b.1 - a.1);
                    if x < 0.0 {
                        behind = behind.min(-x);
                    } else {
                        is_inside = !is_inside;
                        next = next.min(x.max(ahead));
                        ahead = ahead.min(x);
                    }
                }
                a = b;
            }
        }
        let far = match (is_inside, behind.min(next)) {
            (true, _) => ahead,
            (false, near) if near.is_infinite() => {
                // Beside the board.
                let b = &self.bounds;
                let gap = |v: Nm, min: Nm, max: Nm| (f64::from(min) - f64::from(v)).max(f64::from(v) - f64::from(max)).max(0.0);
                -gap(p.x, b.min.x, b.max.x) - gap(p.y, b.min.y, b.max.y) - 10e6
            }
            (false, near) => if near == behind { -behind } else { next },
        };
        far / 1e6
    }

    /// The free area on one side in square millimetres.
    pub fn free_area(&self, side: usize) -> f64 {
        f64::from(*self.free[side].last().unwrap_or(&0)) * self.cell_area
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::{MM, pt};

    fn block(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { min: pt(x * MM, y * MM), max: pt((x + w) * MM, (y + h) * MM) }
    }

    fn ring(r: Rect) -> Ring {
        vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
    }

    #[test]
    fn knows_the_edge_cutouts_and_blocked_areas() {
        let board = ecad_poly::Polygon { outline: ring(block(10, 10, 40, 30)), holes: vec![ring(block(20, 20, 5, 5))] };
        let keep_out = (PolySet::from(ring(block(40, 10, 10, 10))), [true, false]);
        let region = Region::new(&board.into(), &[keep_out]);
        assert_eq!(region.outside(0, &block(10, 10, 10, 30)), 0);
        assert_eq!(region.outside(0, &block(25, 10, 15, 30)), 0);
        assert!(region.outside(0, &block(9, 10, 5, 5)) > 0);
        assert!(region.outside(0, &block(18, 21, 3, 1)) > 0);
        assert!(region.outside(0, &block(21, 21, 1, 1)) > 0);
        assert!(region.outside(0, &block(38, 12, 3, 3)) > 0);
        assert_eq!(region.outside(1, &block(38, 12, 3, 3)), 0);
        assert_eq!(region.free_area(1).round(), 1175.0);
        assert_eq!(region.free_area(0).round(), 1075.0);
    }

    #[test]
    fn slanted_edges_are_on_the_safe_side() {
        let area: PolySet = vec![pt(0, 0), pt(30 * MM, 0), pt(0, 30 * MM)].into();
        let region = Region::new(&area, &[]);
        assert_eq!(region.outside(0, &block(0, 0, 14, 14)), 0);
        assert!(region.outside(0, &block(0, 0, 16, 16)) > 0);
        assert!(region.outside(0, &block(15, 15, 1, 1)) > 0);
    }
}
