//! How things on a sheet look, and where they are.

use crate::board::content;
use crate::path::Path;
use crate::record::{FAR, Origin, Record, length, number};
use ecad_geom::{Color, Geometry, HAlign, LineStyle, Nm, Pt, Rect, VAlign, pt};
use ecad_import::schematic::{Figure, Paint, Pen, Shape, Text, TextStyle, Turn};
use ecad_poly::Polygon;

/// Capital letters of a text of one point, in units of the file.
const LETTER: f64 = 0.95;
/// The size of texts that do not say theirs.
pub const USUAL: f64 = 7.0;
/// Its letters are narrower than ours.
const NARROW: f64 = 0.85;

/// Schematics have a grid of 100 nm.
pub fn step(p: Pt) -> Pt {
    let v = |v: Nm| (f64::from(v).clamp(FAR.0, FAR.1) / 100.0).round() as Nm * 100;
    pt(v(p.x), v(p.y))
}

/// The place that two values of a line give.
pub fn place(r: &Record, x: usize, origin: Origin) -> Pt {
    step(origin.at(r, x))
}

/// Things are turned by quarters, against the clock. Texts are turned the other way.
pub fn turn(degrees: Option<f64>) -> Turn {
    let quarters = (degrees.unwrap_or(0.0) / 90.0).round();
    Turn::new((quarters.rem_euclid(4.0)) as i32 * 90, None)
}

/// Colors that things have if nobody chose one. Here they are up to the reader's theme.
const THEME: [&str; 10] = [
    "#000000", "#880000", "#000080", "#A00000", "#800000", "#0000FF", "#8D2323", "#008800",
    "#CC0000", "#0099FF",
];

/// `None` for a color nobody chose, or none at all.
pub fn color(text: &str) -> Option<Color> {
    if THEME.iter().any(|t| t.eq_ignore_ascii_case(text)) { None } else { rgb(text) }
}

fn rgb(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    let long: String = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 => digits.to_owned(),
        _ => return None,
    };
    let v = u32::from_str_radix(&long, 16).ok()?;
    Some(Color([(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]))
}

/// The line that is described by three values: color, width and style.
pub fn pen(r: &Record, at: usize) -> Pen {
    let width = match r.number(at + 1) {
        // The usual one.
        Some(1.0) | None => 0,
        Some(w) if w > 0.0 => length(w).clamp(100, 10_000_000),
        Some(_) => -1,
    };
    let none = matches!(r.text(at), "none" | "transparent");
    Pen {
        width: if none { -1 } else { width },
        style: style(r.text(at + 2)),
        color: color(r.text(at)),
    }
}

fn style(text: &str) -> LineStyle {
    match text {
        "1" | "dashed" => LineStyle::Dash,
        "2" | "dotted" => LineStyle::Dot,
        _ => LineStyle::Solid,
    }
}

/// How the inside of a figure is filled. The value stands after those of its line.
fn paint(r: &Record, at: usize) -> Paint {
    filling(r.text(at), r.text(at + 3))
}

/// How the inside of a figure is filled, by the colors of its line and of what is inside.
pub fn filling(line: &str, fill: &str) -> Paint {
    let Some(own) = rgb(fill) else { return Paint::None };
    let Color([r, g, b, _]) = own;
    if fill.eq_ignore_ascii_case(line) || color(fill).is_none() {
        Paint::Outline
    } else if r.min(g).min(b) >= 0xe0 {
        Paint::Body
    } else {
        Paint::Color(own)
    }
}

/// The figures of a line of the file. `None` if it is not one of a drawing.
pub fn figures(r: &Record, origin: Origin) -> Option<Vec<Figure>> {
    let line = |at: usize, shape: Shape| {
        let f = Figure { shape, pen: pen(r, at), paint: paint(r, at) };
        if f.pen.width < 0 && f.paint == Paint::None { Vec::new() } else { vec![f] }
    };
    let corners = |all: &str| -> Vec<Pt> {
        Path::points(all).into_iter().map(|p| step(origin.place(p.x, p.y))).collect()
    };
    Some(match r.kind() {
        "PL" => {
            let mut all = corners(r.text(1));
            all.dedup();
            if all.len() > 1 { line(2, Shape::Lines(all)) } else { Vec::new() }
        }
        "PG" => {
            let mut all = corners(r.text(1));
            all.dedup();
            if all.first() != all.last() {
                all.extend(all.first().copied());
            }
            if all.len() > 2 { line(2, Shape::Lines(all)) } else { Vec::new() }
        }
        "R" => {
            let (w, h) = (r.length(5)?, r.length(6)?);
            let a = place(r, 1, origin);
            let b = step(a + pt(w, h));
            let radius = r.length(3).unwrap_or(0).clamp(0, w.min(h).max(0) / 2);
            if a == b { Vec::new() } else { line(7, Shape::Rect { a, b, radius }) }
        }
        "E" => {
            let center = place(r, 1, origin);
            let (x, y) = (r.length(3)?.max(0), r.length(4)?.max(0));
            if x == 0 && y == 0 {
                Vec::new()
            } else if (x - y).abs() <= x / 1000 {
                line(5, Shape::Circle { center, radius: step(pt(x, 0)).x })
            } else {
                line(5, Shape::Lines(ellipse(center, x, y)))
            }
        }
        "PT" => path(&Path::read(r.text(1)), pen(r, 2), paint(r, 2), origin),
        "A" => path(&Path::read(r.text(1)), pen(r, 3), paint(r, 3), origin),
        // The head of an arrow.
        "AR" => {
            let none = Pen { width: -1, ..Pen::default() };
            path(&Path::read(r.text(6)), none, Paint::Outline, origin)
        }
        _ => return None,
    })
}

