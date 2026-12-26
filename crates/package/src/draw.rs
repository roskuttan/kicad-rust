//! Writes footprint files, and draws what is around the pads.

use ecad_sexpr::{Doc, Style};
use std::fmt::Write;

/// Lines and distances of KiCad's own footprints, in millimetres.
const SILK: f64 = 0.12;
const FAB: f64 = 0.1;
const COURTYARD: f64 = 0.05;
const SILK_TO_PAD: f64 = 0.2 + SILK / 2.0;
const SILK_TO_BODY: f64 = 0.11;
/// Shorter lines of silkscreen are left out.
const SHORTEST: f64 = 0.2;

pub(crate) type Point = (f64, f64);

/// A rectangle by its middle and its size.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Area {
    pub at: Point,
    pub size: Point,
}

impl Area {
    pub(crate) fn centred(x: f64, y: f64) -> Area {
        Area { at: (0.0, 0.0), size: (x, y) }
    }

    fn low(&self) -> Point {
        (self.at.0 - self.size.0 / 2.0, self.at.1 - self.size.1 / 2.0)
    }

    fn high(&self) -> Point {
        (self.at.0 + self.size.0 / 2.0, self.at.1 + self.size.1 / 2.0)
    }

    fn grown(&self, by: f64) -> Area {
        Area { at: self.at, size: (self.size.0 + 2.0 * by, self.size.1 + 2.0 * by) }
    }

    fn around(all: impl IntoIterator<Item = Area>) -> Option<Area> {
        let join = |(l, h): (Point, Point), a: Area| {
            let (al, ah) = (a.low(), a.high());
            ((l.0.min(al.0), l.1.min(al.1)), (h.0.max(ah.0), h.1.max(ah.1)))
        };
        let mut all = all.into_iter();
        let first = all.next()?;
        let (l, h) = all.fold((first.low(), first.high()), join);
        Some(Area { at: ((l.0 + h.0) / 2.0, (l.1 + h.1) / 2.0), size: (h.0 - l.0, h.1 - l.1) })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Shape {
    Round,
    Rounded,
    Rect,
    /// A rectangle without its corner that is nearest to the middle of the part, cut this far along
    /// both sides.
    Cut(f64),
    /// A rectangle that is turned by 45°. The area is that of the rectangle before it was turned.
    Turned,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Pad {
    pub number: String,
    pub area: Area,
    pub shape: Shape,
    /// The diameter of the hole, for leads that go through the board.
    pub drill: Option<f64>,
    /// How solder paste is divided, for the large pad under a part.
    pub paste: Option<(u32, u32)>,
}

/// How much of a large pad gets solder paste. With more, the part swims.
const PASTE: f64 = 0.65;

pub(crate) struct Drawing<'a> {
    pub name: &'a str,
    pub description: &'a str,
    pub tags: &'a str,
    pub body: Area,
    pub pads: &'a [Pad],
    /// The free room around body and pads.
    pub room: f64,
    /// Whether it matters which way round the part is.
    pub has_first: bool,
}

/// Six digits are nanometres.
fn mm(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_owned() } else { text.to_owned() }
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace(['\n', '\r'], " "))
}

