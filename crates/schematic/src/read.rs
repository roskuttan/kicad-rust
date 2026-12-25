//! Reads schematic pages from KiCad 6 to KiCad 11. Follows `SCH_IO_KICAD_SEXPR_PARSER`.

use crate::graphics::Drawing;
use crate::model::*;
use crate::variants::{by_path, differences};
use ecad_edit::History;
use ecad_project::{BusAlias, Image, Paper, Pictures};
use ecad_geom::{Nm, Pt, parse_mm, pt};
use ecad_sexpr::{Doc, Kind, NodeId};
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Debug)]
pub enum ReadError {
    Syntax(ecad_sexpr::Error),
    /// The file is something else. Holds its first word.
    NotASchematic(String),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Syntax(e) => e.fmt(f),
            ReadError::NotASchematic(what) => {
                write!(f, "expected a schematic but found '{what}'")
            }
        }
    }
}

impl std::error::Error for ReadError {}

impl From<ecad_sexpr::Error> for ReadError {
    fn from(e: ecad_sexpr::Error) -> Self {
        ReadError::Syntax(e)
    }
}

/// Up to this format, `~...~` drew a bar over a text.
const LAST_TILDE_PAIRS: u32 = 20210605;
/// Up to this format, a lone `~` meant an empty text.
const LAST_TILDE_IS_EMPTY: u32 = 20250317;
/// What files leave out.
const NAME_OFFSET: Nm = 508_000;
const PIN_TEXT: Nm = 1_270_000;
const FLAG_LENGTH: Nm = 2_540_000;

impl Page {
    pub fn parse(text: impl Into<String>) -> Result<Page, ReadError> {
        Page::from_doc(Doc::parse(text)?)
    }

    pub fn from_doc(doc: Doc) -> Result<Page, ReadError> {
        let root = doc.root();
        match doc.head(root) {
            Some("kicad_sch") => {}
            other => return Err(ReadError::NotASchematic(other.unwrap_or("").to_owned())),
        }
        let version = version(&doc);
        let mut page = Page {
            doc,
            version,
            uuid: String::new(),
            paper: Paper::default(),
            title_block: Vec::new(),
            library: Vec::new(),
            symbols: Vec::new(),
            lines: Vec::new(),
            bus_entries: Vec::new(),
            junctions: Vec::new(),
            no_connects: Vec::new(),
            labels: Vec::new(),
            directives: Vec::new(),
            sheets: Vec::new(),
            drawings: Vec::new(),
            bus_aliases: Vec::new(),
            symbol_instances: Vec::new(),
            page_numbers: Vec::new(),
            others: Vec::new(),
            history: History::default(),
            pictures: Pictures::default(),
        };
        page.read();
        Ok(page)
    }

