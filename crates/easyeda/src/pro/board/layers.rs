//! Which layer of ours each of theirs is.

use super::super::archive::Document;
use super::super::row::Row;
use super::super::shape::mil;
use ecad_import::board::{Layer, LayerDef, LayerKind, LayerSet, StackKind, StackLayer};
use ecad_import::{Level, Report};
use std::collections::{BTreeMap, BTreeSet};

pub mod number {
    use std::ops::RangeInclusive;

    pub const TOP: i64 = 1;
    pub const BOTTOM: i64 = 2;
    pub const EDGE: i64 = 11;
    /// All copper layers.
    pub const MULTI: i64 = 12;
    pub const INNER: RangeInclusive<i64> = 15..=46;
    pub const HOLES: i64 = 47;
    /// The body of a part, its marks, and those of its pins that touch the board or not.
    pub const BODY: i64 = 48;
    pub const MARKS: i64 = 49;
    pub const LEADS: i64 = 50;
    pub const FREE_LEADS: i64 = 51;
    /// Lines to pads that are not connected yet.
    pub const AIRWIRES: i64 = 57;
    /// What lies between the copper.
    pub const SUBSTRATE: i64 = 100;
}

#[derive(Clone, Debug, Default)]
pub struct Layers {
    pub defs: Vec<LayerDef>,
    /// Their numbers of the inner layers, from front to back.
    inner: Vec<i64>,
    /// Layers for drawings that have no place of their own here.
    own: BTreeMap<i64, Layer>,
}

/// Lines that say on which layer they lie.
fn is_drawn(r: &Row) -> bool {
    let kinds = [
        "LINE",
        "ARC",
        "POLY",
        "FILL",
        "POUR",
        "REGION",
        "STRING",
        "IMAGE",
        "OBJ",
        "DIMENSION",
        "TEARDROP",
        "PAD",
    ];
    kinds.contains(&r.kind.as_str())
}

fn fixed(layer: i64) -> Option<Layer> {
    Some(match layer {
        number::TOP => Layer::F_CU,
        number::BOTTOM => Layer::B_CU,
        3 => Layer::F_SILK,
        4 => Layer::B_SILK,
        5 => Layer::F_MASK,
        6 => Layer::B_MASK,
        7 => Layer::F_PASTE,
        8 => Layer::B_PASTE,
        9 => Layer::F_FAB,
        10 => Layer::B_FAB,
        number::EDGE | number::HOLES => Layer::EDGE,
        13 | 56 => Layer::DWGS,
        number::BODY..=number::FREE_LEADS => Layer::F_FAB,
        _ => return None,
    })
}

