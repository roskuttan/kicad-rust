//! Round shapes as points.

use crate::angle::{self, cos, degrees, normalized, rotated, sin, turned};
use crate::segment::{length, resized};
use crate::{PolySet, Polygon, Ring, Segment};
use ecad_geom::{Angle, Arc, Nm, Pt, Vec2, pt, round};
use std::f64::consts::{PI, SQRT_2, TAU};

/// On which side of the true curve the points may miss it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    /// The polygon lies inside the shape: its corners are on the curve.
    Inside,
    /// The polygon covers the shape: its sides touch the curve.
    Outside,
    /// Like `Outside`, but the corners of circles, ovals and rounded rectangles stay on the
    /// curve. KiCad builds solder masks this way.
    OnCurve,
}

impl Fit {
    fn opposite(self) -> Fit {
        match self {
            Fit::Inside => Fit::Outside,
            Fit::Outside | Fit::OnCurve => Fit::Inside,
        }
    }
}

/// How many straight sides an arc of `degrees` needs to stay within `max_error`.
pub fn segments_for(radius: Nm, max_error: Nm, degrees: f64) -> i32 {
    let relative = max_error.max(1) as f64 / radius.max(1) as f64;
    let step = 180.0 / PI * (1.0 - relative).acos() * 2.0;
    // A maximum error above the radius gives no step at all, and `min` then takes the 45.
    round(degrees.abs() / step.min(45.0)).max(2)
}

/// How far the corners must be moved out for the sides to touch the circle.
fn corner_offset(radius: Nm, segments: i32) -> Nm {
    let half = PI / if segments <= 2 { 3 } else { segments } as f64;
    round((radius as f64 * (1.0 - 1.0 / half.cos())).abs())
}

/// How many sides a small round pad has at least.
const PAD_SIDES: i32 = 16;

/// The number of sides, a multiple of 8 so that they line up at 45 degrees, and the radius of
/// the corners.
fn around(radius: Nm, max_error: Nm, fit: Fit, least: i32) -> (f64, Nm) {
    let segments = (segments_for(radius, max_error, 360.0).max(least) + 7) / 8 * 8;
    let out = if fit == Fit::Outside { corner_offset(radius, segments) } else { 0 };
    (360.0 / segments as f64, radius + out)
}

/// `from`, then every `step` until just before `to`.
fn steps(from: f64, step: f64, to: f64) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(from), move |a| Some(a + step)).take_while(move |&a| a < to)
}

/// Appends points as KiCad does, leaving out repeated ones.
trait Append {
    fn add(&mut self, p: Pt);
    /// Drops a last point that repeats the first.
    fn close(&mut self);
}

impl Append for Ring {
    fn add(&mut self, p: Pt) {
        if self.last() != Some(&p) {
            self.push(p);
        }
    }

    fn close(&mut self) {
        if self.len() > 1 && self.first() == self.last() {
            self.pop();
        }
    }
}

pub fn circle(center: Pt, radius: Nm, max_error: Nm, fit: Fit) -> Ring {
    circle_of(center, around(radius, max_error, fit, 0))
}

/// [`circle`] with a few more sides when it is small.
pub fn pad_circle(center: Pt, radius: Nm, max_error: Nm, fit: Fit) -> Ring {
    circle_of(center, around(radius, max_error, fit, PAD_SIDES))
}

fn circle_of(center: Pt, (step, radius): (f64, Nm)) -> Ring {
    let mut out = Ring::new();
    for a in steps(step / 2.0, step, 360.0) {
        out.add(rotated(pt(radius, 0), a) + center);
    }
    out.close();
    out
}

/// A straight track with round ends.
pub fn oval(start: Pt, end: Pt, width: Nm, max_error: Nm, fit: Fit) -> PolySet {
    oval_of(start, end, width, around(width / 2, max_error, fit, 0))
}

/// [`oval`] with a few more sides when it is thin.
pub fn pad_oval(start: Pt, end: Pt, width: Nm, max_error: Nm, fit: Fit) -> PolySet {
    oval_of(start, end, width, around(width / 2, max_error, fit, PAD_SIDES))
}

