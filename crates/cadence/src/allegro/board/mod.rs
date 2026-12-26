//! Makes one of our boards out of a file.

mod dims;
mod draw;
mod layers;
mod library;
mod models;
mod pads;
mod parts;
mod rules;
mod silk;
mod stackup;
#[cfg(test)]
mod tests;
mod zones;

use super::blocks::{self, Block, Definitions, Key, Letters};
use super::file::File;
use ecad_geom::{Geometry, Pt};
use ecad_import::board::*;
use ecad_import::models::Body;
use ecad_import::{Level, Models, Report, Rules};
use ecad_poly::PolySet;
use layers::{Layers, class};
pub use library::footprint;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The numbers of fields.
mod code {
    pub const VALUE: u16 = 0x02;
    pub const TOLERANCE: u16 = 0x03;
    pub const PART_NUMBER: u16 = 0x05;
    pub const ROOM: u16 = 0x1a;
    pub const LOGICAL_PATH: u16 = 0x37;
    pub const FIXED: u16 = 0x3f;
    pub const DEVICE: u16 = 0xc4;
    pub const LOWEST: u16 = 0x10f;
    pub const HEIGHT: u16 = 0x110;
    pub const NOT_FITTED: u16 = 0x113;
    /// What an area that forbids copper leaves alone.
    pub const VIAS_ALLOWED: u16 = 0x153;
    pub const TRACKS_ALLOWED: u16 = 0x25b;
    pub const MODEL: u16 = 0x345;
    pub const MODEL_PLACE: u16 = 0x346;
    /// Properties that people made themselves come from here on.
    pub const OWN: u16 = 0x3e80;
}

/// The definitions with the names of people's own properties, and those with sizes of letters.
const PROPERTY_NAMES: u16 = 0x02;

pub struct Converted {
    pub board: Board,
    pub rules: Rules,
    pub models: Models,
    pub report: Report,
}

struct Converter<'a> {
    file: &'a File,
    layers: Layers,
    board: Board,
    models: Models,
    report: Report,
    /// Our nets by the keys of theirs.
    nets: HashMap<Key, Net>,
    /// The nets of tracks, vias, pads and shapes.
    items: HashMap<Key, Net>,
    /// Names of properties, by the codes of their fields.
    properties: HashMap<u16, String>,
    letters: Vec<Letters>,
    /// What has been taken over.
    drawn: HashSet<Key>,
    /// Poured shapes that say to which boundary they belong.
    owned: HashMap<Key, Vec<Key>>,
    /// The places of zones on planes, and all copper they could have.
    planes: Vec<(usize, PolySet)>,
    voids: BTreeMap<Layer, PolySet>,
    /// The bodies of the part that is being made.
    bodies: Vec<Body>,
    /// The solids in the file, by the names of their footprints.
    solids: HashMap<String, Vec<u8>>,
    /// The groups that things are in.
    groups: HashMap<Key, Vec<Key>>,
    /// Our groups by the keys of theirs.
    made: HashMap<Key, usize>,
    /// Copies of the silkscreen.
    silk: silk::Silk,
}

pub fn convert(file: &File) -> Converted {
    let mut c = Converter::new(file);
    c.nets();
    let mut owned: HashMap<Key, Vec<Key>> = HashMap::new();
    for (shape, boundary) in c.owners() {
        owned.entry(boundary).or_default().push(shape);
    }
    c.owned = owned;
    // What belongs to parts comes first, so that it does not lie on the board as well.
    c.parts();
    c.tracks();
    c.laser_vias();
    c.drawings();
    c.silk_copies();
    c.planes();
    c.void_areas();
    c.board.merge_zones();
    c.board.rank_zones();
    let rules = c.rules();
    Converted { board: c.board, rules, models: c.models, report: c.report }
}

