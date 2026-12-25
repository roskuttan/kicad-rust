//! The outline of a teardrop. Every step rounds as KiCad does, so the points are the same.

use crate::aim::{Aim, PadAim, norm};
use crate::tracks::Tracks;
use ecad_board::{PadShape, Track};
use ecad_geom::{Angle, Nm, Pt, Vec2, pt, round};
use ecad_poly::{PolySet, Ring, Segment, angle, bezier, edges, length, resized, ring_area};
use ecad_rules::TeardropStyle;
use ecad_shape::{ArcLine, crossing};

/// Keeps points off the edge of what they lie in.
const OFFSET: Nm = 1000;
/// A second track may turn away by at most 60 degrees.
const LEAST_COSINE: f64 = 0.5;

/// Where a teardrop ends on a track.
struct Tip<'t> {
    track: &'t Track,
    /// Between these points of the track, the first nearer to the pad.
    from: Pt,
    to: Pt,
    /// Where the first track leaves the pad.
    entry: Pt,
    /// From `from` to the end of the teardrop.
    length: Nm,
    /// It is on the track after the first one.
    is_second: bool,
}

/// Moves a point, and cuts off the fraction of the way.
fn moved(p: Pt, x: f64, y: f64) -> Pt {
    p + pt(x as Nm, y as Nm)
}

fn rounded(p: Pt, x: f64, y: f64) -> Pt {
    p + pt(round(x), round(y))
}

fn unit(v: Pt) -> Vec2 {
    let v = v.vec();
    let n = norm(v.x, v.y);
    Vec2::new(v.x / n, v.y / n)
}

fn middle(a: Pt, b: Pt) -> Pt {
    let sum = a + b;
    pt(round(sum.x as f64 / 2.0), round(sum.y as f64 / 2.0))
}

/// Where a line crosses the sides of rings, from its start on.
fn crossings<'r>(rings: impl Iterator<Item = &'r Ring>, line: Segment) -> Vec<Pt> {
    let mut all: Vec<Pt> = rings.flat_map(|r| edges(r)).filter_map(|e| crossing(&e, &line)).collect();
    all.sort_by_key(|&p| length(line.a - p));
    all
}

/// Where a line of many points first crosses a ring. First means along the ring.
fn first_crossing(ring: &Ring, points: &[Pt]) -> Option<Pt> {
    let mut sides: Vec<Segment> = points.windows(2).map(|w| Segment { a: w[0], b: w[1] }).collect();
    sides.sort_by_key(|s| s.a.x.min(s.b.x));
    edges(ring).find_map(|e| sides.iter().find_map(|s| crossing(&e, s)))
}

/// How far a straight track goes through the copper that one of its ends lies in. `None` if that
/// can't be told.
pub(crate) fn chord(track: &Track, aim: &Aim, inside: Pt) -> Option<Nm> {
    let (a, b) = (track.start, track.end);
    let way = (b - a).vec();
    let len = norm(way.x, way.y);
    if track.mid.is_some() || len == 0.0 {
        return None;
    }
    let dir = Vec2::new(way.x / len, way.y / len);
    let bounds = aim.outline.bounds();
    let reach = round(length(bounds.max - bounds.min) as f64 + len);
    let to_end = pt(round(dir.x * reach as f64), round(dir.y * reach as f64));
    let line = Segment { a: middle(a, b) - to_end, b: middle(a, b) + to_end };
    // KiCad cuts the direction to whole numbers here. So all crossings of slanted tracks are at
    // zero, and those count as going in.
    let cut = Vec2::new(dir.x.trunc(), dir.y.trunc());
    let mut all: Vec<f64> =
        crossings(aim.outline.rings(), line).into_iter().map(|p| (p - line.a).vec().dot(cut)).collect();
    all.sort_by(f64::total_cmp);
    let inside = (inside - line.a).vec().dot(dir);
    let span = all.windows(2).find(|w| {
        let middle = (w[0] + w[1]) / 2.0;
        let is_copper = aim.outline.contains(rounded(line.a, dir.x * middle, dir.y * middle));
        is_copper && inside >= w[0] && inside <= w[1]
    })?;
    Some(round(span[1] - span[0]))
}

