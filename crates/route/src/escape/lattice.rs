//! The lines that tracks may take between the pads of a chip: through the middle of each gap
//! between pads, and of each gap between vias, as many side by side as fit there.

use ecad_geom::{Angle, Nm, Pt, Rect, pt};

/// The grid of a chip may be turned on the board.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub center: Pt,
    pub angle: Angle,
}

impl Frame {
    /// Turned as the pads stand to each other. Rows that are shifted by half a pitch make a grid
    /// that is turned by 45°.
    pub fn of(pads: &[Pt]) -> Frame {
        let area = Rect::of(pads.iter().copied());
        let center = pt(area.min.x / 2 + area.max.x / 2, area.min.y / 2 + area.max.y / 2);
        let mut turns: Vec<f64> = Vec::new();
        for (i, &p) in pads.iter().enumerate() {
            let others = pads.iter().enumerate().filter(|&(j, &o)| j != i && o != p);
            let Some((_, &o)) = others.min_by_key(|(_, o)| p.distance_sq(**o)) else { continue };
            let way = o.vec() - p.vec();
            turns.push(way.y.atan2(way.x).to_degrees().rem_euclid(90.0));
        }
        // Whatever most agree on.
        let near = |a: f64, b: f64| (a - b).abs().min(90.0 - (a - b).abs()) < 0.5;
        let votes = |a: f64| turns.iter().filter(|&&b| near(a, b)).count();
        let best = turns.iter().copied().fold((0, 0.0), |best, a| {
            let own = votes(a);
            if own > best.0 { (own, a) } else { best }
        });
        let turn = [0.0, 45.0, 90.0].into_iter().find(|&a| (best.1 - a).abs() < 0.02);
        let turn = turn.unwrap_or(best.1) % 90.0;
        // Angles count the other way round, as y points down.
        Frame { center: if turn == 0.0 { pt(0, 0) } else { center }, angle: Angle(-turn) }
    }

    pub fn is_straight(&self) -> bool {
        self.angle.0.abs() < 1e-9
    }

    pub fn inside(&self, p: Pt) -> Pt {
        if self.is_straight() { p } else { (p - self.center).rotated(Angle(-self.angle.0)) }
    }

    pub fn outside(&self, p: Pt) -> Pt {
        if self.is_straight() { p } else { p.rotated(self.angle) + self.center }
    }
}

/// What the lines have to have room for.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    /// Of a pad, across.
    pub pad: Nm,
    pub via: Nm,
    pub width: Nm,
    pub gap: Nm,
    /// How far tracks go beyond the outermost pads.
    pub beyond: Nm,
}

#[derive(Debug)]
pub struct Lattice {
    pub frame: Frame,
    pub xs: Vec<Nm>,
    pub ys: Vec<Nm>,
    pub pitch: Nm,
}

/// Places that are nearer to each other than this share a line.
const SAME: Nm = 20_000;

/// Different places in order, without those that hardly differ.
fn places(all: impl Iterator<Item = Nm>) -> Vec<Nm> {
    let mut all: Vec<Nm> = all.collect();
    all.sort_unstable();
    all.dedup_by(|b, a| *b - *a < SAME);
    all
}

/// The usual distance from one to the next.
fn pitch(places: &[Nm]) -> Option<Nm> {
    let mut steps: Vec<Nm> = places.windows(2).map(|w| w[1] - w[0]).collect();
    steps.sort_unstable();
    steps.get(steps.len() / 2).copied()
}

/// So many tracks fit between two things, and how far their middles are from each other.
fn tracks_in(room: Nm, sizes: &Sizes) -> (Nm, Nm) {
    let each = sizes.width + sizes.gap;
    let count = ((room - sizes.gap) / each.max(1)).max(0);
    let spare = (room - count * sizes.width) / (count + 1);
    (count, (sizes.width + spare) / 2 * 2)
}

