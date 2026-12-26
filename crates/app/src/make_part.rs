//! Makes a part from what its datasheet says: the table of pins becomes a symbol, the dimensions
//! of the package become a footprint. Both are shown while one types.

use crate::app::{App, Request};
use crate::input::{Key, Mods};
use crate::line::Line;
use crate::shelf::Sample;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_library::SymbolLibrary;
use ecad_package::{
    Density, Field, Form, Inside, Kind, Made, PinTable, Symbol, Unmatched, match_pads,
};
use ecad_parts::Found;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};

const ROW: f32 = 26.0;
const FIELD: f32 = 28.0;
const STEP: f32 = 34.0;
/// The least height of the table of pins.
const TABLE: f32 = 60.0;
const LINE: f32 = 18.0;
/// Of the names in front of fields.
const NAMES: f32 = 96.0;

/// What letters go into.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Spot {
    Name,
    Letter,
    About,
    Link,
    Table,
    Family,
    Size(&'static str),
}

/// The window about a new part. It keeps what was typed until the part is made.
#[derive(Default)]
pub(crate) struct NewPart {
    pub open: bool,
    /// The part is on its way into the library.
    pub sent: bool,
    lines: HashMap<Spot, Line>,
    now: Option<Spot>,
    form: Option<Form>,
    density: Density,
    /// Which column of the table has the numbers, if it is for several packages.
    column: usize,
    /// The list of pins is shown, and not the table.
    listed: bool,
    /// The pin whose kind is being chosen.
    asked: Option<String>,
    /// What the user said about pins, by their numbers.
    kinds: BTreeMap<String, Kind>,
    result: Outcome,
    sample: Option<Sample>,
    /// The picture has changed.
    pub fresh: bool,
    coming: Option<Receiver<Option<Sample>>>,
    /// What is being pictured, or was last.
    pictured: Option<String>,
    /// Where the picture is, in points.
    frame: Area,
}

/// What follows from what was typed.
#[derive(Default)]
struct Outcome {
    table: PinTable,
    /// A library file with the symbol.
    symbol: Option<String>,
    footprint: Option<Made>,
    unmatched: Unmatched,
    /// Why there is no footprint yet, and the field that is to blame.
    wrong: Option<(Option<&'static str>, String)>,
    /// Why there is no symbol, though there are pins.
    symbol_wrong: Option<String>,
}

impl NewPart {
    fn text(&self, spot: Spot) -> &str {
        self.lines.get(&spot).map_or("", |l| l.text())
    }

    fn line_at(&mut self, spot: Spot) -> &mut Line {
        let tall = spot == Spot::Table;
        self.lines.entry(spot).or_insert_with(|| {
            let mut line = Line::default();
            line.tall = tall;
            line
        })
    }

    /// The field that letters go into.
    pub fn line(&mut self) -> Option<&mut Line> {
        let now = self.now.filter(|_| self.open)?;
        Some(self.line_at(now))
    }

    /// The questions that matter with the answers so far.
    fn fields(&self) -> Vec<Field> {
        let has_gaps = !self.text(Spot::Size("without")).trim().is_empty();
        let all = self.form.map_or(&[][..], Form::fields).iter().copied();
        all.filter(|f| f.key != "skip" || has_gaps).collect()
    }

    /// Takes another form, or none. The table says how many pins there are.
    fn take_form(&mut self, form: Option<Form>) {
        if self.form == form {
            return;
        }
        self.form = form;
        let pins = &self.result.table.pins;
        let count = pins.iter().filter(|p| p.number.bytes().all(|b| b.is_ascii_digit())).count();
        let is_plain = !matches!(form, None | Some(Form::Balls | Form::Chip));
        if is_plain && count > 0 && self.text(Spot::Size("pins")).is_empty() {
            *self.line_at(Spot::Size("pins")) = Line::new(count.to_string());
        }
    }