impl Drawing<'_> {
    pub fn write(&self) -> String {
        let is_through = self.pads.iter().any(|p| p.drill.is_some());
        let mut out = format!(
            "(footprint {} (version 20240108) (generator \"ecad\") (generator_version \"8.0\") \
             (layer \"F.Cu\") (descr {}) (tags {}) (attr {})",
            quoted(self.name),
            quoted(self.description),
            quoted(self.tags),
            if is_through { "through_hole" } else { "smd" },
        );
        let whole = Area::around(self.pads.iter().map(|p| p.area).chain([self.body]));
        let edge = whole.unwrap_or(self.body).grown(self.room);
        let text = |out: &mut String, what: &str, text: &str, y: f64, layer: &str, size: f64| {
            let _ = write!(
                out,
                "({what} {text} (at {} {} 0) (layer \"{layer}\") (effects (font (size {2} {2}) \
                 (thickness {3}))))",
                mm(edge.at.0),
                mm(y),
                mm(size),
                mm(size * 0.15),
            );
        };
        // Above the arrow too, which can stand out over the free room of small parts.
        let first = self.pads.first().filter(|_| self.has_first).map(|p| self.arrow(p));
        let tip = first.iter().flatten().map(|p| p.1 - SILK / 2.0).fold(edge.low().1, f64::min);
        text(&mut out, "property \"Reference\"", "\"REF**\"", tip - 0.7, "F.SilkS", 1.0);
        let name = quoted(self.name);
        text(&mut out, "property \"Value\"", &name, edge.high().1 + 0.7, "F.Fab", 1.0);
        // Small enough to be inside the body.
        let size = (self.body.size.0 / 4.0).min(self.body.size.1 * 0.6).clamp(0.25, 1.0);
        text(&mut out, "fp_text user", "\"${REFERENCE}\"", self.body.at.1, "F.Fab", size);

        self.courtyard(&mut out);
        self.fab(&mut out);
        self.silk(&mut out);
        for pad in self.pads {
            pad.write(&mut out);
        }
        out.push(')');
        // One layout for all files, and a proof that it can be read.
        let doc = Doc::parse(out).expect("brackets are in pairs");
        doc.write(Style::Normal)
    }

    /// The outline of the free room. It has steps, so that small parts can stand in the corners.
    fn courtyard(&self, out: &mut String) {
        // Rows at the sides and rows above and below each have their own box.
        let side = |p: &&Pad| {
            (p.area.at.0 - self.body.at.0).abs() * self.body.size.1
                >= (p.area.at.1 - self.body.at.1).abs() * self.body.size.0
        };
        let sides = Area::around(self.pads.iter().filter(side).map(|p| p.area));
        let ends = Area::around(self.pads.iter().filter(|p| !side(p)).map(|p| p.area));
        let all: Vec<Area> = [Some(self.body), sides, ends].into_iter().flatten().collect();
        let all: Vec<Area> = all.iter().map(|a| a.grown(self.room)).collect();
        for path in outline(&all) {
            for (i, a) in path.iter().enumerate() {
                line(out, *a, path[(i + 1) % path.len()], "F.CrtYd", COURTYARD);
            }
        }
    }

    fn fab(&self, out: &mut String) {
        let (l, h) = (self.body.low(), self.body.high());
        let cut = match self.has_first {
            true => (0.25 * self.body.size.0.min(self.body.size.1)).min(1.0),
            false => 0.0,
        };
        let mut path = vec![(l.0 + cut, l.1), (h.0, l.1), h, (l.0, h.1)];
        if cut > 0.0 {
            path.push((l.0, l.1 + cut));
        }
        for (i, a) in path.iter().enumerate() {
            line(out, *a, path[(i + 1) % path.len()], "F.Fab", FAB);
        }
    }

    fn silk(&self, out: &mut String) {
        let round = self.body.grown(SILK_TO_BODY);
        let (l, h) = (round.low(), round.high());
        let keep: Vec<Area> = self.pads.iter().map(|p| p.area.grown(SILK_TO_PAD)).collect();
        for (a, b) in [(l, (h.0, l.1)), ((h.0, l.1), h), (h, (l.0, h.1)), ((l.0, h.1), l)] {
            for (a, b) in outside(a, b, &keep) {
                line(out, a, b, "F.SilkS", SILK);
            }
        }
        if let Some(first) = self.pads.first().filter(|_| self.has_first) {
            let points = self.arrow(first);
            let points: String =
                points.iter().map(|p| format!("(xy {} {})", mm(p.0), mm(p.1))).collect();
            let _ = write!(
                out,
                "(fp_poly (pts {points}) (stroke (width {}) (type solid)) (fill solid) (layer \"F.SilkS\"))",
                mm(SILK),
            );
        }
    }

    /// Points at the first pad, from outside where the arrow can still be seen beside the part.
    fn arrow(&self, first: &Pad) -> [Point; 3] {
        let (long, half) = (0.33, 0.24);
        let clear = |a: Area| {
            let apart = |b: Area, by: f64| {
                let (al, ah, bl, bh) = (a.low(), a.high(), b.low(), b.high());
                al.0 >= bh.0 + by || bl.0 >= ah.0 + by || al.1 >= bh.1 + by || bl.1 >= ah.1 + by
            };
            self.pads.iter().all(|p| apart(p.area, 0.2 - 1e-6)) && apart(self.body, 0.1)
        };
        let (l, at) = (first.area.low(), first.area.at);
        let gap = SILK_TO_PAD;
        // From above, from the left, and beside the corner.
        let from_above =
            [(at.0, l.1 - gap), (at.0 - half, l.1 - gap - long), (at.0 + half, l.1 - gap - long)];
        let from_left =
            [(l.0 - gap, at.1), (l.0 - gap - long, at.1 - half), (l.0 - gap - long, at.1 + half)];
        let c = (l.0 - gap, l.1 - gap);
        let corner = [c, (c.0 - long, c.1), (c.0, c.1 - long)];
        let room = |t: &[Point; 3]| {
            let all = t.iter().map(|p| Area { at: *p, size: (SILK, SILK) });
            Area::around(all).is_some_and(clear)
        };
        [from_above, from_left].into_iter().find(room).unwrap_or(corner)
    }
}