fn oval_of(start: Pt, end: Pt, width: Nm, (step, radius): (f64, Nm)) -> PolySet {
    let (start, end) = if end.x < start.x { (end, start) } else { (start, end) };
    let along = end - start;
    let length = length(along);

    // Lying flat, from the origin to the right.
    let mut shape = vec![pt(length, radius)];
    for a in steps(step / 2.0, step, 180.0) {
        shape.add(rotated(pt(0, radius), a) + pt(length, 0));
    }
    shape.add(pt(length, -radius));
    shape.add(pt(0, -radius));
    for a in steps(step / 2.0, step, 180.0) {
        shape.add(rotated(pt(0, -radius), a));
    }
    shape.add(pt(0, radius));

    // The long sides must not be moved out with the ends.
    let (left, right, half) = (-radius - 2, radius + length + 2, width / 2);
    let limits = vec![pt(left, half), pt(left, -half), pt(right, -half), pt(right, half)];
    let mut shape = PolySet::from(shape);
    shape.intersect(&limits.into());
    let turn = -angle::of(along.vec());
    shape.map(|p| rotated(p, turn) + start);
    shape
}

/// A circle line of some width. Its hole is cut open.
pub fn ring(center: Pt, radius: Nm, width: Nm, max_error: Nm, fit: Fit) -> PolySet {
    let inner = radius - width / 2;
    if inner <= 0 {
        return circle(center, radius + width / 2, max_error, fit).into();
    }
    let outline = circle(center, inner + width, max_error, fit);
    let holes = vec![circle(center, inner, max_error, fit.opposite())];
    let mut out = PolySet::from(Polygon { outline, holes });
    out.fracture();
    out
}

/// An arc measured from its chord, which stays exact when the centre is very far away.
struct Chord {
    middle: Vec2,
    /// Along the chord.
    u: Vec2,
    /// Towards the centre.
    n: Vec2,
    half: f64,
    radius: f64,
    to_center: f64,
    sagitta: f64,
}

impl Chord {
    fn new(start: Pt, mid: Pt, end: Pt) -> Option<Chord> {
        let (d, m) = (end.vec() - start.vec(), mid.vec() - start.vec());
        let length = (d.x * d.x + d.y * d.y).sqrt();
        let cross = m.x * d.y - m.y * d.x;
        if length <= 0.0 || cross == 0.0 {
            return None;
        }
        let sagitta = cross.abs() / length;
        let half = length / 2.0;
        let radius = (half * half + sagitta * sagitta) / (2.0 * sagitta);
        let u = Vec2::new(d.x / length, d.y / length);
        let n = if cross < 0.0 { Vec2::new(u.y, -u.x) } else { Vec2::new(-u.y, u.x) };
        let (a, b) = (start.vec(), end.vec());
        let middle = Vec2::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
        Some(Chord { middle, u, n, half, radius, to_center: radius - sagitta, sagitta })
    }

    /// The directions from the centre to both ends, in degrees.
    fn ends(&self) -> (f64, f64) {
        let (sin, cos) = (self.half / self.radius, self.to_center / self.radius);
        let to = |s: f64| {
            angle::of(Vec2::new(s * self.u.x - cos * self.n.x, s * self.u.y - cos * self.n.y))
        };
        (to(-sin), to(sin))
    }

    /// In radians.
    fn sweep(&self) -> f64 {
        let base = 2.0 * (self.half / self.radius).clamp(0.0, 1.0).asin();
        if self.sagitta > self.radius { TAU - base } else { base }
    }

    fn at(&self, a: f64, radius: f64) -> Pt {
        let (along, across) = (radius * a.sin(), self.to_center - radius * a.cos());
        let x = self.middle.x + self.u.x * along + self.n.x * across;
        let y = self.middle.y + self.u.y * along + self.n.y * across;
        pt(round(x), round(y))
    }
}

