//! Variants: the same board with other parts on it. One list chooses which one is shown, on the
//! schematic and on the board alike, and makes, renames and deletes them. What is changed about a
//! part while one is chosen is only for that one.

use crate::app::App;
use crate::around::first_large;
use crate::document::Document;
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, id, text};
use ecad_board::EditError;
use ecad_schematic::{Design, Variant, natural_order, unescape};
use std::sync::Arc;

const ROW: f32 = 44.0;
const FIELD: f32 = 52.0;
const MOST: usize = 7;
/// For what is different.
const LINE: f32 = 18.0;
const NAMES: f32 = 90.0;
const LINES: usize = 10;
/// The first version of schematics that can be raised to one with variants, that of KiCad 8.
const OLDEST: u32 = 20230620;

/// What the design is called without a variant.
pub(crate) const STANDARD: &str = "Standard";

/// One of the variants, or the design without one, whose name is empty.
#[derive(Clone)]
struct Listed {
    name: String,
    /// The parts that differ, and how.
    parts: Vec<(String, String)>,
}

/// Something to do, one row of the list.
#[derive(Clone)]
enum Deed {
    Choose(Listed),
    /// A new one, like another or without any difference.
    Make {
        like: Option<String>,
    },
    Rename,
}

pub(crate) struct Variants {
    query: Line,
    all: Vec<Listed>,
    /// The one that is shown.
    now: String,
    /// The one that gets a new name.
    renames: Option<String>,
    /// Whether new ones can be made and others changed.
    open: bool,
    found: Vec<Deed>,
    chosen: usize,
    trouble: Option<String>,
}

impl Variants {
    pub fn query_mut(&mut self) -> &mut Line {
        &mut self.query
    }

    fn typed(&self) -> &str {
        self.query.text().trim()
    }

    fn deeds(&self) -> Vec<Deed> {
        if self.renames.is_some() {
            return vec![Deed::Rename];
        }
        let typed = self.typed().to_lowercase();
        let fits = |l: &&Listed| title(&l.name).to_lowercase().contains(&typed);
        let mut out: Vec<Deed> = self.all.iter().filter(fits).cloned().map(Deed::Choose).collect();
        let is_taken = self.all.iter().any(|l| title(&l.name).to_lowercase() == typed);
        if self.open && !typed.is_empty() && !is_taken {
            out.push(Deed::Make { like: None });
            let now = Some(self.now.clone()).filter(|n| !n.is_empty());
            out.extend(now.map(|n| Deed::Make { like: Some(n) }));
        }
        out
    }

    /// What a row says, and more about it below.
    fn words(&self, deed: &Deed) -> (String, String) {
        match deed {
            Deed::Choose(l) if l.name.is_empty() => {
                (STANDARD.to_owned(), "All parts as they are drawn".to_owned())
            }
            Deed::Choose(l) => {
                let names: Vec<&str> = l.parts.iter().map(|p| &*p.0).collect();
                let note = match names[..] {
                    [] => "No part differs yet".to_owned(),
                    [one] => format!("{one} differs"),
                    [..] if names.len() <= 6 => {
                        format!("{} parts differ: {}", names.len(), names.join(", "))
                    }
                    _ => format!("{} parts differ: {}…", names.len(), names[..6].join(", ")),
                };
                (l.name.clone(), note)
            }
            Deed::Make { like: None } => (
                format!("Make “{}”", self.typed()),
                "Starts like the standard. Then change its parts".to_owned(),
            ),
            Deed::Make { like: Some(other) } => (
                format!("Make “{}” out of “{other}”", self.typed()),
                format!("Starts with all that is different in {other}"),
            ),
            Deed::Rename => {
                let old = self.renames.as_deref().unwrap_or("");
                let new = match self.typed() {
                    "" => "Type its new name".to_owned(),
                    new => format!("Rename “{old}” to “{new}”"),
                };
                (new, "Its parts stay as they are".to_owned())
            }
        }
    }
}

pub(crate) fn title(name: &str) -> &str {
    if name.is_empty() { STANDARD } else { name }
}

/// What a variant says about a part, in words.
struct Said<'a> {
    fields: &'a [(String, String)],
    fitted: Option<bool>,
    in_bom: Option<bool>,
    on_board: Option<bool>,
}