fn line(out: &mut String, a: Point, b: Point, layer: &str, width: f64) {
    let _ = write!(
        out,
        "(fp_line (start {} {}) (end {} {}) (stroke (width {}) (type solid)) (layer \"{layer}\"))",
        mm(a.0),
        mm(a.1),
        mm(b.0),
        mm(b.1),
        mm(width),
    );
}

/// The pieces of a line along an axis that are in none of these areas.
fn outside(a: Point, b: Point, keep: &[Area]) -> Vec<(Point, Point)> {
    let flat = a.1 == b.1;
    let along = |p: Point| if flat { p.0 } else { p.1 };
    let across = |p: Point| if flat { p.1 } else { p.0 };
    let (from, to) = (along(a).min(along(b)), along(a).max(along(b)));
    let level = across(a);
    let mut cuts: Vec<(f64, f64)> = keep
        .iter()
        .filter(|k| across(k.low()) < level && level < across(k.high()))
        .map(|k| (along(k.low()), along(k.high())))
        .collect();
    cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut pieces = Vec::new();
    let mut at = from;
    for (low, high) in cuts.into_iter().chain([(to, to)]) {
        let end = low.min(to);
        if end - at >= SHORTEST {
            let point = |v| if flat { (v, level) } else { (level, v) };
            pieces.push((point(at), point(end)));
        }
        at = at.max(high);
    }
    pieces
}

/// The outline of areas that all touch each other, with corners on a grid of 0.01 mm outside of
/// them.
fn outline(all: &[Area]) -> Vec<Vec<Point>> {
    let out = |v: f64| (v * 100.0 - 1e-6).ceil() as i64;
    let boxes: Vec<[i64; 4]> = all
        .iter()
        .map(|a| [-out(-a.low().0), -out(-a.low().1), out(a.high().0), out(a.high().1)])
        .collect();
    let mut xs: Vec<i64> = boxes.iter().flat_map(|b| [b[0], b[2]]).collect();
    let mut ys: Vec<i64> = boxes.iter().flat_map(|b| [b[1], b[3]]).collect();
    for v in [&mut xs, &mut ys] {
        v.sort_unstable();
        v.dedup();
    }
    let full =
        |x: i64, y: i64| boxes.iter().any(|b| b[0] <= x && x < b[2] && b[1] <= y && y < b[3]);
    // The edges of all filled cells, with the inside on the right. Where two cells touch, there are
    // two that cancel.
    let mut edges: Vec<((i64, i64), (i64, i64))> = Vec::new();
    for (x, y) in xs.windows(2).flat_map(|x| ys.windows(2).map(move |y| (x, y))) {
        if !full(x[0], y[0]) {
            continue;
        }
        let c = [(x[0], y[0]), (x[1], y[0]), (x[1], y[1]), (x[0], y[1])];
        for i in 0..4 {
            let e = (c[i], c[(i + 1) % 4]);
            match edges.iter().position(|o| *o == (e.1, e.0)) {
                Some(other) => drop(edges.swap_remove(other)),
                None => edges.push(e),
            }
        }
    }
    let mut paths = Vec::new();
    while let Some((start, mut end)) = edges.pop() {
        let mut path = vec![start];
        while end != start {
            path.push(end);
            let Some(next) = edges.iter().position(|e| e.0 == end) else { break };
            end = edges.swap_remove(next).1;
        }
        // Without the points in the middle of a line.
        let n = path.len();
        let is_corner = |i: &usize| {
            let (a, b, c) = (path[(i + n - 1) % n], path[*i], path[(i + 1) % n]);
            !(a.0 == b.0 && b.0 == c.0 || a.1 == b.1 && b.1 == c.1)
        };
        let point = |i: usize| (path[i].0 as f64 / 100.0, path[i].1 as f64 / 100.0);
        paths.push((0..n).filter(is_corner).map(point).collect());
    }
    paths
}