impl<'a> Converter<'a> {
    fn new(file: &'a File) -> Converter<'a> {
        let mut report = Report::default();
        let layers = Layers::read(file, &mut report);
        let board = Board {
            layers: layers.defs(&mut report),
            nets: vec![String::new()],
            precision: (file.head.unit.ceil() as i32).max(1),
            thickness: 1_600_000,
            tented: (true, true),
            origin: Some(Pt::default()),
            ..Board::default()
        };
        let mut c = Converter {
            file,
            layers,
            board,
            models: Models::default(),
            report,
            nets: HashMap::new(),
            items: HashMap::new(),
            properties: HashMap::new(),
            letters: Vec::new(),
            drawn: HashSet::new(),
            owned: HashMap::new(),
            planes: Vec::new(),
            voids: BTreeMap::new(),
            bodies: Vec::new(),
            solids: HashMap::new(),
            groups: file.groups(),
            made: HashMap::new(),
            silk: silk::Silk::default(),
        };
        for b in &file.blocks {
            match b {
                Block::Definitions(_, Definitions::Letters(all)) if c.letters.is_empty() => {
                    c.letters.clone_from(all);
                }
                Block::Definitions(_, Definitions::Raw(PROPERTY_NAMES, items)) => {
                    for (i, item) in items.iter().enumerate() {
                        let name = &item[..item.len().min(32)];
                        let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
                        let name = ecad_import::letters::decoded(&name[..end]);
                        let ours = ["CDS_", "OHIO_", "MAX_"].iter().any(|s| name.starts_with(s));
                        let noise = ours || matches!(name.as_str(), "OBJECT_INSTANCE" | "SECTION");
                        if !name.trim().is_empty() && !noise {
                            c.properties.insert(code::OWN + i as u16, name.trim().to_owned());
                        }
                    }
                }
                _ => {}
            }
        }
        c.read_solids();
        let stackup = c.stackup();
        let inside = |l: &&StackLayer| !matches!(l.kind, StackKind::Outer(_));
        let thickness: i64 = stackup.iter().filter(inside).map(|l| i64::from(l.thickness)).sum();
        if let Some(thickness) = i32::try_from(thickness).ok().filter(|t| *t > 0) {
            c.board.thickness = thickness;
        }
        c.board.stackup = stackup;
        c
    }

    fn nets(&mut self) {
        for (key, b) in self.file.chain(self.file.head.nets) {
            let Block::Net(n) = b else { continue };
            let name = self.file.string(n.name).trim();
            let net = if name.is_empty() { 0 } else { self.board.net(name) };
            self.nets.insert(key, net);
            for (assignment, b) in self.file.from(n.first, key) {
                let Block::Assignment(a) = b else { continue };
                let items = self.file.from(a.item, assignment);
                self.items.extend(items.map(|(k, _)| (k, net)));
            }
        }
    }

    fn tracks(&mut self) {
        for (key, b) in self.file.all() {
            let since = self.board.counts();
            match b {
                Block::Track(t) if t.on.class == class::COPPER => {
                    let Some(net) = self.items.get(&key).copied() else { continue };
                    let Some(layer) = self.layers.copper(t.on.sub.into()) else { continue };
                    if !self.drawn.insert(key) {
                        continue;
                    }
                    let locked = self.file.field(t.fields, key, code::FIXED).is_some();
                    for s in draw::strokes(self.file, t.first, key) {
                        let (start, mid, end) = match s.geometry {
                            Geometry::Line(a, b) => (a, None, b),
                            Geometry::Arc(a) => (a.start, Some(a.mid), a.end),
                            other => {
                                let d = Drawing::line(other, s.width, layer);
                                self.board.drawings.push(Drawing { net, ..d });
                                continue;
                            }
                        };
                        if s.width <= 0 {
                            let text = "Tracks without a width";
                            self.report.item(Level::Lost, text, self.board.nets[net].as_str());
                            continue;
                        }
                        self.board.tracks.push(Track {
                            start,
                            mid,
                            end,
                            width: s.width,
                            layer,
                            net,
                            locked,
                            mask_opening: None,
                            group: None,
                        });
                    }
                }
                Block::Via(v) => {
                    let Some(net) = self.items.get(&key).copied() else { continue };
                    if !self.drawn.insert(key) {
                        continue;
                    }
                    let locked = self.file.field(v.fields, key, code::FIXED).is_some();
                    if let Some(via) = self.via(v, net) {
                        self.board.vias.push(Via { locked, ..via });
                    } else {
                        self.pad_on_board(v, net);
                    }
                }
                _ => continue,
            }
            self.join_group(key, &since);
        }
    }

    /// A via without a hole is only a spot of copper, such as a test point.
    fn pad_on_board(&mut self, v: &super::blocks::Via, net: Net) {
        let Some(Block::Stack(s)) = self.file.get(v.stack) else {
            let text = "Vias whose padstack is missing in the file";
            self.report.item(Level::Lost, text, self.board.nets[net].as_str());
            return;
        };
        let at = super::blocks::Pad { name: 0, at: v.at, stack: v.stack, flags: 0, angle: 0 };
        for pad in self.pad(s, "", &at, net) {
            let count = self.board.footprints.len();
            self.board.footprints.push(ecad_import::lone(pad, count));
        }
        let text = "Vias without a hole are pads now";
        self.report.item(Level::Changed, text, self.file.string(s.name));
    }

    /// All that lies on the board by itself.
    fn drawings(&mut self) {
        let head = &self.file.head;
        let mut all: Vec<(Key, &Block)> = Vec::new();
        for chain in [head.shapes, head.areas, head.graphics, head.texts, head.marks] {
            all.extend(self.file.chain(chain));
        }
        // Boundaries know which of the shapes were poured for them.
        for (key, b) in &all {
            if b.on().is_some_and(|o| o.class == class::BOUNDARY) && self.drawn.insert(*key) {
                let since = self.board.counts();
                self.copper_area(*key, b);
                self.join_group(*key, &since);
            }
        }
        let shapes = self.file.all().filter(|(key, b)| {
            self.items.contains_key(key) && matches!(b, Block::Area(_) | Block::Rect(_))
        });
        all.extend(shapes);
        for (key, b) in all {
            if self.drawn.insert(key) {
                let since = self.board.counts();
                self.board_drawing(key, b);
                self.join_group(key, &since);
            }
        }
    }

    fn board_drawing(&mut self, key: Key, b: &Block) {
        let Some(on) = b.on() else { return };
        if layers::is_noise(on) || self.is_silk_copy(on, b) {
            return;
        }
        match on.class {
            class::COPPER => match b {
                Block::Text(t) => {
                    let Some(layer) = self.layers.copper(on.sub.into()) else { return };
                    let text = self.text(t, layer);
                    self.board.texts.extend(text);
                }
                _ => self.copper_shape(key, b),
            },
            class::ANTI_COPPER => self.anti_copper(key, b),
            class::ROUTE_KEEPIN..=class::ROUTE_KEEPOUT
            | class::PACKAGE_KEEPIN..=class::PACKAGE_KEEPOUT
            | class::VIA_KEEPOUT
            | class::REGION => {
                let all = self.keepout(key, b);
                self.board.zones.extend(all);
            }
            _ => {
                let Some(layer) = self.layers.get(on) else { return };
                if let Block::Text(t) = b {
                    let layer = if layer == Layer::EDGE { Layer::DWGS } else { layer };
                    let text = self.text(t, layer);
                    self.board.texts.extend(text);
                    return;
                }
                let all = draw::drawings(self.file, key, b, layer);
                self.board.drawings.extend(all);
            }
        }
    }
}
