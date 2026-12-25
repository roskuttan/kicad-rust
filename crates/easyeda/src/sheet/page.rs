//! One sheet: its parts, wires, names and drawings.

use super::Setting;
use super::build::{Builder, Port, shown};
use super::known::{Placed, hidden};
use super::look::{anchor, figures, letters, pen, place, turn, words};
use super::part::Drawn;
use crate::board::{content, net_name};
use crate::document::Document;
use crate::path::Path;
use crate::record::{Group, Origin, Record, base64};
use ecad_geom::{Pt, Rect, VAlign, pt};
use ecad_import::lines::segments;
use ecad_import::schematic::{
    Direction, HAlign, Label, LabelKind, Page, Symbol, TextStyle, Turn, Way, Wire,
};
use ecad_import::{Level, Report};

pub struct Maker<'a> {
    doc: &'a Document,
    /// The color wires have if nobody chose one.
    usual: &'a str,
    to: Builder<'a>,
}

impl<'a> Maker<'a> {
    pub fn new(
        doc: &'a Document,
        title: &'a str,
        symbols: &'a [Symbol],
        usual: &'a str,
        report: &'a mut Report,
    ) -> Maker<'a> {
        Maker { doc, usual, to: Builder::new(title, symbols, report) }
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
            self.to.report.item(Level::Lost, text, format!("{kind} in {}", d.name));
        }
        let part = self.to.add(&d.id, placed, fields);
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
        self.to.add(&d.id, placed, fields);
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
                        .map(|p| self.to.snap(p))
                        .collect();
                    lines.extend(segments(&corners, kind == "B", pen));
                }
                "BE" => {
                    let (from, to) = (place(&r, 2, origin), place(&r, 4, origin));
                    let (from, to) = (self.to.snap(from), self.to.snap(to));
                    let pen = Default::default();
                    self.to.page.entries.push(Wire { from, to, bus: false, pen });
                }
                "J" => dots.push(place(&r, 1, origin)),
                "O" => open.push(place(&r, 1, origin)),
                "N" => names.extend(label(&r, origin)),
                "T" => {
                    let words = words(&r, origin);
                    if words.visible && !words.text.text.trim().is_empty() {
                        self.to.page.texts.push(words.text);
                    }
                }
                "I" => self.image(&r),
                kind => match figures(&r, origin) {
                    Some(all) => self.to.page.figures.extend(all),
                    None => self.to.unknown(kind),
                },
            }
        }
        ports.iter().for_each(|p| self.to.port(p));
        self.to.join(lines, &dots);
        self.to.name(names);
        self.to.leave_open(&open);
    }

    fn image(&mut self, r: &Record) {
        let at = place(r, 1, self.doc.origin);
        let size = (r.length(3).unwrap_or(0), r.length(4).unwrap_or(0));
        let source = r.rest(6);
        let data = source.strip_prefix("data:").and_then(|d| d.split_once(";base64,"));
        let Some((_, data)) = data else {
            let text = "Pictures that are only on the web, not in the file";
            let address = source.split('~').next().unwrap_or_default();
            let address: String = address.chars().take(200).collect();
            self.to.report.item(Level::Lost, text, address);
            return;
        };
        let data = base64(data.split('~').next().unwrap_or_default());
        self.to.image(at, size, &data, turn(r.number(5)) != Turn::NONE);
    }

    /// The page with a title block and a size.
    pub fn finish(mut self, frame: Option<&Group>) -> Page {
        let mut sheet = None;
        for line in frame.iter().flat_map(|g| &g.lines) {
            let r = Record::new(line);
            let value = || content(r.text(12)).trim().to_owned();
            let title = &mut self.to.page.title;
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
        self.to.finish(sheet)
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
