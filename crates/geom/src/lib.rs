//! Board geometry in whole nanometres, with y pointing down and angles counter-clockwise on
//! screen, as in KiCad. Rounding follows KiCad too, so positions computed here match its own.

mod arc;
mod chain;
mod drawing;
mod num;

pub use arc::{Arc, circle_segments};
pub use chain::Chain;
pub use drawing::{Color, EndShape, Fill, Geometry, HAlign, LineEnd, LineStyle, Stroke, VAlign};
pub use num::{format_mm, parse_mm};

use std::f64::consts::FRAC_1_SQRT_2;
use std::ops::{Add, AddAssign, Neg, Sub};

/// A length or coordinate in nanometres. The range is a little over 2 m either way.
pub type Nm = i32;

pub const MM: Nm = 1_000_000;

/// Rounds half away from zero and clamps to the coordinate range.
pub fn round(v: f64) -> Nm {
    // `as` saturates and maps NaN to 0.
    v.round() as Nm
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub struct Pt {
    pub x: Nm,
    pub y: Nm,
}

pub const fn pt(x: Nm, y: Nm) -> Pt {
    Pt { x, y }
}

impl Pt {
    pub fn vec(self) -> Vec2 {
        Vec2 { x: self.x as f64, y: self.y as f64 }
    }

    pub fn distance(self, other: Pt) -> f64 {
        (self.vec() - other.vec()).length()
    }

    pub fn distance_sq(self, other: Pt) -> i128 {
        let dx = self.x as i128 - other.x as i128;
        let dy = self.y as i128 - other.y as i128;
        dx * dx + dy * dy
    }

    /// Turns the point around the origin. Quarter turns are exact.
    pub fn rotated(self, angle: Angle) -> Pt {
        match angle.normalized().0 {
            0.0 => self,
            90.0 => pt(self.y, self.x.saturating_neg()),
            180.0 => -self,
            270.0 => pt(self.y.saturating_neg(), self.x),
            _ => self.vec().rotated(angle).round(),
        }
    }
}

impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        pt(self.x.saturating_add(o.x), self.y.saturating_add(o.y))
    }
}

impl AddAssign for Pt {
    fn add_assign(&mut self, o: Pt) {
        *self = *self + o;
    }
}

impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        pt(self.x.saturating_sub(o.x), self.y.saturating_sub(o.y))
    }
}

impl Neg for Pt {
    type Output = Pt;
    fn neg(self) -> Pt {
        pt(self.x.saturating_neg(), self.y.saturating_neg())
    }
}

/// A point or direction with fractions of a nanometre, for intermediate results.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    pub const fn new(x: f64, y: f64) -> Vec2 {
        Vec2 { x, y }
    }

    pub fn round(self) -> Pt {
        pt(round(self.x), round(self.y))
    }

    pub fn length(self) -> f64 {
        self.x.hypot(self.y)
    }

    pub fn dot(self, o: Vec2) -> f64 {
        self.x * o.x + self.y * o.y
    }

    pub fn cross(self, o: Vec2) -> f64 {
        self.x * o.y - self.y * o.x
    }

    pub fn scaled(self, k: f64) -> Vec2 {
        Vec2::new(self.x * k, self.y * k)
    }

    pub fn rotated(self, angle: Angle) -> Vec2 {
        let (sin, cos) = angle.sin_cos();
        Vec2::new(self.y * sin + self.x * cos, self.y * cos - self.x * sin)
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x - o.x, self.y - o.y)
    }
}

/// An angle in degrees.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug, Default)]
pub struct Angle(pub f64);

impl Angle {
    pub const ZERO: Angle = Angle(0.0);

    /// The same direction in `0..360`.
    pub fn normalized(self) -> Angle {
        let a = self.0.rem_euclid(360.0);
        // A tiny negative angle can round up to a full turn.
        Angle(if a >= 360.0 { 0.0 } else { a })
    }

