//! What the guide shows: the way from schematic to files at the foot of the window, a line above it
//! that says what to do next, and marks where something is open.

use crate::app::{App, Command};
use crate::guide::{Run, points};
use crate::icons::Icon;
use crate::lessons::flow;
use crate::rooms::Rooms;
use crate::spots::{self, Spot, Wish, way_past};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, TextStyle, Ui, id, text};
use ecad_geom::{Pt, pt};
use ecad_guide::{Do, Gap, Level, Shape, Stage, State, Tip, lesson};

/// Rows of tips that are seen at once.
const ROWS: f32 = 8.0;
/// Between lines of text.
const STEP: f32 = 19.0;
/// Around the text.
const PAD: f32 = 10.0;
/// Text narrower than this is hard to read, so the buttons go below it.
const LEAST: f32 = 280.0;

/// What a click on the prompt starts.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Click {
    Close,
    /// Shows or hides the list of all that is open.
    List,
    Run(Command),
    /// Goes to a tip.
    Show(usize),
    Fix(usize),
    /// Goes to a tip and starts a command there.
    Settle(usize, Command),
    Read(&'static str),
    /// Does what a task of a course is about.
    Act,
    /// Goes back to the course.
    Course,
    EndCourse,
    /// Shows the steps to a board one after the other, instead of all in one go.
    Steps,
    /// Ends the work on the whole board.
    Stop,
}

/// A part of the prompt.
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

fn says_style() -> TextStyle {
    text(theme::BODY, theme::QUIET)
}

/// Dots and lines over the design that show what tips are about.
pub(crate) struct Marks {
    /// The chosen ones have a title.
    pub dots: Vec<([f32; 2], Color, Option<String>)>,
    pub lines: Vec<(Vec<[f32; 2]>, Color)>,
}

pub(crate) fn color_of(level: Level) -> Color {
    match level {
        Level::Problem => theme::WARNING,
        Level::Advice | Level::Good => theme::QUIET,
    }
}