impl Said<'_> {
    /// `usual` is how a field is without the variant.
    fn words(self, usual: impl Fn(&str) -> Option<String>) -> String {
        let mut out = Vec::new();
        let flag = |on: Option<bool>, yes: &str, no: &str| {
            on.map(|on| if on { yes } else { no }.to_owned())
        };
        out.extend(flag(self.fitted, "fitted", "not fitted"));
        for (name, new) in self.fields {
            let old = usual(name).unwrap_or_default();
            if old == *new {
                continue;
            }
            let show = |s: &str| if s.is_empty() { "nothing".to_owned() } else { unescape(s) };
            let what = if name == "Value" { String::new() } else { format!("{name} ") };
            out.push(format!("{what}{} instead of {}", show(new), show(&old)));
        }
        out.extend(flag(self.in_bom, "in the parts list", "not in the parts list"));
        out.extend(flag(self.on_board, "on the board", "not on the board"));
        first_large(&out.join(", "))
    }
}

fn differences(doc: &Document, variant: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    match &doc.pages {
        Some(pages) => {
            let design = &pages.design;
            for part in &design.parts {
                let Some(d) = design.difference(part, variant) else { continue };
                let usual = &design.page(part.sheet).symbols[part.symbol];
                let said = Said {
                    fields: &d.fields,
                    fitted: d.dnp.map(|out| !out).filter(|on| *on == usual.dnp),
                    in_bom: d.in_bom.filter(|on| *on != usual.in_bom),
                    on_board: d.on_board.filter(|on| *on != usual.on_board),
                };
                let mut words = said.words(|name| usual.field(name).map(str::to_owned));
                if d.symbol.is_some() && words.is_empty() {
                    words = "Another symbol".to_owned();
                }
                out.push((part.reference.clone(), words));
            }
            for (i, sheet) in design.sheets.iter().enumerate() {
                if design.sheet_difference(i, variant).is_some_and(|d| d.dnp == Some(true)) {
                    out.push((sheet.own_name.clone(), "None of its parts are fitted".to_owned()));
                }
            }
        }
        None => {
            for f in &doc.board.footprints {
                let Some(d) = f.difference(variant) else { continue };
                let said = Said {
                    fields: &d.fields,
                    fitted: d.dnp.map(|out| !out),
                    in_bom: d.in_bom,
                    on_board: None,
                };
                let words = said.words(|name| doc.usual_text(f, name));
                out.push((f.reference().to_owned(), words));
            }
        }
    }
    out.retain(|p| !p.1.is_empty());
    out.sort_by(|a, b| natural_order(&a.0, &b.0));
    out.dedup();
    out
}

impl Document {
    /// The name of the variant that is shown, or nothing.
    pub fn variant(&self) -> &str {
        match &self.pages {
            Some(p) => p.design.variant(),
            None => self.board.variant(),
        }
    }

    pub(crate) fn find_variants(&self) -> Vec<Variant> {
        match &self.pages {
            Some(p) => p.design.variants(),
            None => self.board.variants(),
        }
    }

    /// Shows everything as it is in a variant. Tells whether there is such a one.
    pub fn choose_variant(&mut self, name: &str) -> bool {
        if self.variant() == name {
            return true;
        }
        if self.is_schematic() {
            return self.choose_on_pages(name);
        }
        let kept = self.kept();
        let known = Arc::make_mut(&mut self.board).choose_variant(name);
        if known {
            self.redraw();
            self.selection = self.found(&kept);
        }
        known
    }

    /// Makes a change to the variants of a schematic. `about` is the one that it is about.
    fn change_variants(
        &mut self,
        about: &str,
        f: impl FnOnce(&mut Design) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        let Some(pages) = &self.pages else { return Ok(()) };
        let mut design = pages.design.clone();
        let says = |all: &[ecad_schematic::Difference]| all.iter().any(|d| d.variant == about);
        let on = |p: &ecad_schematic::Page| {
            p.symbols.iter().flat_map(|s| &s.instances).any(|i| says(&i.variants))
                || p.sheets.iter().flat_map(|s| &s.variants).any(|v| says(&v.1))
        };
        let changed: Vec<usize> =
            (0..).zip(&design.pages).filter(|(_, p)| on(&p.1)).map(|p| p.0).collect();
        f(&mut design)?;
        self.names_changed = true;
        match changed.is_empty() {
            // Names alone are no change that can be taken back.
            true => {
                if let Some(pages) = &mut self.pages {
                    pages.replace(design);
                }
                self.variants = self.find_variants();
            }
            false => self.take_design(design, &changed),
        }
        Ok(())
    }

