//! One sheet as a page.

use super::draw::{Artist, Thing};
use super::file::{Record, SheetFile, kind};
use super::harness::{self, Harnesses};
use super::look::{self, Fonts, Frame, STEP, from_top, nm, pen, points, raw, size, way};
use super::power;
use super::symbol::{Source, content, direction};
use ecad_import::lines::{Spots, cut, is_near, onto, segments, touches};

use crate::names;
use crate::props::Props;
use ecad_geom::{Color, Nm, Pt, pt};
use ecad_import::board::TitleBlock;
use ecad_import::schematic::{
    Area, Direction, Field, Flag, FlagShape, HAlign, Label, LabelKind, Page, Pen, Power, Sheet,
    SheetPin, TextStyle, VAlign, Way, Wire,
};
use ecad_import::{FrameLook, Level, Report, Symbols};
use ecad_project::bus;
use std::collections::{HashMap, HashSet};

/// What names on a sheet mean for the other sheets.
#[derive(Clone, Copy, Debug)]
pub struct Scope {
    pub ports: LabelKind,
    pub power: Power,
}

/// All that is needed to turn a sheet into a page.
pub struct Job<'a> {
    /// The name of its file, without the ending.
    pub name: &'a str,
    pub file: &'a SheetFile,
    pub scope: Scope,
    /// Turns names of values into variables, or into the values themselves.
    pub words: &'a dyn Fn(&str) -> String,
}

/// A page, and what it does not say itself.
#[derive(Clone, Debug, Default)]
pub struct Made {
    pub page: Page,
    /// For each part: the library of its footprint. Empty for power ports.
    pub libraries: Vec<String>,
    /// For each box: the files it stands for.
    pub files: Vec<Vec<String>>,
}

/// The size of a sheet, in 1/10000 mil, and that of the paper it is for.
fn sheet_size(p: &Props) -> ((f64, f64), Pt) {
    /// Altium's sheets are what a printer can reach. The paper is a little larger, in 0.1 mm.
    const SIZES: [(f64, f64, Nm, Nm); 18] = [
        (1150.0, 760.0, 2970, 2100),
        (1550.0, 1110.0, 4200, 2970),
        (2230.0, 1570.0, 5940, 4200),
        (3150.0, 2230.0, 8410, 5940),
        (4460.0, 3150.0, 11890, 8410),
        (950.0, 750.0, 2794, 2159),
        (1500.0, 950.0, 4318, 2794),
        (2000.0, 1500.0, 5588, 4318),
        (3200.0, 2000.0, 8636, 5588),
        (4200.0, 3200.0, 11176, 8636),
        (1100.0, 850.0, 2794, 2159),
        (1400.0, 850.0, 3556, 2159),
        (1700.0, 1100.0, 4318, 2794),
        (990.0, 790.0, 2794, 2159),
        (1540.0, 990.0, 4318, 2794),
        (2060.0, 1560.0, 5588, 4318),
        (3260.0, 2060.0, 8636, 5588),
        (4280.0, 3280.0, 11176, 8636),
    ];
    let custom = (raw(p, "CUSTOMX"), raw(p, "CUSTOMY"));
    if p.yes("USECUSTOMSHEET") && custom.0 > 0.0 && custom.1 > 0.0 {
        return (custom, pt(nm(custom.0), nm(custom.1)));
    }
    let style = p.int("SHEETSTYLE").and_then(|i| usize::try_from(i).ok()).unwrap_or(0);
    let (w, h, x, y) = SIZES.get(style).copied().unwrap_or(SIZES[0]);
    let (sheet, paper) = ((w * STEP, h * STEP), pt(x * 100_000, y * 100_000));
    if p.int("WORKSPACEORIENTATION") == Some(1) {
        return ((sheet.1, sheet.0), pt(paper.y, paper.x));
    }
    (sheet, paper)
}

