//! Lines, circles, rectangles, areas and texts, which are written the same way everywhere.

use crate::values::{Rot, nm, placeholder, text};
use crate::xml::Node;
use ecad_geom::{Angle, Arc, Chain, Geometry, HAlign, LineStyle, Nm, Pt, VAlign, pt};
use ecad_import::board::{Drawing, Layer, Text};
use ecad_import::outline;
use ecad_poly::{Corners, PolySet};

/// The middle of an arc from `a` to `b` that turns by `curve` degrees, against the clock.
fn middle(a: Pt, b: Pt, curve: f64) -> Pt {
    let k = (curve.to_radians() / 4.0).tan() / 2.0;
    let (dx, dy) = (b.x as f64 - a.x as f64, b.y as f64 - a.y as f64);
    let (mx, my) = ((a.x as f64 + b.x as f64) / 2.0, (a.y as f64 + b.y as f64) / 2.0);
    pt((mx - dy * k).round() as Nm, (my + dx * k).round() as Nm)
}

/// The curve of a line or corner in degrees. Nearly straight ones are straight.
fn curve(n: &Node) -> Option<f64> {
    n.number("curve").filter(|c| c.abs() > 0.05 && c.abs() < 360.0)
}

pub fn wire(n: &Node) -> Geometry {
    let (a, b) = (n.place("x1", "y1"), n.place("x2", "y2"));
    match curve(n).filter(|_| a.distance(b) > 10.0) {
        Some(c) => Geometry::Arc(Arc { start: a, mid: middle(a, b, c), end: b }),
        None => Geometry::Line(a, b),
    }
}

pub fn width(n: &Node) -> Nm {
    n.length("width").unwrap_or(0).max(0)
}

pub fn style(n: &Node) -> LineStyle {
    match n.str("style") {
        "longdash" | "shortdash" => LineStyle::Dash,
        "dashdot" => LineStyle::DashDot,
        _ => LineStyle::Solid,
    }
}

/// The corners of a rectangle, which may be turned.
pub fn rectangle(n: &Node) -> [Pt; 4] {
    let (a, b) = (n.place("x1", "y1"), n.place("x2", "y2"));
    let middle = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2) as Nm;
    let center = pt(middle(a.x, b.x), middle(a.y, b.y));
    let turn = Angle(n.rot().degrees);
    [a, pt(b.x, a.y), b, pt(a.x, b.y)].map(|p| (p - center).rotated(turn) + center)
}

/// The corners of an area.
pub fn polygon(n: &Node) -> Option<Chain> {
    let corners: Vec<(Pt, Option<f64>)> = n.all("vertex").map(|v| (v.at(), curve(v))).collect();
    if corners.len() < 3 {
        return None;
    }
    let mut chain = Chain::default();
    for (i, (start, curve)) in corners.iter().enumerate() {
        let end = corners[(i + 1) % corners.len()].0;
        match curve.filter(|_| start.distance(end) > 10.0) {
            Some(c) => {
                chain.push_arc(Arc { start: *start, mid: middle(*start, end, c), end });
            }
            // An arc has put its end there.
            None if chain.points().last() == Some(start) => {}
            None => chain.push(*start),
        }
    }
    Some(chain)
}

/// An area grown by half of its line, with its corners as sharp as they were.
pub fn grown(chain: &Chain, width: Nm) -> Vec<Chain> {
    if width <= 0 {
        return vec![chain.clone()];
    }
    let mut area = outline::filled(&Geometry::Polygon(chain.clone()));
    area.inflate(width / 2, Corners::ChamferAcute, 5_000);
    area.polygons.iter().map(|p| Chain::from_points(p.outline.clone())).collect()
}

/// A line, circle, rectangle or area as a drawing on `layer`.
pub fn drawing(n: &Node, layer: Layer, thin: Nm) -> Option<Drawing> {
    let pen = Some(width(n)).filter(|w| *w > 0);
    Some(match n.name.as_str() {
        "wire" => {
            let line = wire(n);
            if matches!(line, Geometry::Line(a, b) if a == b) && pen.is_none() {
                return None;
            }
            Drawing { style: style(n), ..Drawing::line(line, pen.unwrap_or(thin), layer) }
        }
        "circle" => {
            let radius = n.length("radius").unwrap_or(0).max(0);
            let circle = |radius| Geometry::Circle { center: n.at(), radius };
            match pen {
                // The line reaches over the middle.
                Some(w) if w / 2 >= radius => Drawing::filled(circle(radius + w / 2), layer),
                Some(w) => Drawing::line(circle(radius), w, layer),
                None if radius == 0 => return None,
                None => Drawing::filled(circle(radius), layer),
            }
        }
        "rectangle" => {
            let corners = rectangle(n);
            Drawing::filled(Geometry::Polygon(Chain::from_points(corners.to_vec())), layer)
        }
        "polygon" => {
            let area = Geometry::Polygon(polygon(n)?);
            Drawing { width: width(n), ..Drawing::filled(area, layer) }
        }
        _ => return None,
    })
}