/// The prompt, laid out for a width.
#[derive(Default)]
struct Prompt {
    /// The course that is taken, and how far one is.
    head: String,
    progress: Option<(usize, usize)>,
    title: String,
    /// Lines of text.
    says: Vec<String>,
    part: Option<String>,
    /// With their widths, and the room for their keys.
    buttons: Vec<(String, Click, &'static str, f32, f32)>,
    rows: Vec<(Level, String)>,
    chosen: Option<usize>,
    /// Width of all buttons.
    wide: f32,
    /// The buttons stand below the text.
    below: bool,
}

impl Prompt {
    fn height(&self) -> f32 {
        let lines = 1 + self.says.len() + self.part.is_some() as usize;
        let text = lines as f32 * STEP + 2.0 * PAD;
        if self.below { text + theme::BUTTON + 6.0 } else { text.max(theme::BUTTON + 2.0 * PAD) }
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
    if matches!(tip.key, "no-edge" | "outside") {
        all.insert(0, ("Place all parts".to_owned(), Click::Run(Command::Arrange)));
    }
    if tip.key == "no-footprint" {
        all.insert(0, ("Take the usual ones".to_owned(), Click::Run(Command::Usual)));
    }
    all.extend(tip.fix.as_ref().map(|f| (f.label.clone(), Click::Fix(i))));
    let is_somewhere = !tip.nodes.is_empty() || tip.at.is_some() || !tip.marks.is_empty();
    if all.is_empty() && is_somewhere {
        all.push(("Show".to_owned(), Click::Show(i)));
    }
    if ecad_drc::Kind::parse(tip.key).is_some() {
        all.push(("See all".to_owned(), Click::Run(Command::Check)));
    }
    all.extend(tip.lesson.map(|l| ("Why?".to_owned(), Click::Read(l))));
    all
}

impl App {
    /// The steps, joined by a track as far as they are done, and by a thin line where a track is
    /// still to come. Takes its room off the left of `rest`.
    pub(crate) fn way(&mut self, rest: &mut Area) {
        let Some(path) = self.guide.path() else { return };
        let making = self.whole_stage();
        let current = making.or(path.stage());
        let looked_at = self.guide.at().filter(|_| self.guide.shown && making.is_none());
        let mut steps: Vec<(Stage, State, String)> = path
            .steps
            .iter()
            .filter(|s| s.state != State::Missing)
            .map(|s| {
                let is_done = s.state == State::Done && s.tips.is_empty();
                (s.stage, s.state, if is_done { String::new() } else { s.note() })
            })
            .collect();
        // The board on the way is further than the one that is shown.
        for (stage, state, note) in steps.iter_mut().filter(|_| making.is_some()) {
            note.clear();
            *state = match making {
                Some(m) if *stage < m => State::Done,
                Some(m) if *stage == m => State::Open,
                _ => State::Ahead,
            };
        }
        let style = text(theme::SMALL, theme::TEXT).medium();
        let small = text(theme::SMALL, theme::QUIET);
        // As much as fits: all names and notes, then the note of the current step alone, then
        // only marks for the others.
        let words = |tight: u8, s: &(Stage, State, String)| {
            let is_current = Some(s.0) == current;
            let name = tight < 2 || is_current || Some(s.0) == looked_at;
            let note = tight == 0 || is_current;
            (if name { s.0.name() } else { "" }, if note { s.2.clone() } else { String::new() })
        };
        let width = |ui: &mut Ui, (name, note): &(&str, String)| {
            let gap = |w: f32| if w > 0.0 { w + 6.0 } else { 0.0 };
            26.0 + gap(ui.width(name, style)) + gap(ui.width(note, small))
        };
        let joint = 18.0;
        let ui = &mut self.ui;
        let mut total = |tight: u8| -> f32 {
            steps.iter().map(|s| width(ui, &words(tight, s)) + joint).sum::<f32>()
        };
        let tight = (0..2).find(|t| total(*t) <= rest.w).unwrap_or(2);
        let mut go = None;
        for (i, s) in steps.iter().enumerate() {
            let (stage, state, _) = s;
            let shown = words(tight, s);
            if i > 0 {
                let line = rest.cut_left(joint).inset(1.0, 0.0);
                let is_joined = steps[i - 1].1 == State::Done;
                let thick = if is_joined { 3.0 } else { 1.0 };
                let y = line.y + ((line.h - thick) / 2.0).floor();
                let color = if is_joined { theme::QUIET } else { theme::CONTROL };
                self.ui.fill(Area { y, h: thick, ..line }, thick / 2.0, color);
            }
            let own = rest.cut_left(width(&mut self.ui, &shown));
            let (name, note) = shown;
            let r = self.ui.sense(id(("stage", *stage as u8)), own);
            let lit = self.ui.glide(id(("stage lit", *stage as u8)), r.hovered as u8 as f32);
            let is_seen = Some(*stage) == looked_at;
            let back = if is_seen { theme::PRESSED } else { theme::HOVER.fade(lit) };
            self.ui.fill(own.inset(0.0, 3.0), theme::SMALL_RADIUS, back);
            let mut inner = own;
            let sign = inner.cut_left(24.0);
            let is_current = Some(*stage) == current;
            let color = match state {
                _ if is_current => self.ui.light,
                State::Open => theme::WARNING,
                State::Done => theme::QUIET,
                _ => theme::CONTROL,
            };
            self.pad(sign, *state == State::Done || is_current, color);
            let color = match state {
                _ if is_current || is_seen => theme::TEXT,
                State::Ahead => theme::FAINT.mix(theme::TEXT, lit),
                _ => theme::QUIET.mix(theme::TEXT, lit),
            };
            let used = self.ui.text(inner, Side::Left, name, TextStyle { color, ..style });
            if used > 0.0 {
                inner.cut_left(used + 6.0);
            }
            self.ui.text(inner, Side::Left, &note, small);
            if r.clicked {
                go = Some(*stage);
            }
        }
        if let Some(stage) = go {
            self.look_at_stage(stage);
        }
    }

    /// What comes next, one click away while the line above the foot is closed.
    pub(crate) fn next_button(&mut self, rest: &mut Area) {
        if self.guide.shown || self.is_making_whole() || self.looks_only() {
            return;
        }
        let next = match self.offers_whole() {
            true => Some(("Make the board", Command::Whole)),
            false => self.next_step().and_then(|n| App::command_for(n.act)),
        };
        let Some((label, command)) = next else { return };
        let style = text(theme::SMALL, theme::TEXT).semibold();
        let w = self.ui.width(label, style) + 24.0;
        if rest.w < w + 12.0 {
            return;
        }
        rest.cut_left(12.0);
        if self.ui.side_button("next on the way", rest.cut_left(w).inset(0.0, 3.0), label) {
            self.do_next(command);
        }
    }

