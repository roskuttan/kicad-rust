//! Copper areas and regions.

use super::super::archive::Document;
use super::super::row::{Row, number as read_number, text, yes};
use super::super::shape::{self, MIL, POURED, mil};
use super::Converter;
use super::layers::number;
use super::rules::Book;
use crate::board::zones::teardrop;
use crate::record::Origin;
use ecad_geom::{Chain, Nm};
use ecad_import::board::*;
use ecad_import::{Level, outline};
use ecad_poly::{Corners, PolySet};
use serde_json::Value;
use std::collections::HashMap;

/// In version 2 the pen that copper is poured with has always half this width, in mil.
const PEN: f64 = 8.0;

/// Arcs are made of straight lines here, and places of poured copper are rounded, so it would be up
/// to this much too near to other things.
const ROUNDING: Nm = 4_000;

/// One piece of poured copper: the width of its line, whether it is filled, and its path.
type Piece<'a> = (f64, bool, &'a Value);

/// All poured copper of a board by the ids of the areas. `None` if nothing was poured, or if the
/// file does not have it.
pub struct Poured<'a>(Option<HashMap<String, Vec<Piece<'a>>>>);

impl<'a> Poured<'a> {
    pub fn read(doc: &'a Document) -> Poured<'a> {
        let mut all: HashMap<String, Vec<Piece>> = HashMap::new();
        for r in doc.all("POURED") {
            let own = all.entry(r.text("pourId").into_owned()).or_default();
            let mut add = |get: &dyn Fn(&str) -> Option<&'a Value>| {
                let width = get("strokeWidth").and_then(read_number).unwrap_or(0.0);
                let filled = get("fill").is_none_or(yes);
                own.extend(get("path").map(|p| (width, filled, p)));
            };
            add(&|name| r.get(name));
            for piece in r.list("pourFill") {
                add(&|name| piece.get(name));
            }
        }
        Poured((!all.is_empty()).then_some(all))
    }

    /// The copper of an area, which was poured with a pen of this width.
    fn copper(&self, id: &str, pen: Nm, origin: Origin) -> Option<PolySet> {
        let all = self.0.as_ref()?;
        let origin = Origin { x: origin.x, y: origin.y };
        let mut solid = PolySet::new();
        let mut spokes = PolySet::new();
        for (width, filled, path) in all.get(id).into_iter().flatten() {
            let path = shape::path(Some(path), POURED);
            if *filled {
                solid.append(path.area(origin));
            } else {
                for g in path.lines(origin) {
                    spokes.append(outline::stroke(&g, crate::record::length(*width)));
                }
            }
        }
        solid.inflate(pen / 2 - ROUNDING, Corners::RoundAll, 2_000);
        solid.append(spokes);
        solid.simplify();
        Some(solid)
    }
}

