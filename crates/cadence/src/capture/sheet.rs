//! Turns one page of OrCAD Capture into a page of a schematic.

use super::design::{Design, Page, Scope};
use super::look::{self, Drawing, Thing, beside, color, is_made_up, net_name, pen, place};
use super::records::{Block, Graphic, PinAt, Shown, Turned};
use super::shelf::{Found, Shelf, hidden, value};
use ecad_geom::{Pt, pt};
use ecad_import::letters::plain;
use ecad_import::lines::touches;
use ecad_import::schematic::{
    Direction, Field, Label, LabelKind, Page as Sheet, Sheet as SheetBox, SheetPin, Symbol, Text,
    VAlign, Way, Wire,
};
use ecad_import::{Builder, Level, Port, Report, Symbols};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How the names of nets are written. Capture does not tell small letters from capital ones. Names
/// that only differ in their numbers are written alike, since they can be those of a bus.
#[derive(Default)]
pub struct Names(HashMap<String, String>);

/// A name without the number or range at its end.
fn base(name: &str) -> &str {
    let name = name.split_once('[').map_or(name, |n| n.0);
    name.trim_end_matches(|c: char| c.is_ascii_digit())
}

impl Names {
    /// The way each name is written most often.
    pub fn of(designs: &[Design]) -> Names {
        let mut count: BTreeMap<String, usize> = BTreeMap::new();
        let mut add = |name: &str| *count.entry(base(&net_name(name)).to_owned()).or_default() += 1;
        for page in designs.iter().flat_map(|d| &d.folders).flat_map(|f| &f.pages) {
            page.wires.iter().flat_map(|w| &w.aliases).for_each(|a| add(&a.name));
            let signs = [&page.ports, &page.powers, &page.links];
            signs.into_iter().flatten().for_each(|g| add(&g.name));
            let pins = page.blocks.iter().flat_map(|b| &b.symbol.pins);
            pins.for_each(|p| add(&p.name));
        }
        let mut best: HashMap<String, (usize, String)> = HashMap::new();
        for (name, n) in count {
            let known = best.entry(name.to_lowercase()).or_default();
            if n > known.0 {
                *known = (n, name);
            }
        }
        Names(best.into_iter().map(|(k, (_, name))| (k, name)).collect())
    }

    pub fn get(&self, name: &str) -> String {
        let name = net_name(name);
        let base = base(&name);
        let known = self.0.get(&base.to_lowercase());
        known.map_or(name.clone(), |k| format!("{k}{}", &name[base.len()..]))
    }
}

/// What the symbols of a page are.
#[derive(Default)]
pub struct Placements {
    pub parts: Vec<Option<Found>>,
    powers: Vec<(Found, Pt)>,
}

impl Placements {
    pub fn find(page: &Page, shelf: &mut Shelf, symbols: &mut Symbols) -> Placements {
        Placements {
            parts: page.parts.iter().map(|p| shelf.part(p, symbols)).collect(),
            powers: page.powers.iter().map(|g| shelf.power(g, symbols)).collect(),
        }
    }
}

pub struct Job<'a> {
    pub design: &'a Design,
    pub page: &'a Page,
    pub title: &'a str,
    pub shelf: &'a Shelf<'a>,
    pub symbols: &'a [Symbol],
    pub placements: &'a Placements,
    pub names: &'a Names,
    /// How far a name on a port or an off-page connector reaches.
    pub kind: &'a dyn Fn(&str) -> LabelKind,
    /// The page a block stands for.
    pub target: &'a dyn Fn(&Block) -> Option<usize>,
    /// The first use of the page.
    pub scope: Option<&'a Scope>,
}

/// What ports and pins say about the direction of a net.
pub fn direction(kind: u32) -> Direction {
    match kind {
        0 => Direction::Input,
        1 => Direction::Bidirectional,
        2 | 3 | 6 => Direction::Output,
        5 => Direction::TriState,
        _ => Direction::Passive,
    }
}

/// Values that say something about Capture, not about the part.
const BOOKKEEPING: [&str; 13] = [
    "Part Reference",
    "Reference",
    "Name",
    "Graphic",
    "Implementation",
    "Implementation Type",
    "Implementation Path",
    "Source Library",
    "Source Package",
    "Source Part",
    "Power Pins Visible",
    "PCB Footprint",
    "Value",
];

