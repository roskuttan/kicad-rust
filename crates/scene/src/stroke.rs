//! Drawings: lines, rectangles, curves, dashes and hatching.

use crate::sink::Sink;
use crate::{Surface, TOLERANCE};
use ecad_board::{Fill, Geometry, LineStyle};
use ecad_geom::{Angle, Nm, Pt, Rect, Vec2, circle_segments};
use std::f64::consts::TAU;

/// Lengths of dashes and gaps, in line widths.
#[derive(Clone, Copy)]
pub(crate) struct Dashes {
    pub dash: f64,
    pub gap: f64,
}

/// How a drawing is drawn.
#[derive(Clone, Copy)]
pub(crate) struct Look {
    pub width: Nm,
    pub style: LineStyle,
    pub fill: Fill,
    pub dashes: Dashes,
    /// Widens it all around, for openings in the solder mask.
    pub grow: Nm,
}

/// A drawing as a chain of points, and whether it is closed.
pub(crate) fn path(g: &Geometry) -> (Vec<Pt>, bool) {
    match g {
        Geometry::Line(a, b) => (vec![*a, *b], false),
        Geometry::Rect {
            a,
            b,
            radius,
            angle,
        } => (rect(*a, *b, *radius, *angle), true),
        Geometry::Circle { center, radius } => {
            let n = circle_segments(*radius as f64, TOLERANCE);
            let at = |i: u32| {
                let t = TAU * i as f64 / n as f64;
                (center.vec() + Vec2::new(t.cos(), t.sin()).scaled(*radius as f64)).round()
            };
            ((0..n).map(at).collect(), true)
        }
        Geometry::Arc(arc) => (arc.points(TOLERANCE), false),
        Geometry::Polygon(c) => (c.flat(TOLERANCE), true),
        Geometry::Bezier(p) => (bezier(p.map(Pt::vec)), false),
        Geometry::Ellipse {
            center,
            major,
            minor,
            rotation,
            arc,
        } => {
            let (major, minor) = (*major as f64, *minor as f64);
            let (from, to) = match arc {
                Some((from, to)) => {
                    let sweep = (to.0 - from.0).rem_euclid(360.0);
                    (from.0.to_radians(), (from.0 + sweep).to_radians())
                }
                None => (0.0, TAU),
            };
            let n = circle_segments(major.max(minor), TOLERANCE) as f64;
            let n = ((n * (to - from) / TAU).ceil() as u32).max(2);
            let at = |i: u32| {
                let t = from + (to - from) * i as f64 / n as f64;
                let p = Vec2::new(major * t.cos(), minor * t.sin());
                // KiCad turns ellipses clockwise on screen.
                (p.rotated(-*rotation) + center.vec()).round()
            };
            let last = if arc.is_some() { n + 1 } else { n };
            ((0..last).map(at).collect(), arc.is_none())
        }
    }
}

/// Corners turned by `angle` around `a`.
fn rect(a: Pt, b: Pt, radius: Nm, angle: Angle) -> Vec<Pt> {
    let (w, h) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let (lo, hi) = (
        Vec2::new(w.min(0.0), h.min(0.0)),
        Vec2::new(w.max(0.0), h.max(0.0)),
    );
    let r = (radius as f64)
        .min((hi.x - lo.x) / 2.0)
        .min((hi.y - lo.y) / 2.0)
        .max(0.0);
    let corners = [
        (Vec2::new(lo.x, lo.y), r),
        (Vec2::new(hi.x, lo.y), r),
        (Vec2::new(hi.x, hi.y), r),
        (Vec2::new(lo.x, hi.y), r),
    ];
    rounded(&corners)
        .into_iter()
        .map(|p| (p.rotated(angle) + a.vec()).round())
        .collect()
}

/// A convex outline with some of its corners cut round.
pub(crate) fn rounded(corners: &[(Vec2, f64)]) -> Vec<Vec2> {
    let n = corners.len();
    let mut out = Vec::new();
    for i in 0..n {
        let (p, r) = corners[i];
        if r <= 0.0 {
            out.push(p);
            continue;
        }
        let unit = |v: Vec2| v.scaled(1.0 / v.length().max(1e-9));
        let back = unit(corners[(i + n - 1) % n].0 - p);
        let ahead = unit(corners[(i + 1) % n].0 - p);
        let half = (back.dot(ahead).clamp(-1.0, 1.0)).acos() / 2.0;
        let reach = r / half.tan();
        let center = p + unit(back + ahead).scaled(r / half.sin());
        let (from, to) = (
            p + back.scaled(reach) - center,
            p + ahead.scaled(reach) - center,
        );
        let sweep = from.cross(to).atan2(from.dot(to));
        let steps = (circle_segments(r, TOLERANCE) as f64 * sweep.abs() / TAU)
            .ceil()
            .max(1.0);
        for k in 0..=steps as u32 {
            let (s, c) = (sweep * k as f64 / steps).sin_cos();
            out.push(center + Vec2::new(from.x * c - from.y * s, from.x * s + from.y * c));
        }
    }
    out
}

