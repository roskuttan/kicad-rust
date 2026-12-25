//! Which layer of ours each of theirs is.

use crate::document::Document;
use crate::record::Record;
use ecad_geom::Nm;
use ecad_import::board::{Layer, LayerDef, LayerKind, LayerSet};
use ecad_import::{Level, Report};
use std::collections::BTreeSet;

pub mod number {
    pub const TOP: u32 = 1;
    pub const BOTTOM: u32 = 2;
    pub const EDGE: u32 = 10;
    /// All copper layers.
    pub const MULTI: u32 = 11;
    pub const MECHANICAL: u32 = 15;
    pub const MODEL: u32 = 19;
    pub const INNER: std::ops::RangeInclusive<u32> = 21..=52;
    /// The body of a part, the parts of its pins that touch the board, and its marks.
    pub const BODY: u32 = 99;
    pub const LEADS: u32 = 100;
    pub const MARKS: u32 = 101;
}

/// What the solder mask leaves open around pads where a file says nothing: 4 mil.
const MASK: Nm = 101_600;

#[derive(Clone, Debug, Default)]
pub struct Layers {
    pub defs: Vec<LayerDef>,
    pub mask_margin: Nm,
    /// Their numbers of the inner layers, from front to back.
    inner: Vec<u32>,
    mechanical: Option<Layer>,
}

impl Layers {
    pub fn read(d: &Document, report: &mut Report) -> Layers {
        let mut l = Layers { mask_margin: MASK, ..Layers::default() };
        let mut names: Vec<(u32, String, bool)> = Vec::new();
        let mut inner = BTreeSet::new();
        for line in d.lines("layers") {
            let r = Record::new(line);
            let Ok(n) = r.text(0).parse::<u32>() else { continue };
            // Visible and set up. Old files have layers set up that boards do not have.
            if number::INNER.contains(&n) && r.yes(3) && r.yes(5) {
                inner.insert(n);
            }
            if n == 7
                && let Some(margin) = r.length(6)
            {
                l.mask_margin = margin.clamp(0, 5_000_000);
            }
            names.push((n, r.text(1).to_owned(), r.text(7) == "Plane"));
        }
        let mut mechanical = false;
        for line in d.shapes.iter().flat_map(|s| s.split("#@$")) {
            let r = Record::new(line);
            let layer = match r.kind() {
                "TRACK" | "ARC" | "COPPERAREA" => r.text(2),
                "SOLIDREGION" | "DIMENSION" => r.text(1),
                "RECT" | "CIRCLE" => r.text(5),
                "PAD" => r.text(6),
                "TEXT" => r.text(7),
                _ => continue,
            };
            let layer = layer.parse().unwrap_or(0);
            mechanical |= layer == number::MECHANICAL;
            if number::INNER.contains(&layer) {
                inner.insert(layer);
            }
        }
        l.inner = inner.into_iter().take(30).collect();
        let place = |i: usize| Layer::from_name(&format!("In{}.Cu", i + 1));
        l.defs.push(LayerDef { layer: Layer::F_CU, name: None, kind: LayerKind::Signal });
        for (i, n) in l.inner.iter().enumerate() {
            let known = names.iter().find(|k| k.0 == *n);
            let own = known.map(|k| k.1.as_str()).filter(|n| !n.starts_with("Inner"));
            let plane = known.is_some_and(|k| k.2);
            l.defs.extend(place(i).map(|layer| LayerDef {
                layer,
                name: own.map(str::to_owned),
                kind: if plane { LayerKind::Power } else { LayerKind::Signal },
            }));
        }
        if l.inner.len() % 2 == 1
            && let Some(layer) = place(l.inner.len())
        {
            let text = "KiCad needs an even number of copper layers, so an empty one was added";
            report.item(Level::Changed, text, layer.name());
            l.defs.push(LayerDef { layer, name: None, kind: LayerKind::Signal });
        }
        l.defs.push(LayerDef { layer: Layer::B_CU, name: None, kind: LayerKind::Signal });
        if let Some(layer) = Layer::from_name("User.1").filter(|_| mechanical) {
            let name = Some("Mechanical".to_owned());
            l.defs.push(LayerDef { layer, name, kind: LayerKind::User });
            l.mechanical = Some(layer);
        }
        l
    }

    /// `None` for all copper layers at once, and for what has no place here.
    pub fn get(&self, layer: u32) -> Option<Layer> {
        Some(match layer {
            number::TOP => Layer::F_CU,
            number::BOTTOM => Layer::B_CU,
            3 => Layer::F_SILK,
            4 => Layer::B_SILK,
            5 => Layer::F_PASTE,
            6 => Layer::B_PASTE,
            7 => Layer::F_MASK,
            8 => Layer::B_MASK,
            number::EDGE => Layer::EDGE,
            12 => Layer::DWGS,
            13 => Layer::F_FAB,
            14 => Layer::B_FAB,
            number::MECHANICAL => self.mechanical?,
            number::BODY | number::LEADS | number::MARKS => Layer::F_FAB,
            _ => {
                let at = self.inner.iter().position(|n| *n == layer)?;
                return Layer::from_name(&format!("In{}.Cu", at + 1));
            }
        })
    }

    /// The layers a drawing is on. Empty for what has no place here.
    pub fn all(&self, layer: u32) -> Vec<Layer> {
        match layer {
            number::MULTI => self.copper().iter().collect(),
            _ => self.get(layer).into_iter().collect(),
        }
    }

    pub fn copper(&self) -> LayerSet {
        self.defs.iter().map(|d| d.layer).filter(|l| l.is_copper()).collect()
    }
}
