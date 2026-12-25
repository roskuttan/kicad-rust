//! Which layer of ours each layer of Eagle is.

use crate::rules::DesignRules;
use crate::xml::Node;
use ecad_import::board::{Layer, LayerDef, LayerKind, LayerSet};
use ecad_import::{Level, Report};
use std::collections::{BTreeMap, BTreeSet};

/// Eagle's own numbers.
pub mod number {
    pub const TOP: u32 = 1;
    pub const BOTTOM: u32 = 16;
    pub const UNROUTED: u32 = 19;
    pub const DIMENSION: u32 = 20;
    pub const TOP_VALUES: u32 = 27;
    pub const TOP_KEEPOUT: u32 = 39;
    pub const BOTTOM_KEEPOUT: u32 = 40;
    pub const TOP_RESTRICT: u32 = 41;
    pub const BOTTOM_RESTRICT: u32 = 42;
    pub const VIA_RESTRICT: u32 = 43;
    pub const MILLING: u32 = 46;
}

/// Those that mean the same in every design.
const SAME: &[(u32, Layer)] = &[
    (number::DIMENSION, Layer::EDGE),
    (21, Layer::F_SILK),
    (22, Layer::B_SILK),
    (25, Layer::F_SILK),
    (26, Layer::B_SILK),
    (number::TOP_VALUES, Layer::F_FAB),
    (28, Layer::B_FAB),
    (29, Layer::F_MASK),
    (30, Layer::B_MASK),
    (31, Layer::F_PASTE),
    (32, Layer::B_PASTE),
    (35, Layer::F_ADHES),
    (36, Layer::B_ADHES),
    (number::TOP_KEEPOUT, Layer::F_COURTYARD),
    (number::BOTTOM_KEEPOUT, Layer::B_COURTYARD),
    (47, Layer::DWGS),
    (48, Layer::CMTS),
    (51, Layer::F_FAB),
    (52, Layer::B_FAB),
];

#[derive(Clone, Debug, Default)]
pub struct Layers {
    /// What Eagle calls them.
    names: BTreeMap<u32, String>,
    /// The numbers of the copper layers from front to back.
    pub copper: Vec<u32>,
    /// Our layers for all others.
    others: BTreeMap<u32, Layer>,
}

impl Layers {
    /// Finds the layers of a board, and of the packages in other files that belong to it. For a
    /// library, the number of copper layers is open.
    pub fn read(drawings: &[&Node], rules: &DesignRules, report: &mut Report) -> Layers {
        let mut l = Layers { others: SAME.iter().copied().collect(), ..Layers::default() };
        for n in drawings.iter().flat_map(|d| d.list("layers", "layer")) {
            if let Some(number) = n.int("number").and_then(|n| u32::try_from(n).ok()) {
                l.names.entry(number).or_insert_with(|| n.str("name").to_owned());
            }
        }
        let mut used = BTreeSet::new();
        for part in drawings.iter().flat_map(|d| &d.children) {
            match part.name.as_str() {
                "board" | "library" => find_used(part, &mut used),
                "schematic" => {
                    let libraries = part.list("libraries", "library");
                    libraries.flat_map(|l| l.all("packages")).for_each(|p| find_used(p, &mut used));
                }
                _ => {}
            }
        }
        // Parts can lie on either side.
        let twins: Vec<u32> = used.iter().filter_map(|n| l.twin(*n)).map(|t| t.0).collect();
        used.extend(twins);
        let mut copper: BTreeSet<u32> = rules.layer_setup.iter().copied().collect();
        copper.extend(used.range(number::TOP..=number::BOTTOM));
        copper.extend([number::TOP, number::BOTTOM]);
        l.copper = copper.into_iter().collect();

        let special = [number::UNROUTED, number::MILLING];
        let special = |n: &u32| {
            special.contains(n) || (number::TOP_RESTRICT..=number::VIA_RESTRICT).contains(n)
        };
        let mut free = (1..=45).map_while(|i| Layer::from_name(&format!("User.{i}")));
        for n in used.into_iter().filter(|n| *n > number::BOTTOM && !special(n)) {
            if l.others.contains_key(&n) {
                continue;
            }
            match free.next() {
                Some(layer) => _ = l.others.insert(n, layer),
                None => {
                    let text = "Drawings on layers beyond the 45 that KiCad has for them";
                    report.item(Level::Lost, text, l.name(n));
                }
            }
        }
        l
    }