/// The space something drawn takes, with the width of its lines.
pub fn area(n: &Node) -> Option<PolySet> {
    Some(drawing(n, Layer::F_CU, 1000)?.area())
}

/// A text with the way it is placed. `text` is as KiCad has it.
pub fn placed_text(n: &Node, content: String, layer: Layer) -> Text {
    let size = n.length("size").unwrap_or(1_778_000).max(100_000);
    let ratio = n.number("ratio").unwrap_or(8.0).clamp(1.0, 31.0);
    let pen = (size as f64 * ratio / 100.0).round() as Nm;
    let rot = n.rot();
    let (h_align, v_align) = n.align();
    Text {
        // The height there is with the line, here it is that of its middle.
        size: pt(size - pen, size - pen),
        thickness: Some(pen),
        angle: turn(rot),
        mirror: rot.mirror,
        keep_upright: !rot.spin,
        h_align,
        v_align,
        ..Text::new(content, n.at(), layer)
    }
}

fn turn(rot: Rot) -> Angle {
    Angle(if rot.mirror { -rot.degrees } else { rot.degrees }).normalized()
}

/// The text of an element, or the value it stands for.
pub fn content(n: &Node, variable: impl Fn(&str) -> String) -> String {
    match placeholder(&n.text) {
        Some(name) => variable(&name),
        None => text(&n.text),
    }
}

/// Eagle turns texts that would be upside down, and they stay in the same space. After this the
/// text says so by itself.
pub fn set_upright(t: &mut Text) {
    if !t.keep_upright {
        return;
    }
    let d = t.angle.0.rem_euclid(360.0);
    let over = if t.mirror { (90.0..270.0).contains(&d) } else { d > 90.0 && d <= 270.0 };
    if over {
        t.h_align = [HAlign::Right, HAlign::Center, HAlign::Left][t.h_align as usize];
        t.v_align = [VAlign::Bottom, VAlign::Center, VAlign::Top][t.v_align as usize];
        t.angle = Angle(d - 180.0).normalized();
    }
    // KiCad would turn this one again.
    let d = t.angle.0.rem_euclid(360.0);
    t.keep_upright = d <= 90.0 || d > 270.0;
}

/// Places a text by its middle, so that it takes the same space when it is turned around.
pub fn center(t: &mut Text) {
    if (t.h_align, t.v_align) == (HAlign::Center, VAlign::Center) {
        return;
    }
    let h = [ecad_text::Align::Start, ecad_text::Align::Center, ecad_text::Align::End];
    let style = ecad_text::Style {
        size: t.size,
        pen: t.thickness.unwrap_or(0),
        angle: Angle::ZERO,
        mirror: t.mirror,
        italic: t.italic,
        h_align: h[t.h_align as usize],
        v_align: h[t.v_align as usize],
        line_spacing: 1.0,
    };
    let own = ecad_text::bounds(&t.text, Pt::default(), &style);
    let centered = ecad_text::Style {
        h_align: ecad_text::Align::Center,
        v_align: ecad_text::Align::Center,
        ..style
    };
    let there = ecad_text::bounds(&t.text, Pt::default(), &centered);
    t.position += (own.min - there.min).rotated(t.angle);
    (t.h_align, t.v_align) = (HAlign::Center, VAlign::Center);
}

/// A frame around a drawing, with letters and numbers along its sides.
pub struct Border {
    pub lines: Vec<(Pt, Pt)>,
    pub texts: Vec<(String, Pt)>,
    /// Height of the letters.
    pub size: Nm,
}