    /// All fields in the order of the window.
    fn spots(&self) -> Vec<Spot> {
        let mut all = vec![Spot::Name, Spot::Letter, Spot::About, Spot::Link];
        all.extend((!self.listed).then_some(Spot::Table));
        all.push(Spot::Family);
        all.extend(self.fields().iter().map(|f| Spot::Size(f.key)));
        all
    }

    fn go_on(&mut self, back: bool) {
        let all = self.spots();
        let at = all.iter().position(|s| Some(*s) == self.now).unwrap_or(0);
        let next = if back { at + all.len() - 1 } else { at + 1 } % all.len();
        self.now = Some(all[next]);
        // What is there is replaced by typing, but not a whole table.
        if all[next] != Spot::Table {
            let line = self.line_at(all[next]);
            *line = Line::new(line.text().to_owned());
        }
    }

    fn insert(&mut self, new: &str) {
        let is_table = |t: &str| t.trim().lines().filter(|l| !l.trim().is_empty()).count() > 1;
        // A table can only be meant for one place.
        if is_table(new) {
            (self.now, self.listed) = (Some(Spot::Table), false);
        }
        let Some(now) = self.now else { return };
        // Columns that one sees.
        let new = if now == Spot::Table { new.replace('\t', " | ") } else { new.to_owned() };
        self.line_at(now).insert(&new);
        if is_table(&new) {
            self.think();
            self.listed = !self.result.table.pins.is_empty();
            if self.listed {
                self.now =
                    Some(if self.text(Spot::Name).is_empty() { Spot::Name } else { Spot::Family });
            }
        } else if now == Spot::Family {
            self.take_form(Form::named(self.text(Spot::Family)).or(self.form));
        }
    }

    fn key(&mut self, key: Key, mods: Mods) {
        match key {
            Key::Tab => self.go_on(mods.shift),
            Key::Enter if self.now == Some(Spot::Table) => self.line_at(Spot::Table).insert("\n"),
            Key::Enter => self.go_on(false),
            key => {
                if let Some(now) = self.now {
                    self.line_at(now).key(key, mods);
                    if now == Spot::Family {
                        self.take_form(Form::named(self.text(now)).or(self.form));
                    }
                }
            }
        }
    }

    /// Works out what follows from everything that was typed.
    fn think(&mut self) {
        let mut table = PinTable::read(self.text(Spot::Table), self.column);
        for pin in &mut table.pins {
            if let Some(kind) = self.kinds.get(&pin.number) {
                (pin.kind, pin.is_kind_given) = (*kind, true);
            }
        }
        let mut new = Outcome::default();
        if let Some(form) = self.form {
            let empty = |f: &&Field| f.is_needed && self.text(Spot::Size(f.key)).trim().is_empty();
            let missing: Vec<&str> = form.fields().iter().filter(empty).map(|f| f.label).collect();
            let asked = self.fields();
            let answer = |key: &str| {
                let field = asked.iter().find(|f| f.key == key);
                field.map_or("", |f| self.text(Spot::Size(f.key)))
            };
            match ecad_casing::footprint(form, self.text(Spot::Family), self.density, answer) {
                Ok(made) => {
                    new.unmatched = if table.pins.is_empty() {
                        Unmatched::default()
                    } else {
                        match_pads(&mut table.pins, &made)
                    };
                    new.footprint = Some(made);
                }
                Err(_) if !missing.is_empty() => {
                    // A wrong answer is told at once, a missing one is only a next step.
                    // Examples stand in for what is missing.
                    let get = |key: &str| {
                        let field = form.fields().iter().find(|f| f.key == key);
                        match (answer(key), field) {
                            (own, Some(f)) if own.trim().is_empty() && f.is_needed => f.example,
                            (own, _) => own,
                        }
                    };
                    let needed = || (None, format!("Still needed: {}", missing.join("; ")));
                    let wrong = form.package("", get).err().map(|m| (m.field, m.why));
                    new.wrong = Some(wrong.unwrap_or_else(needed));
                }
                Err(m) => new.wrong = Some((m.field, m.why)),
            }
        }
        if !table.pins.is_empty() {
            let name = self.text(Spot::Name).trim();
            let symbol = Symbol {
                // The picture need not wait for it.
                name: if name.is_empty() { "New part" } else { name }.to_owned(),
                pins: table.pins.clone(),
                reference: self.text(Spot::Letter).trim().to_uppercase(),
                description: self.text(Spot::About).trim().to_owned(),
                keywords: String::new(),
                footprint: new.footprint.as_ref().map_or(String::new(), |f| f.name.clone()),
                datasheet: self.text(Spot::Link).trim().to_owned(),
                figures: String::new(),
                // `N-channel MOSFET` as its description, and pins named G, D and S.
                inside: self.inside(),
            };
            match symbol.make() {
                Ok(made) => new.symbol = Some(made.text),
                Err(e) => new.symbol_wrong = Some(e.0),
            }
        }
        new.table = table;
        self.result = new;
    }

