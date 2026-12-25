//! Putting parts on a page: the window to choose one, and the part that hangs on the pointer.

use crate::app::App;
use crate::document::Document;
use crate::drawing::{Drawing, Tool, only_named};
use crate::icons::Icon;
use crate::input::Key;
use crate::joins::Rewired;
use crate::line::Line;
use crate::moving::Step;
use crate::page_change::free_name;
use crate::shelf::{self, Hit, Known, Place, Sample, Shelf};
use crate::spots::Spot;
use crate::theme::{self, Color};
use crate::trial::Attempt;
use crate::ui::{Area, Side, id, text};
use ecad_geom::Pt;
use ecad_library::Symbol;
use ecad_render::View;
use ecad_schematic::{Design, Edit, EditError, Mirror, Turn};
use ecad_sexpr::NodeId;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

const ROW: f32 = 42.0;

/// The window to choose a part.
pub(crate) struct Chooser {
    /// Only power symbols are offered.
    power: bool,
    query: Line,
    used: Vec<Known>,
    found: Vec<Hit>,
    chosen: usize,
    /// The last one that was asked for, and what came of it.
    pictured: Option<(Place, Result<Arc<Sample>, String>)>,
    asked: Option<(Place, Receiver<Result<Sample, String>>)>,
    /// The picture has changed.
    pub fresh: bool,
    /// Where the picture is on screen, in points.
    pub frame: Area,
    pointer: Option<[f32; 2]>,
}

/// Symbols of the libraries, or the promise of them.
#[derive(Default)]
pub(crate) struct Shelves {
    folder: PathBuf,
    ready: Option<Arc<Shelf>>,
    coming: Option<Receiver<Shelf>>,
}

/// A part that hangs on the pointer.
pub(crate) struct Held {
    sample: Arc<Sample>,
    value: Option<String>,
    unit: u32,
    steps: Vec<Step>,
    /// The reference on each sheet that shows the page.
    names: Vec<(String, String)>,
}

/// A symbol at its place.
struct NewSymbol {
    symbol: Arc<Sample>,
    at: Pt,
    unit: u32,
    value: Option<String>,
    steps: Vec<Step>,
    names: Vec<(String, String)>,
}

impl Attempt for NewSymbol {
    fn apply(&self, e: &mut Edit) -> Result<Vec<NodeId>, EditError> {
        let Symbol { doc, id, .. } = &self.symbol.symbol;
        let node = e.add_symbol(doc, id, self.at, self.unit)?;
        let mut turn = Turn::NONE;
        for step in &self.steps {
            match *step {
                Step::Turn(n) => {
                    for _ in 0..n.rem_euclid(4) {
                        e.rotate(&[node], self.at, true)?;
                        turn = turn.then(Turn::new(90, None));
                    }
                }
                Step::Flip | Step::Over => {
                    let way = match step {
                        Step::Flip => Mirror::LeftRight,
                        _ => Mirror::UpsideDown,
                    };
                    e.mirror(&[node], self.at, way)?;
                    turn = turn.then(Turn::new(0, Some(way)));
                }
            }
        }
        if let Some(value) = &self.value {
            e.set_field(node, "Value", value)?;
        }
        for (path, name) in &self.names {
            // Files before KiCad 7 have no place for this. There it stays `R?`.
            let _ = e.set_reference(node, path, name);
        }
        let pins = self.symbol.pins.get(self.unit as usize - 1).map_or(&[][..], Vec::as_slice);
        if let [a, b] = *pins {
            open_wire(e, self.at + turn.apply(a), self.at + turn.apply(b))?;
        }
        e.tidy()?;
        Ok(vec![node])
    }

    fn is_wired(&self) -> bool {
        true
    }

    fn judge(&self, mut r: Rewired) -> Rewired {
        // A part that is put into a wire is meant to divide its net.
        r.cut.clear();
        only_named(r)
    }
}

/// Takes the piece between two pins out of a wire that both of them are on.
fn open_wire(e: &mut Edit, a: Pt, b: Pt) -> Result<(), EditError> {
    let between = |[from, to]: [Pt; 2], p: Pt| {
        let (d, q) = (to - from, p - from);
        let cross = d.x as i64 * q.y as i64 - d.y as i64 * q.x as i64;
        let along = |a: i32, b: i32, v: i32| (a.min(b)..=a.max(b)).contains(&v);
        cross == 0 && along(from.x, to.x, p.x) && along(from.y, to.y, p.y)
    };
    let under = e.page().lines.iter().find(|l| {
        let line = [l.from, l.to];
        !l.is_bus && a != b && between(line, a) && between(line, b)
    });
    let Some((node, from, to)) = under.map(|l| (l.node, l.from, l.to)) else { return Ok(()) };
    let (first, last) = if from.distance(a) <= from.distance(b) { (a, b) } else { (b, a) };
    e.delete(&[node])?;
    e.add_wire(&[from, first], false)?;
    e.add_wire(&[last, to], false)?;
    Ok(())
}

