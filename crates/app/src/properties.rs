//! The panel that says what the selection is, and where its settings are changed.

use crate::app::{App, Command};
use crate::document::{Document, Target};
use crate::facts::{Link, Unit};
use crate::icons::Icon;
use crate::input::Key;
use crate::joins::Joints;
use crate::keep;
use crate::line::Line;
use crate::settings::{Control, Setting};
use crate::theme;
use crate::ui::{Area, Side, id, text};

const FACT: f32 = 26.0;
const ACTIONS: f32 = 40.0;
/// Height of a line in a field with several.
const LINE: f32 = 19.0;
/// Most things that can be changed in one step from here.
const MOST: usize = 2000;

/// One thing said about the selection.
struct Row {
    name: String,
    value: String,
    set: Option<Setting>,
    /// Without the variant that is shown, if that is something else.
    usual: Option<String>,
}

/// What the panel shows.
#[derive(Default)]
struct Card {
    kind: String,
    title: String,
    title_set: Option<Setting>,
    rows: Vec<Row>,
    /// Fields can be added.
    open: bool,
    links_title: String,
    links: Vec<Link>,
}

/// A setting that is being typed.
pub(crate) struct Typing {
    /// `None` while the name of a new field is typed.
    what: Option<Setting>,
    pub line: Line,
    before: String,
    /// Where the field was drawn last.
    area: Area,
}

/// A list to choose a setting from.
pub(crate) struct Menu {
    under: Area,
    what: Setting,
    options: Vec<String>,
    chosen: usize,
    /// Leaves only the options with this in them. For long lists.
    query: Line,
}

impl Menu {
    /// More would have to be scrolled through.
    const FEW: usize = 12;

    pub fn is_long(&self) -> bool {
        self.options.len() > Menu::FEW
    }

    fn shown(&self) -> Vec<String> {
        let query = self.query.text().trim().to_lowercase();
        let fits = |o: &&String| o.to_lowercase().contains(&query);
        self.options.iter().filter(fits).cloned().collect()
    }
}

impl Document {
    /// The settings that all of the selection has.
    fn shared(&self) -> Vec<(String, Setting)> {
        let Some((&first, others)) = self.selection.split_first() else { return Vec::new() };
        let mut all = self.settings(first);
        if others.is_empty() {
            return all;
        }
        if others.len() >= MOST {
            return Vec::new();
        }
        // Names are for one thing only.
        all.retain(|(name, s)| !name.is_empty() || *s == Setting::Layer);
        for &t in others {
            let has = self.settings(t);
            all.retain(|s| has.contains(s));
            if all.is_empty() {
                break;
            }
        }
        all
    }

    /// The value that all of the selection has in common.
    fn common(&self, s: &Setting, unit: Unit) -> Option<String> {
        let mut all = self.selection.iter().map(|t| self.setting(*t, s, unit));
        let first = all.next()?;
        all.all(|v| v == first).then_some(first)
    }