impl Converter<'_> {
    pub fn copper_area(&mut self, r: &Row, book: &Book, poured: &Poured) {
        let net_name = r.text("netName").into_owned();
        let layers: Vec<Layer> = self.on(r).into_iter().filter(|l| l.is_copper()).collect();
        let path = shape::path(r.get("path"), MIL);
        let outlines = outlines(path.outlines(self.origin), &path.area(self.origin));
        if layers.is_empty() || outlines.is_empty() {
            let text = "Copper areas without an outline";
            self.report.item(Level::Lost, text, net_name);
            return;
        }
        // It is a list in version 2, and has names in version 3.
        let style = r.get("pourType");
        let part = |name: &str, at: usize| style.and_then(|s| s.get(name).or_else(|| s.get(at)));
        let kind = part("pourType", 0).map(text).unwrap_or_default();
        if !matches!(kind.as_ref(), "" | "SOLID") {
            let text = "Copper areas with a grid are poured solid when they are filled anew";
            self.report.item(Level::Changed, text, net_name.as_str());
        }
        let pen = style.and_then(|s| s.get("fineness")).and_then(read_number);
        let pen = mil(pen.filter(|w| *w > 0.0).unwrap_or(PEN));
        let how = book.pouring(&r.id, &net_name, &mut self.report);
        let mut copper = poured.copper(&r.id, pen, self.origin);
        if let Some(c) = &mut copper {
            c.fracture();
        }
        let net = self.net(&net_name);
        let order = r.count("order").unwrap_or(0);
        for layer in layers {
            for outline in &outlines {
                // The first of several has all the copper.
                let first = std::ptr::eq(outline, &outlines[0]);
                let fills = copper.iter().filter(|_| first).flat_map(|c| &c.polygons);
                self.pours.push((order, self.board.zones.len()));
                self.board.zones.push(Zone {
                    name: r.text("name").into_owned(),
                    net,
                    locked: r.yes("locked"),
                    clearance: how.clearance.unwrap_or(0),
                    min_thickness: pen,
                    connect: how.connect,
                    thermal_gap: how.gap,
                    spoke_width: how.spoke.max(pen),
                    islands: if r.yes("keepIsland") { Islands::Keep } else { Islands::Remove },
                    fills: fills.map(|p| (layer, p.outline.clone())).collect(),
                    empty: copper.as_ref().is_some_and(PolySet::is_empty),
                    ..Zone::new(outline.clone(), LayerSet::of(&[layer]))
                });
            }
        }
    }

    pub fn teardrop(&mut self, r: &Row) {
        let path = shape::path(r.get("path"), MIL);
        let outline = path.outlines(self.origin);
        let net = self.net(&r.text("netName"));
        for l in self.on(r).into_iter().filter(|l| l.is_copper()) {
            if !outline.is_empty() {
                let area = path.area(self.origin);
                self.board.zones.push(teardrop(outline.clone(), area, l, net));
            }
        }
    }

    /// An area that forbids something, or that has rules of its own.
    pub fn region(&mut self, r: &Row) -> Vec<Zone> {
        let path = shape::path(r.get("path"), MIL);
        let outlines = outlines(path.outlines(self.origin), &path.area(self.origin));
        let words = r.list("prohibitType").iter().map(text);
        let mut no = Keepout::default();
        let mut planes = false;
        let mut others = Vec::new();
        for word in words {
            match word.as_ref() {
                "2" | "COMPONENT" => no.footprints = true,
                "3" | "VIA" => no.vias = true,
                "5" | "TRACK" => no.tracks = true,
                "7" | "COPPER" => no.copper = true,
                "8" | "PLANE" => planes = true,
                "6" | "FILL" => others.push("drawn copper"),
                _ => others.push("things of an unknown kind"),
            }
        }
        for o in others {
            let text = "What regions forbid and KiCad has no word for";
            self.report.item(Level::Lost, text, o);
        }
        let mut layers: LayerSet = self.on(r).into_iter().filter(|l| l.is_copper()).collect();
        if planes && !no.copper {
            no.copper = true;
            if no == (Keepout { copper: true, ..Keepout::default() }) {
                layers =
                    layers.iter().filter(|l| !matches!(*l, Layer::F_CU | Layer::B_CU)).collect();
            }
        }
        let name = r.text("name").into_owned();
        let has_rules = r.text("regionType") == "CONSTRAINT";
        if layers.is_empty() || (no == Keepout::default() && !has_rules) {
            return Vec::new();
        }
        let zone = |outline| Zone {
            name: name.clone(),
            locked: r.yes("locked"),
            keepout: Some(no.clone()),
            ..Zone::new(outline, layers)
        };
        outlines.into_iter().map(zone).collect()
    }
}

/// The outlines of each part of an area, with its holes.
fn outlines(own: Vec<Chain>, area: &PolySet) -> Vec<Vec<Chain>> {
    match (&area.polygons[..], own.len()) {
        // The exact ones have arcs.
        (_, 1) => vec![own],
        ([one], n) if one.holes.len() + 1 == n => vec![own],
        (all, _) => all.iter().map(outline::chains).collect(),
    }
}

/// Which layer a cut-out is on, for people.
pub fn is_cut(r: &Row) -> bool {
    let layer = r.count("layerId");
    r.kind == "FILL" && matches!(layer, Some(number::MULTI | number::HOLES))
}
