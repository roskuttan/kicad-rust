//! Copper areas and regions.

use super::Converter;
use super::layers::number;
use crate::path::{Path, area};
use crate::record::Record;
use ecad_geom::{Chain, Nm};
use ecad_import::board::*;
use ecad_import::{Level, Report};
use ecad_poly::{Corners, PolySet};
use std::collections::HashSet;

/// Nothing thinner than this is poured.
const THINNEST: Nm = 30_000;

/// Poured copper is this much too near to round things, as the file has few digits.
const ROUNDING: Nm = 4_000;

/// The order in which each zone was poured.
pub type Pours = Vec<(i64, usize)>;

pub const NO_COPPER: Keepout =
    Keepout { tracks: false, vias: false, pads: false, copper: true, footprints: false };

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
        copper.inflate(-ROUNDING, Corners::ChamferAll, 5_000);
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

    /// A region that is more than a drawing. Says whether it is one.
    pub fn region(&mut self, r: &Record<'a>) -> bool {
        let layer: u32 = r.text(1).parse().unwrap_or(0);
        let kind = r.text(4).to_ascii_lowercase();
        let Some(on) = self.layers.get(layer).filter(|l| l.is_copper()) else { return false };
        let is_teardrop = r.text(6) == "1" && layer != number::MULTI;
        if kind == "npth" || (kind != "cutout" && !is_teardrop) {
            return false;
        }
        let path = Path::read(r.text(3));
        let outline = path.outlines(self.origin);
        if outline.is_empty() {
            return true;
        }
        let zone = if kind == "cutout" {
            let zone = Zone::new(outline, LayerSet::of(&[on]));
            Zone { keepout: Some(NO_COPPER), ..zone }
        } else {
            teardrop(outline, path.area(self.origin), on, self.net(r.text(2)))
        };
        self.board.zones.push(zone);
        true
    }
}

/// A smooth end of a track, as KiCad has them.
pub fn teardrop(outline: Vec<Chain>, mut area: PolySet, layer: Layer, net: Net) -> Zone {
    area.fracture();
    Zone {
        name: "$teardrop_padvia$".to_owned(),
        net,
        teardrop: true,
        connect: Connect::Solid,
        clearance: 0,
        min_thickness: 0,
        priority: u32::MAX,
        islands: Islands::Keep,
        fills: area.polygons.into_iter().map(|p| (layer, p.outline)).collect(),
        ..Zone::new(outline, LayerSet::of(&[layer]))
    }
}

/// Poured areas of a net without anything else have no copper, and are there to keep that of
/// others away.
pub fn empty(b: &mut Board, report: &mut Report) {
    let pads = b.footprints.iter().flat_map(|f| f.pads.iter().map(|p| p.net));
    let tracks = b.tracks.iter().map(|t| t.net).chain(b.vias.iter().map(|v| v.net));
    let used: HashSet<Net> = pads.chain(tracks).collect();
    for z in b.zones.iter_mut().filter(|z| z.empty && !used.contains(&z.net)) {
        z.keepout = Some(NO_COPPER);
        let text = "Copper areas of nets without pads only keep other copper away. They are now areas where no copper is poured";
        let net = b.nets.get(z.net).map_or("", |n| n.as_str());
        report.item(Level::Changed, text, net);
        (z.net, z.priority) = (0, 0);
    }
}

/// Of zones that overlap, the one that was poured first has the copper.
pub fn rank(b: &mut Board, mut pours: Pours) {
    pours.sort_unstable();
    for (rank, (_, zone)) in pours.iter().rev().enumerate() {
        b.zones[*zone].priority = rank as u32;
    }
}
