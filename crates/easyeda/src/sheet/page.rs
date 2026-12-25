//! One sheet: its parts, wires, names and drawings.

use super::Setting;
use super::known::{Placed, hidden};
use super::look::{Words, anchor, figures, letters, pen, place, turn, words};
use super::part::Drawn;
use crate::board::{content, net_name};
use crate::document::Document;
use crate::path::Path;
use crate::record::{Group, Origin, Record, base64};
use ecad_geom::{Pt, Rect, VAlign, pt};
use ecad_import::lines::{Spots, cut, onto, segments, touches};
use ecad_import::schematic::{
    Direction, Field, HAlign, Image, Label, LabelKind, Page, Part, Symbol, SymbolThing, TextStyle,
    Turn, Way, Wire,
};
use ecad_import::{Level, Report, picture};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A name of a net in a box.
pub struct Port {
    pub name: String,
    pub at: Pt,
    pub way: Way,
    pub style: TextStyle,
}

pub struct Maker<'a> {
    doc: &'a Document,
    title: &'a str,
    symbols: &'a [Symbol],
    /// The color wires have if nobody chose one.
    usual: &'a str,
    report: &'a mut Report,
    page: Page,
    spots: Spots,
    /// How many parts have a pin at a place.
    pins: HashMap<Pt, usize>,
    keys: HashSet<String>,
    unknown: BTreeMap<String, usize>,
}