    /// Runs what the way asks for, on the half of the project that it is for.
    fn do_next(&mut self, command: Command) {
        if !command.fits(self.doc.as_ref()) {
            self.run(Command::Switch);
        }
        self.run(command);
    }

    /// A pad of a board: a ring around its hole, or only its outline.
    pub(crate) fn pad(&mut self, area: Area, is_full: bool, color: Color) {
        let ring = |size: f32| {
            let (x, y) = (area.x + (area.w - size) / 2.0, area.y + (area.h - size) / 2.0);
            Area::new(x, y, size, size)
        };
        if is_full {
            self.ui.fill(ring(14.0), 7.0, color);
            self.ui.fill(ring(5.0), 2.5, theme::PANEL);
        } else {
            self.ui.frame(ring(12.0), 6.0, Color::CLEAR, color);
        }
    }

    /// What the prompt says now.
    fn pieces(&self) -> Vec<Piece> {
        if let Some(now) = self.whole_progress() {
            let mut all = vec![
                Piece::Head { title: now.time, note: String::new() },
                Piece::Title(now.title.to_owned()),
                Piece::Says(now.says),
                Piece::Buttons(vec![(now.button.to_owned(), Click::Stop)]),
            ];
            all.extend(now.part.map(|(done, total)| Piece::Progress(done, total)));
            return all;
        }
        let Some(path) = self.guide.path() else { return Vec::new() };
        let learn = |id: &'static str| ("Why?".to_owned(), Click::Read(id));
        if let Some(run) = self.guide.run.as_ref().filter(|_| self.guide.stage.is_none()) {
            return self.course_pieces(run);
        }
        let nowhere = || Piece::Head { title: String::new(), note: String::new() };
        if let Some(facts) = self.finished_whole().filter(|_| self.guide.stage.is_none()) {
            let undo = self.keys_for(Command::Undo);
            let says = format!(
                "{facts}. All is connected, and the check found no mistake. {undo} takes it back."
            );
            return vec![
                nowhere(),
                Piece::Title("Your board is ready to make".to_owned()),
                Piece::Says(says),
                Piece::Buttons(vec![
                    ("Make the files".to_owned(), Click::Run(Command::Make)),
                    ("See it in 3D".to_owned(), Click::Run(Command::Space)),
                    ("Smaller or cheaper".to_owned(), Click::Run(Command::Compare)),
                ]),
            ];
        }
        if self.guide.stage.is_none() && self.offers_whole() {
            let says = "Places all parts, lays the tracks and checks everything. Parts without a \
                        footprint get the usual one.";
            return vec![
                nowhere(),
                Piece::Title("Make the board of this schematic".to_owned()),
                Piece::Says(says.to_owned()),
                Piece::Buttons(vec![
                    ("Make the board".to_owned(), Click::Run(Command::Whole)),
                    ("Step by step".to_owned(), Click::Steps),
                ]),
            ];
        }
        let Some(stage) = self.guide.at() else {
            return vec![
                Piece::Head { title: String::new(), note: String::new() },
                Piece::Title("Your board is ready to order".to_owned()),
                Piece::Says("Send the folder with the files to a manufacturer.".to_owned()),
                Piece::Buttons(vec![learn(Stage::Make.lesson())]),
            ];
        };
        let step = path.step(stage);
        let mut all = vec![Piece::Head { title: String::new(), note: String::new() }];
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
        let own = run.tasks(self.guide.path());
        let total = if run.done.is_empty() { 0 } else { own.len() };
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
                Piece::Buttons(vec![
                    ("Finish the course".to_owned(), Click::EndCourse),
                    ("See it in 3D".to_owned(), Click::Run(Command::Space)),
                ]),
            ];
        };
        let i = own.iter().filter(|o| **o < i).count();
        let mut all = vec![
            head(format!("step {} of {total}", i + 1)),
            Piece::Progress(i, total),
            Piece::Title(task.title.clone()),
            Piece::Says(self.names().with_keys(&task.says)),
        ];
        let act = run.act();
        let label = match act {
            Do::Place(name) | Do::Power(name) => &format!("Find {name}"),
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
            let own = [(label.to_owned(), Click::Act)];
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

    /// The prompt for so much width.
    fn laid_out(&mut self, w: f32) -> Prompt {
        let mut out = Prompt::default();
        let mut says = String::new();
        let mut buttons = Vec::new();
        for piece in self.pieces() {
            match piece {
                Piece::Head { title, note } => {
                    let gap = if note.is_empty() || title.is_empty() { "" } else { ", " };
                    out.head = format!("{title}{gap}{note}");
                }
                Piece::Progress(done, total) => out.progress = Some((done, total)),
                Piece::Title(t) => out.title = t,
                Piece::Part(t) => out.part = Some(t),
                Piece::Says(t) => says = t,
                Piece::Buttons(all) => buttons = all,
                Piece::Rows(rows, chosen) => (out.rows, out.chosen) = (rows, chosen),
            }
        }
        if out.rows.len() > 1 {
            let n = out.chosen.map_or(1, |i| i + 1);
            let label = format!("{n} of {}", out.rows.len());
            buttons.push((label, Click::List));
        }
        for (i, (label, does)) in buttons.into_iter().enumerate() {
            let keys = match does {
                Click::Run(c) | Click::Settle(_, c) if i == 0 => self.keys_for(c),
                _ => "",
            };
            let room = match keys {
                "" => 0.0,
                keys => self.ui.width(keys, text(theme::SMALL, theme::INK)) + 10.0,
            };
            let own = self.ui.width(&label, text(theme::BODY, theme::TEXT).semibold());
            let own = own + room + if does == Click::List { 60.0 } else { 26.0 };
            out.wide += own + 8.0;
            out.buttons.push((label, does, keys, own, room));
        }
        // Room for the sign that closes it.
        let left = w - 2.0 * theme::PADDING - 30.0;
        out.below = left - out.wide < LEAST;
        // Longer lines are hard to follow.
        let room = if out.below { left } else { left - out.wide - 16.0 }.min(720.0);
        out.says = self.ui.wrapped(&says, room, 5, says_style());
        out
    }

    /// Finds out how high the prompt is, before the window is divided.
    pub(crate) fn measure_prompt(&mut self, window: Area) {
        if self.panels && self.guide.is_open() {
            let w = self.rooms(window).prompt.w;
            if w > 0.0 {
                self.guide.height = self.laid_out(w).height();
            }
        }
    }

    /// The line that says what to do next.
    pub(crate) fn prompt(&mut self, rooms: Rooms) {
        let area = rooms.prompt;
        if !self.guide.is_open() || area.w <= 0.0 {
            return;
        }
        let all = self.laid_out(area.w);
        self.dock(area);
        if let Some((done, total)) = all.progress {
            let part = done as f32 / total.max(1) as f32;
            let part = self.ui.glide(id("course progress"), part);
            self.ui.fill(Area { h: 2.0, w: area.w * part, ..area }, 0.0, self.ui.light);
        }
        let mut rest = area.inset(theme::PADDING, PAD);
        let mut click = None;
        let close = rest.cut_right(24.0);
        let close = Area::new(close.x, close.y, 28.0, 28.0);
        if self.ui.icon_button("close guide", close, Icon::Close, false) {
            click = Some(Click::Close);
        }
        rest.cut_right(6.0);
        let mut row = if all.below {
            rest.cut_bottom(theme::BUTTON)
        } else {
            let own = rest.cut_right(all.wide);
            Area { y: own.y + (own.h - theme::BUTTON) / 2.0, h: theme::BUTTON, ..own }
        };
        let mut line = rest.cut_top(STEP);
        let style = text(theme::BODY, theme::TEXT).semibold();
        let used = self.ui.text(line, Side::Left, &all.title, style);
        line.cut_left(used + 14.0);
        self.ui.text(line, Side::Left, &all.head, text(theme::SMALL, theme::FAINT));
        for says in &all.says {
            self.ui.text(rest.cut_top(STEP), Side::Left, says, says_style());
        }
        if let Some(part) = &all.part {
            let mut line = rest.cut_top(STEP);
            self.pad(line.cut_left(14.0), false, theme::WARNING);
            line.cut_left(8.0);
            self.ui.text(line, Side::Left, part, text(theme::BODY, theme::TEXT));
        }
        for (i, (label, does, keys, w, room)) in all.buttons.iter().enumerate() {
            let place = row.cut_left(*w);
            row.cut_left(8.0);
            let is_aside =
                matches!(does, Click::Read(_) | Click::Course | Click::List | Click::Stop);
            let is_main = i == 0 && !is_aside;
            let clicked = if is_main {
                let clicked = self.ui.main_button_wide(label, place, *room);
                let small = text(theme::SMALL, theme::INK.fade(0.75));
                self.ui.text(place.inset(12.0, 0.0), Side::Right, keys, small);
                clicked
            } else if *does == Click::List {
                let clicked = self.tip_steps(place, label, &all, &mut click);
                if self.guide.list {
                    click = click.or(self.tip_list(&all, place, rooms));
                }
                clicked
            } else {
                self.ui.side_button(&format!("guide {label}"), place, label)
            };
            if clicked {
                click = Some(*does);
            }
        }
        match click {
            None => {}
            Some(Click::Close) => self.guide.shown = false,
            Some(Click::List) => self.guide.list = !self.guide.list,
            Some(Click::Run(c)) => self.do_next(c),
            Some(Click::Show(i)) => self.show_tip(i),
            Some(Click::Fix(i)) => self.fix_tip(i),
            Some(Click::Settle(i, c)) => self.settle_tip(i, c),
            Some(Click::Read(l)) => self.read(l),
            Some(Click::Act) => self.do_task(),
            Some(Click::Course) => self.guide.stage = None,
            Some(Click::EndCourse) => self.end_course(),
            Some(Click::Steps) => self.guide.stage = self.guide.at(),
            Some(Click::Stop) => self.stop_whole(),
        }
    }

    /// Goes to the tip before or after, and tells which one is seen.
    fn tip_steps(
        &mut self,
        area: Area,
        label: &str,
        all: &Prompt,
        out: &mut Option<Click>,
    ) -> bool {
        let last = all.rows.len() - 1;
        let at = all.chosen.unwrap_or(0);
        let mut middle = area;
        let (before, after) = (middle.cut_left(22.0), middle.cut_right(22.0));
        if self.ui.icon_button("tip before", before, Icon::Before, false) {
            *out = Some(Click::Show(if at == 0 { last } else { at - 1 }));
        }
        if self.ui.icon_button("tip after", after, Icon::After, false) {
            *out = Some(Click::Show(if at == last { 0 } else { at + 1 }));
        }
        self.ui.button("tip list", middle, label, self.guide.list)
    }

    /// All tips of the step, above the prompt.
    fn tip_list(&mut self, all: &Prompt, under: Area, rooms: Rooms) -> Option<Click> {
        let h = (all.rows.len() as f32).min(ROWS) * theme::ROW + 8.0;
        let w = 380.0f32.min(rooms.design.w - 8.0);
        let x = (under.right() - w).max(rooms.design.x + 4.0);
        let area = Area::new(x, rooms.design.bottom() - h - 4.0, w, h);
        self.ui.panel(area);
        let list = area.inset(4.0, 4.0);
        let mut click = None;
        self.ui.scrolled("tips", list, |ui, at| {
            for (i, (level, title)) in all.rows.iter().enumerate() {
                let y = at.y + i as f32 * theme::ROW;
                let row = Area::new(at.x, y, at.w - 6.0, theme::ROW);
                if row.bottom() < list.y || row.y > list.bottom() {
                    continue;
                }
                let r = ui.sense(id(("tip", i)), row);
                if all.chosen == Some(i) {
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
            all.rows.len() as f32 * theme::ROW
        });
        click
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
        let act = task.filter(|r| r.task().is_some()).map(Run::act);
        // The one wire that is asked for says more than all pins that are open.
        if let Some(gap) = task.and_then(|r| r.ask.as_ref()?.gap)
            && sheet == Some(gap.sheet)
        {
            return self.show_gap(gap);
        }
        if let Some((on, at)) = task.and_then(|r| r.ask.as_ref()?.pin)
            && sheet == Some(on)
        {
            return self.show_ring(at);
        }
        if !matches!(act, None | Some(Do::Next | Do::Wire)) {
            return;
        }
        let chosen = self.guide.tip().filter(|_| act != Some(&Do::Wire));
        let tips = path.step(stage).tips.iter().enumerate();
        let here = tips.filter(|(_, t)| t.sheet == sheet);
        let marks = self.marks_of(here.map(|(i, t)| (t, chosen == Some(i))));
        self.mark(marks);
    }

    fn show_ring(&mut self, p: Pt) {
        let k = self.ui.scale as f64;
        let [x, y] = self.camera.to_screen([p.x as f64, p.y as f64]).map(|v| (v / k) as f32);
        let color = self.ui.light;
        self.ui.frame(Area::new(x - 8.0, y - 8.0, 16.0, 16.0), 8.0, color.fade(0.15), color);
    }

    /// Shows from where to where a wire goes: two rings, and dots that run from one to the other.
    fn show_gap(&mut self, gap: Gap) {
        let known = self.guide.run.as_ref().and_then(|r| r.gap_way.clone());
        let way = known.unwrap_or_else(|| self.way_across(gap));
        if let Some(run) = &mut self.guide.run {
            run.gap_way = Some(way.clone());
        }
        let k = self.ui.scale as f64;
        let on = |p: &Pt| {
            let at = self.camera.to_screen([p.x as f64, p.y as f64]);
            at.map(|v| (v / k) as f32)
        };
        let way: Vec<[f32; 2]> = way.iter().map(on).collect();
        let color = self.ui.light;
        self.show_ring(gap.from);
        self.show_ring(gap.to);
        flow(&mut self.ui, &way, color, self.now);
        self.ui.moving = true;
    }

    /// The way that a wire takes there if one clicks on its two ends.
    fn way_across(&self, gap: Gap) -> Vec<Pt> {
        let Some(doc) = &self.doc else { return Vec::new() };
        let (Some(pages), Some(others)) = (&doc.pages, doc.others()) else { return Vec::new() };
        let at = |p| spots::find(pages, p, 1.0).unwrap_or(Spot::free(p));
        let wish = Wish { level: true, flip: false, back: pt(0, 0) };
        let mut way = vec![gap.from];
        way.extend(way_past(at(gap.from), at(gap.to), wish, &others));
        way
    }

    /// Where a place on the design is in the window now.
    pub(crate) fn shown_at(&self, p: Pt) -> [f32; 2] {
        let k = self.ui.scale as f64;
        self.camera.to_screen([p.x as f64, p.y as f64]).map(|v| (v / k) as f32)
    }

    /// Where the marks of tips are now, each with whether it is chosen.
    pub(crate) fn marks_of<'a>(&self, tips: impl Iterator<Item = (&'a Tip, bool)>) -> Marks {
        let on = |p: Pt| self.shown_at(p);
        let mut dots = Vec::new();
        let mut all = Vec::new();
        for (tip, is_chosen) in tips {
            let color = color_of(tip.level);
            if let Some(at) = tip.at {
                dots.push((on(at), color, is_chosen.then(|| tip.title.clone())));
            }
            let ghost = tip.fix.iter().flat_map(|f| &f.ghost).filter(|_| is_chosen);
            all.extend(tip.marks.iter().map(|m| (m, color)));
            all.extend(ghost.map(|m| (m, self.ui.light)));
        }
        Marks { dots, ..self.lines_of(all) }
    }

    /// Where the lines and areas of some marks are now.
    pub(crate) fn lines_of<'a>(
        &self,
        marks: impl IntoIterator<Item = (&'a ecad_guide::Mark, Color)>,
    ) -> Marks {
        let on = |p: Pt| self.shown_at(p);
        let mut lines: Vec<(Vec<[f32; 2]>, Color)> = Vec::new();
        for (mark, color) in marks {
            let mut all: Vec<[f32; 2]> = points(&mark.shape).into_iter().map(on).collect();
            match mark.shape {
                Shape::Point(_) => continue,
                Shape::Line(_) => {}
                Shape::Area(_) => all.extend(all.first().copied()),
            }
            lines.push((all, color));
        }
        Marks { dots: Vec::new(), lines }
    }

    pub(crate) fn mark(&mut self, Marks { dots, lines }: Marks) {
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
