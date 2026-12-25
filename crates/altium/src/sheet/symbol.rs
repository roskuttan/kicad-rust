//! Parts and their symbols.

use super::draw::{Artist, Thing, into_symbol};
use super::file::{Record, SheetFile, kind};
use super::look::{Fonts, Frame, nm, raw, size};
use crate::convert::reference;
use crate::names;
use crate::props::Props;
use ecad_geom::Pt;
use ecad_import::schematic::{
    Direction, Field, Image, Mirror, Part, Pin, PinKind, PinShape, Symbol, SymbolItem, SymbolThing,
    TextStyle, Turn, Way,
};
use ecad_import::{Level, Report};
use std::collections::HashMap;

/// All symbols of a design, each once.
#[derive(Clone, Debug, Default)]
pub struct Symbols {
    pub all: Vec<Symbol>,
    by_name: HashMap<String, Vec<usize>>,
}

impl Symbols {
    /// The number of a symbol that looks like this one. Those with the same name that look
    /// different get names of their own.
    pub fn add(&mut self, mut symbol: Symbol) -> usize {
        let same = self.by_name.entry(symbol.name.to_lowercase()).or_default();
        let alike = |other: &Symbol| {
            (&other.items, other.units, &other.styles, other.power)
                == (&symbol.items, symbol.units, &symbol.styles, symbol.power)
                && (other.names_hidden, other.numbers_hidden)
                    == (symbol.names_hidden, symbol.numbers_hidden)
        };
        if let Some(i) = same.iter().find(|i| alike(&self.all[**i])) {
            return *i;
        }
        let index = self.all.len();
        same.push(index);
        if same.len() > 1 {
            symbol.name = format!("{}_v{}", symbol.name, same.len());
        }
        self.all.push(symbol);
        index
    }
}

/// What parts of a sheet have in common.
pub struct Source<'a> {
    pub file: &'a SheetFile,
    pub fonts: &'a Fonts,
    pub frame: Frame,
    /// Turns the names of values that parts do not have themselves into variables.
    pub global: &'a dyn Fn(&str) -> String,
    /// This is not a part on a sheet but a symbol in a library.
    pub library: bool,
}

/// A symbol of a library, with the record that is about all of it.
pub fn library_symbol(file: &SheetFile, header: &Props, report: &mut Report) -> Symbol {
    let fonts = Fonts::read(header);
    let source = Source {
        file,
        fonts: &fonts,
        frame: Frame { origin: (0.0, 0.0), at: Pt::default() },
        global: &|name| format!("${{{name}}}"),
        library: true,
    };
    let mut symbols = Symbols::default();
    let placed = source.part(0, &mut symbols, report);
    let mut symbol = symbols.all.swap_remove(placed.part.symbol);
    if !placed.images.is_empty() {
        let text = "Symbols have no pictures here, so those in them are missing";
        report.item(Level::Lost, text, symbol.name.as_str());
    }
    for f in symbol.fields.iter_mut().filter(|f| f.name == "Footprint" && !f.value.is_empty()) {
        f.value = ecad_import::file_name(&f.value);
    }
    // Texts of a symbol that went from a sheet to a library can still be where the sheet had them.
    let p = &file.records[0].props;
    symbol.bring_texts(source.frame.around(size(p, "LOCATION.X", "LOCATION.Y")).at);
    symbol
}

/// A part, what it needs from the page, and what is not told in KiCad's terms.
pub struct Placed {
    pub part: Part,
    pub images: Vec<Image>,
    /// Where its pins connect, with the numbers of the pins.
    pub pins: Vec<(String, Pt)>,
    /// The library its footprint comes from.
    pub footprint_library: String,
}