impl Pad {
    fn write(&self, out: &mut String) {
        let (at, size) = (self.area.at, self.area.size);
        let kind = if self.drill.is_some() { "thru_hole" } else { "smd" };
        // Corners as KiCad has them: a quarter of the shorter side, but at most 0.25 mm.
        let ratio = (0.25 / size.0.min(size.1)).min(0.25);
        let turn = if self.shape == Shape::Turned { " 45" } else { "" };
        let shape = match self.shape {
            Shape::Round if size.0 == size.1 => "circle",
            Shape::Round => "oval",
            Shape::Rounded => "roundrect",
            Shape::Cut(_) => "custom",
            Shape::Rect | Shape::Turned => "rect",
        };
        let place = |at: Point, size: Point| {
            format!("(at {} {}{turn}) (size {} {})", mm(at.0), mm(at.1), mm(size.0), mm(size.1))
        };
        let number = quoted(&self.number);
        // KiCad adds this rectangle to a free shape, so it is one that lies inside.
        let anchor = match self.shape {
            Shape::Cut(by) if size.0 > size.1 => (size.0 - 2.0 * by, size.1),
            Shape::Cut(by) => (size.0, size.1 - 2.0 * by),
            _ => size,
        };
        let _ = write!(out, "(pad {number} {kind} {shape} {}", place(at, anchor));
        if let Some(drill) = self.drill {
            let _ = write!(out, "(drill {})", mm(drill));
        }
        out.push_str(match (self.drill, self.paste) {
            (Some(_), _) => "(layers \"*.Cu\" \"*.Mask\") (remove_unused_layers no)",
            (None, Some(_)) => "(property pad_prop_heatsink) (layers \"F.Cu\" \"F.Mask\")",
            (None, None) => "(layers \"F.Cu\" \"F.Mask\" \"F.Paste\")",
        });
        if self.shape == Shape::Rounded {
            let _ = write!(out, "(roundrect_rratio {})", mm(ratio));
        }
        if let Shape::Cut(by) = self.shape {
            // Towards the middle of the part.
            let (x, y) = (-at.0.signum() * size.0 / 2.0, -at.1.signum() * size.1 / 2.0);
            let (dx, dy) = (by * x.signum(), by * y.signum());
            let corners = [(x - dx, y), (x, y - dy), (x, -y), (-x, -y), (-x, y)];
            out.push_str("(options (clearance outline) (anchor rect)) (primitives (gr_poly (pts");
            for c in corners {
                let _ = write!(out, " (xy {} {})", mm(c.0), mm(c.1));
            }
            out.push_str(") (width 0) (fill yes)))");
        }
        out.push(')');
        let Some((nx, ny)) = self.paste.filter(|_| self.drill.is_none()) else { return };
        let cell = (size.0 / nx as f64, size.1 / ny as f64);
        let hole = (cell.0 * PASTE.sqrt(), cell.1 * PASTE.sqrt());
        let middle = |i: u32, n: u32, cell: f64| (i as f64 - (n - 1) as f64 / 2.0) * cell;
        for (x, y) in (0..ny).flat_map(|y| (0..nx).map(move |x| (x, y))) {
            let at = (at.0 + middle(x, nx, cell.0), at.1 + middle(y, ny, cell.1));
            let _ = write!(
                out,
                "(pad \"\" smd roundrect {} (layers \"F.Paste\") (roundrect_rratio {}))",
                place(at, hole),
                mm((0.25 / hole.0.min(hole.1)).min(0.25)),
            );
        }
    }
}