impl Layers {
    /// `board` says which inner layers there are, and all documents what is drawn on others.
    pub fn read(board: Option<&Document>, all: &[&Document], report: &mut Report) -> Layers {
        let mut names: BTreeMap<i64, (String, bool)> = BTreeMap::new();
        let mut inner = BTreeSet::new();
        let mut others = BTreeSet::new();
        for r in all.iter().flat_map(|d| &d.rows) {
            let Some(n) = r.count("layerId") else { continue };
            if r.kind == "LAYER" {
                let is_plane = r.text("layerType") == "PLANE";
                names.entry(n).or_insert_with(|| (r.text("layerName").into_owned(), is_plane));
            } else if is_drawn(r) && fixed(n).is_none() && n > 0 {
                match number::INNER.contains(&n) {
                    true => _ = inner.insert(n),
                    false => _ = others.insert(n),
                }
            }
        }
        for r in board.iter().flat_map(|d| d.all("LAYER")) {
            let used = r.yes("use") || r.count("flags").is_some_and(|f| f & 1 != 0);
            inner.extend(r.count("layerId").filter(|n| used && number::INNER.contains(n)));
        }
        others.retain(|n| !matches!(*n, number::MULTI | number::AIRWIRES));

        let mut l = Layers { inner: inner.into_iter().take(30).collect(), ..Layers::default() };
        let def = |layer, name, kind| LayerDef { layer, name, kind };
        l.defs.push(def(Layer::F_CU, None, LayerKind::Signal));
        for n in &l.inner {
            let Some(layer) = l.get(*n) else { continue };
            let (name, is_plane) = names.get(n).cloned().unwrap_or_default();
            let name = Some(name).filter(|n| !n.is_empty() && !n.starts_with("Inner"));
            let name = name.filter(|n| *n != layer.name());
            let kind = if is_plane { LayerKind::Power } else { LayerKind::Signal };
            l.defs.push(def(layer, name, kind));
        }
        if l.inner.len() % 2 == 1
            && let Some(layer) = Layer::from_name(&format!("In{}.Cu", l.inner.len() + 1))
        {
            let text = "KiCad needs an even number of copper layers, so an empty one was added";
            report.item(Level::Changed, text, layer.name());
            l.defs.push(def(layer, None, LayerKind::Signal));
        }
        l.defs.push(def(Layer::B_CU, None, LayerKind::Signal));
        for (i, n) in others.into_iter().enumerate() {
            let name = names.get(&n).map(|n| n.0.clone()).filter(|n| !n.is_empty());
            let name = name.unwrap_or_else(|| format!("Layer {n}"));
            let Some(layer) = Layer::from_name(&format!("User.{}", i + 1)) else {
                report.item(Level::Lost, "Layers that have no place here", name);
                continue;
            };
            l.defs.push(def(layer, Some(name), LayerKind::User));
            l.own.insert(n, layer);
        }
        l
    }

    /// `None` for all copper layers at once, and for what has no place here.
    pub fn get(&self, layer: i64) -> Option<Layer> {
        if let Some(i) = self.inner.iter().position(|n| *n == layer) {
            return Layer::from_name(&format!("In{}.Cu", i + 1));
        }
        fixed(layer).or_else(|| self.own.get(&layer).copied())
    }

    /// The layers a drawing is on. Empty for what has no place here.
    pub fn all(&self, layer: i64) -> Vec<Layer> {
        match layer {
            number::MULTI => self.copper().iter().collect(),
            _ => self.get(layer).into_iter().collect(),
        }
    }

    pub fn copper(&self) -> LayerSet {
        self.defs.iter().map(|d| d.layer).filter(|l| l.is_copper()).collect()
    }

    /// How the board is built, if the file says it for all copper layers.
    pub fn stackup(&self, board: &Document) -> Vec<StackLayer> {
        let mut out: Vec<StackLayer> = Vec::new();
        for r in board.all("LAYER_PHYS") {
            let Some(n) = r.count("layerId") else { continue };
            let material = r.text("material").into_owned();
            let kind = match self.get(n) {
                Some(l) if l.is_copper() => StackKind::Copper(l),
                Some(l) if (3..=8).contains(&n) => StackKind::Outer(l),
                _ if n <= number::SUBSTRATE => continue,
                _ if material.to_uppercase().contains("PP") => StackKind::Prepreg,
                _ => StackKind::Core,
            };
            let positive = |name: &str| r.number(name).filter(|v| *v > 0.0);
            out.push(StackLayer {
                kind,
                thickness: positive("thickness").map_or(0, mil),
                material: if matches!(kind, StackKind::Copper(_)) {
                    String::new()
                } else {
                    material
                },
                epsilon: positive("permittivity"),
                loss: positive("lossTangent"),
                ..StackLayer::empty()
            });
        }
        // From front to back, with something between any two of copper.
        let is_copper = |l: &StackLayer| matches!(l.kind, StackKind::Copper(_));
        let copper = out.iter().filter_map(|l| match l.kind {
            StackKind::Copper(l) => Some(l),
            _ => None,
        });
        let in_order = copper.eq(self.copper().iter());
        let apart = out.windows(2).all(|w| !(is_copper(&w[0]) && is_copper(&w[1])));
        let thick = out.iter().filter(|l| !matches!(l.kind, StackKind::Outer(_)));
        if in_order && apart && thick.clone().all(|l| l.thickness > 0) { out } else { Vec::new() }
    }
}
