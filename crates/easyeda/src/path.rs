//! Lines, curves and areas, written as the paths of web pages.

use crate::record::Origin;
use ecad_geom::{Angle, Arc, Chain, Geometry, Nm, Pt, Vec2};
use ecad_poly::{PolySet, Polygon};
use std::f64::consts::TAU;

/// How far the corners of what stands for a curve may be from it.
const ERROR: Nm = 5_000;

/// How much two radii may differ in a circle.
const ROUND: f64 = 1e-3;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Line(Vec2, Vec2),
    /// Start, a place on the way, and end.
    Arc(Vec2, Vec2, Vec2),
    Curve([Vec2; 4]),
}

/// A line that goes on without a gap.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Run {
    pub start: Vec2,
    pub steps: Vec<Step>,
    pub closed: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Path {
    pub runs: Vec<Run>,
}

fn vec(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

/// The letters and numbers of a path.
struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        while self.text.get(self.at).is_some_and(|b| b.is_ascii_whitespace() || *b == b',') {
            self.at += 1;
        }
    }

    fn letter(&mut self) -> Option<u8> {
        self.skip();
        let b = *self.text.get(self.at).filter(|b| b.is_ascii_alphabetic())?;
        self.at += 1;
        Some(b)
    }

    fn number(&mut self) -> Option<f64> {
        self.skip();
        let (start, mut end) = (self.at, self.at);
        let (mut dot, mut power) = (false, false);
        while let Some(b) = self.text.get(end) {
            let first = end == start || matches!(self.text[end - 1], b'e' | b'E');
            match b {
                b'0'..=b'9' => {}
                b'+' | b'-' if first => {}
                b'.' if !dot && !power => dot = true,
                b'e' | b'E' if !power && end > start => power = true,
                _ => break,
            }
            end += 1;
        }
        let value = std::str::from_utf8(&self.text[start..end]).ok()?.parse().ok();
        self.at = if value.is_some() { end } else { self.at };
        value.filter(|v: &f64| v.is_finite())
    }

    /// The two marks of an arc, which can stand without a space before the next number.
    fn mark(&mut self) -> Option<bool> {
        self.skip();
        let b = *self.text.get(self.at).filter(|b| matches!(b, b'0' | b'1'))?;
        self.at += 1;
        Some(b == b'1')
    }

    fn point(&mut self, from: Vec2) -> Option<Vec2> {
        Some(vec(self.number()? + from.x, self.number()? + from.y))
    }
}

impl Path {
    /// Reads a path. Points without letters are joined by lines. What can't be read ends it.
    pub fn read(text: &str) -> Path {
        let mut r = Reader { text: text.as_bytes(), at: 0 };
        let mut path = Path::default();
        let mut run = Run::default();
        let mut at = Vec2::default();
        let mut command = b'M';
        // The last point that bent a curve, for those that go on smoothly.
        let mut bend: Option<Vec2> = None;
        loop {
            let new = r.letter();
            command = match (new, command) {
                (Some(c), _) => c,
                // More points after the first are the ends of lines.
                (None, b'M') if !run.steps.is_empty() || r.at > 0 => b'L',
                (None, b'm') => b'l',
                (None, c) => c,
            };
            let from = if command.is_ascii_lowercase() { at } else { Vec2::default() };
            let start = at;
            let step = match command.to_ascii_uppercase() {
                b'M' => {
                    let Some(p) = r.point(from) else { break };
                    path.finish(&mut run, p);
                    at = p;
                    bend = None;
                    continue;
                }
                b'L' => r.point(from).map(|p| Step::Line(start, p)),
                b'H' => r.number().map(|x| Step::Line(start, vec(x + from.x, start.y))),
                b'V' => r.number().map(|y| Step::Line(start, vec(start.x, y + from.y))),
                b'C' => (|| {
                    let (a, b, c) = (r.point(from)?, r.point(from)?, r.point(from)?);
                    Some(Step::Curve([start, a, b, c]))
                })(),
                b'S' => (|| {
                    let a = bend.map_or(start, |b| start.scaled(2.0) - b);
                    Some(Step::Curve([start, a, r.point(from)?, r.point(from)?]))
                })(),
                b'Q' => (|| {
                    let (a, end) = (r.point(from)?, r.point(from)?);
                    let near = |p: Vec2| p + (a - p).scaled(2.0 / 3.0);
                    Some(Step::Curve([start, near(start), near(end), end]))
                })(),
                b'A' => (|| {
                    let (rx, ry, turn) = (r.number()?, r.number()?, r.number()?);
                    let (large, clockwise) = (r.mark()?, r.mark()?);
                    let end = r.point(from)?;
                    run.arc(start, vec(rx, ry), turn, large, clockwise, end);
                    Some(Step::Line(end, end))
                })(),
                b'Z' if new.is_some() => {
                    run.closed = true;
                    at = run.start;
                    let p = at;
                    path.finish(&mut run, p);
                    continue;
                }
                _ => None,
            };
            let Some(step) = step else { break };
            let end = match step {
                Step::Line(_, b) | Step::Arc(_, _, b) | Step::Curve([_, _, _, b]) => b,
            };
            bend = match step {
                Step::Curve([_, _, b, _]) => Some(b),
                _ => None,
            };
            if !matches!(step, Step::Line(a, b) if a == b) {
                run.steps.push(step);
            }
            at = end;
        }
        path.finish(&mut run, at);
        path
    }

