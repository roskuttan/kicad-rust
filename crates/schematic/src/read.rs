//! Reads schematic pages from KiCad 6 to KiCad 11. Follows `SCH_IO_KICAD_SEXPR_PARSER`.

use crate::model::*;
use ecad_geom::{Nm, Pt, parse_mm, pt};
use ecad_project::BusAlias;
use ecad_sexpr::{Doc, NodeId};
use std::collections::HashMap;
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
        let version = doc
            .find(root, "version")
            .and_then(|n| doc.raw(doc.arg(n, 0)?).parse().ok())
            .unwrap_or(0);
        let mut page = Page {
            doc: doc.clone(),
            version,
            uuid: String::new(),
            paper: String::new(),
            title_block: Vec::new(),
            library: Vec::new(),
            symbols: Vec::new(),
            lines: Vec::new(),
            bus_entries: Vec::new(),
            junctions: Vec::new(),
            no_connects: Vec::new(),
            labels: Vec::new(),
            sheets: Vec::new(),
            bus_aliases: Vec::new(),
            symbol_instances: Vec::new(),
            page_numbers: Vec::new(),
            others: Vec::new(),
        };
        let r = Reader { doc: &doc, version };
        for n in doc.args(root) {
            let Some(head) = doc.head(n) else { continue };
            match head {
                "version" | "generator" | "generator_version" | "host" => {}
                "embedded_fonts" | "embedded_files" => {}
                "uuid" => page.uuid = r.text(n, 0),
                "paper" | "page" => page.paper = r.text(n, 0),
                "title_block" => page.title_block = r.title_block(n),
                "lib_symbols" => {
                    page.library = doc.find_all(n, "symbol").map(|s| r.lib_symbol(s)).collect();
                }
                "symbol" => page.symbols.push(r.symbol(n)),
                "wire" | "bus" => page.lines.push(r.line(n, head == "bus")),
                "bus_entry" => {
                    let from = r.at(n);
                    let size = doc.find(n, "size").map_or(pt(0, 0), |s| r.point(s));
                    let to = pt(from.x + size.x, from.y + size.y);
                    page.bus_entries.push(BusEntry { node: n, from, to });
                }
                "junction" => page.junctions.push(Mark {
                    node: n,
                    at: r.at(n),
                }),
                "no_connect" => page.no_connects.push(Mark {
                    node: n,
                    at: r.at(n),
                }),
                "label" => page.labels.push(r.label(n, LabelKind::Local)),
                "global_label" => page.labels.push(r.label(n, LabelKind::Global)),
                "hierarchical_label" => page.labels.push(r.label(n, LabelKind::Hierarchical)),
                "sheet" => page.sheets.push(r.sheet(n)),
                "bus_alias" => page.bus_aliases.push(BusAlias {
                    name: r.overbars(r.text(n, 0)),
                    members: doc.find(n, "members").map_or(Vec::new(), |m| {
                        doc.args(m)
                            .map(|a| r.overbars(doc.text(a).into_owned()))
                            .collect()
                    }),
                }),
                "symbol_instances" => {
                    page.symbol_instances = doc
                        .find_all(n, "path")
                        .map(|p| r.symbol_instance(p))
                        .collect();
                }
                "sheet_instances" => page.page_numbers = r.page_numbers(n),
                other => page.others.push((other.to_owned(), n)),
            }
        }
        let by_name: HashMap<&str, usize> = page
            .library
            .iter()
            .enumerate()
            .map(|(i, l)| (l.name.as_str(), i))
            .collect();
        for s in &mut page.symbols {
            // `lib_id` holds the name the page's library knows this symbol by, until here.
            let own = doc.find(s.node, "lib_name").map(|l| no_slash(r.text(l, 0)));
            s.lib = by_name.get(own.as_deref().unwrap_or(&s.lib_id)).copied();
        }
        page.doc = doc;
        Ok(page)
    }

    /// The library symbol that holds the pins of `symbol`.
    pub fn lib(&self, symbol: &Symbol) -> Option<&LibSymbol> {
        symbol.lib.map(|i| &self.library[i])
    }
}

/// Early files wrote a slash in a library name this way.
fn no_slash(s: String) -> String {
    if s.contains("{slash}") {
        s.replace("{slash}", "/")
    } else {
        s
    }
}

struct Reader<'a> {
    doc: &'a Doc,
    version: u32,
}

