//! Values on their way between scripts and boards.
//!
//! Scripts measure in millimetres from an origin, with y up and angles counterclockwise. Files
//! have whole nanometres and y down.

use ecad_geom::{Arc, Chain, MM, Nm, Pt, pt};
use ecad_poly::Polygon;
use kern_script::kernel::{Path, Profile, Seg2, Seg3};
use kern_script::math::{Frame, Vec2, Vec3};
use kern_script::world::{Call, Datum, Refusal};
use std::f64::consts::{PI, TAU};
use std::sync::Arc as Shared;

pub fn refuse<T>(what: impl Into<String>, fix: impl Into<String>) -> Result<T, Refusal> {
    Err((what.into(), fix.into()))
}

/// The arguments of a call. The language has checked their types.
pub trait Take {
    fn num(&mut self, name: &str) -> Option<f64>;
    fn text(&mut self, name: &str) -> Option<String>;
    fn flag(&mut self, name: &str) -> Option<bool>;
}

impl Take for Call {
    fn num(&mut self, name: &str) -> Option<f64> {
        match self.take(name)? {
            Datum::Num(v) => Some(v),
            _ => None,
        }
    }

    fn text(&mut self, name: &str) -> Option<String> {
        match self.take(name)? {
            Datum::Text(t) => Some(t.to_string()),
            Datum::Num(v) => Some(short(v)),
            _ => None,
        }
    }

    fn flag(&mut self, name: &str) -> Option<bool> {
        match self.take(name)? {
            Datum::Bool(b) => Some(b),
            _ => None,
        }
    }
}

pub fn text(s: impl AsRef<str>) -> Datum {
    Datum::Text(s.as_ref().into())
}

pub fn list(v: impl IntoIterator<Item = Datum>) -> Datum {
    Datum::List(v.into_iter().collect())
}

pub fn numbers(v: impl IntoIterator<Item = f64>) -> Datum {
    list(v.into_iter().map(Datum::Num))
}

/// One thing by itself, several as a list. Lists in lists become one.
pub fn flatten(d: Datum, out: &mut Vec<Datum>) {
    match d {
        Datum::List(l) => l.into_iter().for_each(|d| flatten(d, out)),
        Datum::None => {}
        d => out.push(d),
    }
}

/// `[x,y]`, from a script.
pub fn pair(d: &[Datum]) -> Option<[f64; 2]> {
    match d {
        [Datum::Num(x), Datum::Num(y)] => Some([*x, *y]),
        // Points in 3D, as some words of the language give them.
        [Datum::Num(x), Datum::Num(y), Datum::Num(z)] if z.abs() < 1e-9 => Some([*x, *y]),
        _ => None,
    }
}

/// A number for messages.
pub fn short(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_owned() } else { s.to_owned() }
}

pub fn to_mm(v: Nm) -> f64 {
    v as f64 / MM as f64
}

/// Longer than any board. A file cannot hold much more.
const FAR: f64 = 1000.0;

/// A length that must be positive.
pub fn length(v: f64, what: &str) -> Result<Nm, Refusal> {
    let nm = ecad_geom::round(v * MM as f64);
    if v > 0.0 && v <= FAR && nm > 0 {
        Ok(nm)
    } else {
        refuse(format!("{what} cannot be {} mm", short(v)), "give a length above 0 in mm")
    }
}

/// Where scripts measure from, in the file's coordinates.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    pub origin: Pt,
}

/// A piece of an outline in the file's coordinates.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Piece {
    Line(Pt, Pt),
    Arc(Arc),
    Circle(Pt, Nm),
}

impl Place {
    pub fn to_file(self, p: [f64; 2]) -> Result<Pt, Refusal> {
        if p.iter().any(|v| v.abs() > FAR) {
            return refuse(
                format!("[{},{}] is too far away", short(p[0]), short(p[1])),
                format!("stay within {FAR} mm of the origin"),
            );
        }
        let nm = |v: f64| ecad_geom::round(v * MM as f64);
        Ok(pt(self.origin.x.saturating_add(nm(p[0])), self.origin.y.saturating_sub(nm(p[1]))))
    }

    pub fn to_script(self, p: Pt) -> [f64; 2] {
        let nm = |a: Nm, b: Nm| (a as i64 - b as i64) as f64 / MM as f64;
        [nm(p.x, self.origin.x), nm(self.origin.y, p.y)]
    }

