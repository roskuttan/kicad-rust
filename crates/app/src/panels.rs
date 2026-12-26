//! The panels around the board: the bar on top, layers, facts, search, and the status line.

use crate::app::{App, Command};
use crate::document::{Document, Goal, Target};
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::rooms::{Rooms, SIDE};
use crate::search::{self, Action, Entry, Names};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, id, text};
use ecad_scene::{Ink, Surface};
use ecad_schematic::{natural_order, unescape};
use std::path::PathBuf;

const SEARCH: f32 = 560.0;
const RESULT: f32 = 32.0;
/// A button with an icon.
const TOOL: f32 = 36.0;
/// The switch between schematic and board.
const HALVES: f32 = 164.0;

/// The search window.
pub struct Palette {
    query: Line,
    chosen: usize,
    found: Vec<Entry>,
    names: Names,
    /// The file and how much is in it, to notice when something else is shown.
    about: Option<(PathBuf, usize)>,
}

fn about(doc: Option<&Document>) -> Option<(PathBuf, usize)> {
    doc.map(|d| (d.path.clone(), d.scene.items.len()))
}

impl Palette {
    pub(crate) fn query_mut(&mut self) -> &mut Line {
        &mut self.query
    }

    pub fn new(doc: Option<&Document>, names: Names) -> Palette {
        let found = search::find(doc, &names, "");
        Palette { query: Line::default(), chosen: 0, found, names, about: about(doc) }
    }

    /// Files are read in the background, so another one may be shown than when this was found.
    fn keep_up(&mut self, doc: Option<&Document>) {
        let about = about(doc);
        if self.about != about {
            self.found = search::find(doc, &self.names, self.query.text());
            self.chosen = 0;
            self.about = about;
        }
    }

    fn edit(&mut self, doc: Option<&Document>, change: impl FnOnce(&mut Line)) {
        let before = self.query.text().to_owned();
        change(&mut self.query);
        if self.query.text() != before {
            self.found = search::find(doc, &self.names, self.query.text());
            self.chosen = 0;
        }
    }
}

impl App {
    pub(crate) fn interface(&mut self, window: Area) {
        self.ui.blocked = self.review.is_some()
            || self.palette.is_some()
            || self.chooser.is_some()
            || self.prefs_open
            || self.about_open
            || self.colors.is_some()
            || self.packs.is_some()
            || self.making.is_some()
            || self.printing.is_some()
            || self.arrival.is_some()
            || self.bringing.is_some()
            || self.adding.is_open()
            || self.new_part.open
            || self.numbering.is_some()
            || self.naming.is_some()
            || self.followed.is_some()
            || self.blocks.is_some()
            || self.variants.is_some()
            || self.question.is_some()
            || self.menu.is_some()
            || self.jobs.open.is_some();
        if self.is_at_start() {
            self.start(window);
        } else {
            self.ui.light = self.light();
            self.measure_prompt(window);
            let rooms = self.rooms(window);
            self.show_whole(rooms.design);
            self.show_compared(rooms.design);
            self.bar(rooms.bar);
            // Its buttons show and hide panels, which then need their room at once.
            let rooms = self.rooms(window);
            self.jobs_row(rooms.jobs);
            if self.panels {
                self.side(rooms.side);
                self.toolbox(rooms.tools);
                self.prompt(rooms);
            }
            self.foot(rooms);
            self.show_script(window);
            let rooms = self.rooms(window);
            self.show_checks(rooms.checks);
            self.show_power(rooms.checks);
            self.show_live(rooms.checks);
            self.show_analyzer(rooms.checks);
            self.show_signals(rooms.checks);
            self.show_returns(rooms.checks);
            self.show_wanted(rooms.checks);
        }
        if !self.is_at_start() {
            let rooms = self.rooms(window);
            self.show_asked(rooms, window);
        }
        self.tipped = self.tip;
        if let Some((under, command)) = self.tip.take().filter(|_| self.asked.is_none()) {
            self.hint(under, command, window);
        }
        self.show_pressed(window);
        if !self.is_at_start() {
            self.lesson_panel(window);
        }
        self.progress_note(window);
        self.notices(window);
        self.ui.blocked = false;
        self.ask_for_words(window);
        self.choose_from_menu(window);
        self.show_job(window);
        self.show_review(window);
        self.show_chooser(window);
        self.show_prefs(window);
        self.show_about(window);
        self.show_colors(window);
        self.show_packs(window);
        self.show_making(window);
        self.show_printing(window);
        self.show_arrival(window);
        self.show_bringing(window);
        self.show_new_parts(window);
        self.show_new_part(window);
        self.show_numbering(window);
        self.show_naming(window);
        self.show_followed(window);
        self.show_blocks(window);
        self.show_variants(window);
        self.search(window);
        self.ask(window);
        if self.file_over {
            let area = window.inset(6.0, 6.0);
            self.ui.frame(area, theme::RADIUS, theme::GROUND.fade(0.6), theme::TEXT);
            let style = text(theme::LARGE, theme::TEXT).semibold();
            let label = "Drop a design to open it, parts to add them, a drawing for the board's edge, or a whole folder";
            self.ui.text(area, Side::Center, label, style);
        }
    }

