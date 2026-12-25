//! How things on sheets look.

use crate::draw;
use crate::values::{Rot, nm};
use crate::xml::Node;
use ecad_geom::{Geometry, Nm, Pt, pt};
use ecad_import::schematic::{
    Figure, HAlign, Mirror, Paint, Pen, Shape, Text, TextStyle, Turn, VAlign,
};

/// Nothing on a sheet is turned by less than a quarter.
pub fn turn(rot: Rot) -> Turn {
    let quarters = (rot.degrees / 90.0).round() as i32;
    Turn::new(quarters * 90, rot.mirror.then_some(Mirror::LeftRight))
}

/// Where a pin of a symbol is on the sheet.
pub fn pin_place(instance: &Node, pin: &Node) -> Pt {
    instance.at() + turn(instance.rot()).apply(pin.at())
}

/// Letters of Eagle's usual font are narrower than ours.
const NARROW: f64 = 0.85;

/// A text as one sees it if what it belongs to is turned by `whole`: whether it is vertical, and
/// how it is held.
pub fn placed(n: &Node, whole: Turn) -> (bool, TextStyle) {
    let size = n.length("size").unwrap_or(nm(1.778)).max(100_000);
    let narrow = !matches!(n.str("font"), "vector" | "fixed");
    let wide = if narrow { (size as f64 * NARROW).round() as Nm } else { size };
    let (h_align, v_align) = n.align();
    let style = TextStyle {
        size: pt(wide, size),
        bold: n.number("ratio").is_some_and(|r| r > 14.0),
        h_align,
        v_align,
        ..TextStyle::default()
    };
    style.before(turn(n.rot()).then(whole).back(), false)
}

/// Texts that are a part of a symbol are held in the middle, because they are turned in another
/// way than those on a sheet are.
pub fn centered(mut t: Text) -> Text {
    let lines = t.text.lines().count().max(1) as Nm;
    let half = (t.style.size.y + (lines - 1) * (t.style.size.y * 8 / 5)) / 2;
    let up = match t.style.v_align {
        VAlign::Bottom => half,
        VAlign::Center => 0,
        VAlign::Top => -half,
    };
    t.at = t.at + if t.vertical { pt(-up, 0) } else { pt(0, -up) };
    t.style.v_align = VAlign::Center;
    t
}

/// How exactly corners stand for a curve.
const ERROR: f64 = 10_000.0;

/// Lines, circles, rectangles and areas. Those of a frame come with its texts.
pub fn figures(n: &Node, texts: &mut Vec<Text>) -> Vec<Figure> {
    let pen = Pen { width: draw::width(n), style: draw::style(n), color: None };
    let none = Pen { width: -1, ..Pen::default() };
    let line = |shape| Figure { shape, pen, paint: Paint::None };
    let filled = |shape, pen| Figure { shape, pen, paint: Paint::Outline };
    match n.name.as_str() {
        "wire" => match draw::wire(n) {
            Geometry::Line(a, b) if a == b => Vec::new(),
            Geometry::Line(a, b) => vec![line(Shape::Lines(vec![a, b]))],
            Geometry::Arc(a) => {
                vec![line(Shape::Arc { start: a.start, mid: a.mid, end: a.end })]
            }
            _ => Vec::new(),
        },
        "circle" => {
            let radius = n.length("radius").unwrap_or(0).max(0);
            let circle = |radius| Shape::Circle { center: n.at(), radius };
            match pen.width {
                // The line reaches over the middle.
                w if w > 0 && w / 2 >= radius => vec![filled(circle(radius + w / 2), none)],
                0 if radius == 0 => Vec::new(),
                0 => vec![filled(circle(radius), none)],
                _ => vec![line(circle(radius))],
            }
        }
        "rectangle" => {
            let [a, b, c, d] = draw::rectangle(n);
            let straight = a.x == b.x || a.y == b.y;
            let shape = if straight {
                Shape::Rect { a, b: c, radius: 0 }
            } else {
                Shape::Lines(vec![a, b, c, d, a])
            };
            if a == c { Vec::new() } else { vec![filled(shape, none)] }
        }
        "polygon" => {
            let Some(chain) = draw::polygon(n) else { return Vec::new() };
            let mut corners = chain.flat(ERROR);
            corners.extend(corners.first().copied());
            vec![filled(Shape::Lines(corners), if pen.width > 0 { pen } else { none })]
        }
        "frame" => {
            let border = draw::border(n);
            let style = TextStyle {
                size: pt(border.size, border.size),
                h_align: HAlign::Center,
                v_align: VAlign::Center,
                ..TextStyle::default()
            };
            let text =
                |(text, at): (String, Pt)| Text { text, at, vertical: false, style: style.clone() };
            texts.extend(border.texts.into_iter().map(text));
            let pen = Pen { width: nm(0.254), ..Pen::default() };
            let line = |(a, b)| Figure { shape: Shape::Lines(vec![a, b]), pen, paint: Paint::None };
            border.lines.into_iter().map(line).collect()
        }
        _ => Vec::new(),
    }
}