    /// The transistor or diode that its description tells of.
    fn inside(&self) -> Option<Inside> {
        Inside::of_words(self.text(Spot::About))
    }

    /// What is missing before the part can be made. `None` if nothing is.
    fn missing(&self) -> Option<String> {
        let r = &self.result;
        if r.table.pins.is_empty() && self.form.is_none() {
            return Some("Paste the pin table, choose a package, or both".to_owned());
        }
        if let Some(why) = &r.symbol_wrong {
            return Some(why.clone());
        }
        if let Some((_, why)) = &r.wrong {
            return Some(why.clone());
        }
        let is_nameless = self.text(Spot::Name).trim().is_empty();
        (is_nameless && r.symbol.is_some()).then(|| "Give the part a name".to_owned())
    }

    /// What one should look at, though the part can be made.
    fn hints(&self) -> Vec<String> {
        let r = &self.result;
        let mut all = Vec::new();
        let few = |all: &[String]| match all.len() {
            0..=6 => all.join(", "),
            n => format!("{} and {} more", all[..6].join(", "), n - 6),
        };
        if !r.unmatched.pins.is_empty() {
            all.push(format!("Pins without a pad: {}", few(&r.unmatched.pins)));
        }
        if !r.unmatched.pads.is_empty() {
            all.push(format!("Pads without a pin: {}", few(&r.unmatched.pads)));
        }
        if let Some(inside) = self.inside().filter(|i| !i.fits(&r.table.pins)) {
            let names = inside.names().join(", ");
            all.push(format!("Name the pins {names} to get its usual symbol"));
        }
        let lines: Vec<String> = r.table.left_out.iter().map(|(n, _)| n.to_string()).collect();
        if !lines.is_empty() {
            all.push(format!("Lines of the table without a pin: {}", few(&lines)));
        }
        let guessed = r.table.pins.iter().filter(|p| !p.is_kind_given).count();
        if guessed > 0 {
            all.push(match guessed {
                1 => "The kind of 1 pin comes from its name. Look it over in the list".to_owned(),
                n => format!(
                    "The kinds of {n} pins come from their names. Look them over in the list"
                ),
            });
        }
        all
    }

    pub fn sample(&self) -> Option<&Sample> {
        self.sample.as_ref()
    }

    /// Where the picture of the symbol is, if there is one.
    pub fn frame(&self) -> Option<Area> {
        (self.open && self.frame.w > 0.0 && self.sample.is_some()).then_some(self.frame)
    }