    /// The colour of the layer one works on, or of the wires on a page.
    fn light(&self) -> Color {
        let Some(doc) = &self.doc else { return theme::TEXT };
        if doc.is_schematic() {
            return theme::surface(Surface::Ink(Ink::Wire, None)).on_panel();
        }
        let row = doc.layers.iter().find(|r| Some(r.surface) == doc.active);
        let row = row.filter(|_| !self.in_space());
        row.map_or(theme::TEXT, |r| r.color().on_panel())
    }

    fn bar(&mut self, area: Area) {
        self.dock(area);
        let Some(doc) = &self.doc else { return };
        let (name, unsaved) = (doc.name(), self.is_unsaved());
        let pages = doc.pages.as_ref().filter(|p| p.design.sheets.len() > 1);
        let sheet = pages.map(|p| p.sheet_name(p.sheet).to_string()).unwrap_or_default();
        let on_board = !doc.is_schematic();
        let (undo, redo) = (doc.can_undo(), doc.can_redo());
        let project = !on_board || self.has_other_half();
        let mut row = area;

        let place = row.cut_left(40.0);
        if self.ui.icon_button("start", place.inset(3.0, 4.0), Icon::Folder, false) {
            self.run(Command::Start);
        }
        if self.ui.hovers(place) {
            self.tip = Some((place, Command::Start));
        }
        // Before the name, so that it stays under the pointer when the name changes.
        if self.has_other_half() {
            self.halves_switch(row.cut_left(HALVES), on_board);
        }
        row.cut_left(12.0);
        self.variant_sign(&mut row);

        let flipped = self.camera.flipped();
        let looks_only = self.looks_only();
        let mut tools = Vec::new();
        if !looks_only {
            tools.push((Icon::Undo, undo, false, Command::Undo));
            tools.push((Icon::Redo, redo, false, Command::Redo));
        }
        tools.push((Icon::Fit, true, false, Command::Fit));
        if on_board {
            tools.push((Icon::Flip, true, flipped, Command::Flip));
            tools.push((Icon::Cube, true, self.in_space(), Command::Space));
        }
        if project && !looks_only {
            tools.push((Icon::Update, true, self.behind, Command::Update));
        }
        if unsaved || !looks_only {
            tools.push((Icon::Save, unsaved, unsaved, Command::Save));
        }
        tools.push((Icon::Panels, true, false, Command::Panels));
        let place = row.cut_right(tools.len() as f32 * TOOL + 4.0);
        self.tools(place.inset(0.0, 4.0), &tools);
        if looks_only {
            self.looking_sign(&mut row);
        }

        // In a narrow window the search shrinks to its icon first, then the name.
        let style = text(theme::BODY, theme::TEXT).semibold();
        let named = self.ui.width(&name, style).min(320.0) + 14.0;
        let search = match row.w - named {
            left if left < 130.0 => 34.0,
            left => (left - 24.0).min(300.0),
        };
        let field = row.cut_right(search + 8.0).inset(0.0, 6.0);
        self.search_field(Area { w: search, ..field });
        let mut names = Area { w: row.w - 8.0, ..row };
        let used = self.ui.text(names, Side::Left, &name, style);
        names.cut_left(used + 6.0);
        if unsaved {
            let dot = Area::new(names.x, names.y + names.h / 2.0 - 3.0, 6.0, 6.0);
            self.ui.fill(dot, 3.0, self.ui.light);
        }
        names.cut_left(14.0);
        if names.w > 40.0 {
            self.ui.text(names, Side::Left, &sheet, text(theme::BODY, theme::QUIET));
        }
    }

