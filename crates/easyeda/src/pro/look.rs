//! How things on sheets and in symbols look, and where they are.

use super::row::Row;
use crate::board::content;
use crate::record::length;
use crate::sheet::look::{Words, color, filling, standing, step, turn};
use ecad_geom::{Arc, LineStyle, Nm, Pt, pt};
use ecad_import::schematic::{Figure, Paint, Pen, Shape, TextStyle, Turn};
use serde_json::Value;

/// Height and width of capital letters, as a part of the size of a text.
const LETTER: (f64, f64) = (0.62, 0.53);

/// Where something is. `up` says that larger values of y are further up.
pub fn place(x: f64, y: f64, up: bool) -> Pt {
    step(pt(length(x), length(if up { -y } else { y })))
}

/// The place that two values of a line give.
pub fn at(r: &Row, x: &str, y: &str, up: bool) -> Option<Pt> {
    Some(place(r.number(x)?, r.number(y)?, up))
}

/// How something is turned. It is mirrored after that.
pub fn turned(r: &Row) -> Turn {
    let turn = turn(r.number("rotation"));
    let mirror = r.yes("isMirror").then_some(ecad_import::schematic::Mirror::LeftRight);
    turn.then(Turn::new(0, mirror))
}

/// The corners of a line, which are `[1, 2, 3, 4]` or `[{"x": 1, "y": 2}, ...]`.
pub fn corners(all: &[Value], up: bool) -> Vec<Pt> {
    let number = |v: &Value| super::row::number(v);
    if all.first().is_some_and(Value::is_object) {
        let corner = |v: &Value| Some(place(number(&v["x"])?, number(&v["y"])?, up));
        return all.iter().filter_map(corner).collect();
    }
    let pairs = all.as_chunks::<2>().0.iter();
    pairs.filter_map(|c| Some(place(number(&c[0])?, number(&c[1])?, up))).collect()
}

pub fn pen(r: &Row) -> Pen {
    let style = match r.text("strokeStyle").as_ref() {
        "1" | "DASHED" | "DASH" => LineStyle::Dash,
        "2" | "DOTTED" | "DOT" => LineStyle::Dot,
        "3" | "DASH_DOTTED" | "DOT_DASHED" | "DASHDOT" | "DASH_DOT" => LineStyle::DashDot,
        _ => LineStyle::Solid,
    };
    let stroke = r.text("strokeColor");
    let width = r.number("strokeWidth").filter(|w| *w > 0.0 && *w != 1.0);
    let width =
        if stroke == "none" { -1 } else { width.map_or(0, |w| length(w).clamp(100, 10_000_000)) };
    Pen { width, style, color: color(&stroke) }
}

fn paint(r: &Row) -> Paint {
    if r.text("fillStyle") == "NONE" {
        return Paint::None;
    }
    filling(&r.text("strokeColor"), &r.text("fillColor"))
}

/// The figure of a line of the file. `None` if it is not one of a drawing.
pub fn figure(r: &Row, up: bool) -> Option<Option<Figure>> {
    let size = |name: &str| r.number(name).map_or(0, |v| length(v.abs()));
    let shape = (|| match r.kind.as_str() {
        "RECT" => {
            let (a, b) = (at(r, "dotX1", "dotY1", up)?, at(r, "dotX2", "dotY2", up)?);
            let short = (a.x - b.x).abs().min((a.y - b.y).abs());
            let radius = size("radiusX").clamp(0, short / 2);
            (a != b).then_some(Shape::Rect { a, b, radius })
        }
        "CIRCLE" => {
            let (center, radius) = (at(r, "centerX", "centerY", up)?, size("radius"));
            (radius > 0).then_some(Shape::Circle { center, radius })
        }
        "ELLIPSE" => {
            let center = at(r, "centerX", "centerY", up)?;
            let (x, y) = (size("radiusX"), size("radiusY"));
            if x == 0 && y == 0 {
                None
            } else if (x - y).abs() <= x / 1000 {
                Some(Shape::Circle { center, radius: step(pt(x, 0)).x })
            } else {
                Some(Shape::Lines(ellipse(center, x, y, r.number("rotation").unwrap_or(0.0))))
            }
        }
        "ARC" => {
            let start = at(r, "startX", "startY", up)?;
            let mid = at(r, "referX", "referY", up)?;
            let end = at(r, "endX", "endY", up)?;
            Some(if ecad_poly::arc_is_straight(&Arc { start, mid, end }) {
                Shape::Lines(vec![start, end])
            } else {
                Shape::Arc { start, mid, end }
            })
        }
        "BEZIER" => match corners(r.list("controls"), up)[..] {
            [a, b, c, d, ..] => Some(Shape::Bezier([a, b, c, d])),
            _ => None,
        },
        "POLY" => {
            let mut all = corners(r.list("points"), up);
            all.dedup();
            if r.yes("closed") && all.len() > 2 && all.first() != all.last() {
                all.extend(all.first().copied());
            }
            (all.len() > 1).then_some(Shape::Lines(all))
        }
        _ => None,
    })();
    if !matches!(r.kind.as_str(), "RECT" | "CIRCLE" | "ELLIPSE" | "ARC" | "BEZIER" | "POLY") {
        return None;
    }
    let figure = shape.map(|shape| Figure { shape, pen: pen(r), paint: paint(r) });
    Some(figure.filter(|f| f.pen.width >= 0 || f.paint != Paint::None))
}

fn ellipse(center: Pt, x: Nm, y: Nm, degrees: f64) -> Vec<Pt> {
    const CORNERS: usize = 72;
    // Against the clock, while y points down.
    let (turn_sin, turn_cos) = (-degrees).to_radians().sin_cos();
    let corner = |i: usize| {
        let (sin, cos) = ((i % CORNERS) as f64 / CORNERS as f64 * std::f64::consts::TAU).sin_cos();
        let (x, y) = (f64::from(x) * cos, f64::from(y) * sin);
        let to = (x * turn_cos - y * turn_sin, x * turn_sin + y * turn_cos);
        step(center + pt(to.0 as Nm, to.1 as Nm))
    };
    (0..=CORNERS).map(corner).collect()
}

/// The size of the letters of a text.
pub fn letters(r: &Row) -> Pt {
    let Some(size) = r.number("fontSize").filter(|s| *s > 0.0) else {
        return TextStyle::default().size;
    };
    let size = size.clamp(0.5, 500.0);
    step(pt(length(size * LETTER.1), length(size * LETTER.0)))
}

pub fn style(r: &Row) -> TextStyle {
    let (h_align, v_align) = r.align();
    TextStyle {
        size: letters(r),
        bold: r.yes("fontWeight") || r.number("fontWeight").is_some_and(|w| w > 500.0),
        italic: r.yes("italic"),
        color: color(&r.text("color")),
        h_align,
        v_align,
    }
}

/// The text of a line, with its place. What has none is not visible.
pub fn words(r: &Row, value: &str, up: bool) -> Words {
    let place = at(r, "x", "y", up);
    let back = r.number("rotation").map(|d| -d);
    let text = standing(content(value), place.unwrap_or_default(), back, style(r));
    Words { text, visible: place.is_some() && r.yes("valueVisible") }
}