fn lines(places: &[Nm], pitch: Nm, sizes: &Sizes) -> Vec<Nm> {
    let mut cells = places.to_vec();
    // Parts with pads only at their edges have wide gaps.
    for w in places.windows(2) {
        let count = ((w[1] - w[0]) as f64 / pitch as f64).round() as Nm;
        cells.extend((1..count).map(|i| w[0] + ((w[1] - w[0]) as i64 * i as i64 / count as i64) as Nm));
    }
    cells.sort_unstable();
    let (Some(&first), Some(&last)) = (cells.first(), cells.last()) else { return cells };
    let more = sizes.beyond / pitch + 1;
    cells.extend((1..=more).flat_map(|i| [first - i * pitch, last + i * pitch]));
    cells.sort_unstable();
    let mut out = cells.clone();
    let mut around = |middle: Nm, room: Nm| {
        let (count, step) = tracks_in(room, sizes);
        out.extend((0..count).map(|i| middle + (2 * i - (count - 1)) * (step / 2)));
    };
    for w in cells.windows(2) {
        let run = w[1] - w[0];
        around(w[0] + run / 2, run - sizes.pad);
        around(w[1], run - sizes.via);
    }
    out.extend(cells.windows(2).map(|w| w[0] + (w[1] - w[0]) / 2));
    let ends = [first - sizes.beyond, last + sizes.beyond];
    out.retain(|&v| ends[0] < v && v < ends[1]);
    out.extend(ends);
    out.sort_unstable();
    // Lines that are almost the same only cost time. Those through pads stay.
    let is_pad = |v: Nm| places.binary_search(&v).is_ok();
    let mut kept: Vec<Nm> = Vec::with_capacity(out.len());
    for v in out {
        match kept.last().copied() {
            Some(l) if v - l < SAME && is_pad(v) => *kept.last_mut().unwrap_or(&mut 0) = v,
            Some(l) if v - l < SAME => {}
            _ => kept.push(v),
        }
    }
    kept
}

impl Lattice {
    pub fn new(pads: &[Pt], frame: Frame, sizes: &Sizes) -> Lattice {
        let inside: Vec<Pt> = pads.iter().map(|&p| frame.inside(p)).collect();
        let (xs, ys) = (places(inside.iter().map(|p| p.x)), places(inside.iter().map(|p| p.y)));
        let usual = [pitch(&xs), pitch(&ys)];
        let pitch = usual.into_iter().flatten().min().unwrap_or(sizes.pad + sizes.width + 2 * sizes.gap);
        let of = |i: usize| usual[i].unwrap_or(pitch);
        let (xs, ys) = (lines(&xs, of(0), sizes), lines(&ys, of(1), sizes));
        Lattice { frame, xs, ys, pitch }
    }

    /// How many places one layer has.
    pub fn len(&self) -> usize {
        self.xs.len() * self.ys.len()
    }

    pub fn at(&self, i: usize) -> Pt {
        pt(self.xs[i % self.xs.len()], self.ys[i / self.xs.len()])
    }

    pub fn on_board(&self, i: usize) -> Pt {
        self.frame.outside(self.at(i))
    }

    /// Whether tracks that got there have left the chip.
    pub fn is_edge(&self, i: usize) -> bool {
        let (x, y) = (i % self.xs.len(), i / self.xs.len());
        x == 0 || y == 0 || x + 1 == self.xs.len() || y + 1 == self.ys.len()
    }

    pub fn nearest(&self, p: Pt) -> usize {
        let p = self.frame.inside(p);
        let near = |all: &[Nm], v: Nm| {
            let i = all.partition_point(|&a| a < v).min(all.len() - 1);
            if i > 0 && v - all[i - 1] < (all[i] - v).abs() { i - 1 } else { i }
        };
        near(&self.ys, p.y) * self.xs.len() + near(&self.xs, p.x)
    }

    /// The columns and rows from one place to another, with some room around them.
    pub fn span(&self, area: &Rect) -> [std::ops::Range<usize>; 2] {
        // One more to both sides, as steps lead from a place to the next.
        let of = |all: &[Nm], from: Nm, to: Nm| {
            let first = all.partition_point(|&v| v < from).saturating_sub(1);
            first..(all.partition_point(|&v| v <= to) + 1).min(all.len())
        };
        [of(&self.xs, area.min.x, area.max.x), of(&self.ys, area.min.y, area.max.y)]
    }

    /// The place one step further in one of four directions: right, down, and the two diagonals
    /// to the right. Diagonals only exist where they are at 45°.
    pub fn next(&self, i: usize, dir: usize) -> Option<usize> {
        let columns = self.xs.len();
        let (x, y) = (i % columns, i / columns);
        let (right, down) = (x + 1 < columns, y + 1 < self.ys.len());
        let is_even = |other: usize| self.xs[x + 1] - self.xs[x] == (self.ys[other] - self.ys[y]).abs();
        match dir {
            0 if right => Some(i + 1),
            1 if down => Some(i + columns),
            2 if right && down && is_even(y + 1) => Some(i + columns + 1),
            3 if right && y > 0 && is_even(y - 1) => Some(i + 1 - columns),
            _ => None,
        }
    }

    /// The place one step back.
    pub fn before(&self, i: usize, dir: usize) -> Option<usize> {
        let columns = self.xs.len();
        let (x, y) = (i % columns, i / columns);
        let from = match dir {
            0 if x > 0 => i - 1,
            1 if y > 0 => i - columns,
            2 if x > 0 && y > 0 => i - columns - 1,
            3 if x > 0 && y + 1 < self.ys.len() => i + columns - 1,
            _ => return None,
        };
        (self.next(from, dir) == Some(i)).then_some(from)
    }
}
