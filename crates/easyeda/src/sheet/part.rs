//! Parts and power flags as they are in the file: every one of them has its whole drawing, turned
//! as one sees it on the sheet.

use super::look::{
    Words, anchor, bounds, color, figures, letters, place, points, standing, turn, words,
};
use crate::board::{content, values};
use crate::document::Document;
use crate::path::Path;
use crate::record::{Group, Origin, Record, find, length, pairs};
use ecad_geom::{Nm, Pt, VAlign, pt};
use ecad_import::schematic::{
    Figure, Pen, Pin, PinKind, PinShape, Shape, Text, TextStyle, Turn, Way,
};

/// What stands between the parts of a pin or a flag.
const INSIDE: &str = "^^";

/// What a symbol consists of.
#[derive(Clone, Debug, Default)]
pub struct Body {
    pub pins: Vec<Pin>,
    pub figures: Vec<Figure>,
    pub texts: Vec<Text>,
}

#[derive(Clone, Debug)]
pub struct Drawn {
    pub id: String,
    /// What its symbol is called.
    pub name: String,
    pub at: Pt,
    /// How it is turned, as far as the file says so. It does not say that something is mirrored.
    pub turn: Turn,
    pub reference: Words,
    pub value: Words,
    pub values: Vec<(String, String)>,
    pub package: String,
    /// Designators start with this.
    pub prefix: String,
    pub body: Body,
    pub not_on_board: bool,
    pub not_in_bom: bool,
    /// Pictures in the symbol, and kinds of lines nobody knows.
    pub left_out: Vec<String>,
}

impl Drawn {
    fn new(id: &str, at: Pt, turn: Turn) -> Drawn {
        Drawn {
            id: id.to_owned(),
            name: String::new(),
            at,
            turn,
            reference: Words::default(),
            value: Words::default(),
            values: Vec::new(),
            package: String::new(),
            prefix: String::new(),
            body: Body::default(),
            not_on_board: false,
            not_in_bom: false,
            left_out: Vec::new(),
        }
    }
}

/// Whether a part is the frame of the sheet.
pub fn is_frame(g: &Group) -> bool {
    g.head.text(6).starts_with("frame_lib")
        || g.lines.iter().any(|l| l.ends_with("~frame_outbox") || l.ends_with("~frame_innerbox"))
}

/// Names that say nothing.
fn said(text: &str) -> bool {
    !matches!(text.trim(), "" | "?" | "." | "-" | "NULL" | "null" | "undefined")
}

/// Reads a part on a sheet.
pub fn part(g: &Group, origin: Origin) -> Drawn {
    let head = &g.head;
    let mut out = Drawn::new(head.text(6), place(head, 1, origin), turn(head.number(4)));
    out.read(&pairs(head.text(3)), &g.lines, origin);
    out.not_on_board = head.text(11) == "no" || matches!(out.package.as_str(), "" | "NONE");
    out.not_in_bom = head.text(12) == "no";
    out
}