/// The points of a teardrop, or `None` if there can't be one. `track` may be a part of `source`.
pub(crate) fn outline(
    style: &TeardropStyle,
    tracks: &Tracks,
    track: &Track,
    source: &Track,
    aim: &Aim,
    max_error: Nm,
) -> Option<Ring> {
    let tip = tip(style, tracks, track, source, aim, max_error)?;
    let Tip { from: start, to: end, entry, .. } = tip;
    if start == end {
        return None;
    }
    let dir = unit(end - start);
    // The side at the pad follows the first track.
    let way_in = if tip.is_second && start != entry { unit(start - entry) } else { dir };
    // A curved track is shown as straight pieces, which must cover the corners.
    let half = match tip.track.mid {
        Some(_) => (tip.track.width / 4).max(tip.track.width / 2 - max_error),
        None => tip.track.width / 2,
    };
    let (half_width, len) = (half as f64, tip.length as f64);
    let b = moved(start, dir.x * len + dir.y * half_width, dir.y * len - dir.x * half_width);
    let a = moved(start, dir.x * len - dir.y * half_width, dir.y * len + dir.x * half_width);
    let square = aim.pad.as_ref().filter(|_| !aim.is_round());
    if square.is_some_and(|p| p.holds_on_layer(a) || p.holds_on_layer(b)) {
        return None;
    }
    let depth = depth(aim, square, entry, way_in) + OFFSET as f64;
    let d = rounded(entry, -way_in.x * depth, -way_in.y * depth);

    // Where the two tracks meet, on both sides of each.
    let corner = |dir: Vec2, side: f64| {
        rounded(start, side * dir.y * half_width, side * -dir.x * half_width)
    };
    let (b1, b2) = (corner(way_in, 1.0), corner(dir, 1.0));
    let (a1, a2) = (corner(way_in, -1.0), corner(dir, -1.0));
    // On the inner side of the bend, the corner of the second track would lead back.
    let leads_back = |first: Pt, second: Pt, tip: Pt| (second - first).vec().dot((tip - first).vec()) < 0.0;
    let a2 = Some(a2).filter(|&p| !leads_back(a1, p, a));
    let b2 = Some(b2).filter(|&p| !leads_back(b1, p, b));

    let mut points = if tip.is_second { [a1, b1, pt(0, 0), d, pt(0, 0)] } else { [a, b, pt(0, 0), d, pt(0, 0)] };
    anchor(style, aim, &mut points)?;
    if aim.is_round() {
        even_out(style, aim, entry, way_in, half, &mut points);
    }
    let widest = round(aim.width as f64 * style.width_ratio);
    let body = match (style.curved, aim.is_round()) {
        (false, _) => {
            let [a1, b1, c, d, e] = points;
            return Some(match tip.is_second {
                true => [Some(a), Some(b), b2, Some(b1), Some(c), Some(d), Some(e), Some(a1), a2].into_iter().flatten().collect(),
                false => points.to_vec(),
            });
        }
        (true, true) => round_curves(style, aim, widest, half, way_in, max_error, points),
        (true, false) => square_curves(aim, entry, max_error, points),
    };
    if !tip.is_second {
        return Some(body);
    }
    let mut out: Ring = [Some(b), b2].into_iter().flatten().collect();
    out.extend(body);
    out.extend([a2, Some(a)].into_iter().flatten());
    Some(out)
}