/// What is around a sheet. Templates bring their own frame and title.
pub fn frame_look(file: &SheetFile) -> FrameLook {
    let none = Props::default();
    let p = file.of_kind(kind::SHEET).next().map_or(&none, |(_, r)| &r.props);
    let template = p.yes("SHOWTEMPLATEGRAPHICS")
        && file.records.iter().any(|r| file.owner(r).is_some_and(|o| o.kind == kind::TEMPLATE));
    FrameLook {
        border: p.yes("BORDERON"),
        title: p.yes("TITLEBLOCKON") && !template,
        margin: 5_080_000,
    }
}

/// Values a sheet has for itself, by their names in upper case.
pub fn parameters(file: &SheetFile) -> HashMap<String, String> {
    let own = file.of_kind(kind::PARAMETER).filter(|(_, r)| {
        // Those of parts and flags have an owner.
        r.owner.is_none()
    });
    own.map(|(_, r)| {
        let name = r.props.text("NAME").trim().to_uppercase();
        (name, content(r.props.text("TEXT")).to_owned())
    })
    .collect()
}

/// A net name, as one of several on a line if it is a bus.
pub fn label_name(text: &str, on_bus: bool) -> String {
    let name = names::net(text);
    if !on_bus || name.is_empty() || bus::is_bus(&name) {
        return name;
    }
    // KiCad wants to see that a bus is one.
    if name.contains([' ', '"']) {
        format!("{{\"{}\"}}", name.replace('"', ""))
    } else {
        format!("{{{name}}}")
    }
}

/// A port, as it lies on the sheet.
pub struct Port<'a> {
    pub props: &'a Props,
    pub start: Pt,
    pub end: Pt,
}

pub fn make(job: &Job, symbols: &mut Symbols, types: &mut Harnesses, report: &mut Report) -> Made {
    let none = Props::default();
    let sheet = job.file.of_kind(kind::SHEET).next().map_or(&none, |(_, r)| &r.props);
    let fonts = Fonts::read(sheet);
    let ((width, height), paper) = sheet_size(sheet);
    let mut frame = Frame::of_sheet(height);
    // Without a frame of ours it stands in the middle, or else in the corner with the title.
    let part = if frame_look(job.file).title { 1 } else { 2 };
    let room = |paper: Nm, sheet: f64| (paper - nm(sheet)).max(0) / part / (GRID / 2) * (GRID / 2);
    frame.at = pt(room(paper.x, width), room(paper.y, height));
    let mut maker = Maker {
        job,
        frame,
        fonts: &fonts,
        spots: Spots::default(),
        page: Page { name: job.name.to_owned(), size: paper, ..Page::default() },
        made: Made::default(),
        hot: Vec::new(),
        pins: HashMap::new(),
        keys: HashSet::new(),
    };
    maker.title();
    maker.parts(symbols, report);
    maker.power(symbols);
    maker.boxes();
    let mut lines = maker.lines(kind::WIRE, false);
    lines.extend(maker.lines(kind::BUS, true));
    let harness_lines = maker.lines(kind::HARNESS, true);
    maker.entries();
    let ports = maker.ports();
    let labels: Vec<(&Props, Pt)> = job
        .file
        .of_kind(kind::NET_LABEL)
        .map(|(_, r)| (&r.props, frame.location(&r.props)))
        .collect();
    harness::connect(&mut maker, &harness_lines, &lines, &ports, &labels, types, report);
    maker.place_ports(&ports, &mut lines, &harness_lines, report);
    maker.place_labels(&labels, &lines, &harness_lines);
    maker.join(lines, report);
    maker.page.wires.extend(harness_lines);
    maker.no_connects(report);
    maker.flags(report);
    maker.areas(report);
    maker.drawings(sheet, report);
    maker.page.boxes.retain(|b| !b.text.trim().is_empty() || b.fill.is_some() || b.pen.width >= 0);
    Made { page: maker.page, ..maker.made }
}

