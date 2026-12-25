//! Pictures of shapes in small dots, each covered or not.

use ecad_geom::{Nm, Pt};
use ecad_poly::Polygon;

/// A field of square dots.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// The corner of the first dot.
    pub from: Pt,
    pub dot: Nm,
    pub across: usize,
    pub down: usize,
}

/// Which dots of a field are covered.
#[derive(Clone, Debug)]
pub struct Dots {
    pub field: Field,
    pub on: Vec<bool>,
}

impl Field {
    /// The dots whose middle lies inside of a polygon, as row, first and end.
    pub fn rows(&self, p: &Polygon, mut found: impl FnMut(usize, usize, usize)) {
        let dot = f64::from(self.dot);
        // Where each row of middles meets an edge.
        let (mut low, mut high) = (Nm::MAX, Nm::MIN);
        for q in &p.outline {
            (low, high) = (low.min(q.y), high.max(q.y));
        }
        if low > high {
            return;
        }
        let row = |y: Nm| (f64::from(y) - f64::from(self.from.y)) / dot - 0.5;
        let first = row(low).ceil().max(0.0) as usize;
        let end = ((row(high).floor() + 1.0).max(0.0) as usize).min(self.down);
        if first >= end {
            return;
        }
        let mut meets: Vec<Vec<f64>> = vec![Vec::new(); end - first];
        for ring in p.rings() {
            for (i, a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                let (a, b) = if a.y <= b.y { (*a, b) } else { (b, *a) };
                let (top, bottom) = (row(a.y), row(b.y));
                let start = (top.ceil().max(first as f64)) as usize;
                let stop = (bottom.ceil().clamp(0.0, end as f64)) as usize;
                for r in start..stop {
                    let t = (r as f64 - top) / (bottom - top);
                    let x = f64::from(a.x) + (f64::from(b.x) - f64::from(a.x)) * t;
                    meets[r - first].push((x - f64::from(self.from.x)) / dot - 0.5);
                }
            }
        }
        for (r, meets) in meets.iter_mut().enumerate() {
            meets.sort_by(f64::total_cmp);
            for pair in meets.as_chunks::<2>().0 {
                let from = pair[0].ceil().max(0.0) as usize;
                let to = (pair[1].ceil().max(0.0) as usize).min(self.across);
                if from < to {
                    found(first + r, from, to);
                }
            }
        }
    }
}

impl Dots {
    pub fn new(field: Field) -> Dots {
        Dots { field, on: vec![false; field.across * field.down] }
    }

    pub fn cover(&mut self, p: &Polygon) {
        let (field, across) = (self.field, self.field.across);
        field.rows(p, |row, from, to| self.on[row * across + from..row * across + to].fill(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    #[test]
    fn covers_what_lies_inside() {
        let field = Field { from: pt(0, 0), dot: 10, across: 100, down: 80 };
        let square = |a: Nm, b: Nm| vec![pt(a, a), pt(b, a), pt(b, b), pt(a, b)];
        let mut dots = Dots::new(field);
        dots.cover(&Polygon { outline: square(100, 500), holes: vec![square(200, 300)] });
        assert_eq!(dots.on.iter().filter(|d| **d).count(), 1600 - 100);
        assert!(dots.on[10 * 100 + 10] && !dots.on[9 * 100 + 10] && !dots.on[25 * 100 + 25]);

        // A triangle that hangs out on all sides.
        let mut dots = Dots::new(field);
        dots.cover(&Polygon::new(vec![pt(-500, -500), pt(2000, -500), pt(-500, 2000)]));
        let inside = (0..80).flat_map(|y| (0..100).map(move |x| (x, y)));
        let inside = inside.filter(|(x, y)| x * 10 + 5 + y * 10 + 5 < 1500);
        assert_eq!(dots.on.iter().filter(|d| **d).count(), inside.count());
    }
}
