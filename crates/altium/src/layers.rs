//! Which of our layers each of Altium's becomes, and how the board is built up.

use crate::props::Props;
use crate::records::{MECHANICAL, layer, layer_number};
use ecad_geom::Nm;
use ecad_import::board::{Layer, LayerDef, LayerKind, LayerSet, StackKind, StackLayer};
use ecad_import::{Level, Report};
use std::collections::{HashMap, HashSet};

/// Our layers for Altium's numbers.
#[derive(Clone, Debug, Default)]
pub struct Layers {
    map: HashMap<u32, Layer>,
    names: HashMap<u32, String>,
    /// Mechanical layers that are switched off.
    off: HashSet<u32>,
    /// Altium's numbers of the copper layers, from front to back.
    copper: Vec<u32>,
    pub defs: Vec<LayerDef>,
    pub stackup: Vec<StackLayer>,
}

/// What a number stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    One(Layer),
    /// All copper layers.
    Multi,
    /// On a mechanical layer that is switched off.
    Off,
    /// The board does not have this layer.
    Nowhere,
}

struct Mechanical {
    number: u32,
    /// Counted from 1.
    index: u32,
    name: String,
    kind: String,
    front: Option<bool>,
}

fn is_plane(number: u32) -> bool {
    (layer::PLANE_1..layer::PLANE_1 + 16).contains(&number)
}

fn user(n: u32) -> Option<Layer> {
    Layer::from_name(&format!("User.{n}"))
}

const USERS: u32 = 45;

impl Layers {
    /// `outline` says that the board's edge is known without looking at any layer.
    pub fn read(p: &Props, outline: bool, report: &mut Report) -> Layers {
        let mut l = Layers::default();
        l.read_copper(p, report);
        l.read_stackup(p, report);
        for (number, ours) in [
            (layer::TOP_OVERLAY, Layer::F_SILK),
            (layer::BOTTOM_OVERLAY, Layer::B_SILK),
            (layer::TOP_PASTE, Layer::F_PASTE),
            (layer::BOTTOM_PASTE, Layer::B_PASTE),
            (layer::TOP_SOLDER, Layer::F_MASK),
            (layer::BOTTOM_SOLDER, Layer::B_MASK),
            (layer::DRILL_GUIDE, Layer::DWGS),
            (layer::DRILL_DRAWING, Layer::DWGS),
            (layer::KEEP_OUT, Layer::MARGIN),
        ] {
            l.map.insert(number, ours);
            if (layer::TOP_OVERLAY..=layer::BOTTOM_SOLDER).contains(&number)
                && let Some(name) = p.get(&format!("LAYER{number}NAME"))
            {
                l.define(ours, LayerKind::User, name);
                l.names.insert(number, name.to_owned());
            }
        }
        l.read_mechanical(p, outline, report);
        l.make_names_differ();
        l
    }

    /// For libraries, where inner layers have no board to say which one they are.
    pub fn read_library(p: &Props, report: &mut Report) -> Layers {
        let mut l = Layers::read(p, false, report);
        for n in 1..=30 {
            if let Some(inner) = Layer::inner(n) {
                l.map.entry(n + 1).or_insert(inner);
            }
        }
        l
    }

    pub fn place(&self, number: u32) -> Place {
        match self.map.get(&number) {
            _ if number == layer::MULTI => Place::Multi,
            Some(l) => Place::One(*l),
            None if self.off.contains(&number) => Place::Off,
            None => Place::Nowhere,
        }
    }

    pub fn get(&self, number: u32) -> Option<Layer> {
        self.map.get(&number).copied()
    }

    /// The same for a layer named in properties.
    pub fn named(&self, name: &str) -> Option<Layer> {
        self.get(layer_number(name)?)
    }

    /// Our layer for one that is called by the name it has on the board or in general, such as
    /// `Top Layer`.
    pub fn called(&self, name: &str) -> Option<Layer> {
        let same = |a: &str| a.eq_ignore_ascii_case(name.trim());
        let number = self.names.iter().filter(|(_, n)| same(n)).map(|(k, _)| *k).min();
        let general =
            || layer_number(&name.replace(" Layer", "").replace(' ', "").replace("Mid-", "Mid"));
        self.get(number.or_else(general)?)
    }

