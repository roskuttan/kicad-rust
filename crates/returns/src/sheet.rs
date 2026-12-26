//! The areas of ground and supply as squares, layer by layer.

use ecad_board::{Board, Layer, NetId};
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::edges;
use ecad_roles::{NetKind, Roles};
use ecad_shape::item::poured;
use rayon::prelude::*;

/// How many places of a square are looked at, along each side.
const FINE: usize = 4;
/// No copper.
pub const NONE: u32 = u32::MAX;

/// Where the squares are, the same on all layers.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Grid {
    pub corner: Pt,
    /// The side of a square, in nanometres.
    pub step: f64,
    pub count: [usize; 2],
}

impl Grid {
    /// With no more than `most` squares along each side, which are no smaller than `least`.
    pub fn new(area: Rect, most: usize, least: f64) -> Grid {
        let size = [area.max.x - area.min.x, area.max.y - area.min.y].map(f64::from);
        let step = (size[0].max(size[1]) / most as f64).max(least);
        Grid { corner: area.min, step, count: size.map(|s| ((s / step).ceil() as usize).clamp(1, most)) }
    }

    pub fn len(&self) -> usize {
        self.count[0] * self.count[1]
    }

    /// In squares, with the middle of the first one at 0.
    pub fn place(&self, p: Pt) -> [f64; 2] {
        let one = |v: Nm, from: Nm| (f64::from(v) - f64::from(from)) / self.step - 0.5;
        [one(p.x, self.corner.x), one(p.y, self.corner.y)]
    }

    pub fn at(&self, [x, y]: [f64; 2]) -> Pt {
        let one = |v: f64, from: Nm| (f64::from(from) + (v + 0.5) * self.step) as Nm;
        Pt { x: one(x, self.corner.x), y: one(y, self.corner.y) }
    }

    pub fn square(&self, p: Pt) -> Option<usize> {
        let [x, y] = self.place(p).map(|v| (v + 0.5).floor());
        let is_in = x >= 0.0 && y >= 0.0 && x < self.count[0] as f64 && y < self.count[1] as f64;
        is_in.then_some(y as usize * self.count[0] + x as usize)
    }
}

/// The copper of ground and supplies on one layer.
#[derive(Clone, PartialEq, Debug)]
pub struct Sheet {
    pub layer: Layer,
    /// For each square the net of its copper, or [`NetId::NONE`].
    pub nets: Vec<NetId>,
    /// Whether that copper goes on to the next square to the right, and to the one below.
    pub goes_on: Vec<[bool; 2]>,
}

impl Sheet {
    pub fn of(board: &Board, roles: &Roles, layer: Layer, grid: &Grid) -> Sheet {
        let [w, h] = grid.count;
        let (wide, high) = (w * FINE, h * FINE);
        let mut fine = vec![NetId::NONE; wide * high];
        let step = grid.step / FINE as f64;
        let holds = |n: NetId| matches!(roles.kind(n), NetKind::Ground | NetKind::Supply);
        let zones = board.zones.iter().filter(|z| z.keepout.is_none() && z.layers.contains(layer) && holds(z.net));
        for zone in zones {
            let copper = poured(zone, layer);
            // By rows: where each edge crosses the middle of one.
            let mut crossings: Vec<Vec<f64>> = vec![Vec::new(); high];
            for edge in copper.rings().flat_map(|r| edges(r)) {
                let line = |v: Nm| (f64::from(v) - f64::from(grid.corner.y)) / step - 0.5;
                let across = |v: Nm| (f64::from(v) - f64::from(grid.corner.x)) / step - 0.5;
                let ((mut x0, mut y0), (mut x1, mut y1)) =
                    ((across(edge.a.x), line(edge.a.y)), (across(edge.b.x), line(edge.b.y)));
                if y0 > y1 {
                    (x0, y0, x1, y1) = (x1, y1, x0, y0);
                }
                let first = y0.ceil().max(0.0) as usize;
                for (y, row) in crossings.iter_mut().enumerate().skip(first) {
                    if y as f64 >= y1 {
                        break;
                    }
                    row.push(x0 + (x1 - x0) * (y as f64 - y0) / (y1 - y0));
                }
            }
            for (row, mut at) in fine.chunks_exact_mut(wide).zip(crossings) {
                at.sort_by(f64::total_cmp);
                for pair in at.chunks_exact(2) {
                    let [a, b] = [pair[0], pair[1]].map(|v| v.ceil().clamp(0.0, wide as f64) as usize);
                    row[a..b.max(a)].fill(zone.net);
                }
            }
        }
        let net = |i: usize| {
            let (x, y) = (i % w * FINE, i / w * FINE);
            let all = (0..FINE * FINE).map(|k| fine[(y + k / FINE) * wide + x + k % FINE]);
            // The net that has the most of it, if that is enough.
            let mut seen: Vec<(NetId, usize)> = Vec::new();
            for n in all.filter(|n| *n != NetId::NONE) {
                match seen.iter_mut().find(|s| s.0 == n) {
                    Some(s) => s.1 += 1,
                    None => seen.push((n, 1)),
                }
            }
            seen.into_iter().max_by_key(|s| s.1).filter(|s| 3 * s.1 >= FINE * FINE).map_or(NetId::NONE, |s| s.0)
        };
        let nets: Vec<NetId> = (0..w * h).into_par_iter().map(net).collect();
        let goes_on = |i: usize| {
            let (x, y) = (i % w, i / w);
            let own = nets[i];
            let to = |next: Option<usize>, at: &dyn Fn(usize, usize) -> usize| {
                let is_same = own != NetId::NONE && next.is_some_and(|n| nets[n] == own);
                // From the middle of the one to the middle of the other.
                is_same && (0..FINE).any(|a| (FINE / 2..FINE + FINE / 2).all(|b| fine[at(a, b)] == own))
            };
            let first = y * FINE * wide + x * FINE;
            [
                to((x + 1 < w).then_some(i + 1), &|a, b| first + a * wide + b),
                to((y + 1 < h).then_some(i + w), &|a, b| first + b * wide + a),
            ]
        };
        let goes_on = (0..w * h).into_par_iter().map(goes_on).collect();
        Sheet { layer, nets, goes_on }
    }

    /// The square with copper of a net that is nearest to a place, at most `reach` squares away.
    pub fn near(&self, grid: &Grid, at: Pt, net: Option<NetId>, reach: i32) -> Option<usize> {
        let [x, y] = grid.place(at);
        let (cx, cy) = (x.round() as i32, y.round() as i32);
        let mut best: Option<(f64, usize)> = None;
        for (i, j) in (cy - reach..=cy + reach).flat_map(|j| (cx - reach..=cx + reach).map(move |i| (i, j))) {
            if i < 0 || j < 0 || i >= grid.count[0] as i32 || j >= grid.count[1] as i32 {
                continue;
            }
            let n = j as usize * grid.count[0] + i as usize;
            if self.nets[n] == NetId::NONE || net.is_some_and(|net| net != self.nets[n]) {
                continue;
            }
            let far = (f64::from(i) - x).hypot(f64::from(j) - y);
            if best.is_none_or(|b| far < b.0) {
                best = Some((far, n));
            }
        }
        best.map(|b| b.1)
    }
}