impl<'a> Maker<'a> {
    pub fn new(
        doc: &'a Document,
        title: &'a str,
        symbols: &'a [Symbol],
        usual: &'a str,
        report: &'a mut Report,
    ) -> Maker<'a> {
        Maker {
            doc,
            title,
            symbols,
            usual,
            report,
            page: Page::default(),
            spots: Spots::default(),
            pins: HashMap::new(),
            keys: HashSet::new(),
            unknown: BTreeMap::new(),
        }
    }

    /// Adds a symbol, and knows its pins from now on.
    fn add(&mut self, id: &str, placed: Placed, fields: Vec<Field>) -> &mut Part {
        let mut key = id.to_owned();
        for i in 2.. {
            if !key.is_empty() && self.keys.insert(key.clone()) {
                break;
            }
            key = format!("{id} {i}");
        }
        let Placed { symbol, unit, at, turn } = placed;
        let items = self.symbols[symbol].items.iter().filter(|i| i.unit == 0 || i.unit == unit);
        let own: HashSet<Pt> = items
            .filter_map(|i| match &i.thing {
                SymbolThing::Pin(p) => Some(at + turn.apply(p.at)),
                _ => None,
            })
            .collect();
        for p in own {
            let p = self.spots.snap(p);
            *self.pins.entry(p).or_default() += 1;
        }
        self.page.parts.push(Part {
            key,
            symbol,
            unit,
            style: 1,
            at,
            turn,
            fields,
            not_in_bom: false,
            not_on_board: false,
            not_in_positions: false,
            not_fitted: false,
            references: Vec::new(),
            variants: Vec::new(),
        });
        self.page.parts.last_mut().expect("it was just added")
    }

    pub fn part(&mut self, d: &Drawn, reference: &str, placed: Placed, setting: &Setting) {
        let at = placed.at;
        let link = (setting.footprint)(reference, &d.package);
        let value = d.value.text.text.trim();
        let value = if value.is_empty() { &d.name } else { value };
        let mut fields = vec![
            shown("Reference", reference, &d.reference),
            shown("Value", value, &d.value),
            hidden("Footprint", link.clone().unwrap_or_default(), at),
            hidden("Datasheet", "", at),
            hidden("Description", "", at),
        ];
        if link.is_none() && !matches!(d.package.as_str(), "" | "NONE") {
            fields.push(hidden("Package", content(&d.package), at));
        }
        for (name, value) in &d.values {
            match fields.iter_mut().find(|f| f.name.eq_ignore_ascii_case(name)) {
                Some(f) if f.value.is_empty() => f.value.clone_from(value),
                Some(_) => fields.push(hidden(&format!("{name}_"), value.as_str(), at)),
                None => fields.push(hidden(name, value.as_str(), at)),
            }
        }
        for kind in &d.left_out {
            let text = "Things inside of symbols that have no place here";
            self.report.item(Level::Lost, text, format!("{kind} in {}", d.name));
        }
        let part = self.add(&d.id, placed, fields);
        (part.not_in_bom, part.not_on_board) = (d.not_in_bom, d.not_on_board);
        part.not_in_positions = d.not_on_board;
    }

    pub fn power(&mut self, d: &Drawn, placed: Placed) {
        let at = placed.at;
        let fields = vec![
            hidden("Reference", "#PWR", at),
            shown("Value", &d.name, &d.value),
            hidden("Footprint", "", at),
            hidden("Datasheet", "", at),
            hidden("Description", format!("Power symbol for the net {}", d.name), at),
        ];
        self.add(&d.id, placed, fields);
    }

    /// Everything on the sheet that is not a symbol.
    pub fn draw(&mut self, ports: &[Port]) {
        let doc = self.doc;
        let origin = doc.origin;
        let (mut lines, mut dots, mut open) = (Vec::new(), Vec::new(), Vec::new());
        let mut names: Vec<Label> = Vec::new();
        for line in &doc.shapes {
            let r = Record::new(line);
            match r.kind() {
                "" | "LIB" | "F" => {}
                kind @ ("W" | "B") => {
                    let mut pen = pen(&r, 2);
                    if r.text(2) == self.usual || kind == "B" {
                        pen.color = None;
                    }
                    pen.width = pen.width.max(0);
                    let corners: Vec<Pt> = Path::points(r.text(1))
                        .into_iter()
                        .map(|p| super::look::step(origin.place(p.x, p.y)))
                        .map(|p| self.spots.snap(p))
                        .collect();
                    lines.extend(segments(&corners, kind == "B", pen));
                }
                "BE" => {
                    let (from, to) = (place(&r, 2, origin), place(&r, 4, origin));
                    let (from, to) = (self.spots.snap(from), self.spots.snap(to));
                    let pen = Default::default();
                    self.page.entries.push(Wire { from, to, bus: false, pen });
                }
                "J" => dots.push(place(&r, 1, origin)),
                "O" => open.push(place(&r, 1, origin)),
                "N" => names.extend(label(&r, origin)),
                "T" => {
                    let words = words(&r, origin);
                    if words.visible && !words.text.text.trim().is_empty() {
                        self.page.texts.push(words.text);
                    }
                }
                "I" => self.image(&r),
                kind => match figures(&r, origin) {
                    Some(all) => self.page.figures.extend(all),
                    None => *self.unknown.entry(kind.to_owned()).or_default() += 1,
                },
            }
        }
        for p in ports {
            let at = self.spots.snap(p.at);
            *self.pins.entry(at).or_default() += 1;
            let (kind, direction) = (LabelKind::Global, Direction::Bidirectional);
            let (name, way, style) = (p.name.clone(), p.way, p.style.clone());
            self.page.labels.push(Label { kind, name, at, way, direction, style });
        }
        self.join(lines, &dots);
        self.name(names);
        self.leave_open(&open);
    }

    /// Cuts wires where they connect, and puts dots where three or more things meet.
    fn join(&mut self, lines: Vec<Wire>, dots: &[Pt]) {
        let marks: Vec<Pt> = dots.iter().map(|p| self.spots.find(*p).unwrap_or(*p)).collect();
        let (buses, wires): (Vec<Wire>, Vec<Wire>) = lines.into_iter().partition(|w| w.bus);
        let ends = |all: &[Wire]| all.iter().flat_map(|w| [w.from, w.to]).collect::<Vec<Pt>>();
        let mut at = ends(&wires);
        at.extend(self.pins.keys());
        at.extend(&marks);
        at.extend(ends(&self.page.entries));
        let wires = cut(wires, &at);
        let mut at = ends(&buses);
        at.extend(&marks);
        let buses = cut(buses, &at);
        for (all, pins) in [(&wires, true), (&buses, false)] {
            let mut count: HashMap<Pt, usize> = HashMap::new();
            ends(all).into_iter().for_each(|p| *count.entry(p).or_default() += 1);
            if pins {
                for p in self.pins.keys() {
                    count.entry(*p).and_modify(|n| *n += 1);
                }
            }
            let mut dots: Vec<Pt> =
                count.into_iter().filter(|(_, n)| *n >= 3).map(|(p, _)| p).collect();
            dots.sort_by_key(|p| (p.x, p.y));
            self.page.junctions.extend(dots);
        }
        self.page.wires = wires;
        self.page.wires.extend(buses);
    }

    fn name(&mut self, names: Vec<Label>) {
        for mut l in names {
            let wire = self.page.wires.iter().find(|w| touches(w, l.at));
            let pin = self.spots.find(l.at).filter(|p| self.pins.contains_key(p));
            match (pin, wire) {
                (Some(p), _) => l.at = p,
                (None, Some(w)) => l.at = onto(w, l.at),
                (None, None) => {
                    let text = "Net labels that touch no wire, in the original too";
                    self.report.item(Level::Info, text, format!("{} on {}", l.name, self.title));
                }
            }
            self.page.labels.push(l);
        }
    }

    /// Marks for pins that are not connected.
    fn leave_open(&mut self, marks: &[Pt]) {
        let mut ends: HashMap<Pt, usize> = HashMap::new();
        for w in &self.page.wires {
            *ends.entry(w.from).or_default() += 1;
            *ends.entry(w.to).or_default() += 1;
        }
        let mut seen = HashSet::new();
        for p in marks {
            let at = self.spots.find(*p).unwrap_or(*p);
            let pins = self.pins.get(&at).copied().unwrap_or(0);
            let ends = ends.get(&at).copied().unwrap_or(0);
            if (pins == 1 && ends == 0) || (pins == 0 && ends == 1) {
                if seen.insert(at) {
                    self.page.no_connects.push(at);
                }
            } else {
                let text =
                    "Marks for open pins are left out where something is connected, or nothing is";
                self.report.item(Level::Info, text, self.title);
            }
        }
    }

    fn image(&mut self, r: &Record) {
        let at = place(r, 1, self.doc.origin);
        let (w, h) = (r.length(3).unwrap_or(0), r.length(4).unwrap_or(0));
        let source = r.rest(6);
        let data = source.strip_prefix("data:").and_then(|d| d.split_once(";base64,"));
        let Some((_, data)) = data else {
            let text = "Pictures that are only on the web, not in the file";
            let address = source.split('~').next().unwrap_or_default();
            let address: String = address.chars().take(200).collect();
            self.report.item(Level::Lost, text, address);
            return;
        };
        let data = base64(data.split('~').next().unwrap_or_default());
        let image = picture(&data).and_then(|(data, natural)| {
            let scale = (f64::from(w) / natural.x).min(f64::from(h) / natural.y);
            let middle = super::look::step(at + pt(w / 2, h / 2));
            (scale > 0.0).then_some(Image { at: middle, scale, data })
        });
        match image {
            Some(i) => {
                if turn(r.number(5)) != Turn::NONE {
                    let text = "Pictures that were turned are upright now";
                    self.report.item(Level::Changed, text, self.title);
                }
                self.page.images.push(i);
            }
            None => {
                let text = "Pictures in formats that schematics can't show here";
                self.report.item(Level::Lost, text, self.title);
            }
        }
    }

    /// The page with a title block and a size.
    pub fn finish(mut self, frame: Option<&Group>) -> Page {
        for (kind, count) in std::mem::take(&mut self.unknown) {
            let text = "Things of a kind that is not known here";
            self.report.item(Level::Lost, text, format!("{kind} ({count}) on {}", self.title));
        }
        let mut sheet = None;
        for line in frame.iter().flat_map(|g| &g.lines) {
            let r = Record::new(line);
            let value = || content(r.text(12)).trim().to_owned();
            let title = &mut self.page.title;
            match r.text(r.len().saturating_sub(1)) {
                "frame_title" => title.title = value(),
                "frame_version" => title.revision = value(),
                "frame_date" => title.date = value(),
                "frame_company" if value() != "Your Company" => title.company = value(),
                "frame_drawn" if !matches!(value().as_str(), "" | "Your Name") => {
                    title.comments = vec![format!("Drawn by: {}", value())];
                }
                "frame_outbox" => {
                    let a = place(&r, 1, self.doc.origin);
                    let size = pt(r.length(5).unwrap_or(0), r.length(6).unwrap_or(0));
                    sheet = (size.x > 0 && size.y > 0).then(|| Rect::of([a, a + size]));
                }
                _ => {}
            }
        }
        let space = self.page.bounds(self.symbols);
        match sheet {
            Some(sheet) => self.page.fit_sheet(space, sheet),
            None => self.page.fit(space, false),
        }
        self.page
    }
}

/// A field that is where the file shows it.
fn shown(name: &str, value: &str, words: &Words) -> Field {
    let t = &words.text;
    Field {
        name: name.to_owned(),
        value: value.to_owned(),
        at: t.at,
        vertical: t.vertical,
        style: t.style.clone(),
        hidden: !words.visible,
        show_name: false,
    }
}

/// A name on a wire.
fn label(r: &Record, origin: Origin) -> Option<Label> {
    let name = net_name(r.text(5));
    if name.is_empty() {
        return None;
    }
    let way = Way::Right.turned(turn(r.number(3)));
    let h_align = anchor(r.text(7));
    let style = TextStyle {
        size: letters(r.text(11)),
        color: super::look::color(r.text(4)),
        v_align: VAlign::Bottom,
        ..TextStyle::default()
    };
    Some(Label {
        kind: LabelKind::Local,
        name,
        at: place(r, 1, origin),
        way: if h_align == HAlign::Right { way.back() } else { way },
        direction: Direction::Passive,
        style,
    })
}
