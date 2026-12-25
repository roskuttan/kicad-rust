//! Works out what a dimension looks like. Follows `PCB_DIMENSION_BASE` and its kinds.

use ecad_board::{
    Dimension, DimensionFormat, DimensionKind, Text, TextFrame, TextPlace, Units, UnitsStyle,
};
use ecad_geom::{Angle, Nm, Pt, Rect, pt, round};

const HALF_ARROW: f64 = 27.5;

/// A dimension as it is drawn.
#[derive(Clone, Debug)]
pub struct Drawing {
    pub text: Text,
    pub lines: Vec<(Pt, Pt)>,
    /// Centre and radius of a frame around the text.
    pub circle: Option<(Pt, Nm)>,
}

impl Drawing {
    /// `resolve` fills in names such as `${TITLE}` in a text.
    pub fn new(d: &Dimension, resolve: impl Fn(&str) -> String) -> Drawing {
        let mut out = Drawing {
            text: d.text.clone(),
            lines: Vec::new(),
            circle: None,
        };
        match d.kind {
            DimensionKind::Aligned { height } => out.aligned(d, height, None, &resolve),
            DimensionKind::Orthogonal { height, vertical } => {
                out.aligned(d, height, Some(vertical), &resolve)
            }
            DimensionKind::Leader { frame } => out.leader(d, frame, &resolve),
            DimensionKind::Radial { leader } => out.radial(d, leader, &resolve),
            DimensionKind::Center => {
                out.text.position = d.start;
                out.text.text = resolve(&words(&d.format, 0));
                let arm = d.end - d.start;
                out.cross(d.start, arm);
            }
        }
        out
    }

    /// `vertical` is set for a dimension that measures along one axis only.
    fn aligned(
        &mut self,
        d: &Dimension,
        height: Nm,
        vertical: Option<bool>,
        resolve: &dyn Fn(&str) -> String,
    ) {
        let span = d.end - d.start;
        let up = match vertical {
            Some(false) => pt(0, height),
            Some(true) => pt(height, 0),
            None if height > 0 => pt(-span.y, span.x),
            None => pt(span.y, -span.x),
        };
        let measured = match vertical {
            Some(false) => span.x.saturating_abs(),
            Some(true) => span.y.saturating_abs(),
            None => round(span.vec().length()),
        };
        let reach = height.saturating_abs();
        let beyond = reach - d.extension_offset + d.extension_height;
        let from = d.start + resized(up, d.extension_offset);
        self.lines.push((from, from + resized(up, beyond)));

        let bar_start = d.start + resized(up, reach);
        let bar_end = match vertical {
            None => d.end + resized(up, reach),
            Some(false) => pt(d.end.x, bar_start.y),
            Some(true) => pt(bar_start.x, d.end.y),
        };
        if vertical.is_none() {
            let from = d.end + resized(up, d.extension_offset);
            self.lines.push((from, from + resized(up, beyond)));
        } else {
            let back = d.end - bar_end;
            let length = back.vec().length() as Nm - d.extension_offset + d.extension_height;
            let from = bar_end - resized(back, d.extension_height);
            self.lines.push((from, from + resized(back, length)));
        }

        let bar = bar_end - bar_start;
        let middle = pt(bar.x / 2, bar.y / 2);
        let t = &mut self.text;
        match d.text_place {
            TextPlace::Outside => {
                let quarter = match (middle.x.signum(), middle.y.signum()) {
                    (0, y) => -90.0 * y as f64,
                    (x, _) => 90.0 * x as f64,
                };
                let away = resized(middle.rotated(Angle(quarter)), pen(t) + t.size.y);
                t.position = bar_start + middle + away;
            }
            TextPlace::Inline => t.position = bar_start + middle,
            TextPlace::Manual => {}
        }
        if d.align_text {
            t.angle = readable(-direction(middle));
        }
        t.text = resolve(&words(&d.format, measured));
        let grow = if vertical.is_none() { -pen(t) } else { pen(t) };
        let frame = frame(t, grow);
        self.cut_line(&frame, bar_start, bar_end);

        let (from, to, tail) = if d.inward {
            (180.0, 0.0, 2 * d.arrow_length)
        } else {
            (0.0, 180.0, 0)
        };
        let along = direction(if vertical.is_none() { span } else { bar });
        self.arrow(bar_start, along + Angle(from), d.arrow_length, tail);
        self.arrow(bar_end, along + Angle(to), d.arrow_length, tail);
    }

