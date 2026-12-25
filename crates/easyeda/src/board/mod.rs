//! Boards.

mod draw;
mod layers;
mod models;
mod parts;
mod rules;
mod text;
mod zones;

use crate::document::Document;
use crate::record::{Group, Origin, Record, find, pairs};
use ecad_geom::{Geometry, Pt};
use ecad_import::board::*;
use ecad_import::{Level, Models, Report, Rules};
use layers::{Layers, number};
use std::collections::{BTreeMap, HashMap};
pub use text::content;

/// A board, and what is needed to tie it to its schematic.
#[derive(Default)]
pub struct Converted {
    pub board: Board,
    pub rules: Rules,
    pub models: Models,
    pub report: Report,
}

struct Converter<'a> {
    doc: &'a Document,
    origin: Origin,
    layers: Layers,
    board: Board,
    models: Models,
    report: Report,
    nets: HashMap<&'a str, Net>,
    /// How many parts were made for pads without one, by the start of their name.
    free: HashMap<&'static str, u32>,
    /// The order in which each zone was poured.
    pours: Vec<(i64, usize)>,
    /// Kinds of lines that nothing here reads, and how many there are.
    unknown: BTreeMap<String, usize>,
    /// Heights of bodies had to be guessed.
    guessed: bool,
    has_models: bool,
    has_fonts: bool,
}

/// The name of a net. A slash would start a new sheet in KiCad's names.
pub fn net_name(name: &str) -> String {
    ecad_sexpr::markup::escape_net_name(crate::record::plain(name).trim())
}

fn converter<'a>(doc: &'a Document) -> Converter<'a> {
    let mut report = Report::default();
    let layers = Layers::read(doc, &mut report);
    Converter {
        doc,
        origin: doc.origin,
        board: Board {
            layers: layers.defs.clone(),
            thickness: 1_600_000,
            mask_margin: layers.mask_margin,
            tented: (true, true),
            precision: 4_000,
            origin: Some(Pt::default()),
            nets: vec![String::new()],
            ..Board::default()
        },
        layers,
        models: Models::default(),
        report,
        nets: HashMap::new(),
        free: HashMap::new(),
        pours: Vec::new(),
        unknown: BTreeMap::new(),
        guessed: false,
        has_models: false,
        has_fonts: false,
    }
}

/// Reads a board.
pub fn convert(doc: &Document) -> Converted {
    let mut c = converter(doc);
    for line in &doc.shapes {
        c.line(line);
    }
    c.rank_zones();
    c.empty_zones();
    c.name_parts();
    c.finish()
}

/// Reads a footprint of a library as a board with only that on it.
pub fn convert_footprint(doc: &Document) -> Converted {
    let mut c = converter(doc);
    let name = [find(&doc.values, "package"), find(&doc.values, "name"), &doc.title];
    let name = name.into_iter().find(|n| !n.trim().is_empty()).unwrap_or("Unnamed").to_owned();
    let lines: Vec<&str> = doc.shapes.iter().map(String::as_str).collect();
    let mut f = Footprint { key: name.clone(), name, ..Footprint::default() };
    f.fields = vec![parts::hidden("Reference", "REF**", false), parts::hidden("Value", "", false)];
    c.fill(&mut f, &lines);
    c.fit(&mut f, true);
    c.board.footprints.push(f);
    c.finish()
}

