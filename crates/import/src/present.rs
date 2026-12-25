//! Rules that allow what is on a board already.

use crate::board::{Board, Footprint, Layer, PadKind};
use crate::outline::{ERROR, filled};
use ecad_geom::{Geometry, Nm, Pt, Rect};
use ecad_poly::{PolySet, Segment, edges};

/// How differently two programs may measure curves, and what the results are rounded down to.
const SLACK: f64 = 4_000.0;
const ROUND: Nm = 5_000;

/// What is allowed so that `found` is.
fn allowed(found: f64) -> Nm {
    (found - SLACK).max(0.0) as Nm / ROUND * ROUND
}

/// An area on a copper layer. Holes are on all of them.
struct Spot {
    layer: Option<Layer>,
    net: usize,
    bounds: Rect,
    area: PolySet,
}

fn spots(f: &Footprint, is_front_and_back_only: bool, holes: bool) -> Vec<Spot> {
    let mut out = Vec::new();
    for p in &f.pads {
        let mut add = |layer: Option<Layer>, area: PolySet| {
            if !area.is_empty() {
                out.push(Spot { layer, net: p.net, bounds: area.bounds(), area });
            }
        };
        if holes {
            if let Some(h) = p.hole.filter(|_| p.kind == PadKind::Mechanical) {
                let radius = h.size.x.min(h.size.y) / 2;
                add(None, filled(&Geometry::Circle { center: p.position, radius }));
            }
            continue;
        }
        // Inside, pads are as large as outside or smaller.
        let sides = p.layers.iter().filter(|l| {
            l.is_copper() && (!is_front_and_back_only || matches!(*l, Layer::F_CU | Layer::B_CU))
        });
        sides.for_each(|l| add(Some(l), p.area_on(l)));
    }
    out
}

/// The distance of two areas if it is less than `least`.
fn closer(a: &Spot, b: &Spot, least: f64) -> Option<f64> {
    let gap = |a: (Nm, Nm), b: (Nm, Nm)| f64::from((b.0 - a.1).max(a.0 - b.1).max(0));
    let (p, q) = (&a.bounds, &b.bounds);
    let far = gap((p.min.x, p.max.x), (q.min.x, q.max.x))
        .hypot(gap((p.min.y, p.max.y), (q.min.y, q.max.y)));
    if far >= least {
        return None;
    }
    let sides = b.area.rings().flat_map(|r| edges(r));
    let near = sides.map(|s| a.area.distance_sq(&s)).min()?;
    Some((near as f64).sqrt()).filter(|d| *d < least)
}

impl Board {
    /// A rule for the smallest distance between pads of different nets in the same footprint, if
    /// it is less than `below`. Those that touch do not count.
    pub fn closest_own_pads(&self, below: Nm) -> Option<Nm> {
        self.closest(below, |f| (spots(f, true, false), None))
    }

    /// The same for holes without copper and pads of the same footprint.
    pub fn closest_own_hole(&self, below: Nm) -> Option<Nm> {
        self.closest(below, |f| (spots(f, true, false), Some(spots(f, true, true))))
    }

    fn closest(
        &self,
        below: Nm,
        of: impl Fn(&Footprint) -> (Vec<Spot>, Option<Vec<Spot>>),
    ) -> Option<Nm> {
        let mut least = f64::from(below);
        for f in &self.footprints {
            let (mut own, others) = of(f);
            if let Some(holes) = others {
                for h in &holes {
                    for p in &own {
                        least = closer(h, p, least).filter(|d| *d > 0.0).unwrap_or(least);
                    }
                }
                continue;
            }
            own.sort_by_key(|s| s.bounds.min.x);
            for (i, a) in own.iter().enumerate() {
                for b in &own[i + 1..] {
                    if f64::from(b.bounds.min.x) - f64::from(a.bounds.max.x) >= least {
                        break;
                    }
                    if a.layer == b.layer && (a.net != b.net || a.net == 0) {
                        least = closer(a, b, least).filter(|d| *d > 0.0).unwrap_or(least);
                    }
                }
            }
        }
        (least < f64::from(below)).then(|| allowed(least))
    }

