//! Lines, areas and texts as we draw them.

use crate::design::{self, Along, Corner, Piece, PieceKind, Shape};
use ecad_geom::{Angle, Arc, Chain, Fill, Geometry, HAlign, LineStyle, Nm, Pt, VAlign, Vec2, pt};
use ecad_import::board::{Drawing, Layer, Text};
use ecad_poly::{PolySet, Polygon};

/// Curves are off by no more than this where they become straight lines.
pub const ERROR: f64 = 5_000.0;

/// The size of letters in ours for the height of a text in PADS, which counts the room below and
/// above the letters as well. KiCad measured both for the letters made of lines.
const LETTERS: (f64, f64) = (0.64, 0.69);

/// Here y goes down.
pub fn place(v: Vec2) -> Pt {
    pt(v.x.round() as Nm, -(v.y.round() as Nm))
}

pub fn length(v: f64) -> Nm {
    v.abs().round().min(1e9) as Nm
}

pub fn angle(degrees: f64) -> Angle {
    Angle(degrees).normalized()
}

/// The width of lines that have none.
pub fn usual_width(layer: Layer) -> Nm {
    match layer {
        l if l.is_copper() => 200_000,
        Layer::EDGE | Layer::F_COURTYARD | Layer::B_COURTYARD => 50_000,
        _ => 100_000,
    }
}

pub fn arc_middle(from: Vec2, arc: design::Arc) -> Vec2 {
    arc.center + (from - arc.center).rotated(Angle(-arc.sweep / 2.0))
}

/// The ways from corner to corner. A closed line also has one from the last corner to the first.
pub fn steps(corners: &[Corner], closed: bool) -> Vec<Geometry> {
    let mut out = Vec::new();
    let count = corners.len();
    for (i, c) in corners.iter().enumerate() {
        let next = match corners.get(i + 1) {
            Some(n) => n,
            None if closed || (count == 1 && c.arc.is_some()) => &corners[0],
            None => break,
        };
        let (start, end) = (place(c.at), place(next.at));
        match c.arc {
            Some(a) if a.sweep.abs() >= 359.9 => {
                let radius = length((c.at - a.center).length());
                if radius > 0 {
                    out.push(Geometry::Circle { center: place(a.center), radius });
                }
            }
            Some(_) if start == end => {}
            Some(a) => {
                let mid = place(arc_middle(c.at, a));
                // An arc this flat is a line.
                if mid == start || mid == end {
                    out.push(Geometry::Line(start, end));
                } else {
                    out.push(Geometry::Arc(Arc { start, mid, end }));
                }
            }
            None if start != end => out.push(Geometry::Line(start, end)),
            None => {}
        }
    }
    out
}

/// A closed line without its last point, which is the first one again.
pub fn chain(shape: &Shape) -> Option<Chain> {
    let mut out = Chain::default();
    match shape {
        Shape::Circle { center, radius } => {
            let (c, r) = (place(*center), length(*radius));
            if r <= 0 {
                return None;
            }
            let at = |x: Nm, y: Nm| c + pt(x * r, y * r);
            out.push_arc(Arc { start: at(-1, 0), mid: at(0, -1), end: at(1, 0) });
            out.push_arc(Arc { start: at(1, 0), mid: at(0, 1), end: at(-1, 0) });
            return Some(out);
        }
        Shape::Path { corners, .. } => {
            let mut corners = corners.as_slice();
            if let [first, .., last] = corners
                && place(first.at) == place(last.at)
                && last.arc.is_none()
            {
                corners = &corners[..corners.len() - 1];
            }
            for step in steps(corners, true) {
                match step {
                    Geometry::Line(a, b) => {
                        if out.points().last() != Some(&a) {
                            out.push(a);
                        }
                        // The end of the last one is the start of the first.
                        if out.points().first() != Some(&b) {
                            out.push(b);
                        }
                    }
                    Geometry::Arc(a) => out.push_arc(a),
                    Geometry::Circle { center, radius } => {
                        let center = Vec2 { x: center.x.into(), y: -f64::from(center.y) };
                        return chain(&Shape::Circle { center, radius: radius.into() });
                    }
                    _ => {}
                }
            }
        }
    }
    (out.points().len() > 2 || out.arc_count() > 0).then_some(out)
}

/// The area inside of a line.
pub fn area(shape: &Shape) -> PolySet {
    let mut out = PolySet::new();
    if let Some(c) = chain(shape) {
        out.push(c.flat(ERROR));
        out.simplify();
    }
    out
}

fn style(piece: &Piece) -> LineStyle {
    match piece.style {
        1 => LineStyle::Dash,
        2 => LineStyle::Dot,
        3 => LineStyle::DashDot,
        4 => LineStyle::DashDotDot,
        _ => LineStyle::Solid,
    }
}

