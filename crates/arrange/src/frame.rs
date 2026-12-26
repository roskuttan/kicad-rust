//! The board itself, where nobody drew it yet: a rectangle with room for the parts, and the holes
//! that hold it in its corners.

use crate::Options;
use crate::edge::EdgeWish;
use crate::problem::{Part, Place, Problem, shifted};
use crate::region::Region;
use ecad_board::{Board, Footprint, Layer};
use ecad_geom::{MM, Nm, Pt, Rect, format_mm, pt};
use ecad_poly::PolySet;
use ecad_roles::Kind;
use ecad_shape::item::drawing;

/// How much of the edge connectors may take, also if the board has to be small.
const EDGE_USE: [f64; 2] = [0.6, 0.85];
/// So much larger a round board has to be, as parts are square.
const ROUND: f64 = 1.15;
/// The corners of a round board where it is worked with as a polygon.
const CORNERS: usize = 180;
/// Holes keep this far from the edge, those that say what room they need and others.
const HOLE_GAP: [Nm; 2] = [MM / 2, MM * 3 / 2];

/// What a board gets for an edge that nobody drew one for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Form {
    #[default]
    Rectangle,
    Round,
}

/// The edge of a new board.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Outline {
    pub form: Form,
    /// Around all of it. A square if it is round.
    pub bounds: Rect,
}

impl Outline {
    /// Width and height.
    pub fn size(&self) -> (i64, i64) {
        self.bounds.size()
    }

    /// In square millimetres.
    pub fn area(&self) -> f64 {
        let (w, h) = self.size();
        let full = w as f64 * h as f64 / f64::from(MM).powi(2);
        if self.form == Form::Round { full * std::f64::consts::FRAC_PI_4 } else { full }
    }

    pub fn polygon(&self) -> PolySet {
        let r = &self.bounds;
        if self.form == Form::Rectangle {
            return vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)].into();
        }
        let (middle, radius) = (crate::state::middle(r), r.size().0 as f64 / 2.0);
        let corner = |i: usize| {
            let (y, x) = (std::f64::consts::TAU * i as f64 / CORNERS as f64).sin_cos();
            middle + pt((x * radius) as Nm, (y * radius) as Nm)
        };
        (0..CORNERS).map(corner).collect::<Vec<Pt>>().into()
    }

    /// The circle as KiCad writes it, and nothing for a rectangle.
    pub fn circle(&self) -> Option<String> {
        let middle = crate::state::middle(&self.bounds);
        let [x, y, end] = [middle.x, middle.y, self.bounds.max.x].map(format_mm);
        (self.form == Form::Round).then(|| {
            format!(r#"(gr_circle (center {x} {y}) (end {end} {y}) (stroke (width 0.05) (type default)) (fill no) (layer "Edge.Cuts"))"#)
        })
    }
}

/// The square millimetres that the parts need on the fuller side.
pub(crate) fn needed(parts: &[Part]) -> f64 {
    let area = |r: &Rect| r.size().0 as f64 * r.size().1 as f64 / f64::from(MM).powi(2);
    let on = |p: &Part, side: usize| p.shapes[0].boxes[side].iter().map(area).sum::<f64>();
    let (mut sides, mut free) = ([0.0, 0.0], 0.0);
    for p in parts {
        if p.flip.is_some() && !p.is_fixed && on(p, 1 - p.side) == 0.0 {
            free += p.area;
        } else {
            sides[p.stands_on()] += p.area;
            sides[1 - p.stands_on()] += on(p, 1 - p.side);
        }
    }
    sides[0].max(sides[1]).max((sides[0] + sides[1] + free) / 2.0)
}

