//! The start screen: a new board, drawings of those worked on last, and courses to learn it.

use crate::app::{App, Command, Request};
use crate::guide::Run;
use crate::lessons::draw_figure;
use crate::origin::Origin;
use crate::prefs::Prefs;
use crate::rooms::SIDE;
use crate::theme;
use crate::ui::{Area, Side, id, text};
use ecad_guide::{Course, course, courses};
use std::path::{Path, PathBuf};

/// Tiles are at least so wide, and so far apart.
const TILE: f32 = 270.0;
const GAP: f32 = 24.0;
/// Height of a picture to its width.
const TALL: f32 = 0.6;
/// Around the tiles.
const EDGE: f32 = 32.0;
/// Below this the two columns stand on each other.
const NARROW: f32 = 640.0;

/// What a click starts.
enum Click {
    Run(Command),
    Open(PathBuf),
    Course(&'static Course),
    Origin(Origin),
    Back,
}

/// Where tiles go, row by row.
struct Tiles {
    room: Area,
    columns: usize,
    w: f32,
    h: f32,
    next: usize,
}

impl Tiles {
    /// Never more than `most` in a row.
    fn new(room: Area, below: f32, most: usize) -> Tiles {
        let columns = (((room.w + GAP) / (TILE + GAP)) as usize).clamp(1, most);
        let w = (room.w - (columns - 1) as f32 * GAP) / columns as f32;
        Tiles { room, columns, w, h: (w * TALL).round() + below, next: 0 }
    }

    /// Height of so many tiles.
    fn height(&self, n: usize) -> f32 {
        n.div_ceil(self.columns) as f32 * (self.h + GAP)
    }

    /// The next one: its picture, and what is below that.
    fn next(&mut self) -> (Area, Area) {
        let (x, y) = (self.next % self.columns, self.next / self.columns);
        self.next += 1;
        let (x, y) = (x as f32 * (self.w + GAP), y as f32 * (self.h + GAP));
        let mut rest = Area::new(self.room.x + x, self.room.y + y, self.w, self.h);
        let picture = rest.cut_top((self.w * TALL).round());
        rest.cut_top(8.0);
        (picture, rest)
    }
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
        self.make_minis();
        self.ui.light = theme::TEXT;
        self.ui.covered = true;
        self.ui.fill(window, 0.0, theme::GROUND);
        let mut rest = window;
        let is_narrow = window.w < NARROW;
        let desk = if is_narrow { rest.cut_top(208.0) } else { rest.cut_left(SIDE) };
        let click = self.desk(desk, is_narrow);
        let click = self.boards(rest).or(click);
        match click {
            None => {}
            Some(Click::Run(c)) => self.run(c),
            Some(Click::Open(path)) => {
                self.at_start = false;
                self.leave(crate::question::Next::Open(path));
            }
            Some(Click::Course(c)) => self.take_course(c),
            Some(Click::Origin(origin)) => {
                self.set_prefs(Prefs { origin: Some(origin), ..self.prefs.clone() });
                self.requests.push(Request::Prefs);
            }
            Some(Click::Back) => self.at_start = false,
        }
    }

