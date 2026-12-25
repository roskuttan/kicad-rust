//! Boards and footprints.

mod bodies;
mod draw;
mod layers;
mod parts;
mod rules;
mod zones;

use super::archive::{Archive, Document, Sheets};
use super::row::Row;
use super::shape::{MIL, mil};
use crate::board::parts::Free;
use crate::board::zones::{Pours, empty, rank};
use crate::board::{Converted, net_name};
use crate::record::{LARGEST, Origin};
use ecad_geom::{Geometry, Nm};
use ecad_import::board::*;
use ecad_import::{Level, Models, PageNames, Report, Rules, Sides, file_name};
use layers::{Layers, number};
use parts::{Component, Template};
pub use parts::{Need, need};
use rules::{Book, Openings};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A board, or only the footprints of a schematic without one.
#[derive(Default)]
pub struct Drawn {
    pub board: Converted,
    /// The ids that the parts of the board share with those of the schematic, by their keys.
    pub ids: HashMap<String, String>,
    /// The footprints of parts of the schematic, by their designators and the ids of the
    /// footprints.
    pub links: HashMap<(String, String), String>,
}

struct Converter<'a> {
    layers: Layers,
    origin: Origin,
    board: Board,
    models: Models,
    report: Report,
    nets: HashMap<String, Net>,
    pad_nets: HashMap<&'a str, Vec<&'a Row>>,
    /// The letters of texts with a font of their own.
    letters: Vec<&'a Row>,
    ids: HashMap<String, String>,
    openings: Openings,
    free: Free,
    pours: Pours,
    /// There is no schematic, so the board has to have all that is said about parts.
    is_alone: bool,
    has_fonts: bool,
    has_models: bool,
    guessed: bool,
    /// Kinds of lines that nothing here reads, and how many there are.
    unknown: BTreeMap<String, usize>,
}

/// Kinds of lines that say nothing about the board, or that are read elsewhere.
const KNOWN: [&str; 32] = [
    "ACTIVE_LAYER",
    "ATTR",
    "BLOB",
    "CANVAS",
    "COMPONENT",
    "CONFIG",
    "CONNECT",
    "DOCTYPE",
    "DIFF_PAIR",
    "EQ_LEN_GRP",
    "FONT",
    "GROUP",
    "HEAD",
    "LAYER",
    "LAYER_PHYS",
    "META",
    "NET",
    "NET_CLASS",
    "PAD_NET",
    "PANELIZE",
    "PANELIZE_SIDE",
    "PANELIZE_STAMP",
    "PARTITION",
    "POURED",
    "PREFERENCE",
    "PRIMITIVE",
    "PROP",
    "REUSE_BLOCK",
    "RULE",
    "RULE_SELECTOR",
    "RULE_TEMPLATE",
    "SILK_OPTS",
];

/// The zero that the user has set.
fn origin(doc: &Document) -> Origin {
    let r = doc.all("CANVAS").next();
    let get = |name: &str| r.and_then(|r| r.number(name)).unwrap_or(0.0) * MIL;
    Origin { x: get("originX"), y: -get("originY") }
}