impl Reader<'_> {
    fn text(&self, n: NodeId, index: usize) -> String {
        self.doc
            .arg(n, index)
            .map_or(String::new(), |a| self.doc.text(a).into_owned())
    }

    /// The text of the first argument of the child called `head`.
    fn text_of(&self, n: NodeId, head: &str) -> String {
        self.doc
            .find(n, head)
            .map_or(String::new(), |c| self.text(c, 0))
    }

    fn int(&self, n: NodeId, head: &str) -> Option<u32> {
        self.doc
            .raw(self.doc.arg(self.doc.find(n, head)?, 0)?)
            .parse()
            .ok()
    }

    /// `(hide yes)`, `(hide)` or a bare `hide`.
    fn flag(&self, n: NodeId, head: &str, default: bool) -> bool {
        if let Some(c) = self.doc.find(n, head) {
            return self
                .doc
                .arg(c, 0)
                .is_none_or(|a| matches!(self.doc.raw(a), "yes" | "true"));
        }
        default
            || self
                .doc
                .args(n)
                .any(|a| self.doc.head(a).is_none() && self.doc.raw(a) == head)
    }

    /// Schematics work in steps of 100 nm, and points only connect if they are equal.
    fn length(&self, n: NodeId, index: usize) -> Nm {
        let v = self
            .doc
            .arg(n, index)
            .and_then(|a| parse_mm(self.doc.raw(a)))
            .unwrap_or(0);
        ((v as i64 + 50 * v.signum() as i64) / 100 * 100) as Nm
    }

    fn point(&self, n: NodeId) -> Pt {
        pt(self.length(n, 0), self.length(n, 1))
    }

    fn at(&self, n: NodeId) -> Pt {
        self.doc.find(n, "at").map_or(pt(0, 0), |a| self.point(a))
    }

    fn degrees(&self, n: NodeId) -> i32 {
        let angle = self.doc.find(n, "at").and_then(|a| self.doc.arg(a, 2));
        angle
            .and_then(|a| self.doc.raw(a).parse::<f64>().ok())
            .unwrap_or(0.0)
            .round() as i32
    }

    fn overbars(&self, s: String) -> String {
        if self.version <= LAST_TILDE_PAIRS {
            ecad_sexpr::markup::modern_overbars(&s)
        } else {
            s
        }
    }

    fn maybe_empty(&self, s: String) -> String {
        if s == "~" && self.version <= LAST_TILDE_IS_EMPTY {
            String::new()
        } else {
            s
        }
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
            let (name, value) = (self.text(p, 0), self.maybe_empty(self.text(p, 1)));
            let value = if name == "Value" {
                self.overbars(value)
            } else {
                value
            };
            Field {
                node: p,
                name,
                value,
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
        let mut s = LibSymbol {
            node: n,
            extends: doc.find(n, "extends").map(|e| no_slash(self.text(e, 0))),
            power,
            reference: String::new(),
            units: 1,
            unit_names: Vec::new(),
            pins: Vec::new(),
            same_number_joined: self.flag(n, "duplicate_pin_numbers_are_jumpers", false),
            jumpers: doc.find(n, "jumper_pin_groups").map_or(Vec::new(), |g| {
                doc.args(g)
                    .map(|c| doc.children(c).map(|x| doc.text(x).into_owned()).collect())
                    .collect()
            }),
            footprints: doc
                .find(n, "associated_footprints")
                .map_or(Vec::new(), |f| {
                    doc.find_all(f, "footprint")
                        .map(|f| (self.text(f, 0), self.text_of(f, "map")))
                        .collect()
                }),
            pin_maps: doc.find(n, "pin_maps").map_or(Vec::new(), |m| {
                doc.find_all(m, "pin_map")
                    .map(|m| PinMap {
                        name: self.text(m, 0),
                        entries: self.pairs(m, "entry"),
                    })
                    .collect()
            }),
            name,
        };
        for p in doc.find_all(n, "property") {
            if self.text(p, 0) == "Reference" {
                s.reference = self.text(p, 1);
            }
        }
        s.pins
            .extend(doc.find_all(n, "pin").map(|p| self.lib_pin(p, 1, 1)));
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
            s.pins.extend(
                doc.find_all(part, "pin")
                    .map(|p| self.lib_pin(p, unit, body)),
            );
        }
        s
    }

    /// The two texts in every child called `head`.
    fn pairs(&self, n: NodeId, head: &str) -> Vec<(String, String)> {
        self.doc
            .find_all(n, head)
            .map(|e| (self.text(e, 0), self.text(e, 1)))
            .collect()
    }

    fn lib_pin(&self, n: NodeId, unit: u32, body: u32) -> LibPin {
        let doc = self.doc;
        let kind = |s: &str| PinKind::parse(s).unwrap_or(PinKind::Unspecified);
        let label = |head| self.overbars(self.maybe_empty(self.text_of(n, head)));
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
            unit,
            body,
            alternates: doc
                .find_all(n, "alternate")
                .map(|a| (self.text(a, 0), kind(&self.text(a, 1))))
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
                .flat_map(|p| doc.find_all(p, "path"))
                .map(|p| self.symbol_instance(p))
                .collect()
        });
        Symbol {
            node: n,
            uuid: self.text_of(n, "uuid"),
            lib_id: no_slash(self.text_of(n, "lib_id")),
            lib: None,
            at: self.at(n),
            turn: Turn::new(self.degrees(n), mirror),
            unit: self.int(n, "unit").unwrap_or(1),
            body: self
                .int(n, "body_style")
                .or_else(|| self.int(n, "convert"))
                .unwrap_or(1),
            on_board: self.yes(n, "on_board"),
            in_bom: self.yes(n, "in_bom"),
            dnp: self.flag(n, "dnp", false),
            fields: self.fields(n),
            instances,
            alternates: doc
                .find_all(n, "pin")
                .filter_map(|p| Some((self.text(p, 0), self.text(doc.find(p, "alternate")?, 0))))
                .collect(),
            pin_map: doc
                .find(n, "pin_map_override")
                .map_or(PinMapChoice::default(), |o| {
                    let mode = self.text_of(o, "mode");
                    PinMapChoice {
                        none: mode == "identity",
                        map: (mode == "named_map").then(|| self.text_of(o, "map")),
                        entries: self.pairs(o, "edit"),
                    }
                }),
        }
    }

    /// A setting that is on unless the file says no.
    fn yes(&self, n: NodeId, head: &str) -> bool {
        self.doc
            .find(n, head)
            .is_none_or(|_| self.flag(n, head, true))
    }

    fn symbol_instance(&self, path: NodeId) -> SymbolInstance {
        SymbolInstance {
            path: self.text(path, 0),
            reference: self.text_of(path, "reference"),
            unit: self.int(path, "unit").unwrap_or(1),
            value: self.maybe_empty(self.text_of(path, "value")),
        }
    }

    /// Page numbers in the `path` lists directly below `n`.
    fn page_numbers(&self, n: NodeId) -> Vec<(String, String)> {
        let number = |p| (self.text(p, 0), self.text_of(p, "page"));
        self.doc.find_all(n, "path").map(number).collect()
    }

    fn line(&self, n: NodeId, is_bus: bool) -> Line {
        let mut points = self
            .doc
            .find(n, "pts")
            .into_iter()
            .flat_map(|p| self.doc.args(p));
        let mut next = || points.next().map_or(pt(0, 0), |p| self.point(p));
        Line {
            node: n,
            from: next(),
            to: next(),
            is_bus,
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
            fields: self.fields(n),
        }
    }

    fn sheet(&self, n: NodeId) -> SheetSymbol {
        let doc = self.doc;
        let fields = self.fields(n);
        let field = |names: [&str; 2]| {
            let found = fields.iter().find(|f| names.contains(&f.name.as_str()));
            found.map_or(String::new(), |f| f.value.clone())
        };
        SheetSymbol {
            node: n,
            uuid: self.text_of(n, "uuid"),
            name: field(["Sheetname", "Sheet name"]),
            file: field(["Sheetfile", "Sheet file"]),
            on_board: self.yes(n, "on_board"),
            pins: doc
                .find_all(n, "pin")
                .map(|p| SheetPin {
                    node: p,
                    uuid: self.text_of(p, "uuid"),
                    name: self.overbars(self.text(p, 0)),
                    at: self.at(p),
                    shape: self.shape(&self.text(p, 1)),
                })
                .collect(),
            page_numbers: doc.find(n, "instances").map_or(Vec::new(), |i| {
                doc.find_all(i, "project")
                    .flat_map(|p| self.page_numbers(p))
                    .collect()
            }),
            fields,
        }
    }
}
