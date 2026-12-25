//! Lines, areas and texts.

use crate::allegro::blocks::{self, Block, Key, Letters, On, Point};
use crate::allegro::file::File;
use ecad_geom::{Angle, Arc, Chain, Fill, Geometry, HAlign, Nm, Pt, VAlign, pt};
use ecad_import::board::{Drawing, Layer, Text};
use ecad_poly::{PolySet, Polygon};

/// Curves are off by no more than this where they become straight lines.
pub const ERROR: f64 = 5_000.0;

/// The width of lines that have none.
pub fn usual_width(layer: Layer) -> Nm {
    match layer {
        l if l.is_copper() => 200_000,
        Layer::EDGE | Layer::F_COURTYARD | Layer::B_COURTYARD => 50_000,
        _ => 100_000,
    }
}

/// A line or an arc.
#[derive(Clone, Debug)]
pub struct Stroke {
    pub geometry: Geometry,
    pub width: Nm,
}

/// The middle of an arc, or the point that lies opposite of the start of a circle.
fn arc(file: &File, a: &blocks::Arc) -> Geometry {
    let (start, end) = (file.place(a.start), file.place(a.end));
    let center = file.place_exact(a.center);
    if a.start == a.end {
        let radius = file.length(a.radius);
        return Geometry::Circle { center: pt(center.0 as Nm, center.1 as Nm), radius };
    }
    let at = |p: Point| {
        let p = file.place_exact(p.map(f64::from));
        (p.1 - center.1).atan2(p.0 - center.0)
    };
    // Here y grows down, so angles grow clockwise.
    let (from, to) = (at(a.start), at(a.end));
    let turn = std::f64::consts::TAU;
    let sweep =
        if a.clockwise { (to - from).rem_euclid(turn) } else { -(from - to).rem_euclid(turn) };
    let radius = (f64::from(start.x) - center.0).hypot(f64::from(start.y) - center.1);
    let middle = from + sweep / 2.0;
    let mid = pt(
        (center.0 + radius * middle.cos()).round() as Nm,
        (center.1 + radius * middle.sin()).round() as Nm,
    );
    if mid == start || mid == end {
        return Geometry::Line(start, end);
    }
    Geometry::Arc(Arc { start, mid, end })
}

/// The lines and arcs of something.
pub fn strokes(file: &File, first: Key, owner: Key) -> impl Iterator<Item = Stroke> {
    file.from(first, owner).filter_map(|(_, b)| match b {
        Block::Line(l) => Some(Stroke {
            geometry: Geometry::Line(file.place(l.start), file.place(l.end)),
            width: file.length(l.width.into()),
        }),
        Block::Arc(a) => {
            Some(Stroke { geometry: arc(file, a), width: file.length(a.width.into()) })
        }
        _ => None,
    })
}

/// The outline that lines and arcs make. `None` if there is no area in it.
pub fn ring(file: &File, first: Key, owner: Key) -> Option<Chain> {
    let mut chain = Chain::default();
    for s in strokes(file, first, owner) {
        match s.geometry {
            Geometry::Line(a, b) => {
                if chain.points().last() != Some(&a) {
                    chain.push(a);
                }
                if a != b {
                    chain.push(b);
                }
            }
            Geometry::Arc(a) => chain.push_arc(a),
            Geometry::Circle { center, radius } => {
                let [a, b, c, d] = [(-1, 0), (0, -1), (1, 0), (0, 1)]
                    .map(|(x, y)| center + pt(x * radius, y * radius));
                chain.push_arc(Arc { start: a, mid: b, end: c });
                chain.push_arc(Arc { start: c, mid: d, end: a });
            }
            _ => {}
        }
    }
    close(chain).filter(|c| c.points().len() > 2 || c.arc_count() > 1)
}

/// Leaves out the last point if it is the first one again.
fn close(chain: Chain) -> Option<Chain> {
    let points = chain.points();
    let (first, last) = (*points.first()?, *points.last()?);
    // The last edge can be an arc, which needs its end.
    let arc_at_end = chain.arcs().last().is_some_and(|a| a.0 as usize + 2 == points.len());
    if first != last || points.len() < 2 || arc_at_end {
        return Some(chain);
    }
    let mut new = Chain::default();
    let mut arcs = chain.arcs().iter().peekable();
    let mut i = 0;
    while i + 1 < points.len() {
        match arcs.next_if(|a| a.0 as usize == i) {
            Some((_, mid)) => {
                new.push_arc(Arc { start: points[i], mid: *mid, end: points[i + 1] });
            }
            None if i == 0 || new.points().last() != Some(&points[i]) => new.push(points[i]),
            None => {}
        }
        i += 1;
    }
    Some(new)
}