impl Source<'_> {
    pub fn part(&self, index: usize, symbols: &mut Symbols, report: &mut Report) -> Placed {
        let record = &self.file.records[index];
        let p = &record.props;
        // Where it was before it went into the library means nothing.
        let (frame, turn) = if self.library {
            (self.frame, Turn::new(0, None))
        } else {
            let mirror = p.yes("ISMIRRORED").then_some(Mirror::LeftRight);
            let turn = Turn::new(p.int("ORIENTATION").unwrap_or(0) as i32 * 90, mirror);
            (self.frame.around(size(p, "LOCATION.X", "LOCATION.Y")), turn)
        };
        let at = frame.at;
        let own = Fields::read(self, index, &frame);
        let name = match self.library {
            true => p.text("LIBREFERENCE").to_owned(),
            false => own.reference.value.clone(),
        };

        let mut symbol = Symbol {
            name: match p.text("LIBREFERENCE").trim() {
                "" => p.text("DESIGNITEMID").trim().to_owned(),
                name => name.to_owned(),
            },
            description: p.text("COMPONENTDESCRIPTION").trim().to_owned(),
            filters: own.footprints.clone(),
            // Altium leaves 50 mil, but its letters are narrower.
            name_offset: Some(1_016_000),
            ..Symbol::default()
        };
        if symbol.name.is_empty() {
            symbol.name = "Unnamed".to_owned();
        }
        let part_id = p.int("CURRENTPARTID").unwrap_or(1).clamp(1, 10_000) as u32;
        symbol.units = (p.int("PARTCOUNT").unwrap_or(2) - 1).clamp(part_id as i64, 10_000) as u32;
        let styles = p.int("DISPLAYMODECOUNT").unwrap_or(1).clamp(1, 255) as u32;
        if styles > 1 {
            symbol.styles = (1..=styles).map(|i| format!("Display {i}")).collect();
        }
        let style = (p.int("DISPLAYMODE").unwrap_or(0) + 1).clamp(1, styles as i64) as u32;

        let words = |s: &str| own.words(self, s);
        let artist = Artist {
            fonts: self.fonts,
            images: &self.file.images,
            in_symbol: true,
            words: &words,
            place: &name,
        };
        let mut images = Vec::new();
        let mut pins = Vec::new();
        let mut shown = (false, false);
        for (_, r) in self.file.parts(index) {
            let unit = r.props.int("OWNERPARTID").unwrap_or(0).clamp(0, 10_000) as u32;
            let item_style =
                (r.props.int("OWNERPARTDISPLAYMODE").unwrap_or(0) + 1).clamp(1, 255) as u32;
            if item_style > styles {
                continue;
            }
            symbol.units = symbol.units.max(unit);
            let here = (unit == 0 || unit == part_id) && item_style == style;
            let mut add = |thing| symbol.items.push(SymbolItem { unit, style: item_style, thing });
            if r.kind == kind::PIN {
                let pin = read_pin(r, &frame, self.fonts);
                if here {
                    pins.push((pin.number.clone(), pin.at));
                }
                shown = (shown.0 || pin.name_size > 0, shown.1 || pin.number_size > 0);
                let back = turn.back();
                let pin = Pin { at: back.apply(pin.at - at), way: pin.way.turned(back), ..pin };
                add(SymbolThing::Pin(pin));
                continue;
            }
            for thing in artist.draw(r, &frame, report).unwrap_or_default() {
                match into_symbol(thing, at, turn) {
                    Thing::Figure(f) => add(SymbolThing::Figure(f)),
                    Thing::Text(t) => add(SymbolThing::Text(t)),
                    Thing::Box(b) => add(SymbolThing::Box(b)),
                    // Symbols have no pictures, so they lie on the page.
                    Thing::Image(i) if here => images.push(i),
                    Thing::Image(_) => {}
                }
            }
        }
        hide_together(&mut symbol, shown);
        symbol.fields = own.for_library(at, turn);

        let kind = p.int("COMPONENTKINDVERSION2").or_else(|| p.int("COMPONENTKIND"));
        let kind = kind.unwrap_or(0);
        let part = Part {
            key: match p.text("UNIQUEID") {
                "" => format!("record {index}"),
                id => id.to_owned(),
            },
            symbol: symbols.add(symbol),
            unit: part_id,
            style,
            at,
            turn,
            fields: own.all(),
            // Pictures, net ties and those that said so.
            not_in_bom: matches!(kind, 2 | 4 | 5),
            not_on_board: kind == 2,
            not_in_positions: matches!(kind, 2..=4),
            not_fitted: false,
            references: Vec::new(),
            variants: Vec::new(),
        };
        Placed { part, images, pins, footprint_library: own.footprint_library }
    }
}