/// The board to begin with, which is [`Options::room`] times as large as its parts, and whether it is a
/// new one that nobody drew.
pub fn frame(board: &Board, parts: &[Part], options: &Options) -> (Outline, bool) {
    let drawn = board.shapes.iter().filter(|s| s.layers.contains(Layer::EDGE));
    let drawn = drawn.flat_map(|s| drawing(&s.geometry, 0, false, 10_000)).fold(Rect::EMPTY, |a, s| a.union(s.bounds()));
    if drawn.size().0 > i64::from(MM) && drawn.size().1 > i64::from(MM) {
        // Somebody began to draw one, but it is not closed.
        return (Outline { form: Form::Rectangle, bounds: drawn }, false);
    }
    let mm = f64::from(MM);
    let boxes = |p: &Part| shifted(&p.shapes[usize::from(p.home.pose)].extent, p.home.at);
    // Usual boards are not made smaller for what may go to the back.
    let on = |side: usize| parts.iter().filter(|p| p.stands_on() == side).map(|p| p.area).sum::<f64>();
    let own = if options.tight { needed(parts) } else { on(0).max(on(1)) };
    let area = options.area.unwrap_or(options.room * own);
    let (aspect, is_round) = (options.aspect.max(0.1), options.form == Form::Round);
    let mut height = (area / aspect).sqrt().max(if options.tight { 3.0 } else { 10.0 });
    let is_facing = |p: &&Part| p.edge.as_ref().is_some_and(|e: &EdgeWish| e.is_facing);
    let wide = |p: &Part| p.shapes[0].extent.size().0.max(p.shapes[0].extent.size().1) as f64 / mm;
    let taken: f64 = parts.iter().filter(is_facing).map(wide).sum();
    let around = taken / EDGE_USE[usize::from(options.tight)];
    height = height.max(around / 2.0 / (1.0 + aspect));
    // Everything has to fit that must be on the board, such as a card that lies over it.
    let must = |p: &Part| {
        let r = p.shapes[0].inside.iter().fold(p.shapes[0].extent, |a, b| a.union(b.1));
        let (w, h) = (r.size().0 as f64 / mm, r.size().1 as f64 / mm);
        (w.max(h), w.min(h))
    };
    let most = parts.iter().filter(|p| !p.is_fixed).map(must).fold((0.0, 0.0), |a: (f64, f64), b| (a.0.max(b.0), a.1.max(b.1)));
    height = height.max(most.1 + 2.0);
    let width = (height * aspect).max(most.0 + 2.0);
    // And what a person wants at a place far from the corner.
    let least = parts.iter().filter_map(|p| {
        let (w, h) = p.shapes[0].extent.size();
        Some(p.wish?.least((w as f64 / mm, h as f64 / mm)))
    });
    let least = least.fold((0.0, 0.0), |a: (f64, f64), b| (a.0.max(b.0), a.1.max(b.1)));
    let (width, height) = (width.max(least.0), height.max(least.1));
    // Whole millimetres, and half ones for boards that have to be small.
    let step = if options.tight { 4.0 } else { 1.0 };
    let half = |size: f64| ((size / 2.0 * step).ceil() / step * mm) as Nm;
    let half = if is_round {
        let round = if options.area.is_some() { 1.0 } else { ROUND };
        let across = 2.0 * (area * round / std::f64::consts::PI).sqrt();
        let across = across.max(around / std::f64::consts::PI).max(most.0.hypot(most.1) + 1.0).max(least.0).max(least.1);
        pt(half(across), half(across))
    } else {
        pt(half(width), half(height))
    };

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
        let bounds = Rect { min: at, max: at + pt(2 * half.x, 2 * half.y) };
        return (Outline { form: options.form, bounds }, true);
    }
    if is_round {
        let (w, h) = fixed.size();
        let half = f64::from(half.x).max((w as f64).hypot(h as f64) / 2.0 + mm);
        let half = ((half / mm).ceil() * mm) as Nm;
        let bounds = Rect { min: middle - pt(half, half), max: middle + pt(half, half) };
        return (Outline { form: Form::Round, bounds }, true);
    }
    let r = Rect { min: middle - half, max: middle + half }.union(fixed.grown(MM));
    let bounds = Rect { min: pt(round(r.min.x), round(r.min.y)), max: pt(round(r.max.x), round(r.max.y)) };
    (Outline { form: Form::Rectangle, bounds }, true)
}

/// Puts the holes that are not on the board yet into its corners, where they stay. If there are more
/// than corners, two go to the middle of the long sides. Others are placed like parts.
pub fn holes_to_corners(parts: &mut [Part], region: &Region) {
    let holes: Vec<usize> = (0..parts.len()).filter(|&i| parts[i].kind == Kind::MountingHole && !parts[i].is_fixed && parts[i].wish.is_none()).collect();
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
    /// What to draw as the board's edge, if there is none.
    pub fn new_outline(&self) -> Option<Outline> {
        self.new_outline
    }
}