/// Reads a board with the footprints of its parts and those of its schematic.
pub fn convert(file: &Archive, board: Option<&Document>, sheets: Option<&Sheets>) -> Drawn {
    let parts = board.map(|d| Component::all(d, file)).unwrap_or_default();
    let sheets = sheets.into_iter().flat_map(|s| &s.sheets);
    let on_sheets: Vec<Component> = sheets.flat_map(|d| Component::all(d, file)).collect();
    let mut used: BTreeMap<Need, usize> = BTreeMap::new();
    for need in parts.iter().chain(&on_sheets).map(Component::need) {
        if file.footprints.contains_key(&need.footprint) {
            *used.entry(need).or_default() += 1;
        }
    }
    let needed: HashSet<&str> = used.keys().map(|n| n.footprint.as_str()).collect();
    let docs = needed.iter().map(|id| &file.footprints[*id]);
    let docs: Vec<&Document> = board.into_iter().chain(docs).collect();

    let mut c = converter(board, &docs, on_sheets.is_empty());
    let templates = c.templates(file, used);
    let mut out = Drawn::default();
    for p in &on_sheets {
        let need = p.need();
        if let Some(t) = templates.get(&need) {
            let name = c.board.templates[t.at].name.clone();
            out.links.insert((p.value("Designator"), need.footprint), name);
        }
    }
    let mut design = Rules::default();
    if let Some(doc) = board {
        let book = Book::read(doc);
        // Everything keeps its place, and drill files are measured from the user's zero.
        c.origin = Origin::default();
        let zero = origin(doc);
        c.board.origin = Some(Origin::default().place(zero.x, zero.y));
        for r in doc.all("PAD_NET") {
            if let Some(serde_json::Value::String(of)) = r.get("component") {
                c.pad_nets.entry(of).or_default().push(r);
            }
        }
        c.letters = doc.all("FONT").collect();
        let poured = zones::Poured::read(doc);
        let mut regions = BTreeMap::new();
        for r in &doc.rows {
            c.row(r, &book, &poured, &mut regions);
        }
        let sides = Sides::of(&c.board);
        for p in &parts {
            c.part(p, templates.get(&p.need()), &sides);
        }
        let pours = std::mem::take(&mut c.pours);
        rank(&mut c.board, pours);
        empty(&mut c.board, &mut c.report);
        c.board.name_parts(&mut c.report);
        design = rules::rules(&book, &c.board, &regions, &mut c.report);
    }
    c.tell();
    out.ids = c.ids;
    out.board = Converted { board: c.board, rules: design, models: c.models, report: c.report };
    out
}

/// All footprints of a library, each as a template by its id.
pub fn library(file: &Archive, needs: Vec<Need>) -> (Converted, HashMap<Need, String>) {
    let docs: Vec<&Document> = file.footprints.values().collect();
    let mut c = converter(None, &docs, false);
    let used = needs.into_iter().map(|n| (n, 1)).collect();
    let names = c.templates(file, used);
    let names = names.into_iter().map(|(n, t)| (n, c.board.templates[t.at].name.clone()));
    let names = names.collect();
    c.tell();
    let board = Board { footprints: std::mem::take(&mut c.board.templates), ..c.board };
    let rules = Rules::default();
    (Converted { board, rules, models: c.models, report: c.report }, names)
}

fn converter<'a>(board: Option<&Document>, docs: &[&Document], is_alone: bool) -> Converter<'a> {
    let mut report = Report::default();
    let layers = Layers::read(board, docs, &mut report);
    let openings = board.map(|d| Book::read(d).openings());
    let openings = openings.unwrap_or(Openings { mask: 50_800, ..Openings::default() });
    let stackup = board.map(|d| layers.stackup(d)).unwrap_or_default();
    let inside = |l: &&StackLayer| !matches!(l.kind, StackKind::Outer(_));
    let thickness: Nm = stackup.iter().filter(inside).map(|l| l.thickness).sum();
    Converter {
        origin: Origin::default(),
        board: Board {
            layers: layers.defs.clone(),
            thickness: if thickness > 0 { thickness } else { 1_600_000 },
            stackup,
            mask_margin: openings.mask,
            paste_margin: openings.paste,
            tented: (openings.vias.0.is_none(), openings.vias.1.is_none()),
            precision: 1_000,
            nets: vec![String::new()],
            ..Board::default()
        },
        layers,
        models: Models::default(),
        report,
        nets: HashMap::new(),
        pad_nets: HashMap::new(),
        letters: Vec::new(),
        ids: HashMap::new(),
        openings,
        free: Free::new(),
        pours: Pours::new(),
        is_alone,
        has_fonts: false,
        has_models: false,
        guessed: false,
        unknown: BTreeMap::new(),
    }
}

