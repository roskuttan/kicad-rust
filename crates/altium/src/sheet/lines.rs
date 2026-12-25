//! Wires, and what touches them.

use ecad_geom::{Pt, pt};
use ecad_import::schematic::{Pen, Wire};
use std::collections::HashMap;

/// Things this near to each other are at the same place: about a thousandth of a millimetre.
/// Altium counts finer than KiCad, so sums of lengths can end next to each other.
const NEAR: i32 = 1_000;

/// Places where things connect. Each is known once.
#[derive(Clone, Debug, Default)]
pub struct Spots(HashMap<(i32, i32), Vec<Pt>>);

impl Spots {
    /// The place known nearby, or this one, which is known from now on.
    pub fn snap(&mut self, p: Pt) -> Pt {
        self.find(p).unwrap_or_else(|| {
            self.0.entry((p.x.div_euclid(NEAR), p.y.div_euclid(NEAR))).or_default().push(p);
            p
        })
    }

    pub fn find(&self, p: Pt) -> Option<Pt> {
        let (x, y) = (p.x.div_euclid(NEAR), p.y.div_euclid(NEAR));
        let cells = (x - 1..=x + 1).flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y)));
        let all = cells.filter_map(|c| self.0.get(&c)).flatten();
        let far = |q: &Pt| (q.x - p.x).abs().max((q.y - p.y).abs());
        all.copied().filter(|q| far(q) <= NEAR).min_by_key(far)
    }
}

/// Whether a place lies on a wire between its ends, nearly at least.
pub fn is_inside(w: &Wire, p: Pt) -> bool {
    let (d, v) = (w.to - w.from, p - w.from);
    let (dx, dy, vx, vy) = (d.x as f64, d.y as f64, v.x as f64, v.y as f64);
    let length = dx.hypot(dy);
    if length == 0.0 {
        return false;
    }
    let along = (dx * vx + dy * vy) / length;
    let aside = (dx * vy - dy * vx) / length;
    let near = NEAR as f64;
    aside.abs() <= near && along > near && along < length - near
}

pub fn touches(w: &Wire, p: Pt) -> bool {
    is_inside(w, p) || is_near(w.from, p) || is_near(w.to, p)
}

pub fn is_near(a: Pt, b: Pt) -> bool {
    (a.x - b.x).abs() <= NEAR && (a.y - b.y).abs() <= NEAR
}

/// The place on a wire nearest to one that lies on it, nearly at least.
pub fn onto(w: &Wire, p: Pt) -> Pt {
    if w.from.x == w.to.x {
        pt(w.from.x, p.y)
    } else if w.from.y == w.to.y {
        pt(p.x, w.from.y)
    } else {
        p
    }
}

/// Cuts wires where something in the middle connects to them, and drops what is there twice.
pub fn cut(wires: Vec<Wire>, at: &[Pt]) -> Vec<Wire> {
    let mut by_x: Vec<Pt> = at.to_vec();
    by_x.sort_by_key(|p| (p.x, p.y));
    by_x.dedup();
    let mut out: Vec<Wire> = Vec::new();
    let mut known = std::collections::HashSet::new();
    for w in wires {
        let (left, right) = (w.from.x.min(w.to.x) - NEAR, w.from.x.max(w.to.x) + NEAR);
        let start = by_x.partition_point(|p| p.x < left);
        let here = by_x[start..].iter().take_while(|p| p.x <= right);
        let mut cuts: Vec<Pt> = here.copied().filter(|p| is_inside(&w, *p)).collect();
        let far = |p: &Pt| (p.x - w.from.x).abs().max((p.y - w.from.y).abs());
        cuts.sort_by_key(far);
        cuts.push(w.to);
        let mut from = w.from;
        for to in cuts {
            let ends = if (from.x, from.y) < (to.x, to.y) { (from, to) } else { (to, from) };
            if from != to && known.insert((w.bus, ends)) {
                out.push(Wire { from, to, ..w });
            }
            from = to;
        }
    }
    out
}

/// The parts of a line through several corners.
pub fn segments(all: &[Pt], bus: bool, pen: Pen) -> impl Iterator<Item = Wire> {
    all.windows(2).filter(|w| w[0] != w[1]).map(move |w| Wire { from: w[0], to: w[1], bus, pen })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(a: (i32, i32), b: (i32, i32)) -> Wire {
        Wire { from: pt(a.0, a.1), to: pt(b.0, b.1), bus: false, pen: Pen::default() }
    }

    #[test]
    fn snaps() {
        let mut s = Spots::default();
        assert_eq!(s.snap(pt(1_000_000, 0)), pt(1_000_000, 0));
        assert_eq!(s.snap(pt(999_900, 100)), pt(1_000_000, 0));
        assert_eq!(s.snap(pt(998_000, 0)), pt(998_000, 0));
    }

    #[test]
    fn cuts() {
        let wires = vec![wire((0, 0), (100_000, 0)), wire((100_000, 0), (0, 0))];
        let out = cut(wires, &[pt(40_000, 100), pt(50_000, 9_000), pt(0, 0)]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].to, pt(40_000, 100));
        assert!(touches(&out[1], pt(100_000, 0)));
    }
}
