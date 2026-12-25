//! Pages and symbol libraries.

use super::text::Text as Out;
use super::{library_name, title_block};
use crate::schematic::*;
use ecad_geom::{Pt, pt};
use ecad_sexpr::Doc;
use ecad_sexpr::id_from;
use std::collections::{HashMap, HashSet};

/// The formats of KiCad 10, which newer ones read too.
const VERSION: &str = "20260306";
const LIBRARY_VERSION: &str = "20251024";

/// Pages KiCad knows, in 0.1 mm.
const PAGES: [(&str, i32, i32); 12] = [
    ("A5", 2100, 1480),
    ("A4", 2970, 2100),
    ("A3", 4200, 2970),
    ("A2", 5940, 4200),
    ("A1", 8410, 5940),
    ("A0", 11890, 8410),
    ("A", 2794, 2159),
    ("B", 4318, 2794),
    ("C", 5588, 4318),
    ("D", 8636, 5588),
    ("E", 11176, 8636),
    ("USLegal", 3556, 2159),
];

struct Writer<'a> {
    out: Out,
    /// Where the symbols come from: the name of the library.
    library: &'a str,
    /// Counts the items without a key of their own, for their ids.
    count: usize,
    key: String,
}

/// The files of all pages, by their names, in the order of the pages.
pub fn pages(s: &Schematic, project: &str) -> Vec<(String, String)> {
    let uses = s.uses();
    let numbers = page_numbers(s, &uses);
    let write = |(i, page): (usize, &Page)| {
        let mut w = Writer { out: Out::default(), library: project, count: 0, key: page.id() };
        w.page(s, i, &uses, &numbers, project);
        (page_file(s, i, project), w.out.finish())
    };
    s.pages.iter().enumerate().map(write).collect()
}

/// The first page is the one the project opens, so it has the project's name.
pub fn page_file(s: &Schematic, page: usize, project: &str) -> String {
    let name = if s.tops.first() == Some(&page) {
        project.to_owned()
    } else {
        super::file_name(&s.pages[page].name)
    };
    format!("{name}.kicad_sch")
}

/// The library with all symbols.
pub fn library(symbols: &[Symbol]) -> String {
    let mut out = Out::default();
    out.open("kicad_symbol_lib").word_of("version", LIBRARY_VERSION).str_of("generator", "ecad");
    out.str_of("generator_version", env!("CARGO_PKG_VERSION"));
    let mut w = Writer { out, library: "", count: 0, key: String::new() };
    let mut seen = HashSet::new();
    symbols.iter().filter(|s| seen.insert(&s.name)).for_each(|s| w.symbol(s));
    w.out.close();
    w.out.finish()
}

/// One symbol, as a library with nothing else.
pub fn symbol_doc(symbol: &Symbol) -> Doc {
    Doc::parse(library(std::slice::from_ref(symbol))).expect("what is written here can be read")
}

/// The number of each use of a page. Pages keep their own as far as no other one has it.
fn page_numbers(s: &Schematic, uses: &[Use]) -> Vec<String> {
    let mut taken: HashSet<&str> = HashSet::new();
    let own: Vec<Option<&str>> = uses
        .iter()
        .map(|u| Some(s.pages[u.page].number.as_str()).filter(|n| !n.is_empty() && taken.insert(n)))
        .collect();
    let mut free = (1..).map(|n: u32| n.to_string()).filter(|n| !taken.contains(n.as_str()));
    own.iter().map(|n| n.map_or_else(|| free.next().unwrap_or_default(), str::to_owned)).collect()
}