/// One switch for all is easier to work with than one for each pin.
fn hide_together(symbol: &mut Symbol, (names, numbers): (bool, bool)) {
    let any = symbol.items.iter().any(|i| matches!(i.thing, SymbolThing::Pin(_)));
    symbol.names_hidden = any && !names;
    symbol.numbers_hidden = any && !numbers;
    for i in &mut symbol.items {
        if let SymbolThing::Pin(p) = &mut i.thing {
            let usual = TextStyle::default().size.x;
            if !names {
                p.name_size = usual;
            }
            if !numbers {
                p.number_size = usual;
            }
        }
    }
}

/// A pin as it is on the page.
fn read_pin(r: &Record, frame: &Frame, fonts: &Fonts) -> Pin {
    let p = &r.props;
    let marks = p.int("PINCONGLOMERATE").unwrap_or(0);
    let out = Way::ALL[(marks & 3) as usize];
    let length = nm(raw(p, "PINLENGTH"));
    // Added up before rounding, so that the end is where wires are.
    let (x, y) = size(p, "LOCATION.X", "LOCATION.Y");
    let l = raw(p, "PINLENGTH");
    let end = match out {
        Way::Right => (x + l, y),
        Way::Up => (x, y + l),
        Way::Left => (x - l, y),
        Way::Down => (x, y - l),
    };
    let number = p.text("DESIGNATOR").trim();
    let size = |shown: bool, key: &str| {
        let font = p.int(key).filter(|_| shown);
        if shown { fonts.style(font).size.x } else { 0 }
    };
    let hidden = marks & 4 != 0;
    let net = p.text("HIDDENNETNAME").trim();
    let kind = match p.int("ELECTRICAL").unwrap_or(0) {
        // It connects to the net of that name everywhere, as in KiCad.
        _ if hidden && !net.is_empty() => PinKind::PowerIn,
        0 => PinKind::Input,
        1 => PinKind::Bidirectional,
        2 => PinKind::Output,
        3 => PinKind::OpenCollector,
        4 => PinKind::Passive,
        5 => PinKind::TriState,
        6 => PinKind::OpenEmitter,
        // Without a net it is not connected to anything by itself.
        7 if hidden => PinKind::Passive,
        7 => PinKind::PowerIn,
        _ => PinKind::Unspecified,
    };
    let name = if hidden && !net.is_empty() { net } else { p.text("NAME") };
    let clock = p.int("SYMBOL_INNEREDGE") == Some(3);
    let shape = match (p.int("SYMBOL_OUTEREDGE"), clock) {
        (Some(1), true) => PinShape::InvertedClock,
        (Some(1), false) => PinShape::Inverted,
        (Some(4), true) => PinShape::ClockLow,
        (Some(4), false) => PinShape::InputLow,
        (Some(17), _) => PinShape::OutputLow,
        (Some(6), _) => PinShape::NonLogic,
        (_, true) => PinShape::Clock,
        _ => PinShape::Line,
    };
    Pin {
        name: names::pin(name),
        // One pin of the symbol can stand for several of the part.
        number: if number.contains(',') { format!("[{number}]") } else { number.to_owned() },
        kind,
        shape,
        at: frame.pt(end),
        way: out.back(),
        length,
        hidden,
        name_size: size(marks & 8 != 0, "NAME_CUSTOMFONTID"),
        number_size: size(marks & 0x10 != 0, "DESIGNATOR_CUSTOMFONTID"),
    }
}

/// Values without content are written as a star.
pub fn content(text: &str) -> &str {
    if text.trim() == "*" { "" } else { text }
}

/// The texts of a part, by KiCad's names.
#[derive(Default)]
struct Fields {
    reference: Field,
    value: Field,
    footprint: Field,
    footprint_library: String,
    datasheet: Field,
    description: Field,
    others: Vec<Field>,
    footprints: Vec<String>,
    /// Altium's names of them, in upper case, and ours.
    names: HashMap<String, String>,
}

/// Fields KiCad has by itself.
const OWN: [&str; 5] = ["REFERENCE", "VALUE", "FOOTPRINT", "DATASHEET", "DESCRIPTION"];