    fn make_variant(&mut self, name: &str, like: Option<&str>) -> Result<(), EditError> {
        if self.is_schematic() {
            let pages = self.pages.iter().flat_map(|p| &p.design.pages);
            if let Some((_, old)) = pages.into_iter().find(|(_, p)| p.version < OLDEST) {
                let why = "variants need a file of KiCad 8 or newer. Save it there once";
                return Err(EditError::Unsupported(old.doc.root(), why));
            }
            return self.change_variants(like.unwrap_or(""), |d| match like {
                Some(like) => d.copy_variant(like, name),
                None => {
                    d.describe_variant(name, "");
                    Ok(())
                }
            });
        }
        let mut all = self.board.variants();
        all.push(Variant { name: name.to_owned(), ..Variant::default() });
        self.change(&format!("Make variant {name}"), |e| e.list_variants(&all).map(|()| None))
    }

    fn delete_variant(&mut self, name: &str) -> Result<(), EditError> {
        if self.is_schematic() {
            return self.change_variants(name, |d| d.delete_variant(name));
        }
        let mut all = self.board.variants();
        all.retain(|v| v.name != name);
        let differ = self.board.footprints.iter().filter(|f| f.difference(name).is_some());
        let differ: Vec<_> = differ.map(|f| f.node).collect();
        self.change(&format!("Delete variant {name}"), |e| {
            for f in differ {
                e.vary(f, name, ecad_schematic::Vary::Same)?;
            }
            e.list_variants(&all).map(|()| None)
        })
    }
}

impl App {
    /// The half that says which variants there are: the schematic, if there is one.
    fn home(&mut self) -> Option<&mut Document> {
        let other = self.other.as_mut().map(|o| &mut o.doc).filter(|d| d.is_schematic());
        other.or(self.doc.as_mut())
    }

    /// Whether the design has variants at all.
    pub(crate) fn has_variants(&self) -> bool {
        self.halves().any(|d| !d.variants.is_empty() || !d.variant().is_empty())
    }

    /// Shows both halves as they are in a variant, or without one if `name` is empty.
    pub fn choose_variant(&mut self, name: &str) {
        self.cancel_move();
        self.settle();
        let shown = self.doc.as_mut().is_none_or(|d| d.choose_variant(name));
        if !shown && let Some(doc) = &mut self.doc {
            doc.choose_variant("");
        }
        if let Some(other) = &mut self.other
            && !other.doc.choose_variant(name)
        {
            other.doc.choose_variant("");
        }
        self.after_change();
        if !shown {
            self.behind = true;
            let keys = self.keys_for(crate::app::Command::Update);
            self.tell(format!("The board does not know {name} yet. {keys} updates it"), false);
        }
    }

    /// Makes the half that was read or changed last show the same variant as the other one.
    pub(crate) fn agree_on_variant(&mut self) {
        let schematic = self.halves().find(|d| d.is_schematic()).or(self.doc.as_ref());
        let Some(name) = schematic.map(|d| d.variant().to_owned()) else { return };
        for doc in self.doc.iter_mut().chain(self.other.as_mut().map(|o| &mut o.doc)) {
            if !doc.choose_variant(&name) {
                doc.choose_variant("");
            }
        }
    }

    pub(crate) fn open_variants(&mut self) {
        self.settle();
        self.cancel_move();
        let open = !self.looks_only();
        let Some(doc) = self.home() else { return };
        let names =
            std::iter::once(String::new()).chain(doc.variants.iter().map(|v| v.name.clone()));
        let list = |name: String| Listed { parts: differences(doc, &name), name };
        let all: Vec<Listed> = names.map(list).collect();
        let now = doc.variant().to_owned();
        let chosen = all.iter().position(|l| l.name == now).unwrap_or(0);
        let mut v = Variants {
            query: Line::default(),
            all,
            now,
            renames: None,
            open,
            found: Vec::new(),
            chosen,
            trouble: None,
        };
        v.found = v.deeds();
        self.palette = None;
        self.variants = Some(v);
        self.hover(None);
    }

    /// What the list of variants offers.
    pub fn offered_variants(&self) -> Vec<String> {
        let Some(v) = &self.variants else { return Vec::new() };
        v.found.iter().map(|d| v.words(d).0).collect()
    }

