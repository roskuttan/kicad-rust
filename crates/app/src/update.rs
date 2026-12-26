//! Brings the board up to date with the schematic, after showing what that will change.

use crate::app::{App, Command};
use crate::change::Versions;
use crate::document::Document;
use crate::input::Key;
use crate::pages::Pages;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, text};
pub use ecad_board::BLANK;
use ecad_board::{Board, EditError};
use ecad_library::Libraries;
use ecad_schematic::{Audience, Component, Variant};
use ecad_update::{Change, Note, NoteKind, Options, Report, What};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROW: f32 = 24.0;

/// What an update would do, shown before it is done.
pub struct Review {
    pub report: Report,
    options: Options,
    components: Vec<Component>,
    variants: Vec<Variant>,
    libraries: Libraries,
    rows: Vec<Row>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
enum Weight {
    Problem,
    Change,
    Aside,
}

struct Row {
    weight: Weight,
    text: String,
    /// More about it, on a second line.
    detail: String,
}

impl Row {
    fn height(&self) -> f32 {
        if self.detail.is_empty() { ROW } else { ROW + 18.0 }
    }
}

impl Document {
    /// A new board for the schematic at this path. Its file is only written when it is saved.
    pub fn blank_board(schematic: &Path) -> Document {
        let path = schematic.with_extension("kicad_pcb");
        // With the rules of the project, which widths and clearances follow from the start.
        let board = Board::open_as(&path, BLANK).unwrap_or_else(|_| Board::blank());
        let mut doc = Document::new(path, board);
        doc.versions = Versions::unsaved();
        doc
    }

    /// Whether nothing was ever put on this new board.
    fn is_blank(&self) -> bool {
        !self.is_schematic() && !self.path.exists() && self.board.next_undo().is_none()
    }

    pub(crate) fn components(&self) -> Vec<Component> {
        let Some(pages) = &self.pages else { return Vec::new() };
        pages.design.components(&pages.nets, Audience::Board)
    }
}

impl Review {
    /// Whether all that can be done is done, with nothing to look at.
    fn is_plain(&self) -> bool {
        self.rows.iter().all(|r| r.weight == Weight::Change)
    }

    /// Whether nothing on the board is taken away or exchanged.
    fn keeps_all(&self) -> bool {
        let is_lost = |c: &Change| {
            matches!(c.what, What::Removed | What::RemovedVariant { .. } | What::Replaced { .. })
        };
        !self.report.changes.iter().any(is_lost)
    }

    /// Whether nothing stands in the way.
    fn is_harmless(&self) -> bool {
        self.rows.iter().all(|r| r.weight != Weight::Problem)
    }

