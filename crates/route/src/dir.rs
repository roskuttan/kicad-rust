//! The eight directions tracks run in.

use crate::chain::{Chain, arc_about};
use crate::seg::distance_sq;
use ecad_geom::{Angle, Arc, Nm, Pt, Vec2, pt, round};
use ecad_poly::angle::{cos, rotated, sin, turned};
use ecad_poly::{Segment, length, resized};
use ecad_shape::ArcLine;
use std::f64::consts::{FRAC_PI_4, PI, SQRT_2};

/// How tracks turn.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CornerMode {
    /// Steps of 45 degrees.
    #[default]
    Mitered45,
    /// Steps of 45 degrees, joined by arcs.
    Rounded45,
    /// Only level and upright.
    Mitered90,
    /// Only level and upright, joined by arcs.
    Rounded90,
}

/// How two directions meet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Turn {
    Obtuse = 1,
    Right = 2,
    Acute = 4,
    Straight = 8,
    Back = 16,
    Unknown = 32,
}

/// Whether a turn is one of a set, made with `|` from [`Turn`]s.
pub fn is_one_of(turn: Turn, set: u8) -> bool {
    turn as u8 & set != 0
}

/// One of eight directions, clockwise from north, or none.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Dir(Option<u8>);

impl Dir {
    pub const NONE: Dir = Dir(None);

    /// The nearest of the eight directions.
    pub fn of(v: Pt) -> Dir {
        let (x, y) = (v.x as i64, v.y as i64);
        let exact = match (x.signum(), y.signum()) {
            (0, 0) => return Dir::NONE,
            (0, -1) => 0,
            (1, 0) => 2,
            (0, _) => 4,
            (-1, 0) => 6,
            (1, -1) if x == -y => 1,
            (1, 1) if x == y => 3,
            (-1, 1) if -x == y => 5,
            (-1, -1) if x == y => 7,
            _ => {
                let mag = 360.0 - (180.0 / PI * (-y as f64).atan2(x as f64)) + 90.0;
                let mag = if mag >= 360.0 { mag - 360.0 } else { mag };
                ((mag + 22.5) / 45.0) as u8 % 8
            }
        };
        Dir(Some(exact))
    }

    pub fn between(from: Pt, to: Pt) -> Dir {
        Dir::of(to - from)
    }

    pub fn along(s: &Segment) -> Dir {
        Dir::between(s.a, s.b)
    }

    pub fn all() -> impl Iterator<Item = Dir> {
        (0..8).map(Dir::numbered)
    }

    /// Clockwise from north, 0 to 7.
    pub fn numbered(number: usize) -> Dir {
        Dir(Some(number as u8 % 8))
    }

    pub fn number(self) -> Option<usize> {
        self.0.map(usize::from)
    }

    pub fn is_some(self) -> bool {
        self.0.is_some()
    }

    pub fn is_diagonal(self) -> bool {
        self.0.is_some_and(|d| d % 2 == 1)
    }

    fn shifted(self, by: u8) -> Dir {
        Dir(self.0.map(|d| (d + by) % 8))
    }

    pub fn opposite(self) -> Dir {
        self.shifted(4)
    }

    pub fn right(self) -> Dir {
        self.shifted(1)
    }

    pub fn left(self) -> Dir {
        self.shifted(7)
    }

    pub fn turn(self, other: Dir) -> Turn {
        let (Some(a), Some(b)) = (self.0, other.0) else { return Turn::Unknown };
        match a.abs_diff(b) {
            1 | 7 => Turn::Obtuse,
            2 | 6 => Turn::Right,
            3 | 5 => Turn::Acute,
            4 => Turn::Back,
            _ => Turn::Straight,
        }
    }

    pub fn is_obtuse(self, other: Dir) -> bool {
        self.turn(other) == Turn::Obtuse
    }

    /// One bit per direction.
    pub fn mask(self) -> u32 {
        self.0.map_or(0, |d| 1 << d)
    }

    pub fn vector(self) -> Pt {
        const STEPS: [Pt; 8] =
            [pt(0, -1), pt(1, -1), pt(1, 0), pt(1, 1), pt(0, 1), pt(-1, 1), pt(-1, 0), pt(-1, -1)];
        self.0.map_or(pt(0, 0), |d| STEPS[d as usize])
    }

