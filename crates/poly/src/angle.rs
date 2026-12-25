//! Angles in degrees, with the shortcuts KiCad takes, so the last bit comes out the same.

use ecad_geom::{Pt, Vec2};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// Unlike [`f64::to_degrees`], this divides, as KiCad does.
pub fn degrees(radians: f64) -> f64 {
    radians / (PI / 180.0)
}

/// Brings the angle to `0..360`.
pub fn normalized(a: f64) -> f64 {
    let mut a = if a.abs() < 720.0 { a } else { a % 360.0 + 360f64.copysign(a) };
    while a < 0.0 {
        a += 360.0;
    }
    while a >= 360.0 {
        a -= 360.0;
    }
    a
}

pub fn sin(a: f64) -> f64 {
    match normalized(a) {
        0.0 | 180.0 => 0.0,
        45.0 | 135.0 => FRAC_1_SQRT_2,
        225.0 | 315.0 => -FRAC_1_SQRT_2,
        90.0 => 1.0,
        270.0 => -1.0,
        _ => a.to_radians().sin(),
    }
}

pub fn cos(a: f64) -> f64 {
    match normalized(a) {
        0.0 => 1.0,
        180.0 => -1.0,
        90.0 | 270.0 => 0.0,
        45.0 | 315.0 => FRAC_1_SQRT_2,
        135.0 | 225.0 => -FRAC_1_SQRT_2,
        _ => a.to_radians().cos(),
    }
}

/// The direction of a vector, in `-180..=180`.
pub fn of(v: Vec2) -> f64 {
    match (v.x, v.y) {
        (0.0, 0.0) => 0.0,
        (x, 0.0) => {
            if x >= 0.0 {
                0.0
            } else {
                -180.0
            }
        }
        (0.0, y) => {
            if y >= 0.0 {
                90.0
            } else {
                -90.0
            }
        }
        (x, y) if x == y => {
            if x >= 0.0 {
                45.0
            } else {
                -135.0
            }
        }
        (x, y) if x == -y => {
            if x >= 0.0 {
                -45.0
            } else {
                135.0
            }
        }
        (x, y) => degrees(y.atan2(x)),
    }
}

/// Turns a point around the origin.
pub fn rotated(p: Pt, angle: f64) -> Pt {
    turned(p.vec(), angle).round()
}

pub fn turned(v: Vec2, angle: f64) -> Vec2 {
    let angle = normalized(angle);
    match angle {
        0.0 => v,
        90.0 => Vec2::new(v.y, -v.x),
        180.0 => Vec2::new(-v.x, -v.y),
        270.0 => Vec2::new(-v.y, v.x),
        _ => {
            let (sin, cos) = (sin(angle), cos(angle));
            Vec2::new(v.y * sin + v.x * cos, v.y * cos - v.x * sin)
        }
    }
}