    /// Reads all items again after a change. Symbols in the page's library never change, so only
    /// new ones are read.
    pub(crate) fn read(&mut self) {
        let mut known: HashMap<NodeId, LibSymbol> =
            std::mem::take(&mut self.library).into_iter().map(|s| (s.node, s)).collect();
        self.symbols.clear();
        self.lines.clear();
        self.bus_entries.clear();
        self.junctions.clear();
        self.no_connects.clear();
        self.labels.clear();
        self.directives.clear();
        self.sheets.clear();
        self.drawings.clear();
        self.bus_aliases.clear();
        self.symbol_instances.clear();
        self.page_numbers.clear();
        self.others.clear();
        let doc = &self.doc;
        let version = version(doc);
        if version != self.version {
            self.version = version;
            known.clear();
        }
        let r = Reader { doc, version };
        for n in doc.args(doc.root()) {
            let Some(head) = doc.head(n) else { continue };
            match head {
                "version" | "generator" | "generator_version" | "host" => {}
                "embedded_fonts" | "embedded_files" => {}
                "uuid" => self.uuid = r.text(n, 0),
                "paper" | "page" => self.paper = Paper::read(r.doc, n),
                "title_block" => self.title_block = r.title_block(n),
                "lib_symbols" => {
                    let symbol = |s| known.remove(&s).unwrap_or_else(|| r.lib_symbol(s));
                    self.library = doc.find_all(n, "symbol").map(symbol).collect();
                }
                "symbol" => self.symbols.push(r.symbol(n)),
                "wire" | "bus" => self.lines.push(r.line(n, head == "bus")),
                "bus_entry" => {
                    let from = r.at(n);
                    let size = doc.find(n, "size").map_or(pt(0, 0), |s| r.point(s));
                    let to = pt(from.x + size.x, from.y + size.y);
                    self.bus_entries.push(BusEntry { node: n, from, to, pen: r.pen(n) });
                }
                "junction" => self.junctions.push(r.mark(n)),
                "no_connect" => self.no_connects.push(r.mark(n)),
                "label" => self.labels.push(r.label(n, LabelKind::Local)),
                "global_label" => self.labels.push(r.label(n, LabelKind::Global)),
                "hierarchical_label" => self.labels.push(r.label(n, LabelKind::Hierarchical)),
                "netclass_flag" | "directive_label" => self.directives.push(r.directive(n)),
                "sheet" => self.sheets.push(r.sheet(n)),
                "bus_alias" => self.bus_aliases.push(BusAlias {
                    name: r.overbars(r.text(n, 0)),
                    members: doc.find(n, "members").map_or(Vec::new(), |m| {
                        doc.args(m).map(|a| r.overbars(doc.text(a).into_owned())).collect()
                    }),
                }),
                "symbol_instances" => {
                    self.symbol_instances =
                        doc.find_all(n, "path").map(|p| r.symbol_instance(p, String::new())).collect();
                }
                "sheet_instances" => self.page_numbers = r.page_numbers(n),
                other => match r.drawing(n, false) {
                    Some(d) => self.drawings.push(d),
                    None => self.others.push((other.to_owned(), n)),
                },
            }
        }
        let by_name: HashMap<&str, usize> =
            self.library.iter().enumerate().map(|(i, l)| (l.name.as_str(), i)).collect();
        for s in &mut self.symbols {
            // `lib_id` holds the name the page's library knows this symbol by, until here.
            let own = doc.find(s.node, "lib_name").map(|l| no_slash(r.text(l, 0)));
            s.lib = by_name.get(own.as_deref().unwrap_or(&s.lib_id)).copied();
        }
    }

    pub fn images(&self) -> Vec<Image> {
        let all = self.others.iter().filter(|(kind, _)| kind == "image");
        all.filter_map(|(_, n)| self.pictures.image(&self.doc, *n, self.version, false)).collect()
    }

    /// The fields of a symbol in the page's library.
    pub fn lib_fields(&self, symbol: &LibSymbol) -> Vec<Field> {
        Reader { doc: &self.doc, version: self.version }.fields(symbol.node)
    }

    /// The lines that have a point between their ends.
    pub fn lines_through(&self, p: Pt) -> impl Iterator<Item = usize> + '_ {
        let all = self.lines.iter().enumerate();
        all.filter(move |(_, l)| crate::island::is_inside(l, p)).map(|(i, _)| i)
    }

    /// The library symbol that holds the pins of `symbol`.
    pub fn lib(&self, symbol: &Symbol) -> Option<&LibSymbol> {
        symbol.lib.map(|i| &self.library[i])
    }
}

/// Reads the first symbol of a symbol library as pages have it, with its fields.
pub fn read_lib_symbol(doc: &Doc) -> Option<(LibSymbol, Vec<Field>)> {
    let root = doc.root();
    let version = doc.find(root, "version").and_then(|n| doc.raw(doc.arg(n, 0)?).parse().ok());
    let r = Reader { doc, version: version.unwrap_or(0) };
    let symbol = doc.find(root, "symbol")?;
    Some((r.lib_symbol(symbol), r.fields(symbol)))
}

/// Early files wrote a slash in a library name this way.
fn no_slash(s: String) -> String {
    if s.contains("{slash}") { s.replace("{slash}", "/") } else { s }
}

fn step(v: Nm) -> Nm {
    ((v as i64 + 50 * v.signum() as i64) / 100 * 100) as Nm
}

/// A point as schematics know it.
pub(crate) fn on_grid(p: Pt) -> Pt {
    pt(step(p.x), step(p.y))
}