    /// A track of at most two straight parts. It starts in this direction if there is one, or
    /// else as `diagonal` says.
    pub fn trace(self, from: Pt, to: Pt, diagonal: bool, mode: CornerMode) -> Chain {
        let diagonal = if self.is_some() { self.is_diagonal() } else { diagonal };
        let (w, h) = ((to.x - from.x).abs(), (to.y - from.y).abs());
        let (sw, sh) = ((to.x - from.x).signum(), (to.y - from.y).signum());
        let square = matches!(mode, CornerMode::Mitered90 | CornerMode::Rounded90);
        if w == 0 || h == 0 || (!square && h == w) {
            return Chain::from([from, to]);
        }
        let short = w.min(h);
        let slant = pt(short * sw, short * sh);
        let straight = if w > h { pt((w - h) * sw, 0) } else { pt(0, (h - w) * sh) };
        let level = if diagonal == (h >= w) { pt(w * sw, 0) } else { pt(0, h * sh) };
        let mut out = match mode {
            CornerMode::Mitered45 => {
                Chain::from([from, from + if diagonal { slant } else { straight }, to])
            }
            CornerMode::Mitered90 => Chain::from([from, from + level, to]),
            CornerMode::Rounded45 => rounded_45(from, to, straight, slant, diagonal),
            CornerMode::Rounded90 if w == h => {
                let arc = arc_about(to - level, from, to, (sh == sw) != diagonal, 0);
                return Chain::of_arc(&arc);
            }
            CornerMode::Rounded90 => rounded_90(from, to, diagonal),
        };
        out.simplify(0);
        out
    }
}

/// Without the fractions, as KiCad does with the centres of new arcs.
fn whole(v: Vec2) -> Pt {
    pt(v.x as Nm, v.y as Nm)
}

/// The arc from `start` to `end` that turns by `angle` degrees.
fn arc_turning(start: Pt, end: Pt, angle: f64) -> ArcLine {
    let center = whole(turn_center(start.vec(), end.vec(), angle));
    let mid = rotated(start - center, -angle / 2.0) + center;
    ArcLine::new(Arc { start, mid, end }, 0)
}

/// The centre of an arc that turns by `angle` degrees between two points.
fn turn_center(start: Vec2, end: Vec2, angle: f64) -> Vec2 {
    let (mut start, mut end, mut angle) = (start, end, angle);
    if angle < 0.0 {
        (start, end, angle) = (end, start, -angle);
    }
    if angle > 180.0 {
        (start, end, angle) = (end, start, 360.0 - angle);
    }
    let chord = (start - end).length();
    let half = sin(angle / 2.0);
    let middle = Vec2::new((start.x + end.x) / 2.0, (start.y + end.y) / 2.0);
    if half == 0.0 {
        return middle;
    }
    let off = chord / 2.0 * cos(angle / 2.0) / half;
    let off = if off.is_finite() { off } else { 0.0 };
    let along = |l: f64| resized_exact(end - start, l);
    start + along(chord / 2.0) + turned(along(off), -90.0)
}

/// Like [`resized`] with fractions.
fn resized_exact(v: Vec2, length: f64) -> Vec2 {
    if v.x == 0.0 && v.y == 0.0 {
        return v;
    }
    let (x, y) = if v.x.abs() == v.y.abs() {
        let side = length.abs() / SQRT_2;
        (side, side)
    } else {
        let (xx, yy, ll) = (v.x * v.x, v.y * v.y, length * length);
        ((ll * xx / (xx + yy)).sqrt(), (ll * yy / (xx + yy)).sqrt())
    };
    let sign = if length < 0.0 { -1.0 } else { 1.0 };
    Vec2::new(x.copysign(v.x) * sign, y.copysign(v.y) * sign)
}

/// A straight part and an arc that runs into the diagonal, or the other way round. Where the
/// arc would be longer than the straight part, it moves to the other end.
fn rounded_45(from: Pt, to: Pt, straight: Pt, slant: Pt, diagonal: bool) -> Chain {
    let level = straight.y == 0;
    let run = straight.x.abs().max(straight.y.abs()) - length(slant);
    let slant_sq = distance_sq(slant, pt(0, 0)) as f64;
    let straight_sq = distance_sq(straight, pt(0, 0)) as f64;
    let side_sq = if run >= 0 { slant_sq } else { straight_sq };
    let reach = (2.0 * side_sq - 2.0 * side_sq * (3.0 * FRAC_PI_4).cos()).sqrt();
    let radius = round(reach / (2.0 * (67.5 * PI / 180.0).cos()));
    let same = slant.x.signum() * slant.y.signum();
    let turn = if level { -same } else { same } as f64;
    let mut out = Chain::default();
    let mut arc = |arc: ArcLine, instead: Pt, before: Option<Pt>, after: Option<Pt>| {
        before.into_iter().for_each(|p| out.push(p));
        if arc.arc.start == arc.arc.end {
            out.push(instead)
        } else {
            out.push_arc(&arc)
        }
        after.into_iter().for_each(|p| out.push(p));
    };
    match (diagonal, run >= 0) {
        (true, true) => {
            let end = to - resized(straight, run);
            arc(arc_turning(from, end, 45.0 * turn), from, None, Some(to));
        }
        (true, false) => {
            let start = from + resized(slant, run.abs());
            arc(arc_turning(start, to, 45.0 * turn), to, Some(from), None);
        }
        (false, true) => {
            let start = from + resized(straight, run);
            arc(arc_turning(start, to, -45.0 * turn), to, Some(from), None);
        }
        (false, false) => {
            let to_center = resized_exact(turned(straight.vec(), 90.0 * turn), radius as f64);
            let center = whole(from.vec() + to_center);
            let mut a = ArcLine::around(center, from, Angle(-45.0 * turn), 0);
            // The end must lie on the line that follows.
            const NEAR: Nm = 4;
            let end = a.arc.end;
            if (end.y - to.y).abs() < NEAR {
                a = arc_turning(from, pt(end.x, to.y), 45.0 * turn);
            } else if (end.x - to.x).abs() < NEAR {
                a = arc_turning(from, pt(to.x, end.y), 45.0 * turn);
            }
            arc(a, from, None, Some(to));
        }
    }
    out
}