    fn found(&self) -> Found {
        let mut found = Found::default();
        if let Some(symbol) = &self.result.symbol {
            found.add("new.kicad_sym", symbol.as_bytes());
        }
        if let Some(made) = &self.result.footprint {
            found.add(&format!("{}.kicad_mod", made.name), made.text.as_bytes());
        }
        found
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Input => "Input",
        Kind::Output => "Output",
        Kind::Both => "In and out",
        Kind::TriState => "Three-state",
        Kind::Passive => "Passive",
        Kind::PowerIn => "Power in",
        Kind::PowerOut => "Power out",
        Kind::OpenCollector => "Open drain",
        Kind::OpenEmitter => "Open emitter",
        Kind::NoConnect => "Not joined",
    }
}

/// The picture of a symbol that is not in a library yet.
fn picture(file: &str) -> Option<Sample> {
    let library = SymbolLibrary::parse("New", Path::new(""), file.to_owned()).ok()?;
    let name = library.names().next()?.to_owned();
    let (symbol, info) = (library.symbol(&name).ok()?, library.info(&name).ok()?);
    Sample::symbol(symbol, info).ok()
}

impl App {
    /// Opens the window to make a part, with what was typed there last.
    pub(crate) fn make_part(&mut self) {
        self.drop_tool();
        self.chooser = None;
        let new = &mut self.new_part;
        (new.open, new.fresh) = (true, true);
        new.now = new.now.or(Some(Spot::Name));
        self.hover(None);
    }

    /// The same for a part that was not found under this name.
    pub(crate) fn make_part_named(&mut self, name: &str) {
        self.make_part();
        if self.new_part.text(Spot::Name).is_empty() {
            *self.new_part.line_at(Spot::Name) = Line::new(name.to_owned());
        }
    }

    /// Looks whether the part in the window about a new one can be made: why not, or what to look
    /// at. `None` if that window is closed.
    pub fn new_part(&self) -> Option<Result<Vec<String>, String>> {
        let new = Some(&self.new_part).filter(|n| n.open)?;
        Some(new.missing().map_or_else(|| Ok(new.hints()), Err))
    }

    /// Has the symbol pictured in the background.
    fn picture_new_part(&mut self) {
        let new = &mut self.new_part;
        if let Some(Ok(sample)) = new.coming.as_ref().map(Receiver::try_recv) {
            (new.coming, new.sample, new.fresh) = (None, sample, true);
        }
        if new.coming.is_some() || new.pictured == new.result.symbol {
            return;
        }
        new.pictured.clone_from(&new.result.symbol);
        let Some(file) = new.result.symbol.clone() else {
            (new.sample, new.fresh) = (None, true);
            return;
        };
        let (send, coming) = channel();
        let wake = self.wake.clone();
        self.compute.pool.spawn(move || {
            if send.send(picture(&file)).is_ok() {
                wake();
            }
        });
        new.coming = Some(coming);
    }

    pub(crate) fn show_new_part(&mut self, window: Area) {
        if !self.new_part.open {
            return;
        }
        let mut new = std::mem::take(&mut self.new_part);
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let (mut go, mut close) = (false, false);
        let (typed, mods) = (std::mem::take(&mut self.ui.input.text), self.ui.input.mods);
        if !typed.is_empty() {
            new.insert(&typed);
        }
        for key in std::mem::take(&mut self.ui.input.keys) {
            match key {
                Key::Escape => close = true,
                Key::Enter if mods.command => go = true,
                key => new.key(key, mods),
            }
        }
        let w = 960.0f32.min(window.w - 24.0);
        let h = 680.0f32.min(window.h - 24.0);
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let head = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(22.0), Side::Left, "Make a part from its datasheet", head);
        rest.cut_top(12.0);
        let left = rest.cut_left((rest.w * 0.54).floor());
        rest.cut_left(20.0);
        self.ask_about_part(&mut new, left);
        new.think();