    pub fn datum(self, p: Pt) -> Datum {
        numbers(self.to_script(p))
    }

    pub fn shown(self, p: Pt) -> String {
        let [x, y] = self.to_script(p);
        format!("{},{}", short(x), short(y))
    }

    /// `[x0,y0,x1,y1]`, lower left and upper right corner.
    pub fn box_of(self, r: &ecad_geom::Rect) -> [f64; 4] {
        let (a, b) = (self.to_script(pt(r.min.x, r.max.y)), self.to_script(pt(r.max.x, r.min.y)));
        [a[0], a[1], b[0], b[1]]
    }

    // ---- shapes from scripts ---------------------------------------------------------------

    fn flat(self, p: Vec3) -> Result<Pt, Refusal> {
        if p.z.abs() > 1e-6 {
            return refuse("this does not lie flat", "draw it in x and y, without a height");
        }
        self.to_file([p.x, p.y])
    }

    /// The outline of a shape, then its holes.
    pub fn loops(self, p: &Profile) -> Result<Vec<Vec<Piece>>, Refusal> {
        let on = |q: Vec2| self.flat(p.frame.to_world(Vec3::new(q.x, q.y, 0.0)));
        let piece = |s: &Seg2, out: &mut Vec<Piece>| {
            match s {
                Seg2::Line { a, b } => out.push(Piece::Line(on(*a)?, on(*b)?)),
                Seg2::Arc { a, b, center, ccw } => {
                    let r = *a - *center;
                    let (from, to) = (r.y.atan2(r.x), (b.y - center.y).atan2(b.x - center.x));
                    let left = (to - from).rem_euclid(TAU);
                    let half = from + if *ccw { left } else { left - TAU } / 2.0;
                    let mid = *center + Vec2::new(half.cos(), half.sin()) * r.norm();
                    out.push(Piece::Arc(Arc { start: on(*a)?, mid: on(mid)?, end: on(*b)? }));
                }
                Seg2::Circle { center, r, .. } => {
                    out.push(Piece::Circle(on(*center)?, length(*r, "a radius")?));
                }
                Seg2::Spline(_) | Seg2::Ellipse { .. } => {
                    let points = s.points().unwrap_or_default();
                    for w in points.windows(2) {
                        out.push(Piece::Line(on(w[0])?, on(w[1])?));
                    }
                }
            }
            Ok::<_, Refusal>(())
        };
        let mut all = Vec::new();
        for l in std::iter::once(&p.outer).chain(&p.holes) {
            let mut out = Vec::new();
            l.iter().try_for_each(|s| piece(s, &mut out))?;
            // What is shorter than a nanometre has gone.
            out.retain(|p| !matches!(p, Piece::Line(a, b) if a == b));
            all.push(out);
        }
        Ok(all)
    }

    pub fn path(self, p: &Path) -> Result<Vec<Piece>, Refusal> {
        let mut out = Vec::new();
        for s in &p.segs {
            match s {
                Seg3::Line { a, b } => out.push(Piece::Line(self.flat(*a)?, self.flat(*b)?)),
                Seg3::Arc { a, mid, b } => out.push(Piece::Arc(Arc {
                    start: self.flat(*a)?,
                    mid: self.flat(*mid)?,
                    end: self.flat(*b)?,
                })),
                Seg3::Spline(p) => {
                    let points = p.iter().map(|p| Vec2::new(p.x, p.y)).collect();
                    let curve = Seg2::Spline(points).points().unwrap_or_default();
                    if p.iter().any(|p| p.z.abs() > 1e-6) {
                        return refuse("this does not lie flat", "draw it in x and y, without a height");
                    }
                    for w in curve.windows(2) {
                        let (a, b) = (self.to_file([w[0].x, w[0].y])?, self.to_file([w[1].x, w[1].y])?);
                        out.push(Piece::Line(a, b));
                    }
                }
                Seg3::Helix { .. } => {
                    return refuse("a helix does not lie flat", "use lines and arcs");
                }
            }
        }
        Ok(out)
    }

    // ---- shapes for scripts ----------------------------------------------------------------

