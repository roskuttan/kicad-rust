//! What single items say about themselves in the file and the board model does not hold.

use ecad_board::{Board, Footprint, Layer, PadStack};
use ecad_geom::{Nm, parse_mm};
use ecad_sexpr::{Doc, Kind, NodeId};
use std::borrow::Cow;
use std::collections::HashMap;

/// How a zone joins the pads of its net.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ZoneConnection {
    None,
    /// By spokes over a gap, so that the pad can be soldered.
    Thermal,
    Solid,
    /// Spokes for plated holes, solid for the others.
    ThermalForHoles,
}

impl ZoneConnection {
    fn from_number(n: i32) -> Option<ZoneConnection> {
        Some(match n {
            0 => ZoneConnection::None,
            1 => ZoneConnection::Thermal,
            2 => ZoneConnection::Solid,
            3 => ZoneConnection::ThermalForHoles,
            _ => return None,
        })
    }

    pub(crate) fn name(connection: Option<ZoneConnection>) -> &'static str {
        match connection {
            None => "Inherited",
            Some(ZoneConnection::None) => "None",
            Some(ZoneConnection::Thermal) => "Thermal reliefs",
            Some(ZoneConnection::Solid) => "Solid",
            Some(ZoneConnection::ThermalForHoles) => "Thermal reliefs for PTH",
        }
    }
}

/// Reads parts of one node.
#[derive(Clone, Copy)]
pub(crate) struct Facts<'a> {
    pub doc: &'a Doc,
    pub node: NodeId,
}

impl<'a> Facts<'a> {
    pub fn of(board: &'a Board, node: NodeId) -> Facts<'a> {
        Facts { doc: &board.doc, node }
    }

    pub fn part(self, head: &str) -> Option<Facts<'a>> {
        self.doc.find(self.node, head).map(|node| Facts { node, ..self })
    }

    /// The first word after the head.
    pub fn word(self) -> Option<Cow<'a, str>> {
        self.doc.arg(self.node, 0).map(|a| self.doc.text(a))
    }

    pub fn text(self, head: &str) -> Option<Cow<'a, str>> {
        self.part(head)?.word()
    }

    /// What a footprint's property says, also if it is nowhere to be seen on the board.
    pub fn property(self, name: &str) -> Option<Cow<'a, str>> {
        let all = self.doc.find_all(self.node, "property");
        let mut all = all.filter_map(|n| Some((self.doc.arg(n, 0)?, self.doc.arg(n, 1)?)));
        all.find(|(k, _)| self.doc.text(*k) == name).map(|(_, v)| self.doc.text(v))
    }

    pub fn size(self, head: &str) -> Option<Nm> {
        parse_mm(&self.text(head)?)
    }


    /// Handles `word`, `(word)`, `(word yes)` and `(word no)`.
    pub fn flag(self, name: &str) -> bool {
        self.doc.args(self.node).any(|c| match self.doc.kind(c) {
            Kind::Atom => self.doc.raw(c) == name,
            Kind::Str => false,
            Kind::List => {
                let word = Facts { node: c, ..self }.word();
                self.doc.head(c) == Some(name) && !matches!(word.as_deref(), Some("no" | "false"))
            }
        })
    }

    pub fn has_word(self, name: &str) -> bool {
        self.doc.args(self.node).any(|c| self.doc.kind(c) != Kind::List && self.doc.raw(c) == name)
    }

    /// Ids that are only a time, as in very old files, are written out like the others.
    pub fn id(self) -> Option<Cow<'a, str>> {
        let id = ["uuid", "tstamp", "id"].into_iter().find_map(|head| self.text(head))?;
        let is_time = (1..=8).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit());
        Some(if is_time { format!("00000000-0000-0000-0000-{:0>12}", id.to_ascii_lowercase()).into() } else { id })
    }

    pub fn custom_property(self, key: &str) -> Option<String> {
        let all = self.doc.find_all(self.node, "custom_property");
        let args = all.filter_map(|n| Some((self.doc.arg(n, 0)?, self.doc.arg(n, 1)?)));
        // The last one wins.
        args.filter(|(k, _)| self.doc.text(*k) == key).last().map(|(_, v)| self.doc.text(v).into_owned())
    }

    fn connection(self) -> Option<ZoneConnection> {
        ZoneConnection::from_number(self.text("zone_connect")?.parse().ok()?)
    }
}

