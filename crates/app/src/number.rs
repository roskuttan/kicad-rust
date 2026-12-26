//! Gives the parts of a schematic their numbers, and shows first which ones change.

use crate::app::{App, Command};
use crate::document::Document;
use crate::input::Key;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, text};
use ecad_project::{NumberOrder, NumberRange, NumberRules};
use ecad_schematic::{Renamed, Renumber};

const ROW: f32 = 26.0;
/// How wide one new name is in the list.
const COLUMN: f32 = 160.0;

/// The page to number parts.
pub struct Numbering {
    which: Renumber,
    rules: NumberRules,
    /// What would change.
    renamed: Vec<Renamed>,
}

impl Numbering {
    fn look(&mut self, doc: &Document) {
        let Some(pages) = &doc.pages else { return };
        let parts = pages.design.real_parts();
        self.renamed = pages.design.numbers(&parts, self.which, &self.rules);
        let key = |r: &Renamed| {
            let prefix = r.to.trim_end_matches(|c: char| c.is_ascii_digit());
            (prefix.to_owned(), r.to[prefix.len()..].parse::<u32>().unwrap_or(0))
        };
        self.renamed.sort_by_cached_key(key);
    }
}

impl App {
    /// Numbers the parts that have none at once. If all have one, a page asks how to number anew.
    pub(crate) fn number_parts(&mut self) {
        if let Some(page) = self.numbers().filter(|n| n.which == Renumber::New) {
            let keys = self.keys_for(Command::Number);
            if self.give_numbers(&page)
                && let Some(notice) = &mut self.notice
            {
                notice.text += &format!(". {keys} again numbers all anew");
            }
            return;
        }
        self.palette = None;
        self.numbering = self.numbers();
    }

    fn numbers(&self) -> Option<Numbering> {
        let doc = self.doc.as_ref()?;
        let pages = doc.pages.as_ref()?;
        let rules = pages.design.project.numbers.clone();
        let mut page = Numbering { which: Renumber::New, rules, renamed: Vec::new() };
        page.look(doc);
        if page.renamed.is_empty() {
            page.which = Renumber::All;
            page.look(doc);
        }
        Some(page)
    }

    /// The old and new names of the parts that would change.
    pub fn new_numbers(&self) -> Vec<(&str, &str)> {
        let all = self.numbering.iter().flat_map(|n| &n.renamed);
        all.map(|r| (r.from.as_str(), r.to.as_str())).collect()
    }

    /// Numbers the parts that have none, without a question.
    pub(crate) fn number_new_parts(&mut self) {
        if let Some(page) = self.numbers().filter(|n| n.which == Renumber::New) {
            self.give_numbers(&page);
        }
    }

    /// Says whether there was something to do.
    fn give_numbers(&mut self, page: &Numbering) -> bool {
        let mut touched = Vec::new();
        self.change_design("Number the parts", |all, _| {
            let parts = all.refresh().real_parts();
            let renamed = all.number(&parts, page.which, &page.rules)?;
            let design = all.refresh();
            let on = |r: &Renamed| design.sheets[design.parts[r.part].sheet].page;
            touched.extend(renamed.iter().map(on));
            Ok(None)
        });
        if touched.is_empty() {
            return false;
        }
        if let Some(doc) = &mut self.doc {
            doc.touched.extend(touched);
            if let Some(pages) = &mut doc.pages {
                // New parts go on in the same way.
                pages.design.project.numbers = page.rules.clone();
            }
        }
        let words = match page.renamed.len() {
            1 => "1 part has a new number".to_owned(),
            n => format!("{n} parts have new numbers"),
        };
        let board = if self.has_other_half() { ". F8 brings them to the board" } else { "" };
        self.tell(format!("{words}{board}"), false);
        true
    }

