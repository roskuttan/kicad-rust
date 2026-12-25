//! The start screen: a new board, those worked on last, and courses to learn it.

use crate::app::{App, Command, Request};
use crate::guide::Run;
use crate::icons::Icon;
use crate::lessons::draw_figure;
use crate::origin::Origin;
use crate::prefs::Prefs;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, id, text};
use ecad_guide::{Course, course, courses};
use std::path::{Path, PathBuf};

/// Width of both columns, and between them.
const COLUMN: f32 = 440.0;
const GAP: f32 = 40.0;
const ROW: f32 = 44.0;
const COURSE: f32 = 116.0;

/// What a click starts.
enum Click {
    Run(Command),
    Open(PathBuf),
    Course(&'static Course),
    Origin(Option<Origin>),
    Back,
}

impl App {
    /// Whether the start screen is seen.
    pub fn is_at_start(&self) -> bool {
        self.doc.is_none() || self.at_start
    }

    pub(crate) fn start(&mut self, window: Area) {
        if self.is_loading() {
            return;
        }
        self.ui.covered = true;
        self.ui.fill(window, 0.0, theme::FIELD);
        let is_wide = window.w >= 2.0 * COLUMN + GAP + 48.0;
        let w = if is_wide { 2.0 * COLUMN + GAP } else { COLUMN.min(window.w - 48.0) };
        let recent = self.recent.clone();
        let origins = if self.prefs.origin.is_none() { 122.0 } else { 26.0 };
        let left = 190.0
            + origins
            + if recent.is_empty() { 0.0 } else { 30.0 + recent.len() as f32 * ROW };
        let right = 66.0 + courses().len() as f32 * (COURSE + 12.0);
        let tall = if is_wide { left.max(right) } else { left + right + 20.0 };
        let top = ((window.h - tall) * 0.42).max(32.0);

        // It scrolls as a whole if the window is small.
        let mut click = None;
        let mut offset = 0.0;
        self.ui.scrolled("start", window, |_, at| {
            offset = at.y;
            top + tall + 32.0
        });
        let page = Area::new((window.w - w) / 2.0, offset + top, w, tall);
        let mut own = Area { w: w.min(COLUMN), ..page };
        click = self.own_projects(&mut own, &recent).or(click);
        let learn = match is_wide {
            true => Area { x: page.x + COLUMN + GAP, w: COLUMN, ..page },
            false => Area { y: page.y + left + 20.0, ..page },
        };
        click = self.learn(learn).or(click);
        match click {
            None => {}
            Some(Click::Run(c)) => self.run(c),
            Some(Click::Open(path)) => {
                self.at_start = false;
                self.leave(crate::question::Next::Open(path));
            }
            Some(Click::Course(c)) => self.take_course(c),
            Some(Click::Origin(origin)) => {
                self.set_prefs(Prefs { origin, ..self.prefs });
                self.requests.push(Request::Prefs);
            }
            Some(Click::Back) => self.at_start = false,
        }
    }

