//! Schematics.

use super::archive::{Archive, Device, Document, Sheets, find, wanted};
use super::look::{at, corners, figure, pen, style, turned, words};
use super::row::Row;
use super::symbols::{Changes, Drawing, Purpose};
use crate::board::{content, net_name};
use crate::record::length;
use crate::sheet::build::{connect, shown};
use crate::sheet::known::hidden;
use crate::sheet::look::{Words, step, turn};
use ecad_geom::{HAlign, Nm, Pt, Rect, VAlign, pt};
use ecad_import::board::TitleBlock;
use ecad_import::lines::segments;
use ecad_import::schematic::{
    Direction, Field, Label, LabelKind, Page, PinKind, Schematic, SymbolThing, TextStyle, Turn,
    Way, Wire,
};
use ecad_import::{Builder, Level, PageNames, Placed, Port, Report, Symbols};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The link to the footprint of a part, by its designator and the id of the footprint.
pub type Link<'a> = &'a dyn Fn(&str, &str) -> Option<String>;

/// All symbols of a project by their ids.
pub struct Library(BTreeMap<String, Drawing>);

impl Library {
    pub fn new(archive: &Archive, report: &mut Report) -> Library {
        let all = archive.symbols.iter().map(|(id, doc)| {
            let (d, left_out) = Drawing::new(doc);
            // Our page has a frame of its own.
            for kind in left_out.iter().filter(|_| d.purpose != Purpose::Frame) {
                let text = "Things inside of symbols that have no place here";
                report.item(Level::Lost, text, format!("{kind} in {}", d.symbol.name));
            }
            (id.clone(), d)
        });
        Library(all.collect())
    }

    pub fn get(&self, id: &str) -> Option<&Drawing> {
        self.0.get(id)
    }
}

/// A symbol on a sheet, with what is said about it.
struct Component<'a> {
    row: &'a Row,
    about: HashMap<String, &'a Row>,
    device: Option<&'a Device>,
    drawing: &'a Drawing,
    /// The id of the symbol.
    symbol: String,
    /// Whether larger values of y are further up.
    up: bool,
}

impl<'a> Component<'a> {
    /// A value of its own, of what one can buy, or of the symbol.
    fn raw(&self, name: &str) -> &str {
        let own = self.about.get(name).and_then(|r| match r.values.get("value") {
            Some(serde_json::Value::String(s)) => Some(s.trim()),
            _ => None,
        });
        let device = self.device.map(|d| d.value(name));
        let symbol = Some(find(&self.drawing.values, name));
        [own, device, symbol].into_iter().flatten().find(|v| !v.is_empty()).unwrap_or("")
    }

    fn value(&self, name: &str) -> String {
        resolve(self.raw(name), &|n| self.raw(n).to_owned(), 4)
    }

    /// What the part is worth, or its name. It says which of its values shows it, too.
    fn worth(&self) -> (String, &'static str) {
        let value = self.value("Value");
        // Many parts show their name where others show their value.
        const NAMES: [&str; 2] = ["Name", "Manufacturer Part"];
        if !value.is_empty() {
            let is_same = |n: &&&str| self.is_seen(n) && self.value(n) == value;
            let other = NAMES.iter().find(is_same).filter(|_| !self.is_seen("Value"));
            return (value, other.unwrap_or(&"Value"));
        }
        for name in NAMES {
            let value = self.value(name);
            if !value.is_empty() {
                return (value, name);
            }
        }
        let title = self.device.map(|d| d.title.trim()).filter(|t| !t.is_empty());
        (title.map_or_else(|| self.drawing.symbol.name.clone(), str::to_owned), "Name")
    }

    /// How a value is shown. What the part does not say itself is as its symbol has it.
    fn line(&self, name: &str) -> Option<Row> {
        let own = self.about.get(name);
        let mut out = match self.drawing.about.get(name) {
            Some(r) => r.clone(),
            None => return own.copied().cloned(),
        };
        for (name, v) in own.iter().flat_map(|r| &r.values).filter(|(_, v)| !v.is_null()) {
            out.values.insert(name.clone(), v.clone());
        }
        Some(out)
    }

    fn is_seen(&self, name: &str) -> bool {
        self.line(name).is_some_and(|r| r.yes("valueVisible"))
    }