pub(crate) fn bezier(p: [Vec2; 4]) -> Vec<Pt> {
    // How far the curve bends away from evenly spaced points on a line.
    let bend = (p[0] - p[1].scaled(2.0) + p[2])
        .length()
        .max((p[1] - p[2].scaled(2.0) + p[3]).length());
    let n = ((0.75 * bend / TOLERANCE).sqrt().ceil() as u32).clamp(1, 4096);
    let at = |i: u32| {
        let t = i as f64 / n as f64;
        let u = 1.0 - t;
        let sum = p[0].scaled(u * u * u)
            + p[1].scaled(3.0 * u * u * t)
            + p[2].scaled(3.0 * u * t * t)
            + p[3].scaled(t * t * t);
        sum.round()
    };
    (0..=n).map(at).collect()
}

impl Sink {
    /// Draws outline and fill.
    pub fn drawing(&mut self, s: Surface, g: &Geometry, look: Look) {
        let Look {
            width,
            style,
            fill,
            dashes,
            grow,
        } = look;
        let pen = (width + 2 * grow) as f64;
        if let Geometry::Circle { center, radius } = g
            && fill == Fill::Solid
        {
            return self.disc(s, center.vec(), (2.0 * *radius as f64 + pen).max(0.0));
        }
        let pen = pen.max(0.0);
        if let (Geometry::Line(a, b), LineStyle::Solid) = (g, style) {
            return self.line(s, a.vec(), b.vec(), pen);
        }
        let (mut points, closed) = path(g);
        if closed && fill == Fill::Solid {
            self.polygon(s, points.clone());
        } else if closed && fill != Fill::None {
            self.hatch(s, &points, width, fill);
        }
        if pen <= 0.0 {
            return;
        }
        if closed && points.len() > 1 {
            points.push(points[0]);
        }
        let pattern = pattern(style, pen, dashes);
        if pattern.is_empty() {
            return self.polyline(s, points, pen as Nm);
        }
        // Straight edges each start their own dash, curves carry it on.
        let smooth = !matches!(
            g,
            Geometry::Line(..) | Geometry::Rect { .. } | Geometry::Polygon(_)
        );
        let (mut step, mut left) = (0, pattern[0]);
        for w in points.windows(2) {
            if !smooth {
                (step, left) = (0, pattern[0]);
            }
            let (a, d) = (w[0].vec(), w[1].vec() - w[0].vec());
            let length = d.length();
            let mut done = 0.0;
            while done < length {
                let to = (done + left).min(length);
                if step % 2 == 0 {
                    let at = |t: f64| a + d.scaled(t / length);
                    self.line(s, at(done), at(to), pen);
                }
                left -= to - done;
                done = to;
                if left <= 0.0 {
                    step = (step + 1) % pattern.len();
                    left = pattern[step];
                }
            }
        }
    }

    fn hatch(&mut self, s: Surface, outline: &[Pt], width: Nm, fill: Fill) {
        let pen = (width as f64).max(1.0);
        // KiCad's spacing: ten line widths, measured along the axis.
        let pitch = pen * 10.0;
        let box_ = Rect::of(outline.iter().copied());
        let slopes: &[f64] = match fill {
            Fill::Hatch => &[-1.0],
            Fill::ReverseHatch => &[1.0],
            _ => &[-1.0, 1.0],
        };
        for &slope in slopes {
            // Lines y = slope * x + c.
            let c = |p: Pt| p.y as f64 - slope * p.x as f64;
            let ends = [
                box_.min,
                box_.max,
                Pt {
                    x: box_.min.x,
                    y: box_.max.y,
                },
                Pt {
                    x: box_.max.x,
                    y: box_.min.y,
                },
            ];
            let lo = ends.iter().map(|&p| c(p)).fold(f64::MAX, f64::min);
            let hi = ends.iter().map(|&p| c(p)).fold(f64::MIN, f64::max);
            if (hi - lo) / pitch > 20_000.0 {
                continue;
            }
            let mut at = (lo / pitch).ceil() * pitch;
            while at < hi {
                let mut hits: Vec<Vec2> = Vec::new();
                for i in 0..outline.len() {
                    let (p, q) = (outline[i], outline[(i + 1) % outline.len()]);
                    let (cp, cq) = (c(p) - at, c(q) - at);
                    if (cp < 0.0) != (cq < 0.0) {
                        hits.push(p.vec() + (q.vec() - p.vec()).scaled(cp / (cp - cq)));
                    }
                }
                hits.sort_by(|a, b| a.x.total_cmp(&b.x));
                for pair in hits.chunks_exact(2) {
                    self.line(s, pair[0], pair[1], pen);
                }
                at += pitch;
            }
        }
    }
}

/// Dash, gap, dash, gap... as KiCad spaces them, allowing for the round ends of the pen.
fn pattern(style: LineStyle, width: f64, d: Dashes) -> Vec<f64> {
    let dash = (d.dash - 1.0).max(1.0) * width;
    let gap = (d.gap + 1.0).max(1.0) * width;
    let dot = 0.2 * width;
    match style {
        _ if width <= 0.0 => vec![],
        LineStyle::Solid => vec![],
        LineStyle::Dash => vec![dash, gap],
        LineStyle::Dot => vec![dot, gap],
        LineStyle::DashDot => vec![dash, gap, dot, gap],
        LineStyle::DashDotDot => vec![dash, gap, dot, gap, dot, gap],
    }
}