/// Whether a property is only about Capture and is not known by another name here.
pub fn is_bookkeeping(name: &str) -> bool {
    let is_known = ["Value", "PCB Footprint"].iter().any(|n| n.eq_ignore_ascii_case(name));
    !is_known && BOOKKEEPING.iter().any(|b| b.eq_ignore_ascii_case(name))
}

/// Whether a property says that its part is not on the finished board.
fn is_left_out(name: &str, value: &str) -> bool {
    let word =
        |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let (name, value) = (word(name), word(value));
    const NOT: [&str; 9] = [
        "notfitted",
        "dnp",
        "dni",
        "dnf",
        "donotpopulate",
        "donotinstall",
        "donotfit",
        "nofit",
        "nopop",
    ];
    const YES: [&str; 5] = ["yes", "true", "y", "1", "x"];
    const NO: [&str; 7] = ["ni", "no", "false", "n", "0", "notinstalled", "notfitted"];
    let is_not = |s: &str| NOT.contains(&s);
    if is_not(&value) {
        return true;
    }
    if is_not(&name) {
        return YES.contains(&value.as_str());
    }
    let asks = ["installed", "installedcomponent", "installedcomponents", "installedproperty"];
    (asks.contains(&name.as_str()) || matches!(name.as_str(), "fitted" | "populate" | "populated"))
        && NO.contains(&value.as_str())
}

struct Maker<'a> {
    job: &'a Job<'a>,
    to: Builder<'a>,
    /// Marks for pins without a connection.
    open: Vec<Pt>,
}

/// What the page looks like here. `None` in its boxes if they are only drawn.
pub fn draw(job: &Job, report: &mut Report) -> Sheet {
    let to = Builder::new(job.title, job.symbols, report);
    let mut m = Maker { job, to, open: Vec::new() };
    m.parts();
    m.powers();
    m.ports();
    m.blocks();
    m.wires();
    m.graphics();
    m.title();
    let mut page = m.to.page;
    page.number = job.page.number().map(|n| n.to_string()).unwrap_or_default();
    let paper = &job.page.paper;
    let unit = if paper.metric { 1_000.0 } else { 25_400.0 };
    let long = |v: u32| (f64::from(v) * unit / 1e5).round().clamp(1_000.0, 20_000.0) as i32;
    page.size = pt(long(paper.width) * 100_000, long(paper.height) * 100_000);
    page
}