pub struct Maker<'a> {
    pub job: &'a Job<'a>,
    pub frame: Frame,
    pub fonts: &'a Fonts,
    /// Where things connect.
    pub spots: Spots,
    pub page: Page,
    made: Made,
    /// Places that connect to the middle of a wire too.
    hot: Vec<Pt>,
    /// How many pins are at a place.
    pins: HashMap<Pt, usize>,
    keys: HashSet<String>,
}

impl Maker<'_> {
    pub fn is_hot(&self, at: Pt) -> bool {
        self.hot.iter().any(|p| is_near(*p, at))
    }

    fn words(&self, text: &str) -> String {
        names::expression(text, self.job.words).unwrap_or_else(|| names::plain(text))
    }

    /// A key no other thing on the page has.
    fn key(&mut self, p: &Props, index: usize) -> String {
        let id = match p.text("UNIQUEID") {
            "" => format!("record {index}"),
            id => id.to_owned(),
        };
        let mut key = id.clone();
        for i in 2.. {
            if self.keys.insert(key.clone()) {
                break;
            }
            key = format!("{id} {i}");
        }
        key
    }

    fn title(&mut self) {
        let all = parameters(self.job.file);
        let text = |name: &str| all.get(name).map_or(String::new(), |t| self.words(t));
        let title = TitleBlock {
            title: text("TITLE"),
            date: text("DATE"),
            revision: text("REVISION"),
            company: text("COMPANYNAME"),
            comments: Vec::new(),
        };
        let number = text("SHEETNUMBER");
        self.page.title = title;
        self.page.number = number;
    }

    fn parts(&mut self, symbols: &mut Symbols, report: &mut Report) {
        let source = Source {
            file: self.job.file,
            fonts: self.fonts,
            frame: self.frame,
            global: self.job.words,
            library: false,
        };
        for (i, r) in self.job.file.of_kind(kind::COMPONENT) {
            let mut placed = source.part(i, symbols, report);
            placed.part.key = self.key(&r.props, i);
            for (_, at) in &placed.pins {
                let at = self.spots.snap(*at);
                *self.pins.entry(at).or_default() += 1;
                self.hot.push(at);
            }
            self.page.images.extend(placed.images);
            self.page.parts.push(placed.part);
            self.made.libraries.push(placed.footprint_library);
        }
    }

    fn power(&mut self, symbols: &mut Symbols) {
        for (i, r) in self.job.file.of_kind(kind::POWER_PORT) {
            let p = &r.props;
            if p.text("TEXT").trim().is_empty() {
                continue;
            }
            let at = self.spots.snap(self.frame.location(p));
            let style =
                TextStyle { color: look::color(p, "COLOR"), ..self.fonts.style(p.int("FONTID")) };
            // These connect sheets, but are no supplies.
            if p.yes("ISCROSSSHEETCONNECTOR") {
                self.page.labels.push(Label {
                    kind: LabelKind::Global,
                    name: names::net(p.text("TEXT")),
                    at,
                    way: way(p),
                    direction: Direction::Passive,
                    style,
                });
                continue;
            }
            self.hot.push(at);
            let (symbol, mut part) = power::port(p, &self.frame, style, self.job.scope.power);
            part.symbol = symbols.add(symbol);
            part.key = self.key(p, i);
            part.at = at;
            self.page.parts.push(part);
            self.made.libraries.push(String::new());
        }
    }

    /// Sheet symbols with their entries.
    fn boxes(&mut self) {
        let mut names: HashSet<String> = HashSet::new();
        for (i, r) in self.job.file.of_kind(kind::SHEET_SYMBOL) {
            let p = &r.props;
            let (x, y) = size(p, "LOCATION.X", "LOCATION.Y");
            let (w, h) = size(p, "XSIZE", "YSIZE");
            let (at, far) = (self.frame.pt((x, y)), self.frame.pt((x + w, y - h)));
            let part = |kind| self.job.file.parts(i).find(move |(_, r)| r.kind == kind);
            let files = part(kind::SHEET_FILE).map_or("", |(_, r)| r.props.text("TEXT"));
            let files: Vec<String> =
                files.split(';').map(|f| f.trim().to_owned()).filter(|f| !f.is_empty()).collect();
            let field = |found: Option<(usize, &Record)>, place: Pt| {
                let Some((_, r)) = found else {
                    return Field { at: place, hidden: true, ..Field::default() };
                };
                let (vertical, style) = self.fonts.placed(&r.props);
                let hidden = r.props.yes("ISHIDDEN");
                let at = self.frame.location(&r.props);
                let value = r.props.text("TEXT").trim().to_owned();
                Field { value, at, vertical, style, hidden, ..Field::default() }
            };
            let mut name = field(part(kind::SHEET_NAME), at);
            if name.value.is_empty() {
                name.value = files.first().map_or("Sheet", |f| stem(names::file_of(f))).to_owned();
            }
            // Slashes separate the sheets in the names of nets.
            name.value = name.value.replace('/', "_");
            let first = name.value.clone();
            for n in 2.. {
                if names.insert(name.value.to_lowercase()) {
                    break;
                }
                name.value = format!("{first}_{n}");
            }
            let mut pins: Vec<SheetPin> = Vec::new();
            for (_, r) in self.job.file.parts(i).filter(|(_, r)| r.kind == kind::SHEET_ENTRY) {
                let e = &r.props;
                let along = from_top(e);
                let (side, place) = match e.int("SIDE").unwrap_or(0) {
                    1 => (Way::Right, (x + w, y - along)),
                    2 => (Way::Up, (x + along, y)),
                    3 => (Way::Down, (x + along, y - h)),
                    _ => (Way::Left, (x, y - along)),
                };
                let place = self.spots.snap(self.frame.pt(place));
                self.hot.push(place);
                let style = TextStyle {
                    color: look::color(e, "TEXTCOLOR"),
                    ..self.fonts.style(e.int("TEXTFONTID"))
                };
                pins.push(SheetPin {
                    name: port_name(e),
                    at: place,
                    side,
                    direction: direction(e),
                    style,
                });
            }
            let mut pen = pen(p);
            pen.color = look::color(p, "COLOR");
            let sheet = Sheet {
                key: String::new(),
                page: usize::MAX,
                name,
                file: field(part(kind::SHEET_FILE), pt(at.x, far.y)),
                at,
                size: far - at,
                pen,
                fill: p.yes("ISSOLID").then(|| pale(look::solid(p))),
                pins,
            };
            let key = self.key(p, i);
            self.page.sheets.push(Sheet { key, ..sheet });
            self.made.files.push(files);
        }
    }

    fn lines(&mut self, kind: i64, bus: bool) -> Vec<Wire> {
        let mut out = Vec::new();
        for (_, r) in self.job.file.of_kind(kind) {
            let all: Vec<Pt> =
                points(&r.props).iter().map(|q| self.spots.snap(self.frame.pt(*q))).collect();
            // The usual wires look as they do everywhere here.
            let color = look::color(&r.props, "COLOR").filter(|_| kind != kind::HARNESS);
            let style = pen(&r.props).style;
            out.extend(segments(&all, bus, Pen { width: 0, style, color }));
        }
        out
    }

    fn entries(&mut self) {
        for (_, r) in self.job.file.of_kind(kind::BUS_ENTRY) {
            let from = self.spots.snap(self.frame.location(&r.props));
            let to = self.frame.pt(size(&r.props, "CORNER.X", "CORNER.Y"));
            let to = self.spots.snap(to);
            if from != to {
                let pen = Pen { width: 0, ..Pen::default() };
                self.page.entries.push(Wire { from, to, bus: false, pen });
                self.hot.extend([from, to]);
            }
        }
    }

    fn ports<'b>(&mut self) -> Vec<Port<'b>>
    where
        Self: 'b,
    {
        let mut out = Vec::new();
        let file: &SheetFile = self.job.file;
        for (_, r) in file.of_kind(kind::PORT) {
            let p = &r.props;
            let (x, y) = size(p, "LOCATION.X", "LOCATION.Y");
            let w = raw(p, "WIDTH");
            let vertical = p.int("STYLE").is_some_and(|s| s >= 4);
            let end = if vertical { (x, y + w) } else { (x + w, y) };
            let (start, end) = (self.frame.pt((x, y)), self.frame.pt(end));
            let known = |q| self.spots.find(q).unwrap_or(q);
            out.push(Port { props: p, start: known(start), end: known(end) });
        }
        out
    }

    fn place_ports(
        &mut self,
        ports: &[Port],
        lines: &mut Vec<Wire>,
        harnesses: &[Wire],
        report: &mut Report,
    ) {
        let mut extra = Vec::new();
        for (i, port) in ports.iter().enumerate() {
            let connected = |at: Pt| {
                let line = lines.iter().chain(harnesses).find(|w| touches(w, at));
                let other = self.hot.contains(&at)
                    || ports
                        .iter()
                        .enumerate()
                        .any(|(j, o)| i != j && (is_near(o.start, at) || is_near(o.end, at)));
                (line.is_some() || other, line.is_some_and(|w| w.bus))
            };
            let (start, end) = (connected(port.start), connected(port.end));
            let at_start = start.0 || !end.0;
            let vertical = port.start.x == port.end.x;
            let way = match (vertical, at_start) {
                (false, true) => Way::Right,
                (false, false) => Way::Left,
                (true, true) => Way::Up,
                (true, false) => Way::Down,
            };
            if start.0 && end.0 {
                let bus = start.1 || end.1;
                extra.extend(segments(&[port.start, port.end], bus, Pen::default()));
            }
            if !start.0 && !end.0 {
                let text = "Ports that are not connected to anything";
                report.item(
                    Level::Info,
                    text,
                    format!("{} on {}", port_name(port.props), self.job.name),
                );
            }
            let style = TextStyle {
                color: look::color(port.props, "TEXTCOLOR"),
                ..self.fonts.style(port.props.int("FONTID"))
            };
            self.page.labels.push(Label {
                kind: self.job.scope.ports,
                name: port_name(port.props),
                at: if at_start { port.start } else { port.end },
                way,
                direction: direction(port.props),
                style,
            });
        }
        lines.extend(extra);
    }

    fn place_labels(&mut self, labels: &[(&Props, Pt)], lines: &[Wire], harnesses: &[Wire]) {
        for (p, at) in labels {
            // Harnesses have their own way of naming.
            if harnesses.iter().any(|w| touches(w, *at)) {
                continue;
            }
            let line = lines.iter().find(|w| touches(w, *at));
            let name = label_name(p.text("TEXT"), line.is_some_and(|w| w.bus));
            if name.is_empty() {
                continue;
            }
            let at = line.map_or(*at, |w| {
                let ends = [w.from, w.to].into_iter().find(|e| is_near(*e, *at));
                ends.unwrap_or_else(|| onto(w, *at))
            });
            // On a slanted wire the place may be next to it by a hair.
            if line.is_some_and(|w| !w.has(at)) {
                self.hot.push(at);
            }
            self.page.labels.push(Label {
                kind: LabelKind::Local,
                name,
                at,
                way: label_way(p),
                direction: Direction::Passive,
                style: TextStyle {
                    color: look::color(p, "COLOR"),
                    ..self.fonts.style(p.int("FONTID"))
                },
            });
        }
    }

    /// Makes sure that everything that connects does so for KiCad too: at the ends of wires.
    fn join(&mut self, lines: Vec<Wire>, report: &mut Report) {
        let marks: Vec<Pt> = self
            .job
            .file
            .of_kind(kind::JUNCTION)
            .map(|(_, r)| self.frame.location(&r.props))
            .map(|p| self.spots.find(p).unwrap_or(p))
            .collect();
        let (buses, wires): (Vec<Wire>, Vec<Wire>) = lines.into_iter().partition(|w| w.bus);
        let ends = |all: &[Wire]| all.iter().flat_map(|w| [w.from, w.to]).collect::<Vec<Pt>>();
        let mut at = ends(&wires);
        // Wires can end on a bus without the short slanted line KiCad has there.
        let bare = at.iter().any(|p| {
            buses.iter().any(|b| touches(b, *p)) && !self.page.entries.iter().any(|e| e.has(*p))
        });
        if bare {
            let text = "Wires that end on a bus are connected to it by their names only";
            report.item(Level::Info, text, self.job.name);
        }
        at.extend(&self.hot);
        at.extend(&marks);
        let wires = cut(wires, &at);
        let mut at = ends(&buses);
        at.extend(&marks);
        let buses = cut(buses, &at);

        for (all, pins) in [(&wires, true), (&buses, false)] {
            let mut count: HashMap<Pt, usize> = HashMap::new();
            ends(all).into_iter().for_each(|p| *count.entry(p).or_default() += 1);
            if pins {
                let mut hot = self.hot.clone();
                hot.sort_by_key(|p| (p.x, p.y));
                hot.dedup();
                for p in hot {
                    count.entry(p).and_modify(|n| *n += 1);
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

    fn no_connects(&mut self, report: &mut Report) {
        let mut ends: HashMap<Pt, usize> = HashMap::new();
        for w in &self.page.wires {
            *ends.entry(w.from).or_default() += 1;
            *ends.entry(w.to).or_default() += 1;
        }
        let mut seen = HashSet::new();
        for (_, r) in self.job.file.of_kind(kind::NO_ERC) {
            let p = &r.props;
            if p.has("ISACTIVE") && !p.yes("ISACTIVE") {
                continue;
            }
            let at = self.frame.location(p);
            let at = self.spots.find(at).unwrap_or(at);
            let all = !p.has("SUPPRESSALL") || p.yes("SUPPRESSALL");
            let pins = self.pins.get(&at).copied().unwrap_or(0);
            let ends = ends.get(&at).copied().unwrap_or(0);
            let free = (pins == 1 && ends == 0) || (pins == 0 && ends == 1);
            if all && free {
                if seen.insert(at) {
                    self.page.no_connects.push(at);
                }
            } else {
                let text = "Marks that switch checks off at one place are left out where something is connected";
                report.item(Level::Info, text, self.job.name);
            }
        }
    }

    /// Parameter sets, which give nets a class, among others.
    fn flags(&mut self, report: &mut Report) {
        for (i, r) in self.job.file.of_kind(kind::PARAMETER_SET) {
            let p = &r.props;
            let at = self.frame.location(p);
            let at = self.spots.find(at).unwrap_or(at);
            let line = self.page.wires.iter().find(|w| touches(w, at));
            let at = line.map_or(at, |w| onto(w, at));
            let mut way = [Way::Down, Way::Right, Way::Up, Way::Left][way(p) as usize];
            // The mark stands at a right angle to where its text goes, and best to its wire too.
            if line
                .is_some_and(|w| Way::of(w.to - w.from).is_vertical() == way.left().is_vertical())
            {
                way = way.left();
            }
            let mut fields = Vec::new();
            for (_, r) in self.job.file.parts(i).filter(|(_, r)| r.kind == kind::PARAMETER) {
                let q = &r.props;
                let name = q.text("NAME").trim();
                let value = content(q.text("TEXT"));
                let name = match name.to_uppercase().as_str() {
                    "CLASSNAME" => "Netclass",
                    "RULE" => {
                        let text = "Design rules set on wires in the schematic are not carried over. Those the board already has are";
                        let mut parts = value.split(['¦', '\u{8e}', '|']);
                        let what = parts.find_map(|p| p.strip_prefix("NAME="));
                        report.item(Level::Lost, text, what.unwrap_or("Rule"));
                        continue;
                    }
                    _ => name,
                };
                let (vertical, style) = self.fonts.placed(q);
                fields.push(Field {
                    name: name.to_owned(),
                    value: self.words(value),
                    at: if q.has("LOCATION.X") { self.frame.location(q) } else { at },
                    vertical,
                    style,
                    hidden: q.yes("ISHIDDEN"),
                    show_name: q.yes("SHOWNAME"),
                });
            }
            let name = p.text("NAME").trim();
            if !name.is_empty() {
                fields.push(Field {
                    name: "Label".to_owned(),
                    value: names::plain(name),
                    at: at + way.left().point(3_810_000),
                    style: TextStyle {
                        h_align: HAlign::Center,
                        v_align: VAlign::Center,
                        ..TextStyle::default()
                    },
                    ..Field::default()
                });
            }
            let length = 2_540_000;
            self.page.flags.push(Flag { at, way, shape: FlagShape::Round, length, fields });
        }
    }

    /// Blankets and compile masks.
    fn areas(&mut self, report: &mut Report) {
        for (_, r) in self.job.file.all(|r| matches!(r.kind, kind::BLANKET | kind::COMPILE_MASK)) {
            let p = &r.props;
            let mask = r.kind == kind::COMPILE_MASK;
            let mut corners: Vec<Pt> = points(p).iter().map(|q| self.frame.pt(*q)).collect();
            if corners.len() < 3 {
                let (a, b) = (
                    self.frame.pt(size(p, "LOCATION.X", "LOCATION.Y")),
                    self.frame.pt(size(p, "CORNER.X", "CORNER.Y")),
                );
                corners = vec![a, pt(b.x, a.y), b, pt(a.x, b.y)];
            }
            if corners.first() != corners.last() {
                corners.extend(corners.first().copied());
            }
            if mask {
                let text = "Compile masks became areas whose parts are not fitted. Wires in them still connect";
                report.item(Level::Changed, text, self.job.name);
            }
            self.page.areas.push(Area {
                corners,
                pen: Pen { width: 0, ..pen(p) },
                not_in_bom: mask,
                not_on_board: mask,
                not_fitted: mask,
            });
        }
    }

    /// Everything without a meaning for the circuit.
    fn drawings(&mut self, sheet: &Props, report: &mut Report) {
        let template = sheet.yes("SHOWTEMPLATEGRAPHICS");
        let words = |s: &str| self.words(s);
        let artist = Artist {
            fonts: self.fonts,
            images: &self.job.file.images,
            in_symbol: false,
            words: &words,
            place: self.job.name,
        };
        let mut things = Vec::new();
        for r in &self.job.file.records {
            match self.job.file.owner(r).map(|o| o.kind) {
                None => {}
                Some(kind::TEMPLATE) if template => {}
                Some(_) => continue,
            }
            things.extend(artist.draw(r, &self.frame, report).unwrap_or_default());
        }
        for t in things {
            match t {
                Thing::Figure(f) => self.page.figures.push(f),
                Thing::Text(t) => self.page.texts.push(t),
                Thing::Box(b) => self.page.boxes.push(b),
                Thing::Image(i) => self.page.images.push(i),
            }
        }
    }
}

/// The name of a port or an entry. Those of harnesses stand for all their nets.
pub fn port_name(p: &Props) -> String {
    let name = names::net(p.text("NAME"));
    match p.text("HARNESSTYPE").trim() {
        "" => name,
        kind => harness::bus_name(&name, kind),
    }
}

/// A file name without its ending.
pub fn stem(name: &str) -> &str {
    let ending = name.len().saturating_sub(".SchDoc".len());
    match name.get(ending..) {
        Some(e) if e.eq_ignore_ascii_case(".SchDoc") => &name[..ending],
        _ => name,
    }
}

/// Where the text of a net label goes from its place.
fn label_way(p: &Props) -> Way {
    let held = p.int("JUSTIFICATION").unwrap_or(0).clamp(0, 8) % 3;
    let way = way(p);
    if held == 2 { way.back() } else { way }
}

/// Altium's green and yellow boxes, light enough to read what is in them on any theme.
fn pale(c: Color) -> Color {
    let Color([r, g, b, a]) = c;
    Color([r, g, b, a.min(64)])
}

/// 100 mil.
pub const GRID: Nm = 2_540_000;
