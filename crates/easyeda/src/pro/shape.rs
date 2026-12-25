//! Lines and areas, which the files have as lists of words and numbers.

use super::row::number;
use crate::board::draw::whole_circle;
use crate::path::{Path, Run, Step};
use crate::record::Origin;
use ecad_geom::{Angle, Geometry, Nm, Vec2};

use serde_json::Value;

/// A mil is this much of our usual unit.
pub const MIL: f64 = 0.1;

/// Poured copper has places in units of 10 mil.
pub const POURED: f64 = 1.0;

/// A length in mil.
pub fn mil(v: f64) -> Nm {
    crate::record::length(v * MIL)
}

/// The values of a path one after the other.
struct Reader<'a> {
    all: &'a [Value],
    at: usize,
    scale: f64,
}

impl Reader<'_> {
    fn word(&mut self) -> Option<&str> {
        match self.all.get(self.at) {
            Some(Value::String(s)) => {
                self.at += 1;
                Some(s)
            }
            _ => None,
        }
    }

    fn number(&mut self) -> Option<f64> {
        let v = self.all.get(self.at).filter(|v| v.is_number()).and_then(number)?;
        self.at += 1;
        Some(v)
    }

    /// A place, with y down.
    fn point(&mut self) -> Option<Vec2> {
        let (x, y) = (self.number()?, self.number()?);
        Some(Vec2 { x: x * self.scale, y: -y * self.scale })
    }
}

/// A part of a circle. Positive angles go against the clock.
pub fn arc(a: Vec2, b: Vec2, degrees: f64) -> Step {
    let quarter = (degrees / 4.0).to_radians();
    if a == b || quarter.abs() < 1e-7 || degrees.abs() >= 360.0 {
        return Step::Line(a, b);
    }
    let (d, k) = (b - a, quarter.tan() / 2.0);
    let middle = (a + b).scaled(0.5) + Vec2 { x: -d.y * k, y: d.x * k };
    Step::Arc(a, middle, b)
}

fn circle(center: Vec2, radius: f64) -> Run {
    let at = |x: f64, y: f64| center + Vec2 { x, y };
    let (left, right) = (at(-radius, 0.0), at(radius, 0.0));
    let steps =
        vec![Step::Arc(left, at(0.0, -radius), right), Step::Arc(right, at(0.0, radius), left)];
    Run { start: left, steps, closed: true }
}

/// A rectangle by its top left corner, turned around that.
fn rectangle(corner: Vec2, w: f64, h: f64, angle: f64, radius: f64) -> Run {
    let r = radius.clamp(0.0, w.abs().min(h.abs()) / 2.0);
    let at = |x: f64, y: f64| corner + Vec2 { x, y }.rotated(Angle(angle));
    let mut steps = Vec::new();
    // Clockwise from the top left, so the corners turn that way too.
    let sides = [
        (at(r, 0.0), at(w - r, 0.0)),
        (at(w, r), at(w, h - r)),
        (at(w - r, h), at(r, h)),
        (at(0.0, h - r), at(0.0, r)),
    ];
    for (i, (a, b)) in sides.into_iter().enumerate() {
        steps.push(Step::Line(a, b));
        if r > 0.0 {
            steps.push(arc(b, sides[(i + 1) % 4].0, -90.0));
        }
    }
    Run { start: sides[0].0, steps, closed: true }
}