    fn leader(&mut self, d: &Dimension, style: TextFrame, resolve: &dyn Fn(&str) -> String) {
        self.text.text = resolve(&words(&d.format, 0));
        let t = &self.text;
        let grown = grown_bounds(t, 2 * pen(t));
        let frame = frame(t, 2 * pen(t));
        let middle = center(grown);
        let radius = grown.size().0 as f64 / 2.0 - pen(t) as f64 / 2.0;
        let first = d.end - d.start;
        let start = d.start + resized(first, d.extension_offset);
        let hit = |a: Pt, b: Pt| match style {
            TextFrame::Circle => first_hit_circle(middle, radius, a, b),
            _ => first_hit(&frame, a, b),
        };
        let first_end = hit(d.start, d.end).unwrap_or(d.end);
        let second_end = hit(d.end, t.position);
        let has_text = !t.text.is_empty();
        self.lines.push((start, first_end));
        self.arrow(start, direction(first), d.arrow_length, 0);
        match style {
            TextFrame::Rect if has_text => {
                self.lines
                    .extend((0..4).map(|i| (frame[i], frame[(i + 1) % 4])));
            }
            TextFrame::Circle if has_text => self.circle = Some((middle, radius as Nm)),
            _ => {}
        }
        if let Some(end) = second_end.filter(|_| first_end == d.end) {
            self.lines.push((d.end, end));
        }
    }

    fn radial(&mut self, d: &Dimension, leader: Nm, resolve: &dyn Fn(&str) -> String) {
        self.cross(d.start, pt(0, d.arrow_length));
        let radius = d.end - d.start;
        let knee = d.end + resized(radius, leader);
        let t = &mut self.text;
        if d.align_text {
            t.angle = Angle(readable(-direction(t.position - knee)).0.round());
        }
        t.text = resolve(&words(&d.format, round(radius.vec().length())));
        let (frame, at) = (frame(t, pen(t)), t.position);
        self.cut_line(&frame, d.end, knee);
        self.cut_line(&frame, knee, at);
        self.arrow(d.end, direction(knee - d.end), d.arrow_length, 0);
    }

    fn cross(&mut self, middle: Pt, arm: Pt) {
        for arm in [arm, arm.rotated(Angle(-90.0))] {
            self.lines.push((middle - arm, middle + arm));
        }
    }

    fn arrow(&mut self, tip: Pt, along: Angle, length: Nm, tail: Nm) {
        let toward = |length: Nm, a: f64| tip + pt(length, 0).rotated(Angle(a - along.0));
        if tail != 0 {
            self.lines.push((tip, toward(tail, 0.0)));
        }
        self.lines.push((tip, toward(length, HALF_ARROW)));
        self.lines.push((tip, toward(length, -HALF_ARROW)));
    }

    /// Adds what is left of a line outside of `frame`.
    fn cut_line(&mut self, frame: &[Pt; 4], a: Pt, b: Pt) {
        let (from_a, from_b) = (first_hit(frame, a, b), first_hit(frame, b, a));
        if let Some(end) = from_a {
            self.lines.push((a, end));
        }
        if let Some(end) = from_b.filter(|_| from_a != Some(b)) {
            self.lines.push((end, b));
        }
    }
}

fn pen(t: &Text) -> Nm {
    ecad_text::pen_width(t.size, t.thickness, t.bold)
}

/// Direction of `v`, clockwise on screen.
fn direction(v: Pt) -> Angle {
    Angle((v.y as f64).atan2(v.x as f64).to_degrees())
}

/// Turns text that would be upside down.
fn readable(a: Angle) -> Angle {
    let a = a.normalized().0;
    Angle(if a > 90.0 && a <= 270.0 { a - 180.0 } else { a })
}

