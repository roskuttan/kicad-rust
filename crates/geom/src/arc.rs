use crate::{Pt, Rect, Vec2};
use std::f64::consts::TAU;

/// A circular arc through three points.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Arc {
    pub start: Pt,
    pub mid: Pt,
    pub end: Pt,
}

/// The circle an [`Arc`] lies on. Angles are in radians in file axes: y grows down.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Circle {
    pub center: Vec2,
    pub radius: f64,
    pub start_angle: f64,
    /// Signed, at most one full turn.
    pub sweep: f64,
}

impl Arc {
    /// `None` when the points lie on a line, so there is no circle.
    pub fn circle(&self) -> Option<Circle> {
        let (a, m, b) = (self.start.vec(), self.mid.vec(), self.end.vec());
        if self.start == self.end {
            // A full circle: the middle point is opposite the start.
            if self.start == self.mid {
                return None;
            }
            let center = Vec2::new((a.x + m.x) / 2.0, (a.y + m.y) / 2.0);
            let d = a - center;
            return Some(Circle {
                center,
                radius: d.length(),
                start_angle: d.y.atan2(d.x),
                sweep: TAU,
            });
        }
        // Work relative to the middle point: coordinates are large and arcs are small.
        let (p, q) = (a - m, b - m);
        let det = 2.0 * p.cross(q);
        if det == 0.0 {
            return None;
        }
        let (pp, qq) = (p.dot(p), q.dot(q));
        let c = Vec2::new((q.y * pp - p.y * qq) / det, (p.x * qq - q.x * pp) / det);
        let center = c + m;
        let radius = c.length();
        let at = |v: Vec2| (v.y - center.y).atan2(v.x - center.x);
        let start_angle = at(a);
        let to_mid = (at(m) - start_angle).rem_euclid(TAU);
        let to_end = (at(b) - start_angle).rem_euclid(TAU);
        let sweep = if to_mid <= to_end {
            to_end
        } else {
            to_end - TAU
        };
        Some(Circle {
            center,
            radius,
            start_angle,
            sweep,
        })
    }

    /// Points along the arc, ends included, never further than `tolerance` nm from the true arc.
    /// Collinear arcs give a straight line.
    pub fn points(&self, tolerance: f64) -> Vec<Pt> {
        let Some(c) = self.circle() else {
            return vec![self.start, self.end];
        };
        let n = circle_segments(c.radius, tolerance) as f64;
        let steps = ((n * c.sweep.abs() / TAU).ceil() as usize).max(1);
        let mut out = Vec::with_capacity(steps + 1);
        out.push(self.start);
        for i in 1..steps {
            let a = c.start_angle + c.sweep * i as f64 / steps as f64;
            out.push((c.center + Vec2::new(a.cos(), a.sin()).scaled(c.radius)).round());
        }
        out.push(self.end);
        out
    }

    pub fn bounds(&self) -> Rect {
        let mut r = Rect::of([self.start, self.mid, self.end]);
        if let Some(c) = self.circle() {
            for quarter in 0..4 {
                let a = quarter as f64 * TAU / 4.0;
                let from_start = if c.sweep >= 0.0 {
                    a - c.start_angle
                } else {
                    c.start_angle - a
                };
                if from_start.rem_euclid(TAU) <= c.sweep.abs() {
                    r.add((c.center + Vec2::new(a.cos(), a.sin()).scaled(c.radius)).round());
                }
            }
        }
        r
    }
}

/// How many straight pieces a full circle needs to stay within `tolerance` of the true one.
pub fn circle_segments(radius: f64, tolerance: f64) -> u32 {
    if radius <= tolerance || radius <= 0.0 {
        return 8;
    }
    let half = (1.0 - tolerance / radius).acos();
    ((TAU / (2.0 * half)).ceil() as u32).clamp(8, 4096)
}
