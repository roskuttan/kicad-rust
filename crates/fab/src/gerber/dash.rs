//! Cuts lines into dashes and dots. Follows KiCad's `STROKE_PARAMS::Stroke`.

use ecad_board::LineStyle;
use ecad_geom::{Nm, Pt, Rect, Vec2, pt, round};
use ecad_poly::angle;

/// Lengths of dashes and gaps in line widths. KiCad does not use the board's own here.
const DASH: f64 = 12.0;
const GAP: f64 = 3.0;
/// No line is cut into more pieces than this.
const MOST: usize = 10_000;
/// Dashes along a curve are drawn in pieces of this many degrees.
const STEP: f64 = 0.5;
/// How many pieces an ellipse is measured in.
const MEASURED: usize = 1024;

pub enum Track {
    Line(Pt, Pt),
    /// Runs clockwise on screen. It is a whole circle when it ends where it starts.
    Arc {
        center: Pt,
        start: Pt,
        end: Pt,
        radius: f64,
    },
    /// The dashes go on around the corners.
    Chain(Vec<Pt>),
    /// Angles in degrees.
    Ellipse {
        center: Pt,
        major: Nm,
        minor: Nm,
        rotation: f64,
        part: Option<(f64, f64)>,
    },
}

/// Lengths of drawn parts and gaps in turn.
struct Pattern {
    lengths: Vec<f64>,
    /// Whether the first part is a dash, which follows curves. Dots are straight.
    dash: bool,
}

impl Pattern {
    fn new(style: LineStyle, width: Nm) -> Pattern {
        let width = width as f64;
        let (dash, gap) = ((DASH - 1.0) * width, (GAP + 1.0) * width);
        let dot = 0.2 * width;
        let lengths = match style {
            LineStyle::Solid | LineStyle::Dash => vec![dash, gap],
            LineStyle::Dot => vec![dot, gap],
            LineStyle::DashDot => vec![dash, gap, dot, gap],
            LineStyle::DashDotDot => vec![dash, gap, dot, gap, dot, gap],
        };
        Pattern { lengths, dash: style != LineStyle::Dot }
    }

    fn length(&self, i: usize) -> f64 {
        self.lengths[i % self.lengths.len()]
    }
}

pub fn dashes(track: &Track, style: LineStyle, width: Nm, mut draw: impl FnMut(Pt, Pt)) {
    let pattern = Pattern::new(style, width);
    match track {
        Track::Line(a, b) => line(*a, *b, &pattern, draw),
        Track::Arc { center, start, end, radius } => {
            arc(*center, *start, *end, *radius, &pattern, draw)
        }
        Track::Chain(points) => chain(points, &pattern, draw),
        Track::Ellipse { center, major, minor, rotation, part } => {
            let (sin, cos) = (angle::sin(*rotation), angle::cos(*rotation));
            let at = |sin_t: f64, cos_t: f64| {
                let (x, y) = (*major as f64 * cos_t, *minor as f64 * sin_t);
                Vec2::new(x * cos - y * sin, x * sin + y * cos)
            };
            let (mut from, mut to) = part.unwrap_or((0.0, 360.0));
            if from == to {
                to += 360.0;
            }
            if from > to {
                if to < 0.0 {
                    to = angle::normalized(to);
                } else {
                    from = angle::normalized(from) - 360.0;
                }
            }
            let (first, last) = (from.to_radians(), to.to_radians());
            let angle_at = |i: usize| first + (last - first) * i as f64 / MEASURED as f64;
            let mut lengths = vec![0.0];
            let mut previous = at(first.sin(), first.cos());
            for i in 1..=MEASURED {
                let next = at(angle_at(i).sin(), angle_at(i).cos());
                lengths.push(lengths[i - 1] + (next - previous).length());
                previous = next;
            }
            let whole = lengths[MEASURED];
            let after = |length: f64| {
                if length >= whole {
                    return angle::degrees(last);
                }
                let i = lengths.partition_point(|&l| l <= length).max(1) - 1;
                let piece = lengths[i + 1] - lengths[i];
                let part = if piece > 0.0 { (length - lengths[i]) / piece } else { 0.0 };
                angle::degrees(angle_at(i) + part * (angle_at(i + 1) - angle_at(i)))
            };
            let place = |a: f64| at(angle::sin(a), angle::cos(a)).round() + *center;
            let mut done = 0.0;
            for i in 0..MOST {
                if done >= whole {
                    break;
                }
                let next = (done + pattern.length(i)).min(whole);
                if i % 2 == 0 {
                    steps(after(done), after(next), |a, b| draw(place(a), place(b)));
                }
                done = next;
            }
        }
    }
}

