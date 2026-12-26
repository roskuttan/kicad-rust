//! Copper areas, planes, teardrops, and areas that forbid something.

use super::Converter;
use super::draw::{self, ERROR, length, place};
use crate::design::{Drop, Piece, Plane, Point, Pour, PourKind, Shape};
use ecad_geom::{Chain, Nm, Vec2};
use ecad_import::board::*;
use ecad_import::{Level, NO_COPPER, outline};
use ecad_poly::PolySet;
use std::collections::HashMap;

/// Nothing thinner than this is poured, if the file does not say a width.
const THINNEST: Nm = 100_000;

impl Converter<'_> {
    pub fn pours(&mut self) {
        let design = self.design;
        let by_name: HashMap<&str, &Pour> = design
            .pours
            .iter()
            .filter(|p| p.kind != PourKind::Spokes)
            .map(|p| (p.name.as_str(), p))
            .collect();
        // Holes belong to copper, and copper belongs to a border.
        let border_of = |p: &Pour| -> Option<String> {
            let mut at = p;
            for _ in 0..4 {
                if at.kind == PourKind::Border {
                    return Some(at.name.clone());
                }
                at = by_name.get(at.owner.as_deref()?)?;
            }
            None
        };
        let mut parts: HashMap<String, Vec<&Pour>> = HashMap::new();
        for p in design.pours.iter().filter(|p| p.kind != PourKind::Border) {
            match border_of(p) {
                Some(name) => parts.entry(name).or_default().push(p),
                None => {
                    let text = "Poured copper that belongs to no area";
                    self.report.item(Level::Lost, text, p.name.as_str());
                }
            }
        }
        let is_poured = design.pours.iter().any(|p| p.kind == PourKind::Poured);
        for border in design.pours.iter().filter(|p| p.kind == PourKind::Border) {
            let Some((first, holes)) = border.pieces.split_first() else { continue };
            let Some(layer) = self.layers.copper(first.layer) else {
                let text = "Areas to be poured on a layer without copper";
                self.report.item(Level::Lost, text, border.name.as_str());
                continue;
            };
            let Some(edge) = draw::chain(&first.shape) else {
                let text = "Copper areas without an outline";
                self.report.item(Level::Lost, text, border.name.as_str());
                continue;
            };
            let own = parts.remove(&border.name).unwrap_or_default();
            let copper = poured(&own);
            let spokes = own.iter().filter(|p| p.kind == PourKind::Spokes);
            let spokes = spokes.flat_map(|p| &p.pieces).map(|p| length(p.width));
            let spoke = spokes.filter(|w| *w > 1_000).max();
            let usual = Some(length(design.spokes.0)).filter(|w| *w > 0 && own.is_empty());
            let edges = [edge].into_iter().chain(holes.iter().filter_map(|h| draw::chain(&h.shape)));
            let width = Some(length(first.width)).filter(|w| *w > 0);
            self.board.zones.push(Zone {
                net: self.net(border.net.as_ref()),
                clearance: 0,
                min_thickness: width.unwrap_or(THINNEST).max(25_400),
                connect: if spoke.or(usual).is_some() { Connect::Thermal } else { Connect::Solid },
                spoke_width: spoke.or(usual).or(width).unwrap_or(250_000).max(width.unwrap_or(0)),
                // For now. The strongest one gets the highest number later.
                priority: border.priority.max(0) as u32,
                empty: copper.is_empty() && is_poured,
                fills: copper.polygons.into_iter().map(|p| (layer, p.outline)).collect(),
                ..Zone::new(edges.collect(), LayerSet::of(&[layer]))
            });
        }
    }

    /// Here the largest number is the strongest, and areas of the same number go by their copper.
    pub fn rank(&mut self) {
        let is_copper = |z: &&mut Zone| z.keepout.is_none() && !z.teardrop;
        let given: Vec<u32> =
            self.board.zones.iter_mut().filter(is_copper).map(|z| z.priority).collect();
        self.board.rank_zones();
        let most = self.board.zones.iter().filter(|z| !z.teardrop).map(|z| z.priority).max();
        let step = most.unwrap_or(0) + 1;
        let weakest = given.iter().copied().max().unwrap_or(0);
        let mut levels = given.clone();
        levels.sort_unstable();
        levels.dedup();
        if weakest == 0 || levels.len() < 2 {
            return;
        }
        for (z, own) in self.board.zones.iter_mut().filter(is_copper).zip(given) {
            let above = levels.iter().filter(|l| **l > own).count() as u32;
            z.priority += above * step;
        }
    }

    /// Layers that are all copper but for what is cut out of them.
    pub fn planes(&mut self) {
        let design = self.design;
        let mut edge: Vec<Chain> = Vec::new();
        let board = design.items.iter().filter(|i| i.kind == crate::design::ItemKind::Board);
        for p in board.flat_map(|i| &i.pieces) {
            edge.extend(draw::chain(&p.shape));
        }
        // The outline is the largest one, and all others are holes.
        edge.sort_by(|a, b| b.signed_area().abs().total_cmp(&a.signed_area().abs()));
        for (n, l) in design.layers.iter().filter(|l| l.1.plane == Plane::Negative) {
            let Some(layer) = self.layers.copper(*n) else { continue };
            let [name] = &l.nets[..] else {
                let text = "Planes whose net is not clear";
                self.report.item(Level::Lost, text, l.name.as_str());
                continue;
            };
            if edge.is_empty() {
                continue;
            }
            self.board.zones.push(Zone {
                net: self.net(Some(name)),
                clearance: 0,
                min_thickness: THINNEST,
                priority: u32::from(u8::MAX),
                ..Zone::new(edge.clone(), LayerSet::of(&[layer]))
            });
        }
    }

    fn copper_of(&self, layer: i32) -> LayerSet {
        match self.layers.copper(layer) {
            Some(l) => LayerSet::of(&[l]),
            None if layer == 0 => self.board.copper_set(),
            None => LayerSet::default(),
        }
    }

    pub fn keepout(&mut self, p: &Piece, name: &str) -> Option<Zone> {
        let edge = draw::chain(&p.shape)?;
        let layers = self.copper_of(p.layer);
        if layers.iter().next().is_none() {
            let text = "Areas that forbid something on a layer without copper";
            self.report.item(Level::Lost, text, name);
            return None;
        }
        let l = p.limits;
        if let Some(height) = l.height {
            let text = "Areas that limit the height of parts. They only have their names now";
            let what = format!("{name}, {} mm", ecad_geom::format_mm(length(height)));
            self.report.item(Level::Lost, text, what);
        }
        if l.tests {
            self.report.item(Level::Lost, "Areas that forbid test points", name);
        }
        let keepout = Keepout {
            tracks: l.tracks,
            vias: l.vias,
            pads: false,
            copper: l.copper,
            footprints: l.parts,
        };
        let name = if name.is_empty() { "Keepout" } else { name }.to_owned();
        Some(Zone { name, keepout: Some(keepout), ..Zone::new(vec![edge], layers) })
    }

    /// An area that poured copper leaves free.
    pub fn without_copper(&mut self, p: &Piece) -> Option<Zone> {
        let edge = draw::chain(&p.shape)?;
        let layers = self.copper_of(p.layer);
        layers.iter().next()?;
        let name = "Cutout".to_owned();
        Some(Zone { name, keepout: Some(NO_COPPER), ..Zone::new(vec![edge], layers) })
    }

    /// The wide end of a track at a via or pad. Its size counts in hundredths of what it leads to.
    pub fn teardrop(
        &mut self,
        at: &Point,
        to: &Point,
        drop: Drop,
        width: Nm,
        layer: Layer,
        net: Net,
    ) {
        let own = self.size_at(at, layer);
        let Some(size) = own.filter(|s| *s > width) else { return };
        let size = f64::from(size);
        let way = to.at - at.at;
        let far = way.length();
        let long = (size * drop.length / 100.0).min(far);
        let wide = size * drop.width / 100.0;
        if far < 1.0 || long <= size / 2.0 || wide <= f64::from(width) {
            return;
        }
        let along = way.scaled(1.0 / far);
        let across = Vec2::new(-along.y, along.x);
        let point = |l: f64, w: f64| place(at.at + along.scaled(l) + across.scaled(w));
        let (narrow, wide) = (f64::from(width) / 2.0, wide / 2.0);
        let edge = vec![point(long, narrow), point(long, -narrow), point(0.0, -wide), point(0.0, wide)];
        let mut area = PolySet::new();
        area.push(edge.clone());
        area.simplify();
        let outline = vec![Chain::from_points(edge)];
        self.board.zones.push(Zone::teardrop(outline, area, layer, net));
    }

    /// How wide the via or pad at the end of a track is.
    fn size_at(&self, p: &Point, layer: Layer) -> Option<Nm> {
        let at = place(p.at);
        if let Some(name) = &p.via {
            let kind = self.design.vias.iter().find(|v| v.name == *name)?;
            // Rows above are for masks and planes.
            let rows = kind.stack.rows.iter().filter(|r| r.size > 0.0 && r.layer <= self.design.copper);
            return rows.map(|r| length(r.size)).max();
        }
        self.pads_at.get(&at)?.iter().find(|(l, _)| l.contains(layer)).map(|(_, s)| *s)
    }
}