    pub fn name(&self, number: u32) -> String {
        self.names.get(&number).cloned().unwrap_or_else(|| format!("layer {number}"))
    }

    pub fn is_plane(&self, number: u32) -> bool {
        is_plane(number)
    }

    pub fn copper(&self) -> LayerSet {
        self.defs.iter().map(|d| d.layer).filter(|l| l.is_copper()).collect()
    }

    /// The internal planes of the board: Altium's number and our layer.
    pub fn planes(&self) -> impl Iterator<Item = (u32, Layer)> + '_ {
        self.copper.iter().filter(|n| is_plane(**n)).filter_map(|n| Some((*n, self.get(*n)?)))
    }

    /// Copper layers in order with their place in the tables of pads and vias, which have one for
    /// the top, 30 inner layers and the bottom.
    pub fn slots(&self) -> Vec<(Layer, usize)> {
        let slot = |n: &u32| if is_plane(*n) { 1 } else { *n as usize - 1 };
        let mut all: Vec<(Layer, usize)> =
            self.copper.iter().filter_map(|n| Some((self.get(*n)?, slot(n)))).collect();
        // A layer added to get an even number is like an inner one.
        for l in self.copper().iter() {
            if !all.iter().any(|a| a.0 == l) {
                all.push((l, if l == Layer::B_CU { 31 } else { 1 }));
            }
        }
        all.sort_by_key(|a| a.0.copper_depth());
        all
    }

    fn define(&mut self, layer: Layer, kind: LayerKind, name: &str) {
        let name = Some(name.trim().to_owned()).filter(|n| !n.is_empty());
        if !self.defs.iter().any(|d| d.layer == layer) {
            self.defs.push(LayerDef { layer, name, kind });
        }
    }

    fn read_copper(&mut self, p: &Props, report: &mut Report) {
        let mut chain = Vec::new();
        let mut at = layer::TOP;
        // A chain that runs in circles or leads nowhere ends here.
        while at != 0 && !chain.contains(&at) && (at <= layer::BOTTOM || is_plane(at)) {
            chain.push(at);
            at = p.int(&format!("LAYER{at}NEXT")).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
        }
        if chain.len() > 32 {
            report.add(Level::Lost, "More than 32 copper layers");
            chain.truncate(32);
        }
        if chain.len() < 2 && !p.has("LAYER1NEXT") {
            chain = vec![layer::TOP, layer::BOTTOM];
        }
        let count = chain.len() + chain.len() % 2;
        let added = (chain.len() % 2 == 1).then(|| if chain.len() == 1 { 1 } else { count - 2 });
        let ours = |i: usize| match i {
            0 => Some(Layer::F_CU),
            _ if i == count - 1 => Some(Layer::B_CU),
            _ => Layer::inner(i as u32),
        };
        let mut place = 0;
        for number in &chain {
            if Some(place) == added {
                place += 1;
            }
            let Some(layer) = ours(place) else { break };
            place += 1;
            let name = p.text(&format!("LAYER{number}NAME"));
            let kind = match p.length(&format!("LAYER{number}COPTHICK")) {
                // Such as one for bond wires.
                Some(0) => LayerKind::Jumper,
                _ if is_plane(*number) => LayerKind::Power,
                _ => LayerKind::Signal,
            };
            self.map.insert(*number, layer);
            self.names.insert(*number, name.to_owned());
            self.define(layer, kind, name);
        }
        if let Some(layer) = added.and_then(ours) {
            self.define(layer, LayerKind::Signal, "[unused]");
            let text =
                "Boards have an even number of copper layers here, so an empty one was added";
            report.add(Level::Changed, text);
        }
        self.defs.sort_by_key(|d| d.layer.copper_depth());
        self.copper = chain;
    }

    fn read_stackup(&mut self, p: &Props, report: &mut Report) {
        if p.has("V9_SUBSTACK1_NAME") {
            let text = "The board has areas with different layer stacks. The full stack is used everywhere";
            report.add(Level::Changed, text);
        }
        let mut stack = self.new_stackup(p, "V9_STACK_LAYER", "_");
        if stack.is_empty() {
            stack = self.new_stackup(p, "LAYER_V8_", "");
        }
        if stack.is_empty() {
            stack = self.old_stackup(p);
        }
        // An added layer belongs above the bottom.
        for l in self.copper().iter() {
            if stack.iter().any(|s| s.kind == StackKind::Copper(l)) {
                continue;
            }
            let nothing = |kind| StackLayer { kind, ..StackLayer::empty() };
            let (copper, gap) = (nothing(StackKind::Copper(l)), nothing(StackKind::Prepreg));
            let bottom = stack.iter().position(|s| s.kind == StackKind::Copper(Layer::B_CU));
            match bottom {
                Some(i) => stack.splice(i..i, [copper, gap]),
                None => stack.splice(stack.len().., [gap, copper]),
            };
        }
        let mask = |side: &str| StackLayer {
            thickness: p.length(&format!("{side}HEIGHT")).unwrap_or(10_000),
            material: p.text(&format!("{side}MATERIAL")).to_owned(),
            epsilon: p.number(&format!("{side}CONST")).filter(|e| *e > 0.0),
            ..StackLayer::empty()
        };
        let outer = |l| StackLayer { kind: StackKind::Outer(l), ..StackLayer::empty() };
        let front = [
            outer(Layer::F_SILK),
            outer(Layer::F_PASTE),
            StackLayer { kind: StackKind::Outer(Layer::F_MASK), ..mask("TOP") },
        ];
        let back = [
            StackLayer { kind: StackKind::Outer(Layer::B_MASK), ..mask("BOTTOM") },
            outer(Layer::B_PASTE),
            outer(Layer::B_SILK),
        ];
        self.stackup = front.into_iter().chain(stack).chain(back).collect();
    }

    /// The stack of newer files, which has every sheet of a dielectric. Empty if the file does not
    /// have it or if it does not fit the copper layers.
    fn new_stackup(&self, p: &Props, prefix: &str, separator: &str) -> Vec<StackLayer> {
        let mut out: Vec<StackLayer> = Vec::new();
        for i in 0.. {
            let key = |k: &str| format!("{prefix}{i}{separator}{k}");
            if !p.has(&key("NAME")) && !p.has(&key("LAYERID")) {
                break;
            }
            let id = p.int(&key("LAYERID")).unwrap_or(0) as u32;
            let (class, n) = (id >> 16, id & 0xffff);
            let copper = match class {
                0x0100 if n == 0xffff => Some(layer::BOTTOM),
                0x0100 => Some(n),
                0x0101 => Some(layer::PLANE_1 + n - 1),
                _ => None,
            };
            if let Some(number) = copper {
                let Some(l) = self.get(number) else { continue };
                let thickness = p.length(&key("COPTHICK")).unwrap_or(35_000);
                out.push(StackLayer {
                    kind: StackKind::Copper(l),
                    thickness,
                    ..StackLayer::empty()
                });
            } else if class == 0x0104 {
                let core = p.int(&key("DIELTYPE")) == Some(1);
                out.push(StackLayer {
                    kind: if core { StackKind::Core } else { StackKind::Prepreg },
                    thickness: p.length(&key("DIELHEIGHT")).unwrap_or(0),
                    material: p.text(&key("DIELMATERIAL")).to_owned(),
                    epsilon: p.number(&key("DIELCONST")).filter(|e| *e > 0.0),
                    loss: p.number(&key("DIELLOSSTANGENT")).filter(|e| *e > 0.0),
                    ..StackLayer::empty()
                });
            }
        }
        let copper: Vec<u32> = out
            .iter()
            .filter_map(|l| if let StackKind::Copper(l) = l.kind { l.copper_depth() } else { None })
            .collect();
        let first = out.iter().position(|l| matches!(l.kind, StackKind::Copper(_)));
        let last = out.iter().rposition(|l| matches!(l.kind, StackKind::Copper(_)));
        let between = |a: usize, b: usize| {
            (a..b).all(|i| {
                // Copper always has something between it and the next copper.
                !matches!(
                    (out[i].kind, out[i + 1].kind),
                    (StackKind::Copper(_), StackKind::Copper(_))
                )
            })
        };
        match (first, last) {
            (Some(a), Some(b))
                if copper.len() == self.copper.len() && copper.is_sorted() && between(a, b) =>
            {
                out[a..=b].to_vec()
            }
            _ => Vec::new(),
        }
    }

    /// Older files have one dielectric with each copper layer.
    fn old_stackup(&self, p: &Props) -> Vec<StackLayer> {
        let mut out = Vec::new();
        for (i, number) in self.copper.iter().enumerate() {
            let key = |k: &str| format!("LAYER{number}{k}");
            let Some(l) = self.get(*number) else { continue };
            let thickness = p.length(&key("COPTHICK")).unwrap_or(35_560);
            out.push(StackLayer { kind: StackKind::Copper(l), thickness, ..StackLayer::empty() });
            if i + 1 < self.copper.len() {
                let core = p.int(&key("DIELTYPE")) != Some(2);
                out.push(StackLayer {
                    kind: if core { StackKind::Core } else { StackKind::Prepreg },
                    thickness: p.length(&key("DIELHEIGHT")).unwrap_or(1_524_000),
                    material: p.text(&key("DIELMATERIAL")).to_owned(),
                    epsilon: p.number(&key("DIELCONST")).filter(|e| *e > 0.0),
                    ..StackLayer::empty()
                });
            }
        }
        out
    }

    fn read_mechanical(&mut self, p: &Props, outline: bool, report: &mut Report) {
        let mut all: Vec<Mechanical> = Vec::new();
        let mut add = |number: u32, index: u32, key: &dyn Fn(&str) -> String| {
            let name = p.text(&key("NAME")).trim().to_owned();
            self.names.insert(number, name.clone());
            // Only newer files can switch them off.
            if p.has(&key("MECHENABLED"))
                && p.text(&key("MECHENABLED")).to_uppercase().contains("FALSE")
            {
                self.off.insert(number);
                return;
            }
            if !all.iter().any(|m| m.number == number) {
                let kind = p.text(&key("MECHKIND")).to_owned();
                let front = side(&kind).or_else(|| side(&name));
                all.push(Mechanical { number, index, name, kind, front });
            }
        };
        for i in 1..=16 {
            let number = layer::MECHANICAL_1 + i - 1;
            if p.has(&format!("LAYER{number}NAME")) {
                add(number, i, &|k| format!("LAYER{number}{k}"));
            }
        }
        for i in 0.. {
            let key = |k: &str| format!("LAYERV7_{i}{k}");
            let Some(id) = p.int(&key("LAYERID")) else { break };
            let id = id as u32;
            if id > MECHANICAL + 16 && id <= MECHANICAL + 1024 {
                add(id, id - MECHANICAL, &key);
            }
        }

        let mut pairs: Vec<(u32, u32)> = Vec::new();
        for i in 0.. {
            let end = |n: u32| layer_number(p.get(&format!("MECHPAIR{i}L{n}"))?);
            if !p.has(&format!("MECHPAIR{i}L1")) {
                break;
            }
            if let (Some(a), Some(b)) = (end(1), end(2)) {
                pairs.push((a, b));
            }
        }
        for m in &all {
            if let Some(stem) = m.kind.strip_suffix("Top")
                && let Some(b) = all.iter().find(|o| o.kind.strip_suffix("Bottom") == Some(stem))
                && !pairs.iter().any(|(a, b)| [*a, *b].contains(&m.number))
            {
                pairs.push((m.number, b.number));
            }
        }

        // Layers with a place of their own, each for one of theirs only.
        let mut taken: HashSet<Layer> = HashSet::new();
        let mut give = |l: &mut Layers, m: &Mechanical, to: Layer| {
            if !l.map.contains_key(&m.number) && taken.insert(to) {
                l.map.insert(m.number, to);
                l.define(to, LayerKind::User, &m.name);
            }
        };
        for (kind, to) in [
            ("AssemblyTop", Layer::F_FAB),
            ("AssemblyBottom", Layer::B_FAB),
            ("CourtyardTop", Layer::F_COURTYARD),
            ("CourtyardBottom", Layer::B_COURTYARD),
            ("GluePointsTop", Layer::F_ADHES),
            ("GluePointsBottom", Layer::B_ADHES),
            ("ComponentOutlineTop", Layer::F_FAB),
            ("ComponentOutlineBottom", Layer::B_FAB),
            ("Dimensions", Layer::DWGS),
            ("FabNotes", Layer::CMTS),
            ("AssemblyNotes", Layer::CMTS),
            ("BoardShape", Layer::EDGE),
            ("Board", Layer::EDGE),
        ] {
            for m in all.iter().filter(|m| m.kind == kind && !(outline && to == Layer::EDGE)) {
                give(self, m, to);
            }
        }
        for m in all.iter().filter(|m| m.kind.is_empty()) {
            let name = m.name.to_lowercase();
            let front = m.front.unwrap_or(true);
            let either = |a, b| if front { a } else { b };
            if ["courtyard", "court yard", "crtyd"].iter().any(|n| name.contains(n)) {
                give(self, m, either(Layer::F_COURTYARD, Layer::B_COURTYARD));
            } else if ["assembly", "assy"].iter().any(|n| name.contains(n)) {
                give(self, m, either(Layer::F_FAB, Layer::B_FAB));
            }
        }

        // The others become user layers, if possible with their own number. Both sides of a pair
        // have to follow each other to be swapped when a part changes sides.
        let mut free: Vec<u32> = (1..=USERS).collect();
        let index_of = |n: u32| all.iter().find(|m| m.number == n);
        let open = |l: &Layers, n: u32| index_of(n).filter(|m| !l.map.contains_key(&m.number));
        for (a, b) in pairs {
            let (Some(mut a), Some(mut b)) = (open(self, a), open(self, b)) else { continue };
            if a.front == Some(false) && b.front != Some(false) {
                std::mem::swap(&mut a, &mut b);
            }
            let fits = |n: &u32| free.contains(n) && free.contains(&(n + 1));
            let own = Some(a.index).filter(|n| b.index == n + 1 && fits(n));
            // From the end, to leave the numbers of others free.
            let Some(n) = own.or_else(|| (1..USERS).rev().find(fits)) else { continue };
            free.retain(|f| *f != n && *f != n + 1);
            for (m, n, kind) in [(a, n, LayerKind::Front), (b, n + 1, LayerKind::Back)] {
                if let Some(to) = user(n) {
                    self.map.insert(m.number, to);
                    self.define(to, kind, &m.name);
                }
            }
        }
        for m in &all {
            if self.map.contains_key(&m.number) {
                continue;
            }
            let own = Some(m.index).filter(|n| free.contains(n));
            let Some(n) = own.or_else(|| free.last().copied()) else {
                let text = "There are only 45 user layers here, so these layers share the last one";
                report.item(Level::Changed, text, m.name.as_str());
                self.map.extend(user(USERS).map(|l| (m.number, l)));
                continue;
            };
            free.retain(|f| *f != n);
            if let Some(to) = user(n) {
                self.map.insert(m.number, to);
                self.define(to, LayerKind::User, &m.name);
            }
        }
    }

    /// Two layers with one name could not be told apart, and none may take the name another one
    /// always has.
    fn make_names_differ(&mut self) {
        let mut seen: HashSet<String> = HashSet::new();
        for d in &mut self.defs {
            let Some(name) = d.name.clone() else { continue };
            let fits =
                |n: &str| !seen.contains(n) && Layer::from_name(n).is_none_or(|l| l == d.layer);
            let new = std::iter::once(name.clone())
                .chain((2..).map(|i| format!("{name} {i}")))
                .find(|n| fits(n))
                .unwrap_or_default();
            seen.insert(new.clone());
            d.name = Some(new);
        }
    }
}

