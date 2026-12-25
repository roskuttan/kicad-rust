//! Copper drawn into parts. What touches a pad becomes a part of that pad.

use super::Converter;
use ecad_geom::{Geometry, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::outline;
use ecad_poly::{PolySet, Polygon};

/// Copper of a part as it was drawn, in the part's own frame.
pub struct Loose {
    pub part: usize,
    pub layer: Layer,
    pub net: Net,
    pub area: PolySet,
    pub drawing: Drawing,
}

/// All copper of a part on one layer that is connected by itself.
struct Piece {
    part: usize,
    layer: Layer,
    net: Net,
    shape: Polygon,
    drawings: Vec<Drawing>,
}

impl Piece {
    /// Puts together what touches.
    fn all(mut rest: Vec<Loose>) -> Vec<Piece> {
        let mut pieces = Vec::new();
        while let Some(first) = rest.first() {
            let (part, layer) = (first.part, first.layer);
            let (same, others): (Vec<_>, Vec<_>) =
                rest.into_iter().partition(|l| (l.part, l.layer) == (part, layer));
            rest = others;
            let mut all = PolySet::new();
            same.iter().for_each(|l| all.append(l.area.clone()));
            all.simplify();
            for shape in all.polygons {
                let own = PolySet { polygons: vec![shape.clone()] };
                let inside = |l: &&Loose| match &l.drawing.geometry {
                    Geometry::Line(a, _) => own.contains(*a),
                    Geometry::Arc(a) => own.contains(a.start),
                    _ => touch(&l.area, &own),
                };
                let here: Vec<&Loose> = same.iter().filter(inside).collect();
                let net = here.iter().map(|l| l.net).find(|n| *n != 0).unwrap_or(0);
                let drawings = here.into_iter().map(|l| l.drawing.clone()).collect();
                pieces.push(Piece { part, layer, net, shape, drawings });
            }
        }
        pieces
    }
}

/// A pad as copper on one layer: its number, its net and its shape.
type OnLayer = (String, Net, PolySet);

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
        net,
        copper: Stack::Same(Copper {
            shape: PadShape::Custom { round_anchor: true, shapes: outline::solid(&shape, layer) },
            size: pt(across, across),
            offset: Pt::default(),
        }),
        ..Pad::smd(number, at, Pt::default(), LayerSet::of(&[layer]))
    }
}

impl Converter<'_> {
    /// Copper and vias that touch a pad become pads too, and then others can touch those. The
    /// rest is only drawn.
    pub fn join_copper(&mut self) {
        let mut pieces = Piece::all(std::mem::take(&mut self.loose));
        let mut vias = std::mem::take(&mut self.loose_vias);
        loop {
            let before = pieces.len() + vias.len();
            pieces.retain(|p| !self.join(p));
            vias.retain(|(part, via)| !self.join_via(*part, via));
            if pieces.len() + vias.len() == before {
                break;
            }
        }
        for p in pieces {
            self.leave(p);
        }
        for (part, via) in vias {
            if self.doc.library {
                // Footprints of libraries have no vias, so these are pads without a pin.
                let f = &mut self.board.footprints[part];
                f.pads.push(via_pad(&via, f.local(via.position), String::new()));
            } else {
                self.board.vias.push(via);
            }
        }
    }

    /// Makes a piece a pad if it touches one, or a tie if it touches several. Says whether that is
    /// done.
    fn join(&mut self, piece: &Piece) -> bool {
        let f = &mut self.board.footprints[piece.part];
        let own = PolySet { polygons: vec![piece.shape.clone()] };
        let on_layer = |p: &Pad| (p.number.clone(), p.net, p.area_on(piece.layer));
        let touched: Vec<OnLayer> =
            f.pads.iter().map(on_layer).filter(|p| touch(&own, &p.2)).collect();
        if touched.is_empty() {
            return false;
        }
        let mut more = own;
        touched.iter().for_each(|t| more.subtract(&t.2));
        if more.area() < 1e6 {
            // The pads cover it already.
            return true;
        }
        let mut numbers: Vec<&str> =
            touched.iter().map(|t| t.0.as_str()).filter(|n| !n.is_empty()).collect();
        numbers.sort();
        numbers.dedup();
        let net = touched[0].1;
        let one_net = touched.iter().all(|t| t.1 == net);
        match numbers.first() {
            Some(number) if one_net && (net != 0 || numbers.len() == 1) => {
                f.pads.push(polygon_pad(&piece.shape, piece.layer, number, net));
            }
            _ => {
                f.drawings.extend(piece.drawings.iter().cloned());
                let group = numbers.join(", ");
                if numbers.len() > 1 && !f.net_ties.contains(&group) {
                    f.net_ties.push(group);
                }
            }
        }
        true
    }

    /// Draws a piece that touches no pad.
    fn leave(&mut self, piece: Piece) {
        let f = &mut self.board.footprints[piece.part];
        if piece.net == 0 {
            f.drawings.extend(piece.drawings);
            return;
        }
        // It only belongs to its net, so it goes to the board.
        for mut d in piece.drawings {
            d.geometry = ecad_import::map_geometry(&d.geometry, &|p| f.global(p));
            d.net = piece.net;
            self.board.drawings.push(d);
        }
    }

    /// Makes a via under a pad, for heat, a pad with a hole. Says whether that is done.
    fn join_via(&mut self, part: usize, via: &Via) -> bool {
        let f = &mut self.board.footprints[part];
        let at = f.local(via.position);
        let under = |p: &&Pad| {
            let on = |l: Layer| p.layers.contains(l) && p.area_on(l).contains(at);
            !p.number.is_empty() && p.net == via.net && (on(Layer::F_CU) || on(Layer::B_CU))
        };
        let Some(pad) = f.pads.iter().find(under).filter(|_| via.sizes.is_empty()) else {
            return false;
        };
        let number = pad.number.clone();
        f.pads.push(via_pad(via, at, number));
        true
    }
}

fn via_pad(via: &Via, at: Pt, number: String) -> Pad {
    let mut layers = LayerSet::ALL_COPPER;
    for (tented, mask) in [(via.tented.0, Layer::F_MASK), (via.tented.1, Layer::B_MASK)] {
        if tented == Some(false) {
            layers.insert(mask);
        }
    }
    let shape =
        Copper { shape: PadShape::Circle, size: pt(via.size, via.size), offset: Pt::default() };
    Pad {
        kind: PadKind::ThroughHole,
        hole: Some(Hole { size: pt(via.hole, via.hole), slot: false }),
        net: via.net,
        copper: Stack::Same(shape),
        connect: Some(Connect::Solid),
        ..Pad::smd(number, at, Pt::default(), layers)
    }
}