impl Maker<'_> {
    /// A value beside its owner, whose corner is at `at`.
    fn shown(&self, name: &str, value: &str, shown: &Shown, at: Pt, usual: usize) -> Field {
        let (at, vertical, style) = beside(&self.job.design.settings, shown, at, usual);
        Field {
            name: name.to_owned(),
            value: value.to_owned(),
            at,
            vertical,
            style,
            hidden: !shown.is_visible(),
            show_name: shown.shows_name(),
        }
    }

    fn mark(&mut self, pins: &[PinAt]) {
        let open = pins.iter().filter(|p| p.no_connect && p.id == 0 && p.net == 0);
        self.open.extend(open.map(|p| place(p.at)));
    }

    fn parts(&mut self) {
        let page = self.job.page;
        for (part, found) in page.parts.iter().zip(&self.job.placements.parts) {
            let own = self.job.scope.and_then(|s| s.parts.get(&part.id));
            let reference = own.map(|u| u.reference.trim()).unwrap_or_default();
            let reference = if reference.is_empty() { part.reference.trim() } else { reference };
            let reference = if reference.is_empty() { "?" } else { reference };
            let Some(found) = found else {
                let text = "Parts whose symbol is not in the file";
                self.to.report.item(Level::Lost, text, format!("{reference} ({})", part.symbol));
                continue;
            };
            let drawn = self.job.shelf.drawing(found.drawn);
            let package = found.package.map(|p| self.job.shelf.package(p));
            // Later ones count more.
            let mut props: Vec<(&str, &str)> = Vec::new();
            let of_package = package.map(|p| p.props.as_slice()).unwrap_or_default();
            let of_use = own.map(|u| u.props.as_slice()).unwrap_or_default();
            for (name, value) in
                [&drawn.props, of_package, &part.props, of_use].into_iter().flatten()
            {
                match props.iter_mut().find(|p| p.0.eq_ignore_ascii_case(name)) {
                    Some(p) => p.1 = value,
                    None => props.push((name, value)),
                }
            }
            let of = |name: &str| {
                let found = props.iter().find(|p| p.0.eq_ignore_ascii_case(name));
                found.map_or("", |p| p.1.trim())
            };
            let base = part.symbol.rsplit_once('.').map_or(part.symbol.as_str(), |n| n.0);
            let name = package.map_or(base, |p| &p.name);
            let values = [value(of_use, "Value"), &part.value, of("Value"), name];
            let text = values.into_iter().find(|v| !v.trim().is_empty()).unwrap_or_default();
            let footprint = [of("PCB Footprint"), package.map_or("", |p| p.footprint.trim())];
            let footprint = footprint.into_iter().find(|f| !f.is_empty()).unwrap_or_default();

            let at = place(part.at);
            let look = |names: &[&str]| part.shown.iter().find(|s| names.iter().any(|n| s.is(n)));
            let field = |name: &str, value: &str, theirs: &[&str], usual: usize| match look(theirs)
            {
                Some(s) => self.shown(name, value, s, part.at, usual),
                None => hidden(name, value, at),
            };
            let names = ["Part Reference", "Reference"];
            let mut fields = vec![
                field("Reference", reference, &names, look::PART),
                field("Value", &plain(text), &["Value"], look::VALUE),
                field("Footprint", footprint, &["PCB Footprint"], look::PROPERTY),
                field("Datasheet", &plain(of("Datasheet")), &["Datasheet"], look::PROPERTY),
                field("Description", &plain(of("Description")), &["Description"], look::PROPERTY),
            ];
            let mut left_out = is_left_out("Value", text);
            for (name, value) in &props {
                let value = value.trim();
                // Empty places of a template.
                let is_unset = value.is_empty() || value.trim_matches(['<', '>']) == *name;
                let is_known = fields.iter().any(|f| f.name.eq_ignore_ascii_case(name));
                let is_theirs = BOOKKEEPING.iter().any(|b| b.eq_ignore_ascii_case(name));
                if is_unset
                    || is_known
                    || (is_theirs && look(&[name]).is_none_or(|s| !s.is_visible()))
                {
                    continue;
                }
                left_out |= is_left_out(name, value);
                let name =
                    if name.eq_ignore_ascii_case("Footprint") { "OrCAD Footprint" } else { name };
                fields.push(field(name, &plain(value), &[name], look::PROPERTY));
            }
            let is_drawing = part.pins.is_empty() && footprint.is_empty();
            let p = self.to.add(&part.id.to_string(), found.placed(part.at, part.turned), fields);
            (p.not_on_board, p.not_in_positions) = (is_drawing, is_drawing);
            p.not_fitted = left_out;
            if left_out {
                let text = "Parts are marked as not fitted because one of their properties says so";
                self.to.report.item(Level::Info, text, reference);
            }
            self.pictures(drawn, part.at, part.turned);
            self.mark(&part.pins);
        }
    }

    /// Pictures in symbols, which only sheets can have here.
    fn pictures(&mut self, drawn: &super::symbol::Symbol, at: Pt, turned: Turned) {
        let settings = &self.job.design.settings;
        let mut drawing = Drawing { settings, color: None, upright: false, things: Vec::new() };
        drawing.add(&drawn.items, Pt::default());
        let (a, b) = drawn.frame();
        for thing in drawing.things {
            let Thing::Picture(from, to, data) = thing else { continue };
            let size = place(b - a);
            let corners = [from, to].map(|p| place(at) + turned.apply(p, size));
            self.picture(corners[0], corners[1], &data, turned != Turned::default());
            let text = "Pictures inside of symbols are on the sheet now, where their part is";
            self.to.report.item(Level::Changed, text, drawn.name.as_str());
        }
    }

    fn picture(&mut self, a: Pt, b: Pt, data: &[u8], is_turned: bool) {
        let at = pt(a.x.min(b.x), a.y.min(b.y));
        let size = ((a.x - b.x).saturating_abs(), (a.y - b.y).saturating_abs());
        let file = super::picture::file(data);
        self.to.image(at, size, file.as_deref().unwrap_or(data), is_turned);
    }

    fn powers(&mut self) {
        let page = self.job.page;
        for (g, (found, corner)) in page.powers.iter().zip(&self.job.placements.powers) {
            let name = self.job.names.get(&g.name);
            let placed = found.placed(*corner, g.turned);
            let value = match g.shown.iter().find(|s| s.is("Name")) {
                Some(s) => self.shown("Value", &name, s, *corner, look::PROPERTY),
                None => hidden("Value", &name, placed.at),
            };
            let fields = vec![
                hidden("Reference", "#PWR", placed.at),
                Field { show_name: false, ..value },
                hidden("Footprint", "", placed.at),
                hidden("Datasheet", "", placed.at),
                hidden("Description", &format!("Power symbol for the net {name}"), placed.at),
            ];
            self.to.add(&g.id.to_string(), placed, fields);
        }
    }

    fn ports(&mut self) {
        let page = self.job.page;
        for g in page.ports.iter().chain(&page.links) {
            let name = self.job.names.get(&g.name);
            if name.is_empty() {
                let text = "Ports without a name are left out";
                self.to.report.item(Level::Info, text, self.job.title);
                continue;
            }
            let tip = self.job.shelf.tip(g);
            self.to.port(&Port {
                kind: (self.job.kind)(&name),
                at: place(tip),
                way: self.way(g, tip),
                direction: self.job.shelf.kind(g).map_or(Direction::Bidirectional, direction),
                style: {
                    let shown = g.shown.iter().find(|s| s.is("Name"));
                    let font = shown.map_or(0, |s| s.font);
                    let mut style = self.job.design.settings.style(font, look::PROPERTY);
                    style.color = color(g.color);
                    style
                },
                name,
            });
        }
    }

    /// Where the name of a port goes: away from the wire.
    fn way(&self, g: &Graphic, tip: Pt) -> Way {
        let wires = || self.job.page.wires.iter();
        let ends = wires().filter_map(|w| {
            let is = |p: Pt| p == tip;
            if is(w.from) { Some(w.to) } else { is(w.to).then_some(w.from) }
        });
        let mut ends = ends.filter(|p| *p != tip);
        if let (Some(end), None) = (ends.next(), ends.next()) {
            return Way::of(tip - end);
        }
        let (a, b) = self.job.shelf.space(g);
        Way::of(pt((a.x + b.x) / 2, (a.y + b.y) / 2) - tip)
    }

    fn blocks(&mut self) {
        let page = self.job.page;
        let mut names: HashSet<String> = HashSet::new();
        for b in &page.blocks {
            let (near, far) = b.symbol.frame();
            let size = far - near;
            let turned = if b.turned.quarters & 1 == 1 { pt(size.y, size.x) } else { size };
            let (at, end) = (b.at, b.at + turned);
            self.mark(&b.pins);
            let own = [&b.reference, &b.folder, &b.name].into_iter();
            let own = own.map(|n| n.trim()).find(|n| !n.is_empty()).unwrap_or("Block");
            let own = plain(own).replace('/', "-");
            let mut name = own.clone();
            for i in 2.. {
                if names.insert(name.to_lowercase()) {
                    break;
                }
                name = format!("{own} {i}");
            }
            let Some(target) = (self.job.target)(b) else {
                let text = "Blocks that lead back to a sheet above them are left out";
                self.to.report.item(Level::Changed, text, format!("{name} on {}", self.job.title));
                continue;
            };
            let look = |names: &[&str]| b.shown.iter().find(|s| names.iter().any(|n| s.is(n)));
            let head = match look(&["Reference", "Part Reference"]) {
                Some(s) => self.shown("", &name, s, at, look::PART),
                None => Field { hidden: true, ..hidden("", &name, place(at)) },
            };
            let file = match look(&["Value"]) {
                Some(s) => self.shown("", "", s, at, look::VALUE),
                None => hidden("", "", place(pt(at.x, end.y))),
            };
            let mut pins = Vec::new();
            for p in &b.pins {
                let Some(lead) = b.symbol.pins.iter().find(|l| l.slot == p.slot) else { continue };
                let sides = [
                    (p.at.x - at.x, Way::Left),
                    (end.x - p.at.x, Way::Right),
                    (p.at.y - at.y, Way::Up),
                    (end.y - p.at.y, Way::Down),
                ];
                let side = sides.into_iter().min_by_key(|(d, _)| d.abs());
                let mut style = self.job.design.settings.style(0, look::PROPERTY);
                style.color = color(b.color);
                pins.push(SheetPin {
                    name: self.job.names.get(&lead.name),
                    at: self.to.pin(place(p.at)),
                    side: side.map_or(Way::Left, |s| s.1),
                    direction: direction(lead.kind),
                    style,
                });
            }
            let sheet = SheetBox {
                key: b.id.to_string(),
                page: target,
                name: Field { show_name: false, ..head },
                file: Field { show_name: false, ..file },
                at: place(at),
                size: place(turned),
                pen: pen(0, 0, color(b.color)),
                fill: None,
                pins,
            };
            self.to.page.sheets.push(sheet);
        }
    }

    fn wires(&mut self) {
        let page = self.job.page;
        let line = |w: &super::records::Wire| Wire {
            from: place(w.from),
            to: place(w.to),
            bus: w.bus,
            pen: pen(w.style, w.width, color(w.color)),
        };
        for e in &page.entries {
            let (from, to) = (place(e.from), place(e.to));
            let pen = pen(0, 0, color(e.color));
            self.to.page.entries.push(Wire { from, to, bus: false, pen });
        }
        let own: Vec<(u32, Wire)> = page
            .wires
            .iter()
            .filter(|w| w.from != w.to)
            .map(|w| {
                let mut wire = line(w);
                if w.bus {
                    wire.pen.width = 0;
                }
                (w.net, wire)
            })
            .collect();
        let dots = crossings(&own);
        self.to.join(own.iter().map(|w| w.1).collect(), &dots);

        let mut labels = Vec::new();
        for w in &page.wires {
            for a in &w.aliases {
                let name = self.job.names.get(&a.name);
                if name.is_empty() {
                    continue;
                }
                let mut style = self.job.design.settings.style(a.font, look::ALIAS);
                style.color = color(a.color);
                labels.push(Label {
                    kind: LabelKind::Local,
                    name,
                    at: nearest(&line(w), place(a.at)),
                    way: if a.quarters & 1 == 1 { Way::Up } else { Way::Right },
                    direction: Direction::Passive,
                    style,
                });
            }
        }
        self.to.name(labels);

        // What the file calls a net if nothing on the page says so.
        let mut nets: BTreeMap<u32, Vec<Wire>> = BTreeMap::new();
        own.iter().for_each(|(net, w)| nets.entry(*net).or_default().push(*w));
        let named = |net: &u32| {
            let own = page.nets.iter().find(|n| n.0 == *net && !is_made_up(&n.1));
            own.map(|n| self.job.names.get(&n.1))
        };
        let names: Vec<(String, Vec<Wire>)> =
            nets.iter().filter_map(|(net, all)| Some((named(net)?, all.clone()))).collect();
        self.to.name_unseen(names);
        let made_up = |net: &u32| named(net).unwrap_or_else(|| format!("N{net}"));
        let all: Vec<(String, Vec<Wire>)> =
            nets.iter().map(|(net, all)| (made_up(net), all.clone())).collect();
        self.to.hold_together(&all);
        let open = std::mem::take(&mut self.open);
        self.to.leave_open(&open);
    }

    fn graphics(&mut self) {
        let settings = &self.job.design.settings;
        for g in &self.job.page.graphics {
            let Some(drawn) = &g.drawing else { continue };
            let color = color(g.color);
            let upright = g.turned.quarters & 1 == 1;
            let mut drawing = Drawing { settings, color, upright, things: Vec::new() };
            drawing.add(&drawn.items, Pt::default());
            self.things(drawing.things);
        }
        if !self.job.page.markers.is_empty() {
            let text = "Marks from the design check of OrCAD are left out";
            self.to.report.item(Level::Info, text, self.job.title);
        }
    }

    fn things(&mut self, things: Vec<Thing>) {
        for thing in things {
            match thing {
                Thing::Figure(f) => self.to.page.figures.push(f),
                Thing::Text(t) => self.to.page.texts.push(t),
                Thing::Picture(a, b, data) => self.picture(a, b, &data, false),
            }
        }
    }

    /// The box with the title is drawn as it was. What it says is in the values of the page.
    fn title(&mut self) {
        let (page, settings) = (self.job.page, &self.job.design.settings);
        for g in &page.titles {
            let drawn = self.job.shelf.named(&g.symbol).map(|d| self.job.shelf.drawing(d));
            let drawn = drawn.or(g.drawing.as_deref());
            let Some(drawn) = drawn else { continue };
            let corner = g.corners.0;
            let mut drawing =
                Drawing { settings, color: color(g.color), upright: false, things: Vec::new() };
            drawing.add(&drawn.items, corner);
            self.things(drawing.things);

            let of = |name: &str| {
                let own = value(&g.props, name).trim();
                let own = if own.is_empty() { value(&drawn.props, name).trim() } else { own };
                let is_unset = own == "?" || own.trim_matches(['<', '>']) == name;
                let theirs = if is_unset { "" } else { own };
                let day = match name {
                    "Page Modify Date" | "Schematic Modify Date" => page.paper.modified,
                    "Page Create Date" | "Schematic Create Date" => page.paper.created,
                    "Design Modify Date" => settings.modified,
                    "Design Create Date" => settings.created,
                    "Page Size" | "SIZE" => return page.size.clone(),
                    _ => 0,
                };
                if day == 0 { plain(theirs) } else { date(day) }
            };
            let title = &mut self.to.page.title;
            title.title = of("Title");
            title.revision = of("RevCode");
            title.company = of("OrgName");
            title.date = of("Page Modify Date");
            title.comments = vec![of("Doc")];
            for s in g.shown.iter().filter(|s| s.is_visible()) {
                let known = match s.name.as_str() {
                    "Title" => "${TITLE}",
                    "RevCode" => "${REVISION}",
                    "OrgName" => "${COMPANY}",
                    "Page Modify Date" => "${ISSUE_DATE}",
                    "Doc" => "${COMMENT1}",
                    "Page Number" => "${#}",
                    "Page Count" => "${##}",
                    _ => "",
                };
                let own = of(&s.name);
                let is_number = matches!(s.name.as_str(), "Page Number" | "Page Count");
                let text = match (known.is_empty(), own.is_empty() && !is_number) {
                    (_, true) => continue,
                    (true, _) => own,
                    _ => known.to_owned(),
                };
                let (at, vertical, mut style) = beside(settings, s, corner, look::PROPERTY);
                style.v_align = VAlign::Center;
                self.to.page.texts.push(Text { text, at, vertical, style });
            }
        }
    }
}