    fn card(&self, unit: Unit) -> Card {
        let settings = self.shared();
        let set = |name: &str| settings.iter().find(|s| s.0 == name).map(|s| s.1.clone());
        if let [target] = *self.selection.as_slice() {
            let facts = self.facts(target, unit);
            let own = facts.rows.into_iter().map(|(n, v)| (n.to_owned(), v)).chain(facts.fields);
            let mut rows: Vec<Row> = own
                .map(|(name, value)| {
                    let set = set(&name);
                    let usual = set.as_ref().and_then(|s| self.usual(target, s));
                    Row { name, value, set, usual }
                })
                .collect();
            // What one changes most comes first.
            let first = ["Value", "Footprint"];
            rows.sort_by_key(|r| first.iter().position(|f| r.name == *f).unwrap_or(first.len()));
            return Card {
                kind: facts.kind,
                title: facts.title,
                title_set: set(""),
                rows,
                open: settings.iter().any(|s| s.1 == Setting::InPartsList),
                links_title: facts.links_title,
                links: facts.links,
            };
        }
        let count = |f: fn(&Target) -> bool| self.selection.iter().filter(|t| f(t)).count();
        let parts = count(|t| matches!(t, Target::Part(_)));
        let nets = count(|t| matches!(t, Target::Net(_)));
        let others = count(|t| matches!(t, Target::Item(_)));
        let (whole, other) = match self.is_schematic() {
            true => ("Parts, labels and sheets", "Wires and others"),
            false => ("Parts", "Tracks, vias and others"),
        };
        let counts = [(whole, parts), ("Nets", nets), (other, others)];
        let counts = counts.into_iter().filter(|c| c.1 > 0);
        let mut rows: Vec<Row> = counts
            .map(|(name, n)| Row {
                name: name.to_owned(),
                value: n.to_string(),
                set: None,
                usual: None,
            })
            .collect();
        rows.extend(settings.into_iter().map(|(name, s)| Row {
            name: if name.is_empty() { "Layer".to_owned() } else { name },
            value: match self.common(&s, unit) {
                Some(text) if s == Setting::Place => keep::words(&text, unit),
                Some(text) => text,
                None => "different".to_owned(),
            },
            set: Some(s),
            usual: None,
        }));
        Card { title: format!("{} selected", self.selection.len()), rows, ..Card::default() }
    }
}

impl App {
    /// Starts to change a setting of the selection, or changes it if a click is enough.
    fn begin(&mut self, what: Setting, under: Area) {
        let Some(doc) = &self.doc else { return };
        if what == Setting::Field("Footprint".to_owned()) {
            return self.choose_footprint();
        }
        let before = doc.common(&what, self.unit).unwrap_or_default();
        match doc.control(&what) {
            Control::Toggle => {
                let new = if before == "yes" { "no" } else { "yes" };
                self.set(&what, new);
            }
            Control::Choose(options) => {
                let now = match what {
                    Setting::Place => keep::choice_of(&before),
                    _ => &before,
                };
                let chosen = options.iter().position(|o| o == now).unwrap_or(0);
                self.menu = Some(Menu { under, what, options, chosen, query: Line::default() });
            }
            control => {
                let mut line = Line::new(before.clone());
                line.tall = control == Control::TypeLines;
                self.panels = true;
                self.typing = Some(Typing { what: Some(what), line, before, area: under });
            }
        }
    }

    /// Starts with the first of these settings that the selection has.
    pub(crate) fn begin_with(&mut self, wanted: &[Setting]) {
        if self.refuses() {
            return;
        }
        self.settle();
        self.cancel_move();
        let Some(doc) = &self.doc else { return };
        let has = doc.shared();
        let first = match wanted {
            [] => has.first().map(|s| s.1.clone()),
            all => all.iter().find(|w| has.iter().any(|s| s.1 == **w)).cloned(),
        };
        match (first, doc.selection.is_empty()) {
            (Some(s), _) => self.begin(s, Area::default()),
            (None, true) => self.tell("Select something first".to_owned(), false),
            (None, false) => self.tell("There is nothing to type here".to_owned(), false),
        }
    }

    /// Changes a setting of the selection. Gives `false` if that cannot be done.
    pub(crate) fn set(&mut self, what: &Setting, new: &str) -> bool {
        if *what == Setting::Place { self.set_place(new) } else { self.set_directly(what, new) }
    }

    /// Lets one type a setting that has a list to choose from as well.
    pub(crate) fn type_setting(&mut self, what: Setting, under: Area) {
        let Some(doc) = &self.doc else { return };
        let before = doc.common(&what, self.unit).unwrap_or_default();
        let line = Line::new(before.clone());
        self.panels = true;
        self.typing = Some(Typing { what: Some(what), line, before, area: under });
    }