impl<'a> Converter<'a> {
    fn finish(mut self) -> Converted {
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
            let text = "Texts in other fonts now have the usual letters, at the same places and as large as before";
            self.report.add(Level::Changed, text);
        }
        let rules = rules::rules(self.doc, &self.board, &mut self.report);
        Converted { board: self.board, rules, models: self.models, report: self.report }
    }

    fn net(&mut self, name: &'a str) -> Net {
        if name.is_empty() {
            return 0;
        }
        *self.nets.entry(name).or_insert_with(|| self.board.net(&net_name(name)))
    }

    /// The layers of a line, by their number in it.
    fn on(&mut self, r: &Record, at: usize) -> Vec<Layer> {
        let layers = self.layers.all(r.text(at).parse().unwrap_or(0));
        if layers.is_empty() {
            let text = "Things on layers that have no place here";
            self.report.item(Level::Lost, text, format!("{} on layer {}", r.kind(), r.text(at)));
        }
        layers
    }

    /// Something that lies on the board by itself, or a part.
    fn line(&mut self, line: &'a str) {
        let r = Record::new(line);
        match r.kind() {
            "" => {}
            "LIB" => self.part(Group::new(line)),
            "TRACK" | "ARC" => self.track(&r),
            "VIA" => {
                let net = self.net(r.text(4));
                self.board.vias.extend(self.via(&r, net));
            }
            "PAD" | "HOLE" => self.free_pad(&r),
            "TEXT" => {
                for layer in self.on(&r, 7) {
                    // Letters would cut the board.
                    let layer = if layer == Layer::EDGE { Layer::DWGS } else { layer };
                    self.has_fonts |= text::has_font(&r);
                    let text = text::text(&r, self.origin, layer).filter(|t| t.visible);
                    self.board.texts.extend(text);
                }
            }
            "COPPERAREA" => self.copper_area(&r),
            "SOLIDREGION" if self.region(&r) => {}
            _ => {
                let drawings = self.draw(&r, line);
                self.board.drawings.extend(drawings);
            }
        }
    }

    fn track(&mut self, r: &Record<'a>) {
        let width = r.length(1).unwrap_or(0).max(0);
        let layers = self.on(r, 2);
        if !layers.iter().any(|l| l.is_copper()) || width == 0 {
            let drawings = self.draw(r, "");
            self.board.drawings.extend(drawings);
            return;
        }
        let net = self.net(r.text(3));
        for g in draw::lines(r, self.origin) {
            let (start, mid, end) = match g {
                Geometry::Line(a, b) => (a, None, b),
                Geometry::Arc(a) => (a.start, Some(a.mid), a.end),
                other => {
                    for l in &layers {
                        let line = Drawing { net, ..Drawing::line(other.clone(), width, *l) };
                        self.board.drawings.push(line);
                    }
                    continue;
                }
            };
            for layer in &layers {
                self.board.tracks.push(Track {
                    start,
                    mid,
                    end,
                    width,
                    layer: *layer,
                    net,
                    locked: false,
                    mask_opening: None,
                });
            }
        }
    }

    fn via(&self, r: &Record, net: Net) -> Option<Via> {
        let hole = r.length(5)?.checked_mul(2).filter(|h| *h > 0)?;
        Some(Via {
            position: self.origin.at(r, 1),
            hole,
            size: r.length(3)?.max(hole),
            sizes: Vec::new(),
            top: Layer::F_CU,
            bottom: Layer::B_CU,
            micro: false,
            net,
            locked: false,
            tented: (None, None),
            filled: false,
            capped: false,
            unconnected: Unconnected::Keep,
        })
    }
}

/// Values of a part that say something to people, with better names.
pub fn values(all: &[(String, String)]) -> Vec<(String, String)> {
    const OURS: [&str; 10] = [
        "package",
        "pre",
        "name",
        "3DModel",
        "Contributor",
        "nameAlias",
        "spicePre",
        "spiceSymbolName",
        "Value",
        "Reference",
    ];
    let mut out: Vec<(String, String)> = Vec::new();
    for (name, value) in all {
        let name = name.strip_prefix("BOM_").unwrap_or(name).trim();
        let name = if name.eq_ignore_ascii_case("link") { "Datasheet" } else { name };
        let hidden = name.starts_with("c_") || OURS.iter().any(|o| o.eq_ignore_ascii_case(name));
        let known = out.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
        if !hidden && !known && !name.is_empty() && !value.trim().is_empty() {
            out.push((name.to_owned(), content(value.trim())));
        }
    }
    out
}

/// The values in the head of a part.
fn head_values(r: &Record) -> Vec<(String, String)> {
    pairs(r.text(3))
}