fn steps(from: f64, to: f64, mut draw: impl FnMut(f64, f64)) {
    let mut a = from;
    while a < to {
        draw(a, (a + STEP).min(to));
        a += STEP;
    }
}

fn line(a: Pt, b: Pt, pattern: &Pattern, mut draw: impl FnMut(Pt, Pt)) {
    let bounds = Rect::of([a, b]);
    let (mut at, d) = (a.vec(), b.vec() - a.vec());
    let theta = d.y.atan2(d.x);
    for i in 0..MOST {
        let length = pattern.length(i);
        let next = Vec2::new(at.x + length * theta.cos(), at.y + length * theta.sin());
        let Some((from, to)) = clip(&bounds, at.round(), next.round()) else { return };
        if i % 2 == 0 {
            draw(from, to);
        }
        at = next;
    }
}

/// The part of a line inside of a box.
fn clip(bounds: &Rect, mut a: Pt, mut b: Pt) -> Option<(Pt, Pt)> {
    let (min, max) = (bounds.min, bounds.max);
    let sides = |p: Pt| [p.y > max.y, p.y < min.y, p.x > max.x, p.x < min.x];
    loop {
        let (out_a, out_b) = (sides(a), sides(b));
        if out_a == [false; 4] && out_b == [false; 4] {
            return Some((a, b));
        }
        if out_a.iter().zip(out_b).any(|(a, b)| *a && b) {
            return None;
        }
        let out = if out_a != [false; 4] { out_a } else { out_b };
        let (dx, dy) = (b.x as i64 - a.x as i64, b.y as i64 - a.y as i64);
        let on_row = |y: Nm| pt((a.x as i64 + dx * (y as i64 - a.y as i64) / dy) as Nm, y);
        let on_column = |x: Nm| pt(x, (a.y as i64 + dy * (x as i64 - a.x as i64) / dx) as Nm);
        let p = match out {
            [true, ..] => on_row(max.y),
            [_, true, ..] => on_row(min.y),
            [_, _, true, _] => on_column(max.x),
            _ => on_column(min.x),
        };
        if out == out_a {
            a = p;
        } else {
            b = p;
        }
    }
}

fn arc(center: Pt, start: Pt, end: Pt, r: f64, pattern: &Pattern, mut draw: impl FnMut(Pt, Pt)) {
    let around = std::f64::consts::TAU * r;
    let mut from = angle::of((start - center).vec());
    let mut to = angle::of((end - center).vec());
    if to == from {
        to = from + 360.0;
    }
    if from > to {
        if to < 0.0 {
            to = angle::normalized(to);
        } else {
            from = angle::normalized(from) - 360.0;
        }
    }
    let at = |a: f64| center + pt(round(r * angle::cos(a)), round(r * angle::sin(a)));
    for i in 0..MOST {
        if from >= to {
            return;
        }
        let next = (from + 360.0 * pattern.length(i) / around).min(to);
        if i % 2 == 0 {
            if pattern.dash && i % pattern.lengths.len() == 0 {
                steps(from, next, |a, b| draw(at(a), at(b)));
            } else {
                draw(at(from), at(next));
            }
        }
        from = next;
    }
}

fn chain(points: &[Pt], pattern: &Pattern, mut draw: impl FnMut(Pt, Pt)) {
    if pattern.lengths.iter().sum::<f64>() <= 0.0 {
        return;
    }
    let (mut part, mut left) = (0, pattern.length(0));
    for w in points.windows(2) {
        let d = w[1].vec() - w[0].vec();
        let length = (d.x * d.x + d.y * d.y).sqrt();
        if length == 0.0 {
            continue;
        }
        let step = Vec2::new(d.x / length, d.y / length);
        let (mut at, mut walked) = (w[0].vec(), 0.0);
        while walked < length {
            let go = left.min(length - walked);
            let next = at + step.scaled(go);
            if part % 2 == 0 {
                draw(at.round(), next.round());
            }
            walked += go;
            left -= go;
            at = next;
            if left <= 0.0 {
                part += 1;
                left = pattern.length(part);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashes_end_with_the_line() {
        let mut out = Vec::new();
        let track = Track::Line(pt(0, 0), pt(2000, 0));
        dashes(&track, LineStyle::Dash, 100, |a, b| out.push((a.x, b.x)));
        assert_eq!(out, [(0, 1100), (1500, 2000)]);
    }

    #[test]
    fn dashes_go_around_corners() {
        let mut out = Vec::new();
        let track = Track::Chain(vec![pt(0, 0), pt(1000, 0), pt(1000, 1000)]);
        dashes(&track, LineStyle::Dash, 100, |a, b| out.push((a, b)));
        assert_eq!(out[1], (pt(1000, 0), pt(1000, 100)));
    }
}