impl Held {
    fn new(sample: Arc<Sample>, value: Option<String>) -> Held {
        Held { sample, value, unit: 1, steps: Vec::new(), names: Vec::new() }
    }

    pub fn at(&self, at: Pt) -> Box<dyn Attempt> {
        Box::new(NewSymbol {
            symbol: self.sample.clone(),
            at,
            unit: self.unit,
            value: self.value.clone(),
            steps: self.steps.clone(),
            names: self.names.clone(),
        })
    }

    pub fn is_power(&self) -> bool {
        self.sample.info.is_power
    }

    pub fn turn(&mut self, step: Step) {
        self.steps.push(step);
    }

    /// Finds a reference that is free. The next unit of a part has the one of the units before.
    pub fn name(&mut self, design: &Design, page: usize) {
        let has = |(path, name): &(String, String)| {
            let is = |p: &ecad_schematic::Part| {
                p.reference == *name && design.sheets[p.sheet].path == *path
            };
            design.parts.iter().any(is)
        };
        if self.unit > 1 && self.names.iter().all(has) {
            return;
        }
        self.unit = 1;
        self.names = free_names(design, page, &self.sample.info.reference);
    }

    fn next(&mut self) {
        self.unit = if self.unit < self.sample.info.units { self.unit + 1 } else { 1 };
    }

    /// What it is, in a word for the status line.
    fn title(&self) -> String {
        let name = &self.sample.info.name;
        let what = match &self.value {
            Some(value) => format!("{name} {value}"),
            None => name.clone(),
        };
        match (self.sample.info.units, self.names.first()) {
            (2.., Some((_, reference))) => {
                format!("{what}, unit {} of {reference}", self.unit)
            }
            (_, Some((_, reference))) if !self.is_power() => format!("{reference}  {what}"),
            _ => what,
        }
    }
}

/// A new reference on each sheet that shows a page.
fn free_names(design: &Design, page: usize, reference: &str) -> Vec<(String, String)> {
    let taken: HashSet<&str> = design.parts.iter().map(|p| p.reference.as_str()).collect();
    let stem = reference.trim_end_matches(|c: char| c.is_ascii_digit() || c == '?' || c == '*');
    let stem = if stem.is_empty() { "U" } else { stem };
    let mut names: Vec<(String, String)> = Vec::new();
    for sheet in design.sheets.iter().filter(|s| s.page == page) {
        let is_new = |n: &str| names.iter().any(|(_, other)| other == n);
        let free = free_name(stem, |n| taken.contains(n) || is_new(n));
        names.push((sheet.path.clone(), free));
    }
    names
}

impl Shelves {
    /// Starts to read the libraries for a project, if that is not done yet.
    fn want(&mut self, folder: &Path, wake: &crate::app::Wake) {
        if self.folder == folder && (self.ready.is_some() || self.coming.is_some()) {
            return;
        }
        self.folder = folder.to_owned();
        let (send, coming) = channel();
        let (folder, wake) = (folder.to_owned(), wake.clone());
        std::thread::spawn(move || {
            if send.send(Shelf::read(&folder)).is_ok() {
                wake();
            }
        });
        (self.ready, self.coming) = (None, Some(coming));
    }

    /// Reads everything again next time.
    pub fn forget(&mut self) {
        *self = Shelves::default();
    }

    /// Gives `true` when the symbols have just come.
    fn arrive(&mut self) -> bool {
        let Some(shelf) = self.coming.as_ref().and_then(|c| c.try_recv().ok()) else {
            return false;
        };
        (self.ready, self.coming) = (Some(Arc::new(shelf)), None);
        true
    }

    fn shelf(&self) -> Arc<Shelf> {
        self.ready.clone().unwrap_or_default()
    }
}

impl Chooser {
    pub fn query_mut(&mut self) -> &mut Line {
        &mut self.query
    }

    pub fn sample(&self) -> Option<&Sample> {
        self.pictured.as_ref().and_then(|(_, s)| s.as_ref().ok()).map(|s| &**s)
    }

    fn search(&mut self, shelf: &Shelf) {
        self.found = shelf.find(&self.used, self.query.text(), self.power);
        self.chosen = 0;
    }