    pub(crate) fn show_numbering(&mut self, window: Area) {
        let Some(mut page) = self.numbering.take() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.45));
        let (mut go, mut close) = (false, false);
        for key in std::mem::take(&mut self.ui.input.keys) {
            match key {
                Key::Enter => go = true,
                Key::Escape => close = true,
                _ => {}
            }
        }
        let w = 600.0f32.min(window.w - 24.0);
        let columns = ((w - 48.0) / COLUMN).floor().max(1.0);
        let tall = (page.renamed.len() as f32 / columns).ceil() * ROW;
        // It keeps its size while one tries what the choices do.
        let list = (8.0 * ROW).min((window.h - 320.0).max(ROW));
        let h = 36.0 + 22.0 + 14.0 + 3.0 * 40.0 + 6.0 + 24.0 + list + 18.0 + 34.0;
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let head = text(theme::TITLE, theme::TEXT).semibold();
        let (body, quiet) = (text(theme::BODY, theme::TEXT), text(theme::BODY, theme::QUIET));
        self.ui.text(rest.cut_top(22.0), Side::Left, "Number the parts", head);
        rest.cut_top(14.0);

        let (which, rules) = (page.which, page.rules.clone());
        let wide = 330.0f32.min(w - 48.0 - 90.0);
        let mut line = || {
            let mut row = rest.cut_top(32.0);
            rest.cut_top(8.0);
            (row.cut_right(wide), row)
        };
        let choices = [
            ("Unnumbered".to_owned(), Renumber::New),
            ("All".to_owned(), Renumber::All),
            ("All, units anew".to_owned(), Renumber::AllAndRegroup),
        ];
        let (place, name) = line();
        self.ui.text(name, Side::Left, "Which parts", body);
        page.which = self.one_of("which", place, &choices, which).unwrap_or(which);
        let choices = [
            ("By columns".to_owned(), NumberOrder::LeftToRight),
            ("By rows".to_owned(), NumberOrder::TopToBottom),
        ];
        let (place, name) = line();
        self.ui.text(name, Side::Left, "Order on a page", body);
        let order = self.one_of("order", place, &choices, rules.order);
        page.rules.order = order.unwrap_or(rules.order);
        let choices = [
            ("1, 2, 3".to_owned(), NumberRange::Whole),
            ("Sheet 2: 201".to_owned(), NumberRange::Hundreds),
            ("Sheet 2: 2001".to_owned(), NumberRange::Thousands),
        ];
        let (place, name) = line();
        self.ui.text(name, Side::Left, "Numbers", body);
        let range = self.one_of("range", place, &choices, rules.range);
        page.rules.range = range.unwrap_or(rules.range);
        if (page.which != which || page.rules != rules)
            && let Some(doc) = &self.doc
        {
            page.look(doc);
        }

        rest.cut_top(6.0);
        let words = match page.renamed.len() {
            0 => "Nothing changes".to_owned(),
            1 => "1 part gets a new number".to_owned(),
            n => format!("{n} parts get new numbers"),
        };
        self.ui.text(rest.cut_top(24.0), Side::Left, &words, quiet);
        let place = rest.cut_top(list);
        self.ui.scrolled("numbers", place, |ui, at| {
            for (i, r) in page.renamed.iter().enumerate() {
                let (column, row) = (i as f32 % columns, (i as f32 / columns).floor());
                let y = at.y + row * ROW;
                if y + ROW < place.y || y > place.bottom() {
                    continue;
                }
                let mut cell = Area::new(at.x + column * COLUMN, y, COLUMN - 12.0, ROW);
                ui.text(cell.cut_left(62.0), Side::Left, &r.from, quiet);
                ui.text(cell.cut_left(20.0), Side::Left, "›", quiet);
                ui.text(cell, Side::Left, &r.to, body);
            }
            tall
        });
        rest.cut_top(18.0);
        let mut row = rest.cut_top(34.0);
        if !page.renamed.is_empty() {
            go |= self.ui.main_button("Number them", row.cut_right(130.0));
            row.cut_right(8.0);
        }
        let place = row.cut_right(90.0);
        self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
        close |= self.ui.button("Cancel", place, "Cancel", false);
        if go && !page.renamed.is_empty() {
            self.give_numbers(&page);
        } else if !close && !go {
            self.numbering = Some(page);
        }
    }
}
