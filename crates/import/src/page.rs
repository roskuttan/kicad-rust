//! Where things are on a page, and how large it has to be for them.

use crate::labels::{Room, part_room, taken};
use crate::schematic::{Page, Symbol};
use ecad_geom::{Nm, Pt, Rect, pt};

/// Pages people print on, on their side: width and height.
const PAGES: [(Nm, Nm); 5] = [
    (297_000_000, 210_000_000),
    (420_000_000, 297_000_000),
    (594_000_000, 420_000_000),
    (841_000_000, 594_000_000),
    (1_189_000_000, 841_000_000),
];

/// What the usual frame takes at the sides, with a little space, and the box with the title at the
/// lower edge.
const SIDE: Nm = 15_000_000;
const TITLE: Nm = 40_000_000;

/// Wires stay on their grid when a page moves by this, or several times this.
const GRID: Nm = 2_540_000;

impl Page {
    /// The space all that is on it takes.
    pub fn bounds(&self, symbols: &[Symbol]) -> Rect {
        let mut all = Rect::EMPTY;
        taken(self, symbols).into_iter().for_each(|r| all = all.union(r.rect()));
        self.figures.iter().for_each(|f| all = all.union(f.shape.bounds()));
        self.boxes.iter().for_each(|b| all = all.union(Rect::of([b.at, b.at + b.size])));
        self.areas.iter().for_each(|a| all = all.union(Rect::of(a.corners.iter().copied())));
        self.images.iter().for_each(|i| all = all.union(Rect::of([i.at])));
        all
    }

    /// Where its parts and sheet symbols stand.
    pub fn places(&self, symbols: &[Symbol]) -> Vec<Rect> {
        let parts = self.parts.iter().filter_map(|p| part_room(p, symbols)).map(Room::rect);
        parts.chain(self.sheets.iter().map(|s| Rect::of([s.at, s.at + s.size]))).collect()
    }

    /// Moves everything.
    pub fn shift(&mut self, by: Pt) {
        let to = |p: &mut Pt| *p = *p + by;
        for p in &mut self.parts {
            to(&mut p.at);
            p.fields.iter_mut().for_each(|f| to(&mut f.at));
        }
        self.wires.iter_mut().chain(&mut self.entries).for_each(|w| {
            to(&mut w.from);
            to(&mut w.to);
        });
        self.junctions.iter_mut().chain(&mut self.no_connects).for_each(to);
        self.labels.iter_mut().for_each(|l| to(&mut l.at));
        for f in &mut self.flags {
            to(&mut f.at);
            f.fields.iter_mut().for_each(|f| to(&mut f.at));
        }
        for s in &mut self.sheets {
            [&mut s.at, &mut s.name.at, &mut s.file.at].into_iter().for_each(to);
            s.pins.iter_mut().for_each(|p| to(&mut p.at));
        }
        self.areas.iter_mut().flat_map(|a| &mut a.corners).for_each(to);
        self.figures.iter_mut().for_each(|f| f.shape.map(|p| p + by));
        self.texts.iter_mut().for_each(|t| to(&mut t.at));
        self.boxes.iter_mut().for_each(|b| to(&mut b.at));
        self.images.iter_mut().for_each(|i| to(&mut i.at));
    }

    /// Chooses a size that everything fits on and moves it to its middle. `space` is what is
    /// drawn, `framed` says that it has a frame of its own.
    pub fn fit(&mut self, space: Rect, framed: bool) {
        let space = if space.is_empty() { Rect::of([Pt::default()]) } else { space };
        // Damaged files can have something very far away.
        let (side, title) = if framed { (0, 0) } else { (SIDE, TITLE) };
        let most = 2_000_000_000 - 2 * SIDE - TITLE;
        let length = |a: Nm, b: Nm| b.saturating_sub(a).min(most);
        let need = pt(length(space.min.x, space.max.x), length(space.min.y, space.max.y));
        let fits = |w: Nm, h: Nm| need.x + 2 * side <= w && need.y + 2 * side + title <= h;
        let size = PAGES.iter().find_map(|&(w, h)| match (fits(w, h), fits(h, w)) {
            (true, _) => Some(pt(w, h)),
            (_, true) => Some(pt(h, w)),
            _ => None,
        });
        // A size of its own ends on a full centimetre.
        let up = |v: Nm| (v as i64 + 9_999_999).min(2_000_000_000) as Nm / 10_000_000 * 10_000_000;
        self.size = size.unwrap_or(pt(up(need.x + 2 * side), up(need.y + 2 * side + title)));
        let middle = |room: Nm, need: Nm, low: Nm| (room - need - low) / 2;
        let corner = pt(middle(self.size.x, need.x, 0), middle(self.size.y, need.y, title));
        let by = corner - space.min;
        let snap = |v: Nm| (v as f64 / GRID as f64).round() as Nm * GRID;
        self.shift(pt(snap(by.x), snap(by.y)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schematic::{Pen, Wire};

    #[test]
    fn sizes() {
        let wire = |to| Wire { from: pt(-2_540_000, 0), to, bus: false, pen: Pen::default() };
        let page = |to: Pt| {
            let mut p = Page { wires: vec![wire(to)], ..Page::default() };
            p.fit(p.bounds(&[]), false);
            (p.size, p.wires[0].from)
        };
        let (size, from) = page(pt(2_540_000, 0));
        assert_eq!(size, pt(297_000_000, 210_000_000));
        assert_eq!((from.x % GRID, from.y % GRID), (0, 0));
        assert!((from.x - 146_000_000).abs() < 2 * GRID);
        assert_eq!(page(pt(0, 200_000_000)).0, pt(210_000_000, 297_000_000));
        // Larger than all of them.
        let (size, from) = page(pt(1_300_000_000, 0));
        assert_eq!(size.x, 1_340_000_000);
        assert!(from.x > 0);
    }
}