        let mut foot = rest.cut_bottom(FIELD);
        let missing = new.missing();
        if missing.is_none() {
            go |= self.ui.main_button("Make the part", foot.cut_right(130.0));
            foot.cut_right(8.0);
        }
        close |= self.ui.side_button("Cancel new part", foot.cut_right(90.0), "Cancel");
        rest.cut_bottom(14.0);
        self.show_result(&mut new, missing.as_deref(), rest);
        if go && missing.is_none() {
            let found = new.found();
            new.sent = true;
            self.adding.make(found);
            close = true;
        }
        new.open = !close;
        self.new_part = new;
        self.picture_new_part();
    }

    /// The fields at the left.
    fn ask_about_part(&mut self, new: &mut NewPart, area: Area) {
        let mut rest = area;
        let label = |ui: &mut Ui, row: &mut Area, words: &str| {
            let style = text(theme::BODY, theme::QUIET);
            ui.text(row.cut_left(NAMES), Side::Left, words, style);
        };
        let mut line = |h: f32| {
            let row = rest.cut_top(h);
            rest.cut_top(STEP - FIELD);
            row
        };
        let mut row = line(FIELD);
        label(&mut self.ui, &mut row, "Name");
        let letter = row.cut_right(52.0);
        row.cut_right(8.0);
        self.part_field(new, Spot::Name, row, "Such as TPS54331", false);
        let usual = new.inside().map_or("U", Inside::reference);
        self.part_field(new, Spot::Letter, letter, usual, false);
        let mut row = line(FIELD);
        label(&mut self.ui, &mut row, "What it is");
        self.part_field(new, Spot::About, row, "3 A step-down converter, 28 V", false);
        let mut row = line(FIELD);
        label(&mut self.ui, &mut row, "Datasheet");
        self.part_field(new, Spot::Link, row, "Link", false);

        // The dimensions get the room they need, the pins what is left.
        let fields = new.fields();
        let others = 3.0 * STEP + 8.0;
        // Lower ones where the window is.
        let room = (area.h - 4.0 * STEP - others - TABLE) / fields.len().max(1) as f32 - 2.0;
        let low = room.clamp(20.0, FIELD);
        let below = others + fields.len() as f32 * (low + 2.0);
        let mut row = line(FIELD);
        label(&mut self.ui, &mut row, "Pins");
        let count = new.result.table.pins.len();
        let choices = [
            ("Table".to_owned(), false),
            (if count == 0 { "List".to_owned() } else { format!("List of {count}") }, true),
        ];
        let place = row.cut_left(170.0);
        if let Some(listed) = self.one_of("pins as", place, &choices, new.listed) {
            new.listed = listed;
            new.now = Some(if listed { Spot::Name } else { Spot::Table });
        }
        row.cut_left(8.0);
        let columns = &new.result.table.packages;
        if columns.len() > 1 {
            let shown = columns.iter().take(4).enumerate();
            let choices: Vec<_> = shown.map(|(i, name)| (name.clone(), i)).collect();
            if let Some(column) = self.one_of("pin column", row, &choices, new.column) {
                new.column = column;
            }
        }
        let tall = (rest.h - below).max(TABLE);
        let place = rest.cut_top(tall);
        rest.cut_top(8.0);
        if new.listed {
            self.list_pins(new, place)
        } else {
            self.pin_table(new, place)
        }

        let mut line = |h: f32| {
            let row = rest.cut_top(h);
            rest.cut_top(STEP - FIELD);
            row
        };
        let mut row = line(FIELD);
        label(&mut self.ui, &mut row, "Package");
        let own = row.cut_right(110.0);
        self.part_field(new, Spot::Family, own, "Its name", false);
        let quiet = text(theme::SMALL, theme::QUIET);
        let about = new.form.map_or("What the datasheet calls it, such as TSSOP", Form::about);
        self.ui.text(row, Side::Left, about, quiet);
        let mut choices = vec![("None".to_owned(), None)];
        choices.extend(Form::ALL.map(|f| (f.name().to_owned(), Some(f))));
        let place = line(FIELD);
        if let Some(form) = self.one_of("package", place, &choices, new.form) {
            new.take_form(form);
            let name = form.map_or("", Form::name);
            *new.line_at(Spot::Family) = Line::new(name.to_owned());
            let first = form.map(|f| Spot::Size(f.fields()[0].key));
            new.now = first.or(Some(Spot::Family));
        }
        for f in fields {
            let mut row = rest.cut_top(low);
            rest.cut_top(2.0);
            let place = row.cut_right(150.0);
            let name = text(theme::BODY, if f.is_needed { theme::TEXT } else { theme::QUIET });
            self.ui.text(row, Side::Left, f.label, name);
            let is_wrong = new.result.wrong.as_ref().is_some_and(|w| w.0 == Some(f.key));
            let example = match (f.is_needed, f.example) {
                _ if matches!(f.key, "skip" | "polar" | "turned") => "No".to_owned(),
                (false, "") => "None".to_owned(),
                (_, example) => format!("Such as {example}"),
            };
            let is_count = matches!(f.key, "pins" | "without" | "skip" | "polar" | "turned");
            self.part_field(new, Spot::Size(f.key), place, &example, is_wrong);
            if !is_count {
                let faint = text(theme::SMALL, theme::FAINT);
                self.ui.text(place.inset(8.0, 0.0), Side::Right, "mm", faint);
            }
        }
        if new.form.is_some() {
            let mut row = rest.cut_top(FIELD);
            let place = row.cut_right(230.0);
            self.ui.text(row, Side::Left, "Pads", text(theme::BODY, theme::QUIET));
            let choices = [
                ("Small".to_owned(), Density::Least),
                ("Usual".to_owned(), Density::Nominal),
                ("By hand".to_owned(), Density::Most),
            ];
            let density = self.one_of("pads", place, &choices, new.density);
            new.density = density.unwrap_or(new.density);
        }
    }

