//! Areas filled with lines. Follows KiCad's `EDA_SHAPE::UpdateHatching`.

use super::Shared;
use super::solid::{Detail, Form, bounds, flat};
use super::text::text_area;
use ecad_board::{Fill, Footprint, Layer, Shape, Text};
use ecad_geom::{Angle, Nm, Pt, Rect, pt, round};
use ecad_poly::{Fit, PolySet, Ring, Segment, arc_points, round_rect};

/// Distance between two lines, in line widths.
const SPACING: Nm = 10;
/// The most lines along one side.
const LINES: Nm = 100;
/// How exact the room around texts is.
const ROUGH: Nm = 20_000;

/// The area that the lines cover.
pub fn hatching(shared: &Shared, s: &Shape, fp: Option<&Footprint>, layer: Layer) -> PolySet {
    let mut spacing = s.width * SPACING;
    let form = Form::from(&s.geometry);
    let Some(outline) = outline(&form, shared.max_error).filter(|_| spacing > 0) else {
        return PolySet::new();
    };
    let mut area = PolySet::new();
    area.push(outline);
    let (w, h) = area.bounds().size();
    let longest = w.max(h) as Nm;
    if longest / spacing > LINES {
        spacing = longest / LINES;
    }
    let holes = room_for_others(shared, s, fp, layer, bounds(&form, s.width));
    if !holes.is_empty() {
        area.subtract(&holes);
        area.fracture();
    }
    let slope = match s.fill {
        Fill::Hatch => -1.0,
        Fill::ReverseHatch => 1.0,
        _ => return grid(area, spacing, s.width, &holes),
    };
    let mut out = PolySet::new();
    // The ends do not need to be round.
    let detail = Detail { error: s.width, fit: Fit::Inside };
    lines(&area, slope, spacing).iter().for_each(|&(a, b)| detail.oval(&mut out, a, b, s.width));
    out.fracture();
    out
}

fn outline(form: &Form, max_error: Nm) -> Option<Ring> {
    Some(match form {
        Form::Line(..) => return None,
        Form::Arc(r) => {
            let mut points = arc_points(&r.arc, 0, max_error);
            points.push(r.center);
            points
        }
        Form::Curve(c) => {
            let points = ecad_poly::bezier(*c, max_error);
            points.into_iter().map(|p| p.round()).collect()
        }
        Form::Box { bounds, radius, .. } => {
            round_rect(bounds.min, bounds.max - bounds.min, *radius, max_error)
        }
        Form::Circle { center, radius } => {
            ecad_poly::circle(*center, *radius, max_error, Fit::Inside)
        }
        Form::Polygon(chain) => flat(chain),
        Form::Ellipse(e) => e.points(max_error),
    })
    .filter(|o| o.len() > 2)
}

/// Lines keep away from texts and other drawings on the same layer.
fn room_for_others(
    shared: &Shared,
    s: &Shape,
    owner: Option<&Footprint>,
    layer: Layer,
    near: Rect,
) -> PolySet {
    let mut out = PolySet::new();
    let margin = s.width * SPACING / 2;
    let detail = Detail { error: ROUGH, fit: Fit::Outside };
    let shape = |out: &mut PolySet, other: &Shape| {
        let form = Form::from(&other.geometry);
        let same = other.node == s.node || !other.layers.contains(layer);
        if !same && bounds(&form, other.width).touches(&near) {
            detail.draw(out, &form, other.width + 2 * margin, other.fill != Fill::None);
        }
    };
    let text = |out: &mut PolySet, t: &Text, fp: Option<&Footprint>| {
        if t.layer != layer || !t.visible {
            return;
        }
        let around = text_area(shared.board, t, fp, detail).hull(t, margin);
        if Rect::of(around).grown(-margin).touches(&near) {
            out.push(around.to_vec());
        }
    };
    let board = shared.board;
    board.shapes.iter().for_each(|o| shape(&mut out, o));
    board.texts.iter().for_each(|t| text(&mut out, t, None));
    for b in board.text_boxes.iter().filter(|b| b.text.layer == layer) {
        if Rect::of(b.corners).touches(&near) {
            out.push(b.corners.to_vec());
            if let Some(border) = b.border.filter(|b| b.width > 0) {
                detail.edges(&mut out, &b.corners, border.width);
            }
        }
    }
    let others = board.footprints.iter().filter(|f| owner.is_none_or(|o| o.node != f.node));
    for fp in others {
        fp.shapes.iter().for_each(|o| shape(&mut out, o));
        fp.texts.iter().filter(|t| t.field.is_some()).for_each(|t| text(&mut out, t, Some(fp)));
    }
    out
}