/// Reads a symbol of a library.
pub fn symbol(doc: &Document) -> Drawn {
    let mut out = Drawn::new("", Pt::default(), Turn::NONE);
    let lines: Vec<&str> = doc.shapes.iter().map(String::as_str).collect();
    out.read(&doc.values, &lines, doc.origin);
    if said(&doc.title) {
        out.name = one_line(&doc.title);
    }
    out
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Drawn {
    fn read(&mut self, params: &[(String, String)], lines: &[&str], origin: Origin) {
        for line in lines {
            self.line(line, origin);
        }
        let find = |name: &str| find(params, name).trim().to_owned();
        self.package = find("package");
        let names = [
            find("spiceSymbolName"),
            find("Manufacturer Part"),
            find("BOM_Manufacturer Part"),
            find("name"),
            self.value.text.text.clone(),
            self.package.clone(),
        ];
        let name = names.into_iter().find(|n| said(n)).unwrap_or_else(|| "Part".to_owned());
        let letters = |t: &str| t.chars().take_while(|c| c.is_alphabetic() || *c == '_').collect();
        let prefix: String = [self.reference.text.text.as_str(), &find("pre"), &find("spicePre")]
            .into_iter()
            .map(letters)
            .find(|p: &String| !p.is_empty())
            .unwrap_or_else(|| "U".to_owned());
        // `10k` says nothing about the symbol.
        let is_plain = matches!(prefix.as_str(), "R" | "C" | "L") && name == self.value.text.text;
        self.name = one_line(if is_plain { &prefix } else { &name });
        self.prefix = prefix;
        self.values = values(params);
    }

    fn line(&mut self, line: &str, origin: Origin) {
        let r = Record::new(line);
        match r.kind() {
            "" => {}
            "P" => self.pin(line, origin),
            "T" => {
                let words = words(&r, origin);
                match r.text(1) {
                    "N" => self.value = words,
                    "P" => self.reference = words,
                    _ if words.visible && !words.text.text.trim().is_empty() => {
                        self.body.texts.push(words.text);
                    }
                    _ => {}
                }
            }
            "Pimage" | "I" => self.left_out.push("a picture".to_owned()),
            kind => match figures(&r, origin) {
                Some(all) => self.body.figures.extend(all),
                None => self.left_out.push(kind.to_owned()),
            },
        }
    }

    /// Adds a pin. Its line has several parts: the pin, its place, its line, its name, its number,
    /// a dot and a clock mark.
    fn pin(&mut self, line: &str, origin: Origin) {
        let parts: Vec<Record> = line.split(INSIDE).map(Record::new).collect();
        let part = |i: usize| parts.get(i).cloned().unwrap_or_default();
        let (head, spot, path) = (part(0), part(1), part(2));
        let at = if spot.number(0).is_some() {
            place(&spot, 0, origin)
        } else {
            place(&head, 4, origin)
        };
        // The line goes from the body to the place where wires connect, or the other way.
        let drawn = Path::read(path.text(0));
        let ends =
            drawn.runs.first().map(|r| (r.start, r.steps.last().map_or(r.start, |s| s.end())));
        let ends = ends.map(|(a, b)| [a, b].map(|p| super::look::step(origin.place(p.x, p.y))));
        let near = |a: Pt| (a.x - at.x).abs().max((a.y - at.y).abs()) <= 25_400;
        let other = ends.and_then(|[a, b]| if near(a) { Some(b) } else { near(b).then_some(a) });
        let (way, long) = match other.map(|p| p - at) {
            Some(d) if d.x != 0 || d.y != 0 => (Way::of(d), d.x.abs().max(d.y.abs())),
            _ => {
                let out = Way::Right.turned(turn(head.number(6)));
                (out.back(), 0)
            }
        };
        if other.is_none()
            && let Some([a, b]) = ends
            && a != b
        {
            let shape = Shape::Lines(vec![a, b]);
            let paint = Default::default();
            self.body.figures.push(Figure { shape, pen: Pen::default(), paint });
        }
        let (name, number) = (part(3), part(4));
        let shown = |r: &Record| r.text(0) != "0" && !r.text(4).is_empty();
        let size = |r: &Record| {
            let usual = f64::from(TextStyle::default().size.x);
            let size = usual * points(r.text(7)) / super::look::USUAL;
            if shown(r) { (size / 100.0).round() as Nm * 100 } else { 0 }
        };
        let is_marked = |i: usize| part(i).text(0) == "1";
        self.body.pins.push(Pin {
            // KiCad has no spaces in them.
            name: content(name.text(4)).replace(' ', "_"),
            number: [number.text(4), head.text(3)]
                .into_iter()
                .find(|n| !n.is_empty())
                .map(|n| content(n).replace(' ', "_"))
                .unwrap_or_default(),
            kind: match head.text(2) {
                "1" => PinKind::Input,
                "2" => PinKind::Output,
                "3" => PinKind::Bidirectional,
                "4" => PinKind::PowerIn,
                _ => PinKind::Passive,
            },
            shape: match (is_marked(5), is_marked(6)) {
                (true, true) => PinShape::InvertedClock,
                (true, false) => PinShape::Inverted,
                (false, true) => PinShape::Clock,
                _ => PinShape::Line,
            },
            at,
            way,
            length: long,
            hidden: head.text(1) == "none",
            name_size: size(&name),
            number_size: size(&number),
        });
    }
}

/// What a flag is.
pub enum Flag {
    /// It names a net with a drawing of its own.
    Power(Box<Drawn>),
    /// It names a net like a label.
    Port { name: String, at: Pt, way: Way, style: TextStyle },
    /// It shows a value in a simulation.
    Probe,
}

/// Reads a flag: its type and place, where wires connect, its name, and its drawing.
pub fn flag(line: &str, origin: Origin) -> Flag {
    let parts: Vec<&str> = line.split(INSIDE).collect();
    let part = |i: usize| Record::new(parts.get(i).copied().unwrap_or_default());
    let (head, spot, label) = (part(0), part(1), part(2));
    let kind = head.text(1).to_lowercase();
    if kind.contains("probe") {
        return Flag::Probe;
    }
    let at =
        if spot.number(0).is_some() { place(&spot, 0, origin) } else { place(&head, 2, origin) };
    let drawn = parts.iter().skip(3).filter_map(|l| figures(&Record::new(l), origin));
    let drawn: Vec<Figure> = drawn.flatten().collect();
    let name = crate::board::net_name(label.text(0));
    let turn = turn(head.number(4));
    let style = TextStyle {
        size: letters(label.text(8)),
        color: color(label.text(1)),
        h_align: anchor(label.text(5)),
        v_align: VAlign::Bottom,
        ..TextStyle::default()
    };
    let space = bounds(&drawn);
    let middle = pt(space.min.x / 2 + space.max.x / 2, space.min.y / 2 + space.max.y / 2);
    let way = if space.is_empty() || middle == at {
        Way::Down.turned(turn)
    } else {
        Way::of(middle - at)
    };
    if kind.contains("netport") {
        return Flag::Port { name, at, way, style };
    }
    let text = standing(name.clone(), place(&label, 2, origin), label.number(4), style);
    let pin = Pin {
        name: name.clone(),
        number: "1".to_owned(),
        kind: PinKind::PowerIn,
        shape: PinShape::Line,
        at,
        way,
        length: 0,
        hidden: false,
        name_size: length(0.0),
        number_size: length(0.0),
    };
    Flag::Power(Box::new(Drawn {
        name,
        value: Words { text, visible: label.text(6) != "0" },
        prefix: "#PWR".to_owned(),
        body: Body { pins: vec![pin], figures: drawn, texts: Vec::new() },
        ..Drawn::new(head.text(5), at, turn)
    }))
}