    /// The text of a value where it is on the sheet, if it is shown.
    fn words(&self, name: &str, value: &str) -> Option<(Words, bool)> {
        let row = self.line(name)?;
        let mut out = words(&row, value, self.up);
        let is_own =
            self.about.get(name).is_some_and(|r| r.get("x").is_some() && r.get("y").is_some());
        if !is_own {
            let turn = turned(self.row);
            let t = &mut out.text;
            t.at = step(self.at() + turn.apply(t.at));
            (t.vertical, t.style) = t.style.before(turn.back(), t.vertical);
        }
        out.visible.then(|| (out, row.yes("keyVisible")))
    }

    fn at(&self) -> Pt {
        at(self.row, "x", "y", self.up).unwrap_or_default()
    }
}

/// Values can be made of others, as `={Manufacturer Part}`.
pub fn resolve(value: &str, find: &dyn Fn(&str) -> String, depth: u32) -> String {
    let Some(formula) = value.strip_prefix('=').filter(|f| f.contains('{')) else {
        return value.to_owned();
    };
    let mut out = String::new();
    let mut rest = formula;
    while let Some((before, after)) = rest.split_once('{') {
        let Some((name, after)) = after.split_once('}') else { break };
        out.push_str(before);
        if depth > 0 {
            // Some have the names without their spaces.
            let known = [name, "Manufacturer Part", "Supplier Part", "LCSC Part Name"];
            let bare = |n: &str| n.replace(' ', "");
            let own = known.into_iter().filter(|n| bare(n) == bare(name)).map(find);
            let own = own.into_iter().find(|v| !v.is_empty()).unwrap_or_default();
            out.push_str(&resolve(&own, find, depth - 1));
        }
        rest = after;
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// Lines of a sheet, sorted.
struct Sheet<'a> {
    doc: &'a Document,
    components: Vec<Component<'a>>,
    /// What is said about wires and pins, by the id of the wire, or those of the part and the pin.
    about: HashMap<String, Vec<&'a Row>>,
}

impl<'a> Sheet<'a> {
    fn read(
        doc: &'a Document,
        archive: &'a Archive,
        library: &'a Library,
        report: &mut Report,
    ) -> Sheet<'a> {
        let mut about: HashMap<String, Vec<&Row>> = HashMap::new();
        for r in doc.all("ATTR") {
            about.entry(r.text("parentId").into_owned()).or_default().push(r);
        }
        let mut components = Vec::new();
        for row in doc.all("COMPONENT") {
            let own = about.get(&row.id).into_iter().flatten();
            let own: HashMap<String, &Row> =
                own.map(|r| (r.text("key").into_owned(), *r)).collect();
            let said = |name: &str| own.get(name).map(|r| r.text("value")).unwrap_or_default();
            let device = archive.devices.get(said("Device").as_ref());
            let symbol = match said("Symbol") {
                s if library.get(&s).is_some() => s.into_owned(),
                _ => device.map_or("", |d| d.value("Symbol")).to_owned(),
            };
            let Some(drawing) = library.get(&symbol) else {
                let name = said("Designator");
                let name = if name.is_empty() { row.text("partId") } else { name };
                let text = "Parts whose symbol is not in the file";
                report.item(Level::Lost, text, format!("{name} on {}", doc.title));
                continue;
            };
            components.push(Component { row, about: own, device, drawing, symbol, up: doc.up });
        }
        Sheet { doc, components, about }
    }

    /// What a part says about one of its pins.
    fn about_pin(&self, c: &Component, pin: &str) -> impl Iterator<Item = &'a Row> {
        let own = self.about.get(&format!("{}{pin}", c.row.id));
        let own = own.or_else(|| self.about.get(&format!("{}-{pin}", c.row.id)));
        own.into_iter().flatten().copied()
    }

    /// What a part says about its pins otherwise than the symbol does.
    fn changes(&self, c: &Component) -> Changes {
        let mut out = Changes::new();
        for (id, p) in c.drawing.all_pins() {
            for r in self.about_pin(c, id) {
                let (key, value) = (r.text("key"), r.text("value"));
                let same = match key.as_ref() {
                    "NAME" | "Pin Name" => super::symbols::pin_text(&value) == p.name,
                    "NUMBER" | "Pin Number" => super::symbols::pin_text(&value) == p.number,
                    "Pin Type" => {
                        value.is_empty()
                            || p.kind == PinKind::NoConnect
                            || super::symbols::pin_kind(&value) == p.kind
                    }
                    _ => true,
                };
                if !same {
                    out.push((id.to_owned(), key.into_owned(), value.into_owned()));
                }
            }
        }
        out
    }
}

