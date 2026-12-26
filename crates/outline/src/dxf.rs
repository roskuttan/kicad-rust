//! Reads the lines of a DXF drawing, as programs for cases and machines write them. A file is a
//! list of pairs: a number that says what follows, and a value. It can be text or binary.
//!
//! What is no line is left out: words, dimensions, hatches, and layers that are switched off.

use ecad_geom::Vec2;
use std::collections::HashMap;
use std::f64::consts::TAU;

/// Blocks may hold others this deep.
const DEEP: u32 = 16;
/// A drawing with more lines than this is no outline.
const MOST: usize = 200_000;
/// Curves other than arcs become this many pieces, for each part of them.
const PIECES: usize = 64;

/// A line in the units of the drawing, with y upwards.
#[derive(Clone, PartialEq, Debug)]
pub enum Stroke {
    Line(Vec2, Vec2),
    /// Around a centre with a radius, from an angle over another one. Both are in radians, and
    /// counterclockwise is positive.
    Arc(Vec2, f64, f64, f64),
    Circle(Vec2, f64),
    /// Points on a curve that is neither.
    Curve(Vec<Vec2>),
}

#[derive(Clone, Default, Debug)]
pub struct Lines {
    pub strokes: Vec<(Stroke, String)>,
    /// Millimetres for one unit, if the drawing says so.
    pub unit: Option<f64>,
    /// Whether it says that it is metric.
    pub is_metric: Option<bool>,
}

type Pair<'a> = (i32, &'a [u8]);

/// One entity, or a part of one.
#[derive(Default)]
struct Entity<'a> {
    name: &'a [u8],
    pairs: Vec<Pair<'a>>,
    /// Corners of a polyline.
    parts: Vec<Entity<'a>>,
}

#[derive(Default)]
struct Block<'a> {
    base: Vec2,
    entities: Vec<Entity<'a>>,
}

/// Turns, stretches and moves.
#[derive(Clone, Copy)]
struct Place {
    x: Vec2,
    y: Vec2,
    at: Vec2,
}

const HERE: Place = Place { x: Vec2 { x: 1.0, y: 0.0 }, y: Vec2 { x: 0.0, y: 1.0 }, at: Vec2 { x: 0.0, y: 0.0 } };

impl Place {
    fn way(&self, v: Vec2) -> Vec2 {
        self.x.scaled(v.x) + self.y.scaled(v.y)
    }

    fn apply(&self, p: Vec2) -> Vec2 {
        self.way(p) + self.at
    }

    fn then(&self, inner: &Place) -> Place {
        Place { x: self.way(inner.x), y: self.way(inner.y), at: self.apply(inner.at) }
    }

    /// How much larger all becomes, if that is the same in all directions. Negative if mirrored.
    fn scale(&self) -> Option<f64> {
        let (a, b) = (self.x.length(), self.y.length());
        let is_even = (a - b).abs() <= 1e-6 * a.max(b);
        let is_square = self.x.dot(self.y).abs() <= 1e-6 * a * b;
        (is_even && is_square).then(|| a * self.x.cross(self.y).signum())
    }

    fn put(&self, s: Stroke) -> Stroke {
        match (s, self.scale()) {
            (Stroke::Line(a, b), _) => Stroke::Line(self.apply(a), self.apply(b)),
            (Stroke::Curve(all), _) => {
                Stroke::Curve(all.into_iter().map(|p| self.apply(p)).collect())
            }
            (Stroke::Circle(c, r), Some(k)) => Stroke::Circle(self.apply(c), r * k.abs()),
            (Stroke::Arc(c, r, from, over), Some(k)) => {
                let turn = self.x.y.atan2(self.x.x);
                Stroke::Arc(self.apply(c), r * k.abs(), turn + from * k.signum(), over * k.signum())
            }
            (Stroke::Circle(c, r), None) => {
                self.put(Stroke::Curve(around(c, Vec2::new(r, 0.0), Vec2::new(0.0, r), 0.0, TAU)))
            }
            (Stroke::Arc(c, r, from, over), None) => {
                self.put(Stroke::Curve(around(c, Vec2::new(r, 0.0), Vec2::new(0.0, r), from, over)))
            }
        }
    }
}

/// Points on an ellipse with these half axes.
fn around(c: Vec2, x: Vec2, y: Vec2, from: f64, over: f64) -> Vec<Vec2> {
    let count = ((over.abs() / TAU * 4.0 * PIECES as f64).ceil() as usize).max(4);
    let at = |i: usize| {
        let a = from + over * i as f64 / count as f64;
        c + x.scaled(a.cos()) + y.scaled(a.sin())
    };
    (0..=count).map(at).collect()
}