    fn own_projects(&mut self, rest: &mut Area, recent: &[PathBuf]) -> Option<Click> {
        let mut click = None;
        let quiet = text(theme::BODY, theme::QUIET);
        let head = text(28.0, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(40.0), Side::Left, "Make a board", head);
        let says = "From the first idea to files that a manufacturer takes. Each step says what \
                    comes next.";
        let used = self.ui.paragraph(Area { h: 60.0, ..*rest }, says, 20.0, quiet);
        rest.cut_top(used + 18.0);
        let mut row = rest.cut_top(38.0);
        if self.ui.main_button("New board", row.cut_left(120.0)) {
            click = Some(Click::Run(Command::New));
        }
        row.cut_left(8.0);
        let place = row.cut_left(120.0);
        self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
        if self.ui.button("open a file", place, "Open a file", false) {
            click = Some(Click::Run(Command::Open));
        }
        if let Some(name) = self.doc.as_ref().map(|d| d.name()) {
            row.cut_left(8.0);
            self.ui.frame(row, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
            if self.ui.button("back", row, &format!("Back to {name}"), false) {
                click = Some(Click::Back);
            }
        }
        rest.cut_top(8.0);
        let small = text(theme::SMALL, theme::FAINT);
        let hint = "Or drop a KiCad project, board or schematic here.";
        self.ui.text(rest.cut_top(20.0), Side::Left, hint, small);
        click = self.origins(rest).or(click);
        if recent.is_empty() {
            return click;
        }
        rest.cut_top(26.0);
        let title = text(theme::BODY, theme::TEXT).semibold();
        self.ui.text(rest.cut_top(28.0), Side::Left, "Go on with", title);
        for (i, path) in recent.iter().enumerate() {
            let row = rest.cut_top(ROW);
            let row = Area::new(row.x - 10.0, row.y, row.w + 20.0, row.h);
            let r = self.ui.sense(id(("recent", i)), row);
            if r.hovered {
                self.ui.fill(row, theme::SMALL_RADIUS, theme::HOVER);
            }
            let mut inner = row.inset(10.0, 4.0);
            let is_schematic = path.extension().is_some_and(|e| e == "kicad_sch");
            let icon = if is_schematic { Icon::Wire } else { Icon::Part };
            self.ui.icon(inner.cut_left(18.0), icon, 16.0, theme::FAINT);
            inner.cut_left(12.0);
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let folder = path.parent().map(|p| p.to_string_lossy()).unwrap_or_default();
            let style = text(theme::BODY, theme::TEXT).medium();
            self.ui.text(inner.cut_top(18.0), Side::Left, &name, style);
            self.ui.text(inner.cut_top(18.0), Side::Left, &folder, small);
            if r.clicked {
                click = Some(Click::Open(path.clone()));
            }
        }
        click
    }

    /// Asks which tool one knows, or says how much of it is found here.
    fn origins(&mut self, rest: &mut Area) -> Option<Click> {
        let mut click = None;
        let quiet = text(theme::SMALL, theme::QUIET);
        let Some(origin) = self.prefs.origin else {
            rest.cut_top(22.0);
            let head = text(theme::BODY, theme::TEXT).semibold();
            let asks = "Do you know another tool?";
            self.ui.text(rest.cut_top(22.0), Side::Left, asks, head);
            let says = "Its keys will work here, and the search knows its names.";
            self.ui.text(rest.cut_top(20.0), Side::Left, says, quiet);
            rest.cut_top(8.0);
            let mut row = rest.cut_top(28.0);
            for origin in Origin::ALL.into_iter().skip(1).chain([Origin::Here]) {
                let name = if origin == Origin::Here { "No" } else { origin.name() };
                let w = self.ui.width(name, text(theme::BODY, theme::TEXT).medium()) + 20.0;
                let place = row.cut_left(w);
                row.cut_left(6.0);
                self.ui.frame(place, theme::SMALL_RADIUS, Color::CLEAR, theme::PANEL_EDGE);
                if self.ui.button(&format!("from {name}"), place, name, false) {
                    click = Some(Click::Origin(Some(origin)));
                }
            }
            return click;
        };
        rest.cut_top(6.0);
        let mut row = rest.cut_top(20.0);
        if origin != Origin::Here {
            let name = origin.name();
            let says = format!("The keys of {name} work here, and the search knows its names.");
            let used = self.ui.text(row, Side::Left, &says, quiet);
            row.cut_left(used + 8.0);
            if self.ui.button("another tool", row.cut_left(56.0), "Change", false) {
                click = Some(Click::Origin(None));
            }
        }
        click
    }

    fn learn(&mut self, mut rest: Area) -> Option<Click> {
        let mut click = None;
        let head = text(theme::TITLE, theme::TEXT).semibold();
        rest.cut_top(8.0);
        self.ui.text(rest.cut_top(24.0), Side::Left, "Learn by building a real board", head);
        let says = "No experience needed. In the end you have files to order.";
        let quiet = text(theme::BODY, theme::QUIET);
        self.ui.text(rest.cut_top(22.0), Side::Left, says, quiet);
        rest.cut_top(12.0);
        for (i, c) in courses().iter().enumerate() {
            let area = rest.cut_top(COURSE);
            rest.cut_top(12.0);
            let r = self.ui.sense(id(("course", i)), area);
            let lit = self.ui.glide(id(("course lit", i)), r.hovered as u8 as f32);
            let edge = theme::PANEL_EDGE.mix(self.ui.light, lit * 0.7);
            self.ui.frame(area, theme::RADIUS, theme::PANEL.mix(theme::HOVER, lit * 0.6), edge);
            let mut inner = area.inset(14.0, 14.0);
            let picture = inner.cut_left(132.0);
            if let Some(f) = &c.figure {
                // The current only flows when one looks at it.
                let time = if r.hovered { self.now } else { 0.0 };
                draw_figure(&mut self.ui, [picture.x, picture.y], f, time, r.hovered);
            }
            inner.cut_left(16.0);
            let title = text(theme::TITLE, theme::TEXT).semibold();
            self.ui.text(inner.cut_top(20.0), Side::Left, &c.title, title);
            let style = text(theme::SMALL, theme::QUIET);
            self.ui.paragraph(inner.cut_top(50.0), &c.short, 16.0, style);
            let begun = self.kept.courses.iter().any(|(p, id)| id == c.id && p.is_file());
            let note = match begun {
                true => "Go on".to_owned(),
                false => format!("About {} minutes", c.minutes),
            };
            let style = text(theme::SMALL, self.ui.light).medium();
            self.ui.text(inner.cut_top(18.0), Side::Left, &note, style);
            if r.clicked {
                click = Some(Click::Course(c));
            }
        }
        click
    }

    /// Goes on with a course, or begins it in a new project.
    pub fn take_course(&mut self, c: &'static Course) {
        self.at_start = false;
        let begun = self.kept.courses.iter().rev().find(|(p, id)| id == c.id && p.is_file());
        if let Some((path, _)) = begun.cloned() {
            return self.leave(crate::question::Next::Open(path));
        }
        let Some(home) = &self.home else {
            return self.tell("There is no folder for new projects".to_owned(), true);
        };
        let free = |n: &usize| {
            let name = if *n == 1 { c.title.clone() } else { format!("{} {n}", c.title) };
            Some(home.join(name)).filter(|p| !p.exists())
        };
        let Some(place) = (1..100).find_map(|n| free(&n)) else { return };
        if let Some(schematic) = self.create(&place) {
            self.kept.courses.push((schematic, c.id.to_owned()));
            self.requests.push(Request::Keep);
        }
    }

    /// The course that is taken in this project.
    pub(crate) fn course_of(&self, path: &Path) -> Option<Run> {
        let schematic = path.with_extension("kicad_sch");
        let (_, id) = self.kept.courses.iter().rev().find(|c| c.0 == schematic)?;
        Some(Run { course: course(id)?, done: Vec::new() })
    }
}

/// Where new projects go unless one says otherwise.
pub fn home() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    let home = PathBuf::from(home);
    let documents = home.join("Documents");
    Some(if documents.is_dir() { documents } else { home }.join("Boards"))
}
