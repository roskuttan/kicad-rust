//! What most boards need once all of their things are there.

use crate::board::*;
use crate::{Level, Report};
use ecad_geom::Chain;
use ecad_poly::PolySet;
use std::collections::HashSet;

/// For areas that only keep poured copper away.
pub const NO_COPPER: Keepout =
    Keepout { tracks: false, vias: false, pads: false, copper: true, footprints: false };

impl Zone {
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
}

impl Board {
    /// Makes ids and designators differ from each other.
    pub fn name_parts(&mut self, report: &mut Report) {
        let mut keys = HashSet::new();
        let real = |f: &Footprint| !f.board_only;
        let given = self.footprints.iter().filter(|f| real(f));
        let mut taken: HashSet<String> = given.map(|f| f.reference().to_owned()).collect();
        let mut twice = HashSet::new();
        let mut number = 0;
        for (i, f) in self.footprints.iter_mut().enumerate() {
            if !keys.insert(f.key.clone()) {
                f.key = format!("{} {i}", f.key);
                keys.insert(f.key.clone());
            }
            let own = f.reference().to_owned();
            if real(f) && !own.is_empty() {
                if !twice.insert(own.clone()) {
                    let text = "Designators that several parts have, in the original too";
                    report.item(Level::Info, text, own);
                }
                continue;
            }
            // Those of holes are ours, so they give way.
            if !real(f) && taken.insert(own.clone()) {
                continue;
            }
            let start = own.trim_end_matches(|c: char| c.is_ascii_digit());
            let start = if start.is_empty() { "UNK" } else { start };
            let free = loop {
                number += 1;
                let name = format!("{start}{number}");
                if taken.insert(name.clone()) {
                    break name;
                }
            };
            if real(f) {
                let text = "Parts without a designator got one";
                report.item(Level::Info, text, free.as_str());
            }
            f.fields[0].text.text = free;
        }
    }
}