/// A pad's own wishes for how zones join it.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub(crate) struct Joint {
    pub connection: Option<ZoneConnection>,
    pub gap: Option<Nm>,
    pub spoke: Option<Nm>,
}

impl Joint {
    fn read(f: Facts<'_>) -> Joint {
        let spoke = f.size("thermal_bridge_width").or_else(|| f.size("thermal_width"));
        Joint { connection: f.connection(), gap: f.size("thermal_gap"), spoke }
    }
}

#[derive(Default, Debug)]
pub(crate) struct FootprintLocal {
    pub clearance: Option<Nm>,
    pub connection: Option<ZoneConnection>,
    pub sheet: String,
    /// Groups of pads that the footprint joins on purpose.
    pub net_ties: Vec<Vec<String>>,
    pub classes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct ZoneLocal {
    pub connection: ZoneConnection,
    pub gap: Nm,
    pub spoke: Nm,
    pub teardrop: bool,
    pub thieving: bool,
}

const DEFAULT_ZONE: ZoneLocal = ZoneLocal {
    connection: ZoneConnection::Thermal,
    gap: 500_000,
    spoke: 500_000,
    teardrop: false,
    thieving: false,
};

#[derive(Debug)]
struct Group {
    name: String,
    parent: Option<usize>,
}

#[derive(Default, Debug)]
pub(crate) struct Locals {
    footprints: HashMap<NodeId, FootprintLocal>,
    /// Only for pads that have wishes. The first entry is the front layer's.
    pads: HashMap<NodeId, Vec<(LayerSlot, Joint)>>,
    zones: HashMap<NodeId, ZoneLocal>,
    groups: Vec<Group>,
    /// The group that something with this id is in.
    group_of: HashMap<String, usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LayerSlot {
    Front,
    Inner,
    One(Layer),
}

/// `0` meant "not set" up to this version.
const LAST_ZERO_IS_UNSET: u32 = 20240201;

impl Locals {
    pub fn read(board: &Board) -> Locals {
        let mut all = Locals::default();
        for f in &board.footprints {
            all.footprints.insert(f.node, footprint(board, f));
            for p in &f.pads {
                let joints = pad(Facts::of(board, p.node));
                if joints.iter().any(|(_, j)| *j != Joint::default()) {
                    all.pads.insert(p.node, joints);
                }
            }
        }
        let in_footprints = board.footprints.iter().flat_map(|f| &f.zones);
        for z in board.zones.iter().chain(in_footprints) {
            let local = zone(Facts::of(board, z.node));
            if local != DEFAULT_ZONE {
                all.zones.insert(z.node, local);
            }
        }
        all.read_groups(board);
        all
    }

    pub fn footprint(&self, f: &Footprint) -> Option<&FootprintLocal> {
        self.footprints.get(&f.node)
    }

    pub fn zone(&self, node: NodeId) -> ZoneLocal {
        self.zones.get(&node).copied().unwrap_or(DEFAULT_ZONE)
    }

    pub fn joint(&self, pad: &ecad_board::Pad, layer: Option<Layer>) -> Joint {
        let Some(joints) = self.pads.get(&pad.node) else { return Joint::default() };
        let copper = match layer {
            Some(Layer::B_MASK | Layer::B_PASTE) => Layer::B_CU,
            Some(l) if l.is_copper() => l,
            _ => Layer::F_CU,
        };
        let slot = match &pad.stack {
            PadStack::FrontInnerBack { .. } if copper == Layer::B_CU => LayerSlot::One(copper),
            PadStack::FrontInnerBack { .. } if copper != Layer::F_CU => LayerSlot::Inner,
            PadStack::Custom(all) if copper != Layer::F_CU && all.iter().any(|(l, _)| *l == copper) => {
                LayerSlot::One(copper)
            }
            _ => LayerSlot::Front,
        };
        joints.iter().find(|(s, _)| *s == slot).map(|(_, j)| *j).unwrap_or_default()
    }

    /// The names of the groups around something, from the inside out.
    pub fn groups<'s>(&'s self, id: &str) -> impl Iterator<Item = &'s str> {
        let mut at = self.group_of.get(id).copied();
        let mut left = self.groups.len();
        std::iter::from_fn(move || {
            let group = &self.groups[at.filter(|_| left > 0)?];
            left -= 1;
            at = group.parent;
            Some(group.name.as_str())
        })
    }

