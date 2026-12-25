//! Symbols of the library in a project.

use super::archive::{Document, find};
use super::look::{at, figure, letters, words};
use super::row::Row;
use crate::board::content;
use crate::record::length;
use crate::sheet::known::hidden;
use crate::sheet::look::turn;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_import::schematic::{
    Pin, PinKind, PinShape, Power, Shape, Symbol, SymbolItem, SymbolThing, Way,
};
use std::collections::HashMap;

/// What a symbol is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    Part,
    /// It names a net on all sheets.
    Power,
    /// The same like a label.
    Port,
    /// The frame of a page.
    Frame,
    /// It joins two nets.
    Short,
}

/// A symbol, and what is needed to place it.
#[derive(Clone, Debug)]
pub struct Drawing {
    pub purpose: Purpose,
    pub symbol: Symbol,
    /// The names of its units.
    pub units: Vec<String>,
    /// The id of each pin, with its place in `symbol.items`.
    pins: Vec<(String, usize)>,
    pub values: Vec<(String, String)>,
    /// How it shows those.
    pub about: HashMap<String, Row>,
    /// The space it says it takes.
    pub space: Rect,
}

/// No symbol is as large. Texts that are there go next to it.
const FAR: Pt = pt(1_000_000_000, 1_000_000_000);

/// What a part on a sheet says otherwise than its symbol: the id of the pin, what it is about,
/// and the value.
pub type Changes = Vec<(String, String, String)>;

impl Drawing {
    /// Reads a symbol. Says what could not be read.
    pub fn new(doc: &Document) -> (Drawing, Vec<String>) {
        let mut left_out = Vec::new();
        let purpose = match doc.about("docType").or(doc.about("symbolType")).map(|v| v as i64) {
            Some(18) => Purpose::Power,
            Some(19) => Purpose::Port,
            Some(20) => Purpose::Frame,
            Some(22) => Purpose::Short,
            _ => Purpose::Part,
        };
        let mut units: Vec<String> = doc.all("PART").map(|r| r.id.clone()).collect();
        // They are in the order of their numbers if all have one.
        let number = |u: &String| u.rsplit_once('.').and_then(|(_, n)| n.parse::<u32>().ok());
        if units.iter().all(|u| number(u).is_some()) {
            units.sort_by_key(number);
        }
        let mut about: HashMap<&str, Vec<&Row>> = HashMap::new();
        for r in doc.all("ATTR") {
            if let Some(serde_json::Value::String(parent)) = r.get("parentId") {
                about.entry(parent).or_default().push(r);
            }
        }
        let unit_of = |name: &str| units.iter().position(|u| u == name).map_or(1, |i| i as u32 + 1);
        let mut unit = 1;
        let mut items = Vec::new();
        let mut pins = Vec::new();
        for r in &doc.rows {
            if r.kind == "PART" {
                unit = unit_of(&r.id);
                continue;
            }
            if let Some(part) = r.get("partId") {
                unit = unit_of(&super::row::text(part));
            }
            let mut add = |thing| items.push(SymbolItem { unit, style: 1, thing });
            match r.kind.as_str() {
                "PIN" => {
                    let about = about.get(r.id.as_str()).map_or(&[][..], Vec::as_slice);
                    if let Some(p) = pin(r, about, doc.up) {
                        add(SymbolThing::Pin(p));
                        pins.push((r.id.clone(), items.len() - 1));
                    }
                }
                "TEXT" => {
                    let mut w = words(r, &r.text("value"), doc.up).text;
                    if !w.text.trim().is_empty() {
                        w = w.centered();
                        add(SymbolThing::Text(w));
                    }
                }
                "ATTR" | "CANVAS" | "HEAD" | "GROUP" => {}
                "OBJ" => left_out.push("a picture".to_owned()),
                kind => match figure(r, doc.up) {
                    Some(f) => f.into_iter().for_each(|f| add(SymbolThing::Figure(f))),
                    None => left_out.push(kind.to_lowercase()),
                },
            }
        }
        let own = about.get("").map_or(&[][..], Vec::as_slice).iter();
        let own: Vec<(String, &Row)> = own.map(|r| (r.text("key").into_owned(), *r)).collect();
        let values: Vec<(String, String)> =
            own.iter().map(|(k, r)| (k.clone(), r.text("value").into_owned())).collect();
        let about = own.into_iter().map(|(k, r)| (k, r.clone())).collect();
        let prefix = find(&values, "Designator");
        let prefix = prefix.trim_end_matches(|c: char| !c.is_alphabetic() && c != '_');
        let field = |name: &str, value: &str| {
            let mut f = hidden(name, value, FAR);
            f.hidden = !matches!(name, "Reference" | "Value");
            f
        };
        let mut symbol = Symbol {
            name: content(&doc.title),
            description: content(&doc.description),
            units: units.len().max(1) as u32,
            fields: vec![
                field("Reference", if prefix.is_empty() { "U" } else { prefix }),
                field("Value", &content(&doc.title)),
                field("Footprint", ""),
                field("Datasheet", ""),
                field("Description", &content(&doc.description)),
            ],
            items,
            ..Symbol::default()
        };
        symbol.hide_together();
        symbol.bring_texts(Pt::default());
        let space = space(doc, &symbol);
        let drawing = Drawing { purpose, units, pins, values, about, space, symbol };
        (drawing, left_out)
    }

    /// The number of a unit. Parts of one unit do not always name it.
    pub fn unit(&self, name: &str) -> Option<u32> {
        let at = self.units.iter().position(|u| u == name);
        at.map(|i| i as u32 + 1).or((self.units.len() < 2).then_some(1))
    }