    /// Points in pairs that are joined by lines.
    pub fn points(text: &str) -> Vec<Vec2> {
        let mut r = Reader { text: text.as_bytes(), at: 0 };
        std::iter::from_fn(|| r.point(Vec2::default())).collect()
    }

    fn finish(&mut self, run: &mut Run, next: Vec2) {
        let new = Run { start: next, ..Run::default() };
        let old = std::mem::replace(run, new);
        if !old.steps.is_empty() {
            self.runs.push(old);
        }
    }

    /// The lines and curves one by one.
    pub fn lines(&self, origin: Origin) -> Vec<Geometry> {
        let place = |v: Vec2| origin.place(v.x, v.y);
        let mut out = Vec::new();
        for run in &self.runs {
            out.extend(run.steps.iter().map(|s| match *s {
                Step::Line(a, b) => Geometry::Line(place(a), place(b)),
                Step::Arc(a, m, b) => {
                    Geometry::Arc(Arc { start: place(a), mid: place(m), end: place(b) })
                }
                Step::Curve(p) => Geometry::Bezier(p.map(place)),
            }));
            let end = run.end();
            if run.closed && place(end) != place(run.start) {
                out.push(Geometry::Line(place(end), place(run.start)));
            }
        }
        out.retain(|g| !matches!(g, Geometry::Line(a, b) if a == b));
        out
    }

    /// Every run as the outline of an area.
    pub fn outlines(&self, origin: Origin) -> Vec<Chain> {
        let chains = self.runs.iter().map(|r| r.outline(origin));
        chains.filter(|c| c.points().len() > 2).collect()
    }

    /// The area inside. What lies in an area that is inside of another one is a hole.
    pub fn area(&self, origin: Origin) -> PolySet {
        area(self.outlines(origin).iter().map(|c| c.flat(f64::from(ERROR))))
    }
}

/// The area inside of rings, where every other one is a hole.
pub fn area(rings: impl IntoIterator<Item = Vec<Pt>>) -> PolySet {
    let mut all = PolySet::new();
    for ring in rings {
        let mut one = PolySet { polygons: vec![Polygon::new(ring)] };
        one.simplify();
        if all.is_empty() {
            all = one;
        } else {
            all.xor(&one);
        }
    }
    all
}

impl Run {
    fn end(&self) -> Vec2 {
        match self.steps.last() {
            Some(Step::Line(_, b) | Step::Arc(_, _, b) | Step::Curve([_, _, _, b])) => *b,
            None => self.start,
        }
    }

    fn outline(&self, origin: Origin) -> Chain {
        let place = |v: Vec2| origin.place(v.x, v.y);
        let mut chain = Chain::default();
        let push = |chain: &mut Chain, p: Pt| {
            if chain.points().last() != Some(&p) {
                chain.push(p);
            }
        };
        for s in &self.steps {
            match *s {
                Step::Line(a, b) => [a, b].into_iter().for_each(|p| push(&mut chain, place(p))),
                Step::Arc(a, m, b) => {
                    let arc = Arc { start: place(a), mid: place(m), end: place(b) };
                    if ecad_poly::arc_is_straight(&arc) {
                        [arc.start, arc.end].into_iter().for_each(|p| push(&mut chain, p));
                    } else {
                        chain.push_arc(arc);
                    }
                }
                Step::Curve(p) => {
                    let p = p.map(|p| place(p).vec());
                    ecad_poly::bezier(p, ERROR).iter().for_each(|p| push(&mut chain, p.round()));
                }
            }
        }
        if chain.arc_count() == 0 && chain.points().last() == chain.points().first() {
            let mut points = chain.points().to_vec();
            points.pop();
            chain = Chain::from_points(points);
        }
        chain
    }