/// An arc moved outwards by `offset`.
fn add_arc(out: &mut Ring, start: Pt, mid: Pt, end: Pt, max_error: Nm, fit: Fit, offset: f64) {
    let Some(chord) = Chord::new(start, mid, end) else {
        out.add(start);
        out.add(end);
        return;
    };
    let sweep = chord.sweep();
    let radius = chord.radius + offset;
    let whole = round(radius.abs());
    let n = if whole >= max_error { segments_for(whole, max_error, degrees(sweep)) + 1 } else { 2 };
    let (half, step) = (sweep / 2.0, sweep / n as f64);
    if fit == Fit::Inside {
        for i in 0..=n {
            out.add(chord.at(-half + step * i as f64, radius));
        }
        return;
    }
    let full = round(n as f64 * 360.0 / degrees(sweep));
    let outside = radius + corner_offset(whole, full) as f64;
    out.add(chord.at(-half, radius));
    for i in 0..n {
        out.add(chord.at(-half + step * (i as f64 + 0.5), outside));
    }
    out.add(chord.at(half, radius));
}

/// A half circle that starts at the angle `from`.
fn add_cap(out: &mut Ring, center: Pt, radius: Nm, from: f64, max_error: Nm, fit: Fit) {
    let n = if radius >= max_error { segments_for(radius, max_error, 180.0) + 1 } else { 2 };
    let step = 180.0 / n as f64;
    let mut at = |a: f64, radius: Nm| {
        let (x, y) = (radius as f64 * cos(a), radius as f64 * sin(a));
        out.add(pt(round(center.x as f64 + x), round(center.y as f64 + y)));
    };
    if fit == Fit::Inside {
        let mut a = from;
        for _ in 0..=n {
            at(a, radius);
            a += step;
        }
        return;
    }
    let outside = radius + corner_offset(radius, round(n as f64 * 360.0 / 180.0));
    at(from, radius);
    let mut a = from + step / 2.0;
    for _ in 0..n {
        at(a, outside);
        a += step;
    }
    at(from + 180.0, radius);
}

/// A curved track with round ends.
pub fn arc(arc: &Arc, width: Nm, max_error: Nm, fit: Fit) -> PolySet {
    let Arc { start, mid, end } = *arc;
    let bulge = Segment { a: start, b: end }.distance_to(mid);
    if bulge <= 1 {
        return oval(start, end, width + bulge, max_error, fit);
    }
    let cross = (mid.x as i64 - start.x as i64) * (end.y as i64 - start.y as i64)
        - (mid.y as i64 - start.y as i64) * (end.x as i64 - start.x as i64);
    let (a, b) = if cross < 0 { (end, start) } else { (start, end) };
    let Some(chord) = Chord::new(a, mid, b) else {
        return oval(start, end, width, max_error, fit);
    };
    let (from, to) = chord.ends();
    let half = width / 2;
    let mut out = Ring::new();
    add_cap(&mut out, a, half, from - 180.0, max_error, fit);
    add_arc(&mut out, a, mid, b, max_error, fit, half as f64);
    add_cap(&mut out, b, half, to, max_error, fit);
    if chord.radius - half as f64 > 0.0 {
        add_arc(&mut out, b, mid, a, max_error, fit.opposite(), -half as f64);
    }
    out.close();
    out.into()
}

struct Corner {
    at: Pt,
    radius: Nm,
}

fn corner(x: Nm, y: Nm, radius: Nm) -> Corner {
    Corner { at: pt(x, y), radius }
}

fn drop_repeated(corners: &mut Vec<Corner>) {
    let mut previous = corners[0].at;
    for i in (0..corners.len()).rev() {
        if corners[i].at == previous {
            corners.remove(i);
        } else {
            previous = corners[i].at;
        }
    }
}

/// Half of it, rounded away from zero as KiCad does.
pub(crate) fn halved(p: Pt) -> Pt {
    pt(round(p.x as f64 / 2.0), round(p.y as f64 / 2.0))
}

fn perpendicular(p: Pt) -> Pt {
    pt(-p.y, p.x)
}