    /// Has the chosen one pictured in the background.
    fn picture(&mut self, shelf: &Arc<Shelf>, doc: Option<&Document>, wake: &crate::app::Wake) {
        if let Some((at, answer)) = &self.asked
            && let Ok(sample) = answer.try_recv()
        {
            self.pictured = Some((*at, sample.map(Arc::new)));
            self.asked = None;
            self.fresh = true;
        }
        let Some(at) = self.found.get(self.chosen).map(|h| h.at) else { return };
        // One at a time: while one is made, the choice may go on.
        if self.asked.is_some() || self.pictured.as_ref().is_some_and(|p| p.0 == at) {
            return;
        }
        let known = shelf.known(&self.used, at).clone();
        // What is on a page is quickly taken from there.
        let here = matches!(at, Place::Used(_)).then(|| shelf.symbol(&known, design_of(doc)));
        let (send, answer) = channel();
        let (shelf, wake) = (shelf.clone(), wake.clone());
        rayon::spawn(move || {
            let symbol = here.unwrap_or_else(|| shelf.symbol(&known, None));
            let sample = symbol.and_then(|s| Sample::new(s, known.info));
            if send.send(sample).is_ok() {
                wake();
            }
        });
        self.asked = Some((at, answer));
    }

    /// The chosen one, ready to be placed.
    fn take(
        &mut self,
        shelf: &Shelf,
        doc: Option<&Document>,
        hit: &Hit,
    ) -> Result<Arc<Sample>, String> {
        if let Some((_, sample)) = self.pictured.take_if(|p| p.0 == hit.at) {
            return sample;
        }
        let known = shelf.known(&self.used, hit.at);
        let symbol = shelf.symbol(known, design_of(doc))?;
        Sample::new(symbol, known.info.clone()).map(Arc::new)
    }
}

fn design_of(doc: Option<&Document>) -> Option<&Design> {
    doc.and_then(|d| d.pages.as_ref()).map(|p| &p.design)
}

impl App {
    /// Opens the window to choose a part or a power symbol.
    pub(crate) fn choose_part(&mut self, power: bool) {
        self.drop_tool();
        let Some(doc) = &self.doc else { return };
        let folder = doc.path.parent().map(Path::to_owned).unwrap_or_default();
        self.shelves.want(&folder, &self.wake);
        self.shelves.arrive();
        let used = design_of(Some(doc)).map(shelf::used).unwrap_or_default();
        let mut chooser = Chooser {
            power,
            query: Line::default(),
            used,
            found: Vec::new(),
            chosen: 0,
            pictured: None,
            asked: None,
            fresh: true,
            frame: Area::default(),
            pointer: None,
        };
        chooser.search(&self.shelves.shelf());
        self.chooser = Some(chooser);
        self.hover(None);
    }

    /// Whether the libraries are still being read.
    pub fn is_reading_libraries(&self) -> bool {
        self.shelves.coming.is_some()
    }

    /// The names of what the window to choose a part offers, with their values.
    pub fn offered_parts(&self) -> Vec<String> {
        let Some(c) = &self.chooser else { return Vec::new() };
        let shelf = self.shelves.shelf();
        let name = |h: &Hit| {
            let id = &shelf.known(&c.used, h.at).id;
            h.value.as_ref().map_or(id.clone(), |v| format!("{id} {v}"))
        };
        c.found.iter().map(name).collect()
    }

    /// Hangs a part on the pointer.
    fn hold(&mut self, chooser: &mut Chooser, hit: &Hit) {
        let taken = chooser.take(&self.shelves.shelf(), self.doc.as_ref(), hit);
        match taken {
            Err(e) => self.tell(format!("This part cannot be used: {e}"), true),
            Ok(sample) => {
                self.select(Vec::new());
                self.drag = None;
                let tool = if chooser.power { Tool::Power } else { Tool::Part };
                self.drawing = Some(Drawing::holding(tool, Held::new(sample, hit.value.clone())));
                if let Some(p) = self.pointer {
                    self.draw_to(p);
                }
            }
        }
    }

    /// Puts down the part that hangs on the pointer, and holds the next one.
    pub(crate) fn put_part(&mut self, at: Spot) {
        let Some(held) = self.drawing.as_ref().and_then(|d| d.part.as_ref()) else { return };
        let (what, label) = (held.at(at.at), format!("Place {}", held.sample.info.name));
        self.commit(&label, &*what, |_| Some(Vec::new()));
        let pages = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        if let (Some(d), Some(pages)) = (&mut self.drawing, pages) {
            // The next one is shown once the pointer goes on.
            d.trial = None;
            if let Some(held) = &mut d.part {
                held.next();
                held.name(&pages.design, pages.design.sheets[pages.sheet].page);
            }
        }
        self.changed.all();
    }