impl Converter<'_> {
    /// Reads footprints. Those that are used most keep their names.
    fn templates(
        &mut self,
        file: &Archive,
        used: BTreeMap<Need, usize>,
    ) -> HashMap<Need, Template> {
        let mut used: Vec<(Need, usize)> = used.into_iter().collect();
        used.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let mut names = PageNames::default();
        let mut titles: HashMap<String, Vec<usize>> = HashMap::new();
        let mut out = HashMap::new();
        for (need, _) in used {
            let Some(doc) = file.footprints.get(&need.footprint) else { continue };
            let title = file_name(doc.title.trim());
            let title = if title.is_empty() { "Unnamed".to_owned() } else { title };
            let (mut f, pads) = self.footprint(doc, &need, title.clone());
            // Projects often have the same footprint several times.
            let same = |at: &&usize| is_same(&self.board.templates[**at], &f);
            let known = titles.get(&title).and_then(|all| all.iter().find(same)).copied();
            let at = known.unwrap_or_else(|| {
                let at = self.board.templates.len();
                rename(&mut f, names.take(&title));
                self.board.templates.push(f);
                titles.entry(title).or_default().push(at);
                at
            });
            out.insert(need, Template { at, pads });
        }
        out
    }

    /// What was found out while reading.
    fn tell(&mut self) {
        for (kind, count) in std::mem::take(&mut self.unknown) {
            let text = "Things of a kind that is not known here";
            self.report.item(Level::Lost, text, format!("{kind} ({count})"));
        }
        if self.has_models {
            let text = if self.guessed {
                "The 3D models are only on EasyEDA's servers, not in the file. Simple bodies with the right outlines stand in for them, some with a guessed height"
            } else {
                "The 3D models are only on EasyEDA's servers, not in the file. Simple bodies with the right outlines and heights stand in for them"
            };
            self.report.add(Level::Changed, text);
        }
        if self.has_fonts {
            let text = "Texts in other fonts now have the usual letters, at the same places";
            self.report.add(Level::Changed, text);
        }
    }

    fn net(&mut self, name: &str) -> Net {
        let name = name.trim();
        if name.is_empty() {
            return 0;
        }
        if let Some(n) = self.nets.get(name) {
            return *n;
        }
        let net = self.board.net(&net_name(name));
        self.nets.insert(name.to_owned(), net);
        net
    }

    /// The layers of something.
    fn on(&mut self, r: &Row) -> Vec<Layer> {
        let layer = r.count("layerId").unwrap_or(0);
        if zones::is_cut(r) {
            return vec![Layer::EDGE];
        }
        let layers = self.layers.all(layer);
        if layers.is_empty() && layer != number::AIRWIRES {
            let text = "Things on layers that have no place here";
            self.report.item(Level::Lost, text, format!("{} on layer {layer}", r.kind));
        }
        layers
    }

    /// The same for texts, whose letters would cut the board.
    fn text_layers(&mut self, r: &Row) -> Vec<Layer> {
        let own = |l| if l == Layer::EDGE { Layer::DWGS } else { l };
        self.on(r).into_iter().map(own).collect()
    }

    /// Counts what nothing here reads.
    fn other(&mut self, r: &Row) {
        if r.kind == "OBJ" {
            let text = "Pictures and files that were put into the drawing";
            self.report.item(Level::Lost, text, r.text("fileName"));
        } else if !KNOWN.contains(&r.kind.as_str()) {
            *self.unknown.entry(r.kind.clone()).or_default() += 1;
        }
    }

    /// Something that lies on the board by itself.
    fn row(
        &mut self,
        r: &Row,
        book: &Book,
        poured: &zones::Poured,
        regions: &mut BTreeMap<String, String>,
    ) {
        match r.kind.as_str() {
            "LINE" | "ARC" | "POLY" => self.track(r),
            "VIA" => {
                let via = self.via(r).map(|v| self.spanned(v, r, book));
                self.board.vias.extend(via);
            }
            "PAD" => self.free_pad(r),
            "FILL" if self.drilled(r).is_some() => self.free_pad(r),
            "FILL" => {
                let net = self.net(&r.text("netName"));
                let mut all = self.draw(r);
                all.iter_mut()
                    .filter(|d| d.layers.iter().any(Layer::is_copper))
                    .for_each(|d| d.net = net);
                self.board.drawings.extend(all);
                if r.yes("isBridgingCopper") {
                    let text = "Copper that joins several nets on purpose. The design check will report it as a short circuit";
                    self.report.item(Level::Changed, text, r.text("netName"));
                }
            }
            "IMAGE" => {
                let all = self.draw(r);
                self.group("Picture", all);
            }
            "STRING" => self.free_text(r),
            "POUR" => self.copper_area(r, book, poured),
            "TEARDROP" => self.teardrop(r),
            "REGION" => {
                let mut all = self.region(r);
                if r.text("regionType") == "CONSTRAINT" {
                    let name = r.text("name").into_owned();
                    let taken = regions.values().any(|n| *n == name);
                    let name =
                        if name.is_empty() || taken { format!("Region {}", r.id) } else { name };
                    all.iter_mut().for_each(|z| z.name.clone_from(&name));
                    regions.insert(r.id.clone(), name);
                }
                self.board.zones.extend(all);
            }
            "DIMENSION" => self.dimension(r),
            _ => self.other(r),
        }
    }

    fn track(&mut self, r: &Row) {
        let width = r.number("width").map_or(0, mil);
        let layers = self.on(r);
        if !layers.iter().any(|l| l.is_copper()) || width <= 0 {
            let all = self.draw(r);
            self.board.drawings.extend(all);
            return;
        }
        let net = self.net(&r.text("netName"));
        for g in self.lines(r) {
            let (start, mid, end) = match g {
                Geometry::Line(a, b) => (a, None, b),
                Geometry::Arc(a) => (a.start, Some(a.mid), a.end),
                other => {
                    let line =
                        |l: &Layer| Drawing { net, ..Drawing::line(other.clone(), width, *l) };
                    self.board.drawings.extend(layers.iter().map(line));
                    continue;
                }
            };
            for layer in &layers {
                self.board.tracks.push(Track {
                    group: None,
                    start,
                    mid,
                    end,
                    width,
                    layer: *layer,
                    net,
                    locked: r.yes("locked"),
                    mask_opening: None,
                });
            }
        }
    }

    fn via(&mut self, r: &Row) -> Option<Via> {
        let size = |name: &str| r.number(name).map(|v| mil(v).min(LARGEST)).filter(|v| *v > 0);
        let hole = size("holeDiameter")?;
        let get = |name: &str| r.number(name).unwrap_or(0.0) * MIL;
        let covered = |name: &str| r.number(name).map(|v| v <= rules::COVERED);
        Some(Via {
            group: None,
            position: self.origin.place(get("centerX"), -get("centerY")),
            hole,
            size: size("viaDiameter")?.max(hole),
            sizes: Vec::new(),
            top: Layer::F_CU,
            bottom: Layer::B_CU,
            micro: false,
            net: self.net(&r.text("netName")),
            locked: r.yes("locked"),
            tented: (covered("topSolderExpansion"), covered("bottomSolderExpansion")),
            filled: false,
            capped: false,
            unconnected: parts::unconnected(r),
        })
    }

    /// Gives a via its layers if it does not go through the whole board.
    fn spanned(&mut self, via: Via, r: &Row, book: &Book) -> Via {
        let kind = r.text("ruleName");
        if kind.is_empty() {
            return via;
        }
        let layers = book.blind(&kind);
        let layers = layers.and_then(|(a, b)| self.layers.get(a).zip(self.layers.get(b)));
        let Some((a, b)) = layers else {
            let text = "Vias that only join some layers and now go through the whole board, as the file does not say which layers";
            self.report.item(Level::Changed, text, kind);
            return via;
        };
        let (top, bottom) = if a.copper_depth() <= b.copper_depth() { (a, b) } else { (b, a) };
        Via { top, bottom, ..via }
    }
}

fn rename(f: &mut Footprint, name: String) {
    f.key.clone_from(&name);
    f.fields[1].text.text.clone_from(&name);
    f.name = name;
}

/// Whether footprints differ in nothing but their names.
fn is_same(a: &Footprint, b: &Footprint) -> bool {
    a.pads.len() == b.pads.len() && a.drawings.len() == b.drawings.len() && {
        let mut b = b.clone();
        rename(&mut b, a.name.clone());
        *a == b
    }
}