/// One unit of a part: the number of the unit, that of the sheet, and that of the part on it.
type Unit = (u32, usize, usize);

/// The parts of all sheets with their units.
fn group(sheets: &[Sheet]) -> Vec<(String, Vec<Unit>)> {
    let mut out: Vec<(String, Vec<Unit>)> = Vec::new();
    let mut last: HashMap<(String, &str), usize> = HashMap::new();
    for (s, sheet) in sheets.iter().enumerate() {
        for (i, c) in sheet.components.iter().enumerate() {
            if c.drawing.purpose != Purpose::Part {
                continue;
            }
            let mut reference = c.value("Designator");
            if reference.is_empty() {
                reference = format!("{}?", c.drawing.symbol.fields[0].value);
            }
            let unit = c.drawing.unit(&c.row.text("partId")).unwrap_or(1);
            let key = (reference.clone(), c.symbol.as_str());
            // The same unit again belongs to another part that has the same designator by mistake.
            let known = last.get(&key).filter(|k| out[**k].1.iter().all(|u| u.0 != unit));
            if let Some(known) = known.filter(|_| c.drawing.units.len() > 1) {
                out[*known].1.push((unit, s, i));
            } else {
                last.insert(key, out.len());
                out.push((reference, vec![(unit, s, i)]));
            }
        }
    }
    out
}

/// A part as it goes on a page.
struct Used {
    reference: String,
    symbol: usize,
    unit: u32,
}

/// Where the parts of a schematic are: their ids for the board, the page, and the place on it.
pub type Ids = Vec<(String, (usize, usize))>;

/// Draws all sheets of a schematic.
pub fn draw(archive: &Archive, all: &Sheets, link: Link, report: &mut Report) -> (Schematic, Ids) {
    let library = Library::new(archive, report);
    let sheets: Vec<Sheet> =
        all.sheets.iter().map(|d| Sheet::read(d, archive, &library, report)).collect();
    let mut symbols = Symbols::default();
    let mut used: HashMap<(usize, usize), Used> = HashMap::new();
    for (reference, units) in group(&sheets) {
        let first = &sheets[units[0].1].components[units[0].2];
        let changes: Changes = units
            .iter()
            .flat_map(|(_, s, i)| sheets[*s].changes(&sheets[*s].components[*i]))
            .collect();
        let symbol = symbols.add(first.drawing.changed(&changes));
        for (i, name) in first.drawing.units.iter().enumerate() {
            if units.iter().all(|u| u.0 != i as u32 + 1) {
                let text = "Units of parts that are on no sheet, in the original too";
                report.item(Level::Info, text, format!("{reference} ({name})"));
            }
        }
        for (unit, s, i) in units {
            used.insert((s, i), Used { reference: reference.clone(), symbol, unit });
        }
    }
    for (s, sheet) in sheets.iter().enumerate() {
        for (i, c) in sheet.components.iter().enumerate() {
            if c.drawing.purpose == Purpose::Power {
                let name = net_name(&c.value("Global Net Name"));
                if name.is_empty() {
                    let text = "Power symbols without a name";
                    report.item(Level::Lost, text, format!("on {}", sheet.doc.title));
                    continue;
                }
                let symbol = symbols.add(c.drawing.power(&name));
                used.insert((s, i), Used { reference: name, symbol, unit: 1 });
            }
        }
    }

    let mut names = PageNames::default();
    let mut pages = Vec::new();
    let mut ids = Ids::new();
    for (s, sheet) in sheets.iter().enumerate() {
        let title = names.take(if sheet.doc.title.is_empty() { "Sheet" } else { &sheet.doc.title });
        let to = Builder::new(&title, &symbols.all, report);
        let mut maker = Maker { archive, sheet, up: sheet.doc.up, to, link };
        for (i, c) in sheet.components.iter().enumerate() {
            match (c.drawing.purpose, used.get(&(s, i))) {
                (Purpose::Part, Some(u)) => {
                    let id = c.value("Unique ID");
                    ids.push((id, (s, maker.to.page.parts.len())));
                    maker.part(c, u);
                }
                (Purpose::Power, Some(u)) => maker.power(c, u),
                (Purpose::Port, _) => maker.port(c),
                _ => {}
            }
        }
        maker.draw();
        let mut page = maker.finish(&archive.title, &all.title);
        page.name = title.clone();
        page.number = (s + 1).to_string();
        pages.push(page);
    }
    connect(&mut pages, &symbols.all);
    let mut schematic = Schematic {
        tops: (0..pages.len()).collect(),
        pages,
        symbols: symbols.all,
        ..Schematic::default()
    };
    schematic.number_power();
    (schematic, ids)
}