/// A day as Capture writes it, from the seconds since 1970.
fn date(seconds: u32) -> String {
    const DAYS: [&str; 7] =
        ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
    const MONTHS: [(&str, u32); 12] = [
        ("January", 31),
        ("February", 28),
        ("March", 31),
        ("April", 30),
        ("May", 31),
        ("June", 30),
        ("July", 31),
        ("August", 31),
        ("September", 30),
        ("October", 31),
        ("November", 30),
        ("December", 31),
    ];
    let mut day = seconds / 86_400;
    let name = DAYS[day as usize % 7];
    // Long enough for 32 bits, until 2106.
    let is_leap = |year: u32| year.is_multiple_of(4) && year != 2100;
    let mut year = 1970;
    while day >= 365 + u32::from(is_leap(year)) {
        day -= 365 + u32::from(is_leap(year));
        year += 1;
    }
    let mut month = 0;
    let long = |month: usize| MONTHS[month].1 + u32::from(month == 1 && is_leap(year));
    while day >= long(month) {
        day -= long(month);
        month += 1;
    }
    format!("{name}, {} {:02}, {year}", MONTHS[month].0, day + 1)
}

/// The place on a wire that is nearest to its name.
fn nearest(w: &Wire, p: Pt) -> Pt {
    let (a, b) = (w.from, w.to);
    let (dx, dy) = (f64::from(b.x) - f64::from(a.x), f64::from(b.y) - f64::from(a.y));
    let along = (f64::from(p.x) - f64::from(a.x)) * dx + (f64::from(p.y) - f64::from(a.y)) * dy;
    let part = (along / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    if dx != 0.0 && dy != 0.0 {
        // Only its ends are on a slanted one for sure.
        return if part < 0.5 { a } else { b };
    }
    let step = |v: f64| (v / 100.0).round() as i32 * 100;
    pt(step(f64::from(a.x) + dx * part), step(f64::from(a.y) + dy * part))
}

/// Where wires of a net cross that nothing else connects. The file has no dots, only nets.
fn crossings(wires: &[(u32, Wire)]) -> Vec<Pt> {
    let mut nets: BTreeMap<(u32, bool), Vec<&Wire>> = BTreeMap::new();
    wires.iter().for_each(|(net, w)| nets.entry((*net, w.bus)).or_default().push(w));
    let mut out = Vec::new();
    for all in nets.values().filter(|a| a.len() > 1) {
        let mut group: Vec<usize> = (0..all.len()).collect();
        fn root(group: &mut [usize], mut i: usize) -> usize {
            while group[i] != i {
                group[i] = group[group[i]];
                i = group[i];
            }
            i
        }
        for i in 0..all.len() {
            for j in 0..i {
                let (a, b) = (all[i], all[j]);
                let ends = |a: &Wire, b: &Wire| touches(a, b.from) || touches(a, b.to);
                if ends(a, b) || ends(b, a) {
                    let (a, b) = (root(&mut group, i), root(&mut group, j));
                    group[a] = b;
                }
            }
        }
        for i in 0..all.len() {
            for j in 0..i {
                let (g, h) = (root(&mut group, i), root(&mut group, j));
                if g == h {
                    continue;
                }
                let is_flat = |w: &Wire| w.from.y == w.to.y;
                let (flat, high) =
                    if is_flat(all[i]) { (all[i], all[j]) } else { (all[j], all[i]) };
                let p = pt(high.from.x, flat.from.y);
                if touches(flat, p) && touches(high, p) {
                    group[g] = h;
                    out.push(p);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_import::schematic::Pen;

    fn wire(a: (i32, i32), b: (i32, i32)) -> Wire {
        let at = |p: (i32, i32)| place(pt(p.0, p.1));
        Wire { from: at(a), to: at(b), bus: false, pen: Pen::default() }
    }

    #[test]
    fn crosses() {
        let cross = [wire((0, 10), (20, 10)), wire((10, 0), (10, 20))];
        let of = |nets: [u32; 2]| crossings(&[(nets[0], cross[0]), (nets[1], cross[1])]);
        assert_eq!(of([1, 1]), [place(pt(10, 10))]);
        assert!(of([1, 2]).is_empty());
        // Connected by another way already.
        let round = wire((0, 10), (10, 0));
        assert!(crossings(&[(1, cross[0]), (1, cross[1]), (1, round)]).is_empty());
    }

    #[test]
    fn dates() {
        assert_eq!(date(1), "Thursday, January 01, 1970");
        assert_eq!(date(951_782_400), "Tuesday, February 29, 2000");
        assert_eq!(date(1_458_086_400), "Wednesday, March 16, 2016");
        assert_eq!(date(1_798_675_200), "Thursday, December 31, 2026");
    }

    #[test]
    fn left_out() {
        assert!(is_left_out("NotFitted", "not fitted"));
        assert!(!is_left_out("NotFitted", "part of pcb"));
        assert!(is_left_out("Installed Component", "NI"));
        assert!(is_left_out("DNP", "Yes"));
        assert!(is_left_out("Rating", "NO FIT"));
        assert!(!is_left_out("Value", "No"));
        assert!(!is_left_out("Fitted", "yes"));
        assert!(!is_left_out("Tolerance", "1"));
    }

    #[test]
    fn names_on_wires() {
        let w = wire((0, 10), (20, 10));
        assert_eq!(nearest(&w, place(pt(5, 3))), place(pt(5, 10)));
        assert_eq!(nearest(&w, place(pt(50, 3))), place(pt(20, 10)));
    }
}