    /// One shape by itself, several as a list.
    pub fn shapes(self, all: &[Polygon]) -> Datum {
        let line = |ring: &[Pt], left: bool| {
            let mut p: Vec<Vec2> = ring.iter().map(|p| self.to_script(*p)).map(|[x, y]| Vec2::new(x, y)).collect();
            p.dedup();
            let area: f64 = (0..p.len()).map(|i| p[i].cross(p[(i + 1) % p.len()])).sum();
            if (area > 0.0) != left {
                p.reverse();
            }
            (0..p.len()).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % p.len()] }).collect::<Vec<_>>()
        };
        let one = |p: &Polygon| {
            let holes = p.holes.iter().map(|h| line(h, false)).collect();
            Datum::Shape(Shared::new(Profile { frame: Frame::WORLD, outer: line(&p.outline, true), holes }))
        };
        match all {
            [p] => one(p),
            _ => list(all.iter().map(one)),
        }
    }
}

/// Closed outlines as files have them. A circle becomes two arcs.
pub fn chain(l: &[Piece]) -> Chain {
    let mut c = Chain::default();
    for p in l {
        match *p {
            Piece::Line(a, _) => {
                if c.points().last() != Some(&a) {
                    c.push(a);
                }
            }
            Piece::Arc(a) => c.push_arc(a),
            Piece::Circle(m, r) => {
                let at = |x: Nm, y: Nm| m + pt(x, y);
                c.push_arc(Arc { start: at(r, 0), mid: at(0, r), end: at(-r, 0) });
                c.push_arc(Arc { start: at(-r, 0), mid: at(0, -r), end: at(r, 0) });
            }
        }
    }
    c
}

/// How far along a piece it is, in nanometres.
pub fn run(p: &Piece) -> f64 {
    match p {
        Piece::Line(a, b) => a.distance(*b),
        Piece::Arc(a) => a.circle().map_or(a.start.distance(a.end), |c| (c.radius * c.sweep).abs()),
        Piece::Circle(_, r) => 2.0 * PI * *r as f64,
    }
}

/// Whether `name` fits a pattern with `*` and `?`. Upper and lower case are the same.
pub fn fits(pattern: &str, name: &str) -> bool {
    let [p, n] = [pattern, name].map(|s| s.to_lowercase().chars().collect::<Vec<_>>());
    let (mut i, mut j) = (0, 0);
    let mut star = None;
    while j < n.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            (i, j) = (i + 1, j + 1);
        } else if let Some((s, from)) = star {
            star = Some((s, from + 1));
            (i, j) = (s + 1, from + 1);
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// The name that was probably meant.
pub fn nearest<'a>(name: &str, all: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let name = name.to_lowercase();
    let distance = |other: &str| {
        let (a, b): (Vec<char>, Vec<char>) = (name.chars().collect(), other.to_lowercase().chars().collect());
        let mut rows: Vec<Vec<usize>> = vec![(0..=b.len()).collect()];
        for i in 1..=a.len() {
            let mut row = vec![i];
            for j in 1..=b.len() {
                let new = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
                let mut best = new.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(rows[i - 2][j - 2] + 1);
                }
                row.push(best);
            }
            rows.push(row);
        }
        rows[a.len()][b.len()]
    };
    let near = all.into_iter().map(|o| (distance(o), o)).min_by_key(|d| d.0)?;
    (near.0 <= 1 + name.len() / 4).then_some(near.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        for (p, n, want) in [
            ("U*", "u12", true),
            ("*", "", true),
            ("R?", "R1", true),
            ("R?", "R12", false),
            ("*GND*", "/power/AGND_1", true),
            ("U", "U1", false),
            ("*1*2", "a1b1c2", true),
        ] {
            assert_eq!(fits(p, n), want, "{p} {n}");
        }
    }

    #[test]
    fn near_names() {
        assert_eq!(nearest("GDN", ["GND", "+3V3"]), Some("GND"));
        assert_eq!(nearest("abc", ["GND", "+3V3"]), None);
    }

    #[test]
    fn y_is_up() {
        let place = Place { origin: pt(0, 210_000_000) };
        assert_eq!(place.to_file([10.0, 20.0]).unwrap(), pt(10_000_000, 190_000_000));
        assert_eq!(place.to_script(pt(10_160_000, 190_000_000)), [10.16, 20.0]);
        assert!(place.to_file([1e6, 0.0]).is_err());
    }
}
