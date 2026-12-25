//! What items are called in reports, in KiCad's words.

use crate::facts::{Fact, Pin, What};
use ecad_geom::Pt;
use ecad_schematic::*;

/// The start of a text that is too long for a line.
pub fn short(text: &str) -> String {
    let text: String = unescape(text).replace(['\n', '\r', '\t'], " ");
    match text.chars().count() > 36 {
        true => text.chars().take(34).chain("...".chars()).collect(),
        false => text,
    }
}

pub fn kind_name(kind: PinKind) -> &'static str {
    match kind {
        PinKind::Input => "Input",
        PinKind::Output => "Output",
        PinKind::Bidirectional => "Bidirectional",
        PinKind::TriState => "Tri-state",
        PinKind::Passive => "Passive",
        PinKind::Free => "Free",
        PinKind::Unspecified => "Unspecified",
        PinKind::PowerIn => "Power input",
        PinKind::PowerOut => "Power output",
        PinKind::OpenCollector => "Open collector",
        PinKind::OpenEmitter => "Open emitter",
        PinKind::NoConnect => "Unconnected",
    }
}

fn shape_name(shape: PinShape) -> &'static str {
    match shape {
        PinShape::Line => "Line",
        PinShape::Inverted => "Inverted",
        PinShape::Clock => "Clock",
        PinShape::InvertedClock => "Inverted clock",
        PinShape::InputLow => "Input low",
        PinShape::ClockLow => "Clock low",
        PinShape::OutputLow => "Output low",
        PinShape::FallingEdge => "Falling edge clock",
        PinShape::NonLogic => "NonLogic",
    }
}

fn length(a: Pt, b: Pt) -> String {
    let (x, y) = ((a.x - b.x) as f64, (a.y - b.y) as f64);
    // Schematics count in steps of 100 nm.
    let steps = (x.hypot(y) / 100.0).round();
    let text = format!("{:.3}", steps / 10_000.0);
    let text = text.strip_suffix('0').unwrap_or(&text);
    format!("{text} mm")
}

pub fn symbol(design: &Design, part: &Part) -> String {
    let id = &design.symbol(part).lib_id;
    let name = id.split_once(':').map_or(id.as_str(), |(_, name)| name);
    format!("Symbol {} [{}]", short(&part.reference), short(name))
}

fn pin(design: &Design, p: &Pin) -> String {
    let part = unescape(&design.parts[p.part].reference);
    let start = if p.is_hidden() { "Hidden pin" } else { "Pin" };
    let (kind, shape) = (kind_name(p.place.kind), shape_name(p.place.shape));
    let name = unescape(p.place.name);
    let name = if name.is_empty() { name } else { format!("{name}, ") };
    format!("Symbol {part} {start} {} [{name}{kind}, {shape}]", p.place.pin.number)
}

pub fn fact(design: &Design, sheet: usize, f: &Fact) -> String {
    match &f.what {
        What::Pin(p) => pin(design, p),
        What::Label(l) => {
            let kind = match l.kind {
                LabelKind::Local => "",
                LabelKind::Hierarchical => "Hierarchical ",
                LabelKind::Global => "Global ",
            };
            format!("{kind}Label '{}'", design.label_value(&l.text, sheet, l))
        }
        What::SheetPin(p) => {
            format!("Hierarchical Sheet Pin '{}'", design.shown(&p.name, sheet, &[]))
        }
        What::Directive(d) => match d.fields.first() {
            Some(f) => match design.shown(&f.value, sheet, &d.fields) {
                text if text.is_empty() => format!("Directive Label [{} (empty)]", field_name(f)),
                text => format!("Directive Label [{} {text}]", field_name(f)),
            },
            None => "Directive Label".to_owned(),
        },
        What::Line(l) => {
            let way = match l {
                _ if l.from.x == l.to.x => "Vertical ",
                _ if l.from.y == l.to.y => "Horizontal ",
                _ => "",
            };
            let what = if l.is_bus { "Bus" } else { "Wire" };
            format!("{way}{what}, length {}", length(l.from, l.to))
        }
        What::BusEntry(_) => "Bus to wire entry".to_owned(),
        What::Junction => "Junction".to_owned(),
        What::NoConnect => "No Connect".to_owned(),
    }
}

fn field_name(f: &Field) -> String {
    match f.name.as_str() {
        "Netclass" => "Net Class".to_owned(),
        name => unescape(name),
    }
}

pub fn field(f: &Field) -> String {
    match f.value.is_empty() {
        true => format!("Field {} (empty)", field_name(f)),
        false => format!("Field {} '{}'", field_name(f), short(&f.value)),
    }
}

pub fn sheet(s: &SheetSymbol) -> String {
    format!("Hierarchical Sheet '{}'", short(&s.name))
}