    /// What one can begin with, and how one works here.
    fn desk(&mut self, area: Area, is_low: bool) -> Option<Click> {
        self.dock(area);
        let mut click = None;
        let mut rest = area.inset(theme::PADDING, 16.0);
        let small = text(theme::SMALL, theme::INK.fade(0.75));
        let mut about = Area::default();
        if !is_low {
            let mut name = rest.cut_top(26.0).inset(2.0, 0.0);
            about = name.cut_right(56.0);
            let mark = self.ui.mark(name, 22.0, theme::TEXT);
            name.cut_left(mark);
            let style = text(theme::LARGE, theme::TEXT).semibold();
            self.ui.text(name, Side::Left, crate::NAME, style);
            rest.cut_top(16.0);
        }
        let place = rest.cut_top(36.0);
        if self.ui.main_button_wide("New board", place, 0.0) {
            click = Some(Click::Run(Command::New));
        }
        self.ui.text(place.inset(12.0, 0.0), Side::Right, "Ctrl N", small);
        rest.cut_top(8.0);
        let place = rest.cut_top(36.0);
        if self.ui.side_button("open a file", place, "Open a file") {
            click = Some(Click::Run(Command::Open));
        }
        let faint = text(theme::SMALL, theme::FAINT);
        self.ui.text(place.inset(12.0, 0.0), Side::Right, "Ctrl O", faint);
        rest.cut_top(8.0);
        let place = rest.cut_top(36.0);
        if self.ui.side_button("bring a folder", place, "Bring over a folder") {
            click = Some(Click::Run(Command::Bring));
        }
        rest.cut_top(4.0);
        let hint = "Or drop files or folders here, from KiCad, Altium, Eagle, EasyEDA or OrCAD";
        self.ui.paragraph(rest.cut_top(38.0), hint, 17.0, text(theme::SMALL, theme::QUIET));
        if let Some(name) = self.doc.as_ref().map(|d| d.name()) {
            rest.cut_top(8.0);
            let place = rest.cut_top(36.0);
            if self.ui.side_button("back", place, &format!("Back to {name}")) {
                click = Some(Click::Back);
            }
        }
        if is_low {
            return click;
        }
        // Here, so that the Tab key comes to it after what one starts with.
        if self.ui.button("about", about, "About", false) {
            click = Some(Click::Run(Command::About));
        }
        let rows = Origin::ALL.len() as f32 * theme::ROW;
        let mut low = Area { h: area.h - 12.0, ..area };
        let prefs = low.cut_bottom(30.0);
        let colors = low.cut_bottom(30.0);
        low.cut_bottom(14.0);
        let mut list = low.cut_bottom(rows);
        let head = low.cut_bottom(26.0).inset(theme::PADDING + 2.0, 0.0);
        if head.y < rest.y {
            return click;
        }
        let style = text(theme::SMALL, theme::QUIET);
        self.ui.text(head, Side::Left, "Keys and names as in", style);
        let own = self.prefs.origin.unwrap_or(Origin::Here);
        for origin in Origin::ALL {
            let place = list.cut_top(theme::ROW);
            if self.line(place, origin.name(), "", origin == own) {
                click = Some(Click::Origin(origin));
            }
        }
        if self.line(colors, "Colours", self.prefs.shade.name(), false) {
            click = Some(Click::Run(Command::Colors));
        }
        if self.line(prefs, "Preferences", "Ctrl ,", false) {
            click = Some(Click::Run(Command::Preferences));
        }
        click
    }

    /// A row over the whole width.
    fn line(&mut self, area: Area, label: &str, keys: &str, lit: bool) -> bool {
        let r = self.ui.sense(id(("start line", label)), area);
        let near = self.ui.glide(id(("start line lit", label)), r.hovered as u8 as f32);
        let back = if lit { theme::PRESSED } else { theme::HOVER.fade(near) };
        self.ui.fill(area, 0.0, back);
        let inner = area.inset(theme::PADDING + 2.0, 0.0);
        let style = text(theme::BODY, theme::TEXT);
        self.ui.text(inner, Side::Left, label, if lit { style.semibold() } else { style });
        self.ui.text(inner, Side::Right, keys, text(theme::SMALL, theme::FAINT));
        r.clicked
    }