    fn do_with_variant(&mut self, mut v: Variants, deed: Deed) {
        let name = v.typed().to_owned();
        let has_board = self.halves().any(|d| !d.is_schematic());
        let Some(home) = self.home() else { return };
        let is_schematic = home.is_schematic();
        let (done, show, words) = match deed {
            Deed::Choose(l) => {
                let is_new = l.name != v.now;
                self.choose_variant(&l.name);
                let edits = is_new && !l.name.is_empty() && v.open;
                if edits && self.doc.as_ref().is_some_and(|d| d.variant() == l.name) {
                    let words = "What you change about a part now is only for it";
                    self.tell(format!("{} is shown. {words}", l.name), false);
                }
                return;
            }
            Deed::Make { like } => {
                let words =
                    format!("{name} is shown. What you change about a part now is only for it");
                (home.make_variant(&name, like.as_deref()), name, words)
            }
            Deed::Rename => {
                let old = v.renames.clone().unwrap_or_default();
                if name.is_empty() || name == old {
                    v.trouble = Some("Type its new name first".to_owned());
                    self.variants = Some(v);
                    return;
                }
                let done = home.change_variants(&old, |d| d.rename_variant(&old, &name));
                let show = if v.now == old { name.clone() } else { v.now.clone() };
                let words = format!("{old} is called {name} now");
                (done, show, words)
            }
        };
        if let Err(e) = done {
            v.trouble = Some(first_large(&e.to_string()));
            self.variants = Some(v);
            return;
        }
        self.behind |= is_schematic && has_board;
        self.choose_variant(&show);
        self.tell(words, false);
    }

    fn drop_variant(&mut self, v: &Variants, name: &str) {
        let has_board = self.halves().any(|d| !d.is_schematic());
        let Some(home) = self.home() else { return };
        let (is_schematic, had) = (home.is_schematic(), !differences(home, name).is_empty());
        if let Err(e) = home.delete_variant(name) {
            return self.tell(format!("This did not work: {e}"), true);
        }
        self.behind |= is_schematic && has_board;
        self.choose_variant(if v.now == name { "" } else { &v.now });
        let back = if had { ". Ctrl Z brings it back" } else { "" };
        self.tell(format!("{name} is deleted{back}"), false);
        self.open_variants();
    }

