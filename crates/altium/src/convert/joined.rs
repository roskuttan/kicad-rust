//! Copper drawn into parts. What touches a pad becomes a part of that pad.

use super::Converter;
use ecad_geom::{Angle, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::outline;
use ecad_poly::{PolySet, Polygon};

/// A piece of copper of a part, in the part's own frame.
pub struct Loose {
    pub part: usize,
    pub layer: Layer,
    pub net: Net,
    pub area: PolySet,
}

fn touch(a: &PolySet, b: &PolySet) -> bool {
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
        number: number.to_owned(),
        kind: PadKind::Smd,
        position: at,
        angle: Angle::ZERO,
        layers: LayerSet::of(&[layer]),
        hole: None,
        net,
        copper: Stack::Same(Copper {
            shape: PadShape::Custom { round_anchor: true, shapes: outline::solid(&shape, layer) },
            size: pt(across, across),
            offset: Pt::default(),
        }),
        mask_margin: None,
        paste_margin: None,
        clearance: None,
        connect: None,
        thermal: None,
        unconnected: Unconnected::Keep,
        die_length: 0,
        die_delay: 0.0,
        pin_name: String::new(),
        pin_kind: String::new(),
    }
}

impl Converter<'_> {
    pub fn join_copper(&mut self) {
        let mut rest = std::mem::take(&mut self.loose);
        while let Some(first) = rest.first() {
            let (part, layer) = (first.part, first.layer);
            let (same, others): (Vec<_>, Vec<_>) =
                rest.into_iter().partition(|l| (l.part, l.layer) == (part, layer));
            rest = others;
            let mut all = PolySet::new();
            same.iter().for_each(|l| all.append(l.area.clone()));
            all.simplify();
            let pads: Vec<(String, Net, PolySet)> = self.board.footprints[part]
                .pads
                .iter()
                .map(|p| (p.number.clone(), p.net, p.area_on(layer)))
                .filter(|p| !p.2.is_empty())
                .collect();
            for p in all.polygons {
                let own = PolySet { polygons: vec![p.clone()] };
                let touched: Vec<&(String, Net, PolySet)> =
                    pads.iter().filter(|q| touch(&own, &q.2)).collect();
                let mut more = own.clone();
                touched.iter().for_each(|t| more.subtract(&t.2));
                if more.area() < 1e6 {
                    // The pads cover it already.
                    continue;
                }
                let net =
                    same.iter().find(|l| l.net != 0 && touch(&l.area, &own)).map_or(0, |l| l.net);
                self.join(part, layer, &p, net, &touched);
            }
        }
        for (part, via) in std::mem::take(&mut self.loose_vias) {
            self.join_via(part, via);
        }
    }

    fn join(
        &mut self,
        part: usize,
        layer: Layer,
        p: &Polygon,
        net: Net,
        touched: &[&(String, Net, PolySet)],
    ) {
        let mut numbers: Vec<&str> =
            touched.iter().map(|t| t.0.as_str()).filter(|n| !n.is_empty()).collect();
        numbers.sort();
        numbers.dedup();
        let one_net = touched.windows(2).all(|w| w[0].1 == w[1].1);
        let f = &mut self.board.footprints[part];
        match (touched.first(), numbers.first()) {
            (Some(pad), Some(number)) if one_net && (pad.1 != 0 || numbers.len() == 1) => {
                f.pads.push(polygon_pad(p, layer, number, pad.1));
            }
            (None, _) if net != 0 => {
                // It only belongs to its net, so it goes to the board.
                for mut d in outline::solid(p, layer) {
                    d.geometry = ecad_import::map_geometry(&d.geometry, &|p| f.global(p));
                    d.net = net;
                    self.board.drawings.push(d);
                }
            }
            _ => {
                f.drawings.extend(outline::solid(p, layer));
                let group = numbers.join(", ");
                if numbers.len() > 1 && !f.net_ties.contains(&group) {
                    f.net_ties.push(group);
                }
            }
        }
    }

    /// A via under a pad, for heat, is a pad with a hole. Others are vias of the board.
    fn join_via(&mut self, part: usize, via: Via) {
        let f = &mut self.board.footprints[part];
        let at = f.local(via.position);
        let under = |p: &&Pad| {
            let l = if p.layers.contains(Layer::F_CU) { Layer::F_CU } else { Layer::B_CU };
            !p.number.is_empty() && p.net == via.net && p.area_on(l).contains(at)
        };
        let Some(pad) = f.pads.iter().find(under).filter(|_| via.sizes.is_empty()) else {
            return self.board.vias.push(via);
        };
        let mut layers = LayerSet::ALL_COPPER;
        if via.tented.0 == Some(false) {
            layers.insert(Layer::F_MASK);
        }
        if via.tented.1 == Some(false) {
            layers.insert(Layer::B_MASK);
        }
        let pad = Pad {
            number: pad.number.clone(),
            kind: PadKind::ThroughHole,
            position: at,
            angle: Angle::ZERO,
            layers,
            hole: Some(Hole { size: pt(via.hole, via.hole), slot: false }),
            net: via.net,
            copper: Stack::Same(Copper {
                shape: PadShape::Circle,
                size: pt(via.size, via.size),
                offset: Pt::default(),
            }),
            mask_margin: None,
            paste_margin: None,
            clearance: None,
            connect: Some(Connect::Solid),
            thermal: None,
            unconnected: Unconnected::Keep,
            die_length: 0,
            die_delay: 0.0,
            pin_name: String::new(),
            pin_kind: String::new(),
        };
        f.pads.push(pad);
    }
}