/// Rounds the corners of a clockwise shape without dents, and grows it by `grow`.
fn add_corners(corners: &[Corner], grow: Nm, max_error: Nm, fit: Fit) -> Ring {
    let mut out = Ring::new();
    let n = corners.len();
    let mut incoming = corners[0].at - corners[n - 1].at;
    for (i, c) in corners.iter().enumerate() {
        let outgoing = corners[(i + 1) % n].at - c.at;
        if grow == 0 && c.radius == 0 {
            out.add(c.at);
        } else if !add_corner(&mut out, c, incoming, outgoing, grow, max_error, fit) {
            return out;
        }
        incoming = outgoing;
    }
    out.close();
    out
}

/// False when the corner is too degenerate to round.
fn add_corner(
    out: &mut Ring,
    c: &Corner,
    incoming: Pt,
    outgoing: Pt,
    grow: Nm,
    max_error: Nm,
    fit: Fit,
) -> bool {
    let (mut at, mut radius) = (c.at, c.radius);
    let square = (incoming.x == 0 && outgoing.y == 0) || (incoming.y == 0 && outgoing.x == 0);
    let (mut to, tangent) = if square {
        (90.0, 1.0)
    } else {
        let a = (incoming.vec().dot(outgoing.vec())
            / (length(incoming) as f64 * length(outgoing) as f64))
            .acos();
        (degrees(a), ((PI - a) / 2.0).tan())
    };
    if grow != 0 && tangent != 0.0 {
        radius += grow;
        at = at
            + resized(incoming, (grow as f64 / tangent) as Nm)
            + resized(perpendicular(incoming), -grow);
    }

    // The first and the last side are equally long.
    let segments = segments_for(radius, max_error, 360.0).max(16);
    let step = 360.0 / segments as f64;
    let mut last = to;
    while last > step {
        last -= step;
    }
    let mut angle = if last == 0.0 { step } else { (step + last) / 2.0 };

    let before = if tangent > 0.0 { radius as f64 / tangent } else { 0.0 };
    let mut start = at - resized(incoming, before as Nm);
    let center = start + resized(perpendicular(incoming), radius);
    let axis = Segment { a: at, b: center };
    let end;
    let from;
    if fit == Fit::Inside {
        end = axis.reflect(start);
        from = start - center;
        out.add(start);
    } else {
        let offset = if fit == Fit::OnCurve { 0 } else { corner_offset(radius, segments) };
        start += resized(perpendicular(incoming), -offset);
        from = start - center;
        // Corners outside the sharp shape would stick out like ears, so the outline starts
        // where it crosses the incoming side.
        let side = Segment { a: at - incoming, b: at };
        let mut previous = start;
        let mut crossing = None;
        while angle < to {
            let p = rotated(from, -angle) + center;
            angle += step;
            if side.side(p) > 0 {
                let Some(on_side) = side.line_crossing(&Segment { a: previous, b: p }) else {
                    return false;
                };
                out.add(on_side);
                out.add(p);
                crossing = Some(on_side);
                break;
            }
            to -= step;
            previous = p;
        }
        end = crossing.map_or(at, |p| axis.reflect(p));
    }
    for a in steps(angle, step, to) {
        out.add(rotated(from, -a) + center);
    }
    out.add(end);
    true
}

fn placed(mut ring: Ring, center: Pt, turn: Angle) -> Ring {
    for p in &mut ring {
        *p = rotated(*p, turn.0) + center;
    }
    ring
}