    /// The layer in the same place on the other side, and what is drawn on the front.
    fn twin(&self, n: u32) -> Option<(u32, LayerKind)> {
        // Layers of people's own are pairs if their names say so, such as `_tsilk` and `_bsilk`.
        let rest = |n: u32, side: char| {
            let name = self.names.get(&n)?;
            let (before, after) = name.split_once(side)?;
            before.chars().all(|c| c == '_').then(|| after.to_owned()).filter(|r| !r.is_empty())
        };
        let said =
            |front: u32, back: u32| rest(front, 't').is_some_and(|r| Some(r) == rest(back, 'b'));
        let own = n > 99;
        match n {
            21..=40 | 51 | 52 if n % 2 == 1 => Some((n + 1, LayerKind::Front)),
            21..=40 | 51 | 52 => Some((n - 1, LayerKind::Back)),
            _ if own && said(n, n + 1) => Some((n + 1, LayerKind::Front)),
            _ if own && said(n - 1, n) => Some((n - 1, LayerKind::Back)),
            _ => None,
        }
    }

    pub fn name(&self, number: u32) -> String {
        match self.names.get(&number) {
            Some(name) if !name.is_empty() => name.clone(),
            _ => format!("layer {number}"),
        }
    }

    /// Our layer, if there is one for all that is drawn there.
    pub fn get(&self, number: u32) -> Option<Layer> {
        if number > number::BOTTOM {
            return self.others.get(&number).copied();
        }
        let at = self.copper.iter().position(|c| *c == number)?;
        Some(match at {
            0 => Layer::F_CU,
            _ if at + 1 == self.copper.len() => Layer::B_CU,
            _ => Layer::inner(at as u32)?,
        })
    }

    /// KiCad only knows even numbers of copper layers.
    pub fn copper_count(&self) -> usize {
        self.copper.len().next_multiple_of(2)
    }

    pub fn copper_layers(&self) -> Vec<Layer> {
        let inner = (1..self.copper_count() as u32 - 1).filter_map(Layer::inner);
        [Layer::F_CU].into_iter().chain(inner).chain([Layer::B_CU]).collect()
    }

    pub fn copper_set(&self) -> LayerSet {
        self.copper_layers().into_iter().collect()
    }

    pub fn defs(&self, report: &mut Report) -> Vec<LayerDef> {
        let mut all: Vec<LayerDef> = Vec::new();
        for layer in self.copper_layers() {
            let number = self.copper.iter().find(|n| self.get(**n) == Some(layer));
            let name = number.map(|n| self.name(*n)).filter(|name| {
                let usual = name.trim_end_matches(|c: char| c.is_ascii_digit());
                !["Route", "Top", "Bottom", "layer "].contains(&usual)
            });
            if number.is_none() {
                let text = "KiCad needs an even number of copper layers, so an empty one was added";
                report.item(Level::Changed, text, layer.name());
            }
            all.push(LayerDef { layer, name, kind: LayerKind::Signal });
        }
        for (number, layer) in self.others.iter().filter(|(_, l)| l.is_user()) {
            if layer.name().starts_with("User.") {
                let name = Some(self.name(*number));
                let kind = self.twin(*number).map_or(LayerKind::User, |t| t.1);
                all.push(LayerDef { layer: *layer, name, kind });
            }
        }
        all
    }
}

fn find_used(n: &Node, used: &mut BTreeSet<u32>) {
    if n.name != "attribute" || n.get("x").is_some() {
        let layer = n.layer();
        if layer != 0 {
            used.insert(layer);
        }
    }
    n.children.iter().for_each(|c| find_used(c, used));
}