/// The outline of an area and its holes.
pub fn outlines(file: &File, key: Key, a: &blocks::Area) -> Vec<Chain> {
    let Some(outer) = ring(file, a.first, key) else { return Vec::new() };
    let holes = file.from(a.holes, key).filter_map(|(key, b)| match b {
        Block::Void(v) => ring(file, v.first, key),
        _ => None,
    });
    [outer].into_iter().chain(holes).collect()
}

/// An area without its holes. It is nowhere larger than with its curves, so that it stays as far
/// away from everything as it was.
pub fn solid(chains: &[Chain]) -> PolySet {
    let mut all = PolySet::new();
    let Some((outer, holes_in)) = chains.split_first() else { return all };
    all.push(flat(outer, false));
    all.simplify();
    let mut holes = PolySet::new();
    holes_in.iter().for_each(|r| holes.push(flat(r, true)));
    if !holes.is_empty() {
        holes.simplify();
        all.subtract(&holes);
    }
    all
}

/// The ring with straight lines instead of curves, which is nowhere smaller or nowhere larger.
fn flat(ring: &Chain, larger: bool) -> Vec<Pt> {
    let points = ring.points();
    let turn = ecad_poly::ring_area(&ring.flat(ERROR));
    let mut out = Vec::with_capacity(points.len());
    let mut arcs = ring.arcs().iter().peekable();
    for (i, p) in points.iter().enumerate() {
        out.push(*p);
        let Some((_, mid)) = arcs.next_if(|a| a.0 as usize == i) else { continue };
        let arc = Arc { start: *p, mid: *mid, end: points[(i + 1) % points.len()] };
        let own = arc.points(ERROR);
        let Some(c) = arc.circle() else { continue };
        let is_bulge = (c.sweep > 0.0) == (turn > 0.0);
        if is_bulge != larger {
            out.extend(&own[1..own.len() - 1]);
            continue;
        }
        // The corners of the lines that touch the arc.
        let steps = own.len() as f64;
        let step = c.sweep / steps;
        let far = c.radius / (step / 2.0).cos();
        out.extend((0..own.len()).map(|i| {
            let (sin, cos) = (c.start_angle + step * (i as f64 + 0.5)).sin_cos();
            pt((c.center.x + far * cos).round() as Nm, (c.center.y + far * sin).round() as Nm)
        }));
    }
    out
}

pub fn rect(file: &File, r: &blocks::Rect) -> [Pt; 4] {
    let [x1, y1, x2, y2] = r.corners;
    let (a, b) = (file.place([x1, y1]), file.place([x2, y2]));
    let turn = angle(r.angle);
    [a, pt(b.x, a.y), b, pt(a.x, b.y)].map(|p| (p - a).rotated(turn) + a)
}

pub fn angle(thousandths: u32) -> Angle {
    Angle(f64::from(thousandths as i32) / 1000.0).normalized()
}

/// Drawings for lines.
pub fn lines(file: &File, first: Key, owner: Key, layer: Layer) -> Vec<Drawing> {
    let own = |s: Stroke| {
        let width = if s.width > 0 { s.width } else { usual_width(layer) };
        Drawing::line(s.geometry, width, layer)
    };
    strokes(file, first, owner).map(own).collect()
}

/// Drawings for an area. Without holes, they keep its curves.
pub fn area(file: &File, key: Key, a: &blocks::Area, layer: Layer) -> Vec<Drawing> {
    if !a.is_filled() || is_outline(layer) {
        let mut all = lines(file, a.first, key, layer);
        for (key, b) in file.from(a.holes, key) {
            if let Block::Void(v) = b {
                all.extend(lines(file, v.first, key, layer));
            }
        }
        return all;
    }
    // The pen that draws the edge makes the area larger.
    let pen = strokes(file, a.first, key).map(|s| s.width).max().unwrap_or(0);
    let chains = outlines(file, key, a);
    let fill = |g: Geometry| Drawing { width: pen, ..Drawing::filled(g, layer) };
    match &chains[..] {
        [] => Vec::new(),
        [one] => vec![fill(Geometry::Polygon(one.clone()))],
        _ => {
            let mut all = solid(&chains);
            all.fracture();
            let ring = |p: Polygon| fill(Geometry::Polygon(Chain::from_points(p.outline)));
            all.polygons.into_iter().map(ring).collect()
        }
    }
}

/// Layers on which areas are only outlines.
fn is_outline(layer: Layer) -> bool {
    matches!(layer, Layer::EDGE | Layer::F_COURTYARD | Layer::B_COURTYARD)
}

