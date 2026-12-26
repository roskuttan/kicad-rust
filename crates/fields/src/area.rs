//! Shapes in the plane.

/// A shape with holes, in millimetres.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Area {
    pub outline: Vec<[f64; 2]>,
    pub holes: Vec<Vec<[f64; 2]>>,
}

/// Shapes nearer to each other than this, in millimetres, touch.
const TOUCH: f64 = 1e-6;

impl Area {
    pub fn rectangle(from: [f64; 2], to: [f64; 2]) -> Area {
        Area { outline: vec![from, [to[0], from[1]], to, [from[0], to[1]]], holes: vec![] }
    }

    pub fn rings(&self) -> impl Iterator<Item = &Vec<[f64; 2]>> {
        std::iter::once(&self.outline).chain(&self.holes)
    }

    pub fn holds(&self, x: f64, y: f64) -> bool {
        inside(std::slice::from_ref(self), 0, y).iter().any(|s| s[0] <= x && x <= s[1])
    }
}

/// Which parts of a straight line lie in any of some shapes: from and to, one after the other. The line goes
/// along `direction`, and is `at` in the other one.
pub(crate) fn inside(areas: &[Area], direction: usize, at: f64) -> Vec<[f64; 2]> {
    let (d, e) = (direction, 1 - direction);
    let mut parts: Vec<[f64; 2]> = Vec::new();
    let mut crossings: Vec<f64> = Vec::new();
    for area in areas {
        crossings.clear();
        for ring in area.rings() {
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                if (a[e] > at) != (b[e] > at) {
                    crossings.push(a[d] + (at - a[e]) / (b[e] - a[e]) * (b[d] - a[d]));
                }
            }
        }
        crossings.sort_by(f64::total_cmp);
        parts.extend(crossings.chunks_exact(2).map(|c| [c[0], c[1]]));
    }
    parts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(parts.len());
    for p in parts {
        match out.last_mut() {
            Some(last) if p[0] <= last[1] + TOUCH => last[1] = last[1].max(p[1]),
            _ => out.push(p),
        }
    }
    out
}

/// Whether all from `from` to `to` is in one of the parts of a line.
pub(crate) fn is_within(parts: &[[f64; 2]], from: f64, to: f64) -> bool {
    let i = parts.partition_point(|p| p[1] < to - TOUCH);
    parts.get(i).is_some_and(|p| p[0] <= from + TOUCH)
}