/// Whether a name speaks of the front (`true`) or of the back.
fn side(name: &str) -> Option<bool> {
    let name = name.to_lowercase();
    let tell = |front: bool, back: bool| (front != back).then_some(front);
    tell(name.starts_with("top"), name.starts_with("bot"))
        .or_else(|| tell(name.ends_with("_t"), name.ends_with("_b")))
        .or_else(|| tell(name.ends_with(".t"), name.ends_with(".b")))
        .or_else(|| tell(name.contains("top"), name.contains("bot")))
}

/// The thickness of all layers together.
pub fn thickness(stackup: &[StackLayer]) -> Nm {
    let paper =
        [Layer::F_SILK, Layer::B_SILK, Layer::F_PASTE, Layer::B_PASTE].map(StackKind::Outer);
    stackup.iter().filter(|l| !paper.contains(&l.kind)).map(|l| l.thickness).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> (Layers, Report) {
        let mut report = Report::default();
        let l = Layers::read(&Props::parse(text.as_bytes()), true, &mut report);
        (l, report)
    }

    #[test]
    fn copper_follows_the_chain() {
        let (l, report) = read(
            "|LAYER1NAME=Top|LAYER1NEXT=39|LAYER39NAME=GND|LAYER39NEXT=3|LAYER3NAME=S|LAYER3NEXT=32\
             |LAYER32NAME=Bot|LAYER32NEXT=0|LAYER2NAME=Unused|LAYER2NEXT=0",
        );
        assert_eq!(l.get(39), Layer::from_name("In1.Cu"));
        assert_eq!(l.get(3), Layer::from_name("In2.Cu"));
        assert_eq!(l.get(32), Some(Layer::B_CU));
        assert_eq!(l.place(2), Place::Nowhere);
        assert_eq!(l.planes().count(), 1);
        assert_eq!(l.slots().iter().map(|s| s.1).collect::<Vec<_>>(), [0, 1, 2, 31]);
        assert_eq!(l.stackup.len(), 13);
        assert_eq!(report, Report::default());
    }

    #[test]
    fn odd_stacks_get_a_layer() {
        let (l, report) = read("|LAYER1NEXT=2|LAYER2NEXT=32|LAYER32NEXT=0");
        assert_eq!(l.copper().len(), 4);
        assert_eq!(l.get(2), Layer::from_name("In1.Cu"));
        assert_eq!(l.get(32), Some(Layer::B_CU));
        assert_eq!(report.notes.len(), 1);
        let copper = l.stackup.iter().filter(|s| matches!(s.kind, StackKind::Copper(_)));
        assert_eq!(copper.count(), 4);
        assert_eq!(read("|LAYER1NEXT=0").0.copper().len(), 2);
        // Chains in circles end.
        assert_eq!(read("|LAYER1NEXT=2|LAYER2NEXT=1").0.copper().len(), 2);
    }

    #[test]
    fn mechanical_layers_keep_apart() {
        let (l, _) = read(
            "|LAYER57NAME=Top Assembly|LAYER58NAME=Top Assembly|LAYER59NAME=Notes|LAYER59MECHENABLED=FALSE\
             |LAYER60NAME=X|LAYER60MECHKIND=ValueTop|LAYER60MECHENABLED=TRUE|LAYER66NAME=Y\
             |LAYER66MECHKIND=ValueBottom|LAYER61NAME=F.Cu|LAYERV7_0LAYERID=16908400|LAYERV7_0NAME=Far",
        );
        assert_eq!(l.get(57), Some(Layer::F_FAB));
        assert_eq!(l.get(58), Layer::from_name("User.2"));
        assert_eq!(l.place(59), Place::Off);
        let (x, y) = (l.get(60).unwrap(), l.get(66).unwrap());
        assert_eq!(x.index() + 2, y.index());
        assert_eq!(l.get(16_908_400), Layer::from_name("User.43"));
        let names: Vec<&str> = l.defs.iter().filter_map(|d| d.name.as_deref()).collect();
        assert!(names.contains(&"Top Assembly 2") && names.contains(&"F.Cu 2"));
    }
}