    pub fn sin_cos(self) -> (f64, f64) {
        match self.normalized().0 {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            // As in KiCad, so that the last bit is the same.
            45.0 => (FRAC_1_SQRT_2, FRAC_1_SQRT_2),
            135.0 => (FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
            225.0 => (-FRAC_1_SQRT_2, -FRAC_1_SQRT_2),
            315.0 => (-FRAC_1_SQRT_2, FRAC_1_SQRT_2),
            a => a.to_radians().sin_cos(),
        }
    }
}

impl Add for Angle {
    type Output = Angle;
    fn add(self, o: Angle) -> Angle {
        Angle(self.0 + o.0)
    }
}

impl Sub for Angle {
    type Output = Angle;
    fn sub(self, o: Angle) -> Angle {
        Angle(self.0 - o.0)
    }
}

impl Neg for Angle {
    type Output = Angle;
    fn neg(self) -> Angle {
        Angle(-self.0)
    }
}

/// Where a footprint sits: scale first, then turn, then move.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Transform {
    pub translate: Pt,
    pub rotate: Angle,
    pub scale: (f64, f64),
}

impl Default for Transform {
    fn default() -> Self {
        Transform { translate: Pt::default(), rotate: Angle::ZERO, scale: (1.0, 1.0) }
    }
}

impl Transform {
    pub fn has_unit_scale(&self) -> bool {
        self.scale == (1.0, 1.0)
    }

    pub fn apply(&self, p: Pt) -> Pt {
        if self.has_unit_scale() {
            return p.rotated(self.rotate) + self.translate;
        }
        let v = Vec2::new(p.x as f64 * self.scale.0, p.y as f64 * self.scale.1);
        (v.rotated(self.rotate) + self.translate.vec()).round()
    }

    pub fn invert(&self, p: Pt) -> Pt {
        if self.has_unit_scale() {
            return (p - self.translate).rotated(-self.rotate);
        }
        let v = (p.vec() - self.translate.vec()).rotated(-self.rotate);
        Vec2::new(v.x / self.scale.0, v.y / self.scale.1).round()
    }

    /// Scales a length that has no direction, such as a line width.
    pub fn apply_length(&self, length: Nm) -> Nm {
        if self.has_unit_scale() {
            return length;
        }
        round(length as f64 * (self.scale.0 * self.scale.1).sqrt())
    }
}

/// An axis-aligned rectangle. It may be empty.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub min: Pt,
    pub max: Pt,
}

impl Default for Rect {
    fn default() -> Self {
        Rect::EMPTY
    }
}

impl Rect {
    pub const EMPTY: Rect = Rect { min: pt(Nm::MAX, Nm::MAX), max: pt(Nm::MIN, Nm::MIN) };

    pub fn of(points: impl IntoIterator<Item = Pt>) -> Rect {
        let mut r = Rect::EMPTY;
        points.into_iter().for_each(|p| r.add(p));
        r
    }

    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y
    }

    pub fn add(&mut self, p: Pt) {
        self.min = pt(self.min.x.min(p.x), self.min.y.min(p.y));
        self.max = pt(self.max.x.max(p.x), self.max.y.max(p.y));
    }

    pub fn union(self, o: Rect) -> Rect {
        Rect {
            min: pt(self.min.x.min(o.min.x), self.min.y.min(o.min.y)),
            max: pt(self.max.x.max(o.max.x), self.max.y.max(o.max.y)),
        }
    }

    pub fn grown(self, by: Nm) -> Rect {
        if self.is_empty() {
            return self;
        }
        Rect { min: self.min - pt(by, by), max: self.max + pt(by, by) }
    }

    pub fn contains(&self, p: Pt) -> bool {
        (self.min.x..=self.max.x).contains(&p.x) && (self.min.y..=self.max.y).contains(&p.y)
    }

    pub fn touches(&self, o: &Rect) -> bool {
        self.min.x <= o.max.x && o.min.x <= self.max.x && self.min.y <= o.max.y && o.min.y <= self.max.y
    }

    /// Width and height. These do not fit [`Nm`] for the largest rectangles.
    pub fn size(&self) -> (i64, i64) {
        if self.is_empty() {
            return (0, 0);
        }
        (self.max.x as i64 - self.min.x as i64, self.max.y as i64 - self.min.y as i64)
    }
}