    pub(crate) fn set_directly(&mut self, what: &Setting, new: &str) -> bool {
        if self.refuses() {
            return false;
        }
        let shifts = matches!(what, Setting::X | Setting::Y | Setting::Angle);
        let held = if shifts { self.held(&self.picked()) } else { Vec::new() };
        let unit = self.unit;
        let Some(doc) = &mut self.doc else { return false };
        let targets = doc.selection.clone();
        let before = doc.pages.as_ref().map(Joints::of);
        if let Err(why) = doc.set(&targets, what, new, unit) {
            self.tell(why, true);
            return false;
        }
        let taken = *what == Setting::Reference
            && matches!(doc.selection.as_slice(), [t] if doc.is_taken(*t, new.trim()));
        let rewired = doc.pages.as_ref().zip(before);
        let rewired = rewired.and_then(|(p, b)| b.compare(&p.design, &p.nets).words(true));
        self.behind |= self.on_schematic();
        self.after_change();
        if shifts {
            self.keep_up(&format!("Change the {}", what.name()), held);
        }
        if let Some(words) = rewired {
            self.tell(format!("{words}. Ctrl Z takes it back"), true);
        } else if taken {
            self.tell(format!("Another part is called {} too", new.trim()), true);
        }
        true
    }

    /// Takes over what was typed. Gives `false` if that cannot be done.
    pub(crate) fn settle(&mut self) -> bool {
        let Some(typing) = self.typing.take() else { return true };
        let Some(what) = &typing.what else { return true };
        if typing.line.text() == typing.before {
            return true;
        }
        self.set(what, typing.line.text())
    }

    /// Goes to the next setting that can be typed, or the one before.
    fn settle_and_step(&mut self, back: bool) {
        let here = self.typing.as_ref().and_then(|t| t.what.clone());
        if !self.settle() {
            return;
        }
        let Some(doc) = &self.doc else { return };
        // In the order in which they are shown.
        let card = doc.card(self.unit);
        let title = card.title_set.into_iter();
        let mut all: Vec<Setting> =
            title.chain(card.rows.into_iter().filter_map(|r| r.set)).collect();
        let mut seen = Vec::new();
        all.retain(|s| {
            let new = !seen.contains(s);
            seen.push(s.clone());
            new && matches!(doc.control(s), Control::Type | Control::TypeLines)
        });
        let at = all.iter().position(|s| Some(s) == here.as_ref());
        let next = match (at, back) {
            (Some(i), false) => i + 1,
            (Some(i), true) => i.wrapping_sub(1),
            (None, _) => 0,
        };
        if let Some(next) = all.get(next) {
            self.begin(next.clone(), Area::default());
        }
    }

    /// Hands what was typed to the field that is open.
    fn type_on(&mut self) {
        let Some(typing) = &mut self.typing else { return };
        let typed = std::mem::take(&mut self.ui.input.text);
        if !typed.is_empty() {
            typing.line.insert(&typed);
        }
        let mods = self.ui.input.mods;
        for key in std::mem::take(&mut self.ui.input.keys) {
            let Some(typing) = &mut self.typing else { return };
            match key {
                Key::Escape => self.typing = None,
                Key::Enter if mods.shift && typing.line.tall => typing.line.insert("\n"),
                Key::Enter if typing.what.is_none() => self.name_field(),
                Key::Enter => {
                    let again = (typing.what.clone(), typing.line.clone(), typing.before.clone());
                    let area = typing.area;
                    if !self.settle() {
                        let (what, line, before) = again;
                        self.typing = Some(Typing { what, line, before, area });
                    }
                }
                Key::Tab => self.settle_and_step(mods.shift),
                key => {
                    typing.line.key(key, mods);
                }
            }
        }
        let outside = |t: &Typing| !self.ui.hovers(t.area);
        if self.ui.input.pressed.is_some() && self.typing.as_ref().is_some_and(outside) {
            self.settle();
        }
    }

    /// A new field has a name now, and gets its value next.
    fn name_field(&mut self) {
        let Some(typing) = self.typing.take() else { return };
        let name = typing.line.text().trim();
        if !name.is_empty() {
            self.begin(Setting::Field(name.to_owned()), typing.area);
        }
    }