/// Reads one path.
fn runs(all: &[Value], scale: f64) -> Vec<Run> {
    // Some files have angles ten times as large.
    let angle = |i: usize| all.get(i + 1).and_then(number).unwrap_or(0.0).abs();
    let is_arc = |v: &Value| matches!(v.as_str(), Some("ARC" | "CARC"));
    let tenfold = all.iter().enumerate().any(|(i, v)| is_arc(v) && angle(i) > 360.0);
    let mut r = Reader { all, at: 0, scale };
    let mut out = Vec::new();
    let mut run = Run::default();
    let mut at = Vec2::default();
    let mut command = "M".to_owned();
    loop {
        if let Some(word) = r.word() {
            command = word.to_owned();
        }
        let step = match command.as_str() {
            "M" => {
                let Some(p) = r.point() else { break };
                let new = Run { start: p, ..Run::default() };
                out.push(std::mem::replace(&mut run, new));
                at = p;
                command = "L".to_owned();
                continue;
            }
            "L" => r.point().map(|p| Step::Line(at, p)),
            "ARC" | "CARC" => {
                let angle = r.number().map(|a| if tenfold { a / 10.0 } else { a });
                angle.and_then(|a| Some(arc(at, r.point()?, a)))
            }
            "C" => (|| Some(Step::Curve([at, r.point()?, r.point()?, r.point()?])))(),
            "R" => {
                let corner = r.point();
                let (w, h) = (r.number(), r.number());
                let (angle, radius) = (r.number().unwrap_or(0.0), r.number().unwrap_or(0.0));
                let (Some(corner), Some(w), Some(h)) = (corner, w, h) else { break };
                out.push(rectangle(corner, w * scale, h * scale, angle, radius * scale));
                command = "M".to_owned();
                continue;
            }
            "CIRCLE" => {
                let (Some(center), Some(radius)) = (r.point(), r.number()) else { break };
                out.push(circle(center, radius.abs() * scale));
                command = "M".to_owned();
                continue;
            }
            _ => None,
        };
        let Some(step) = step else { break };
        at = step.end();
        if !matches!(step, Step::Line(a, b) if a == b) {
            run.steps.push(step);
        }
    }
    out.push(run);
    out.retain(|r| !r.steps.is_empty());
    out
}

/// Reads a path, or a list of them.
pub fn path(v: Option<&Value>, scale: f64) -> Path {
    let all = v.and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    if all.iter().any(Value::is_array) {
        let each = all.iter().filter_map(Value::as_array);
        return Path { runs: each.flat_map(|p| runs(p, scale)).collect() };
    }
    Path { runs: runs(all, scale) }
}

/// The lines of a path, which are drawn with a pen of this width. Circles stay circles.
pub fn lines(path: &Path, origin: Origin, width: Nm) -> Vec<Geometry> {
    let mut out = Vec::new();
    for run in &path.runs {
        let all = whole_circle(Path { runs: vec![run.clone()] }.lines(origin), width);
        match (&run.steps[..], &all[..]) {
            ([Step::Arc(a, _, b), Step::Arc(..)], [Geometry::Arc(_), Geometry::Arc(_)])
                if run.closed =>
            {
                let (center, radius) = ((*a + *b).scaled(0.5), (b.x - a.x).abs() / 2.0);
                let center = origin.place(center.x, center.y);
                out.push(Geometry::Circle { center, radius: crate::record::length(radius) });
            }
            _ => out.extend(all),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    fn read(text: &str) -> Path {
        path(Some(&serde_json::from_str(text).unwrap()), MIL)
    }

    const ZERO: Origin = Origin { x: 0.0, y: 0.0 };

    #[test]
    fn paths() {
        // Up, and then half around against the clock.
        let p = read(r#"[0,0,"L",0,100,"ARC",180,-200,100,"L",-200,0,0,0]"#);
        let all = lines(&p, ZERO, 0);
        let Geometry::Arc(a) = all[1] else { panic!("{all:?}") };
        assert_eq!((all.len(), a.mid), (4, pt(-2_540_000, -5_080_000)));
        assert_eq!(p.outlines(ZERO).len(), 1);
        // The same with larger angles, and as one of two.
        let p = read(r#"[[0,100,"ARC",1800,-200,100],["CIRCLE",0,0,10]]"#);
        let all = lines(&p, ZERO, 0);
        assert_eq!(all[0], Geometry::Arc(a));
        assert_eq!(all[1], Geometry::Circle { center: pt(0, 0), radius: 254_000 });
        let p = read(r#"["R",100,200,50,20,90,0]"#);
        let r = p.area(ZERO).bounds();
        assert_eq!((r.min, r.max), (pt(2_540_000, -6_350_000), pt(3_048_000, -5_080_000)));
        let round = read(r#"["R",0,0,100,100,0,50]"#).area(ZERO).area() / 2.54e6 / 2.54e6;
        assert!((round - std::f64::consts::FRAC_PI_4).abs() < 0.01, "{round}");
        assert!(read(r#"["Q",1,2]"#).runs.is_empty() && read("[1]").runs.is_empty());
    }
}
