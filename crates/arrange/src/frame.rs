//! The board itself, where nobody drew it yet: a rectangle with room for the parts, and the holes
//! that hold it in its corners.

use crate::edge::EdgeWish;
use crate::problem::{Part, Place, Problem, shifted};
use crate::region::Region;
use ecad_board::{Board, Footprint, Layer};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_poly::PolySet;
use ecad_roles::Kind;
use ecad_shape::item::drawing;

/// How much larger than its parts a board is, with two copper layers and with more. Finished boards
/// lie around 1.8.
const ROOM: [f64; 2] = [2.1, 1.8];
/// Its width compared with its height.
const ASPECT: f64 = 1.4;
/// How much of the edge connectors may take.
const EDGE_USE: f64 = 0.6;
/// Holes keep this far from the edge, those that say what room they need and others.
const HOLE_GAP: [Nm; 2] = [MM / 2, MM * 3 / 2];

pub fn rectangle(r: &Rect) -> PolySet {
    vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)].into()
}

/// The board to begin with, and whether it is a new one that nobody drew.
pub fn frame(board: &Board, parts: &[Part]) -> (Rect, bool) {
    let drawn = board.shapes.iter().filter(|s| s.layers.contains(Layer::EDGE));
    let drawn = drawn.flat_map(|s| drawing(&s.geometry, 0, false, 10_000)).fold(Rect::EMPTY, |a, s| a.union(s.bounds()));
    if drawn.size().0 > i64::from(MM) && drawn.size().1 > i64::from(MM) {
        // Somebody began to draw one, but it is not closed.
        return (drawn, false);
    }
    let mm = f64::from(MM);
    let boxes = |p: &Part| shifted(&p.shapes[usize::from(p.home.pose)].extent, p.home.at);
    let area: f64 = [0, 1].map(|side| parts.iter().filter(|p| p.side == side).map(|p| p.area).sum()).into_iter().fold(0.0, f64::max);
    let copper = board.layers.iter().filter(|l| l.layer.is_copper()).count();
    let mut height = (area * ROOM[usize::from(copper > 2)] / ASPECT).sqrt().max(10.0);
    let is_facing = |p: &&Part| p.edge.as_ref().is_some_and(|e: &EdgeWish| e.is_facing);
    let wide = |p: &Part| p.shapes[0].extent.size().0.max(p.shapes[0].extent.size().1) as f64 / mm;
    let taken: f64 = parts.iter().filter(is_facing).map(wide).sum();
    height = height.max(taken / EDGE_USE / 2.0 / (1.0 + ASPECT));
    // Everything has to fit that must be on the board, such as a card that lies over it.
    let must = |p: &Part| {
        let r = p.shapes[0].inside.iter().fold(p.shapes[0].extent, |a, b| a.union(b.1));
        let (w, h) = (r.size().0 as f64 / mm, r.size().1 as f64 / mm);
        (w.max(h), w.min(h))
    };
    let most = parts.iter().filter(|p| !p.is_fixed).map(must).fold((0.0, 0.0), |a: (f64, f64), b| (a.0.max(b.0), a.1.max(b.1)));
    height = height.max(most.1 + 2.0);
    let width = (height * ASPECT).max(most.0 + 2.0);
    let half = pt(((width / 2.0).ceil() * mm) as Nm, ((height / 2.0).ceil() * mm) as Nm);

    // Around the parts that have their place, or else where the parts are.
    let has_place = |p: &&Part| p.is_fixed && !p.shapes[0].extent.is_empty();
    let fixed = parts.iter().filter(has_place).map(boxes).fold(Rect::EMPTY, |a, b| a.union(b));
    let all = if fixed.is_empty() { Rect::of(parts.iter().map(|p| p.home.at)) } else { fixed };
    let round = |v: Nm| (f64::from(v) / mm).round() as Nm * MM;
    let middle = crate::state::middle(&all);
    let middle = pt(round(middle.x), round(middle.y));
    if fixed.is_empty() {
        // Not over the upper left corner of the sheet.
        let least = 25 * MM;
        let at = pt((middle.x - half.x).max(least), (middle.y - half.y).max(least));
        return (Rect { min: at, max: at + pt(2 * half.x, 2 * half.y) }, true);
    }
    let r = Rect { min: middle - half, max: middle + half }.union(fixed.grown(MM));
    (Rect { min: pt(round(r.min.x), round(r.min.y)), max: pt(round(r.max.x), round(r.max.y)) }, true)
}