fn number(v: &[u8]) -> Option<f64> {
    let v: f64 = std::str::from_utf8(v).ok()?.trim().parse().ok()?;
    v.is_finite().then_some(v)
}

/// Pairs of a text file. Whatever ends a line is fine.
fn text(bytes: &[u8]) -> Vec<Pair<'_>> {
    let mut lines = bytes.split(|b| *b == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let mut pairs = Vec::new();
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        let code = std::str::from_utf8(code).ok().and_then(|c| c.trim().parse().ok());
        let Some(code) = code else { break };
        pairs.push((code, value.trim_ascii()));
    }
    pairs
}

const BINARY: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";

/// A binary file as a text file.
fn as_text(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut rest = bytes.strip_prefix(BINARY)?;
    // Old ones have one byte for the number: then the first name follows at once.
    let is_old = rest.get(1).is_some_and(|b| *b != 0);
    let mut out = Vec::new();
    fn take<'a>(rest: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, b) = rest.split_at_checked(n)?;
        *rest = b;
        Some(a)
    }
    while !rest.is_empty() {
        let code = if is_old {
            match take(&mut rest, 1)?[0] {
                255 => i16::from_le_bytes(take(&mut rest, 2)?.try_into().ok()?),
                code => i16::from(code),
            }
        } else {
            i16::from_le_bytes(take(&mut rest, 2)?.try_into().ok()?)
        };
        let value = match code {
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
                f64::from_le_bytes(take(&mut rest, 8)?.try_into().ok()?).to_string()
            }
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                i16::from_le_bytes(take(&mut rest, 2)?.try_into().ok()?).to_string()
            }
            90..=99 | 420..=429 | 440..=459 | 1071 => {
                i32::from_le_bytes(take(&mut rest, 4)?.try_into().ok()?).to_string()
            }
            160..=169 => i64::from_le_bytes(take(&mut rest, 8)?.try_into().ok()?).to_string(),
            290..=299 => take(&mut rest, 1)?[0].to_string(),
            310..=319 | 1004 => {
                let n = usize::from(take(&mut rest, 1)?[0]);
                take(&mut rest, n)?;
                String::new()
            }
            _ => {
                let end = rest.iter().position(|b| *b == 0)?;
                let word = String::from_utf8_lossy(take(&mut rest, end)?).into_owned();
                take(&mut rest, 1)?;
                word.replace(['\r', '\n'], " ")
            }
        };
        out.extend(format!("{code}\n{value}\n").bytes());
    }
    Some(out)
}

impl<'a> Entity<'a> {
    fn word(&self, code: i32) -> Option<&'a [u8]> {
        self.pairs.iter().find(|p| p.0 == code).map(|p| p.1)
    }

    fn get(&self, code: i32) -> Option<f64> {
        self.word(code).and_then(number)
    }

    fn or(&self, code: i32, usual: f64) -> f64 {
        self.get(code).unwrap_or(usual)
    }

    fn flags(&self, code: i32) -> i64 {
        self.or(code, 0.0) as i64
    }

    fn point(&self, code: i32) -> Option<Vec2> {
        Some(Vec2::new(self.get(code)?, self.get(code + 10)?))
    }

    /// Values that come several times.
    fn all(&self, code: i32) -> Vec<f64> {
        self.pairs.iter().filter(|p| p.0 == code).filter_map(|p| number(p.1)).collect()
    }

    fn points(&self, code: i32) -> Vec<Vec2> {
        let (x, y) = (self.all(code), self.all(code + 10));
        x.into_iter().zip(y).map(|(x, y)| Vec2::new(x, y)).collect()
    }

    /// Shapes that lie in a plane seen from below are mirrored.
    fn is_from_below(&self) -> bool {
        self.or(230, 1.0) < 0.0
    }
}

/// Splits a section into what begins with a 0.
fn entities<'a>(pairs: &[Pair<'a>]) -> Vec<Entity<'a>> {
    let mut all: Vec<Entity> = Vec::new();
    let mut is_open = false;
    for &(code, value) in pairs {
        if code != 0 {
            let Some(e) = all.last_mut() else { continue };
            // What follows a corner is about that corner.
            match e.parts.last_mut().filter(|_| is_open) {
                Some(corner) => corner.pairs.push((code, value)),
                None => e.pairs.push((code, value)),
            }
            continue;
        }
        let new = Entity { name: value, ..Entity::default() };
        match (value, all.last_mut()) {
            (b"VERTEX", Some(e)) if is_open => e.parts.push(new),
            (b"SEQEND", _) => {
                is_open = false;
                all.push(new);
            }
            _ => {
                is_open = value == b"POLYLINE";
                all.push(new);
            }
        }
    }
    all
}