    /// One field with a line of text.
    fn part_field(
        &mut self,
        new: &mut NewPart,
        spot: Spot,
        area: Area,
        hint: &str,
        is_wrong: bool,
    ) {
        let r = self.ui.feel(id(("new part", spot)), area);
        if r.held && new.now != Some(spot) {
            new.now = Some(spot);
        }
        let is_now = new.now == Some(spot);
        let edge = match (is_wrong, is_now) {
            (true, _) => theme::ERROR,
            (_, true) => self.ui.light,
            _ => theme::CONTROL,
        };
        self.ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, edge);
        let inner = area.inset(8.0, 0.0);
        let style = text(theme::BODY, theme::TEXT);
        if new.text(spot).is_empty() {
            self.ui.text(inner, Side::Left, hint, text(theme::BODY, theme::FAINT));
        }
        if is_now {
            self.ui.typed(id(("typed", spot)), inner, new.line_at(spot), LINE, style);
        } else {
            self.ui.text(inner, Side::Left, new.text(spot), style);
        }
    }

    fn pin_table(&mut self, new: &mut NewPart, area: Area) {
        let r = self.ui.feel(id("pin table"), area);
        if r.held {
            new.now = Some(Spot::Table);
        }
        let is_now = new.now == Some(Spot::Table);
        let edge = if is_now { self.ui.light } else { theme::CONTROL };
        self.ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, edge);
        let inner = area.inset(8.0, 6.0);
        let style = text(theme::BODY, theme::TEXT);
        if new.text(Spot::Table).is_empty() {
            let faint = text(theme::BODY, theme::FAINT);
            let words = "Copy the pin table out of the datasheet or a spreadsheet and paste it \
                         here. Each line needs a number and a name, in any order. A column with \
                         the type helps.";
            self.ui.paragraph(inner, words, LINE, faint);
        }
        let line = new.line_at(Spot::Table);
        let rows = line.text().split('\n').count();
        let caret = line.text()[..line.caret()].matches('\n').count() as f32 * LINE;
        if is_now && line.caret() != line.picked().start || !self.ui.input.text.is_empty() {
            self.ui.reveal("pin text", inner.h, caret, caret + LINE);
        }
        self.ui.scrolled("pin text", inner, |ui, at| {
            let h = rows as f32 * LINE;
            let place = Area { h, w: at.w - 8.0, ..at };
            if is_now {
                ui.typed(id("typed pins"), place, line, LINE, style);
            } else {
                for (i, words) in line.text().split('\n').enumerate() {
                    let row = Area { y: at.y + i as f32 * LINE, h: LINE, ..place };
                    if row.bottom() > inner.y && row.y < inner.bottom() {
                        ui.text(row, Side::Left, words, style);
                    }
                }
            }
            h
        });
    }

    /// The pins that were read, with what they do.
    fn list_pins(&mut self, new: &mut NewPart, area: Area) {
        self.ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, theme::PANEL_EDGE);
        let inner = area.inset(1.0, 1.0);
        if new.result.table.pins.is_empty() {
            let quiet = text(theme::BODY, theme::QUIET);
            self.ui.text(inner, Side::Center, "No pins yet. Paste the table first", quiet);
            return;
        }
        let (mut asked, mut said) = (new.asked.clone(), None);
        let pins = &new.result.table.pins;
        self.ui.scrolled("pin list", inner, |ui, at| {
            let mut y = at.y;
            for (i, pin) in pins.iter().enumerate() {
                let row = Area::new(at.x, y, at.w, ROW);
                y += ROW;
                let is_asked = asked.as_ref() == Some(&pin.number);
                if row.bottom() > inner.y && row.y < inner.bottom() {
                    let r = ui.sense(id(("pin of new", i)), row);
                    if r.hovered || is_asked {
                        ui.fill(row, 0.0, if is_asked { theme::PRESSED } else { theme::HOVER });
                    }
                    if r.clicked {
                        asked = (!is_asked).then(|| pin.number.clone());
                    }
                    let mut cells = row.inset(10.0, 0.0);
                    let quiet = text(theme::BODY, theme::QUIET);
                    ui.text(cells.cut_left(44.0), Side::Left, &pin.number, quiet);
                    let kind = cells.cut_right(160.0);
                    let words = match pin.is_kind_given {
                        true => kind_name(pin.kind).to_owned(),
                        false => format!("{}, a guess", kind_name(pin.kind)),
                    };
                    let color = if pin.is_kind_given { theme::QUIET } else { theme::WARNING };
                    ui.text(kind, Side::Left, &words, text(theme::BODY, color));
                    ui.text(cells, Side::Left, &pin.name, text(theme::BODY, theme::TEXT).medium());
                }
                if !is_asked {
                    continue;
                }
                for some in Kind::ALL.chunks(5) {
                    let mut row = Area::new(at.x, y, at.w - 8.0, ROW);
                    y += ROW;
                    let w = row.w / 5.0;
                    for &kind in some {
                        let place = row.cut_left(w).inset(1.0, 1.0);
                        let name = format!("kind {}", kind_name(kind));
                        if ui.button(&name, place, kind_name(kind), kind == pin.kind) {
                            said = Some((pin.number.clone(), kind));
                        }
                    }
                }
            }
            y - at.y
        });
        new.asked = asked;
        if let Some((number, kind)) = said {
            new.kinds.insert(number, kind);
            new.asked = None;
        }
    }

    /// The pictures at the right, and what there is to say.
    fn show_result(&mut self, new: &mut NewPart, missing: Option<&str>, area: Area) {
        let mut rest = area;
        let hints = new.hints();
        let quiet = text(theme::BODY, theme::QUIET);
        let mut notes: Vec<(&str, Color)> = Vec::new();
        let is_wrong = new.result.symbol_wrong.is_some()
            || new.result.wrong.as_ref().is_some_and(|w| w.0.is_some());
        notes.extend(missing.map(|m| (m, if is_wrong { theme::ERROR } else { theme::CONTROL })));
        notes.extend(hints.iter().map(|h| (h.as_str(), theme::WARNING)));
        let above = Area::new(0.0, -1e6, area.w, 0.0);
        let write = |ui: &mut Ui, at: Area| {
            let mut y = at.y;
            for (note, color) in &notes {
                ui.fill(Area::new(at.x + 1.0, y + 6.0, 6.0, 6.0), 3.0, *color);
                let place = Area::new(at.x + 18.0, y, at.w - 18.0, 6.0 * LINE);
                y += ui.paragraph(place, note, LINE, quiet) + 4.0;
            }
            y - at.y
        };
        let said = write(&mut self.ui, above);
        write(&mut self.ui, rest.cut_bottom(said));
        rest.cut_bottom(8.0);

        let first = rest.cut_top((rest.h * 0.54).floor());
        rest.cut_top(10.0);
        for (place, back) in [(first, theme::PAGE), (rest, theme::BOARD)] {
            self.ui.frame(place, theme::SMALL_RADIUS, back, theme::PANEL_EDGE);
        }
        let on = |back| text(theme::BODY, theme::QUIET.on(back));
        new.frame = first.inset(12.0, 12.0);
        if new.result.symbol.is_none() {
            self.ui.text(first, Side::Center, "The symbol appears here", on(theme::PAGE));
        }
        match &new.result.footprint {
            Some(made) => footprint(&mut self.ui, made, rest),
            None => drop(self.ui.text(
                rest,
                Side::Center,
                "The footprint appears here",
                on(theme::BOARD),
            )),
        }
    }

    /// Makes room for the next part, or keeps what was typed if this one could not be made.
    pub(crate) fn finish_new_part(&mut self, is_made: bool) {
        if std::mem::take(&mut self.new_part.sent) {
            if is_made {
                self.new_part = NewPart::default();
            } else {
                self.new_part.open = true;
            }
        }
    }

    pub(crate) fn choose_part_files(&mut self) {
        self.requests.push(Request::ChooseParts);
    }
}