pub fn rect_drawing(file: &File, r: &blocks::Rect, layer: Layer) -> Drawing {
    let geometry = Geometry::Polygon(Chain::from_points(rect(file, r).to_vec()));
    if r.filled && !is_outline(layer) {
        Drawing::filled(geometry, layer)
    } else {
        Drawing { fill: Fill::None, ..Drawing::line(geometry, usual_width(layer), layer) }
    }
}

/// The mark of a hole in a drill drawing.
pub fn mark(file: &File, m: &blocks::Mark, layer: Layer) -> Vec<Drawing> {
    let at = file.place(m.at);
    let size = pt(file.length(m.size[0].into()).abs(), file.length(m.size[1].into()).abs());
    let (x, y) = (size.x / 2, size.y / 2);
    let width = usual_width(layer);
    let line = |g: Geometry| Drawing::line(g, width, layer);
    let ring = |points: Vec<Pt>| line(Geometry::Polygon(Chain::from_points(points)));
    let regular = |n: u32, start: f64| {
        let corner = |i: u32| {
            let a = (start + 360.0 * f64::from(i) / f64::from(n)).to_radians();
            at + pt((f64::from(x) * a.cos()) as Nm, (-f64::from(x) * a.sin()) as Nm)
        };
        ring((0..n).map(corner).collect())
    };
    if x <= 0 {
        return Vec::new();
    }
    let mut all = match m.shape {
        2 => vec![line(Geometry::Circle { center: at, radius: x })],
        5 | 6 | 0x0b | 0x0c => {
            let y = if m.shape == 5 { x } else { y };
            let radius = if m.shape > 6 { x.min(y) } else { 0 };
            let (a, b) = (at - pt(x, y), at + pt(x, y));
            vec![line(Geometry::Rect { a, b, radius, angle: Angle::ZERO })]
        }
        3 => vec![regular(8, 22.5)],
        7 => vec![regular(4, 90.0)],
        0x0a => vec![regular(5, 90.0)],
        0x0f => vec![regular(6, 0.0)],
        0x10 => vec![regular(6, 90.0)],
        0x12 => vec![regular(3, 90.0)],
        4 => vec![
            line(Geometry::Line(at - pt(x, 0), at + pt(x, 0))),
            line(Geometry::Line(at - pt(0, y), at + pt(0, y))),
        ],
        _ => Vec::new(),
    };
    all.retain(|d| d.width > 0);
    all
}

/// A text as it is drawn. `None` if nothing is to be seen of it.
pub fn text(file: &File, sizes: &[Letters], t: &blocks::Text, layer: Layer) -> Option<Text> {
    let Some(Block::Letters(letters)) = file.get(t.letters) else { return None };
    if letters.trim().is_empty() {
        return None;
    }
    let size = sizes.get(usize::from(t.size).checked_sub(1)?).copied().unwrap_or_default();
    let (width, height) = (file.length(size.width.into()), file.length(size.height.into()));
    let height = if height > 0 { height } else { 1_000_000 };
    let width = if width > 0 { width } else { height };
    let pen = file.length(size.pen.into());
    let turn = angle(t.angle);
    // It stands on its place, and we say where its middle is.
    let up = pt(0, (f64::from(height) * -0.45) as Nm).rotated(turn);
    Some(Text {
        angle: turn,
        size: pt(width, height),
        thickness: Some(if pen > 0 { pen } else { height / 8 }),
        mirror: t.mirrored,
        h_align: match t.align {
            1 => HAlign::Left,
            2 => HAlign::Right,
            _ => HAlign::Center,
        },
        v_align: VAlign::Center,
        ..Text::new(letters.trim_end(), file.place(t.at) + up, layer)
    })
}

/// What a block draws on a layer.
pub fn drawings(file: &File, key: Key, b: &Block, layer: Layer) -> Vec<Drawing> {
    match b {
        Block::Graphic(g) => lines(file, g.first, key, layer),
        Block::Track(t) => lines(file, t.first, key, layer),
        Block::Rect(r) => vec![rect_drawing(file, r, layer)],
        Block::Area(a) => area(file, key, a, layer),
        Block::Mark(m) => mark(file, m, layer),
        _ => Vec::new(),
    }
}

/// The outline of an area or a rectangle, with its holes.
pub fn shape(file: &File, key: Key, b: &Block) -> Option<(On, Vec<Chain>)> {
    let (on, chains) = match b {
        Block::Area(a) => (a.on, outlines(file, key, a)),
        Block::Rect(r) => (r.on, vec![Chain::from_points(rect(file, r).to_vec())]),
        _ => return None,
    };
    (!chains.is_empty()).then_some((on, chains))
}
