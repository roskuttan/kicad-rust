use crate::{Arc, Pt, Rect, Transform};

/// A closed outline of straight edges and arcs.
///
/// Copper pours have millions of corners and hardly any arcs, so arcs are kept on the side.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Chain {
    points: Vec<Pt>,
    /// `(i, mid)`: the edge from point `i` to point `i + 1` is an arc through `mid`.
    arcs: Vec<(u32, Pt)>,
}

impl Chain {
    pub fn from_points(points: Vec<Pt>) -> Chain {
        Chain {
            points,
            arcs: Vec::new(),
        }
    }

    pub fn push(&mut self, p: Pt) {
        self.points.push(p);
    }

    pub fn push_arc(&mut self, arc: Arc) {
        if self.points.last() != Some(&arc.start) {
            self.points.push(arc.start);
        }
        self.arcs.push((self.points.len() as u32 - 1, arc.mid));
        self.points.push(arc.end);
    }

    /// Corners, including the ends of arcs.
    pub fn points(&self) -> &[Pt] {
        &self.points
    }

    pub fn arc_count(&self) -> usize {
        self.arcs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn transform(&mut self, t: &Transform) {
        for p in &mut self.points {
            *p = t.apply(*p);
        }
        for (_, m) in &mut self.arcs {
            *m = t.apply(*m);
        }
    }

    /// Calls `f` for each point of the outline with arcs replaced by short straight edges.
    pub fn flatten(&self, tolerance: f64, mut f: impl FnMut(Pt)) {
        let mut arcs = self.arcs.iter().peekable();
        for (i, &p) in self.points.iter().enumerate() {
            f(p);
            if let Some(&(_, mid)) = arcs.next_if(|a| a.0 as usize == i) {
                let arc = Arc {
                    start: p,
                    mid,
                    end: self.points[i + 1],
                };
                let pts = arc.points(tolerance);
                pts[1..pts.len() - 1].iter().for_each(|&q| f(q));
            }
        }
    }

    pub fn flat(&self, tolerance: f64) -> Vec<Pt> {
        let mut out = Vec::with_capacity(self.points.len());
        self.flatten(tolerance, |p| out.push(p));
        out
    }

    pub fn bounds(&self) -> Rect {
        let mut r = Rect::of(self.points.iter().copied());
        for &(i, mid) in &self.arcs {
            let i = i as usize;
            r = r.union(
                Arc {
                    start: self.points[i],
                    mid,
                    end: self.points[i + 1],
                }
                .bounds(),
            );
        }
        r
    }

    /// Area in nm², ignoring the bulge of arcs. Positive when clockwise on screen.
    pub fn signed_area(&self) -> f64 {
        let Some(&origin) = self.points.first() else {
            return 0.0;
        };
        let rel = |p: Pt| (p - origin).vec();
        self.points
            .windows(2)
            .map(|w| rel(w[0]).cross(rel(w[1])))
            .sum::<f64>()
            / 2.0
    }
}