/// Values that are only for the program, or that a part has in another way.
pub fn is_internal(name: &str) -> bool {
    const OURS: [&str; 24] = [
        "Symbol",
        "Footprint",
        "Device",
        "Designator",
        "Unique ID",
        "Reuse Block",
        "Group ID",
        "Channel ID",
        "Add into BOM",
        "Convert to PCB",
        "3D Model",
        "3D Model Title",
        "3D Model Transform",
        "Multi-Part Group",
        "SWAP_INFO",
        "SPLIT_INST",
        "Relevance",
        "Value",
        "Global Net Name",
        "PCB Footprint",
        "Origin Footprint",
        "NO_CONNECT",
        "Datasheet",
        "Description",
    ];
    name.is_empty() || name.starts_with('@') || OURS.contains(&name)
}

/// Fills one page.
struct Maker<'a> {
    archive: &'a Archive,
    sheet: &'a Sheet<'a>,
    up: bool,
    to: Builder<'a>,
    link: Link<'a>,
}

impl Maker<'_> {
    fn placed(&self, c: &Component, u: &Used) -> Placed {
        Placed { symbol: u.symbol, unit: u.unit, style: 1, at: c.at(), turn: turned(c.row) }
    }

    /// A field where the part shows it as `line`, or a hidden one.
    fn field(&self, c: &Component, name: &str, line: &str, value: &str) -> Field {
        let Some((words, show_name)) = c.words(line, value) else {
            return hidden(name, content(value), c.at());
        };
        Field { show_name, ..shown(name, &content(value), &words) }
    }

    fn part(&mut self, c: &Component, u: &Used) {
        let placed = self.placed(c, u);
        let at = placed.at;
        let (value, seen) = c.worth();
        let footprint = c.value("Footprint");
        let link = (self.link)(&u.reference, &footprint).unwrap_or_default();
        let about = [c.value("Description"), c.device.map_or("", |d| &d.description).to_owned()];
        let about = about.into_iter().find(|d| !d.is_empty()).unwrap_or_default();
        let mut fields = vec![
            self.field(c, "Reference", "Designator", &u.reference),
            self.field(c, "Value", seen, &value),
            hidden("Footprint", link, at),
            hidden("Datasheet", content(&c.value("Datasheet")), at),
            hidden("Description", content(&about), at),
        ];
        let device = c.device.iter().flat_map(|d| &d.values).map(|(n, _)| n.clone());
        let mut own: Vec<&String> = c.about.keys().collect();
        own.sort();
        let mut known: HashSet<String> = HashSet::new();
        for name in own.into_iter().cloned().chain(device) {
            if is_internal(&name) || !known.insert(name.to_lowercase()) {
                continue;
            }
            let text = c.value(&name);
            // The value has said it already, at the same place.
            let said = text.is_empty() || (name == "Name" && text == value);
            let taken = fields.iter().any(|f| f.name.eq_ignore_ascii_case(&name));
            if !said && !taken {
                fields.push(self.field(c, &name, &name, &text));
            }
        }
        let is_wanted = |name: &str| wanted(&c.value(name));
        let (bom, board) = (is_wanted("Add into BOM"), is_wanted("Convert to PCB"));
        let part = self.to.add(&c.row.id, placed, fields);
        (part.not_in_bom, part.not_on_board, part.not_in_positions) = (!bom, !board, !board);
    }

    fn power(&mut self, c: &Component, u: &Used) {
        let placed = self.placed(c, u);
        let (at, name) = (placed.at, u.reference.as_str());
        let mut value = self.field(c, "Value", "Global Net Name", name);
        name.clone_into(&mut value.value);
        let fields = vec![
            hidden("Reference", "#PWR", at),
            value,
            hidden("Footprint", "", at),
            hidden("Datasheet", "", at),
            hidden("Description", format!("Power symbol for the net {name}"), at),
        ];
        self.to.add(&c.row.id, placed, fields);
    }

    fn port(&mut self, c: &Component) {
        let name = net_name(&c.value("Name"));
        let Some(pin) = c.drawing.pins(1).next() else { return };
        if name.is_empty() {
            let text = "Ports without a name, in the original too";
            self.to.report.item(Level::Info, text, format!("on {}", self.to.title));
            return;
        }
        let turn = turned(c.row);
        let direction = match pin.kind {
            PinKind::Input => Direction::Input,
            PinKind::Output => Direction::Output,
            _ => Direction::Bidirectional,
        };
        let mut style = c.line("Name").map(|r| style(&r)).unwrap_or_default();
        style.v_align = VAlign::Center;
        let (at, way) = (c.at() + turn.apply(pin.at), pin.way.turned(turn));
        self.to.port(&Port { kind: LabelKind::Global, name, at, way, direction, style });
    }

    /// Two nets that are joined: a wire from one pin to the other, below the drawing.
    fn short(&mut self, c: &Component) -> Vec<Wire> {
        let (at, turn) = (c.at(), turned(c.row));
        for i in &c.drawing.symbol.items {
            if let SymbolThing::Figure(f) = &i.thing {
                let mut f = f.clone();
                f.shape.map(|p| at + turn.apply(p));
                self.to.page.figures.push(f);
            }
        }
        let ends: Vec<Pt> =
            c.drawing.pins(1).map(|p| self.to.snap(at + turn.apply(p.at))).collect();
        let [a, b] = ends[..] else { return Vec::new() };
        segments(&[a, pt(b.x, a.y), b], false, Default::default()).collect()
    }

    /// Everything on the sheet that is not a symbol.
    fn draw(&mut self) {
        let (sheet, up) = (self.sheet, self.up);
        let mut lines: Vec<Wire> = Vec::new();
        // The wires, and those of their lines that have been found.
        let mut wires: Vec<(&str, Vec<Wire>)> = Vec::new();
        let mut parts: HashMap<String, Vec<&Row>> = HashMap::new();
        for r in sheet.doc.all("LINE") {
            parts.entry(r.text("lineGroup").into_owned()).or_default().push(r);
        }
        for r in &sheet.doc.rows {
            match r.kind.as_str() {
                "WIRE" => {
                    let mut own = Vec::new();
                    let mut add = |all: Vec<Pt>, r: &Row| {
                        let mut pen = pen(r);
                        pen.width = pen.width.max(0);
                        let all: Vec<Pt> = all.into_iter().map(|p| self.to.snap(p)).collect();
                        own.extend(segments(&all, false, pen));
                    };
                    for line in r.list("lines") {
                        add(corners(line.as_array().map_or(&[], Vec::as_slice), up), r);
                    }
                    for line in parts.get(&r.id).into_iter().flatten() {
                        let from = at(line, "startX", "startY", up);
                        let to = at(line, "endX", "endY", up);
                        add(from.into_iter().chain(to).collect(), line);
                    }
                    lines.extend(&own);
                    wires.push((&r.id, own));
                }
                "TEXT" => {
                    let w = words(r, &r.text("value"), up).text;
                    if !w.text.trim().is_empty() {
                        self.to.page.texts.push(w);
                    }
                }
                "OBJ" => self.image(r),
                "COMPONENT" | "ATTR" | "LINE" | "CANVAS" | "GROUP" | "PART" | "" => {}
                kind => match figure(r, up) {
                    Some(f) => self.to.page.figures.extend(f),
                    None => self.to.unknown(&kind.to_lowercase()),
                },
            }
        }
        for c in &sheet.components {
            if c.drawing.purpose == Purpose::Short {
                lines.extend(self.short(c));
            }
        }
        self.to.join(lines, &[]);
        let (mut names, mut secret) = (Vec::new(), Vec::new());
        for (id, own) in wires {
            let about = sheet.about.get(id).into_iter().flatten();
            let Some(r) = about.into_iter().find(|r| r.text("key") == "NET") else { continue };
            let name = net_name(&r.text("value"));
            if name.is_empty() || own.is_empty() {
                continue;
            }
            if r.yes("valueVisible") {
                names.push(label(r, name, &own, up));
            } else {
                secret.push((name, own));
            }
        }
        self.to.name(names);
        self.to.name_unseen(secret);
        self.to.leave_open(&self.open_pins());
    }

    /// Pins that are marked as not connected.
    fn open_pins(&self) -> Vec<Pt> {
        let mut out = Vec::new();
        for c in &self.sheet.components {
            let (at, turn) = (c.at(), turned(c.row));
            for (id, p) in c.drawing.all_pins() {
                let is_open = |r: &Row| r.text("key") == "NO_CONNECT" && r.yes("value");
                if self.sheet.about_pin(c, id).any(is_open) {
                    out.push(step(at + turn.apply(p.at)));
                }
            }
        }
        out
    }

    fn image(&mut self, r: &Row) {
        let size = |n: &str| r.number(n).map_or(0, |v| length(v.abs()));
        let size: (Nm, Nm) = (size("width"), size("height"));
        let at = at(r, "startX", "startY", self.up).unwrap_or_default();
        let is_turned = turn(r.number("rotation")) != Turn::NONE;
        match self.archive.picture(&r.text("content"), &r.text("type")) {
            Some((_, data)) => self.to.image(at, size, &data, is_turned || r.yes("isMirror")),
            None => {
                let text = "Pictures that are not in the file";
                self.to.report.item(Level::Lost, text, self.to.title);
            }
        }
    }

    /// The page with a title block and a size.
    fn finish(mut self, project: &str, schematic: &str) -> Page {
        let frame = self.sheet.components.iter().find(|c| c.drawing.purpose == Purpose::Frame);
        let mut sheet = None;
        let mut title = TitleBlock { title: content(project), ..TitleBlock::default() };
        if title.title.is_empty() {
            title.title = content(schematic);
        }
        if let Some(c) = frame {
            // What stands there if nobody wrote anything.
            const USUAL: [&str; 4] = ["嘉立创EDA", "EasyEDA", "Your Company", "1.0"];
            let first = |names: &[&str]| {
                let all = names.iter().map(|n| c.value(n));
                content(&all.into_iter().find(|v| !v.is_empty()).unwrap_or_default())
            };
            let own = |names: &[&str]| Some(first(names)).filter(|v| !USUAL.contains(&v.as_str()));
            title.date = first(&["Date", "@Update Date", "@Create Date"]);
            title.revision = first(&["Version", "REV"]);
            title.company = own(&["Company"]).unwrap_or_default();
            let notes = [
                ("Drawn by", ["Drawed", "Draw By"]),
                ("Reviewed by", ["Reviewed", "Reviewed By"]),
                ("Part number", ["Part Number", "Part Number"]),
            ];
            for (what, names) in notes {
                let text = first(&names);
                if !text.is_empty() {
                    title.comments.push(format!("{what}: {text}"));
                }
            }
            let (at, space) = (c.at(), c.drawing.space);
            let (w, h) = space.size();
            if w > 0 && h > 0 {
                sheet = Some(Rect::of([at + space.min, at + space.max]));
            }
        }
        self.to.page.title = title;
        self.to.finish(sheet)
    }
}