impl Writer<'_> {
    fn id(&mut self) {
        self.count += 1;
        let id = id_from(&format!("{} {}", self.key, self.count));
        self.out.str_of("uuid", &id);
    }

    fn page(
        &mut self,
        s: &Schematic,
        index: usize,
        uses: &[Use],
        numbers: &[String],
        project: &str,
    ) {
        let page = &s.pages[index];
        self.out.open("kicad_sch").word_of("version", VERSION).str_of("generator", "ecad");
        self.out.str_of("generator_version", env!("CARGO_PKG_VERSION"));
        self.out.str_of("uuid", &page.id());
        self.out.open("paper");
        let near = |p: &&(&str, i32, i32)| {
            let (w, h) = (page.size.x.max(page.size.y), page.size.x.min(page.size.y));
            (w - p.1 * 100_000).abs() < 100_000 && (h - p.2 * 100_000).abs() < 100_000
        };
        match PAGES.iter().find(near) {
            Some((name, ..)) if page.size.y > page.size.x => {
                self.out.str(name).word("portrait");
            }
            Some((name, ..)) => _ = self.out.str(name),
            None => _ = self.out.str("User").pt(page.size),
        }
        self.out.close();
        title_block(&mut self.out, &page.title);

        self.out.open("lib_symbols");
        let mut used: Vec<usize> = page.parts.iter().map(|p| p.symbol).collect();
        used.sort_by_key(|i| (&s.symbols[*i].name, *i));
        used.dedup();
        used.iter().for_each(|i| self.symbol(&s.symbols[*i]));
        self.out.close();

        for (name, members) in s.aliases.iter().filter(|_| s.tops.first() == Some(&index)) {
            // Newer versions have these in the project, others read them here.
            self.out.open("bus_alias").str(name).open("members");
            members.iter().for_each(|m| _ = self.out.str(m));
            self.out.close().close();
        }
        for p in &page.junctions {
            self.out.open("junction").pt_of("at", *p).word_of("diameter", "0");
            self.out.open("color").word("0 0 0 0").close();
            self.id();
            self.out.close();
        }
        for p in &page.no_connects {
            self.out.open("no_connect").pt_of("at", *p);
            self.id();
            self.out.close();
        }
        for e in &page.entries {
            self.out.open("bus_entry").pt_of("at", e.from).pt_of("size", e.to - e.from);
            self.pen(&e.pen);
            self.id();
            self.out.close();
        }
        for w in &page.wires {
            self.out.open(if w.bus { "bus" } else { "wire" });
            self.points(&[w.from, w.to]);
            self.pen(&w.pen);
            self.id();
            self.out.close();
        }
        for f in &page.figures {
            self.figure(f, false);
        }
        for t in &page.texts {
            self.out.open("text").str(&t.text).yes("exclude_from_sim", false);
            self.at(t.at, if t.vertical { 90 } else { 0 });
            self.effects(&t.style, false);
            self.id();
            self.out.close();
        }
        page.boxes.iter().for_each(|b| self.text_box(b, false));
        for i in &page.images {
            self.out.open("image").pt_of("at", i.at);
            if i.scale != 1.0 {
                self.out.number_of("scale", i.scale);
            }
            self.id();
            self.out.open("data");
            crate::write::base64(&i.data).iter().for_each(|line| _ = self.out.str(line));
            self.out.close().close();
        }
        for a in &page.areas {
            self.out.open("rule_area").yes("exclude_from_sim", false);
            self.out.yes("in_bom", !a.not_in_bom).yes("on_board", !a.not_on_board);
            self.out.yes("dnp", a.not_fitted);
            let shape = Shape::Lines(a.corners.clone());
            self.figure(&Figure { shape, pen: a.pen, paint: Paint::None }, false);
            self.out.close();
        }
        page.labels.iter().for_each(|l| self.label(l));
        page.flags.iter().for_each(|f| self.flag(f));
        let here: Vec<&Use> = uses.iter().filter(|u| u.page == index).collect();
        let mut keys: HashMap<&str, usize> = HashMap::new();
        for p in &page.parts {
            let again = keys.entry(&p.key).or_default();
            *again += 1;
            debug_assert_eq!(*again, 1, "two parts have the key {}", p.key);
            self.part(s, page, p, &here, project);
        }
        for (i, sheet) in page.sheets.iter().enumerate() {
            let instances = uses.iter().zip(numbers).filter_map(|(u, n)| {
                let (above, symbol) = u.parent?;
                (symbol == i && uses[above].page == index)
                    .then(|| (uses[above].path.as_str(), n.as_str()))
            });
            let instances: Vec<(&str, &str)> = instances.collect();
            self.sheet(s, page, sheet, &instances, project);
        }
        if let Some(at) = uses.iter().position(|u| u.page == index && u.parent.is_none()) {
            self.out.open("sheet_instances").open("path").str("/");
            self.out.str_of("page", &numbers[at]).close().close();
        }
        self.out.yes("embedded_fonts", false).close();
    }

    fn at(&mut self, p: Pt, degrees: i32) {
        self.out.open("at").pt(p).word(&degrees.to_string()).close();
    }

    fn points(&mut self, all: &[Pt]) {
        self.out.open("pts");
        all.iter().for_each(|p| _ = self.out.pt_of("xy", *p));
        self.out.close();
    }

    fn color(&mut self, c: Option<Color>) {
        let Color([r, g, b, a]) = c.unwrap_or(Color([0; 4]));
        self.out.open("color").word(&format!("{r} {g} {b}")).number(a as f64 / 255.0).close();
    }

    fn pen(&mut self, pen: &Pen) {
        // Less than the smallest step of the file would be read as the usual width.
        self.out.open("stroke").mm_of("width", if pen.width < 0 { -100 } else { pen.width });
        let style = match pen.style {
            LineStyle::Solid if pen.width == 0 && pen.color.is_none() => "default",
            LineStyle::Solid => "solid",
            LineStyle::Dash => "dash",
            LineStyle::Dot => "dot",
            LineStyle::DashDot => "dash_dot",
            LineStyle::DashDotDot => "dash_dot_dot",
        };
        self.out.word_of("type", style);
        if pen.color.is_some() {
            self.color(pen.color);
        }
        self.out.close();
    }

    fn paint(&mut self, paint: Paint) {
        self.out.open("fill");
        match paint {
            Paint::None => _ = self.out.word_of("type", "none"),
            Paint::Outline => _ = self.out.word_of("type", "outline"),
            Paint::Body => _ = self.out.word_of("type", "background"),
            Paint::Color(c) => {
                self.out.word_of("type", "color");
                self.color(Some(c));
            }
        }
        self.out.close();
    }

    fn effects(&mut self, t: &TextStyle, hidden: bool) {
        self.out.open("effects").open("font").open("size").mm(t.size.y).mm(t.size.x).close();
        for (name, yes) in [("bold", t.bold), ("italic", t.italic)] {
            if yes {
                self.out.yes(name, true);
            }
        }
        if t.color.is_some() {
            self.color(t.color);
        }
        self.out.close();
        if t.h_align != HAlign::Center || t.v_align != VAlign::Center {
            self.out.open("justify");
            match t.h_align {
                HAlign::Left => _ = self.out.word("left"),
                HAlign::Right => _ = self.out.word("right"),
                HAlign::Center => {}
            }
            match t.v_align {
                VAlign::Top => _ = self.out.word("top"),
                VAlign::Bottom => _ = self.out.word("bottom"),
                VAlign::Center => {}
            }
            self.out.close();
        }
        if hidden {
            self.out.yes("hide", true);
        }
        self.out.close();
    }

    /// Libraries have y pointing up.
    fn place(p: Pt, library: bool) -> Pt {
        if library { pt(p.x, -p.y) } else { p }
    }

    fn figure(&mut self, f: &Figure, library: bool) {
        let place = |p: Pt| Self::place(p, library);
        match &f.shape {
            Shape::Lines(all) => {
                self.out.open("polyline");
                self.points(&all.iter().map(|p| place(*p)).collect::<Vec<_>>());
            }
            Shape::Rect { a, b, radius } => {
                self.out.open("rectangle").pt_of("start", place(*a)).pt_of("end", place(*b));
                if *radius > 0 {
                    self.out.mm_of("radius", *radius);
                }
            }
            Shape::Circle { center, radius } => {
                self.out.open("circle").pt_of("center", place(*center)).mm_of("radius", *radius);
            }
            Shape::Arc { start, mid, end } => {
                self.out.open("arc").pt_of("start", place(*start));
                self.out.pt_of("mid", place(*mid)).pt_of("end", place(*end));
            }
            Shape::Bezier(all) => {
                self.out.open("bezier");
                self.points(&all.map(place));
            }
        }
        self.pen(&f.pen);
        self.paint(f.paint);
        if !library {
            self.id();
        }
        self.out.close();
    }

    fn text_box(&mut self, b: &TextBox, library: bool) {
        self.out.open("text_box").str(&b.text);
        if !library {
            self.out.yes("exclude_from_sim", false);
        }
        self.at(Self::place(b.at, library), if b.vertical { 90 } else { 0 });
        self.out.pt_of("size", Self::place(b.size, library));
        self.out.open("margins");
        (0..4).for_each(|_| _ = self.out.mm(b.margin));
        self.out.close();
        self.pen(&b.pen);
        self.paint(b.fill.map_or(Paint::None, Paint::Color));
        self.effects(&b.style, false);
        if !library {
            self.id();
        }
        self.out.close();
    }

    fn field(&mut self, f: &Field, vertical: bool, style: &TextStyle, library: bool) {
        self.out.open("property").str(&f.name).str(&f.value);
        self.at(Self::place(f.at, library), if vertical { 90 } else { 0 });
        if f.hidden {
            self.out.yes("hide", true);
        }
        self.out.yes("show_name", f.show_name).yes("do_not_autoplace", false);
        self.effects(style, false);
        self.out.close();
    }

    fn symbol(&mut self, s: &Symbol) {
        let name = library_name(&s.name);
        let full = match self.library {
            "" => name.clone(),
            library => format!("{}:{name}", library_name(library)),
        };
        self.out.open("symbol").str(&full);
        match s.power {
            Power::No => {}
            Power::Global => _ = self.out.word_of("power", "global"),
            Power::Local => _ = self.out.word_of("power", "local"),
        }
        if !s.styles.is_empty() {
            self.out.open("body_styles");
            s.styles.iter().for_each(|n| _ = self.out.str(n));
            self.out.close();
        }
        if s.numbers_hidden {
            self.out.open("pin_numbers").yes("hide", true).close();
        }
        if s.names_hidden || s.name_offset.is_some() {
            self.out.open("pin_names");
            if let Some(v) = s.name_offset {
                self.out.mm_of("offset", v);
            }
            if s.names_hidden {
                self.out.yes("hide", true);
            }
            self.out.close();
        }
        self.out.yes("exclude_from_sim", false).yes("in_bom", !s.not_in_bom);
        self.out.yes("on_board", !s.not_on_board);
        s.fields.iter().for_each(|f| self.field(f, f.vertical, &f.style, true));
        let text = |name: &str, value: &str| Field {
            name: name.to_owned(),
            value: value.to_owned(),
            hidden: true,
            ..Field::default()
        };
        let filters: Vec<String> = s.filters.iter().map(|f| f.replace(' ', "{space}")).collect();
        for f in [text("ki_keywords", &s.keywords), text("ki_fp_filters", &filters.join(" "))] {
            if !f.value.is_empty() {
                self.field(&f, false, &f.style, true);
            }
        }
        let mut groups: Vec<(u32, u32)> = s.items.iter().map(|i| (i.unit, i.style)).collect();
        // Every unit needs a place even if nothing is drawn for it.
        groups.extend((1..=s.units).map(|u| (u, 1)));
        groups.sort();
        groups.dedup();
        for (unit, style) in groups {
            self.out.open("symbol").str(&format!("{name}_{unit}_{style}"));
            if let Some((_, own)) = s.unit_names.iter().find(|(u, _)| *u == unit) {
                self.out.str_of("unit_name", own);
            }
            for i in s.items.iter().filter(|i| (i.unit, i.style) == (unit, style)) {
                match &i.thing {
                    SymbolThing::Pin(p) => self.pin(p),
                    SymbolThing::Figure(f) => self.figure(f, true),
                    SymbolThing::Box(b) => self.text_box(b, true),
                    SymbolThing::Text(t) => {
                        self.out.open("text").str(&t.text);
                        // Texts in symbols count in tenths of a degree.
                        self.at(Self::place(t.at, true), if t.vertical { 900 } else { 0 });
                        self.effects(&t.style, false);
                        self.out.close();
                    }
                }
            }
            self.out.close();
        }
        self.out.yes("embedded_fonts", false).close();
    }

    fn pin(&mut self, p: &Pin) {
        self.out.open("pin").word(p.kind.name()).word(match p.shape {
            PinShape::Line => "line",
            PinShape::Inverted => "inverted",
            PinShape::Clock => "clock",
            PinShape::InvertedClock => "inverted_clock",
            PinShape::InputLow => "input_low",
            PinShape::ClockLow => "clock_low",
            PinShape::OutputLow => "output_low",
            PinShape::FallingEdge => "edge_clock_high",
            PinShape::NonLogic => "non_logic",
        });
        self.at(Self::place(p.at, true), p.way.degrees());
        self.out.mm_of("length", p.length);
        if p.hidden {
            self.out.yes("hide", true);
        }
        for (head, text, size) in
            [("name", &p.name, p.name_size), ("number", &p.number, p.number_size)]
        {
            self.out.open(head).str(text).open("effects").open("font");
            self.out.open("size").mm(size).mm(size).close().close().close().close();
        }
        self.out.close();
    }

    fn label(&mut self, l: &Label) {
        self.out.open(match l.kind {
            LabelKind::Local => "label",
            LabelKind::Global => "global_label",
            LabelKind::Hierarchical => "hierarchical_label",
        });
        self.out.str(&l.name);
        if l.kind != LabelKind::Local {
            self.out.word_of("shape", direction(l.direction));
        }
        self.at(l.at, l.way.degrees());
        if l.kind == LabelKind::Global {
            self.out.yes("fields_autoplaced", true);
        }
        self.effects(&outward(&l.style, l.way, l.kind == LabelKind::Local), false);
        self.id();
        if l.kind == LabelKind::Global {
            let refs = Field {
                name: "Intersheetrefs".to_owned(),
                value: "${INTERSHEET_REFS}".to_owned(),
                at: l.at,
                hidden: true,
                ..Field::default()
            };
            self.field(&refs, l.way.is_vertical(), &outward(&l.style, l.way, false), false);
        }
        self.out.close();
    }

    fn flag(&mut self, f: &Flag) {
        self.out.open("netclass_flag").str("").mm_of("length", f.length);
        self.out.word_of(
            "shape",
            match f.shape {
                FlagShape::Dot => "dot",
                FlagShape::Round => "round",
                FlagShape::Diamond => "diamond",
                FlagShape::Rectangle => "rectangle",
            },
        );
        self.at(f.at, f.way.degrees());
        self.effects(&outward(&TextStyle::default(), f.way, true), false);
        self.id();
        f.fields.iter().for_each(|f| self.field(f, f.vertical, &f.style, false));
        self.out.close();
    }

    fn part(&mut self, s: &Schematic, page: &Page, p: &Part, uses: &[&Use], project: &str) {
        let symbol = &s.symbols[p.symbol];
        let id = page.part_id(p);
        self.key = id.clone();
        self.count = 0;
        let library = library_name(self.library);
        self.out
            .open("symbol")
            .str_of("lib_id", &format!("{library}:{}", library_name(&symbol.name)));
        let (degrees, mirror) = p.turn.parts();
        self.at(p.at, degrees);
        match mirror {
            Some(Mirror::UpsideDown) => _ = self.out.word_of("mirror", "x"),
            Some(Mirror::LeftRight) => _ = self.out.word_of("mirror", "y"),
            None => {}
        }
        self.out.word_of("unit", &p.unit.to_string());
        if p.style > 1 || !symbol.styles.is_empty() {
            self.out.word_of("body_style", &p.style.to_string());
        }
        self.out.yes("exclude_from_sim", false).yes("in_bom", !p.not_in_bom);
        self.out.yes("on_board", !p.not_on_board);
        if p.not_in_positions {
            self.out.yes("in_pos_files", false);
        }
        self.out.yes("dnp", p.not_fitted).str_of("uuid", &id);
        for f in &p.fields {
            let (vertical, style) = f.style.before(p.turn, f.vertical);
            self.field(f, vertical, &style, false);
        }
        // Units have the pins that belong to all units too.
        let mut numbers = HashSet::new();
        for i in &symbol.items {
            if let SymbolThing::Pin(pin) = &i.thing
                && numbers.insert(&pin.number)
            {
                self.out.open("pin").str(&pin.number);
                self.id();
                self.out.close();
            }
        }
        self.out.open("instances").open("project").str(project);
        for u in uses {
            self.out.open("path").str(&u.path).str_of("reference", s.reference(p, &u.path));
            self.out.word_of("unit", &p.unit.to_string());
            for v in p.variants.iter().filter(|v| v.path.as_ref().is_none_or(|p| *p == u.path)) {
                self.out.open("variant").str_of("name", &v.name);
                if v.not_fitted != p.not_fitted {
                    self.out.yes("dnp", v.not_fitted);
                }
                for (name, value) in &v.fields {
                    self.out.open("field").str_of("name", name).str_of("value", value).close();
                }
                self.out.close();
            }
            self.out.close();
        }
        self.out.close().close().close();
    }

    fn sheet(
        &mut self,
        s: &Schematic,
        page: &Page,
        sheet: &Sheet,
        instances: &[(&str, &str)],
        project: &str,
    ) {
        let id = page.sheet_id(sheet);
        self.key = id.clone();
        self.count = 0;
        self.out.open("sheet").pt_of("at", sheet.at).pt_of("size", sheet.size);
        self.out.yes("exclude_from_sim", false).yes("in_bom", true).yes("on_board", true);
        self.out.yes("dnp", false);
        self.pen(&sheet.pen);
        self.out.open("fill");
        self.color(sheet.fill);
        self.out.close().str_of("uuid", &id);
        let file = page_file(s, sheet.page, project);
        let file = Field { name: "Sheetfile".to_owned(), value: file, ..sheet.file.clone() };
        let name = Field { name: "Sheetname".to_owned(), ..sheet.name.clone() };
        for f in [name, file] {
            self.field(&f, f.vertical, &f.style, false);
        }
        for p in &sheet.pins {
            self.out.open("pin").str(&p.name).word(direction(p.direction));
            self.at(p.at, p.side.degrees());
            self.id();
            self.effects(&outward(&p.style, p.side.back(), false), false);
            self.out.close();
        }
        self.out.open("instances").open("project").str(project);
        for (path, number) in instances {
            self.out.open("path").str(path).str_of("page", number).close();
        }
        self.out.close().close().close();
    }
}

fn direction(d: Direction) -> &'static str {
    match d {
        Direction::Input => "input",
        Direction::Output => "output",
        Direction::Bidirectional => "bidirectional",
        Direction::TriState => "tri_state",
        Direction::Passive => "passive",
    }
}

/// The style of a text that goes one way from its place. `above` is for texts on wires.
fn outward(style: &TextStyle, way: Way, above: bool) -> TextStyle {
    let h_align = match way {
        Way::Right | Way::Up => HAlign::Left,
        Way::Left | Way::Down => HAlign::Right,
    };
    let v_align = if above { VAlign::Bottom } else { VAlign::Center };
    TextStyle { h_align, v_align, ..style.clone() }
}