/// Draws the pads as large as they fit, with the first one lit, and the name below.
fn footprint(ui: &mut Ui, made: &Made, area: Area) {
    let mut room = area.inset(12.0, 10.0);
    let name = room.cut_bottom(20.0);
    ui.text(name, Side::Left, &made.name, text(theme::SMALL, theme::QUIET));
    room.cut_bottom(6.0);
    let edges = made
        .pads
        .iter()
        .map(|(_, p)| [p.at.0.abs() + p.size.0 / 2.0, p.at.1.abs() + p.size.1 / 2.0]);
    let far = edges.fold([0.1f64; 2], |a, b| [a[0].max(b[0]), a[1].max(b[1])]);
    let k = (room.w as f64 / far[0]).min(room.h as f64 / far[1]).min(120.0) / 2.0;
    let middle = [room.x as f64 + room.w as f64 / 2.0, room.y as f64 + room.h as f64 / 2.0];
    // Balls and leads through the board are round, the first of these can be square.
    let first = made.pads.first().map(|p| p.0.clone());
    for (number, pad) in &made.pads {
        let (w, h) = ((pad.size.0 * k) as f32, (pad.size.1 * k) as f32);
        let x = (middle[0] + (pad.at.0 - pad.size.0 / 2.0) * k) as f32;
        let y = (middle[1] + (pad.at.1 - pad.size.1 / 2.0) * k) as f32;
        let is_first = Some(number) == first.as_ref();
        let color = if is_first { ui.light } else { theme::QUIET };
        ui.fill(Area::new(x, y, w, h), w.min(h) * 0.2, color);
        let style = text(theme::SMALL, theme::INK).medium();
        if h >= 13.0 && ui.width(number, style) + 4.0 <= w {
            ui.text(Area::new(x, y, w, h), Side::Center, number, style);
        }
    }
}