pub fn border(n: &Node) -> Border {
    let (a, b) = (n.place("x1", "y1"), n.place("x2", "y2"));
    let (min, max) = (pt(a.x.min(b.x), a.y.min(b.y)), pt(a.x.max(b.x), a.y.max(b.y)));
    let side = |k: &str| n.yes(&format!("border-{k}")).unwrap_or(true);
    let gap = nm(3.81);
    let inner_min =
        pt(min.x + if side("left") { gap } else { 0 }, min.y + if side("top") { gap } else { 0 });
    let inner_max = pt(
        max.x - if side("right") { gap } else { 0 },
        max.y - if side("bottom") { gap } else { 0 },
    );
    let mut out = Border { lines: Vec::new(), texts: Vec::new(), size: nm(1.778) };
    let mut rectangle = |a: Pt, b: Pt| {
        let c = [a, pt(b.x, a.y), b, pt(a.x, b.y)];
        (0..4).for_each(|i| out.lines.push((c[i], c[(i + 1) % 4])));
    };
    rectangle(min, max);
    if inner_min != min || inner_max != max {
        rectangle(inner_min, inner_max);
    }
    let count = |k: &str| n.int(k).unwrap_or(0).clamp(0, 127) as i32;
    let at = |from: Nm, to: Nm, part: f64| from + ((to - from) as f64 * part).round() as Nm;
    let columns = count("columns");
    for i in 0..columns {
        let line = at(min.x, max.x, i as f64 / columns as f64);
        let letter = at(min.x, max.x, (i as f64 + 0.5) / columns as f64);
        for (shown, from, to) in
            [(side("top"), min.y, inner_min.y), (side("bottom"), max.y, inner_max.y)]
        {
            if shown {
                if i > 0 {
                    out.lines.push((pt(line, from), pt(line, to)));
                }
                out.texts.push(((i + 1).to_string(), pt(letter, from + (to - from) / 2)));
            }
        }
    }
    let rows = count("rows");
    for i in 0..rows {
        let line = at(min.y, max.y, i as f64 / rows as f64);
        let letter = at(min.y, max.y, (i as f64 + 0.5) / rows as f64);
        let name = match i {
            0..26 => ((b'A' + i as u8) as char).to_string(),
            _ => format!("A{}", (b'A' + (i % 26) as u8) as char),
        };
        for (shown, from, to) in
            [(side("left"), min.x, inner_min.x), (side("right"), max.x, inner_max.x)]
        {
            if shown {
                if i > 0 {
                    out.lines.push((pt(from, line), pt(to, line)));
                }
                out.texts.push((name.clone(), pt(from + (to - from) / 2, letter)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(s: &str) -> Node {
        Node::parse(s.as_bytes()).unwrap()
    }

    #[test]
    fn arcs_turn_against_the_clock() {
        let n = node("<wire x1=\"1\" y1=\"0\" x2=\"0\" y2=\"1\" curve=\"90\" width=\"0.2\"/>");
        let Geometry::Arc(a) = wire(&n) else { panic!() };
        // Up is a smaller y here.
        assert!(a.mid.distance(pt(707_107, -707_107)) < 5.0, "{:?}", a.mid);
        let n = node("<wire x1=\"1\" y1=\"0\" x2=\"0\" y2=\"1\" curve=\"-90\" width=\"0.2\"/>");
        let Geometry::Arc(a) = wire(&n) else { panic!() };
        assert!(a.mid.distance(pt(292_893, -292_893)) < 5.0, "{:?}", a.mid);
    }

    #[test]
    fn areas() {
        let n = node(
            "<polygon width=\"0.2\" layer=\"1\"><vertex x=\"0\" y=\"0\"/><vertex x=\"2\" y=\"0\" curve=\"180\"/>\
             <vertex x=\"2\" y=\"2\"/><vertex x=\"0\" y=\"2\"/></polygon>",
        );
        let chain = polygon(&n).unwrap();
        assert_eq!((chain.points().len(), chain.arc_count()), (4, 1));
        let around = grown(&chain, 200_000);
        let bounds = around[0].bounds();
        assert_eq!((around.len(), bounds.min), (1, pt(-100_000, -2_100_000)));
        assert!((bounds.max.x - 3_100_000).abs() < 10_000);
    }

    #[test]
    fn upright_texts_stay_where_they_are() {
        let n = node("<text x=\"1\" y=\"1\" size=\"1\" layer=\"21\" rot=\"R180\">A</text>");
        let mut t = placed_text(&n, "A".to_owned(), Layer::F_SILK);
        set_upright(&mut t);
        assert_eq!((t.angle, t.h_align, t.v_align), (Angle::ZERO, HAlign::Right, VAlign::Top));
        assert_eq!((t.size.x, t.thickness), (920_000, Some(80_000)));
    }
}