    /// Adds an arc of an ellipse as paths have it.
    fn arc(&mut self, a: Vec2, r: Vec2, turn: f64, large: bool, clockwise: bool, b: Vec2) {
        let (mut rx, mut ry) = (r.x.abs(), r.y.abs());
        if a == b {
            return;
        }
        if rx < 1e-9 || ry < 1e-9 {
            self.steps.push(Step::Line(a, b));
            return;
        }
        let half = (a - b).scaled(0.5);
        let middle = (a + b).scaled(0.5);
        // Angles run clockwise in paths.
        let half = half.rotated(Angle(turn));
        let need = (half.x / rx).powi(2) + (half.y / ry).powi(2);
        if need > 1.0 {
            rx *= need.sqrt();
            ry *= need.sqrt();
        }
        let (xx, yy) = ((rx * half.y).powi(2), (ry * half.x).powi(2));
        let k = (((rx * ry).powi(2) - xx - yy) / (xx + yy)).max(0.0).sqrt();
        let k = if large == clockwise { -k } else { k };
        let center = vec(k * rx * half.y / ry, -k * ry * half.x / rx);
        let angle = |p: Vec2| ((p.y - center.y) / ry).atan2((p.x - center.x) / rx);
        let from = angle(half);
        let mut sweep = angle(half.scaled(-1.0)) - from;
        if clockwise && sweep < 0.0 {
            sweep += TAU;
        } else if !clockwise && sweep > 0.0 {
            sweep -= TAU;
        }
        let at = |t: f64| {
            let p = vec(center.x + rx * t.cos(), center.y + ry * t.sin());
            p.rotated(Angle(-turn)) + middle
        };
        if (rx - ry).abs() <= ROUND * rx.max(ry) {
            self.steps.push(Step::Arc(a, at(from + sweep / 2.0), b));
            return;
        }
        let count = ((sweep.abs() / TAU * 72.0).ceil() as usize).max(2);
        let mut last = a;
        for i in 1..=count {
            let next = if i == count { b } else { at(from + sweep * i as f64 / count as f64) };
            self.steps.push(Step::Line(last, next));
            last = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    const ZERO: Origin = Origin { x: 0.0, y: 0.0 };

    #[test]
    fn lines_and_points() {
        let p = Path::read("M 0 0 L 1 0 1 1 L0,1 Z M 5 5 l 1 0 v1h-1z");
        assert_eq!((p.runs.len(), p.runs[0].steps.len(), p.runs[1].steps.len()), (2, 3, 3));
        assert_eq!(p.lines(ZERO).len(), 8);
        assert_eq!(Path::read("349 247 492 261 457 314").runs[0].steps.len(), 2);
        assert_eq!(Path::points("1 2,3 4 5"), [vec(1.0, 2.0), vec(3.0, 4.0)]);
        assert_eq!(
            Path::read("M.5.5L1e1-2").runs[0].steps,
            [Step::Line(vec(0.5, 0.5), vec(10.0, -2.0))]
        );
        assert!(Path::read("").runs.is_empty() && Path::read("~x").runs.is_empty());
    }

    #[test]
    fn arcs() {
        // Down is a larger y, and the last mark means clockwise as one sees it.
        let one = |s: &str| match Path::read(s).lines(ZERO)[..] {
            [Geometry::Arc(a)] => a,
            ref other => panic!("{other:?}"),
        };
        let a = one("M 1 0 A 1 1 0 0 1 0 1");
        assert!(a.mid.distance(pt(179_605, 179_605)) < 3.0, "{a:?}");
        let a = one("M 1 0 A 1 1 0 1 0 0 1");
        assert!(a.mid.distance(pt(-179_605, -179_605)) < 3.0, "{a:?}");
        // Too small a radius grows.
        let a = one("M10 0A1 1 0 0112 0");
        assert!(a.mid.distance(pt(11 * 254_000, -254_000)) < 3.0, "{a:?}");
        assert!(Path::read("M 0 0 A 2 1 0 0 1 4 0").lines(ZERO).len() > 30);
    }

    #[test]
    fn areas_with_holes() {
        let p = Path::read("M 0 0 L 10 0 L 10 10 L 0 10 Z M 2 2 L 4 2 L 4 4 L 2 4 Z");
        let a = p.area(ZERO);
        assert_eq!((a.polygons.len(), a.polygons[0].holes.len()), (1, 1));
        assert!((a.area() / 254_000f64.powi(2) - 96.0).abs() < 1e-6);
    }
}
