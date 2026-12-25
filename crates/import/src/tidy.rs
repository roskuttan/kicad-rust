//! Small repairs for what other programs allow and ours would call wrong.

use crate::board::{Board, Footprint, Layer, LayerSet, Net};
use crate::motion::{NEAR, same_geometry};
use crate::outline::ERROR;
use ecad_geom::{Geometry, Nm, Pt};
use ecad_poly::{Corners, PolySet};
use std::collections::HashSet;

/// How far apart the ends of a courtyard's lines may be, as in KiCad.
const JOINED: Nm = 20_000;

/// The ends of a drawing. `None` if it is closed.
fn ends(g: &Geometry) -> Option<[Pt; 2]> {
    let ends = match g {
        Geometry::Line(a, b) => [*a, *b],
        Geometry::Arc(a) => [a.start, a.end],
        Geometry::Bezier(p) => [p[0], p[3]],
        _ => return None,
    };
    Some(ends)
}

impl Footprint {
    /// Moves what does not belong to a closed line out of the courtyards, such as a cross in the
    /// middle or marks at the corners. Says whether there was any.
    fn repair_courtyard(&mut self, courtyard: Layer, to: Layer) -> bool {
        let on = LayerSet::of(&[courtyard]);
        let mut own: Vec<usize> = Vec::new();
        let mut twice: Vec<usize> = Vec::new();
        for (i, d) in self.drawings.iter().enumerate().filter(|(_, d)| d.layers == on) {
            let same =
                own.iter().any(|o| same_geometry(&self.drawings[*o].geometry, &d.geometry, NEAR));
            if same { twice.push(i) } else { own.push(i) }
        }
        let open: Vec<(usize, [Pt; 2])> =
            own.iter().filter_map(|i| Some((*i, ends(&self.drawings[*i].geometry)?))).collect();
        let near = |a: Pt, b: Pt| a.distance(b) <= JOINED as f64;
        let mut kept = open.clone();
        loop {
            // A line hangs loose if one of its ends touches no other.
            let loose = kept.iter().position(|(i, own)| {
                own.iter()
                    .any(|p| !kept.iter().any(|(j, o)| j != i && o.iter().any(|q| near(*p, *q))))
                    && !near(own[0], own[1])
            });
            match loose {
                Some(at) => _ = kept.remove(at),
                None => break,
            }
        }
        let gone: Vec<usize> =
            open.iter().map(|o| o.0).filter(|i| !kept.iter().any(|k| k.0 == *i)).collect();
        gone.iter().for_each(|i| self.drawings[*i].layers = LayerSet::of(&[to]));
        twice.iter().rev().for_each(|i| _ = self.drawings.remove(*i));
        !gone.is_empty()
    }

    /// Whether an opening in the solder mask reaches over copper that is not joined, as on solder
    /// jumpers.
    fn mask_joins(&self, mask: Layer, copper: Layer, margin: Nm) -> bool {
        let mut openings = PolySet::new();
        self.drawings
            .iter()
            .filter(|d| d.layers.contains(mask))
            .for_each(|d| openings.append(d.area()));
        for p in self.pads.iter().filter(|p| p.layers.contains(mask)) {
            let mut own = p.copper.front().area(p.position, p.angle);
            own.inflate(p.mask_margin.unwrap_or(margin), Corners::RoundAll, ERROR);
            openings.append(own);
        }
        openings.simplify();
        let mut parts: Vec<(&str, Net, PolySet)> =
            self.pads.iter().map(|p| (p.number.as_str(), p.net, p.area_on(copper))).collect();
        let drawn = self.drawings.iter().filter(|d| d.layers.contains(copper));
        parts.extend(drawn.map(|d| ("", d.net, d.area())));
        let parts: Vec<_> = parts.into_iter().map(|p| (p.2.bounds(), p)).collect();
        openings.polygons.iter().any(|p| {
            let opening = PolySet { polygons: vec![p.clone()] };
            let own = opening.bounds();
            let near = parts.iter().filter(|(b, _)| {
                own.min.x <= b.max.x
                    && b.min.x <= own.max.x
                    && own.min.y <= b.max.y
                    && b.min.y <= own.max.y
            });
            let mut covered = near.map(|(_, p)| p).filter(|(.., area)| {
                let mut common = opening.clone();
                common.intersect(area);
                !common.is_empty()
            });
            let first = covered.next();
            first.is_some_and(|a| covered.any(|b| a.0.is_empty() || a.0 != b.0 || a.1 != b.1))
        })
    }
}

impl Board {
    /// Repairs courtyards that are not closed lines. Gives the names of the footprints.
    pub fn repair_courtyards(&mut self) -> Vec<String> {
        let mut names = Vec::new();
        for f in &mut self.footprints {
            let sides = [(Layer::F_COURTYARD, Layer::F_FAB), (Layer::B_COURTYARD, Layer::B_FAB)];
            let changed = sides.map(|(from, to)| f.repair_courtyard(from, to));
            if changed.contains(&true) && !names.contains(&f.name) {
                names.push(f.name.clone());
            }
        }
        names
    }

    /// Marks parts where the solder mask is open between pads on purpose.
    pub fn allow_mask_bridges(&mut self) {
        let margin = self.mask_margin;
        let mut names = HashSet::new();
        for f in self.templates.iter_mut().chain(&mut self.footprints) {
            // Pictures in the solder mask may lie over anything.
            let picture = f.pads.is_empty()
                && f.drawings
                    .iter()
                    .any(|d| d.layers.contains(Layer::F_MASK) || d.layers.contains(Layer::B_MASK));
            f.mask_bridges = picture
                || f.mask_joins(Layer::F_MASK, Layer::F_CU, margin)
                || f.mask_joins(Layer::B_MASK, Layer::B_CU, margin);
            if f.mask_bridges {
                names.insert((f.library.clone(), f.name.clone()));
            }
        }
        // All of a kind are the same, also in the library.
        for f in self.templates.iter_mut().chain(&mut self.footprints) {
            f.mask_bridges |= names.contains(&(f.library.clone(), f.name.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Drawing;
    use ecad_geom::pt;

    #[test]
    fn loose_lines_leave_the_courtyard() {
        let line = |a: (i32, i32), b: (i32, i32)| {
            let at = |p: (i32, i32)| pt(p.0 * 1_000_000, p.1 * 1_000_000);
            Drawing::line(Geometry::Line(at(a), at(b)), 50_000, Layer::F_COURTYARD)
        };
        let square = [
            line((0, 0), (4, 0)),
            line((4, 0), (4, 4)),
            line((4, 4), (0, 4)),
            line((0, 4), (0, 0)),
        ];
        let mut f = Footprint { drawings: square.to_vec(), ..Footprint::default() };
        assert!(!f.repair_courtyard(Layer::F_COURTYARD, Layer::F_FAB));
        // A cross in the middle, a line that hangs on a corner, and one drawn twice.
        f.drawings.extend([
            line((1, 2), (3, 2)),
            line((2, 1), (2, 3)),
            line((4, 4), (6, 6)),
            line((4, 0), (0, 0)),
        ]);
        assert!(f.repair_courtyard(Layer::F_COURTYARD, Layer::F_FAB));
        let on = |l: Layer| f.drawings.iter().filter(|d| d.layers.contains(l)).count();
        assert_eq!((on(Layer::F_COURTYARD), on(Layer::F_FAB)), (4, 3));
    }
}