/// A piece of a polyline. The bulge is the tangent of a quarter of its angle.
fn bulged(a: Vec2, b: Vec2, bulge: f64) -> Stroke {
    let chord = b - a;
    let length = chord.length();
    if bulge.abs() < 1e-9 || length < 1e-12 {
        return Stroke::Line(a, b);
    }
    let over = 4.0 * bulge.atan();
    let radius = length * (1.0 + bulge * bulge) / (4.0 * bulge.abs());
    // From the middle of the chord, to its left.
    let away = length * (1.0 - bulge * bulge) / (4.0 * bulge);
    let left = Vec2::new(-chord.y, chord.x).scaled(1.0 / length);
    let center = (a + b).scaled(0.5) + left.scaled(away);
    let from = a - center;
    Stroke::Arc(center, radius, from.y.atan2(from.x), over)
}

fn polyline(corners: &[(Vec2, f64)], is_closed: bool) -> Vec<Stroke> {
    let count = if is_closed { corners.len() } else { corners.len().saturating_sub(1) };
    let piece = |i: usize| {
        let ((a, bulge), (b, _)) = (corners[i], corners[(i + 1) % corners.len()]);
        (a != b).then(|| bulged(a, b, bulge))
    };
    (0..count).filter_map(piece).collect()
}

/// A corner with its bulge belongs to the values up to the next corner.
fn light_corners(e: &Entity) -> Vec<(Vec2, f64)> {
    let mut corners: Vec<(Vec2, f64)> = Vec::new();
    for &(code, value) in &e.pairs {
        let Some(v) = number(value) else { continue };
        match (code, corners.last_mut()) {
            (10, _) => corners.push((Vec2::new(v, 0.0), 0.0)),
            (20, Some(c)) => c.0.y = v,
            (42, Some(c)) => c.1 = v,
            _ => {}
        }
    }
    corners
}

/// Points on a curve with control points and knots, by de Boor's way.
fn spline(e: &Entity) -> Vec<Vec2> {
    let degree = e.or(71, 3.0) as usize;
    let (knots, control) = (e.all(40), e.points(10));
    let weights = e.all(41);
    let n = control.len();
    if n <= degree || knots.len() < n + degree + 1 || degree == 0 || degree > 25 {
        // Only points that it goes through.
        let through = e.points(11);
        return if through.len() > 1 { smooth(&through) } else { control };
    }
    let weight = |i: usize| weights.get(i).copied().filter(|w| *w > 0.0).unwrap_or(1.0);
    let at = |span: usize, u: f64| {
        let mut d: Vec<[f64; 3]> = (0..=degree)
            .map(|j| {
                let (p, w) = (control[span - degree + j], weight(span - degree + j));
                [p.x * w, p.y * w, w]
            })
            .collect();
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let (low, high) = (knots[span - degree + j], knots[span + 1 + j - r]);
                let a = if high > low { (u - low) / (high - low) } else { 0.0 };
                for k in 0..3 {
                    d[j][k] = (1.0 - a) * d[j - 1][k] + a * d[j][k];
                }
            }
        }
        let [x, y, w] = d[degree];
        Vec2::new(x / w, y / w)
    };
    let mut points = Vec::new();
    for span in degree..n {
        let (from, to) = (knots[span], knots[span + 1]);
        if to <= from {
            continue;
        }
        let steps = if degree == 1 { 1 } else { PIECES };
        let first = usize::from(!points.is_empty());
        points.extend((first..=steps).map(|i| at(span, from + (to - from) * i as f64 / steps as f64)));
    }
    points
}

