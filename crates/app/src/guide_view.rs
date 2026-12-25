//! What the guide shows: the way from schematic to files at the bottom, the card with the next
//! thing to do above it, and marks where something is open.

use crate::app::{App, Command};
use crate::guide::{Run, points};
use crate::icons::Icon;
use crate::panels::SIDE;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, TextStyle, Ui, id, text};
use ecad_geom::Pt;
use ecad_guide::{Do, Level, Shape, Stage, State, Tip, lesson};

/// Width of the status line at the left.
pub(crate) const STATUS: f32 = 330.0;
/// Its height, and that of the way.
pub(crate) const LINE: f32 = 28.0;
const CARD: f32 = 400.0;
const PAD: f32 = 16.0;
/// Rows of tips that are seen at once.
const ROWS: f32 = 5.0;
const STEP: f32 = 18.0;

/// What a click on the card starts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Click {
    Close,
    Run(Command),
    /// Goes to a tip.
    Show(usize),
    Fix(usize),
    /// Goes to a tip and starts a command there.
    Settle(usize, Command),
    Read(&'static str),
    /// Does what a task of a course is about.
    Act(&'static Do),
    /// Goes back to the course.
    Course,
    EndCourse,
}

/// A part of the card.
enum Piece {
    Head {
        title: String,
        note: String,
    },
    /// How much of a course is done.
    Progress(usize, usize),
    Title(String),
    /// What is open for a task.
    Part(String),
    Says(String),
    /// What to press. The first one is what one most likely wants.
    Buttons(Vec<(String, Click)>),
    /// Tips of the step, and the chosen one.
    Rows(Vec<(Level, String)>, Option<usize>),
}

const fn title_style() -> TextStyle {
    text(theme::TITLE, theme::TEXT).semibold()
}

fn says_style() -> TextStyle {
    text(theme::BODY, theme::QUIET.mix(theme::TEXT, 0.35))
}

fn color_of(level: Level) -> Color {
    match level {
        Level::Problem => theme::WARNING,
        Level::Advice => theme::QUIET,
        Level::Good => theme::ACCENT,
    }
}

impl Piece {
    fn height(&self, ui: &mut Ui, w: f32) -> f32 {
        let lines = |ui: &mut Ui, t: &str, style| ui.wrapped(t, w, 12, style).len() as f32;
        match self {
            Piece::Head { .. } => 36.0,
            Piece::Progress(..) => 14.0,
            Piece::Part(_) => 28.0,
            Piece::Title(t) => lines(ui, t, title_style()) * 21.0 + 2.0,
            Piece::Says(t) => lines(ui, t, says_style()) * STEP + 4.0,
            Piece::Buttons(_) => 46.0,
            Piece::Rows(rows, _) => (rows.len() as f32).min(ROWS) * theme::ROW + 15.0,
        }
    }
}

/// The buttons that fit a tip. `i` is its place in the list.
fn buttons(tip: &Tip, i: usize) -> Vec<(String, Click)> {
    let own = match tip.key {
        "open-pin" => Some(("Draw a wire", Command::Wire)),
        "no-footprint" => Some(("Choose a footprint", Command::Footprint)),
        "no-value" => Some(("Set the value", Command::Value)),
        "no-reference" | "same-reference" => Some(("Name it", Command::Edit)),
        "outside" => Some(("Pick up", Command::Move)),
        _ => None,
    };
    let mut all = Vec::new();
    match tip.key {
        "not-on-board" | "behind" => {
            all.push(("Update the board".to_owned(), Click::Run(Command::Update)));
        }
        _ => {}
    }
    all.extend(own.map(|(label, c)| (label.to_owned(), Click::Settle(i, c))));
    all.extend(tip.fix.as_ref().map(|f| (f.label.clone(), Click::Fix(i))));
    let is_somewhere = !tip.nodes.is_empty() || tip.at.is_some() || !tip.marks.is_empty();
    if all.is_empty() && is_somewhere {
        all.push(("Show".to_owned(), Click::Show(i)));
    }
    all.extend(tip.lesson.map(|l| ("Why?".to_owned(), Click::Read(l))));
    all
}

impl App {
    /// Where the way goes: between the status line and the side panel, or above the status line
    /// if there is too little room.
    fn way_room(&self, window: Area) -> Area {
        let y = window.h - theme::MARGIN - LINE;
        let x = self.guide.left.max(theme::MARGIN + STATUS) + theme::MARGIN;
        let right = window.w - SIDE - 2.0 * theme::MARGIN;
        if right - x >= 300.0 {
            Area::new(x, y, right - x, LINE)
        } else {
            let w = (right - theme::MARGIN).max(STATUS);
            Area::new(theme::MARGIN, y - LINE - 8.0, w, LINE)
        }
    }

    /// Room at the bottom left that the way takes, above the status line.
    pub(crate) fn way_above_status(&self, window: Area) -> f32 {
        let is_above = self.way_room(window).x == theme::MARGIN;
        let shown = self.panels && self.guide.path().is_some();
        if shown && is_above { LINE + 8.0 } else { 0.0 }
    }

    pub(crate) fn guide(&mut self, window: Area) {
        self.guide.top = None;
        let Some(path) = self.guide.path() else { return };
        let current = path.stage();
        let looked_at = self.guide.at().filter(|_| self.guide.shown);
        let steps: Vec<(Stage, State, String)> =
            path.steps.iter().map(|s| (s.stage, s.state, s.note())).collect();
        let room = self.way_room(window);
        let at = self.way(room, &steps, current, looked_at);
        self.guide.top = Some(room.y);
        if self.guide.shown {
            self.card(at, room, window);
        }
    }

    /// The steps in a row. Gives where the step is that is looked at.
    fn way(
        &mut self,
        room: Area,
        steps: &[(Stage, State, String)],
        current: Option<Stage>,
        looked_at: Option<Stage>,
    ) -> Area {
        let steps: Vec<_> = steps.iter().filter(|s| s.1 != State::Missing).collect();
        let style = text(theme::SMALL, theme::TEXT).medium();
        let small = text(theme::SMALL, theme::QUIET);
        // As much as fits: all names and notes, then the note of the current step alone, then
        // only marks for the others.
        let words = |tight: u8, s: &(Stage, State, String)| {
            let is_current = Some(s.0) == current;
            let name = tight < 2 || is_current || Some(s.0) == looked_at;
            let note = s.1 == State::Open && (tight == 0 || is_current);
            (if name { s.0.name() } else { "" }, if note { s.2.clone() } else { String::new() })
        };
        let width = |ui: &mut Ui, (name, note): &(&str, String)| {
            let gap = |w: f32| if w > 0.0 { w + 6.0 } else { 0.0 };
            34.0 + gap(ui.width(name, style)) + gap(ui.width(note, small))
        };
        let ui = &mut self.ui;
        let mut total = |tight: u8| -> f32 {
            steps.iter().map(|s| width(ui, &words(tight, s))).sum::<f32>() + 8.0
        };
        let tight = (0..2).find(|t| total(*t) <= room.w).unwrap_or(2);
        let w = total(tight).min(room.w);
        let area = Area { x: room.x + (room.w - w) / 2.0, w, ..room };
        // Beside the status line if it stands above it.
        let area = if room.x == theme::MARGIN { Area { x: room.x, ..area } } else { area };
        self.ui.panel(area);
        let mut row = area.inset(4.0, 3.0);
        let mut place = area;
        let mut go = None;
        for (i, s) in steps.iter().enumerate() {
            let (stage, state, _) = s;
            let shown = words(tight, s);
            let own = row.cut_left(width(&mut self.ui, &shown));
            let (name, note) = shown;
            let r = self.ui.sense(id(("stage", *stage as u8)), own);
            let lit = self.ui.glide(id(("stage lit", *stage as u8)), r.hovered as u8 as f32);
            let is_seen = Some(*stage) == looked_at;
            let back = if is_seen { theme::PRESSED } else { theme::HOVER.fade(lit) };
            self.ui.fill(own, theme::SMALL_RADIUS, back);
            let mut inner = own;
            inner.cut_left(6.0);
            let glyph = inner.cut_left(18.0);
            self.stage_mark(glyph, *stage, *state, Some(*stage) == current);
            inner.cut_left(5.0);
            let color = match state {
                State::Ahead => theme::FAINT.mix(theme::TEXT, lit * 0.6),
                _ if Some(*stage) == current || is_seen => theme::TEXT,
                _ => theme::QUIET.mix(theme::TEXT, lit),
            };
            let used = self.ui.text(inner, Side::Left, name, TextStyle { color, ..style });
            if used > 0.0 {
                inner.cut_left(used + 6.0);
            }
            self.ui.text(inner, Side::Left, &note, small);
            if is_seen || (looked_at.is_none() && i == 0) {
                place = own;
            }
            if r.clicked {
                go = Some(*stage);
            }
        }
        if let Some(stage) = go {
            self.look_at_stage(stage);
        }
        place
    }

    /// A tick, a ring with a dot for where one is, or a faint ring.
    fn stage_mark(&mut self, area: Area, stage: Stage, state: State, is_current: bool) {
        let done =
            self.ui.glide(id(("stage done", stage as u8)), (state == State::Done) as u8 as f32);
        let ring = |size: f32| {
            let (x, y) = (area.x + (area.w - size) / 2.0, area.y + (area.h - size) / 2.0);
            Area::new(x, y, size, size)
        };
        let edge = match state {
            State::Open if is_current => theme::ACCENT,
            State::Open => theme::WARNING,
            _ => theme::FAINT.fade(0.7),
        };
        if done < 1.0 {
            self.ui.frame(ring(12.0), 6.0, Color::CLEAR, edge.fade(1.0 - done));
        }
        if is_current {
            self.ui.fill(ring(6.0), 3.0, theme::ACCENT);
        }
        if done > 0.0 {
            let size = 14.0 * done;
            self.ui.fill(ring(size), size / 2.0, theme::ACCENT.fade(0.22 * done));
            self.ui.icon(ring(14.0), Icon::Check, 10.0, theme::ACCENT.fade(done));
        }
    }

    /// What the card says now.
    fn pieces(&self) -> Vec<Piece> {
        let Some(path) = self.guide.path() else { return Vec::new() };
        let learn = |id: &'static str| ("Why?".to_owned(), Click::Read(id));
        if let Some(run) = self.guide.run.as_ref().filter(|_| self.guide.stage.is_none()) {
            return self.course_pieces(run);
        }
        let Some(stage) = self.guide.at() else {
            return vec![
                Piece::Head { title: "All steps are done".to_owned(), note: String::new() },
                Piece::Title("Your board is ready to order".to_owned()),
                Piece::Says("Send the folder with the files to a manufacturer.".to_owned()),
                Piece::Buttons(vec![learn(Stage::Make.lesson())]),
            ];
        };
        let step = path.step(stage);
        let mut all = vec![Piece::Head { title: stage.name().to_owned(), note: step.note() }];
        let next = path.next_in(stage);
        let short = || lesson(stage.lesson()).map_or(String::new(), |l| l.short.clone());
        if let Some((i, tip)) = self.guide.tip().and_then(|i| Some((i, step.tips.get(i)?))) {
            all.push(Piece::Title(tip.title.clone()));
            all.push(Piece::Says(self.names().with_keys(&tip.says)));
            all.push(Piece::Buttons(buttons(tip, i)));
            if step.tips.len() > 1 {
                let rows = step.tips.iter().map(|t| (t.level, t.title.clone())).collect();
                all.push(Piece::Rows(rows, Some(i)));
            }
        } else if let Some(next) = next {
            all.push(Piece::Title(next.title));
            all.push(Piece::Says(self.names().with_keys(&next.says)));
            let command = App::command_for(next.act);
            let mut row: Vec<_> =
                command.map(|(l, c)| (l.to_owned(), Click::Run(c))).into_iter().collect();
            row.extend(next.lesson.map(learn));
            all.push(Piece::Buttons(row));
        } else {
            let first = path.stage().map_or("", Stage::name);
            let title = match step.state {
                State::Done => "Nothing is left to do here".to_owned(),
                State::Ahead => format!("First finish: {first}"),
                _ => stage.name().to_owned(),
            };
            all.push(Piece::Title(title));
            all.push(Piece::Says(short()));
            all.push(Piece::Buttons(vec![learn(stage.lesson())]));
        }
        let row = all.iter_mut().find_map(|p| match p {
            Piece::Buttons(row) => Some(row),
            _ => None,
        });
        if let (Some(_), Some(row)) = (&self.guide.run, row) {
            row.push(("Back to the course".to_owned(), Click::Course));
        }
        all
    }

    /// The task of a course that comes next.
    fn course_pieces(&self, run: &Run) -> Vec<Piece> {
        let head = |note| Piece::Head { title: run.course.title.clone(), note };
        let total = run.done.len();
        let Some((i, task)) = run.task() else {
            if total == 0 {
                return vec![head(String::new())];
            }
            let says = "That is a board of your own, from the idea to the files. Change it, or \
                        begin another one: from here on the way is always the same.";
            return vec![
                head("done".to_owned()),
                Piece::Progress(total, total),
                Piece::Title("You made it".to_owned()),
                Piece::Says(says.to_owned()),
                Piece::Buttons(vec![("Finish the course".to_owned(), Click::EndCourse)]),
            ];
        };
        let mut all = vec![
            head(format!("step {} of {total}", i + 1)),
            Piece::Progress(i, total),
            Piece::Title(task.title.clone()),
            Piece::Says(self.names().with_keys(&task.says)),
        ];
        let label = match &task.act {
            Do::Place(_) | Do::Power(_) => "Find it",
            Do::Wire => "Draw a wire",
            Do::Value => "Set the value",
            Do::Footprint => "Choose a footprint",
            Do::Update => "Update the board",
            Do::Outline => "Draw the edge",
            Do::Zone => "Draw the area",
            Do::Next => "",
        };
        let why = task.lesson.as_deref().and_then(lesson);
        let why = why.map(|l| ("Why?".to_owned(), Click::Read(l.id)));
        if !label.is_empty() {
            let own = [(label.to_owned(), Click::Act(&task.act))];
            all.push(Piece::Buttons(own.into_iter().chain(why).collect()));
            return all;
        }
        let (Some(path), Some(stage)) = (self.guide.path(), self.guide.at()) else { return all };
        let step = path.step(stage);
        if let Some((i, tip)) = self.guide.tip().and_then(|i| Some((i, step.tips.get(i)?))) {
            all.push(Piece::Part(tip.title.clone()));
            all.push(Piece::Buttons(buttons(tip, i)));
            if step.tips.len() > 1 {
                let rows = step.tips.iter().map(|t| (t.level, t.title.clone())).collect();
                all.push(Piece::Rows(rows, Some(i)));
            }
        } else {
            let next = path.next_in(stage).and_then(|n| App::command_for(n.act));
            let own = next.map(|(l, c)| (l.to_owned(), Click::Run(c)));
            all.push(Piece::Buttons(own.into_iter().chain(why).collect()));
        }
        all
    }

    fn card(&mut self, under: Area, room: Area, window: Area) {
        let mut pieces = self.pieces();
        let show = self.ui.appear(id("guide card"));
        let w = CARD.min(window.w - 2.0 * theme::MARGIN);
        let inner = w - 2.0 * PAD;
        let heights: Vec<f32> = pieces.iter().map(|p| p.height(&mut self.ui, inner)).collect();
        let h = heights.iter().sum::<f32>() + 4.0;
        // Over the step that it is about, but clear of the panels at the sides.
        let least = theme::MARGIN + if window.w > 900.0 { 46.0 + theme::MARGIN } else { 0.0 };
        let beside = match self.guide.lesson() {
            Some(_) => crate::lessons::WIDTH + theme::MARGIN,
            None => 0.0,
        };
        let most = (window.w - SIDE - 2.0 * theme::MARGIN - w - beside).max(least);
        let x = (under.x + under.w / 2.0 - w / 2.0).clamp(least, most);
        let y = room.y - h - 10.0 + (1.0 - show) * 8.0;
        let area = Area::new(x, y, w, h);
        self.guide.top = Some(y);
        self.ui.panel(area);
        let mut rest = area.inset(PAD, 0.0);
        let mut click = None;
        for (piece, h) in pieces.iter_mut().zip(heights) {
            let place = rest.cut_top(h);
            click = click.or(self.piece(piece, place));
        }
        match click {
            None => {}
            Some(Click::Close) => self.guide.shown = false,
            Some(Click::Run(c)) => {
                if !c.fits(self.doc.as_ref()) {
                    self.run(Command::Switch);
                }
                self.run(c);
            }
            Some(Click::Show(i)) => self.show_tip(i),
            Some(Click::Fix(i)) => self.fix_tip(i),
            Some(Click::Settle(i, c)) => self.settle_tip(i, c),
            Some(Click::Read(l)) => self.read(l),
            Some(Click::Act(act)) => self.act(act),
            Some(Click::Course) => self.guide.stage = None,
            Some(Click::EndCourse) => self.end_course(),
        }
    }

    fn piece(&mut self, piece: &Piece, area: Area) -> Option<Click> {
        let mut click = None;
        match piece {
            Piece::Head { title, note } => {
                let mut row = Area { h: 28.0, y: area.y + 7.0, ..area };
                let close = row.cut_right(22.0);
                if self.ui.icon_button("close guide", close, Icon::Close, false) {
                    click = Some(Click::Close);
                }
                let style = text(theme::SMALL, theme::ACCENT).medium();
                let used = self.ui.text(row, Side::Left, title, style);
                row.cut_left(used + 8.0);
                self.ui.text(row, Side::Left, note, text(theme::SMALL, theme::FAINT));
            }
            Piece::Progress(done, total) => {
                let line = Area { h: 3.0, y: area.y + 1.0, ..area };
                self.ui.fill(line, 1.5, theme::PRESSED);
                let part = *done as f32 / (*total).max(1) as f32;
                let part = self.ui.glide(id("course progress"), part);
                self.ui.fill(Area { w: line.w * part, ..line }, 1.5, theme::ACCENT);
            }
            Piece::Part(t) => {
                let mut row = Area { y: area.y + 6.0, h: 22.0, ..area };
                let dot = row.cut_left(14.0);
                let dot = Area::new(dot.x, dot.y + 8.0, 6.0, 6.0);
                self.ui.fill(dot, 3.0, theme::WARNING);
                let style = text(theme::BODY, theme::TEXT).medium();
                self.ui.text(row, Side::Left, t, style);
            }
            Piece::Title(t) => {
                self.ui.paragraph(area, t, 21.0, title_style());
            }
            Piece::Says(t) => {
                let area = Area { h: area.h + STEP, ..area };
                self.ui.paragraph(area, t, STEP, says_style());
            }
            Piece::Buttons(all) => {
                let mut row = Area { y: area.y + 6.0, h: 30.0, ..area };
                for (i, (label, does)) in all.iter().enumerate() {
                    let style = text(theme::BODY, theme::TEXT).semibold();
                    let keys = match does {
                        Click::Run(c) | Click::Settle(_, c) => self.keys_for(*c),
                        _ => "",
                    };
                    let small = text(theme::SMALL, theme::ON_ACCENT.fade(0.65)).medium();
                    let extra = if keys.is_empty() || i > 0 {
                        0.0
                    } else {
                        self.ui.width(keys, small) + 8.0
                    };
                    let is_main = i == 0 && !matches!(does, Click::Read(_) | Click::Course);
                    let place = row.cut_left(self.ui.width(label, style) + extra + 26.0);
                    row.cut_left(8.0);
                    let clicked = if is_main {
                        self.main_with_keys(label, keys, place, extra)
                    } else {
                        let clear = Color::CLEAR;
                        self.ui.frame(place, theme::SMALL_RADIUS, clear, theme::PANEL_EDGE);
                        self.ui.button(&format!("guide {label}"), place, label, false)
                    };
                    if clicked {
                        click = Some(*does);
                    }
                }
            }
            Piece::Rows(rows, chosen) => {
                let line = Area::new(area.x - PAD + 1.0, area.y, area.w + 2.0 * PAD - 2.0, 1.0);
                self.ui.fill(line, 0.0, theme::PANEL_EDGE);
                let list = Area::new(area.x - 8.0, area.y + 6.0, area.w + 16.0, area.h - 11.0);
                self.ui.scrolled("tips", list, |ui, at| {
                    for (i, (level, title)) in rows.iter().enumerate() {
                        let y = at.y + i as f32 * theme::ROW;
                        let row = Area::new(at.x, y, at.w - 6.0, theme::ROW);
                        if row.bottom() < list.y || row.y > list.bottom() {
                            continue;
                        }
                        let r = ui.sense(id(("tip", i)), row);
                        if *chosen == Some(i) {
                            ui.fill(row, theme::SMALL_RADIUS, theme::PRESSED);
                        } else if r.hovered {
                            ui.fill(row, theme::SMALL_RADIUS, theme::HOVER);
                        }
                        let mut inner = row.inset(8.0, 0.0);
                        let dot = inner.cut_left(16.0);
                        let dot = Area::new(dot.x, dot.y + theme::ROW / 2.0 - 3.0, 6.0, 6.0);
                        ui.fill(dot, 3.0, color_of(*level));
                        ui.text(inner, Side::Left, title, text(theme::BODY, theme::TEXT));
                        if r.clicked {
                            click = Some(Click::Show(i));
                        }
                    }
                    rows.len() as f32 * theme::ROW
                });
            }
        }
        click
    }

    /// The main button, with the key that does the same.
    fn main_with_keys(&mut self, label: &str, keys: &str, area: Area, extra: f32) -> bool {
        let clicked = self.ui.main_button_wide(label, area, extra);
        if extra > 0.0 {
            let small = text(theme::SMALL, theme::ON_ACCENT.fade(0.65)).medium();
            let area = area.inset(13.0, 0.0);
            self.ui.text(area, Side::Right, keys, small);
        }
        clicked
    }

    /// Marks what is open on what is shown, while the card is about it.
    pub(crate) fn guide_marks(&mut self) {
        if !self.guide.shown || !self.panels || self.moving.is_some() {
            return;
        }
        let Some(stage) = self.guide.at() else { return };
        let Some(path) = self.guide.path() else { return };
        let Some(doc) = &self.doc else { return };
        let sheet = doc.pages.as_ref().map(|p| p.sheet);
        // While parts are put down, that their pins are open goes without saying.
        let task = self.guide.run.as_ref().filter(|_| self.guide.stage.is_none());
        let act = task.and_then(Run::task).map(|(_, t)| &t.act);
        if !matches!(act, None | Some(Do::Next | Do::Wire)) {
            return;
        }
        let chosen = self.guide.tip().filter(|_| act != Some(&Do::Wire));
        let k = self.ui.scale as f64;
        let on = |p: Pt| {
            let at = self.camera.to_screen([p.x as f64, p.y as f64]);
            [(at[0] / k) as f32, (at[1] / k) as f32]
        };
        let mut dots = Vec::new();
        let mut lines: Vec<(Vec<[f32; 2]>, Color)> = Vec::new();
        for (i, tip) in path.step(stage).tips.iter().enumerate() {
            if tip.sheet != sheet {
                continue;
            }
            let is_chosen = chosen == Some(i);
            let color = color_of(tip.level);
            if let Some(at) = tip.at {
                dots.push((on(at), color, is_chosen.then(|| tip.title.clone())));
            }
            let ghost = tip.fix.iter().flat_map(|f| &f.ghost).filter(|_| is_chosen);
            let marks = tip.marks.iter().map(|m| (m, color));
            for (mark, color) in marks.chain(ghost.map(|m| (m, theme::ACCENT))) {
                let mut all: Vec<[f32; 2]> = points(&mark.shape).into_iter().map(on).collect();
                match mark.shape {
                    Shape::Point(_) => continue,
                    Shape::Line(_) => {}
                    Shape::Area(_) => all.extend(all.first().copied()),
                }
                lines.push((all, color));
            }
        }
        for (all, color) in lines {
            for pair in all.windows(2) {
                self.ui.line(pair[0], pair[1], 2.0, color.fade(0.9));
            }
        }
        for (at, color, chosen) in dots {
            let r = match &chosen {
                // The ring closes in on its place.
                Some(title) => 9.0 + 26.0 * (1.0 - self.ui.appear(id(("mark", title)))),
                None => 5.0,
            };
            let area = Area::new(at[0] - r, at[1] - r, 2.0 * r, 2.0 * r);
            if chosen.is_some() {
                self.ui.frame(area.inset(-1.0, -1.0), r + 1.0, Color::CLEAR, color);
            }
            self.ui.frame(area, r, color.fade(0.12), color);
        }
    }
}