/// The copper of an area as it was poured.
fn poured(all: &[&Pour]) -> PolySet {
    let of = |kind: PourKind| all.iter().filter(move |p| p.kind == kind);
    let mut copper = PolySet::new();
    // Each piece of copper only has its own holes, as another one can lie in them.
    let mut holes: HashMap<&str, Vec<&Piece>> = HashMap::new();
    for h in of(PourKind::Hole) {
        holes.entry(h.owner.as_deref().unwrap_or_default()).or_default().extend(&h.pieces);
    }
    for p in of(PourKind::Poured) {
        let mut own = PolySet::new();
        p.pieces.iter().for_each(|p| own.append(draw::area(&p.shape)));
        own.simplify();
        let cut = holes.get(p.name.as_str()).into_iter().flatten();
        let mut cuts = PolySet::new();
        cut.for_each(|h| cuts.append(draw::area(&h.shape)));
        if !cuts.is_empty() {
            cuts.simplify();
            own.subtract(&cuts);
        }
        // The pen that draws it goes along its edge. Curves become lines that may come nearer to
        // other copper by this much, and that is taken off here so that the distances still hold.
        let pen = p.pieces.iter().map(|p| length(p.width)).max().unwrap_or(0);
        if pen / 2 > ERROR as Nm {
            own.inflate(pen / 2 - ERROR as Nm, ecad_poly::Corners::RoundAll, ERROR as Nm);
        }
        copper.append(own);
    }
    if copper.is_empty() {
        return copper;
    }
    for p in of(PourKind::Spokes).flat_map(|p| &p.pieces).filter(|p| p.width > 1_000.0) {
        if let Shape::Path { corners, .. } = &p.shape {
            for g in draw::steps(corners, false) {
                copper.append(outline::stroke(&g, length(p.width)));
            }
        }
    }
    copper.simplify();
    copper.fracture();
    copper
}
