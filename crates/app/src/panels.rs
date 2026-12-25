//! The panels around the board: the bar on top, layers, facts, search, and the status line.

use crate::app::{App, Command};
use crate::document::{Document, Goal, Target};
use crate::guide_view::{LINE, STATUS};
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::search::{self, Action, Entry};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, id, text};
use ecad_scene::Surface;
use std::path::PathBuf;

pub const BAR: f32 = 44.0;
pub const SIDE: f32 = 264.0;
/// Between copper and the other layers.
const GAP: f32 = 9.0;
const SEARCH: f32 = 560.0;
const RESULT: f32 = 38.0;
/// The switch between schematic and board.
const HALVES: f32 = 156.0;

/// The search window.
pub struct Palette {
    query: Line,
    chosen: usize,
    found: Vec<Entry>,
}

impl Palette {
    pub(crate) fn query_mut(&mut self) -> &mut Line {
        &mut self.query
    }

    pub fn new(doc: Option<&Document>) -> Palette {
        Palette { query: Line::default(), chosen: 0, found: search::find(doc, "") }
    }

    fn edit(&mut self, doc: Option<&Document>, change: impl FnOnce(&mut Line)) {
        let before = self.query.text().to_owned();
        change(&mut self.query);
        if self.query.text() != before {
            self.found = search::find(doc, self.query.text());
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
            || self.question.is_some()
            || self.menu.is_some();
        if self.doc.is_some() {
            let bar = self.bar(window);
            if self.panels {
                // Below the bar if there is no room next to it.
                let beside = bar.right() + theme::MARGIN <= window.w - SIDE - theme::MARGIN;
                let top = if beside { 0.0 } else { bar.bottom() };
                self.side(window, top + theme::MARGIN);
            }
            if self.panels && !self.in_space() {
                self.toolbox(window);
            }
            self.status(window);
            if self.panels {
                self.guide(window);
            }
        } else {
            self.start(window);
        }
        if let Some((under, command)) = self.tip.take() {
            self.hint(under, command, window);
        }
        self.lesson_panel(window);
        self.progress_note(window);
        self.notices(window);
        self.ui.blocked = false;
        self.ask_for_words(window);
        self.choose_from_menu(window);
        self.show_review(window);
        self.show_chooser(window);
        self.show_prefs(window);
        self.search(window);
        self.ask(window);
        if self.file_over {
            let area = window.inset(6.0, 6.0);
            self.ui.frame(area, 12.0, theme::ACCENT.fade(0.08), theme::ACCENT);
            let style = text(20.0, theme::TEXT).semibold();
            self.ui.text(area, Side::Center, "Drop to open", style);
        }
    }

    /// Returns where it is.
    fn bar(&mut self, window: Area) -> Area {
        let Some(doc) = &self.doc else { return Area::default() };
        let (mut name, unsaved) = (doc.name(), self.is_unsaved());
        let pages = doc.pages.as_ref().filter(|p| p.design.sheets.len() > 1);
        if let Some(pages) = pages {
            name = format!("{name}  ·  {}", pages.sheet_name(pages.sheet));
        }
        let on_board = !doc.is_schematic();
        let (undo, redo) = (doc.can_undo(), doc.can_redo());
        let title = text(theme::BODY, theme::TEXT).semibold();
        let name_width = self.ui.width(&name, title).min(300.0);
        let project = !on_board || self.has_other_half();
        let count = 5 + 2 * on_board as u32 + project as u32;
        let buttons = count as f32 * 36.0;
        let halves = if self.has_other_half() { HALVES + 12.0 } else { 0.0 };
        let fixed = 44.0 + 16.0 + halves + 8.0 + buttons + 2.0;
        // In a narrow window the search shrinks to its icon first, then the name.
        let room = window.w - 2.0 * theme::MARGIN - fixed;
        let beside = room - SIDE - theme::MARGIN;
        let room = if self.panels && beside >= 34.0 + 60.0 { beside } else { room };
        let search = match room - name_width {
            left if left < 100.0 => 34.0,
            left => left.min(220.0),
        };
        let name_width = name_width.min((room - search).max(60.0));
        let area = Area::new(theme::MARGIN, theme::MARGIN, fixed + name_width + search, BAR);
        self.ui.panel(area);
        let mut row = area.inset(6.0, 6.0);
        if self.ui.icon_button("open", row.cut_left(34.0), Icon::Folder, false) {
            self.run(Command::Open);
        }
        row.cut_left(4.0);
        // Before the name, so that it stays under the pointer when the name changes.
        if halves > 0.0 {
            self.halves_switch(row.cut_left(HALVES), on_board);
            row.cut_left(12.0);
        }
        self.ui.text(row.cut_left(name_width + 1.0), Side::Left, &name, title);
        if unsaved {
            let dot = Area::new(row.x + 4.0, row.y + row.h / 2.0 - 3.0, 6.0, 6.0);
            self.ui.fill(dot, 3.0, theme::ACCENT);
        }
        row.cut_left(15.0);

        let field = row.cut_left(search);
        let r = self.ui.sense(id("search field"), field);
        let edge = self.ui.glide(id("search edge"), r.hovered as u8 as f32);
        let edge = theme::PANEL_EDGE.mix(theme::FAINT, edge);
        self.ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, edge);
        let mut inner = field;
        self.ui.icon(inner.cut_left(30.0f32.min(search)), Icon::Search, 15.0, theme::FAINT);
        inner.cut_right(10.0);
        if search > 200.0 {
            self.ui.text(inner, Side::Right, "Ctrl K", text(theme::SMALL, theme::FAINT));
        }
        if search > 34.0 {
            let quiet = text(theme::BODY, theme::QUIET);
            self.ui.text(inner, Side::Left, "Part, net or command", quiet);
        }
        if r.clicked {
            self.run(Command::Search);
        }
        row.cut_left(8.0);

        let flipped = self.camera.flipped();
        let mut tools = vec![
            (Icon::Save, unsaved, unsaved, Command::Save),
            (Icon::Undo, undo, false, Command::Undo),
            (Icon::Redo, redo, false, Command::Redo),
        ];
        if on_board {
            tools.push((Icon::Flip, true, flipped, Command::Flip));
            tools.push((Icon::Cube, true, self.in_space(), Command::Space));
        }
        if project {
            tools.push((Icon::Update, true, self.behind, Command::Update));
        }
        tools.push((Icon::Fit, true, false, Command::Fit));
        tools.push((Icon::Panels, true, false, Command::Panels));
        self.tools(row, &tools);
        area
    }