/// A rectangle with one pair of sides longer by `delta` than the other, grown by `grow`.
#[allow(clippy::too_many_arguments)]
pub fn trapezoid(
    center: Pt,
    size: Pt,
    turn: Angle,
    delta: Pt,
    grow: Nm,
    max_error: Nm,
    fit: Fit,
) -> Ring {
    let mut half = halved(size);
    let Pt { x: mut dx, y: mut dy } = delta;
    let mut corners = Vec::new();
    let shrunk = |half: Nm| (half + grow).max(1);
    // Moves a slanted side by `grow`, measured straight across it.
    let slanted = |half: Nm, along: Nm, d: Nm| {
        let by = round((along as f64).hypot(d as f64) * grow as f64 / along as f64);
        (half + by).max(1)
    };
    if grow >= 0 {
    } else if dx == 0 && dy == 0 {
        half = pt(shrunk(half.x), shrunk(half.y));
    } else if dx != 0 {
        let slope = dx as f64 / half.x as f64;
        half = pt(shrunk(half.x), slanted(half.y, half.x, dx));
        dx = round(half.x as f64 * slope);
        if dx > half.y {
            // Shrinking has made it a triangle.
            corners = vec![
                corner(-half.x, -half.y - dx, 0),
                corner(round(half.y as f64 / slope), 0, 0),
                corner(-half.x, half.y + dx, 0),
            ];
        }
    } else {
        let slope = dy as f64 / half.y as f64;
        half = pt(slanted(half.x, half.y, dy), shrunk(half.y));
        dy = round(half.y as f64 * slope);
        if dy > half.x {
            corners = vec![
                corner(0, -round(half.x as f64 / slope), 0),
                corner(half.x + dy, half.y, 0),
                corner(-half.x - dy, half.y, 0),
            ];
        }
    }
    if corners.is_empty() {
        corners = vec![
            corner(-half.x + dy, -half.y - dx, 0),
            corner(half.x - dy, -half.y + dx, 0),
            corner(half.x + dy, half.y - dx, 0),
            corner(-half.x - dy, half.y + dx, 0),
        ];
        if dy.abs() == half.x.abs() || dx.abs() == half.y.abs() {
            drop_repeated(&mut corners);
        }
    }
    placed(add_corners(&corners, grow.max(0), max_error, fit), center, turn)
}

/// How the corners of a rectangle look.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct CornerSet {
    pub radius: Nm,
    /// How much is cut off, as a part of the shorter side.
    pub chamfer: f64,
    /// Which corners are cut instead of rounded, clockwise from the top left.
    pub cut: [bool; 4],
}

/// A rectangle with sharp, rounded or cut corners, grown by `grow`.
pub fn rect(
    center: Pt,
    size: Pt,
    turn: Angle,
    look: &CornerSet,
    grow: Nm,
    max_error: Nm,
    fit: Fit,
) -> Ring {
    let mut half = halved(size);
    let mut radius = look.radius;
    let mut less_chamfer = 0.0;
    if grow < 0 {
        half = pt((half.x + grow).max(1), (half.y + grow).max(1));
        less_chamfer = grow as f64 * (2.0 - SQRT_2);
        radius = (radius + grow).max(0);
    }
    // The outward direction of each corner, and which way the outline leaves it.
    let ways = [((-1, -1), (1, 0)), ((1, -1), (0, 1)), ((1, 1), (-1, 0)), ((-1, 1), (0, -1))];
    let chamfer = look.chamfer * size.x.min(size.y) as f64 + less_chamfer;
    let chamfer = round(chamfer).max(0);
    let mut corners = Vec::with_capacity(8);
    for (i, ((x, y), (out_x, out_y))) in ways.into_iter().enumerate() {
        let (x, y) = (x * half.x, y * half.y);
        if !look.cut[i] {
            corners.push(corner(x, y, radius));
        } else if chamfer == 0 {
            corners.push(corner(x, y, 0));
        } else {
            let (_, (in_x, in_y)) = ways[(i + 3) % 4];
            corners.push(corner(x - in_x * chamfer, y - in_y * chamfer, 0));
            corners.push(corner(x + out_x * chamfer, y + out_y * chamfer, 0));
        }
    }
    if look.cut.contains(&true) {
        drop_repeated(&mut corners);
    }
    placed(add_corners(&corners, grow.max(0), max_error, fit), center, turn)
}

/// The points of an arc, ends included. The error is shared between both sides of the curve.
/// `width` is that of the line drawn along it.
pub fn arc_points(arc: &Arc, width: Nm, max_error: Nm) -> Vec<Pt> {
    let center = arc_center(arc.start, arc.mid, arc.end);
    let a = from_center(center, arc.start);
    let radius = (a.x * a.x + a.y * a.y).sqrt();
    arc_points_about(arc, center, radius, width, max_error)
}

fn from_center(center: Pt, p: Pt) -> Vec2 {
    Vec2::new((p.x as i64 - center.x as i64) as f64, (p.y as i64 - center.y as i64) as f64)
}