    /// All pins with their ids.
    pub fn all_pins(&self) -> impl Iterator<Item = (&str, &Pin)> {
        self.pins.iter().filter_map(|(id, at)| match &self.symbol.items[*at].thing {
            SymbolThing::Pin(p) => Some((id.as_str(), p)),
            _ => None,
        })
    }

    /// All pins of a unit.
    pub fn pins(&self, unit: u32) -> impl Iterator<Item = &Pin> {
        self.symbol.items.iter().filter(move |i| i.unit == unit).filter_map(|i| match &i.thing {
            SymbolThing::Pin(p) => Some(p),
            _ => None,
        })
    }

    /// The symbol as a part has it.
    pub fn changed(&self, changes: &Changes) -> Symbol {
        let mut out = self.symbol.clone();
        for (id, about, value) in changes {
            let Some((_, at)) = self.pins.iter().find(|(i, _)| i == id) else { continue };
            let SymbolThing::Pin(p) = &mut out.items[*at].thing else { continue };
            match about.as_str() {
                "NAME" | "Pin Name" => p.name = pin_text(value),
                "NUMBER" | "Pin Number" => p.number = pin_text(value),
                "Pin Type" => p.kind = pin_kind(value),
                _ => {}
            }
        }
        out
    }

    /// The symbol that names a net.
    pub fn power(&self, name: &str) -> Symbol {
        let mut out = self.symbol.clone();
        for i in &mut out.items {
            if let SymbolThing::Pin(p) = &mut i.thing {
                (p.name, p.kind) = (name.to_owned(), PinKind::PowerIn);
            }
        }
        out.name = name.to_owned();
        out.description = format!("Power symbol for the net {name}");
        out.keywords = "power-flag".to_owned();
        out.power = Power::Global;
        out.fields[0].value = "#PWR".to_owned();
        out.fields[0].hidden = true;
        out.fields[1].value = name.to_owned();
        out.fields[4].value.clone_from(&out.description);
        (out.names_hidden, out.numbers_hidden) = (true, true);
        out.name_offset = Some(0);
        out
    }
}

/// The space a symbol says it takes, or its largest rectangle.
fn space(doc: &Document, symbol: &Symbol) -> Rect {
    let first = doc.all("PART").next();
    let said = first.and_then(|r| {
        let all = match r.get("box") {
            Some(b) => b.get("BBOX"),
            None => r.get("BBOX"),
        };
        let all = super::look::corners(all?.as_array()?, doc.up);
        (all.len() == 2).then(|| Rect::of(all))
    });
    let shapes = symbol.items.iter().filter_map(|i| match &i.thing {
        SymbolThing::Figure(f) if matches!(f.shape, Shape::Rect { .. }) => Some(f.shape.bounds()),
        _ => None,
    });
    let area = |r: &Rect| r.size().0.saturating_mul(r.size().1);
    let largest = shapes.max_by_key(area);
    said.filter(|r| area(r) > 0).or(largest).unwrap_or(Rect::EMPTY)
}

/// KiCad has no spaces in names of pins.
pub fn pin_text(text: &str) -> String {
    content(text).replace(' ', "_")
}

pub fn pin_kind(word: &str) -> PinKind {
    match word.to_ascii_uppercase().as_str() {
        "IN" | "INPUT" => PinKind::Input,
        "OUT" | "OUTPUT" => PinKind::Output,
        "BI" | "BIDIRECTIONAL" | "I/O" | "IO" => PinKind::Bidirectional,
        "POWER" | "GROUND" => PinKind::PowerIn,
        "HIZ" | "HI-Z" | "TRI-STATE" => PinKind::TriState,
        "OPEN COLLECTOR" => PinKind::OpenCollector,
        "OPEN EMITTER" => PinKind::OpenEmitter,
        _ => PinKind::Passive,
    }
}

fn pin(r: &Row, about: &[&Row], up: bool) -> Option<Pin> {
    let find = |names: [&str; 2]| about.iter().find(|a| names.contains(&a.text("key").as_ref()));
    let name = find(["NAME", "Pin Name"]);
    let number = find(["NUMBER", "Pin Number"]);
    let value = |a: Option<&&Row>| a.map(|a| pin_text(&a.text("value"))).unwrap_or_default();
    let size = |a: Option<&&Row>| match a {
        Some(a) if a.yes("valueVisible") && !a.text("value").is_empty() => letters(a).y,
        _ => 0,
    };
    let long = length(r.number("length").unwrap_or(0.0).abs());
    let (name_size, mut number_size) = (size(name), size(number));
    let number = value(number);
    // Long numbers get small letters, so that they stay on the pin.
    let wide = ecad_text::advance(&number, pt(number_size, number_size));
    if wide > long && long >= 1_000_000 {
        let fits = f64::from(number_size) * f64::from(long) / f64::from(wide);
        number_size = (fits / 100.0) as Nm * 100;
    }
    let shape = r.text("pinShape");
    let is_open = find(["NO_CONNECT", "NO_CONNECT"]).is_some_and(|a| a.yes("value"));
    let kind = find(["Pin Type", "Pin Type"]).map(|a| pin_kind(&a.text("value")));
    Some(Pin {
        name: value(name),
        number,
        kind: if is_open { PinKind::NoConnect } else { kind.unwrap_or(PinKind::Passive) },
        shape: match shape.as_ref() {
            "1" | "CLOCK" => PinShape::Clock,
            "2" | "INVERTED" => PinShape::Inverted,
            "3" | "INVERTED_CLOCK" => PinShape::InvertedClock,
            _ => PinShape::Line,
        },
        at: at(r, "x", "y", up)?,
        way: Way::Right.turned(turn(r.number("rotation"))),
        length: long,
        hidden: r.get("display").is_some() && !r.yes("display"),
        name_size,
        number_size,
    })
}