/// A smooth curve through points.
fn smooth(p: &[Vec2]) -> Vec<Vec2> {
    let n = p.len();
    let is_closed = n > 3 && (p[0] - p[n - 1]).length() < 1e-9;
    let slope = |i: usize| {
        let (before, after) = match (i, is_closed) {
            (0, true) => (p[n - 2], p[1]),
            (i, true) if i == n - 1 => (p[n - 2], p[1]),
            _ => (p[i.saturating_sub(1)], p[(i + 1).min(n - 1)]),
        };
        let span = if !is_closed && (i == 0 || i == n - 1) { 1.0 } else { 0.5 };
        (after - before).scaled(span)
    };
    let mut points = vec![p[0]];
    for i in 0..n - 1 {
        let (a, b, da, db) = (p[i], p[i + 1], slope(i), slope(i + 1));
        points.extend((1..=PIECES).map(|k| {
            let t = k as f64 / PIECES as f64;
            let (t2, t3) = (t * t, t * t * t);
            a.scaled(2.0 * t3 - 3.0 * t2 + 1.0)
                + da.scaled(t3 - 2.0 * t2 + t)
                + b.scaled(3.0 * t2 - 2.0 * t3)
                + db.scaled(t3 - t2)
        }));
    }
    points
}

struct Reader<'a> {
    blocks: HashMap<&'a [u8], Block<'a>>,
    hidden: Vec<&'a [u8]>,
    out: Vec<(Stroke, String)>,
}