    /// Shows which half of the project is seen. A click goes to the other one.
    fn halves_switch(&mut self, area: Area, on_board: bool) {
        let r = self.ui.sense(id("halves"), area);
        self.ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, theme::PANEL_EDGE);
        let mut row = area.inset(3.0, 3.0);
        let half = row.w / 2.0;
        let at = self.ui.glide(id("half shown"), on_board as u8 as f32);
        let shown = Area::new(row.x + at * half, row.y, half, row.h);
        self.ui.fill(shown, theme::SMALL_RADIUS - 2.0, theme::PRESSED);
        for (label, lit) in [("Schematic", !on_board), ("Board", on_board)] {
            let color = if lit || r.hovered { theme::TEXT } else { theme::QUIET };
            self.ui.text(row.cut_left(half), Side::Center, label, text(theme::SMALL, color));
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
        for &(icon, usable, lit, command) in tools {
            let place = row.cut_left(34.0);
            row.cut_left(2.0);
            if !usable {
                self.ui.icon(place, icon, 17.0, theme::FAINT.fade(0.55));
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
            tools.push((Icon::Lock, !only_nets, locked, Command::Lock));
        }
        tools.push((Icon::Delete, !locked, false, Command::Delete));
        self.tools(row.inset(theme::PADDING - 7.0, 3.0), &tools);
    }

    /// Says what a button does, below it.
    fn hint(&mut self, under: Area, command: Command, window: Area) {
        let (name, keys) = (command.title(self.doc.as_ref()), command.keys());
        let (main, side) = (text(theme::SMALL, theme::TEXT), text(theme::SMALL, theme::FAINT));
        let (a, b) = (self.ui.width(name, main), self.ui.width(keys, side));
        let w = a + b + 32.0;
        let most = window.w - theme::MARGIN - w;
        let x = (under.x + under.w / 2.0 - w / 2.0).min(most).max(theme::MARGIN);
        let mut area = Area::new(x, under.bottom() + 12.0, w, 26.0);
        // Next to the tools on the left.
        if under.right() < 60.0 && under.y > BAR + theme::MARGIN {
            area = Area { x: under.right() + 14.0, y: under.y + 4.0, ..area };
        }
        self.ui.frame(area, theme::SMALL_RADIUS, theme::HOVER, theme::PANEL_EDGE);
        let inner = area.inset(10.0, 0.0);
        self.ui.text(inner, Side::Left, name, main);
        self.ui.text(inner, Side::Right, keys, side);
    }

    fn side(&mut self, window: Area, top: f32) {
        let x = window.w - SIDE - theme::MARGIN;
        let room = window.h - top - theme::MARGIN;
        let Some(doc) = &self.doc else { return };
        let sheets = doc.pages.as_ref().map(|p| p.design.sheets.len());
        let list = match sheets {
            Some(1) => 0.0,
            Some(n) => n as f32 * theme::ROW + 46.0,
            None if self.in_space() => self.space_panel_height(),
            None => doc.layers.len() as f32 * theme::ROW + GAP + 86.0,
        };
        let has_facts = !doc.selection.is_empty();
        let most = if has_facts { room * 0.5 } else { room };
        let upper = Area::new(x, top, SIDE, list.min(most));
        match sheets {
            Some(1) => {}
            Some(_) => self.sheets(upper),
            None if self.in_space() => self.space_panel(upper),
            None => self.layers(upper),
        }
        if has_facts {
            let y = if list > 0.0 { upper.bottom() + 10.0 } else { top };
            self.facts(Area::new(x, y, SIDE, window.h - theme::MARGIN - y));
        }
    }

    /// The sheets of a schematic, each below the one it is on.
    fn sheets(&mut self, area: Area) {
        self.ui.panel(area);
        let mut rest = area;
        let head = rest.cut_top(38.0).inset(theme::PADDING, 0.0);
        self.ui.text(head, Side::Left, "Sheets", text(theme::BODY, theme::TEXT).semibold());
        rest.h -= 8.0;
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let mut go = None;
        self.ui.scrolled("sheets", rest, |ui, at| {
            for (i, s) in pages.design.sheets.iter().enumerate() {
                let y = at.y + i as f32 * theme::ROW;
                let area = Area::new(at.x + 6.0, y, at.w - 12.0, theme::ROW);
                if area.bottom() < rest.y || area.y > rest.bottom() {
                    continue;
                }
                let r = ui.sense(id(("sheet", i)), area);
                let shown = pages.sheet == i;
                if shown {
                    ui.fill(area, theme::SMALL_RADIUS, theme::PRESSED);
                } else if r.hovered {
                    ui.fill(area, theme::SMALL_RADIUS, theme::HOVER);
                }
                let mut inner = area.inset(6.0, 0.0);
                let number = inner.cut_right(36.0);
                ui.text(number, Side::Right, &s.number, text(theme::SMALL, theme::FAINT));
                inner.cut_left(14.0 * s.depth.min(6) as f32);
                let style = text(theme::BODY, theme::TEXT);
                let style = if shown { style.medium() } else { style };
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

    fn layers(&mut self, area: Area) {
        self.ui.panel(area);
        let mut rest = area;
        let head = rest.cut_top(38.0).inset(theme::PADDING, 0.0);
        self.ui.text(head, Side::Left, "Layers", text(theme::BODY, theme::TEXT).semibold());
        let mut tabs = rest.cut_top(30.0).inset(theme::PADDING - 2.0, 1.0);
        let width = tabs.w / 4.0;
        for command in [Command::Front, Command::Back, Command::Copper, Command::Default] {
            let place = tabs.cut_left(width).inset(2.0, 0.0);
            let label = match command {
                Command::Front => "Front",
                Command::Back => "Back",
                Command::Copper => "Copper",
                _ => "Default",
            };
            self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
            if self.ui.button(label, place, label, false) {
                self.run(command);
            }
        }
        rest.cut_top(8.0);
        rest.h -= 8.0;

        let Some(doc) = &self.doc else { return };
        let rows = doc.layers.clone();
        let active = doc.active;
        let alone = self.ui.input.mods.alt || self.ui.input.mods.command;
        let mut act: Option<(Surface, bool)> = None;
        self.ui.scrolled("layers", rest, |ui, at| {
            let mut y = at.y;
            let mut copper = true;
            for row in &rows {
                if copper && !row.is_copper() {
                    copper = false;
                    let line = Area::new(at.x + theme::PADDING, y + 4.0, at.w - 24.0, 1.0);
                    ui.fill(line, 0.0, theme::PANEL_EDGE);
                    y += GAP;
                }
                let area = Area::new(at.x + 6.0, y, at.w - 12.0, theme::ROW);
                y += theme::ROW;
                if area.bottom() < rest.y || area.y > rest.bottom() {
                    continue;
                }
                let on_top = active == Some(row.surface);
                let mut left = area;
                let eye = left.cut_right(30.0);
                let id = id(("layer", &row.name));
                let r = ui.sense(id, left);
                let e = ui.sense(id ^ 1, eye);
                let near = r.hovered || e.hovered;
                let back =
                    if on_top { theme::PRESSED } else { theme::HOVER.fade(near as u8 as f32) };
                ui.fill(area, theme::SMALL_RADIUS, back);
                let shown = if row.visible { 1.0 } else { 0.35 };
                let swatch = left.cut_left(26.0);
                let dot = Area::new(swatch.x + 8.0, area.y + theme::ROW / 2.0 - 5.0, 10.0, 10.0);
                let [cr, cg, cb, _] = row.color;
                ui.fill(dot, 3.0, Color([cr, cg, cb, shown]));
                left.cut_left(4.0);
                let color = if row.visible { theme::TEXT } else { theme::FAINT };
                let style = text(theme::BODY, color);
                ui.text(left, Side::Left, &row.name, if on_top { style.medium() } else { style });
                let (icon, color) = if row.visible {
                    (Icon::Eye, if e.hovered { theme::TEXT } else { theme::QUIET })
                } else {
                    (Icon::EyeOff, if e.hovered { theme::TEXT } else { theme::FAINT.fade(0.7) })
                };
                ui.icon(eye, icon, 15.0, color);
                if r.clicked {
                    act = Some((row.surface, false));
                } else if e.clicked {
                    act = Some((row.surface, true));
                }
            }
            y - at.y
        });
        if let (Some((surface, eye)), Some(doc)) = (act, &mut self.doc) {
            match (eye, alone) {
                (_, true) => doc.solo(surface),
                (true, false) => doc.toggle(surface),
                (false, false) => doc.activate(surface),
            }
            self.keep_sketch_layer(true);
        }
    }

    fn status(&mut self, window: Area) {
        let unit = self.unit;
        let area = Area::new(theme::MARGIN, window.h - theme::MARGIN - 28.0, STATUS, LINE);
        self.ui.panel(area);
        let mut row = area.inset(theme::PADDING, 0.0);
        let number = text(theme::SMALL, theme::TEXT);
        let name = text(theme::SMALL, theme::FAINT);
        let at = match self.in_space() {
            true => self.under_pointer(),
            false => self.pointer.map(|p| self.camera.to_board(p)),
        };
        for (axis, i) in [("X", 0), ("Y", 1)] {
            let mut place = row.cut_left(82.0);
            self.ui.text(place.cut_left(14.0), Side::Left, axis, name);
            let value = at.map_or("–".to_owned(), |p| unit.place(p[i]));
            self.ui.text(place, Side::Left, &value, number);
        }
        let button = row.cut_left(36.0);
        if self.ui.button("unit", button.inset(0.0, 4.0), unit.name(), false) {
            self.run(Command::Units);
        }
        let grid = match self.in_space() {
            true => "Drag to turn".to_owned(),
            false => format!("Grid {}", unit.length(self.grid_step())),
        };
        self.ui.text(row, Side::Right, &grid, text(theme::SMALL, theme::QUIET));

        let after = self.loose_count(area);

        let hovered = || self.doc.as_ref().and_then(|d| Some(d.brief(d.hover?)));
        let under = self.moving_note().or_else(|| self.drawing_note()).or_else(hovered);
        let lines = [(under, theme::TEXT), (self.move_warning(), theme::WARNING)];
        self.guide.left = after;
        let up = LINE + 8.0 + self.way_above_status(window);
        let mut place = Area::new(area.x, area.y - up, 0.0, LINE);
        for (line, color) in lines {
            let Some(line) = line.filter(|s| !s.is_empty()) else { continue };
            let style = text(theme::SMALL, color);
            place.w = (self.ui.width(&line, style) + 24.0).min(560.0);
            self.ui.panel(place);
            self.ui.text(place.inset(theme::PADDING, 0.0), Side::Left, &line, style);
            place.y -= place.h + 8.0;
        }
    }

    /// How many connections a board still needs, next to `area`. Gives where that ends.
    fn loose_count(&mut self, area: Area) -> f32 {
        let loose = self.doc.as_ref().filter(|d| !d.is_schematic());
        let Some(loose) = loose.and_then(|d| d.loose.as_ref()).filter(|l| l.has_nets()) else {
            return area.right();
        };
        let count = loose.lines.len();
        let (words, color) = match count {
            0 => ("All connected".to_owned(), theme::ACCENT),
            n => (format!("{n} to connect"), theme::WARNING),
        };
        let style = text(theme::SMALL, theme::TEXT);
        let w = self.ui.width(&words, style) + 38.0;
        let place = Area::new(area.right() + 8.0, area.y, w, area.h);
        self.ui.panel(place);
        let r = self.ui.sense(id("loose"), place);
        if r.hovered && count > 0 {
            self.ui.fill(place.inset(3.0, 3.0), theme::SMALL_RADIUS, theme::HOVER);
        }
        self.ui.fill(Area::new(place.x + 12.0, place.y + 11.0, 6.0, 6.0), 3.0, color);
        let mut inner = place;
        inner.cut_left(26.0);
        self.ui.text(inner, Side::Left, &words, style);
        if r.clicked && count > 0 {
            self.run(Command::NextLoose);
        }
        place.right()
    }

    fn start(&mut self, window: Area) {
        if self.is_loading() {
            return;
        }
        let recent = self.recent.clone();
        let height =
            150.0 + if recent.is_empty() { 0.0 } else { 38.0 + recent.len() as f32 * 44.0 };
        let (w, h) = (420.0f32.min(window.w - 24.0), height.min(window.h - 24.0));
        let area = Area::new((window.w - w) / 2.0, (window.h - h) / 2.0, w, h);
        self.ui.panel(area);
        let mut rest = area.inset(24.0, 0.0);
        rest.cut_top(22.0);
        let head = text(20.0, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(28.0), Side::Left, "Open a project", head);
        let hint = "Drop a KiCad project, board or schematic here, or start one.";
        self.ui.text(rest.cut_top(24.0), Side::Left, hint, text(theme::BODY, theme::QUIET));
        rest.cut_top(12.0);
        let mut row = rest.cut_top(34.0);
        if self.ui.main_button("Choose a file", row.cut_left(130.0)) {
            self.run(Command::Open);
        }
        row.cut_left(8.0);
        let place = row.cut_left(130.0);
        self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
        if self.ui.button("new project", place, "New project", false) {
            self.run(Command::New);
        }
        if recent.is_empty() {
            return;
        }
        rest.cut_top(22.0);
        let quiet = text(theme::SMALL, theme::QUIET);
        self.ui.text(rest.cut_top(22.0), Side::Left, "Recent", quiet);
        let mut open: Option<PathBuf> = None;
        for (i, path) in recent.iter().enumerate() {
            let row = rest.cut_top(44.0);
            let row = Area::new(row.x - 10.0, row.y, row.w + 20.0, row.h);
            let r = self.ui.sense(id(("recent", i)), row);
            if r.hovered {
                self.ui.fill(row, theme::SMALL_RADIUS, theme::HOVER);
            }
            let mut inner = row.inset(10.0, 4.0);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let folder = path.parent().map(|p| p.to_string_lossy()).unwrap_or_default();
            let style = text(theme::BODY, theme::TEXT).medium();
            self.ui.text(inner.cut_top(18.0), Side::Left, &name, style);
            self.ui.text(inner.cut_top(18.0), Side::Left, &folder, quiet);
            if r.clicked {
                open = Some(path.clone());
            }
        }
        if let Some(path) = open {
            self.open(path);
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
        self.ui.fill(part.overlap(line), 1.5, theme::ACCENT);
    }

    fn notices(&mut self, window: Area) {
        let Some(notice) = &self.notice else { return };
        let (label, error) = (notice.text.clone(), notice.error);
        let style = text(theme::BODY, theme::TEXT);
        let w = (self.ui.width(&label, style) + 56.0).min(window.w - 24.0);
        let show = self.ui.appear(id(("notice", &label)));
        // Above what the guide shows at the bottom.
        let top = self.guide.top.unwrap_or(window.h - theme::MARGIN - LINE);
        let y = top - 52.0 + (1.0 - show) * 10.0;
        let area = Area::new((window.w - w) / 2.0, y, w, 40.0);
        self.ui.panel(area);
        let color = if error { theme::ERROR } else { theme::ACCENT };
        self.ui.fill(Area::new(area.x + 16.0, area.y + 17.0, 6.0, 6.0), 3.0, color);
        let mut inner = area;
        inner.cut_left(32.0);
        inner.cut_right(16.0);
        self.ui.text(inner, Side::Left, &label, style);
    }

    fn search(&mut self, window: Area) {
        let Some(mut palette) = self.palette.take() else { return };
        self.ui.covered = true;
        self.ui.fill(window, 0.0, Color::hex(0).fade(0.35));
        let doc = self.doc.as_ref();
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
            let place = rest.cut_top(RESULT);
            self.ui.text(place, Side::Center, "Nothing found", text(theme::BODY, theme::QUIET));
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
                let kind = inner.cut_left(76.0);
                ui.text(kind, Side::Left, e.kind, text(theme::SMALL, theme::FAINT));
                let title = text(theme::BODY, theme::TEXT).medium();
                let used = ui.text(inner, Side::Left, &e.title, title);
                inner.cut_left(used + 16.0);
                ui.text(inner, Side::Right, &e.note, text(theme::BODY, theme::QUIET));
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