fn ellipse(center: Pt, x: Nm, y: Nm) -> Vec<Pt> {
    const CORNERS: usize = 72;
    let corner = |i: usize| {
        let (sin, cos) = ((i % CORNERS) as f64 / CORNERS as f64 * std::f64::consts::TAU).sin_cos();
        step(center + pt((f64::from(x) * cos) as Nm, (f64::from(y) * sin) as Nm))
    };
    (0..=CORNERS).map(corner).collect()
}

/// Paths of lines and curves, which can enclose areas with holes.
fn path(path: &Path, pen: Pen, paint: Paint, origin: Origin) -> Vec<Figure> {
    let mut out = Vec::new();
    let mut pen_of_area = Pen { width: -1, ..Pen::default() };
    if paint != Paint::None {
        let mut areas = path.area(origin);
        areas.fracture();
        // One figure is enough if the line goes around all of it.
        let whole = areas.polygons.len() == 1 && path.runs.len() == 1 && path.runs[0].closed;
        if whole {
            pen_of_area = pen;
        }
        out.extend(areas.polygons.iter().map(|p: &Polygon| {
            let mut all: Vec<Pt> = p.outline.iter().map(|p| step(*p)).collect();
            all.extend(all.first().copied());
            Figure { shape: Shape::Lines(all), pen: pen_of_area, paint }
        }));
        if whole {
            return out;
        }
    }
    if pen.width < 0 {
        return out;
    }
    let mut line: Vec<Pt> = Vec::new();
    let mut add = |shape| out.push(Figure { shape, pen, paint: Paint::None });
    for g in path.lines(origin) {
        if let Geometry::Line(a, b) = g {
            let (a, b) = (step(a), step(b));
            if line.last() != Some(&a) {
                if line.len() > 1 {
                    add(Shape::Lines(std::mem::take(&mut line)));
                }
                line = vec![a];
            }
            line.push(b);
            continue;
        }
        if line.len() > 1 {
            add(Shape::Lines(std::mem::take(&mut line)));
        }
        line.clear();
        match g {
            Geometry::Arc(a) => {
                add(Shape::Arc { start: step(a.start), mid: step(a.mid), end: step(a.end) });
            }
            Geometry::Bezier(all) => add(Shape::Bezier(all.map(step))),
            _ => {}
        }
    }
    if line.len() > 1 {
        add(Shape::Lines(line));
    }
    out
}

/// A text, and whether one can see it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Words {
    pub text: Text,
    pub visible: bool,
}

/// The size of letters, which is given in points or in pixels.
pub fn points(size: &str) -> f64 {
    let v = number(size).filter(|v| *v > 0.0).unwrap_or(USUAL);
    let v = if size.trim().is_empty() || size.contains("pt") { v } else { v * 0.75 };
    v.clamp(0.5, 500.0)
}

/// Letters of that size, as wide as they are in the file.
pub fn letters(size: &str) -> Pt {
    let high = f64::from(length(points(size) * LETTER));
    step(pt((high * NARROW) as Nm, high as Nm))
}

pub fn anchor(text: &str) -> HAlign {
    match text {
        "middle" => HAlign::Center,
        "end" => HAlign::Right,
        _ => HAlign::Left,
    }
}

/// How far apart lines are, as a part of the height of the letters.
const LINES: f64 = 1.61;

/// A text that stands on its place, turned with the clock.
pub fn standing(text: String, at: Pt, degrees: Option<f64>, style: TextStyle) -> Text {
    let below = text.trim_end().lines().count().saturating_sub(1) as f64;
    let below = if style.v_align == VAlign::Bottom { below } else { 0.0 };
    let turn = turn(degrees.map(|d| -d));
    // The first line is the one on the place, not the last one.
    let by = pt(0, (below * LINES * f64::from(style.size.y)) as Nm);
    let (vertical, style) = style.before(turn.back(), false);
    Text { text, at: step(at + turn.apply(by)), vertical, style }
}

pub fn words(r: &Record, origin: Origin) -> Words {
    let style = TextStyle {
        size: letters(r.text(7)),
        bold: r.text(8) == "bold" || r.number(8).is_some_and(|w| w > 500.0),
        italic: matches!(r.text(9), "italic" | "oblique"),
        color: color(r.text(5)),
        h_align: anchor(r.text(14)),
        v_align: VAlign::Bottom,
    };
    let text = standing(content(r.text(12)), place(r, 2, origin), r.number(4), style);
    Words { text, visible: r.text(13) != "0" }
}

/// The space that figures take.
pub fn bounds(all: &[Figure]) -> Rect {
    all.iter().fold(Rect::EMPTY, |r, f| r.union(f.shape.bounds()))
}