    fn look(&mut self, board: &mut Document) -> Result<(), EditError> {
        self.report = ecad_update::preview(
            Arc::make_mut(&mut board.board),
            &self.components,
            &self.variants,
            &self.libraries,
            &self.options,
        )?;
        self.rows = rows(&self.report);
        Ok(())
    }
}

/// What to say about an update, the most important first. What happens to many parts alike is
/// said once.
fn rows(report: &Report) -> Vec<Row> {
    use What::*;
    let new: BTreeSet<&str> = report
        .changes
        .iter()
        .filter(|c| matches!(c.what, Added { .. }))
        .map(|c| c.reference.as_str())
        .collect();
    let mut folds = Folds::default();
    for change in &report.changes {
        let r = &change.reference;
        let is_new = new.contains(r.as_str());
        let mut fold = |rank, one: String| {
            let key =
                Change { component: None, node: None, reference: PARTS.into(), ..change.clone() };
            folds.add(Weight::Change, rank, key.to_string(), one);
        };
        match &change.what {
            Added { .. } => fold(0, r.clone()),
            Removed => fold(1, r.clone()),
            Replaced { .. } => fold(2, r.clone()),
            // A value or a number of its own for each.
            Reference { .. } => folds.add(Weight::Change, 3, change.to_string(), String::new()),
            Value { .. } => fold(4, r.clone()),
            // That new parts get their nets goes without saying.
            _ if is_new => {}
            Attribute { name, on: false } => {
                let what = format!("No longer {name}: {PARTS}");
                folds.add(Weight::Change, 5, what, r.clone());
            }
            Attribute { .. } => fold(5, r.clone()),
            Variant { .. } | VariantGone { .. } => fold(5, String::new()),
            RemovedVariant { .. } => fold(1, r.clone()),
            VariantAttribute { .. } | VariantField { .. } | VariantSame { .. } => {
                fold(5, r.clone());
            }
            Net { from, to, .. } if is_loose(from) && is_loose(to) => {
                let what = format!("New names for unconnected pads of {PARTS}");
                folds.add(Weight::Change, 7, what, r.clone());
            }
            Net { pad, from, to } => {
                folds.add(Weight::Change, 6, rewired(from, to), format!("{r} pad {pad}"));
            }
            Rewired { from, to, .. } if is_loose(from) && is_loose(to) => {}
            Rewired { item, from, to } if *item == "track" || *item == "via" => {
                // These follow the pads.
                folds.add(Weight::Change, 6, rewired(from, to), String::new());
            }
            Rewired { item, from, to } => {
                folds.add(Weight::Change, 6, rewired(from, to), format!("a {item}"));
            }
            _ => {
                let what = format!("Bring fields and links to symbols up to date: {PARTS}");
                folds.add(Weight::Change, 8, what, r.clone());
            }
        }
    }
    for note in &report.notes {
        let weight = if note.kind.is_error() { Weight::Problem } else { Weight::Aside };
        let text = match &note.kind {
            NoteKind::NoFootprint => format!("No footprint is chosen for {PARTS}"),
            NoteKind::FootprintNotFound { footprint, why } => {
                format!("No footprint for {PARTS}\n{footprint}: {why}")
            }
            _ => Note { reference: PARTS.into(), ..note.clone() }.to_string(),
        };
        folds.add(weight, 0, text, note.reference.clone());
    }
    folds.rows()
}

/// Stands for the names of the parts until all are known.
const PARTS: &str = "\u{1}";

/// Whether this is the name of a net made up for a single pad.
fn is_loose(net: &str) -> bool {
    net.is_empty() || net.starts_with("unconnected-(")
}

fn rewired(from: &str, to: &str) -> String {
    let shown = ecad_sexpr::markup::unescape;
    match (from.is_empty(), to.is_empty()) {
        (true, _) => format!("Connect to {}\n{PARTS}", shown(to)),
        (_, true) => format!("Disconnect from {}\n{PARTS}", shown(from)),
        _ => format!("Move from {} to {}\n{PARTS}", shown(from), shown(to)),
    }
}

/// Changes or notes that say the same of different parts.
#[derive(Default)]
struct Folds {
    places: HashMap<(Weight, String), usize>,
    all: Vec<(Weight, u8, String, Vec<String>)>,
}

impl Folds {
    fn add(&mut self, weight: Weight, rank: u8, text: String, one: String) {
        let place = *self.places.entry((weight, text.clone())).or_insert(self.all.len());
        if place == self.all.len() {
            self.all.push((weight, rank, text, Vec::new()));
        }
        let ones = &mut self.all[place].3;
        if !one.is_empty() && !ones.contains(&one) {
            ones.push(one);
        }
    }

    fn rows(mut self) -> Vec<Row> {
        self.all.sort_by_key(|f| (f.0, f.1));
        let row = |(weight, _, text, mut ones): (Weight, u8, String, Vec<String>)| {
            ones.sort_by(|a, b| ecad_schematic::natural_order(a, b));
            let text = text.replace(PARTS, &named(&ones));
            let (text, detail) = match text.split_once('\n') {
                Some((text, detail)) => (text.to_owned(), detail.to_owned()),
                None => (text, String::new()),
            };
            Row { weight, text, detail }
        };
        self.all.into_iter().map(row).collect()
    }
}

/// "R1, R2, R3 and 12 more".
fn named(ones: &[String]) -> String {
    const SHOWN: usize = 4;
    match ones {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] if ones.len() <= SHOWN + 1 => format!("{} and {last}", most.join(", ")),
        _ => format!("{} and {} more", ones[..SHOWN].join(", "), ones.len() - SHOWN),
    }
}

impl App {
    /// The board and the schematic of the project, whichever is shown.
    fn board_and_schematic(&mut self) -> Option<(&mut Document, &mut Document)> {
        let (shown, other) = (self.doc.as_mut()?, &mut self.other.as_mut()?.doc);
        match (shown.is_schematic(), other.is_schematic()) {
            (false, true) => Some((shown, other)),
            (true, false) => Some((other, shown)),
            _ => None,
        }
    }

