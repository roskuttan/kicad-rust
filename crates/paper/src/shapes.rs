//! The shapes of a scene as lines and outlines again.

use ecad_scene::{Bar, Sheet};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

/// Lengths are written in micrometres with one digit after the point.
pub const UNIT: f64 = 100.0;

/// In units of 100 nm, from the corner of the page.
pub type At = [i64; 2];

#[derive(Default, Debug, PartialEq)]
pub struct Shapes {
    /// Lines with round ends, by their width.
    pub lines: BTreeMap<i64, Vec<Vec<At>>>,
    /// Closed outlines. Those around holes run the other way.
    pub areas: Vec<Vec<At>>,
}

/// A length in a file, without digits that say nothing.
pub fn number(out: &mut String, v: i64) {
    let sign = if v < 0 { "-" } else { "" };
    let v = v.unsigned_abs();
    _ = match v % 10 {
        0 => write!(out, "{sign}{}", v / 10),
        d => write!(out, "{sign}{}.{d}", v / 10),
    };
}

pub fn units(v: f64) -> i64 {
    (v / UNIT).round() as i64
}

impl Shapes {
    /// `min` is the corner of the page.
    pub fn of(sheet: &Sheet, min: [i32; 2]) -> Shapes {
        let mut all = Shapes::default();
        let at = |x: f64, y: f64| [units(x - f64::from(min[0])), units(y - f64::from(min[1]))];
        for b in &sheet.bars {
            all.bar(b, &at);
        }
        let corner = |i: u32| sheet.vertices[i as usize].at;
        let (triangles, _) = sheet.indices.as_chunks::<3>();
        let item = |t: &[u32; 3]| sheet.vertices[t[0] as usize].item;
        for one in triangles.chunk_by(|a, b| item(a) == item(b)) {
            for ring in rings(one, &corner) {
                let ring = ring.into_iter().map(corner);
                all.areas.push(ring.map(|[x, y]| at(x.into(), y.into())).collect());
            }
        }
        all
    }

    fn bar(&mut self, b: &Bar, at: &impl Fn(f64, f64) -> At) {
        let [x, y] = b.center.map(f64::from);
        let [ax, ay] = b.along.map(f64::from);
        let (across, radius) = (f64::from(b.across), f64::from(b.radius));
        let length = ax.hypot(ay);
        // The direction along it, and the one across.
        let (ux, uy) = if length > 0.0 { (ax / length, ay / length) } else { (1.0, 0.0) };
        let to = |along: f64, side: f64| at(x + ux * along - uy * side, y + uy * along + ux * side);
        if radius >= across - UNIT / 2.0 && length >= across - UNIT / 2.0 {
            let half = (length - across).max(0.0);
            let (from, to) = (to(-half, 0.0), to(half, 0.0));
            let lines = self.lines.entry(units(across * 2.0).max(1)).or_default();
            // Lines that go on from the last one are drawn in one go.
            match lines.last_mut().filter(|l| l.last() == Some(&from)) {
                Some(line) => line.push(to),
                None => lines.push(vec![from, to]),
            }
            return;
        }
        let mut ring = Vec::new();
        let steps = if radius < UNIT { 0 } else { 8 };
        for quarter in 0..4 {
            let (sa, ss) = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)][quarter];
            let (ca, cs) = (sa * (length - radius), ss * (across - radius));
            for i in 0..=steps {
                let part = if steps == 0 { 0.5 } else { f64::from(i) / f64::from(steps) };
                let angle = (quarter as f64 + part) * std::f64::consts::FRAC_PI_2;
                let reach = if steps == 0 { radius * std::f64::consts::SQRT_2 } else { radius };
                ring.push(to(ca + reach * angle.cos(), cs + reach * angle.sin()));
            }
        }
        self.areas.push(ring);
    }
}

/// The outlines of triangles that lie side by side. They would show fine lines between them if
/// each were drawn by itself.
fn rings(triangles: &[[u32; 3]], corner: &impl Fn(u32) -> [i32; 2]) -> Vec<Vec<u32>> {
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut order = Vec::with_capacity(triangles.len() * 3);
    for &[a, b, c] in triangles {
        let [p, q, r] = [a, b, c].map(|i| corner(i).map(i64::from));
        let turn = (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
        let (b, c) = match turn {
            0 => continue,
            t if t > 0 => (b, c),
            _ => (c, b),
        };
        for (from, to) in [(a, b), (b, c), (c, a)] {
            // An edge that runs both ways lies between two triangles.
            let back = next.get_mut(&to);
            if let Some((all, i)) =
                back.and_then(|n| n.iter().position(|e| *e == from).map(|i| (n, i)))
            {
                all.swap_remove(i);
            } else {
                next.entry(from).or_default().push(to);
                order.push(from);
            }
        }
    }
    let mut out = Vec::new();
    for start in order {
        while let Some(to) = next.get_mut(&start).and_then(Vec::pop) {
            let (mut ring, mut at) = (vec![start], to);
            while at != start {
                ring.push(at);
                // Each corner has as many edges to it as from it, so this only ends at the start.
                let Some(to) = next.get_mut(&at).and_then(Vec::pop) else { break };
                at = to;
            }
            out.push(ring);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        let text = |v| {
            let mut s = String::new();
            number(&mut s, v);
            s
        };
        assert_eq!([0, 5, -5, 120, -123].map(text), ["0", "0.5", "-0.5", "12", "-12.3"]);
    }

    #[test]
    fn triangles_become_one_outline() {
        // A square with a square hole, cut into eight triangles.
        let points = [[0, 0], [9, 0], [9, 9], [0, 9], [3, 3], [6, 3], [6, 6], [3, 6]];
        let corner = |i: u32| points[i as usize];
        let triangles = [
            [0, 1, 4],
            [1, 5, 4],
            [1, 2, 5],
            [6, 5, 2],
            [2, 3, 6],
            [3, 7, 6],
            [3, 0, 7],
            [0, 4, 7],
        ];
        let found = rings(&triangles, &corner);
        let area = |r: &Vec<u32>| -> i32 {
            let next = r.iter().cycle().skip(1);
            let turn = |(a, b): (&u32, &u32)| {
                let (p, q) = (corner(*a), corner(*b));
                p[0] * q[1] - p[1] * q[0]
            };
            r.iter().zip(next).map(turn).sum::<i32>() / 2
        };
        let mut areas: Vec<i32> = found.iter().map(area).collect();
        areas.sort_unstable();
        assert_eq!(areas, [-9, 81]);
    }
}