/// The same for an arc whose centre and radius are known.
pub fn arc_points_about(
    arc: &Arc,
    center: Pt,
    radius: f64,
    width: Nm,
    max_error: Nm,
) -> Vec<Pt> {
    let Arc { start, mid, end } = *arc;
    let first = normalized(angle::of(from_center(center, start)));
    let sweep = sweep_about(center, arc);

    let outer = radius + width as f64 / 2.0;
    let half_error = (max_error as f64 / 2.0).max(1.0);
    let bulge = Segment { a: start, b: end }.distance_to(mid) as f64;
    let (n, miss) = if outer < half_error || sweep == 0.0 || bulge < half_error {
        (0, outer)
    } else {
        let n = segments_for(outer as Nm, max_error, sweep);
        (n, corner_offset(outer as Nm, (n as f64 * 360.0 / sweep.abs()) as i32) as f64)
    };
    let radius = radius + miss / 2.0;
    let mut out = vec![start];
    let n = n * 2;
    for i in (1..n).step_by(2) {
        let a = first + sweep * i as f64 / n as f64;
        out.add(pt(
            round(center.x as f64 + radius * cos(a)),
            round(center.y as f64 + radius * sin(a)),
        ));
    }
    out.add(end);
    out
}

/// The angle an arc covers in degrees, positive when it runs clockwise on screen.
pub fn arc_sweep(arc: &Arc) -> f64 {
    sweep_about(arc_center(arc.start, arc.mid, arc.end), arc)
}

fn sweep_about(center: Pt, arc: &Arc) -> f64 {
    let Arc { start, mid, end } = *arc;
    let difference = angle::of(end.vec() - center.vec()) - angle::of(start.vec() - center.vec());
    if start == end {
        return 360.0;
    }
    let (first, second) = (Segment { a: start, b: mid }, Segment { a: mid, b: end });
    let ahead = (mid.vec() - start.vec()).dot(end.vec() - mid.vec()) > 0.0;
    if first.nearly_in_line(&second, 1) && ahead {
        return 0.0;
    }
    let (v1, v2) = (end.vec() - mid.vec(), start.vec() - mid.vec());
    match difference {
        d if v1.cross(v2) > 0.0 => {
            if d < 0.0 {
                d + 360.0
            } else {
                d
            }
        }
        d => {
            if d > 0.0 {
                d - 360.0
            } else {
                d
            }
        }
    }
}

const CENTER_MIN: f64 = i32::MIN as f64 + 100.0;
const CENTER_MAX: f64 = i32::MAX as f64 - 100.0;

/// The centre of the circle through three points, on a round position when one fits.
pub fn arc_center(start: Pt, mid: Pt, end: Pt) -> Pt {
    let c = far_center(start, mid, end);
    let on_board = |v: f64| round(v.clamp(CENTER_MIN, CENTER_MAX));
    pt(on_board(c.x), on_board(c.y))
}

/// Whether an arc is so flat that its centre is off the board. KiCad draws a line then.
pub fn arc_is_straight(arc: &Arc) -> bool {
    let Arc { start, mid, end } = *arc;
    let c = far_center(start, mid, end);
    let (m, e) = (mid.vec() - start.vec(), end.vec() - start.vec());
    let on_board = |v: f64| (CENTER_MIN..=CENTER_MAX).contains(&v);
    start != end && (m.cross(e) == 0.0 || !on_board(c.x) || !on_board(c.y))
}

fn far_center(start: Pt, mid: Pt, end: Pt) -> Vec2 {
    let (a, m, b) = (start.vec(), mid.vec(), end.vec());
    degenerate_center(a, m, b).unwrap_or_else(|| {
        let (bx, by) = (mid.x as i128 - start.x as i128, mid.y as i128 - start.y as i128);
        let (cx, cy) = (end.x as i128 - start.x as i128, end.y as i128 - start.y as i128);
        let (bb, cc) = (bx * bx + by * by, cx * cx + cy * cy);
        let d = 2 * (bx * cy - by * cx);
        if d == 0 {
            // On a line, so the centre is endlessly far away.
            let chord = b - a;
            let k = 1e17 / chord.length();
            return Vec2::new((a.x + b.x) / 2.0 + chord.y * k, (a.y + b.y) / 2.0 - chord.x * k);
        }
        let x = (start.x as i128 * d + bb * cy - cc * by) as f64 / d as f64;
        let y = (start.y as i128 * d + cc * bx - bb * cx) as f64 / d as f64;
        snapped_center(Vec2::new(x, y), [a, m, b])
    })
}