    fn search_field(&mut self, field: Area) {
        let r = self.ui.sense(id("search field"), field);
        let edge = self.ui.glide(id("search edge"), r.hovered as u8 as f32);
        let edge = theme::PANEL_EDGE.mix(theme::QUIET, edge);
        self.ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, edge);
        let mut inner = field;
        self.ui.icon(inner.cut_left(30.0f32.min(field.w)), Icon::Search, 16.0, theme::QUIET);
        inner.cut_right(10.0);
        if field.w > 220.0 {
            self.ui.text(inner, Side::Right, "Ctrl K", text(theme::SMALL, theme::FAINT));
        }
        if field.w > 34.0 {
            let quiet = text(theme::BODY, theme::QUIET);
            self.ui.text(inner, Side::Left, "Part, net or command", quiet);
        }
        if r.clicked {
            self.run(Command::Search);
        }
        if self.ui.hovers(field) && field.w <= 34.0 {
            self.tip = Some((field, Command::Search));
        }
    }

    /// Shows which half of the project is seen. A click goes to the other one.
    fn halves_switch(&mut self, area: Area, on_board: bool) {
        let r = self.ui.sense(id("halves"), area);
        let at = self.ui.glide(id("half shown"), on_board as u8 as f32);
        let mut row = area;
        // As wide as their words.
        let (a, b) = (92.0, area.w - 92.0);
        let shown = Area::new(area.x + at * a, area.y, a + (b - a) * at, area.h);
        self.ui.fill(shown, 0.0, theme::PRESSED);
        self.ui.fill(Area { y: shown.bottom() - 2.0, h: 2.0, ..shown }, 0.0, self.ui.light);
        for (label, lit, w) in [("Schematic", !on_board, a), ("Board", on_board, b)] {
            let color = if lit || r.hovered { theme::TEXT } else { theme::QUIET };
            let style = text(theme::BODY, color).medium();
            self.ui.text(row.cut_left(w), Side::Center, label, style);
        }
        if r.hovered {
            self.tip = Some((area, Command::Switch));
        }
        if r.clicked {
            self.run(Command::Switch);
        }
    }

    /// Buttons in a row: icon, whether it can be used, whether it is lit, and what it does.
    fn tools(&mut self, mut row: Area, tools: &[(Icon, bool, bool, Command)]) {
        let step = TOOL.min(row.w / tools.len().max(1) as f32);
        for &(icon, usable, lit, command) in tools {
            let place = row.cut_left(step).inset(1.0, 0.0);
            if !usable {
                self.ui.icon(place, icon, 18.0, theme::FAINT.fade(0.5));
            } else if self.ui.icon_button(command.name(), place, icon, lit) {
                self.run(command);
            }
            if self.ui.hovers(place) {
                self.tip = Some((place, command));
            }
        }
    }

    /// What can be done with the selection.
    pub(crate) fn actions(&mut self, row: Area) {
        let Some(doc) = &self.doc else { return };
        let only_nets = doc.selection.iter().all(|t| matches!(t, Target::Net(_)));
        let locked = matches!(*doc.selection.as_slice(), [t] if doc.is_locked(t));
        let free = !only_nets && !locked;
        let mut tools = vec![
            (Icon::Move, free, self.moving.is_some(), Command::Move),
            (Icon::Turn, free, false, Command::Turn),
            (Icon::Flip, free, false, Command::Swap),
            (Icon::Copy, free, false, Command::Duplicate),
        ];
        if !doc.is_schematic() {
            let is_part = |t: &Target| matches!(t, Target::Part(_));
            let has_parts = doc.selection.iter().any(is_part);
            tools.push((Icon::Pin, has_parts, self.has_place(), Command::Keep));
            tools.push((Icon::Lock, !only_nets, locked, Command::Lock));
        }
        tools.push((Icon::Delete, !locked, false, Command::Delete));
        tools.push((Icon::What, true, self.asked.is_some(), Command::What));
        self.tools(row.inset(6.0, 3.0), &tools);
    }

    /// Says what a button does, below it.
    fn hint(&mut self, under: Area, command: Command, window: Area) {
        if self.film_beside(under, command, window) {
            return;
        }
        let (name, keys) = (command.title(self.doc.as_ref()), self.keys_for(command));
        let (main, side) = (text(theme::SMALL, theme::TEXT), text(theme::SMALL, theme::QUIET));
        let (a, b) = (self.ui.width(name, main), self.ui.width(keys, side));
        let w = a + b + 32.0;
        let most = window.w - 6.0 - w;
        let x = (under.x + under.w / 2.0 - w / 2.0).min(most).max(6.0);
        let mut area = Area::new(x, under.bottom() + 8.0, w, 26.0);
        // Next to the tools on the left.
        if under.right() < 60.0 && under.y > under.h {
            area = Area { x: under.right() + 8.0, y: under.y + 1.0, ..area };
        }
        self.ui.frame(area, theme::SMALL_RADIUS, theme::PRESSED, theme::GROUND);
        let inner = area.inset(10.0, 0.0);
        self.ui.text(inner, Side::Left, name, main);
        self.ui.text(inner, Side::Right, keys, side);
    }

    fn side(&mut self, area: Area) {
        self.dock(area);
        if self.is_comparing() {
            return self.compared_panel(area);
        }
        let mut rest = area;
        let Some(doc) = &self.doc else { return };
        let sheets = doc.pages.as_ref().map(|p| p.design.sheets.len());
        let list = match sheets {
            Some(1) => 0.0,
            Some(n) => n as f32 * theme::ROW + 16.0,
            None if self.in_space() => self.space_panel_height(),
            None => self.stack_height(),
        };
        let matches = self.matching().is_some();
        let shapes = self.shaping().is_some();
        let fans = self.fanout().is_some();
        let lays = matches || fans || shapes || self.laying().is_some() && !self.is_dragging_copper();
        let auto = !doc.is_schematic()
            && !lays
            && self.shows_auto()
            && (self.auto.is_busy() || doc.selection.is_empty());
        let layouts = !doc.is_schematic() && !lays && self.shows_layouts();
        let has_facts = !doc.selection.is_empty() || lays || auto || layouts;
        let most = if has_facts { rest.h * 0.56 } else { rest.h };
        let upper = rest.cut_top(list.min(most));
        match sheets {
            Some(1) => {}
            Some(_) => self.sheets(upper),
            None if self.in_space() => self.space_panel(upper),
            None => self.stack(upper),
        }
        if has_facts {
            if list > 0.0 {
                self.ui.fill(rest.cut_top(1.0), 0.0, theme::GROUND);
            }
            if shapes {
                self.shape_panel(rest);
            } else if matches {
                self.lengths_panel(rest);
            } else if fans {
                self.fanout_panel(rest);
            } else if lays {
                self.track_panel(rest);
            } else if layouts {
                self.layouts_panel(rest);
            } else if auto {
                self.auto_panel(rest);
            } else {
                let more = self.around_height();
                let most = rest.h - more;
                let used = self.facts(Area { h: most.max(rest.h * 0.4), ..rest });
                if more > 0.0 {
                    rest.cut_top(used);
                    self.ui.fill(rest.cut_top(1.0), 0.0, theme::GROUND);
                    self.around_panel(Area { h: more.min(rest.h), ..rest });
                }
            }
        } else if self.guide.is_open() && self.guide.run().is_some() {
            self.tasks(rest);
        } else if sheets.is_some() {
            if self.on_schematic() && !self.looks_only() && rest.h > 2.0 * App::FIRST_PARTS {
                let first = rest.cut_top(App::FIRST_PARTS);
                self.first_parts(first);
                self.ui.fill(rest.cut_top(1.0), 0.0, theme::GROUND);
            }
            self.parts_list(rest);
        }
    }

    /// The tasks of a course, joined by a track as far as they are done.
    fn tasks(&mut self, area: Area) {
        let Some(run) = self.guide.run().cloned() else { return };
        let mut rest = area.inset(0.0, 8.0);
        let head = rest.cut_top(theme::ROW + 4.0).inset(14.0, 0.0);
        let style = text(theme::BODY, theme::TEXT).semibold();
        self.ui.text(head, Side::Left, &run.course.title, style);
        let current = run.task().map(|t| t.0);
        let mut read = None;
        let light = self.ui.light;
        let own = run.tasks(self.guide.path());
        let count = own.len();
        // The pads are drawn with the panel's own colour in them, so the track goes first.
        let mut pads = Vec::new();
        let clip = rest;
        self.ui.scrolled("tasks", rest, |ui, at| {
            for (n, &i) in own.iter().enumerate() {
                let task = &run.course.tasks[i];
                let row = Area::new(at.x, at.y + n as f32 * theme::ROW, at.w, theme::ROW);
                let is_done = run.done.get(i).is_some_and(|d| *d);
                let is_current = current == Some(i);
                let r = ui.sense(id(("task", i)), row);
                if r.hovered && task.lesson.is_some() {
                    ui.fill(row, 0.0, theme::HOVER);
                }
                if r.clicked {
                    read = task.lesson.clone();
                }
                let mut inner = row.inset(14.0, 0.0);
                let sign = inner.cut_left(14.0);
                if n + 1 < count {
                    let w = if is_done { 3.0 } else { 1.0 };
                    let x = sign.x + (sign.w - w) / 2.0;
                    let color = if is_done { theme::QUIET } else { theme::CONTROL };
                    ui.fill(Area::new(x, row.y + theme::ROW / 2.0, w, theme::ROW), 0.0, color);
                }
                let color = match (is_current, is_done) {
                    (true, _) => light,
                    (_, true) => theme::QUIET,
                    _ => theme::CONTROL,
                };
                pads.push((sign, is_done || is_current, color));
                inner.cut_left(10.0);
                let style = match (is_current, is_done) {
                    (true, _) => text(theme::BODY, theme::TEXT).semibold(),
                    (_, true) => text(theme::BODY, theme::QUIET),
                    _ => text(theme::BODY, theme::TEXT),
                };
                ui.text(inner, Side::Left, &task.title, style);
            }
            count as f32 * theme::ROW
        });
        for (sign, is_full, color) in pads {
            if sign.y >= clip.y - theme::ROW && sign.bottom() <= clip.bottom() + theme::ROW {
                self.pad(sign, is_full, color);
            }
        }
        if let Some(lesson) = read {
            self.read(&lesson);
        }
    }

    /// Every part of a schematic, to find it by its name and go there.
    fn parts_list(&mut self, area: Area) {
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let design = &pages.design;
        let shown = design.parts.iter().filter(|p| !p.reference.starts_with('#'));
        let mut all: Vec<_> = shown.map(|p| (design.reference_with_unit(p), p)).collect();
        if all.is_empty() {
            return;
        }
        all.sort_by(|a, b| natural_order(&a.0, &b.0));
        let mut rest = area.inset(0.0, 8.0);
        let head = rest.cut_top(theme::ROW).inset(14.0, 0.0);
        self.ui.text(head, Side::Left, "Parts", text(theme::SMALL, theme::QUIET));
        let count = all.len().to_string();
        self.ui.text(head, Side::Right, &count, text(theme::SMALL, theme::FAINT));
        let mut go = None;
        self.ui.scrolled("parts list", rest, |ui, at| {
            for (i, (name, part)) in all.iter().enumerate() {
                let row = Area::new(at.x, at.y + i as f32 * theme::ROW, at.w, theme::ROW);
                if row.bottom() < rest.y || row.y > rest.bottom() {
                    continue;
                }
                let r = ui.sense(id(("part row", i)), row);
                if r.hovered {
                    ui.fill(row, 0.0, theme::HOVER);
                }
                if r.clicked {
                    go = Some(pages.part_goal(part));
                }
                let mut inner = row.inset(14.0, 0.0);
                ui.text(inner.cut_left(56.0), Side::Left, name, text(theme::BODY, theme::TEXT));
                let value = unescape(&part.value);
                ui.text(inner, Side::Left, &value, text(theme::BODY, theme::QUIET));
            }
            all.len() as f32 * theme::ROW
        });
        if let Some(goal) = go {
            self.go_to(goal);
        }
    }

    /// The sheets of a schematic, each below the one it is on.
    fn sheets(&mut self, area: Area) {
        let rest = area.inset(0.0, 8.0);
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let mut go = None;
        self.ui.scrolled("sheets", rest, |ui, at| {
            for (i, s) in pages.design.sheets.iter().enumerate() {
                let y = at.y + i as f32 * theme::ROW;
                let area = Area::new(at.x, y, at.w, theme::ROW);
                if area.bottom() < rest.y || area.y > rest.bottom() {
                    continue;
                }
                let r = ui.sense(id(("sheet", i)), area);
                let shown = pages.sheet == i;
                if shown {
                    ui.fill(area, 0.0, ui.light);
                } else if r.hovered {
                    ui.fill(area, 0.0, theme::HOVER);
                }
                let ink = if shown { ui.light.ink() } else { theme::TEXT };
                let mut inner = area.inset(14.0, 0.0);
                let number = inner.cut_right(36.0);
                ui.text(
                    number,
                    Side::Right,
                    &s.number,
                    text(theme::SMALL, if shown { ink } else { theme::FAINT }),
                );
                inner.cut_left(14.0 * s.depth.min(6) as f32);
                let style = text(theme::BODY, ink);
                let style = if shown { style.semibold() } else { style };
                ui.text(inner, Side::Left, &s.own_name, style);
                if r.clicked {
                    go = Some(i);
                }
            }
            pages.design.sheets.len() as f32 * theme::ROW
        });
        if let Some(sheet) = go {
            self.go_to(Goal::Sheet(sheet));
        }
    }

    /// Where one is, the steps to a finished board, and what is under the pointer.
    fn foot(&mut self, rooms: Rooms) {
        self.dock(rooms.foot);
        let unit = self.unit;
        let mut rest = rooms.foot;
        let mut row = rest.cut_right(SIDE).inset(theme::PADDING, 0.0);
        let number = text(theme::SMALL, theme::TEXT);
        let name = text(theme::SMALL, theme::FAINT);
        let at = match self.in_space() {
            true => self.under_pointer(),
            false => self.pointer.map(|p| self.camera.to_board(p)),
        };
        let button = row.cut_right(38.0);
        if self.ui.button("unit", button.inset(0.0, 3.0), unit.name(), false) {
            self.run(Command::Units);
        }
        for (axis, i) in [("X", 0), ("Y", 1)] {
            let mut place = row.cut_left(76.0);
            self.ui.text(place.cut_left(13.0), Side::Left, axis, name);
            let value = at.map_or("–".to_owned(), |p| unit.place(p[i]));
            self.ui.text(place, Side::Left, &value, number);
        }
        let grid = match self.in_space() {
            true => String::new(),
            false => format!("Grid {}", unit.length(self.grid_step()).replace(unit.name(), "")),
        };
        self.ui.text(row, Side::Left, grid.trim(), text(theme::SMALL, theme::QUIET));

        rest.cut_left(6.0);
        // The row of the jobs says it already.
        if !self.panels || self.guide.path().is_none() {
            self.loose_count(&mut rest);
        }
        self.finding_count(&mut rest);

        let hovered = || self.doc.as_ref().and_then(|d| Some(d.brief(d.hover?)));
        let under = self.moving_note().or_else(|| self.drawing_note());
        // Whoever points with the arrow keys has no button to click.
        let by_key = self.hand.is_some();
        let under = under.map(|n| if by_key { n.replace("Click", "Enter") } else { n });
        let under = under.or_else(|| self.work_note()).or_else(hovered);
        let lines = [(self.move_warning(), theme::WARNING), (under, theme::TEXT)];
        let mut room = rest.inset(14.0, 0.0);
        let fits = room.w > 260.0;
        let above = rooms.design.bottom() - self.scripts.height();
        let mut place = Area::new(rooms.design.x, above - 26.0, 0.0, 26.0);
        for (line, color) in lines {
            let Some(line) = line.filter(|s| !s.is_empty()) else { continue };
            let style = text(theme::SMALL, color);
            if fits && room.w > 60.0 {
                let used = self.ui.text(room, Side::Right, &line, style);
                room.cut_right(used + 16.0);
            } else {
                place.w = (self.ui.width(&line, style) + 20.0).min(rooms.design.w);
                self.ui.fill(place, 0.0, theme::PANEL);
                self.ui.text(place.inset(10.0, 0.0), Side::Left, &line, style);
                place.y -= place.h;
            }
        }
    }

    /// How many connections a board still needs.
    fn loose_count(&mut self, rest: &mut Area) {
        let loose = self.doc.as_ref().filter(|d| !d.is_schematic());
        let Some(loose) = loose.and_then(|d| d.loose.as_ref()).filter(|l| l.has_nets()) else {
            return;
        };
        let count = loose.lines.len();
        let words = match count {
            0 => "All connected".to_owned(),
            n => format!("{n} to connect"),
        };
        let style = text(theme::SMALL, theme::TEXT);
        let place = rest.cut_left(self.ui.width(&words, style) + 38.0);
        let r = self.ui.sense(id("loose"), place);
        if r.hovered && count > 0 {
            self.ui.fill(place.inset(0.0, 3.0), theme::SMALL_RADIUS, theme::HOVER);
        }
        self.pad(Area { w: 26.0, ..place }, count == 0, theme::WARNING);
        self.ui.text(Area { x: place.x + 27.0, ..place }, Side::Left, &words, style);
        if r.clicked && count > 0 {
            self.run(Command::NextLoose);
        }
    }

    fn progress_note(&mut self, window: Area) {
        let Some((name, time)) = self.progress() else { return };
        // Most boards open too fast for this to be more than a flicker.
        if time < 0.25 {
            return;
        }
        let label = format!("Opening {name}");
        let style = text(theme::BODY, theme::TEXT).medium();
        let w = self.ui.width(&label, style).max(160.0) + 40.0;
        let area = Area::new((window.w - w) / 2.0, window.h / 2.0 - 30.0, w, 60.0);
        self.ui.panel(area);
        let mut inner = area.inset(20.0, 12.0);
        self.ui.text(inner.cut_top(20.0), Side::Center, &label, style);
        let line = Area::new(inner.x, inner.bottom() - 6.0, inner.w, 3.0);
        self.ui.fill(line, 1.5, theme::PRESSED);
        let t = (time * 0.9).fract() as f32;
        let part = Area { x: line.x + (line.w * 1.3) * t - line.w * 0.3, w: line.w * 0.3, ..line };
        self.ui.fill(part.overlap(line), 1.5, self.ui.light);
    }

    fn notices(&mut self, window: Area) {
        let Some(notice) = &self.notice else { return };
        let (label, error) = (notice.text.clone(), notice.error);
        let style = text(theme::BODY, theme::TEXT);
        let w = (self.ui.width(&label, style) + 40.0).min(window.w - 24.0);
        let show = self.ui.appear(id(("notice", &label)));
        let mut room = window;
        if !self.is_at_start() {
            room = self.rooms(window).design;
            room.cut_bottom(self.scripts.height());
        }
        let y = room.bottom() - 48.0 + (1.0 - show) * 8.0;
        // A long one may be wider than its place, but never leaves the window.
        let x = (room.x + (room.w - w) / 2.0).min(window.right() - w - 12.0).max(window.x + 12.0);
        let area = Area::new(x, y, w, 36.0);
        self.ui.panel(area);
        if error {
            let line = Area::new(area.x + 1.0, area.y + 1.0, 4.0, area.h - 2.0);
            self.ui.fill(line, 2.0, theme::ERROR);
        }
        let mut inner = area;
        inner.cut_left(16.0);
        inner.cut_right(16.0);
        self.ui.text(inner, Side::Center, &label, style);
    }

    fn search(&mut self, window: Area) {
        let Some(mut palette) = self.palette.take() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.35));
        let doc = self.doc.as_ref();
        palette.keep_up(doc);
        let typed = std::mem::take(&mut self.ui.input.text);
        if !typed.is_empty() {
            palette.edit(doc, |q| q.insert(&typed));
        }
        let (mut run, mut close) = (None, false);
        let mods = self.ui.input.mods;
        for key in std::mem::take(&mut self.ui.input.keys) {
            let last = palette.found.len().saturating_sub(1);
            match key {
                Key::Escape => close = true,
                Key::Enter => run = palette.found.get(palette.chosen).cloned(),
                Key::Down | Key::Tab => palette.chosen = (palette.chosen + 1).min(last),
                Key::Up => palette.chosen = palette.chosen.saturating_sub(1),
                Key::PageDown => palette.chosen = (palette.chosen + 8).min(last),
                Key::PageUp => palette.chosen = palette.chosen.saturating_sub(8),
                key => palette.edit(doc, |q| {
                    q.key(key, mods);
                }),
            }
            let top = palette.chosen as f32 * RESULT;
            self.ui.reveal("results", 9.0 * RESULT, top, top + RESULT);
        }

        let rows = (palette.found.len() as f32).clamp(1.0, 9.0);
        let w = SEARCH.min(window.w - 24.0);
        let h = (52.0 + rows * RESULT + 14.0).min(window.h - 24.0);
        let y = (window.h * 0.16).min(window.h - h - 12.0).max(12.0);
        let area = Area::new((window.w - w) / 2.0, y, w, h);
        self.ui.panel(area);
        let mut rest = area;
        let mut field = rest.cut_top(52.0);
        self.ui.icon(field.cut_left(48.0), Icon::Search, 18.0, theme::QUIET);
        field.cut_right(16.0);
        let style = text(16.0, theme::TEXT);
        if palette.query.text().is_empty() {
            let hint = "Find a part, value, net or command";
            self.ui.text(field, Side::Left, hint, text(16.0, theme::FAINT));
        }
        self.ui.typed(id("query"), field, &mut palette.query, field.h, style);
        self.ui.fill(Area::new(area.x + 1.0, rest.y, area.w - 2.0, 1.0), 0.0, theme::PANEL_EDGE);
        rest.cut_top(6.0);
        rest.h -= 6.0;

        if palette.found.is_empty() {
            let mut place = rest.cut_top(RESULT).inset(18.0, 0.0);
            let style = text(theme::BODY, theme::TEXT);
            let used = self.ui.text(place, Side::Left, "Nothing found.", style);
            place.cut_left(used + 8.0);
            let hint = "Try a part like R1, a net like GND, or a word like wire.";
            self.ui.text(place, Side::Left, hint, text(theme::BODY, theme::QUIET));
        }
        let mut chosen = palette.chosen;
        let moved = self.ui.input.pointer != self.palette_pointer;
        self.palette_pointer = self.ui.input.pointer;
        self.ui.scrolled("results", rest, |ui, at| {
            for (i, e) in palette.found.iter().enumerate() {
                let row = Area::new(at.x + 6.0, at.y + i as f32 * RESULT, at.w - 12.0, RESULT);
                if row.bottom() < rest.y || row.y > rest.bottom() {
                    continue;
                }
                let r = ui.sense(id(("result", i)), row);
                if r.hovered && moved {
                    chosen = i;
                }
                if r.clicked {
                    run = Some(e.clone());
                }
                if i == palette.chosen {
                    ui.fill(row, theme::SMALL_RADIUS, theme::PRESSED);
                }
                let mut inner = row.inset(12.0, 0.0);
                let title = text(theme::BODY, theme::TEXT).medium();
                let used = ui.text(inner, Side::Left, &e.title, title);
                inner.cut_left(used + 12.0);
                if !e.also.is_empty() {
                    let used =
                        ui.text(inner, Side::Left, &e.also, text(theme::SMALL, theme::QUIET));
                    inner.cut_left(used + 12.0);
                }
                // Commands show their key there, everything else what it is.
                let faint = text(theme::SMALL, theme::FAINT);
                match e.action {
                    Action::Run(_) | Action::There(_) => {
                        ui.text(inner, Side::Right, &e.note, text(theme::BODY, theme::QUIET));
                    }
                    _ => {
                        let used = ui.text(inner, Side::Right, e.kind, faint);
                        inner.cut_right(used + 12.0);
                        ui.text(inner, Side::Left, &e.note, text(theme::BODY, theme::QUIET));
                    }
                }
            }
            palette.found.len() as f32 * RESULT
        });
        palette.chosen = chosen;
        if self.ui.input.pressed.is_some() && !self.ui.hovers(area) {
            close = true;
        }

        // What Enter would go to is lit on the board already.
        let shown = palette.found.get(palette.chosen).and_then(|e| match e.action {
            Action::Select(goal) => self.doc.as_ref()?.here(goal),
            _ => None,
        });
        if let Some(entry) = run {
            self.hover(None);
            match entry.action {
                Action::Run(c) => self.run(c),
                Action::There(c) => {
                    self.run(Command::Switch);
                    if c.fits(self.doc.as_ref()) {
                        self.run(c);
                    }
                }
                Action::Read(id) => self.read(id),
                Action::Select(t) => self.go_to(t),
                Action::Layer(s) => {
                    if let Some(doc) = self.doc.as_mut().filter(|d| d.active != Some(s)) {
                        doc.activate(s);
                    }
                }
            }
        } else if close {
            self.hover(None);
        } else {
            self.hover(shown);
            self.palette = Some(palette);
        }
    }
}