impl Fields {
    fn read(s: &Source, index: usize, frame: &Frame) -> Fields {
        let p = &s.file.records[index].props;
        let hidden = |name: &str, value: &str| Field {
            name: name.to_owned(),
            value: value.trim().to_owned(),
            at: frame.at,
            hidden: true,
            ..Field::default()
        };
        let read = |r: &Record, name: &str, value: String| {
            let (vertical, style) = s.fonts.placed(&r.props);
            let placed = r.props.has("LOCATION.X") || r.props.has("LOCATION.Y");
            Field {
                name: name.to_owned(),
                value,
                at: if placed { frame.location(&r.props) } else { frame.at },
                vertical,
                style,
                hidden: r.props.yes("ISHIDDEN"),
                show_name: r.props.yes("SHOWNAME"),
            }
        };

        let mut out = Fields::default();
        let designator = s.file.parts(index).find(|(_, r)| r.kind == kind::DESIGNATOR);
        out.reference = match designator {
            Some((_, r)) if !content(r.props.text("TEXT")).trim().is_empty() => {
                read(r, "Reference", reference(r.props.text("TEXT")))
            }
            // Those without one are only drawn.
            _ => hidden("Reference", &format!("#G{index}")),
        };

        // Parameters of the part, with what they say.
        let of_part = |r: &Record| {
            r.kind == kind::PARAMETER && matches!(r.props.int("OWNERPARTID"), None | Some(-1..=1))
        };
        let parameters: Vec<&Record> =
            s.file.parts(index).map(|(_, r)| r).filter(|r| of_part(r)).collect();
        let find = |name: &str| {
            parameters.iter().copied().find(|r| r.props.text("NAME").eq_ignore_ascii_case(name))
        };
        let resolve = |text: &str| resolve(text, &find, s.global, 0);
        let text_of = |r: &Record| resolve(content(r.props.text("TEXT")));

        let (comment, value) = (find("Comment"), find("Value"));
        let said = comment.map(text_of).unwrap_or_default();
        let worth = value.map(text_of).unwrap_or_default();
        // Most comments only repeat the value.
        let one = value.is_some() && (said.trim().is_empty() || said == worth);
        out.value = match (comment, value.filter(|_| one)) {
            (Some(c), Some(v)) if c.props.yes("ISHIDDEN") => read(v, "Value", worth),
            (Some(c), _) if !said.is_empty() || one => {
                read(c, "Value", if one { worth } else { said })
            }
            (None, Some(v)) => read(v, "Value", worth),
            _ => hidden("Value", p.text("LIBREFERENCE")),
        };
        out.names.insert("DESIGNATOR".to_owned(), "REFERENCE".to_owned());
        out.names.insert("COMMENT".to_owned(), "VALUE".to_owned());
        if one {
            out.names.insert("VALUE".to_owned(), "VALUE".to_owned());
        }

        // Links to web pages: the first that is called a datasheet is the datasheet.
        let mut link = None;
        for i in 1..=20 {
            let about = find(&format!("ComponentLink{i}Description"));
            let Some(url) = find(&format!("ComponentLink{i}URL")) else { continue };
            let about = about.map(text_of).unwrap_or_default().to_lowercase();
            let address = text_of(url);
            if about.contains("datasheet") && !address.is_empty() {
                link = Some((i, address));
                break;
            }
        }
        let datasheet = find("Datasheet").filter(|r| !text_of(r).trim().is_empty());
        out.datasheet = match (datasheet, &link) {
            (Some(r), _) => read(r, "Datasheet", text_of(r)),
            (None, Some((_, url))) => hidden("Datasheet", url),
            _ => hidden("Datasheet", ""),
        };
        if datasheet.is_some() {
            link = None;
        }
        let about = names::plain(p.text("COMPONENTDESCRIPTION"));
        let description = find("Description");
        out.description = match description {
            Some(r) if about.trim().is_empty() => read(r, "Description", text_of(r)),
            _ => hidden("Description", &about),
        };

        let mut taken: Vec<String> = Vec::new();
        for r in &parameters {
            let name = r.props.text("NAME").trim();
            let upper = name.to_uppercase();
            let text = text_of(r);
            let done = match upper.as_str() {
                "COMMENT" => true,
                "VALUE" => one,
                "DATASHEET" => text == out.datasheet.value,
                "DESCRIPTION" => text == out.description.value,
                // Where to find it among Altium's records.
                "PINUNIQUEID" => true,
                _ => link.as_ref().is_some_and(|(i, _)| {
                    upper == format!("COMPONENTLINK{i}URL")
                        || upper == format!("COMPONENTLINK{i}DESCRIPTION")
                }),
            };
            if done {
                continue;
            }
            let mut ours = match upper.as_str() {
                "" => "ALTIUM_UNNAMED".to_owned(),
                own if OWN.contains(&own) => format!("ALTIUM_{upper}"),
                _ => name.to_owned(),
            };
            let first = ours.clone();
            for i in 2.. {
                if !taken.contains(&ours.to_uppercase()) {
                    break;
                }
                ours = format!("{first}_{i}");
            }
            taken.push(ours.to_uppercase());
            out.names.entry(upper).or_insert_with(|| ours.to_uppercase());
            out.others.push(read(r, &ours, text));
        }

        // Footprints, the one in use first.
        out.footprint = hidden("Footprint", "");
        let first = s.library;
        for (list, _) in s.file.parts(index).filter(|(_, r)| r.kind == kind::IMPLEMENTATIONS) {
            for (_, r) in s.file.parts(list).filter(|(_, r)| r.kind == kind::IMPLEMENTATION) {
                let name = r.props.text("MODELNAME").trim();
                if !r.props.text("MODELTYPE").eq_ignore_ascii_case("PCBLIB") || name.is_empty() {
                    continue;
                }
                if !out.footprints.iter().any(|f| f == name) {
                    out.footprints.push(name.to_owned());
                }
                // Libraries do not always say which one is used.
                if r.props.yes("ISCURRENT") || first && out.footprint.value.is_empty() {
                    name.clone_into(&mut out.footprint.value);
                    let library = names::file_of(r.props.text("MODELDATAFILE0"));
                    out.footprint_library =
                        library.rsplit_once('.').map_or(library, |(name, _)| name).to_owned();
                }
            }
        }
        out
    }