pub(crate) struct Reader<'a> {
    pub doc: &'a Doc,
    pub version: u32,
}

impl Reader<'_> {
    pub fn text(&self, n: NodeId, index: usize) -> String {
        self.doc.arg(n, index).map_or(String::new(), |a| self.doc.text(a).into_owned())
    }

    /// The text of the first argument of the child called `head`.
    pub fn text_of(&self, n: NodeId, head: &str) -> String {
        self.doc.find(n, head).map_or(String::new(), |c| self.text(c, 0))
    }

    pub fn int(&self, n: NodeId, head: &str) -> Option<u32> {
        self.doc.raw(self.doc.arg(self.doc.find(n, head)?, 0)?).parse().ok()
    }

    /// `(hide yes)`, `(hide)` or a bare `hide`.
    pub fn flag(&self, n: NodeId, head: &str, default: bool) -> bool {
        if let Some(c) = self.doc.find(n, head) {
            return self.doc.arg(c, 0).is_none_or(|a| matches!(self.doc.raw(a), "yes" | "true"));
        }
        default || self.doc.args(n).any(|a| self.doc.head(a).is_none() && self.doc.raw(a) == head)
    }

    /// Schematics work in steps of 100 nm, and points only connect if they are equal.
    pub fn length(&self, n: NodeId, index: usize) -> Nm {
        let v = self.doc.arg(n, index).and_then(|a| parse_mm(self.doc.raw(a))).unwrap_or(0);
        step(v)
    }

    pub fn point(&self, n: NodeId) -> Pt {
        pt(self.length(n, 0), self.length(n, 1))
    }

    fn at(&self, n: NodeId) -> Pt {
        self.doc.find(n, "at").map_or(pt(0, 0), |a| self.point(a))
    }

    pub fn degrees(&self, n: NodeId) -> i32 {
        let angle = self.doc.find(n, "at").and_then(|a| self.doc.arg(a, 2));
        angle.and_then(|a| self.doc.raw(a).parse::<f64>().ok()).unwrap_or(0.0).round() as i32
    }

    pub fn overbars(&self, s: String) -> String {
        if self.version <= LAST_TILDE_PAIRS { ecad_sexpr::markup::modern_overbars(&s) } else { s }
    }

    fn maybe_empty(&self, s: String) -> String {
        if s == "~" && self.version <= LAST_TILDE_IS_EMPTY { String::new() } else { s }
    }

    fn title_block(&self, n: NodeId) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for c in self.doc.args(n) {
            let name = match self.doc.head(c) {
                Some("title") => "TITLE",
                Some("date") => "ISSUE_DATE",
                Some("rev") => "REVISION",
                Some("company") => "COMPANY",
                Some("comment") => {
                    out.push((format!("COMMENT{}", self.text(c, 0)), self.text(c, 1)));
                    continue;
                }
                _ => continue,
            };
            out.push((name.to_owned(), self.text(c, 0)));
        }
        out
    }

    fn fields(&self, n: NodeId) -> Vec<Field> {
        let field = |p| {
            let private = self.doc.arg(p, 0).is_some_and(|a| {
                self.doc.kind(a) == Kind::Atom && self.doc.raw(a) == "private"
            });
            let first = private as usize;
            let (name, value) = (self.text(p, first), self.maybe_empty(self.text(p, first + 1)));
            let value = if name == "Value" { self.overbars(value) } else { value };
            Field {
                node: p,
                name,
                value,
                at: self.at(p),
                vertical: self.is_vertical(p),
                style: self.text_style(p),
                show_name: self.flag(p, "show_name", false),
                private,
                fixed: self.flag(p, "do_not_autoplace", false),
            }
        };
        self.doc.find_all(n, "property").map(field).collect()
    }

    fn lib_symbol(&self, n: NodeId) -> LibSymbol {
        let doc = self.doc;
        let name = no_slash(self.text(n, 0));
        let power = match doc.find(n, "power") {
            None => Power::No,
            Some(p) if self.text(p, 0) == "local" => Power::Local,
            Some(_) => Power::Global,
        };
        let (names, numbers) = (doc.find(n, "pin_names"), doc.find(n, "pin_numbers"));
        let mut s = LibSymbol {
            node: n,
            extends: doc.find(n, "extends").map(|e| no_slash(self.text(e, 0))),
            power,
            reference: String::new(),
            units: 1,
            unit_names: Vec::new(),
            pins: Vec::new(),
            drawings: Vec::new(),
            name_offset: names
                .and_then(|c| doc.find(c, "offset"))
                .map_or(NAME_OFFSET, |o| self.length(o, 0)),
            names_hidden: names.is_some_and(|c| self.flag(c, "hide", false)),
            numbers_hidden: numbers.is_some_and(|c| self.flag(c, "hide", false)),
            same_number_joined: self.flag(n, "duplicate_pin_numbers_are_jumpers", false),
            jumpers: doc.find(n, "jumper_pin_groups").map_or(Vec::new(), |g| {
                doc.args(g)
                    .map(|c| doc.children(c).map(|x| doc.text(x).into_owned()).collect())
                    .collect()
            }),
            footprints: doc.find(n, "associated_footprints").map_or(Vec::new(), |f| {
                doc.find_all(f, "footprint")
                    .map(|f| (self.text(f, 0), self.text_of(f, "map")))
                    .collect()
            }),
            pin_maps: doc.find(n, "pin_maps").map_or(Vec::new(), |m| {
                doc.find_all(m, "pin_map")
                    .map(|m| PinMap { name: self.text(m, 0), entries: self.pairs(m, "entry") })
                    .collect()
            }),
            filters: Vec::new(),
            keywords: String::new(),
            description: String::new(),
            name,
        };
        for p in doc.find_all(n, "property") {
            match self.text(p, 0).as_str() {
                "Reference" => s.reference = self.text(p, 1),
                "ki_keywords" => s.keywords = self.text(p, 1),
                "Description" | "ki_description" => {
                    s.description = self.maybe_empty(self.text(p, 1));
                }
                "ki_fp_filters" => {
                    let all = self.text(p, 1);
                    s.filters = all.split_whitespace().map(ecad_sexpr::markup::unescape).collect();
                }
                _ => {}
            }
        }
        s.pins.extend(doc.find_all(n, "pin").map(|p| self.lib_pin(p, 1, 1)));
        s.drawings.extend(doc.args(n).filter_map(|d| self.drawing(d, true)));
        for part in doc.find_all(n, "symbol") {
            // The name ends in the unit and the body style, such as `LM358_1_1`.
            let part_name = self.text(part, 0);
            let mut ends = part_name.rsplitn(3, '_');
            let mut number = || ends.next().and_then(|e| e.parse().ok()).unwrap_or(1);
            let (body, unit) = (number(), number());
            s.units = s.units.max(unit);
            if let Some(u) = doc.find(part, "unit_name") {
                s.unit_names.push((unit, self.text(u, 0)));
            }
            s.pins.extend(doc.find_all(part, "pin").map(|p| self.lib_pin(p, unit, body)));
            let drawings = doc.args(part).filter_map(|d| self.drawing(d, true));
            s.drawings.extend(drawings.map(|d| Drawing { unit, body, ..d }));
        }
        s
    }

    /// The two texts in every child called `head`.
    fn pairs(&self, n: NodeId, head: &str) -> Vec<(String, String)> {
        self.doc.find_all(n, head).map(|e| (self.text(e, 0), self.text(e, 1))).collect()
    }

    fn lib_pin(&self, n: NodeId, unit: u32, body: u32) -> LibPin {
        let doc = self.doc;
        let kind = |s: &str| PinKind::parse(s).unwrap_or(PinKind::Unspecified);
        let label = |head| self.overbars(self.maybe_empty(self.text_of(n, head)));
        let size = |head| doc.find(n, head).map_or(PIN_TEXT, |c| self.text_style(c).size.y);
        let shape = |s: &str| PinShape::parse(s).unwrap_or(PinShape::Line);
        let at = self.at(n);
        LibPin {
            node: n,
            name: label("name"),
            number: label("number"),
            kind: kind(&self.text(n, 0)),
            at: pt(at.x, -at.y),
            angle: self.degrees(n).rem_euclid(360) as u16,
            length: doc.find(n, "length").map_or(0, |l| self.length(l, 0)),
            hidden: self.flag(n, "hide", false),
            shape: shape(&self.text(n, 1)),
            name_size: size("name"),
            number_size: size("number"),
            unit,
            body,
            alternates: doc
                .find_all(n, "alternate")
                .map(|a| (self.text(a, 0), kind(&self.text(a, 1)), shape(&self.text(a, 2))))
                .collect(),
        }
    }

    fn symbol(&self, n: NodeId) -> Symbol {
        let doc = self.doc;
        let mirror = match self.text_of(n, "mirror").as_str() {
            "x" => Some(Mirror::UpsideDown),
            "y" => Some(Mirror::LeftRight),
            _ => None,
        };
        let instances = doc.find(n, "instances").map_or(Vec::new(), |i| {
            doc.find_all(i, "project")
                .flat_map(|p| doc.find_all(p, "path").map(move |path| (p, path)))
                .map(|(p, path)| self.symbol_instance(path, self.text(p, 0)))
                .collect()
        });
        let mut fields = self.fields(n);
        // Fields that once said what `exclude_from_sim` says now.
        let old = [("Sim.Enable", "0"), ("Spice_Netlist_Enabled", "N")];
        let left_out = fields.iter().any(|f| old.contains(&(f.name.as_str(), f.value.as_str())));
        fields.retain(|f| old.iter().all(|(name, _)| f.name != *name));
        let mut names = HashSet::new();
        for f in &mut fields {
            let own = ["Reference", "Value", "Footprint", "Datasheet", "Description"];
            let own = own.iter().find(|o| o.eq_ignore_ascii_case(&f.name));
            if let Some(name) = own.filter(|o| !names.contains(**o)) {
                f.name = (*name).to_owned();
            } else if own.is_some() || names.contains(&f.name) {
                let free = (1..).map(|i| format!("{}_{i}", f.name)).find(|n| !names.contains(n));
                f.name = free.unwrap_or_default();
            }
            names.insert(f.name.clone());
        }
        Symbol {
            node: n,
            uuid: self.text_of(n, "uuid"),
            lib_id: no_slash(self.text_of(n, "lib_id")),
            lib: None,
            at: self.at(n),
            turn: Turn::new(self.degrees(n), mirror),
            unit: self.int(n, "unit").unwrap_or(1),
            body: self.int(n, "body_style").or_else(|| self.int(n, "convert")).unwrap_or(1),
            on_board: self.yes(n, "on_board"),
            in_bom: self.yes(n, "in_bom"),
            in_simulation: !self.flag(n, "exclude_from_sim", false) && !left_out,
            in_position_files: self.yes(n, "in_pos_files"),
            dnp: self.flag(n, "dnp", false),
            fields,
            fields_placed: ecad_edit::values::yes(doc, n, "fields_autoplaced"),
            instances,
            alternates: doc
                .find_all(n, "pin")
                .filter_map(|p| Some((self.text(p, 0), self.text(doc.find(p, "alternate")?, 0))))
                .collect(),
            pin_map: doc
                .find(n, "pin_map_override")
                .map_or(PinMapChoice::default(), |o| pin_map(doc, self.version, o)),
        }
    }

    /// A setting that is on unless the file says no.
    fn yes(&self, n: NodeId, head: &str) -> bool {
        self.doc.find(n, head).is_none_or(|_| self.flag(n, head, true))
    }

    fn symbol_instance(&self, path: NodeId, project: String) -> SymbolInstance {
        SymbolInstance {
            project,
            path: self.text(path, 0),
            reference: self.text_of(path, "reference"),
            unit: self.int(path, "unit").unwrap_or(1),
            value: self.maybe_empty(self.text_of(path, "value")),
            variants: differences(self.doc, path, self.version),
        }
    }

    /// Page numbers in the `path` lists directly below `n`.
    fn page_numbers(&self, n: NodeId) -> Vec<(String, String)> {
        let number = |p| (self.text(p, 0), self.text_of(p, "page"));
        self.doc.find_all(n, "path").map(number).collect()
    }

    fn line(&self, n: NodeId, is_bus: bool) -> Line {
        let mut points = self.doc.find(n, "pts").into_iter().flat_map(|p| self.doc.args(p));
        let mut next = || points.next().map_or(pt(0, 0), |p| self.point(p));
        Line { node: n, from: next(), to: next(), is_bus, pen: self.pen(n) }
    }

    fn mark(&self, n: NodeId) -> Mark {
        let diameter = self.doc.find(n, "diameter").map_or(0, |d| self.length(d, 0));
        Mark { node: n, at: self.at(n), diameter, color: self.color(n) }
    }

    fn directive(&self, n: NodeId) -> Directive {
        Directive {
            node: n,
            at: self.at(n),
            shape: match self.text_of(n, "shape").as_str() {
                "dot" => FlagShape::Dot,
                "diamond" => FlagShape::Diamond,
                "rectangle" => FlagShape::Rectangle,
                _ => FlagShape::Round,
            },
            length: self.doc.find(n, "length").map_or(FLAG_LENGTH, |l| self.length(l, 0)),
            vertical: self.is_vertical(n),
            style: self.text_style(n),
            fields: self.fields(n),
        }
    }

    fn shape(&self, word: &str) -> Shape {
        match word {
            "input" => Shape::Input,
            "output" => Shape::Output,
            "bidirectional" => Shape::Bidirectional,
            "tri_state" => Shape::TriState,
            _ => Shape::Passive,
        }
    }

    fn label(&self, n: NodeId, kind: LabelKind) -> Label {
        Label {
            node: n,
            uuid: self.text_of(n, "uuid"),
            kind,
            text: self.overbars(self.text(n, 0)),
            at: self.at(n),
            shape: self.shape(&self.text_of(n, "shape")),
            vertical: self.is_vertical(n),
            style: self.text_style(n),
            fields: self.fields(n),
        }
    }

    fn sheet(&self, n: NodeId) -> SheetSymbol {
        let doc = self.doc;
        let fields = self.fields(n);
        let pen = self.pen(n);
        let field = |names: [&str; 2]| {
            let found = fields.iter().find(|f| names.contains(&f.name.as_str()));
            found.map_or(String::new(), |f| f.value.clone())
        };
        SheetSymbol {
            node: n,
            uuid: self.text_of(n, "uuid"),
            name: field(["Sheetname", "Sheet name"]),
            file: field(["Sheetfile", "Sheet file"]),
            at: self.at(n),
            size: doc.find(n, "size").map_or(pt(0, 0), |s| self.point(s)),
            pen,
            fill: self.paint(n, false, pen),
            on_board: self.yes(n, "on_board"),
            in_bom: self.yes(n, "in_bom"),
            in_simulation: !self.flag(n, "exclude_from_sim", false),
            dnp: self.flag(n, "dnp", false),
            pins: doc
                .find_all(n, "pin")
                .map(|p| SheetPin {
                    node: p,
                    uuid: self.text_of(p, "uuid"),
                    name: self.overbars(self.text(p, 0)),
                    at: self.at(p),
                    shape: self.shape(&self.text(p, 1)),
                    vertical: self.is_vertical(p),
                    style: self.text_style(p),
                })
                .collect(),
            page_numbers: doc.find(n, "instances").map_or(Vec::new(), |i| {
                doc.find_all(i, "project").flat_map(|p| self.page_numbers(p)).collect()
            }),
            variants: by_path(doc, n, self.version),
            fields,
        }
    }
}

fn version(doc: &Doc) -> u32 {
    let version = doc.find(doc.root(), "version").and_then(|n| doc.raw(doc.arg(n, 0)?).parse().ok());
    version.unwrap_or(0)
}

pub(crate) fn pin_map(doc: &Doc, version: u32, n: NodeId) -> PinMapChoice {
    let r = Reader { doc, version };
    let mode = r.text_of(n, "mode");
    PinMapChoice {
        none: mode == "identity",
        map: (mode == "named_map").then(|| r.text_of(n, "map")),
        entries: r.pairs(n, "edit"),
    }
}
