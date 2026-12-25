//! Copper areas and regions.

use super::Converter;
use super::layers::number;
use crate::path::{Path, area};
use crate::record::Record;
use ecad_geom::Nm;
use ecad_import::Level;
use ecad_import::board::*;
use ecad_poly::PolySet;

/// Nothing thinner than this is poured.
const THINNEST: Nm = 30_000;

/// The copper of an area as it was poured: outlines with their holes, all as paths. `None` if the
/// file says nothing about it.
fn poured(text: &str) -> Option<Vec<Vec<String>>> {
    let all: Vec<Vec<String>> = serde_json::from_str(text).ok()?;
    // An empty list is an area that was never poured, but one with nothing in it was.
    (!all.is_empty()).then_some(all)
}

impl<'a> Converter<'a> {
    pub fn copper_area(&mut self, r: &Record<'a>) {
        let layers: Vec<Layer> = self.on(r, 2).into_iter().filter(|l| l.is_copper()).collect();
        let net = self.net(r.text(3));
        let outlines = Path::read(r.text(4)).outlines(self.origin);
        if layers.is_empty() || outlines.is_empty() {
            let text = "Copper areas without an outline";
            self.report.item(Level::Lost, text, r.text(3));
            return;
        }
        let clearance = r.length(5).unwrap_or(0).max(0);
        let width = r.length(1).unwrap_or(0).max(THINNEST);
        let fill = poured(r.text(10));
        let mut copper = PolySet::new();
        for shape in fill.iter().flatten() {
            let rings = shape.iter().flat_map(|p| Path::read(p).outlines(self.origin));
            copper.append(area(rings.map(|c| c.flat(5_000.0))));
        }
        copper.fracture();
        if r.text(6) == "none" {
            let text =
                "Copper areas that are set to have no copper stay empty until they are filled";
            self.report.item(Level::Info, text, r.text(3));
        }
        for layer in layers {
            let order = r.number(13).unwrap_or(0.0) as i64;
            self.pours.push((order, self.board.zones.len()));

            self.board.zones.push(Zone {
                net,
                clearance,
                min_thickness: width,
                connect: if r.text(8) == "direct" { Connect::Solid } else { Connect::Thermal },
                thermal_gap: clearance.max(100_000),
                spoke_width: r.length(18).unwrap_or(0).max(width),
                islands: if r.yes(9) { Islands::Keep } else { Islands::Remove },
                fills: copper.polygons.iter().map(|p| (layer, p.outline.clone())).collect(),
                empty: fill.is_some() && copper.is_empty(),
                ..Zone::new(outlines.clone(), LayerSet::of(&[layer]))
            });
        }
    }

    /// Of zones that overlap, the one that was poured first has the copper.
    pub fn rank_zones(&mut self) {
        let mut pours = std::mem::take(&mut self.pours);
        pours.sort_unstable();
        for (rank, (_, zone)) in pours.iter().rev().enumerate() {
            self.board.zones[*zone].priority = rank as u32;
        }
    }

    /// A region that is more than a drawing. Says whether it is one.
    pub fn region(&mut self, r: &Record<'a>) -> bool {
        let layer: u32 = r.text(1).parse().unwrap_or(0);
        let kind = r.text(4).to_ascii_lowercase();
        let Some(on) = self.layers.get(layer).filter(|l| l.is_copper()) else { return false };
        let teardrop = r.text(6) == "1" && layer != number::MULTI;
        if kind == "npth" || (kind != "cutout" && !teardrop) {
            return false;
        }
        let path = Path::read(r.text(3));
        let outline = path.outlines(self.origin);
        if outline.is_empty() {
            return true;
        }
        let zone = Zone::new(outline, LayerSet::of(&[on]));
        if kind == "cutout" {
            let keepout = Keepout {
                tracks: false,
                vias: false,
                pads: false,
                copper: true,
                footprints: false,
            };
            self.board.zones.push(Zone { keepout: Some(keepout), ..zone });
            return true;
        }
        let mut own = path.area(self.origin);
        own.fracture();
        let net = self.net(r.text(2));
        self.board.zones.push(Zone {
            name: "$teardrop_padvia$".to_owned(),
            net,
            teardrop: true,
            connect: Connect::Solid,
            clearance: 0,
            min_thickness: 0,
            priority: u32::MAX,
            islands: Islands::Keep,
            fills: own.polygons.into_iter().map(|p| (on, p.outline)).collect(),
            ..zone
        });
        true
    }
}