    /// Texts drawn in the symbol name the fields, because every part has its own.
    fn words(&self, s: &Source, text: &str) -> String {
        let value = |name: &str| match self.names.get(&name.to_uppercase()) {
            Some(name) => format!("${{{name}}}"),
            None => (s.global)(name),
        };
        names::expression(text, value).unwrap_or_else(|| names::plain(text))
    }

    fn all(&self) -> Vec<Field> {
        let first =
            [&self.reference, &self.value, &self.footprint, &self.datasheet, &self.description];
        first.into_iter().chain(&self.others).cloned().collect()
    }

    /// The fields the symbol has in the library, for the next parts made from it.
    fn for_library(&self, at: Pt, turn: Turn) -> Vec<Field> {
        let mut all = self.all();
        for f in &mut all {
            (f.vertical, f.style) = f.style.before(turn, f.vertical);
            f.at = turn.back().apply(f.at - at);
        }
        let letters = |s: &str| s.trim_end_matches(|c: char| !c.is_alphabetic()).to_owned();
        all[0].value = match letters(&all[0].value) {
            name if name.is_empty() || name.starts_with('#') => "U".to_owned(),
            name => name,
        };
        all
    }
}

/// What a text of a part says. Values of other parameters of the part are put in.
fn resolve<'a>(
    text: &str,
    find: &dyn Fn(&str) -> Option<&'a Record>,
    global: &dyn Fn(&str) -> String,
    depth: u32,
) -> String {
    let value = |name: &str| match find(name).filter(|_| depth < 5) {
        _ if name.eq_ignore_ascii_case("Designator") => "${REFERENCE}".to_owned(),
        Some(r) => resolve(content(r.props.text("TEXT")), find, global, depth + 1),
        None => global(name),
    };
    names::expression(text, value).unwrap_or_else(|| names::plain(text))
}

/// Which way a signal goes, for ports and entries of sheets.
pub fn direction(p: &crate::props::Props) -> Direction {
    match p.int("IOTYPE") {
        Some(1) => Direction::Output,
        Some(2) => Direction::Input,
        Some(3) => Direction::Bidirectional,
        _ => Direction::Passive,
    }
}