    /// How many pairs of round holes are closer to each other than `below`, and a rule that
    /// allows them all. Holes in the same place do not count.
    pub fn close_holes(&self, below: Nm) -> (usize, Nm) {
        let vias = self.vias.iter().filter(|v| !v.micro).map(|v| (v.position, v.hole / 2));
        let mut all: Vec<(Pt, Nm)> = vias.collect();
        for f in &self.footprints {
            let round = f.pads.iter().filter_map(|p| Some((p.position, p.hole?.size)));
            let round = round.filter(|(_, size)| size.x == size.y);
            all.extend(round.map(|(at, size)| (f.global(at), size.x / 2)));
        }
        all.sort_by_key(|h| h.0.x);
        let widest = all.iter().map(|h| h.1).max().unwrap_or(0);
        let (mut count, mut least) = (0, f64::from(below));
        for (i, a) in all.iter().enumerate() {
            let reach = f64::from(a.1) + f64::from(widest) + f64::from(below);
            for b in all[i + 1..].iter().take_while(|b| f64::from(b.0.x - a.0.x) < reach) {
                let gap = a.0.distance(b.0) - f64::from(a.1) - f64::from(b.1);
                if a.0 != b.0 && gap + SLACK < f64::from(below) {
                    count += 1;
                    least = least.min(gap);
                }
            }
        }
        (count, allowed(least))
    }

    /// The lines around the board and its cut-outs.
    pub fn edge(&self) -> Vec<Segment> {
        let open = |points: &[Pt]| -> Vec<Segment> {
            points.windows(2).map(|w| Segment { a: w[0], b: w[1] }).collect()
        };
        let on = self.drawings.iter().filter(|d| d.layers.contains(Layer::EDGE));
        on.flat_map(|d| match &d.geometry {
            Geometry::Line(a, b) => open(&[*a, *b]),
            Geometry::Arc(a) => open(&a.points(f64::from(ERROR))),
            Geometry::Bezier(p) => {
                let points = ecad_poly::bezier(p.map(|p| p.vec()), ERROR);
                open(&points.iter().map(|p| p.round()).collect::<Vec<_>>())
            }
            closed => {
                filled(closed).polygons.iter().flat_map(|p| edges(&p.outline)).collect::<Vec<_>>()
            }
        })
        .collect()
    }

    /// The same for pads and the edge of the board.
    pub fn closest_pad_to_edge(&self, below: Nm) -> Option<Nm> {
        let edge = self.edge();
        let mut least = f64::from(below);
        for f in &self.footprints {
            for p in spots(f, true, false) {
                let mut area = p.area;
                area.map(|q| f.global(q));
                let mut around = area.bounds();
                let by = ecad_geom::pt(below, below);
                around = Rect { min: around.min - by, max: around.max + by };
                for s in &edge {
                    let own = Rect::of([s.a, s.b]);
                    let apart = own.max.x < around.min.x
                        || own.min.x > around.max.x
                        || own.max.y < around.min.y
                        || own.min.y > around.max.y;
                    if !apart {
                        least = least.min((area.distance_sq(s) as f64).sqrt());
                    }
                }
            }
        }
        (least < f64::from(below)).then(|| allowed(least))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Drawing, Hole, LayerSet, Pad};
    use ecad_geom::pt;

    #[test]
    fn distances_that_are_there() {
        let mm = 1_000_000;
        let pad = |x: Nm, net| Pad {
            net,
            ..Pad::smd("1", pt(x, 0), pt(mm, mm), LayerSet::of(&[Layer::F_CU]))
        };
        let mut b = Board::default();
        let mut f = Footprint { position: pt(10 * mm, 10 * mm), ..Footprint::default() };
        f.pads = vec![pad(0, 1), pad(mm + 200_000, 2), pad(4 * mm, 2), pad(mm + 100_000, 1)];
        b.footprints.push(f);
        for x in [0, 700_000, 700_000, 5 * mm] {
            let hole = Hole { size: pt(300_000, 300_000), slot: false };
            let at = Footprint { position: pt(x, 0), ..Footprint::default() };
            let own = Pad { hole: Some(hole), ..pad(0, 1) };
            b.footprints.push(Footprint { pads: vec![own], ..at });
        }
        assert_eq!(b.close_holes(mm / 2), (2, 395_000));
        assert_eq!(b.close_holes(mm / 4), (0, 245_000));
        b.footprints.truncate(1);
        // The second and the last pad overlap.
        assert_eq!(b.closest_own_pads(mm), Some(195_000));
        assert_eq!(b.closest_own_pads(100_000), None);
        assert_eq!(b.closest_own_hole(mm), None);
        let line = Geometry::Line(pt(15 * mm, 0), pt(15 * mm, 20 * mm));
        b.drawings.push(Drawing::line(line, 100_000, Layer::EDGE));
        assert_eq!(b.closest_pad_to_edge(mm), Some(495_000));
    }
}