    fn read_groups(&mut self, board: &Board) {
        let doc = &board.doc;
        let mut ids = Vec::new();
        let owners = std::iter::once(doc.root()).chain(board.footprints.iter().map(|f| f.node));
        for owner in owners {
            for node in doc.args(owner) {
                let is_group = doc.head(node) == Some("group");
                if !is_group && !matches!(doc.head(node), Some("generated" | "generator")) {
                    continue;
                }
                let facts = Facts::of(board, node);
                let name = doc.args(node).find(|&a| doc.kind(a) == Kind::Str && is_group);
                let name = name.map(|a| doc.text(a).into_owned()).unwrap_or_default();
                let index = self.groups.len();
                self.groups.push(Group { name, parent: None });
                ids.push(facts.id().unwrap_or_default().into_owned());
                for m in facts.part("members").into_iter().flat_map(|m| doc.args(m.node)) {
                    self.group_of.insert(doc.text(m).into_owned(), index);
                }
            }
        }
        for (i, id) in ids.iter().enumerate() {
            self.groups[i].parent = self.group_of.get(id).copied();
        }
    }
}

fn footprint(board: &Board, f: &Footprint) -> FootprintLocal {
    let facts = Facts::of(board, f.node);
    let doc = &board.doc;
    let old = |name: &str| facts.property(name).filter(|_| board.version < 20230620);
    let sheet = facts.text("sheetname").or_else(|| old("Sheetname")).or_else(|| old("Sheet name"));
    let ties = facts.part("net_tie_pad_groups").into_iter().flat_map(|t| doc.args(t.node));
    let classes = facts.part("component_classes").into_iter();
    let classes = classes.flat_map(|c| doc.find_all(c.node, "class")).filter_map(|c| doc.arg(c, 0));
    FootprintLocal {
        clearance: facts
            .size("clearance")
            .filter(|&c| c != 0 || board.version > LAST_ZERO_IS_UNSET),
        connection: facts.connection(),
        sheet: sheet.unwrap_or_default().into_owned(),
        net_ties: ties.map(|t| pad_group(&doc.text(t))).collect(),
        classes: classes.map(|c| doc.text(c).into_owned()).collect(),
    }
}

/// Splits `1, 2` into pad numbers. A backslash keeps a comma.
fn pad_group(list: &str) -> Vec<String> {
    let mut pads = vec![String::new()];
    let mut escaped = false;
    for c in list.chars() {
        match c {
            '\\' if !escaped => {
                escaped = true;
                continue;
            }
            ',' if !escaped => pads.push(String::new()),
            c => pads.last_mut().expect("never empty").push(c),
        }
        escaped = false;
    }
    pads.iter().map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).collect()
}

fn pad(facts: Facts<'_>) -> Vec<(LayerSlot, Joint)> {
    let mut joints = vec![(LayerSlot::Front, Joint::read(facts))];
    if let Some(stack) = facts.part("padstack") {
        for node in facts.doc.find_all(stack.node, "layer") {
            let layer = Facts { node, ..facts };
            let slot = match layer.word().as_deref() {
                Some("Inner") => Some(LayerSlot::Inner),
                name => name.and_then(Layer::from_name).map(LayerSlot::One),
            };
            joints.extend(slot.map(|s| (s, Joint::read(layer))));
        }
    }
    joints
}

fn zone(facts: Facts<'_>) -> ZoneLocal {
    let mut zone = DEFAULT_ZONE;
    if let Some(pads) = facts.part("connect_pads") {
        for (word, connection) in [
            ("yes", ZoneConnection::Solid),
            ("no", ZoneConnection::None),
            ("thru_hole_only", ZoneConnection::ThermalForHoles),
        ] {
            if pads.has_word(word) {
                zone.connection = connection;
            }
        }
    }
    if let Some(fill) = facts.part("fill") {
        zone.gap = fill.size("thermal_gap").unwrap_or(zone.gap);
        zone.spoke = fill.size("thermal_bridge_width").unwrap_or(zone.spoke);
        zone.thieving = fill.text("mode").as_deref() == Some("thieving");
    }
    zone.teardrop = facts.part("attr").is_some_and(|a| a.part("teardrop").is_some());
    zone
}