/// The name of a wire, on the place of the wire that is next to it.
fn label(r: &Row, name: String, wires: &[Wire], up: bool) -> Label {
    let style = style(r);
    let text = at(r, "x", "y", up).unwrap_or(wires[0].from);
    let near = |w: &Wire| {
        let (d, v) = ((w.to - w.from).vec(), (text - w.from).vec());
        let long = d.x * d.x + d.y * d.y;
        let along = if long > 0.0 { ((d.x * v.x + d.y * v.y) / long).clamp(0.0, 1.0) } else { 0.0 };
        // Whole steps from the end of the wire, so that it stays on the grid.
        const GRID: f64 = 1_270_000.0;
        let length = long.sqrt();
        let steps = (along * length / GRID).round() * GRID;
        let along = if length > 0.0 { (steps / length).min(1.0) } else { 0.0 };
        step((w.from.vec() + d.scaled(along)).round())
    };
    let places = wires.iter().map(near);
    let place = places
        .min_by(|a, b| a.distance(text).total_cmp(&b.distance(text)))
        .expect("the wire has lines");
    let mut way = Way::Right.turned(turn(r.number("rotation")));
    if style.h_align == HAlign::Right {
        way = way.back();
    }
    let style = TextStyle { h_align: HAlign::Left, v_align: VAlign::Bottom, ..style };
    Label { kind: LabelKind::Local, name, at: place, way, direction: Direction::Passive, style }
}