    /// The boards one worked on, as drawings of them, and those one can learn with.
    fn boards(&mut self, area: Area) -> Option<Click> {
        const HEAD: f32 = 48.0;
        const NAMES: f32 = 48.0;
        const WORDS: f32 = 88.0;
        let mut click = None;
        let recent = self.recent.clone();
        let mut offset = 0.0;
        let edge = if area.w < NARROW { 16.0 } else { EDGE };
        let room = Area { h: 1e5, ..area.inset(edge, 0.0) };
        // Large, if they are all there is.
        let most = if recent.is_empty() { 2 } else { 3 };
        let tiles = Tiles::new(room, NAMES, 3);
        let lessons = Tiles::new(room, WORDS, most);
        let mut height = 20.0 + HEAD + 26.0 + lessons.height(courses().len()) + 16.0;
        if !recent.is_empty() {
            height += HEAD + tiles.height(recent.len()) + 12.0;
        }
        // Everything is drawn inside, so that it is cut off at the edges.
        self.ui.scrolled("start", area, |_, at| {
            offset = at.y - area.y;
            height
        });
        let mut rest = Area { y: area.y + offset + 20.0, ..room };
        let title = text(theme::LARGE, theme::TEXT).semibold();
        if !recent.is_empty() {
            self.ui.text(rest.cut_top(HEAD), Side::Left, "Go on with", title);
            let mut tiles = Tiles::new(rest, NAMES, 3);
            for path in &recent {
                let (picture, words) = tiles.next();
                if self.board_tile(picture, words, path) {
                    click = Some(Click::Open(path.clone()));
                }
            }
            rest.cut_top(tiles.height(recent.len()) + 12.0);
        }
        let head = match recent.is_empty() {
            true => "Build your first board",
            false => "Learn by building a board",
        };
        self.ui.text(rest.cut_top(HEAD), Side::Left, head, title);
        let says = "No experience needed. You end with files that you can order.";
        let place = Area { y: rest.y - 10.0, h: 20.0, ..rest };
        self.ui.text(place, Side::Left, says, text(theme::BODY, theme::QUIET));
        rest.cut_top(26.0);
        let mut tiles = Tiles::new(rest, WORDS, most);
        for c in courses() {
            let (picture, words) = tiles.next();
            if self.course_tile(picture, words, c) {
                click = Some(Click::Course(c));
            }
        }
        click
    }

    fn board_tile(&mut self, picture: Area, mut words: Area, path: &Path) -> bool {
        let whole = Area { h: words.bottom() - picture.y, ..picture };
        let r = self.ui.sense(id(("recent", path)), whole);
        let lit = self.ui.glide(id(("recent lit", path)), r.hovered as u8 as f32);
        self.ui.fill(picture, theme::RADIUS, theme::FIELD.mix(theme::HOVER, lit * 0.6));
        if let Some(mini) = self.mini(path) {
            mini.draw(&mut self.ui, picture.inset(18.0, 14.0));
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let folder = path.parent().map(|p| p.to_string_lossy()).unwrap_or_default();
        let style = text(theme::BODY, theme::TEXT).semibold();
        self.ui.text(words.cut_top(20.0), Side::Left, &name, style);
        let quiet = text(theme::SMALL, theme::QUIET);
        self.ui.text(words.cut_top(18.0), Side::Left, &folder, quiet);
        r.clicked
    }

    fn course_tile(&mut self, picture: Area, mut words: Area, c: &'static Course) -> bool {
        let whole = Area { h: words.bottom() - picture.y, ..picture };
        let r = self.ui.sense(id(("course", c.id)), whole);
        let lit = self.ui.glide(id(("course lit", c.id)), r.hovered as u8 as f32);
        self.ui.fill(picture, theme::RADIUS, theme::LESSON.mix(theme::LESSON_LIT, lit));
        if let Some(f) = &c.figure {
            let inner = picture.inset(18.0, 14.0);
            let k = (inner.w / f.size[0]).min(inner.h / f.size[1]);
            let x = inner.x + (inner.w - k * f.size[0]) / 2.0;
            let y = inner.y + (inner.h - k * f.size[1]) / 2.0;
            // The current only flows when one looks at it.
            let time = if r.hovered { self.now } else { 0.0 };
            draw_figure(&mut self.ui, [x, y], k, f, time, r.hovered);
        }
        let begun = self.kept.courses.iter().any(|(p, id)| id == c.id && p.is_file());
        let note = match begun {
            true => "Go on".to_owned(),
            false => format!("About {} minutes", c.minutes),
        };
        let mut line = words.cut_top(20.0);
        let quiet = text(theme::SMALL, theme::QUIET);
        let w = self.ui.width(&note, quiet);
        self.ui.text(line.cut_right(w), Side::Left, &note, quiet);
        line.cut_right(8.0);
        self.ui.text(line, Side::Left, &c.title, text(theme::BODY, theme::TEXT).semibold());
        words.cut_top(2.0);
        self.ui.paragraph(words, &c.short, 17.0, quiet);
        r.clicked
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
        Some(Run { course: course(id)?, done: Vec::new(), ask: None, gap_way: None })
    }
}

/// Where new projects go unless one says otherwise.
pub fn home() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    let home = PathBuf::from(home);
    let documents = home.join("Documents");
    Some(if documents.is_dir() { documents } else { home }.join("Boards"))
}