/// Where the line y = slope * x + offset meets an edge.
fn crossing(e: &Segment, slope: f64, offset: f64) -> Option<Pt> {
    let (dx, dy) = (e.b.x as i64 - e.a.x as i64, e.b.y as i64 - e.a.y as i64);
    if dx == 0 {
        let y = slope * e.a.x as f64 + offset;
        let range = e.a.y.min(e.b.y) as f64..=e.a.y.max(e.b.y) as f64;
        return range.contains(&y).then(|| pt(e.a.x, round(y)));
    }
    if dx as f64 * slope - dy as f64 == 0.0 {
        let miss = (e.a.y as f64 - (slope * e.a.x as f64 + offset)).abs();
        return (miss < 0.5).then(|| pt((e.a.x + e.b.x) / 2, (e.a.y + e.b.y) / 2));
    }
    let t = (slope * e.a.x as f64 + offset - e.a.y as f64) / (dy as f64 - slope * dx as f64);
    let on = |a: Nm, d: i64| round(a as f64 + t * d as f64);
    (0.0..=1.0).contains(&t).then(|| pt(on(e.a.x, dx), on(e.a.y, dy)))
}

fn lines(area: &PolySet, slope: f64, spacing: Nm) -> Vec<(Pt, Pt)> {
    let bounds = area.bounds();
    if bounds.is_empty() {
        return Vec::new();
    }
    let edges: Vec<Segment> = area
        .rings()
        .flat_map(|r| (0..r.len()).map(move |i| Segment { a: r[i], b: r[(i + 1) % r.len()] }))
        .collect();
    let (min, max) = (bounds.min.vec(), bounds.max.vec());
    let (first, last) = if slope > 0.0 {
        (min.y - slope * max.x, max.y - slope * min.x)
    } else {
        (min.y - slope * min.x, max.y - slope * max.x)
    };
    let (first, last, spacing) = (first.round() as i64, last.round() as i64, spacing as i64);
    let mut out = Vec::new();
    let mut offset = first / spacing * spacing;
    while offset < last {
        let hits = edges.iter().filter_map(|e| crossing(e, slope, offset as f64));
        let mut hits: Vec<Pt> = hits.filter(|p| bounds.contains(*p)).collect();
        if hits.len() > 2 {
            hits.sort_by_key(|p| std::cmp::Reverse(p.x));
        }
        for w in hits.windows(2).filter(|w| w[0] != w[1]) {
            let middle = pt((w[0].x + w[1].x) / 2, (w[0].y + w[1].y) / 2);
            if area.distance_sq(&Segment { a: middle, b: middle }) <= 1 {
                out.push((w[0], w[1]));
            }
        }
        offset += spacing;
    }
    out
}

/// Two directions of lines are an area with square holes.
fn grid(mut area: PolySet, spacing: Nm, width: Nm, others: &PolySet) -> PolySet {
    let quarter = Angle(45.0);
    area.rotate(-quarter);
    let bounds = area.polygons.first().map_or(Rect::EMPTY, |p| Rect::of(p.outline.iter().copied()));
    if bounds.is_empty() {
        return area;
    }
    let size = spacing - width;
    let first = |v: Nm| v - v % spacing - spacing;
    let mut holes = PolySet::new();
    let mut x = first(bounds.min.x);
    while x <= bounds.max.x {
        let mut y = first(bounds.min.y);
        while y <= bounds.max.y {
            holes.push(vec![pt(x, y), pt(x + size, y), pt(x + size, y + size), pt(x, y + size)]);
            y += spacing;
        }
        x += spacing;
    }
    area.subtract(&holes);
    area.fracture();
    area.rotate(quarter);
    if !others.is_empty() {
        area.subtract(others);
        area.fracture();
    }
    area
}