    /// Says in the bar which variant is shown. A click opens the list.
    pub(crate) fn variant_sign(&mut self, row: &mut Area) {
        let Some(doc) = self.doc.as_ref().filter(|_| self.has_variants()) else { return };
        let name = title(doc.variant()).to_owned();
        let is_standard = doc.variant().is_empty();
        let style = match is_standard {
            true => text(theme::BODY, theme::QUIET),
            false => text(theme::BODY, theme::TEXT).semibold(),
        };
        let w = self.ui.width(&name, style).min(130.0) + 34.0;
        if row.w < w + 90.0 {
            return;
        }
        let place = row.cut_left(w + 8.0);
        let field = Area { w, ..place }.inset(0.0, 6.0);
        let r = self.ui.sense(id("variant"), field);
        let lit = self.ui.glide(id("variant lit"), r.hovered as u8 as f32);
        let edge = theme::PANEL_EDGE.mix(theme::CONTROL, lit);
        self.ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, edge);
        if !is_standard {
            let bar = Area { y: field.bottom() - 2.0, h: 2.0, ..field };
            self.ui.fill(bar, 0.0, self.ui.light);
        }
        let mut inner = field.inset(9.0, 0.0);
        let sign = inner.cut_right(14.0);
        self.ui.icon(sign, Icon::Below, 14.0, theme::QUIET.mix(theme::TEXT, lit));
        self.ui.text(inner, Side::Left, &name, style);
        if r.hovered {
            self.tip = Some((field, crate::app::Command::Variants));
        }
        if r.clicked {
            self.run(crate::app::Command::Variants);
        }
    }

    /// What is different in the one that is lit.
    fn different(&mut self, deed: Option<&Deed>, w: f32) -> Vec<(String, String)> {
        let Some(Deed::Choose(l)) = deed else { return Vec::new() };
        let style = text(theme::SMALL, theme::TEXT);
        let mut out: Vec<(String, String)> = Vec::new();
        for (n, (name, words)) in l.parts.iter().enumerate() {
            let lines = self.ui.wrapped(words, w - NAMES, 2, style);
            if out.len() + lines.len() >= LINES && n + 1 < l.parts.len() {
                out.push((String::new(), format!("and {} more", l.parts.len() - n)));
                break;
            }
            for (i, line) in lines.into_iter().enumerate() {
                out.push((if i == 0 { name.clone() } else { String::new() }, line));
            }
        }
        out
    }

    pub(crate) fn show_variants(&mut self, window: Area) {
        const ABOUT: &str = "A variant is the same board with other parts on it, such as one \
                             without the radio. Type a name to make one, then change parts as usual.";
        let Some(mut v) = self.variants.take() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.35));
        let typed = std::mem::take(&mut self.ui.input.text);
        let before = v.query.text().to_owned();
        v.query.insert(&typed);
        let (mut go, mut close) = (None, false);
        let (mut rename, mut delete) = (false, false);
        let last = v.found.len().saturating_sub(1);
        let mods = self.ui.input.mods;
        for key in std::mem::take(&mut self.ui.input.keys) {
            match key {
                Key::Escape if v.renames.is_some() => {
                    (v.renames, v.query) = (None, Line::default());
                    v.found = v.deeds();
                }
                Key::Escape => close = true,
                Key::Enter => go = Some(v.chosen),
                Key::Down | Key::Tab => v.chosen = (v.chosen + 1).min(last),
                Key::Up => v.chosen = v.chosen.saturating_sub(1),
                Key::F(2) => rename = true,
                Key::Delete if v.query.text().is_empty() => delete = true,
                key => drop(v.query.key(key, mods)),
            }
        }
        if v.query.text() != before {
            (v.trouble, v.chosen) = (None, 0);
            v.found = v.deeds();
        }
        let deeds = std::mem::take(&mut v.found);
        let w = 560.0f32.min(window.w - 24.0);
        let rows = deeds.len().clamp(1, MOST) as f32 * ROW;
        let foot = if v.trouble.is_some() { 38.0 } else { 0.0 };
        let mut details = self.different(deeds.get(v.chosen), w - 36.0);
        if v.all.len() == 1 && v.open && v.typed().is_empty() {
            let lines = self.ui.wrapped(ABOUT, w - 36.0, 3, text(theme::SMALL, theme::TEXT));
            details = lines.into_iter().map(|l| (String::new(), l)).collect();
        }
        let names = if details.iter().all(|d| d.0.is_empty()) { 0.0 } else { NAMES };
        let more = if details.is_empty() { 0.0 } else { details.len() as f32 * LINE + 24.0 };
        let h = FIELD + 12.0 + rows + foot + more;
        let area = Area::new((window.w - w) / 2.0, (window.h * 0.2).max(12.0), w, h);
        self.ui.panel(area);
        let mut rest = area;
        let mut field = rest.cut_top(FIELD);
        self.ui.icon(field.cut_left(48.0), Icon::Copy, 18.0, theme::QUIET);
        field.cut_right(16.0);
        if v.query.text().is_empty() {
            let hint = match (&v.renames, v.open) {
                (Some(_), _) => "New name of the variant",
                (_, true) => "Find a variant, or type a name for a new one",
                (_, false) => "Find a variant",
            };
            self.ui.text(field, Side::Left, hint, text(16.0, theme::FAINT));
        }
        let style = text(16.0, theme::TEXT);
        self.ui.typed(id("variant query"), field, &mut v.query, field.h, style);
        self.ui.fill(Area::new(area.x + 1.0, rest.y, area.w - 2.0, 1.0), 0.0, theme::PANEL_EDGE);
        if let Some(trouble) = &v.trouble {
            let row = rest.cut_bottom(foot).inset(18.0, 0.0);
            self.ui.text(row, Side::Left, trouble, text(theme::BODY, theme::WARNING));
        }
        if !details.is_empty() {
            let mut below = rest.cut_bottom(more);
            self.ui.fill(Area { h: 1.0, ..below }.inset(1.0, 0.0), 0.0, theme::PANEL_EDGE);
            below = below.inset(18.0, 12.0);
            for (name, line) in &details {
                let mut row = below.cut_top(LINE);
                let quiet = text(theme::SMALL, theme::QUIET);
                let place = row.cut_left(names);
                self.ui.text(Area { w: names - 8.0, ..place }, Side::Left, name, quiet);
                self.ui.text(row, Side::Left, line, text(theme::SMALL, theme::TEXT));
            }
        }
        let can_rename = self.home().is_some_and(|d| d.is_schematic());
        let list = rest.inset(0.0, 6.0);
        if deeds.is_empty() {
            let quiet = text(theme::BODY, theme::QUIET);
            self.ui.text(list, Side::Center, "Nothing found", quiet);
        }
        self.ui.scrolled("variants", list, |ui, at| {
            for (i, deed) in deeds.iter().enumerate() {
                let row = Area::new(at.x + 6.0, at.y + i as f32 * ROW, at.w - 12.0, ROW);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                let r = ui.sense(id(("variant", i)), row);
                let over = ui.hovers(row);
                if i == v.chosen {
                    ui.fill(row, theme::SMALL_RADIUS, theme::PRESSED);
                } else if over {
                    ui.fill(row, theme::SMALL_RADIUS, theme::HOVER);
                }
                let mut pressed = false;
                let mut inner = row.inset(12.0, 4.0);
                let sign = inner.cut_left(22.0);
                if let Deed::Choose(l) = deed {
                    if l.name == v.now {
                        ui.icon(Area { x: sign.x - 4.0, ..sign }, Icon::Check, 16.0, ui.light);
                    }
                    if v.open && !l.name.is_empty() && (over || i == v.chosen) {
                        let mut tools = inner.cut_right(60.0).inset(0.0, 4.0);
                        let bin = tools.cut_right(28.0);
                        if ui.icon_button(&format!("delete variant {i}"), bin, Icon::Delete, false)
                        {
                            (v.chosen, delete, pressed) = (i, true, true);
                        }
                        let pen = tools.cut_right(30.0);
                        if can_rename
                            && ui.icon_button(&format!("rename {i}"), pen, Icon::Text, false)
                        {
                            (v.chosen, rename, pressed) = (i, true, true);
                        }
                    }
                }
                if r.clicked && !pressed {
                    go = Some(i);
                }
                let (title, note) = v.words(deed);
                let head = text(theme::BODY, theme::TEXT).medium();
                ui.text(inner.cut_top(18.0), Side::Left, &title, head);
                ui.text(inner, Side::Left, &note, text(theme::SMALL, theme::QUIET));
            }
            deeds.len() as f32 * ROW
        });
        let outside =
            self.ui.input.pressed.is_some() && self.ui.input.pointer.is_some_and(|p| !area.has(p));
        if close || outside {
            return;
        }
        let lit = match deeds.get(v.chosen) {
            Some(Deed::Choose(l)) if v.open && !l.name.is_empty() => Some(l.name.clone()),
            _ => None,
        };
        if let Some(name) = &lit {
            if delete {
                return self.drop_variant(&v, name);
            }
            if rename && can_rename {
                (v.renames, v.query, v.chosen) = (Some(name.clone()), Line::new(name.clone()), 0);
                v.found = v.deeds();
                self.variants = Some(v);
                return;
            }
        }
        let deed = go.and_then(|i| deeds.get(i)).cloned();
        v.found = deeds;
        match deed {
            Some(deed) => self.do_with_variant(v, deed),
            None => self.variants = Some(v),
        }
    }

    /// Crosses out the parts of the board that are not fitted.
    pub(crate) fn cross_out(&mut self) {
        if self.shows_live() {
            return;
        }
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let k = self.ui.scale;
        let [w, h] = self.camera.size();
        let color = theme::QUIET.fade(0.8);
        let mut lines = Vec::new();
        for (i, f) in (0u32..).zip(&doc.board.footprints) {
            if !f.has_attribute("dnp") {
                continue;
            }
            let b = doc.body(i);
            let [a, b] = [b.min, b.max]
                .map(|p| self.camera.to_screen([p.x as f64, p.y as f64]).map(|v| v as f32 / k));
            let [x, y] = [0, 1].map(|i| (a[i].min(b[i]), a[i].max(b[i])));
            let is_seen = x.1 > 0.0 && y.1 > 0.0 && x.0 < w as f32 / k && y.0 < h as f32 / k;
            if is_seen && x.1 - x.0 > 3.0 {
                lines.push(([x.0, y.0], [x.1, y.1]));
                lines.push(([x.0, y.1], [x.1, y.0]));
            }
        }
        for (a, b) in lines {
            self.ui.line(a, b, 1.25, color);
        }
    }
}
