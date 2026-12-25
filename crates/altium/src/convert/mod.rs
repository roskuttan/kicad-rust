//! Makes a board of what is in a file.

mod bodies;
mod copper;
mod dimensions;
mod edge;
mod joined;
mod pads;
mod parts;
mod rules;
mod texts;
mod zones;

use crate::document::Document;
use crate::layers::{Layers, Place, thickness};
use crate::props::Props;
use crate::records::PadLayer;
use crate::rules::RuleBook;
use crate::scope::Classes;
use ecad_geom::{Angle, Nm, Pt};
use ecad_import::board::{Board, Layer, LayerSet, Net, Via};
use ecad_import::{Level, Models, Report};
use ecad_poly::PolySet;
pub use parts::reference;
pub use rules::{Called, design_rules};
use std::collections::HashMap;

/// A board and what is needed to put it into a project.
#[derive(Clone, Debug, Default)]
pub struct Converted {
    pub board: Board,
    pub report: Report,
    pub rules: RuleBook,
    pub classes: Classes,
    /// Altium's names of the nets of the board, in the same order.
    pub net_names: Vec<String>,
    pub layers: Layers,
    /// Variables the texts of the board use that only the project can know.
    pub variables: Vec<String>,
    /// For each part of the board: the ids of its sheet and symbol in the schematic.
    pub links: Vec<PartLink>,
    pub models: Models,
    /// Footprints that became several: the name in the file and ours.
    pub variants: Vec<(String, String)>,
    /// The numbers of the nets after the schematic gave them their names.
    pub new_nets: Vec<Net>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PartLink {
    /// Names of the sheets on the way to it.
    pub path: String,
    /// Ids of the sheet symbols and of the part, separated by `\`.
    pub id: String,
}

struct Converter<'a> {
    doc: &'a Document,
    layers: Layers,
    rules: RuleBook,
    classes: Classes,
    board: Board,
    report: Report,
    /// Our nets for those of the file.
    nets: Vec<Net>,
    net_names: Vec<String>,
    /// The zone of each polygon, if it has one.
    polygons: Vec<Option<usize>>,
    variables: Vec<String>,
    links: Vec<PartLink>,
    /// Copper of parts that has to be joined with their pads.
    loose: Vec<joined::Loose>,
    loose_vias: Vec<(usize, Via)>,
    /// Numbers of tracks that are only dots.
    dots: Vec<usize>,
    keepouts: Vec<zones::KeepoutShape>,
    /// Copper of the zones made from polygons, which come first, and the order they were poured in.
    poured: Vec<PolySet>,
    pour_order: Vec<i64>,
    /// There are planes, on which holes have no rings.
    planes_poured: bool,
    /// How many pads each part has.
    pins: Vec<usize>,
    /// Openings of the paste stencil by the number of the pad: on the front or not, and what.
    masks: HashMap<usize, Vec<(bool, PadLayer)>>,
    /// How many parts were made for pads without one, by the start of their name.
    free_pads: HashMap<&'static str, u32>,
    models: Models,
}

/// Where a drawing goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Owner {
    Board,
    Part(usize),
}

pub fn convert(doc: &Document) -> Converted {
    let mut report = Report::default();
    let has_edge = doc.board.has("VX2");
    let layers = if doc.library {
        Layers::read_library(&doc.board, &mut report)
    } else {
        Layers::read(&doc.board, has_edge, &mut report)
    };
    let mut c = Converter {
        doc,
        rules: RuleBook::read(&doc.rules),
        classes: classes(doc),
        board: Board {
            layers: layers.defs.clone(),
            stackup: layers.stackup.clone(),
            thickness: thickness(&layers.stackup),
            nets: vec![String::new()],
            ..Board::default()
        },
        layers,
        report,
        nets: Vec::new(),
        net_names: vec![String::new()],
        polygons: Vec::new(),
        variables: Vec::new(),
        links: Vec::new(),
        loose: Vec::new(),
        loose_vias: Vec::new(),
        dots: Vec::new(),
        keepouts: Vec::new(),
        poured: Vec::new(),
        pour_order: Vec::new(),
        planes_poured: false,
        pins: vec![0; doc.components.len()],
        masks: HashMap::new(),
        free_pads: HashMap::new(),
        models: Models::default(),
    };
    let origin = |k: &str| doc.board.length(k).unwrap_or(0);
    c.board.origin = Some(Pt { x: origin("ORIGINX"), y: -origin("ORIGINY") });
    let expansion =
        |kind| c.rules.usual(kind).and_then(|r| r.props.length("EXPANSION")).unwrap_or(0);
    (c.board.mask_margin, c.board.paste_margin) =
        (expansion("SolderMaskExpansion"), expansion("PasteMaskExpansion"));

    for (stream, read, there) in &doc.damaged {
        let text = "Parts of the file are damaged and could not be read";
        c.report.item(Level::Lost, text, format!("{stream}: {read} of {there}"));
    }
    c.read_nets();
    c.read_parts();
    c.read_polygons();
    for part in doc.pads.iter().filter_map(|p| p.head.component) {
        c.pins.get_mut(part).into_iter().for_each(|n| *n += 1);
    }
    c.read_masks();
    c.read_pads();
    c.read_arcs();
    c.read_tracks();
    c.read_dots();
    c.read_vias();
    c.read_fills();
    c.read_regions();
    c.read_texts();
    c.join_copper();
    let edge = if doc.library { None } else { c.read_edge() };
    c.read_planes(edge.as_ref());
    c.finish_zones();
    c.finish_keepouts();
    c.read_rooms();
    c.read_bodies();
    c.finish_parts();
    c.read_dimensions();
    Converted {
        board: c.board,
        report: c.report,
        rules: c.rules,
        classes: c.classes,
        net_names: c.net_names,
        layers: c.layers,
        variables: c.variables,
        links: c.links,
        models: c.models,
        variants: Vec::new(),
        new_nets: Vec::new(),
    }
}