    pub(crate) fn part_note(&self) -> Option<String> {
        let held = self.drawing.as_ref()?.part.as_ref()?;
        Some(format!("{}   Click to place it   R turns, F mirrors, Esc ends", held.title()))
    }

    pub(crate) fn show_chooser(&mut self, window: Area) {
        let Some(mut c) = self.chooser.take() else { return };
        if self.shelves.arrive() {
            let chosen = c.found.get(c.chosen).map(|h| h.at);
            c.search(&self.shelves.shelf());
            // What the design has keeps its place.
            if let Some(Place::Used(_)) = chosen {
                c.chosen = c.found.iter().position(|h| Some(h.at) == chosen).unwrap_or(0);
            }
        }
        let shelf = self.shelves.shelf();
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.35));
        let (mut go, mut close) = (None, false);
        let typed = std::mem::take(&mut self.ui.input.text);
        let before = c.query.text().to_owned();
        c.query.insert(&typed);
        let mods = self.ui.input.mods;
        let w = 880.0f32.min(window.w - 24.0);
        let h = 560.0f32.min(window.h - 24.0);
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(12.0), w, h);
        let view = h - 52.0 - 12.0;
        for key in std::mem::take(&mut self.ui.input.keys) {
            let last = c.found.len().saturating_sub(1);
            match key {
                Key::Escape => close = true,
                Key::Enter => go = c.found.get(c.chosen).cloned(),
                Key::Down | Key::Tab => c.chosen = (c.chosen + 1).min(last),
                Key::Up => c.chosen = c.chosen.saturating_sub(1),
                Key::PageDown => c.chosen = (c.chosen + 8).min(last),
                Key::PageUp => c.chosen = c.chosen.saturating_sub(8),
                key => {
                    c.query.key(key, mods);
                }
            }
            let top = c.chosen as f32 * ROW;
            self.ui.reveal("parts", view, top, top + ROW);
        }
        if c.query.text() != before {
            c.search(&shelf);
            self.ui.reveal("parts", view, 0.0, ROW);
            // Enter in the same moment means what is found now.
            go = go.and_then(|_| c.found.first().cloned());
        }

        self.ui.panel(area);
        let mut rest = area;
        let mut field = rest.cut_top(52.0);
        let icon = if c.power { Icon::Power } else { Icon::Part };
        self.ui.icon(field.cut_left(48.0), icon, 18.0, theme::QUIET);
        field.cut_right(16.0);
        if c.query.text().is_empty() {
            let hint = match c.power {
                true => "Find a power symbol, such as GND or +3V3",
                false => "Find a part by name, use or value, such as LM358, op amp or 10k",
            };
            self.ui.text(field, Side::Left, hint, text(16.0, theme::FAINT));
        }
        let style = text(16.0, theme::TEXT);
        self.ui.typed(id("part query"), field, &mut c.query, field.h, style);
        self.ui.fill(Area::new(area.x + 1.0, rest.y, area.w - 2.0, 1.0), 0.0, theme::PANEL_EDGE);
        rest = rest.inset(0.0, 6.0);

        let side = rest.cut_right(if w > 620.0 { 340.0 } else { 0.0 });
        let list = rest;
        if c.found.is_empty() {
            let place = Area { h: ROW, ..list };
            let what = match self.is_reading_libraries() {
                true => "Reading the libraries",
                false if shelf.symbols.is_empty() => "No symbol libraries on this computer",
                false => "Nothing found",
            };
            self.ui.text(place, Side::Center, what, text(theme::BODY, theme::QUIET));
        }
        let mut chosen = c.chosen;
        let moved = self.ui.input.pointer != c.pointer && c.pointer.is_some();
        c.pointer = self.ui.input.pointer;
        self.ui.scrolled("parts", list, |ui, at| {
            for (i, hit) in c.found.iter().enumerate() {
                let row = Area::new(at.x + 6.0, at.y + i as f32 * ROW, at.w - 12.0, ROW);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                let r = ui.sense(id(("part", i)), row);
                if r.hovered && moved {
                    chosen = i;
                }
                if r.clicked {
                    go = Some(hit.clone());
                }
                if i == c.chosen {
                    ui.fill(row, theme::SMALL_RADIUS, theme::PRESSED);
                }
                let known = shelf.known(&c.used, hit.at);
                let bare = known.info.description.is_empty();
                let mut inner = row.inset(12.0, if bare { 12.0 } else { 4.0 });
                let mut first = inner.cut_top(18.0);
                let note = match known.used {
                    0 => known.id.split_once(':').map_or(String::new(), |(l, _)| l.to_owned()),
                    n => format!("{n} in this design"),
                };
                let used = ui.width(&note, text(theme::SMALL, theme::FAINT));
                let place = first.cut_right(used.min(first.w * 0.5) + 1.0);
                ui.text(place, Side::Right, &note, text(theme::SMALL, theme::FAINT));
                first.cut_right(12.0);
                let title = text(theme::BODY, theme::TEXT).medium();
                let wide = ui.text(first, Side::Left, &known.info.name, title);
                if let Some(value) = &hit.value {
                    first.cut_left(wide + 8.0);
                    ui.text(first, Side::Left, value, text(theme::BODY, theme::ACCENT).medium());
                }
                let quiet = text(theme::SMALL, theme::QUIET);
                ui.text(inner.cut_top(16.0), Side::Left, &known.info.description, quiet);
            }
            c.found.len() as f32 * ROW
        });
        c.chosen = chosen;
        c.picture(&shelf, self.doc.as_ref(), &self.wake);
        self.show_sample(&mut c, &shelf, side);

        if self.ui.input.pressed.is_some() && !self.ui.hovers(area) {
            close = true;
        }
        if let Some(hit) = go {
            self.hold(&mut c, &hit);
        } else if !close {
            self.chooser = Some(c);
        }
    }

    /// The picture of the chosen part, and what there is to know about it.
    fn show_sample(&mut self, c: &mut Chooser, shelf: &Shelf, area: Area) {
        c.frame = Area::default();
        if area.w < 1.0 {
            return;
        }
        let mut rest = area.inset(12.0, 6.0);
        rest.cut_left(-6.0);
        let picture = rest.cut_top(rest.h * 0.56);
        self.ui.frame(picture, theme::SMALL_RADIUS, theme::FIELD, theme::PANEL_EDGE);
        let Some(hit) = c.found.get(c.chosen) else { return };
        let known = shelf.known(&c.used, hit.at);
        match &c.pictured {
            Some((_, Ok(_))) => c.frame = picture.inset(10.0, 10.0),
            Some((at, Err(e))) if *at == hit.at => {
                let quiet = text(theme::SMALL, theme::QUIET);
                self.ui.paragraph(picture.inset(16.0, 16.0), e, 16.0, quiet);
            }
            _ => {}
        }
        rest.cut_top(12.0);
        let title = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(22.0), Side::Left, &known.info.name, title);
        let quiet = text(theme::BODY, theme::QUIET);
        let mut words = rest;
        words.h = 54.0;
        let used = self.ui.paragraph(words, &known.info.description, 18.0, quiet);
        rest.cut_top(used + 8.0);
        let info = &known.info;
        let pins = match (info.pins, info.units) {
            (n, 1) => n.to_string(),
            (n, units) => format!("{n} in {units} units, placed one after the other"),
        };
        let shown = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        let library = known.id.split_once(':').map(|(l, _)| l.to_owned());
        for (label, value) in [
            ("Pins", (!info.is_power).then_some(pins)),
            ("Library", library),
            ("Footprint", shown(&info.footprint)),
            ("Datasheet", shown(&info.datasheet)),
        ] {
            let Some(value) = value else { continue };
            let mut row = rest.cut_top(20.0);
            if row.bottom() > area.bottom() {
                break;
            }
            let name = text(theme::SMALL, theme::FAINT);
            self.ui.text(row.cut_left(70.0), Side::Left, label, name);
            self.ui.text(row, Side::Left, &value, text(theme::SMALL, theme::TEXT));
        }
        if shelf.symbols.is_empty() && !self.is_reading_libraries() {
            let words = "KiCad's symbol libraries were not found on this computer, so only the \
                         parts that this design has are listed.";
            rest.cut_top(8.0);
            self.ui.paragraph(rest, words, 16.0, text(theme::SMALL, theme::WARNING));
        }
    }

    /// How the picture of the chosen part is drawn, and its corner in pixels.
    pub(crate) fn sample_view(&self) -> Option<(View, [f32; 2])> {
        let c = self.chooser.as_ref().filter(|c| c.frame.w > 0.0)?;
        let sample = c.sample()?;
        let k = self.ui.scale;
        let corner = [(c.frame.x * k).round(), (c.frame.y * k).round()];
        let size = [(c.frame.w * k) as u32, (c.frame.h * k) as u32];
        let mut view = View::fit(sample.bounds, size[0], size[1]);
        // Small ones do not fill it.
        view.scale = view.scale.min(12e-6 * k as f64);
        view.thinnest = k;
        Some((view, corner))
    }
}