/// Four corners of an upright box.
fn upright(chain: &Chain) -> Option<Geometry> {
    let [a, b, c, d] = *chain.points() else { return None };
    let turned = a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y;
    let straight = a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x;
    let is_box = chain.arc_count() == 0 && (turned || straight) && a.x != c.x && a.y != c.y;
    is_box.then_some(Geometry::Rect { a, b: c, radius: 0, angle: Angle::ZERO })
}

/// The lines of a piece.
pub fn lines(piece: &Piece, layer: Layer) -> Vec<Drawing> {
    let width = length(piece.width);
    let width = if width >= 1_000 { width } else { usual_width(layer) };
    let line =
        |g: Geometry| Drawing { style: style(piece), ..Drawing::line(g, width, layer) };
    match &piece.shape {
        Shape::Circle { center, radius } => {
            let (center, radius) = (place(*center), length(*radius));
            let g = Geometry::Circle { center, radius };
            if radius > 0 { vec![line(g)] } else { Vec::new() }
        }
        Shape::Path { corners, closed } => {
            let whole = closed.then(|| chain(&piece.shape)).flatten();
            match whole {
                Some(c) => vec![line(upright(&c).unwrap_or(Geometry::Polygon(c)))],
                None => steps(corners, *closed).into_iter().map(line).collect(),
            }
        }
    }
}

/// The outline of a filled area, whose edge is drawn with a pen.
pub fn filled(piece: &Piece, layer: Layer) -> Vec<Drawing> {
    let width = length(piece.width);
    match &piece.shape {
        Shape::Circle { center, radius } => {
            let (center, radius) = (place(*center), length(*radius));
            let g = Geometry::Circle { center, radius };
            vec![Drawing { width, ..Drawing::filled(g, layer) }]
        }
        Shape::Path { closed: false, .. } => lines(piece, layer),
        Shape::Path { .. } => match chain(&piece.shape) {
            Some(c) => vec![Drawing { width, ..Drawing::filled(Geometry::Polygon(c), layer) }],
            None => lines(piece, layer),
        },
    }
}

/// An area with the pen that draws its edge.
pub fn copper(piece: &Piece) -> PolySet {
    let width = length(piece.width);
    if let Shape::Path { corners, closed: false } = &piece.shape {
        let mut out = PolySet::new();
        for step in steps(corners, false) {
            out.union(&ecad_import::outline::stroke(&step, width.max(1_000)));
        }
        return out;
    }
    let mut out = area(&piece.shape);
    if width > 1 {
        out.inflate(width / 2, ecad_poly::Corners::RoundAll, ERROR as Nm);
    }
    out
}

/// Drawings for an area with holes in it.
pub fn holed(mut area: PolySet, layer: Layer) -> Vec<Drawing> {
    area.fracture();
    let one = |p: Polygon| {
        Drawing {
            fill: Fill::Solid,
            ..Drawing::filled(Geometry::Polygon(Chain::from_points(p.outline)), layer)
        }
    };
    area.polygons.into_iter().map(one).collect()
}

/// A text as it is drawn. `None` if nothing is to be seen of it.
pub fn text(t: &design::Text, layer: Layer) -> Option<Text> {
    let words = t.text.trim_end();
    if words.trim().is_empty() {
        return None;
    }
    let height = if t.height > 0.0 { t.height } else { 1_500_000.0 };
    let size = pt(length(height * LETTERS.0), length(height * LETTERS.1));
    let pen = length(t.width);
    Some(Text {
        angle: angle(t.angle),
        size,
        thickness: Some(if pen > 0 { pen } else { size.y / 8 }),
        bold: t.bold,
        italic: t.italic,
        mirror: t.mirrored,
        font: t.font.clone(),
        h_align: match t.across {
            Along::Start => HAlign::Left,
            Along::Middle => HAlign::Center,
            Along::End => HAlign::Right,
        },
        v_align: match t.up {
            Along::Start => VAlign::Bottom,
            Along::Middle => VAlign::Center,
            Along::End => VAlign::Top,
        },
        ..Text::new(ecad_import::letters::plain(words), place(t.at), layer)
    })
}

/// A piece of copper without the holes that belong to it.
pub fn with_holes(piece: &Piece, at: usize, all: &[Piece], layer: Layer) -> Vec<Drawing> {
    let own = |p: &&Piece| {
        p.kind == PieceKind::CopperHole && p.layer == piece.layer && p.tag == piece.tag
    };
    // Without groups, holes come right behind their area.
    let end = all[at + 1..].iter().position(|p| p.kind != PieceKind::CopperHole);
    let end = end.map_or(all.len(), |n| at + 1 + n);
    let near = if piece.tag == 0 { &all[at + 1..end] } else { all };
    let mut holes = PolySet::new();
    near.iter().filter(own).for_each(|p| holes.append(area(&p.shape)));
    if holes.is_empty() {
        return filled(piece, layer);
    }
    let mut whole = copper(piece);
    holes.simplify();
    whole.subtract(&holes);
    holed(whole, layer)
}