/// Points so close together that rounding decides where the centre is.
fn degenerate_center(a: Vec2, m: Vec2, b: Vec2) -> Option<Vec2> {
    let extent = |p: f64, q: f64, r: f64| p.max(q).max(r) - p.min(q).min(r);
    if extent(a.x, m.x, b.x) < 5.0 && extent(a.y, m.y, b.y) < 5.0 {
        return Some(Vec2::new((a.x + m.x + b.x) / 3.0, (a.y + m.y + b.y) / 3.0));
    }
    let same = |p: Vec2, q: Vec2| (p - q).dot(p - q) < 4.0;
    let between = |p: Vec2, q: Vec2| Some(Vec2::new((p.x + q.x) / 2.0, (p.y + q.y) / 2.0));
    if same(a, m) || same(m, b) {
        return between(a, b);
    }
    if same(a, b) { between(a, m) } else { None }
}

fn snapped_center(c: Vec2, points: [Vec2; 3]) -> Vec2 {
    if c.x.abs() >= 2f64.powi(53) || c.y.abs() >= 2f64.powi(53) {
        return c;
    }
    let fits = |c: &Vec2| {
        let r = points.map(|p| (*c - p).length());
        r[0].max(r[1]).max(r[2]) - r[0].min(r[1]).min(r[2]) <= 1.0
    };
    let on_grid = |grid: f64| {
        let snap = |v: f64| (v / grid + 0.5).floor() * grid;
        Vec2::new(snap(c.x), snap(c.y))
    };
    [100.0, 10.0].map(on_grid).into_iter().find(fits).unwrap_or(c)
}

/// The rounded rectangle KiCad draws, from its top left corner.
pub fn round_rect(corner: Pt, size: Pt, radius: Nm, max_error: Nm) -> Ring {
    let (w, h) = (size.x, size.y);
    let radius = radius.min(w.min(h) / 2).max(0);
    if radius == 0 {
        return [pt(0, 0), pt(w, 0), pt(w, h), pt(0, h)].map(|p| corner + p).to_vec();
    }
    let max_error = max_error / 5;
    let (left, top, right, bottom) = (radius, radius, w - radius, h - radius);
    let mut out = Ring::new();
    let mut last = None;
    let mut turn = |x: Nm, y: Nm, from: Pt, by: f64| {
        let center = corner + pt(x, y);
        let start = center + from;
        let at = |a: f64| (turned(start.vec() - center.vec(), a) + center.vec()).round();
        let arc = Arc { start, mid: at(-by / 2.0), end: at(-by) };
        let points = arc_points(&arc, 0, max_error);
        last = (points.len() > 2).then_some(start);
        points.into_iter().for_each(|p| out.add(p));
    };
    let r = radius;
    match (right > left, bottom > top) {
        (false, false) => turn(left, top, pt(-r, 0), 360.0),
        (true, true) => {
            turn(right, top, pt(0, -r), 90.0);
            turn(right, bottom, pt(r, 0), 90.0);
            turn(left, bottom, pt(0, r), 90.0);
            turn(left, top, pt(-r, 0), 90.0);
        }
        (true, false) => {
            turn(right, top, pt(0, -r), 180.0);
            turn(left, top, pt(0, r), 180.0);
        }
        (false, true) => {
            turn(left, top, pt(-r, 0), 180.0);
            turn(left, bottom, pt(r, 0), 180.0);
        }
    }
    out.close();
    // KiCad starts where the last arc does.
    let start = if right > left { last.unwrap_or(corner + pt(r, 0)) } else { corner + pt(0, r) };
    let start = out.iter().position(|&p| p == start).unwrap_or(0);
    out.rotate_left(start);
    out
}