fn classes(doc: &Document) -> Classes {
    let mut out = Classes::default();
    for p in &doc.classes {
        // Those hold everything and say nothing about their members.
        if p.yes("SUPERCLASS") {
            continue;
        }
        let members = (0..).map_while(|i| p.get(&format!("M{i}")).map(str::to_owned)).collect();
        let table = match p.int("KIND") {
            Some(0) => &mut out.nets,
            Some(1) => &mut out.components,
            Some(3) => &mut out.pads,
            Some(6) => &mut out.pairs,
            Some(7) => &mut out.polygons,
            _ => continue,
        };
        let name = p.text("NAME").to_lowercase();
        out.written.entry(name.clone()).or_insert_with(|| p.text("NAME").to_owned());
        table.entry(name).or_insert_with(Vec::new).extend::<Vec<String>>(members);
    }
    let pair =
        |p: &Props| ["NAME", "POSITIVENETNAME", "NEGATIVENETNAME"].map(|k| p.text(k).to_owned());
    out.pair_nets = doc.pairs.iter().map(pair).map(|[a, b, c]| (a, b, c)).collect();
    out
}

impl Converter<'_> {
    fn read_nets(&mut self) {
        let mut known: HashMap<String, Net> = HashMap::new();
        for (i, p) in self.doc.nets.iter().enumerate() {
            let mut name = p.text("NAME").to_owned();
            if name.is_empty() {
                name = (i..)
                    .map(|i| format!("Net{i}"))
                    .find(|n| !known.contains_key(n))
                    .unwrap_or_default();
                self.report.item(Level::Info, "Nets without a name got one", name.as_str());
            }
            let net = *known.entry(name.clone()).or_insert_with(|| {
                self.board.nets.push(crate::names::net(&name));
                self.net_names.push(name);
                self.board.nets.len() - 1
            });
            self.nets.push(net);
        }
    }

    fn net(&self, net: Option<usize>) -> Net {
        net.and_then(|n| self.nets.get(n)).copied().unwrap_or(0)
    }

    /// Our layers for one of Altium's. Says so if there are none.
    fn layers_of(&mut self, number: u32, what: &str) -> Vec<Layer> {
        match self.layers.place(number) {
            Place::One(l) => vec![l],
            // How many the board will have is not known in a library.
            Place::Multi if self.doc.library => LayerSet::ALL_COPPER.iter().collect(),
            Place::Multi => self.layers.copper().iter().collect(),
            Place::Off => {
                let text = "Drawings on mechanical layers that are switched off were left out";
                self.report.item(Level::Info, text, self.layers.name(number));
                Vec::new()
            }
            Place::Nowhere => {
                let text = format!("{what} on layers the board does not have");
                self.report.item(Level::Lost, text, self.layers.name(number));
                Vec::new()
            }
        }
    }

    fn owner(&self, component: Option<usize>) -> Owner {
        match component {
            Some(c) if c < self.doc.components.len() => Owner::Part(c),
            _ => Owner::Board,
        }
    }

    fn part_name(&self, owner: Owner) -> String {
        match owner {
            Owner::Board => String::new(),
            Owner::Part(i) => self.board.footprints[i].reference().to_owned(),
        }
    }

    /// Where a place on the board is for the owner's drawings.
    fn local(&self, owner: Owner, p: Pt) -> Pt {
        match owner {
            Owner::Board => p,
            Owner::Part(i) => self.board.footprints[i].local(p),
        }
    }

    /// How far the solder mask and paste openings of a primitive reach over it, where it has
    /// openings at all.
    fn openings(&self, kind: &str, index: usize) -> (Option<Nm>, Option<Nm>) {
        let Some(p) = self.doc.extended.get(&(kind.to_owned(), index)) else { return (None, None) };
        if p.text("TYPE") != "Mask" {
            return (None, None);
        }
        let read = |mask: &str, rule: Nm| match p.text(&format!("{mask}EXPANSIONMODE")) {
            "Manual" => p.length(&format!("{mask}EXPANSION_MANUAL")),
            "Rule" => Some(rule),
            _ => None,
        };
        (read("SOLDERMASK", self.board.mask_margin), read("PASTEMASK", self.board.paste_margin))
    }
}

fn angle(degrees: f64) -> Angle {
    // Files have angles such as 89.99999999999.
    Angle((degrees * 1e6).round() / 1e6).normalized()
}