/// Puts the holes that are not on the board yet into its corners, where they stay. If there are more
/// than corners, two go to the middle of the long sides. Others are placed like parts.
pub fn holes_to_corners(parts: &mut [Part], region: &Region) {
    let holes: Vec<usize> = (0..parts.len()).filter(|&i| parts[i].kind == Kind::MountingHole && !parts[i].is_fixed).collect();
    let b = region.bounds;
    let middle = crate::state::middle(&b);
    let is_wide = b.size().0 >= b.size().1;
    // Two of them hold the board best across from each other.
    let mut spots = vec![(-1, -1), (1, 1), (1, -1), (-1, 1)];
    spots.extend(if is_wide { [(0, -1), (0, 1)] } else { [(-1, 0), (1, 0)] });
    let mut holes = holes.into_iter();
    for (x, y) in spots {
        let Some(i) = holes.next() else { return };
        let part = &parts[i];
        let place = Place { at: pt(0, 0), pose: part.home.pose };
        let shape = &part.shapes[usize::from(place.pose)];
        let own = if shape.extent.is_empty() { shape.copper } else { shape.extent };
        let says_room = own.size().0 > shape.copper.size().0 + i64::from(MM) / 2;
        let gap = HOLE_GAP[usize::from(!says_room)];
        let side = |d: i32, min: Nm, max: Nm, middle: Nm, own: (Nm, Nm)| match d {
            -1 => min + gap - own.0,
            1 => max - gap - own.1,
            _ => middle - (own.0 / 2 + own.1 / 2),
        };
        let corner = pt(
            side(x, b.min.x, b.max.x, middle.x, (own.min.x, own.max.x)),
            side(y, b.min.y, b.max.y, middle.y, (own.min.y, own.max.y)),
        );
        // Inwards until it is on the board and beside what stays there.
        let step = MM / 4;
        let most = (b.size().0.min(b.size().1) / 3 / i64::from(step)) as Nm;
        let is_free = |at: Pt| {
            let on_board = shape.inside.iter().all(|(on, r)| region.outside(usize::from(*on), &shifted(r, at)) == 0);
            let hits = |p: &Part| {
                let other = &p.shapes[usize::from(p.home.pose)];
                (0..2).any(|on| other.boxes[on].iter().any(|r| {
                    let r = shifted(r, p.home.at);
                    shape.boxes[on].iter().any(|own| shifted(own, at).touches(&r))
                }))
            };
            on_board && !parts.iter().any(|p| p.is_fixed && hits(p))
        };
        let spot = (0..most.max(1)).map(|k| corner - pt(x * k * step, y * k * step)).find(|&at| is_free(at));
        if let Some(at) = spot {
            parts[i].home = Place { at, ..place };
            parts[i].is_fixed = true;
            parts[i].edge = None;
        }
    }
}

/// The parts that lie on others, if most do, as when they were only just brought in. Then the place
/// of a connector says nothing.
pub fn heaped(board: &Board) -> Vec<bool> {
    let pads = |f: &Footprint| (f.side, Rect::of(f.pads.iter().map(|p| p.position)).grown(MM / 4));
    let boxes: Vec<(Layer, Rect)> = board.footprints.iter().map(pads).collect();
    let area = |r: &Rect| r.size().0 as f64 * r.size().1 as f64;
    let is_covered = |i: usize| {
        let (side, own) = &boxes[i];
        boxes.iter().enumerate().any(|(j, (on, r))| {
            if j == i || on != side || own.is_empty() || !own.touches(r) {
                return false;
            }
            let min = pt(own.min.x.max(r.min.x), own.min.y.max(r.min.y));
            let max = pt(own.max.x.min(r.max.x), own.max.y.min(r.max.y));
            area(&Rect { min, max }) > 0.3 * area(own)
        })
    };
    let covered: Vec<bool> = (0..boxes.len()).map(is_covered).collect();
    let is_heap = covered.len() > 3 && covered.iter().filter(|&&c| c).count() * 10 > covered.len() * 6;
    if is_heap { covered } else { vec![false; covered.len()] }
}

impl Problem {
    /// The rectangle to draw as the board's edge, if there is none.
    pub fn new_outline(&self) -> Option<Rect> {
        self.is_new_outline.then_some(self.region.bounds)
    }
}