/// A quarter circle as large as fits, and a straight part before or after it.
fn rounded_90(from: Pt, to: Pt, arc_first: bool) -> Chain {
    let d = to - from;
    let (w, h) = (d.x.abs(), d.y.abs());
    let (sw, sh) = (d.x.signum(), d.y.signum());
    let mut out = Chain::default();
    if arc_first {
        let (end, center, clockwise) = if h > w {
            let y = from.y + w * sh;
            (pt(to.x, y), pt(from.x, y), sh != sw)
        } else {
            let x = from.x + h * sw;
            (pt(x, to.y), pt(x, from.y), sh == sw)
        };
        out.push_arc(&arc_about(center, from, end, clockwise, 0));
        out.push(to);
    } else {
        let (start, center, clockwise) = if w > h {
            let x = to.x - h * sw;
            (pt(x, from.y), pt(x, to.y), sh != sw)
        } else {
            let y = to.y - w * sh;
            (pt(from.x, y), pt(to.x, y), sh == sw)
        };
        out.push(from);
        out.push_arc(&arc_about(center, start, to, clockwise, 0));
    }
    out
}

/// Whether a segment is level, upright or diagonal, give or take a nanometre.
pub fn is_on_grid(s: &Segment) -> bool {
    let (w, h) = ((s.b.x - s.a.x).abs(), (s.b.y - s.a.y).abs());
    w <= 1 || h <= 1 || (w - h).abs() <= 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seg::seg;

    #[test]
    fn directions() {
        let all: Vec<Dir> = (0..8).map(|d| Dir(Some(d))).collect();
        for &d in &all {
            assert_eq!(Dir::of(d.vector()), d);
            assert_eq!(d.opposite().vector(), -d.vector());
            assert_eq!(d.turn(d.right()), Turn::Obtuse);
            assert_eq!(d.left().right(), d);
        }
        assert_eq!(Dir::of(pt(100, 10)), Dir::of(pt(1, 0)));
        assert_eq!(Dir::of(pt(-100, -90)), Dir::of(pt(-1, -1)));
        assert_eq!(Dir::of(pt(0, 0)), Dir::NONE);
        assert_eq!(Dir::along(&seg(pt(5, 5), pt(5, 0))), all[0]);
    }

    #[test]
    fn traces() {
        let trace = |diagonal, mode| Dir::NONE.trace(pt(0, 0), pt(3000, 1000), diagonal, mode);
        use CornerMode::*;
        assert_eq!(trace(false, Mitered45).points(), [pt(0, 0), pt(2000, 0), pt(3000, 1000)]);
        assert_eq!(trace(true, Mitered45).points(), [pt(0, 0), pt(1000, 1000), pt(3000, 1000)]);
        assert_eq!(trace(false, Mitered90).points(), [pt(0, 0), pt(3000, 0), pt(3000, 1000)]);
        let long = |to, diagonal, mode| {
            let c = Dir::NONE.trace(pt(0, 0), to, diagonal, mode);
            assert_eq!((c.first(), c.last(), c.arcs().len()), (pt(0, 0), to, 1));
            c.length()
        };
        for to in [pt(30_000_000, 10_000_000), pt(-9_000_000, 10_000_000)] {
            for diagonal in [false, true] {
                for mode in [Rounded45, Rounded90] {
                    let corner = if mode == Rounded45 { Mitered45 } else { Mitered90 };
                    let sharp = Dir::NONE.trace(pt(0, 0), to, diagonal, corner).length();
                    let l = long(to, diagonal, mode);
                    assert!(l < sharp && l > sharp * 3 / 4, "{to:?} {diagonal} {mode:?}");
                }
            }
        }
    }
}