    /// What the selection is, from the top of `area` down. Gives how high it is.
    pub(crate) fn facts(&mut self, area: Area) -> f32 {
        self.type_on();
        let Some(doc) = &self.doc else { return 0.0 };
        let mut card = doc.card(self.unit);
        let looks_only = self.looks_only();
        if looks_only {
            // Then these are only words.
            card.rows.iter_mut().for_each(|r| r.set = None);
            (card.title_set, card.open) = (None, false);
        }
        let actions = if looks_only { 6.0 } else { ACTIONS };
        let typed = self.typing.as_ref().and_then(|t| t.what.clone());
        // A field that is new, or had nothing in it.
        if let Some(Setting::Field(name)) = &typed
            && card.title_set != typed
            && !card.rows.iter().any(|r| r.set == typed)
        {
            let (name, value) = (name.clone(), String::new());
            card.rows.push(Row { name, value, set: typed.clone(), usual: None });
        }
        let lines = match &self.typing {
            Some(t) if t.line.tall => t.line.text().split('\n').count().min(8) as f32,
            _ => 0.0,
        };
        let head_height = if card.kind.is_empty() { 48.0 } else { 62.0 };
        // The words get more room while they are typed, and a line that says how.
        let extra = if lines > 0.0 { (lines - 1.0) * LINE + 27.0 } else { 0.0 };
        let mut wanted = head_height + extra + actions + card.rows.len() as f32 * FACT + 12.0;
        if card.open {
            wanted += FACT;
        }
        let is_edge = !looks_only && self.has_edge();
        if is_edge {
            wanted += theme::BUTTON + 8.0;
        }
        if !card.links.is_empty() {
            wanted += 34.0 + card.links.len() as f32 * theme::ROW;
        }
        let fans = !looks_only && self.is_worth_fanning();
        if fans {
            wanted += theme::BUTTON + 8.0;
        }
        let area = Area { h: wanted.min(area.h), ..area };
        let mut rest = area;
        let head = rest.cut_top(head_height + extra).inset(theme::PADDING, 0.0);
        let mut title = Area { h: 48.0, ..head };
        if !card.kind.is_empty() {
            let kind = Area { y: head.y + 10.0, h: 18.0, ..head };
            self.ui.text(kind, Side::Left, &card.kind, text(theme::SMALL, theme::QUIET));
            title = Area { y: head.y + 29.0, h: 22.0, ..head };
        }
        let (mut begin, mut reset) = (None, None);
        let style = text(theme::TITLE, theme::TEXT).semibold();
        let is_typed = |s: &Option<Setting>| s.is_some() && *s == typed;
        // A setting can be in the title and in a row. Then the row is where it is typed.
        let in_row = card.rows.iter().any(|r| is_typed(&r.set));
        if is_typed(&card.title_set) && !in_row {
            let tall = Area { y: title.y - 2.0, h: title.h + 4.0, ..title };
            let field = match lines > 0.0 {
                true => Area { y: tall.y + 5.0, h: lines * LINE + 8.0, ..tall },
                false => tall,
            };
            self.field(field, "", if lines > 0.0 { theme::BODY } else { theme::TITLE });
            if lines > 0.0 {
                let hint = Area { y: field.bottom() + 2.0, h: 18.0, ..field };
                let quiet = text(theme::SMALL, theme::FAINT);
                self.ui.text(hint, Side::Left, "Shift Enter starts a new line", quiet);
            }
        } else {
            let mut place = title;
            place.w -= 28.0;
            if let Some(s) = &card.title_set {
                let w = self.ui.width(&card.title, style).min(place.w).max(24.0) + 12.0;
                let spot = Area::new(place.x - 6.0, place.y, w, place.h);
                if self.live(spot, "title") {
                    begin = Some((s.clone(), spot));
                }
            }
            self.ui.text(place, Side::Left, &card.title, style);
        }
        let close = Area::new(area.right() - 36.0, area.y + 8.0, 28.0, 28.0);
        if self.ui.icon_button("unselect", close, Icon::Close, false) {
            self.select(Vec::new());
        }
        let row = rest.cut_top(actions);
        if !looks_only {
            self.actions(row);
        }
        if fans {
            let row = rest.cut_top(theme::BUTTON).inset(theme::PADDING, 0.0);
            rest.cut_top(8.0);
            self.offer_fanout(row);
        }
        // Names stand in one column, and what they say in another.
        let quiet = text(theme::BODY, theme::QUIET);
        let mut column = 0.0f32;
        for row in card.rows.iter().filter(|r| !r.set.as_ref().is_some_and(Setting::is_tick)) {
            column = column.max(self.ui.width(&row.name, quiet));
        }
        let column = (column + 12.0).min((area.w - 2.0 * theme::PADDING) * 0.5);
        for row in &card.rows {
            if rest.h < FACT {
                break;
            }
            let area = rest.cut_top(FACT).inset(theme::PADDING, 0.0);
            if let Some(s) = row.set.as_ref().filter(|s| s.is_tick())
                && matches!(row.value.as_str(), "yes" | "no")
            {
                let mut tick = area;
                if let Some(usual) = &row.usual
                    && self.usually(&mut tick, usual)
                {
                    reset = Some((s.clone(), usual.clone()));
                }
                if self.ui.check(&row.name, tick, &row.name, row.value == "yes") {
                    begin = Some((s.clone(), area));
                }
                continue;
            }
            let mut place = area;
            let name = place.cut_left(column);
            self.ui.text(Area { w: column - 8.0, ..name }, Side::Left, &row.name, quiet);
            let mut field = Area::new(place.x, area.y + 2.0, place.w, FACT - 4.0);
            if is_typed(&row.set) {
                let hint = if row.set == Some(Setting::Place) { keep::HINT } else { "" };
                self.field(field, hint, theme::BODY);
                continue;
            }
            let nothing = row.value.is_empty() || row.value == "different";
            let value = if row.value.is_empty() { "none" } else { &row.value };
            let style = text(theme::BODY, if nothing { theme::FAINT } else { theme::TEXT });
            if let (Some(s), Some(usual)) = (&row.set, &row.usual)
                && self.usually(&mut field, usual)
            {
                reset = Some((s.clone(), usual.clone()));
            }
            let mut words = field.inset(7.0, 0.0);
            if let Some(s) = &row.set {
                let r = self.ui.sense(id(("setting", &row.name)), field);
                let lit = self.ui.glide(id(("setting lit", &row.name)), r.hovered as u8 as f32);
                let edge = theme::PANEL_EDGE.mix(theme::CONTROL, lit);
                self.ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, edge);
                if r.clicked {
                    begin = Some((s.clone(), field));
                }
                let sign = match s {
                    Setting::Shape | Setting::Layer | Setting::Net | Setting::Place => {
                        Some(Icon::Below)
                    }
                    _ if self.on_schematic() && *s == Setting::Field("Footprint".to_owned()) => {
                        Some(Icon::Search)
                    }
                    _ => None,
                };
                if let Some(sign) = sign {
                    let place = words.cut_right(14.0);
                    self.ui.icon(place, sign, 14.0, theme::QUIET.mix(theme::TEXT, lit));
                }
            }
            self.ui.text(words, Side::Left, value, style);
        }
        if card.open && rest.h >= FACT {
            let row = rest.cut_top(FACT).inset(theme::PADDING, 0.0);
            if self.typing.as_ref().is_some_and(|t| t.what.is_none()) {
                let field = Area::new(row.x - 6.0, row.y + 1.0, row.w + 12.0, FACT - 2.0);
                self.field(field, "Name of the field", theme::BODY);
            } else {
                let quiet = text(theme::BODY, theme::FAINT);
                let label = "Add a field";
                let w = self.ui.width(label, quiet) + 12.0;
                let spot = Area::new(row.x - 6.0, row.y + 1.0, w, FACT - 2.0);
                if self.live(spot, label) {
                    let line = Line::default();
                    let before = String::new();
                    self.typing = Some(Typing { what: None, line, before, area: spot });
                }
                self.ui.text(row, Side::Left, label, quiet);
            }
        }
        if let Some((what, usual)) = reset {
            self.set(&what, &usual);
        } else if let Some((what, spot)) = begin {
            self.begin(what, spot);
        }
        if is_edge && rest.h > theme::BUTTON {
            rest.cut_top(4.0);
            let row = rest.cut_top(theme::BUTTON).inset(theme::PADDING, 0.0);
            if self.ui.side_button("board shape", row, "Shape and size") {
                self.run(Command::Outline);
            }
        }
        if !card.links.is_empty() {
            self.links(rest, &card);
        }
        area.h
    }

    /// Says at the right end of a row what it is without the variant. Gives `true` if it was clicked
    /// to have that back.
    fn usually(&mut self, row: &mut Area, usual: &str) -> bool {
        let words = match usual {
            "" => "usually none".to_owned(),
            usual => format!("usually {usual}"),
        };
        let quiet = text(theme::SMALL, theme::QUIET);
        let w = self.ui.width(&words, quiet).min(row.w * 0.5) + 12.0;
        let spot = row.cut_right(w);
        let is_clicked = self.live(spot, &words);
        self.ui.text(spot.inset(6.0, 0.0), Side::Left, &words, quiet);
        is_clicked
    }

    /// Lights up something that can be changed. Gives `true` if it was clicked.
    fn live(&mut self, spot: Area, name: &str) -> bool {
        let r = self.ui.sense(id(("setting", name)), spot);
        let lit = self.ui.glide(id(("setting lit", name)), r.hovered as u8 as f32);
        self.ui.frame(spot, 4.0, theme::HOVER.fade(lit), theme::PANEL_EDGE.fade(lit));
        r.clicked
    }

    /// The field that is typed in.
    fn field(&mut self, area: Area, hint: &str, size: f32) {
        let Some(typing) = &mut self.typing else { return };
        typing.area = area;
        self.ui.frame(area, 4.0, theme::FIELD, self.ui.light.fade(0.8));
        let line_height = if typing.line.tall { LINE } else { area.h };
        let style = text(size, theme::TEXT);
        self.ui.typed(id("typing"), area.inset(6.0, 0.0), &mut typing.line, line_height, style);
        if typing.line.text().is_empty() {
            self.ui.text(area.inset(6.0, 0.0), Side::Left, hint, text(size, theme::FAINT));
        }
    }

    /// What belongs to the selection, or leads on from it.
    fn links(&mut self, mut rest: Area, card: &Card) {
        let head = rest.cut_top(34.0).inset(theme::PADDING, 0.0);
        let head = Area { y: head.y + 8.0, h: 22.0, ..head };
        self.ui.text(head, Side::Left, &card.links_title, text(theme::SMALL, theme::QUIET));
        rest.h -= 8.0;
        let (mut go, mut over) = (None, None);
        self.ui.scrolled("links", rest, |ui, at| {
            let mut y = at.y;
            for (i, link) in card.links.iter().enumerate() {
                let area = Area::new(at.x + 6.0, y, at.w - 12.0, theme::ROW);
                y += theme::ROW;
                if area.bottom() < rest.y || area.y > rest.bottom() {
                    continue;
                }
                let r = ui.sense(id(("link", i)), area);
                if r.hovered {
                    ui.fill(area, theme::SMALL_RADIUS, theme::HOVER);
                    over = Some(link.target);
                }
                if r.clicked {
                    go = Some(link.target);
                }
                let mut inner = area.inset(6.0, 0.0);
                let label = text(theme::BODY, theme::TEXT).medium();
                let used = ui.text(inner, Side::Left, &link.label, label);
                inner.cut_left(used + 12.0);
                ui.text(inner, Side::Right, &link.note, text(theme::BODY, theme::QUIET));
            }
            y - at.y
        });
        if let Some(target) = go {
            self.go_to(target);
        } else if self.ui.covered {
            self.hover(over.and_then(|goal| self.doc.as_ref()?.here(goal)));
        }
    }

    /// The list that is open, over everything else.
    pub(crate) fn choose_from_menu(&mut self, window: Area) {
        const ROW: f32 = 26.0;
        const ROWS: f32 = Menu::FEW as f32;
        let Some(mut menu) = self.menu.take() else { return };
        self.ui.covered = true;
        let (long, mods) = (menu.is_long(), self.ui.input.mods);
        let typed = std::mem::take(&mut self.ui.input.text);
        if long && !typed.is_empty() {
            menu.query.insert(&typed);
            menu.chosen = 0;
        }
        let rows = (menu.options.len() as f32).min(ROWS) * ROW + 10.0;
        let field = if long { 34.0 } else { 0.0 };
        let (w, h) = (if long { 240.0 } else { 190.0 }, rows + field);
        let x = (menu.under.right() - w).max(6.0);
        let below = menu.under.bottom() + 4.0;
        let y = if below + h > window.h - 8.0 { menu.under.y - 4.0 - h } else { below };
        let area = Area::new(x, y.max(8.0), w, h);
        let mut done = false;
        let mut take = false;
        for key in std::mem::take(&mut self.ui.input.keys) {
            let last = menu.shown().len().saturating_sub(1);
            match key {
                Key::Escape => done = true,
                Key::Enter => take = true,
                Key::Down => menu.chosen = (menu.chosen + 1).min(last),
                Key::Up => menu.chosen = menu.chosen.saturating_sub(1),
                key if long && menu.query.key(key, mods) => menu.chosen = 0,
                _ => {}
            }
            let top = menu.chosen as f32 * ROW;
            self.ui.reveal("menu", rows - 10.0, top, top + ROW);
        }
        let shown = menu.shown();
        let count = shown.len();
        self.ui.panel(area);
        let mut rest = area;
        if long {
            let place = rest.cut_top(field + 4.0).inset(5.0, 5.0);
            self.ui.frame(place, theme::SMALL_RADIUS, theme::FIELD, self.ui.light.fade(0.8));
            let inner = place.inset(9.0, 0.0);
            if menu.query.text().is_empty() {
                let hint = text(theme::BODY, theme::FAINT);
                self.ui.text(inner, Side::Left, "Type to find one", hint);
            }
            let style = text(theme::BODY, theme::TEXT);
            self.ui.typed(id("menu query"), inner, &mut menu.query, place.h, style);
        }
        self.ui.scrolled("menu", rest.inset(0.0, 5.0), |ui, at| {
            for (i, option) in shown.iter().enumerate() {
                let row = Area::new(at.x + 5.0, at.y + i as f32 * ROW, at.w - 10.0, ROW);
                let r = ui.sense(id(("menu", i)), row);
                if r.hovered || i == menu.chosen {
                    let back = if r.hovered { theme::PRESSED } else { theme::HOVER };
                    ui.fill(row, theme::SMALL_RADIUS, back);
                }
                if r.clicked {
                    (menu.chosen, take) = (i, true);
                }
                ui.text(row.inset(9.0, 0.0), Side::Left, option, text(theme::BODY, theme::TEXT));
            }
            count as f32 * ROW
        });
        if take && let Some(option) = shown.get(menu.chosen) {
            match option == keep::TYPED {
                true => self.type_setting(menu.what, menu.under),
                false => drop(self.set(&menu.what, option)),
            }
        } else if !done && (self.ui.input.pressed.is_none() || self.ui.hovers(area)) {
            self.menu = Some(menu);
        }
    }
}