impl<'a> Reader<'a> {
    fn draw(&mut self, all: &[Entity<'a>], place: Place, layer: Option<&'a [u8]>, deep: u32) {
        for e in all {
            // On paper, or not to be seen.
            if e.flags(67) == 1 || e.flags(60) == 1 || self.out.len() > MOST {
                continue;
            }
            let own = e.word(8).unwrap_or(b"0");
            // Layer 0 in a block is that of the block.
            let on = if own == b"0" { layer.unwrap_or(own) } else { own };
            if self.hidden.iter().any(|h| h.eq_ignore_ascii_case(on)) {
                continue;
            }
            let mirror = Place { x: Vec2::new(-1.0, 0.0), ..HERE };
            let below = if e.is_from_below() { place.then(&mirror) } else { place };
            let strokes = match e.name {
                b"INSERT" => {
                    self.insert(e, below, on, deep);
                    continue;
                }
                // These two say where they are without the plane that they lie in.
                b"LINE" => match (e.point(10), e.point(11)) {
                    (Some(a), Some(b)) => vec![place.put(Stroke::Line(a, b))],
                    _ => continue,
                },
                b"SPLINE" => vec![place.put(Stroke::Curve(spline(e)))],
                b"ELLIPSE" => {
                    let (Some(c), Some(x)) = (e.point(10), e.point(11)) else { continue };
                    let up = if e.is_from_below() { -1.0 } else { 1.0 };
                    let y = Vec2::new(-x.y, x.x).scaled(e.or(40, 1.0) * up);
                    let (from, to) = (e.or(41, 0.0), e.or(42, TAU));
                    let over = if to > from { to - from } else { to - from + TAU };
                    vec![place.put(Stroke::Curve(around(c, x, y, from, over.min(TAU))))]
                }
                b"CIRCLE" => match (e.point(10), e.get(40)) {
                    (Some(c), Some(r)) if r > 0.0 => vec![below.put(Stroke::Circle(c, r))],
                    _ => continue,
                },
                b"ARC" => match (e.point(10), e.get(40)) {
                    (Some(c), Some(r)) if r > 0.0 => {
                        let (from, to) = (e.or(50, 0.0).to_radians(), e.or(51, 360.0).to_radians());
                        let over = (to - from).rem_euclid(TAU);
                        let over = if over < 1e-9 { TAU } else { over };
                        vec![below.put(Stroke::Arc(c, r, from, over))]
                    }
                    _ => continue,
                },
                b"LWPOLYLINE" => {
                    let all = polyline(&light_corners(e), e.flags(70) & 1 != 0);
                    all.into_iter().map(|s| below.put(s)).collect()
                }
                // Not nets in space.
                b"POLYLINE" if e.flags(70) & (16 | 64) == 0 => {
                    // Without the points that only pull on a curve.
                    let parts = e.parts.iter().filter(|v| v.flags(70) & 16 == 0);
                    let corner = |v: &Entity| Some((v.point(10)?, v.or(42, 0.0)));
                    let corners: Vec<_> = parts.filter_map(corner).collect();
                    let all = polyline(&corners, e.flags(70) & 1 != 0);
                    all.into_iter().map(|s| below.put(s)).collect()
                }
                _ => continue,
            };
            let name = String::from_utf8_lossy(on).into_owned();
            self.out.extend(strokes.into_iter().map(|s| (s, name.clone())));
        }
    }

    fn insert(&mut self, e: &Entity<'a>, place: Place, layer: &'a [u8], deep: u32) {
        let Some(name) = e.word(2).filter(|_| deep < DEEP) else { return };
        // Taken out meanwhile, so that a block in itself ends.
        let Some(block) = self.blocks.remove(name) else { return };
        let (sin, cos) = e.or(50, 0.0).to_radians().sin_cos();
        let turned = Place { x: Vec2::new(cos, sin), y: Vec2::new(-sin, cos), at: Vec2::default() };
        let size = |code| Some(e.or(code, 1.0)).filter(|v| *v != 0.0).unwrap_or(1.0);
        let (sx, sy) = (size(41), size(42));
        let at = e.point(10).unwrap_or_default();
        let many = |code| (e.or(code, 1.0) as usize).clamp(1, 1000);
        for column in 0..many(70) {
            for row in 0..many(71) {
                let step = Vec2::new(column as f64 * e.or(44, 0.0), row as f64 * e.or(45, 0.0));
                let sized = Place {
                    x: turned.x.scaled(sx),
                    y: turned.y.scaled(sy),
                    at: at + turned.way(step),
                };
                let back = Place { at: block.base.scaled(-1.0), ..HERE };
                self.draw(&block.entities, place.then(&sized).then(&back), Some(layer), deep + 1);
            }
        }
        self.blocks.insert(name, block);
    }
}

fn unit(code: i64) -> Option<f64> {
    Some(match code {
        1 => 25.4,
        2 => 304.8,
        4 => 1.0,
        5 => 10.0,
        6 => 1000.0,
        8 => 25.4e-6,
        9 => 0.0254,
        10 => 914.4,
        13 => 0.001,
        14 => 100.0,
        _ => return None,
    })
}

pub fn lines(bytes: &[u8]) -> Result<Lines, String> {
    let unpacked;
    let bytes = if bytes.starts_with(BINARY) {
        unpacked = as_text(bytes).ok_or("The drawing ends too early")?;
        &unpacked[..]
    } else {
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
    };
    let pairs = text(bytes);
    let mut out = Lines::default();
    let mut reader = Reader { blocks: HashMap::new(), hidden: Vec::new(), out: Vec::new() };
    let mut drawn = Vec::new();
    let mut has_section = false;
    let mut i = 0;
    while i + 1 < pairs.len() {
        if pairs[i] != (0, b"SECTION") {
            i += 1;
            continue;
        }
        has_section = true;
        let name = pairs[i + 1].1;
        let from = i + 2;
        let end = pairs[from..].iter().position(|p| *p == (0, b"ENDSEC"));
        let to = end.map_or(pairs.len(), |n| from + n);
        let inner = &pairs[from..to];
        i = to;
        match name {
            b"HEADER" => {
                let value = |name: &[u8]| {
                    let at = inner.iter().position(|p| p.0 == 9 && p.1 == name)?;
                    inner.get(at + 1).and_then(|p| number(p.1)).map(|v| v as i64)
                };
                out.unit = value(b"$INSUNITS").and_then(unit);
                out.is_metric = value(b"$MEASUREMENT").map(|v| v == 1);
            }
            b"TABLES" => {
                let layers = entities(inner).into_iter().filter(|e| e.name == b"LAYER");
                let is_hidden = |e: &Entity| e.or(62, 7.0) < 0.0 || e.flags(70) & 1 != 0;
                reader.hidden = layers.filter(is_hidden).filter_map(|e| e.word(2)).collect();
            }
            b"BLOCKS" => {
                let mut open: Option<(&[u8], Block)> = None;
                for e in entities(inner) {
                    match (e.name, &mut open) {
                        (b"BLOCK", _) => {
                            let base = e.point(10).unwrap_or_default();
                            open = Some((e.word(2).unwrap_or(b""), Block { base, ..Block::default() }));
                        }
                        (b"ENDBLK", _) => {
                            if let Some((name, block)) = open.take() {
                                reader.blocks.insert(name, block);
                            }
                        }
                        (_, Some((_, block))) => block.entities.push(e),
                        _ => {}
                    }
                }
            }
            b"ENTITIES" => drawn = entities(inner),
            _ => {}
        }
    }
    if !has_section {
        return Err("This is not a DXF drawing".into());
    }
    reader.draw(&drawn, HERE, None, 0);
    if reader.out.len() > MOST {
        return Err(format!("The drawing has more than {MOST} lines, which is no outline"));
    }
    out.strokes = reader.out;
    Ok(out)
}