fn tip<'t>(
    style: &TeardropStyle,
    tracks: &Tracks<'t>,
    track: &'t Track,
    source: &Track,
    aim: &Aim,
    max_error: Nm,
) -> Option<Tip<'t>> {
    let mut wanted = round(aim.width as f64 * style.length_ratio);
    if style.max_length > 0 {
        wanted = wanted.min(style.max_length);
    }
    let mut is_turned = !aim.holds(track.start);
    let (mut from, mut to) = if is_turned { (track.end, track.start) } else { (track.start, track.end) };
    let ring = &aim.outline.polygons.first()?.outline;
    let entry = match track.arc() {
        Some(arc) => first_crossing(ring, &ArcLine::new(arc, track.width).points(max_error))?,
        None => *crossings([ring].into_iter(), Segment { a: from, b: to }).first()?,
    };
    from = entry;
    let mut len = wanted.min(length(from - to));
    let (mut on, mut is_second) = (track, false);
    if len < wanted
        && style.two_tracks
        && let Some((next, is_start)) = tracks.next(track, source, to)
    {
        let (near, far) = if is_start { (next.start, next.end) } else { (next.end, next.start) };
        let (first, second) = (unit(to - from), unit(far - near));
        let cosine = first.x * second.x + first.y * second.y;
        // It has no value if the first track ends at the edge of the pad. That is no bend.
        if cosine.is_nan() || cosine >= LEAST_COSINE {
            len = (wanted - len).min(crate::aim::track_length(next) as Nm);
            (on, is_second, is_turned) = (next, true, !is_start);
            (from, to) = (near, far);
        }
    }
    if let Some(arc) = on.arc() {
        let line = ArcLine::new(arc, on.width);
        let line = if is_turned { line.reversed() } else { line };
        // The corners lie a bit outside of the curve.
        let points: Vec<Pt> = line.points(max_error).into_iter().map(|p| line.nearest(p)).collect();
        let last = points.iter().rposition(|&p| length(p - from) < len).unwrap_or(0);
        if points.len() > 2 {
            from = points[last];
            to = points.get(last + 1).copied().unwrap_or(to);
            len = (len - length(from - entry)).max(0).min(length(to - from));
        }
    }
    Some(Tip { track: on, from, to, entry, length: len, is_second })
}

/// How far the teardrop reaches into the pad, without leaving it on the other side.
fn depth(aim: &Aim, square: Option<&PadAim>, entry: Pt, way_in: Vec2) -> f64 {
    let radius = (aim.width / 2) as f64;
    let to_center = (aim.center - entry).vec();
    let along = -(to_center.x * way_in.x + to_center.y * way_in.y);
    let offset = OFFSET as f64;
    let Some(pad) = square else {
        let depth = along.max(radius);
        let rest = along * along - (to_center.x * to_center.x + to_center.y * to_center.y - radius * radius);
        return if rest >= 0.0 { depth.min((along + rest.sqrt() - 2.0 * offset).max(0.0)) } else { depth };
    };
    // The middle of a custom pad is only where its anchor is.
    let is_custom = matches!(pad.copper.shape, PadShape::Custom { .. });
    let depth = if is_custom { radius } else { along.max(radius) };
    let reach = depth + 2.0 * pad.reach as f64 + offset;
    let at = |d: f64| rounded(entry, -way_in.x * d, -way_in.y * d);
    let hits = crossings(aim.outline.rings(), Segment { a: entry, b: at(reach) });
    let mut hits: Vec<f64> = hits.into_iter().map(|p| length(p - entry) as f64).filter(|&d| d > offset).collect();
    hits.sort_by(f64::total_cmp);
    // Where only a corner is touched, the copper goes on.
    let exit = hits.into_iter().find(|d| !aim.outline.contains(at(d + offset))).unwrap_or(0.0);
    depth.min((exit - 2.0 * offset).max(0.0))
}

/// Finds the points on the edge of the pad, [2] and [4].
fn anchor(style: &TeardropStyle, aim: &Aim, points: &mut [Pt; 5]) -> Option<()> {
    let wanted = round(aim.width as f64 * style.width_ratio);
    let mut copper = aim.outline.clone();
    let is_limited = style.max_width > 0 && style.max_width < wanted;
    if style.width_ratio < 1.0 || !aim.is_round() || is_limited {
        let half = if style.max_width > 0 { wanted.min(style.max_width) } else { wanted } / 2;
        let on_track = middle(points[0], points[1]);
        let axis = points[3] - on_track;
        let len = length(axis);
        let mut strip = PolySet::from(vec![pt(0, -half), pt(0, half), pt(len, half), pt(len, -half)]);
        strip.rotate(Angle(-angle::of(axis.vec())));
        strip.shift(on_track);
        copper.intersect(&strip);
    }
    let edge = &copper.polygons.first()?.outline;
    let (start, end) = (points[0], points[1]);
    let hull = hull([start, end].into_iter().chain(edge.iter().copied()).collect());
    let around = |i: usize| (hull[(i + 1) % hull.len()], hull[(i + hull.len() - 1) % hull.len()]);
    // Next to each end of the tip, but not the other end.
    let beside = |p: Pt, other: Pt| {
        let i = hull.iter().rposition(|&h| h == p)?;
        let (next, previous) = around(i);
        Some((i, if next != other { next } else { previous }))
    };
    let (first, last) = (beside(start, end), beside(end, start));
    let before = |i: Option<usize>| match i {
        Some(i) if i > 0 => hull[i - 1],
        _ => hull[hull.len() - 1],
    };
    let e = first.map_or_else(|| before(last.map(|l| l.0)), |f| f.1);
    let c = last.map_or_else(|| before(first.map(|f| f.0)), |l| l.1);
    // One of the two ways is folded over itself, and smaller.
    (points[2], points[4]) = (c, e);
    let area = ring_area(&points[..]).abs();
    points.swap(2, 4);
    if area > ring_area(&points[..]).abs() {
        points.swap(2, 4);
    }
    Some(())
}

