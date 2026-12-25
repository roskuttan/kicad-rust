//! Rule areas: outlines on a sheet that give what is inside more properties.

use crate::drag::on_segment;
use crate::graphics::DrawingKind;
use crate::model::Page;
use ecad_geom::{Geometry, Pt, Rect, pt};
use ecad_sexpr::NodeId;

pub struct Area {
    pub node: NodeId,
    outline: Vec<Pt>,
    /// The flags on its edge, as indices into the page's directives.
    pub directives: Vec<usize>,
}

fn side(a: Pt, b: Pt, p: Pt) -> i64 {
    let (d, e) = (b - a, p - a);
    (d.x as i64 * e.y as i64 - d.y as i64 * e.x as i64).signum()
}

fn edges(outline: &[Pt]) -> impl Iterator<Item = (Pt, Pt)> {
    outline.iter().copied().zip(outline.iter().copied().cycle().skip(1))
}

impl Area {
    pub fn all_on(page: &Page) -> Vec<Area> {
        let mut all = Vec::new();
        for d in &page.drawings {
            let DrawingKind::RuleArea(f) = &d.kind else { continue };
            let outline = match &f.geometry {
                Geometry::Polygon(c) => c.points().to_vec(),
                Geometry::Rect { a, b, .. } => corners(*a, *b).to_vec(),
                _ => continue,
            };
            let directives = (0..page.directives.len())
                .filter(|&i| {
                    edges(&outline).any(|(a, b)| on_segment([a, b], page.directives[i].at))
                })
                .collect();
            all.push(Area { node: d.node, outline, directives });
        }
        all
    }

    /// Whether a point is inside or on the edge.
    pub fn has(&self, p: Pt) -> bool {
        let mut inside = false;
        for (a, b) in edges(&self.outline) {
            if on_segment([a, b], p) {
                return true;
            }
            if (a.y > p.y) != (b.y > p.y) && (side(a, b, p) > 0) == (b.y > a.y) {
                inside = !inside;
            }
        }
        inside
    }

    pub fn touches(&self, from: Pt, to: Pt) -> bool {
        self.has(from)
            || self.has(to)
            || edges(&self.outline).any(|(a, b)| {
                side(a, b, from) != side(a, b, to) && side(from, to, a) != side(from, to, b)
            })
    }

    pub fn touches_box(&self, r: Rect) -> bool {
        let inside = |p: &Pt| (r.min.x..=r.max.x).contains(&p.x) && (r.min.y..=r.max.y).contains(&p.y);
        self.outline.iter().any(inside)
            || edges(&corners(r.min, r.max)).any(|(a, b)| self.touches(a, b))
    }
}

fn corners(a: Pt, b: Pt) -> [Pt; 4] {
    [a, pt(b.x, a.y), b, pt(a.x, b.y)]
}