    /// Shows what an update of the board from the schematic would do.
    pub(crate) fn review_update(&mut self) {
        if let Some(loading) = &mut self.loading_other {
            loading.then = Some(Command::Update);
            return;
        }
        let Some(doc) = &self.doc else { return };
        if self.other.is_none() {
            if !doc.is_schematic() {
                let why = "There is no schematic next to this board";
                return self.tell(why.to_owned(), false);
            }
            self.meet(Document::blank_board(&doc.path));
        }
        self.number_for_board();
        let own = self.own_parts.clone();
        let Some((board, schematic)) = self.board_and_schematic() else { return };
        let folder: PathBuf = board.path.parent().map(Path::to_owned).unwrap_or_default();
        let is_new = board.board.footprints.is_empty();
        let components = schematic.components();
        let variants = schematic.pages.as_ref().map_or(Vec::new(), |p| p.design.variants());
        let libraries = crate::shelf::libraries(&folder, own.as_deref());
        let footprints: Vec<String> = components.iter().map(|c| c.footprint.clone()).collect();
        if self.has_to_fetch(&libraries, &footprints) {
            return;
        }
        let Some((board, _)) = self.board_and_schematic() else { return };
        let (report, options) = (Report::default(), Options::default());
        let rows = Vec::new();
        let mut review = Review { report, options, components, variants, libraries, rows };
        match review.look(board) {
            Err(e) => self.tell(format!("The board cannot be updated: {e}"), true),
            // Only what is wrong with a part is worth asking about.
            Ok(())
                if self.whole.wanted
                    && review.is_harmless()
                    && (is_new || review.report.is_empty()) =>
            {
                self.review = Some(review);
                self.update_board();
            }
            Ok(()) if review.report.is_empty() && review.rows.is_empty() => {
                self.behind = false;
                self.tell("The board matches the schematic".to_owned(), false);
            }
            // Where nothing gets lost there is nothing to ask. One undo takes it back.
            Ok(()) if !self.whole.wanted && review.is_plain() && review.keeps_all() => {
                self.review = Some(review);
                self.update_board();
            }
            Ok(()) => self.review = Some(review),
        }
    }

    /// Parts without a number cannot be told apart on the board, so they get one first.
    fn number_for_board(&mut self) {
        let pages = self.halves().find_map(|d| d.pages.as_ref());
        let lacks = |p: &Pages| {
            let all = p.design.components(&p.nets, Audience::Board);
            all.iter().any(|c| c.reference.ends_with('?'))
        };
        if !pages.is_some_and(lacks) {
            return;
        }
        if !self.on_schematic() {
            self.select(Vec::new());
            self.switch();
        }
        self.number_new_parts();
    }

    /// Makes the changes that were shown, and goes to the board.
    pub(crate) fn update_board(&mut self) {
        let Some(review) = self.review.take() else { return };
        let places = self.whole.wanted && self.whole.only_places;
        if self.whole.wanted && !places {
            return self.begin_whole(review.options, review.libraries);
        }
        self.whole.wanted = false;
        let Some((board, _)) = self.board_and_schematic() else { return };
        let Review { components, variants, libraries, options, .. } = &review;
        let is_new = crate::layers::is_open(&board.board);
        let done = board.update(components, variants, libraries, options);
        let report = match done {
            Ok(report) => report,
            Err(e) => return self.tell(format!("The board was not updated: {e}"), true),
        };
        self.agree_on_variant();
        if self.on_schematic() {
            // What is new on the board is selected there, not what was selected here.
            let new = self.other.as_mut().map(|o| std::mem::take(&mut o.doc.selection));
            if let Some(doc) = &mut self.doc {
                doc.selection.clear();
            }
            self.switch();
            self.select(new.unwrap_or_default());
        }
        self.after_change();
        self.behind = false;
        if places {
            // That chooses the layers as well.
            self.select(Vec::new());
            return self.place_all();
        }
        if is_new {
            self.choose_layers_for_new();
        }
        if self.has_selection() {
            self.zoom_to_selection();
        }
        let undo = self.keys_for(Command::Undo);
        let words = match report.added.len() {
            0 => match &rows(&report)[..] {
                [] => "The board is up to date".to_owned(),
                [one] => format!("{}. {undo} takes it back", one.text),
                all => format!("{} changes came over. {undo} takes them back", all.len()),
            },
            1 => "The new part is selected. M picks it up".to_owned(),
            n => {
                let keys = self.keys_for(Command::Arrange);
                format!("The {n} new parts are selected. {keys} finds places for them")
            }
        };
        self.tell(words, false);
    }