fn resized(v: Pt, length: Nm) -> Pt {
    let now = v.vec().length();
    if now == 0.0 {
        Pt::default()
    } else {
        v.vec().scaled(length as f64 / now).round()
    }
}

fn center(r: Rect) -> Pt {
    pt(
        r.min.x + (r.max.x - r.min.x) / 2,
        r.min.y + (r.max.y - r.min.y) / 2,
    )
}

fn grown_bounds(t: &Text, up: Nm) -> Rect {
    let r = ecad_text::bounds(&t.text, t.position, &crate::text::style(t));
    let by = pt(t.size.x / 2, up);
    Rect {
        min: r.min - by,
        max: r.max + by,
    }
}

/// The room around the text that lines stay out of.
fn frame(t: &Text, up: Nm) -> [Pt; 4] {
    let r = grown_bounds(t, up);
    let middle = center(r);
    [r.min, pt(r.min.x, r.max.y), r.max, pt(r.max.x, r.min.y)]
        .map(|p| (p - middle).rotated(t.angle) + middle)
}

/// Where a line from `a` to `b` first meets `frame`, or `b`. `None` if it starts inside.
fn first_hit(frame: &[Pt; 4], a: Pt, b: Pt) -> Option<Pt> {
    let edges = || (0..4).map(|i| (frame[i].vec(), frame[(i + 1) % 4].vec()));
    let (from, along) = (a.vec(), b.vec() - a.vec());
    let sides: Vec<f64> = edges().map(|(p, q)| (q - p).cross(from - p)).collect();
    if a == b || sides.iter().all(|&s| s < 0.0) || sides.iter().all(|&s| s > 0.0) {
        return None;
    }
    let mut first = 1.0;
    for (p, q) in edges() {
        let edge = q - p;
        let turn = along.cross(edge);
        if turn == 0.0 {
            continue;
        }
        let t = (p - from).cross(edge) / turn;
        let u = (p - from).cross(along) / turn;
        if (0.0..=1.0).contains(&u) && (0.0..first).contains(&t) {
            first = t;
        }
    }
    let hit = (from + along.scaled(first)).round();
    (hit != a).then_some(hit)
}

fn first_hit_circle(middle: Pt, radius: f64, a: Pt, b: Pt) -> Option<Pt> {
    let (from, along) = (a.vec() - middle.vec(), b.vec() - a.vec());
    if a == b || from.length() <= radius {
        return None;
    }
    let (qa, half_b, c) = (
        along.dot(along),
        from.dot(along),
        from.dot(from) - radius * radius,
    );
    let root = half_b * half_b - qa * c;
    let t = if root < 0.0 {
        1.0
    } else {
        (-half_b - root.sqrt()) / qa
    };
    let t = if (0.0..1.0).contains(&t) { t } else { 1.0 };
    Some((a.vec() + along.scaled(t)).round())
}

/// What the dimension says.
fn words(f: &DimensionFormat, measured: Nm) -> String {
    let value = f.instead.clone().unwrap_or_else(|| {
        let nm = measured as f64;
        let value = match f.units {
            Units::Inch => nm / 25_400.0 / 1000.0,
            Units::Mils => nm / 25_400.0,
            Units::Mm => nm / 1e6,
            Units::Cm => nm / 1e6 / 10.0,
            Units::Um => nm / 1e6 * 1000.0,
        };
        let text = format!("{value:.*}", f.precision);
        if f.trim_zeroes && text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        }
    });
    let unit = match f.units {
        Units::Inch => "in",
        Units::Mils => "mils",
        Units::Mm => "mm",
        Units::Cm => "cm",
        Units::Um => "\u{b5}m",
    };
    let unit = match f.units_style {
        UnitsStyle::None => String::new(),
        UnitsStyle::Bare => format!(" {unit}"),
        UnitsStyle::Parentheses => format!(" ({unit})"),
    };
    format!("{}{value}{unit}{}", f.prefix, f.suffix)
}
