//! Copper drawn into parts. What touches a pad becomes a part of that pad.

use crate::board::*;
use crate::outline;
use ecad_geom::{Nm, Pt, pt};
use ecad_poly::{PolySet, Polygon};

/// Whether two areas have something in common.
pub fn touch(a: &PolySet, b: &PolySet) -> bool {
    let (p, q) = (a.bounds(), b.bounds());
    if p.max.x < q.min.x || q.max.x < p.min.x || p.max.y < q.min.y || q.max.y < p.min.y {
        return false;
    }
    let mut common = a.clone();
    common.intersect(b);
    !common.is_empty()
}

/// A pad of copper only, with the shape of a polygon.
pub fn polygon_pad(p: &Polygon, layer: Layer, number: &str, net: Net) -> Pad {
    let (at, room) = outline::deepest(p);
    let mut shape = p.clone();
    shape.rings_mut().flatten().for_each(|p| *p = *p - at);
    let across = (room as i64 * 9 / 5).clamp(1_000, 2_000_000) as Nm;
    Pad {
        net,
        copper: Stack::Same(Copper {
            shape: PadShape::Custom { round_anchor: true, shapes: outline::solid(&shape, layer) },
            size: pt(across, across),
            offset: Pt::default(),
        }),
        ..Pad::smd(number, at, Pt::default(), LayerSet::of(&[layer]))
    }
}

impl Footprint {
    /// Copper that is drawn so that it touches a pad becomes a pad with the same number. Where it
    /// touches several with different nets, or in a library, those are joined on purpose.
    pub fn join_copper(&mut self) {
        let mut layers: Vec<Layer> =
            self.drawings.iter().flat_map(|d| d.layers.iter()).filter(|l| l.is_copper()).collect();
        layers.sort();
        layers.dedup();
        for layer in layers {
            let (drawn, rest): (Vec<Drawing>, Vec<Drawing>) = std::mem::take(&mut self.drawings)
                .into_iter()
                .partition(|d| d.layers == LayerSet::of(&[layer]));
            self.drawings = rest;
            let areas: Vec<PolySet> = drawn.iter().map(Drawing::area).collect();
            let mut all = PolySet::new();
            areas.iter().for_each(|a| all.append(a.clone()));
            all.simplify();
            for shape in all.polygons {
                let own = PolySet { polygons: vec![shape] };
                let (numbers, nets) = self.touched(&own, layer);
                if let ([number, others @ ..], [net]) = (numbers.as_slice(), nets.as_slice())
                    && (others.is_empty() || *net != 0)
                {
                    let pad = polygon_pad(&own.polygons[0], layer, number, *net);
                    self.pads.push(pad);
                    continue;
                }
                let here = drawn.iter().zip(&areas).filter(|(_, a)| touch(a, &own));
                self.drawings.extend(here.map(|(d, _)| d.clone()));
                let group = numbers.join(", ");
                if numbers.len() > 1 && !self.net_ties.contains(&group) {
                    self.net_ties.push(group);
                }
            }
        }
    }

    /// The numbers and the nets of the pads that some copper touches.
    fn touched(&self, area: &PolySet, layer: Layer) -> (Vec<String>, Vec<Net>) {
        let on = |p: &&Pad| {
            !p.number.is_empty() && p.layers.contains(layer) && touch(area, &p.area_on(layer))
        };
        let pads = self.pads.iter().filter(on);
        let (mut numbers, mut nets): (Vec<String>, Vec<Net>) =
            pads.map(|p| (p.number.clone(), p.net)).unzip();
        numbers.sort();
        numbers.dedup();
        nets.sort_unstable();
        nets.dedup();
        (numbers, nets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::Geometry;

    #[test]
    fn drawn_copper_joins_its_pad() {
        let at = |x: i32| pt(x * 1_000_000, 0);
        let pad =
            |n: &str, x| Pad::smd(n, at(x), pt(1_000_000, 1_000_000), LayerSet::of(&[Layer::F_CU]));
        let line = |a, b| Drawing::line(Geometry::Line(at(a), at(b)), 200_000, Layer::F_CU);
        let mut f = Footprint {
            pads: vec![pad("1", 0), pad("2", 10), pad("3", 20)],
            // The first two hang together and touch one pad, the third joins two, the last none.
            drawings: vec![line(0, 2), line(2, 4), line(10, 20), line(6, 7)],
            ..Footprint::default()
        };
        f.join_copper();
        let numbers: Vec<&str> = f.pads.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["1", "2", "3", "1"]);
        assert_eq!((f.drawings.len(), f.net_ties.as_slice()), (2, &["2, 3".to_owned()][..]));
        assert!(f.pads[3].area_on(Layer::F_CU).contains(at(4)));
        // Pads of one net are only joined by it.
        f.pads.iter_mut().for_each(|p| p.net = 5);
        f.net_ties.clear();
        f.join_copper();
        assert_eq!((f.pads.len(), f.pads[4].net, f.net_ties.len()), (5, 5, 0));
    }
}