    pub(crate) fn show_review(&mut self, window: Area) {
        let Some(mut review) = self.review.take() else { return };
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
        let w = 640.0f32.min(window.w - 24.0);
        let tall: f32 = review.rows.iter().map(Row::height).sum();
        let list = tall.max(ROW).min((window.h - 318.0).max(ROW));
        let h = 72.0 + list + 14.0 + 4.0 * 28.0 + 70.0;
        let area = Area::new((window.w - w) / 2.0, ((window.h - h) * 0.4).max(8.0), w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 18.0);
        let head = text(theme::TITLE, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(22.0), Side::Left, "Update the board from the schematic", head);
        let problems = review.rows.iter().filter(|r| r.weight == Weight::Problem).count();
        let changes = review.rows.iter().filter(|r| r.weight == Weight::Change).count();
        let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        let note = match (changes, problems) {
            (0, 0) => "Nothing to change".to_owned(),
            (c, 0) => count(c, "change"),
            (c, p) => format!("{}, {} to look at", count(c, "change"), count(p, "problem")),
        };
        let quiet = text(theme::BODY, theme::QUIET);
        self.ui.text(rest.cut_top(22.0), Side::Left, &note, quiet);
        rest.cut_top(8.0);

        let place = rest.cut_top(list);
        self.ui.scrolled("review", place, |ui, at| {
            let mut y = at.y;
            for row in &review.rows {
                let line = Area::new(at.x, y, at.w - 8.0, row.height());
                y = line.bottom();
                if line.bottom() < place.y || line.y > place.bottom() {
                    continue;
                }
                let (dot, color) = match row.weight {
                    Weight::Problem => (theme::WARNING, theme::TEXT),
                    Weight::Change => (ui.light, theme::TEXT),
                    Weight::Aside => (theme::FAINT, theme::QUIET),
                };
                ui.fill(Area::new(line.x + 1.0, line.y + 9.0, 6.0, 6.0), 3.0, dot);
                let mut words = line;
                words.cut_left(18.0);
                let first = words.cut_top(ROW);
                ui.text(first, Side::Left, &row.text, text(theme::BODY, color));
                if !row.detail.is_empty() {
                    let quiet = text(theme::SMALL, theme::QUIET);
                    ui.text(words.cut_top(14.0), Side::Left, &row.detail, quiet);
                }
            }
            tall
        });
        rest.cut_top(14.0);

        let mut again = false;
        let o = &mut review.options;
        for (label, on) in [
            ("Change footprints where the schematic names another one", &mut o.replace_footprints),
            ("Remove parts that are not in the schematic", &mut o.delete_extra),
            ("Also change locked parts", &mut o.override_locks),
        ] {
            if self.ui.check(label, rest.cut_top(28.0), label, *on) {
                *on = !*on;
                again = true;
            }
        }
        let places = self.whole.only_places;
        let label = match places {
            true => "Then place the parts",
            false => "Then place the new parts and lay all tracks",
        };
        if self.ui.check(label, rest.cut_top(28.0), label, self.whole.wanted) {
            self.whole.wanted = !self.whole.wanted;
        }
        rest.cut_top(18.0);
        let mut row = rest.cut_top(34.0);
        let mut tracks = false;
        if review.report.is_empty() {
            if self.whole.wanted {
                let label = if places { "Place the parts" } else { "Lay the tracks" };
                tracks = self.ui.main_button(label, row.cut_right(150.0)) || go;
                go = false;
                row.cut_right(8.0);
            }
            let place = row.cut_right(90.0);
            self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
            close |= self.ui.button("Close", place, "Close", false) || go;
            go = false;
        } else {
            let label = match (self.whole.wanted, places) {
                (true, true) => "Place the parts",
                (true, false) => "Place and route",
                _ => "Update the board",
            };
            go |= self.ui.main_button(label, row.cut_right(150.0));
            row.cut_right(8.0);
            let place = row.cut_right(90.0);
            self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
            close |= self.ui.button("Cancel", place, "Cancel", false);
        }
        if tracks {
            self.review = Some(review);
            return self.update_board();
        }
        if close {
            self.whole.wanted = false;
            // A board that was only made for this goes again.
            if self.other.as_ref().is_some_and(|o| o.doc.is_blank()) {
                self.other = None;
            }
            return;
        }
        if again && let Some((board, _)) = self.board_and_schematic() {
            let looked = review.look(board);
            if let Err(e) = looked {
                return self.tell(format!("The board cannot be updated: {e}"), true);
            }
        }
        self.review = Some(review);
        if go {
            self.update_board();
        }
    }
}