/// The smallest ring around all points that has no dent.
fn hull(mut points: Vec<Pt>) -> Vec<Pt> {
    points.sort_by_key(|p| (p.x, p.y));
    let turn = |o: Pt, a: Pt, b: Pt| {
        let (a, b) = ((a.x as i64 - o.x as i64, a.y as i64 - o.y as i64), (b.x as i64 - o.x as i64, b.y as i64 - o.y as i64));
        a.0 * b.1 - a.1 * b.0
    };
    let mut out: Vec<Pt> = Vec::with_capacity(2 * points.len());
    let mut add = |p: Pt, least: usize| {
        while out.len() >= least && turn(out[out.len() - 2], out[out.len() - 1], p) <= 0 {
            out.pop();
        }
        out.push(p);
        out.len()
    };
    let mut len = 0;
    for &p in &points {
        len = add(p, 2);
    }
    for &p in points.iter().rev().skip(1) {
        add(p, len + 1);
    }
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// A track that does not lead to the middle of a round pad gets the same width on both sides.
fn even_out(style: &TeardropStyle, aim: &Aim, entry: Pt, way_in: Vec2, half: Nm, points: &mut [Pt; 5]) {
    let radius = (aim.width / 2) as f64;
    let side = Vec2::new(-way_in.y, way_in.x);
    let to_center = (aim.center - entry).vec();
    let aside = (to_center.x * side.x + to_center.y * side.y).abs();
    if aside <= radius * 0.1 || aside >= radius {
        return;
    }
    let mut widest = round(aim.width as f64 * style.width_ratio) / 2;
    if style.max_width > 0 {
        widest = widest.min(style.max_width / 2);
    }
    let wide = (radius - aside).min(widest as f64);
    if wide <= half as f64 {
        return;
    }
    let center = aim.center.vec();
    let entry = entry.vec();
    let on_edge = |across: f64| {
        let along = to_center.x * way_in.x + to_center.y * way_in.y;
        let on_line = entry + way_in.scaled(along) + side.scaled(across);
        let from_center = on_line - center;
        let b = from_center.x * way_in.x + from_center.y * way_in.y;
        let c = from_center.x * from_center.x + from_center.y * from_center.y - radius * radius;
        let rest = b * b - c;
        if rest < 0.0 {
            return on_line.round();
        }
        let root = rest.sqrt();
        let (p, q) = (on_line + way_in.scaled(-b - root), on_line + way_in.scaled(-b + root));
        let far = |p: Vec2| norm(p.x - entry.x, p.y - entry.y);
        if far(p) < far(q) { p.round() } else { q.round() }
    };
    (points[2], points[4]) = (on_edge(-wide), on_edge(wide));
}

fn curve(points: [Pt; 4], max_error: Nm) -> impl Iterator<Item = Pt> {
    bezier(points.map(Pt::vec), max_error).into_iter().map(Vec2::round)
}

/// Curved sides that touch a round pad along its edge.
fn round_curves(
    style: &TeardropStyle,
    aim: &Aim,
    widest: Nm,
    half: Nm,
    dir: Vec2,
    max_error: Nm,
    [a, b, mut c, d, mut e]: [Pt; 5],
) -> Ring {
    let mut share = style.width_ratio;
    if style.max_width > 0 && style.max_width < widest {
        share *= style.max_width as f64 / widest as f64;
    }
    let radius = (aim.width / 2).max(1);
    let least = half as f64 / radius as f64;
    let weaken = (share - least) / (1.0 - least) / radius as f64;
    for p in [&mut c, &mut e] {
        let from_center = *p - aim.center;
        let far = length(from_center);
        if far > 0 && (far - radius).abs() > max_error {
            *p = aim.center + resized(from_center, radius);
        }
    }
    let (to_c, to_e) = ((c - aim.center).vec(), (e - aim.center).vec());
    let bias_c = 0.5 * length(b - c) as f64;
    let bias_e = 0.5 * length(e - a) as f64;
    let at = |x: f64, y: f64| pt(x as Nm, y as Nm);
    let (cx, cy, ex, ey) = (c.x as f64, c.y as f64, e.x as f64, e.y as f64);
    let at_c = at(cx - to_c.y * bias_c * weaken, cy + to_c.x * bias_c * weaken);
    let at_e = at(ex + to_e.y * bias_e * weaken, ey - to_e.x * bias_e * weaken);
    let at_b = at(b.x as f64 - dir.x * bias_c, b.y as f64 - dir.y * bias_c);
    let at_a = at(a.x as f64 - dir.x * bias_e, a.y as f64 - dir.y * bias_e);
    let mut out: Ring = curve([b, at_b, at_c, c], max_error).collect();
    out.push(d);
    out.extend(curve([e, at_e, at_a, a], max_error));
    out
}

/// Curved sides for pads of any other shape.
fn square_curves(aim: &Aim, entry: Pt, max_error: Nm, [a, b, c, d, e]: [Pt; 5]) -> Ring {
    let dir = entry - middle(a, b);
    let (side1, side2) = (length(c - b), length(e - a));
    let at_pad = |p: Pt, side: Nm| match round_corner(aim, p) {
        Some(center) => beside_corner(p, center, 0.5 * side as f64, pt(-dir.x, -dir.y)),
        None => middle(p, entry),
    };
    let mut out: Ring = curve([b, b + resized(dir, side1 / 4), at_pad(c, side1), c], max_error).collect();
    out.push(d);
    out.extend(curve([e, at_pad(e, side2), a + resized(dir, side2 / 4), a], max_error));
    out
}

/// The middle of the round corner or end of a pad that a point lies on.
fn round_corner(aim: &Aim, p: Pt) -> Option<Pt> {
    let PadAim { pad, copper, .. } = aim.pad.as_ref()?;
    let size = copper.size;
    let half = pt(size.x / 2, size.y / 2);
    let at = angle::rotated(p - aim.center, pad.angle.0);
    let signed = |to: Nm, side: Nm| if side > 0 { to } else { -to };
    let center = match copper.shape {
        PadShape::RoundRect { radius_ratio } => {
            let radius = round(size.x.min(size.y) as f64 * radius_ratio);
            let inner = half - pt(radius, radius);
            let is_corner = radius > 0 && at.x.abs() > inner.x && at.y.abs() > inner.y;
            is_corner.then(|| pt(signed(inner.x, at.x), signed(inner.y, at.y)))
        }
        PadShape::Oval if half.x > half.y => {
            let far = half.x - half.y;
            (at.x.abs() > far).then(|| pt(signed(far, at.x), 0))
        }
        PadShape::Oval => {
            let far = half.y - half.x;
            (at.y.abs() > far).then(|| pt(0, signed(far, at.y)))
        }
        _ => None,
    }?;
    Some(angle::rotated(center, -pad.angle.0) + aim.center)
}

/// The control point of a curve that leaves a round corner along its edge, towards `dir`.
fn beside_corner(p: Pt, center: Pt, bias: f64, dir: Pt) -> Pt {
    let out = p - center;
    let dot = |a: Pt| a.x as i64 * dir.x as i64 + a.y as i64 * dir.y as i64;
    let (left, right) = (pt(out.y, -out.x), pt(-out.y, out.x));
    p + resized(if dot(left) > dot(right) { left } else { right }, round(bias))
}
