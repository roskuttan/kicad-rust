//! What the project still needs, kept up to date in the background, and the ways to get there.

use crate::app::{App, Command, Request};
use crate::document::{Document, Goal, Target};
use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_geom::{Pt, Rect};
use ecad_guide::{
    Act, Ask, Change, Course, Do, Goal as Aim, Lesson, Next, Path, Shape, Stage, State, Task, Tip,
};
use ecad_rules::Rules;
use ecad_scene::Source;
use ecad_schematic::{Design, Nets};
use ecad_shape::Places;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};

/// How long a design has to stay as it is before it is looked at again, in seconds.
const REST: f64 = 0.3;
/// What is seen around a place of its own, to each side.
const AROUND: i32 = 12_000_000;

/// The guide: what is done, what comes next, and what is being read about it.
#[derive(Default)]
pub struct Guide {
    path: Option<Path>,
    /// When to look at the design again.
    due: Option<f64>,
    asked: Option<Receiver<Found>>,
    /// The board was checked, and the path does not know of it yet.
    pub is_checked: bool,
    known: Known,
    /// The advice as it was the last time.
    advice: Advice,
    /// The card with the next thing to do is open.
    pub shown: bool,
    /// The step that the card is about. Without one it goes along with the design.
    pub(crate) stage: Option<Stage>,
    /// The tip that is looked at, by its kind and title, as others may come and go before it.
    chosen: Option<(&'static str, String)>,
    /// The lessons that were opened, the last one is seen.
    pub(crate) reading: Vec<&'static Lesson>,
    /// Height of the line that says what to do next, in points.
    pub(crate) height: f32,
    /// All that is open in the step is listed.
    pub(crate) list: bool,
    /// The course that is taken here.
    pub(crate) run: Option<Run>,
    /// A project that was just made, in which the card is open from the start.
    pub(crate) greets: Option<PathBuf>,
}

impl Guide {
    pub fn path(&self) -> Option<&Path> {
        self.path.as_ref()
    }

    /// What was worked out about the layers of the board, for advice about a track.
    pub(crate) fn advisor(&self) -> Option<Arc<Advisor>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether the design has changed since the path was worked out.
    pub fn is_behind(&self) -> bool {
        self.due.is_some() || self.asked.is_some()
    }

    /// Opens the card on what comes next.
    pub(crate) fn show_next(&mut self) {
        (self.shown, self.stage, self.chosen) = (true, None, None);
    }

    /// Whether the line with the next thing to do is there.
    pub(crate) fn is_open(&self) -> bool {
        self.shown && self.path.is_some()
    }

    pub fn run(&self) -> Option<&Run> {
        self.run.as_ref()
    }

    pub fn is_asking(&self) -> bool {
        self.asked.is_some()
    }

    pub fn lesson(&self) -> Option<&'static Lesson> {
        self.reading.last().copied()
    }

    /// The step that the card is about.
    pub(crate) fn at(&self) -> Option<Stage> {
        let of_course = || {
            let stage = self.run.as_ref()?.stage()?;
            let is_open = self.path.as_ref()?.step(stage).state == State::Open;
            is_open.then_some(stage)
        };
        self.stage.or_else(of_course).or_else(|| self.path.as_ref()?.stage())
    }

    /// The tip that the card is about, by its place in the step.
    pub(crate) fn tip(&self) -> Option<usize> {
        let step = self.path.as_ref()?.step(self.at()?);
        let same = |t: &Tip| self.chosen.as_ref().is_some_and(|c| t.key == c.0 && t.title == c.1);
        let first = (!step.tips.is_empty()).then_some(0);
        step.tips.iter().position(same).or(first)
    }

    fn take(&mut self, Found { path, done, ask, advice, .. }: Found) {
        self.advice = advice;
        if let Some(run) = &mut self.run {
            (run.done, run.ask, run.gap_way) = (done, ask, None);
        }
        // Once a step is done, the card goes on to the next one.
        if let (Some(stage), Some(old)) = (self.stage, &self.path) {
            let was = old.step(stage).state;
            if was == State::Open && path.step(stage).state == State::Done {
                (self.stage, self.chosen) = (None, None);
            }
        }
        self.path = Some(path);
    }
}

/// A course on its way.
#[derive(Clone)]
pub struct Run {
    pub course: &'static Course,
    /// For each task whether the design shows that it is done.
    pub done: Vec<bool>,
    /// What the task that is next asks for.
    pub ask: Option<Ask>,
    /// The way that a wire would take there, once it is known.
    pub(crate) gap_way: Option<Vec<Pt>>,
}

impl Run {
    /// The first task that is not done yet, and its number.
    pub fn task(&self) -> Option<(usize, &'static Task)> {
        let i = self.done.iter().position(|d| !d)?;
        Some((i, self.course.tasks.get(i)?))
    }

    /// What the button of that task starts.
    pub(crate) fn act(&self) -> &Do {
        let first = || self.task().map(|(_, t)| t.act(0));
        self.ask.as_ref().map(|a| &a.act).or_else(first).unwrap_or(&Do::Next)
    }

    /// The tasks that this path leads to.
    pub(crate) fn tasks(&self, path: Option<&Path>) -> Vec<usize> {
        let all = self.course.tasks.iter().enumerate();
        let own = all.filter(|(_, t)| path.is_none_or(|p| !Course::is_beside(t, p)));
        own.map(|(i, _)| i).collect()
    }

    /// The step of the path that the task is about, if it is one that the path leads through.
    fn stage(&self) -> Option<Stage> {
        let task = self.task()?.1;
        let mut aims = task.goals.iter().flatten().filter(|_| *self.act() == Do::Next);
        aims.find_map(|g| if let Aim::Stage(s) = g { Some(*s) } else { None })
    }
}

/// What was found out about a project, with the tasks of its course.
struct Found {
    path: Path,
    done: Vec<bool>,
    ask: Option<Ask>,
    advice: Advice,
    /// The advice is about an older state, and more is to come.
    is_early: bool,
}

/// What was worked out about the layers of the board, to be quicker the next time.
type Known = Arc<Mutex<Option<Arc<Advisor>>>>;

/// Tips that are calculated from the board.
#[derive(Clone, Default)]
struct Advice {
    places: Vec<Tip>,
    tracks: Vec<Tip>,
}

impl Advice {
    fn of(board: &Board, known: &Known) -> Advice {
        if board.footprints.is_empty() {
            return Advice::default();
        }
        let rules = Rules::load(board, &Places::new(board));
        let known = || known.lock().unwrap_or_else(PoisonError::into_inner);
        let old = known().clone();
        let new = Arc::new(match old {
            Some(old) => old.again(board, &rules),
            None => Advisor::new(board, &rules),
        });
        *known() = Some(new.clone());
        Advice { places: new.places(board), tracks: new.tracks(board) }
    }

    fn without(mut self, tip: &Tip) -> Advice {
        for tips in [&mut self.places, &mut self.tracks] {
            tips.retain(|t| (t.key, &t.title) != (tip.key, &tip.title));
        }
        self
    }
}

/// Where the advice comes from.
enum From {
    Anew(Known),
    /// As it was, because working it out can take a while.
    Kept(Advice),
}

/// What a check of the board has found: a tip for each kind, and in how many places.
pub(crate) type Checked = (Vec<Tip>, usize);

/// A project as it was at one moment.
struct Snapshot {
    schematic: Option<(Design, Arc<Nets>)>,
    board: Option<Arc<Board>>,
    course: Option<&'static Course>,
    /// The files of this board are there.
    made: bool,
    known: Known,
    /// The advice of the last time.
    advice: Advice,
    checked: Option<Checked>,
}

impl Snapshot {
    fn look(&self, advice: From) -> Found {
        let schematic = self.schematic.as_ref().map(|(d, n)| (d, &**n));
        look(schematic, self.board.as_deref(), self.course, self.made, self.checked.clone(), advice)
    }
}

fn look(
    schematic: Option<(&Design, &Nets)>,
    board: Option<&Board>,
    course: Option<&Course>,
    made: bool,
    checked: Option<Checked>,
    advice: From,
) -> Found {
    let is_early = matches!(advice, From::Kept(_));
    let advice = match advice {
        From::Kept(advice) => advice,
        From::Anew(known) => board.map_or(Advice::default(), |b| Advice::of(b, &known)),
    };
    let path = Path::of(schematic, board);
    let path = match checked {
        Some((tips, places)) => path.checked(tips, places),
        // That comes as soon as the board is seen.
        None => path,
    };
    let path = path.advised(Stage::Placement, advice.places.clone());
    let path = path.advised(Stage::Tracks, advice.tracks.clone());
    let path = if made { path.made() } else { path };
    let done = course.map_or(Vec::new(), |c| c.done(schematic, &path));
    let ask = course.zip(schematic).and_then(|(c, (design, nets))| c.ask(design, nets, &path));
    Found { path, done, ask, advice, is_early }
}

impl App {
    /// The design is another now, so what is known about it may be wrong.
    pub(crate) fn unsettle(&mut self) {
        // What is still being worked out is about an older state.
        self.guide.asked = None;
        self.guide.due = Some(self.now + REST);
    }

    /// Lets go of everything that was about another project.
    pub(crate) fn forget_path(&mut self, new: &std::path::Path) {
        self.guide.run = self.course_of(new);
        let g = &mut self.guide;
        (g.path, g.stage, g.chosen) = (None, None, None);
        g.advice = Advice::default();
        g.shown = g.greets.take().is_some_and(|p| p == new) || g.run.is_some();
        self.unsettle();
        self.guide.due = Some(self.now);
    }

    /// Works out the path in the background, once the design has come to rest.
    pub(crate) fn follow_path(&mut self) {
        if let Some(asked) = &self.guide.asked {
            match asked.try_recv() {
                Ok(found) => {
                    if !found.is_early {
                        self.guide.asked = None;
                    }
                    self.guide.take(found);
                }
                Err(TryRecvError::Disconnected) => self.guide.asked = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let is_time = self.guide.due.is_some_and(|due| due <= self.now);
        // The advice still holds after a check, so only the rest is worked out again.
        let is_idle = self.guide.due.is_none() && self.guide.asked.is_none();
        let is_checked = is_idle && self.guide.is_checked;
        if !(is_time || is_checked) || self.loading_other.is_some() || self.doc.is_none() {
            return;
        }
        (self.guide.due, self.guide.is_checked) = (None, false);
        let schematic = self.halves().find_map(|d| d.pages.as_ref());
        let board = self.halves().find(|d| !d.is_schematic());
        let now = Snapshot {
            schematic: schematic.map(|p| (p.design.clone(), p.nets.clone())),
            board: board.map(|d| d.board.clone()),
            course: self.guide.run.as_ref().map(|r| r.course),
            made: self.has_made_files(),
            known: self.guide.known.clone(),
            advice: self.guide.advice.clone(),
            checked: self.mistakes(),
        };
        let (send, asked) = channel();
        let wake = self.wake.clone();
        let pool = self.compute.pool.clone();
        std::thread::spawn(move || {
            // Advice can take seconds on large boards, the rest is quick.
            let early = now.look(From::Kept(now.advice.clone()));
            if send.send(early).is_err() {
                return;
            }
            wake();
            if is_checked {
                return;
            }
            let whole = pool.install(|| now.look(From::Anew(now.known.clone())));
            if send.send(whole).is_ok() {
                wake();
            }
        });
        self.guide.asked = Some(asked);
    }

    /// Seconds until the design is looked at again.
    pub(crate) fn time_to_follow(&self) -> Option<f64> {
        let due = self.guide.due.filter(|_| self.loading_other.is_none() && self.doc.is_some())?;
        Some((due - self.now).max(0.0))
    }

    /// Works out the path at once, if it is not the one of the design as it is.
    fn catch_up(&mut self) {
        if !self.guide.is_behind() {
            return;
        }
        // Only its own tips are worth waiting for the advice. The rest gets it later.
        if matches!(self.guide.at(), Some(Stage::Placement | Stage::Tracks)) {
            self.look_now(From::Anew(self.guide.known.clone()));
        } else {
            self.look_now(From::Kept(self.guide.advice.clone()));
        }
    }

    fn look_now(&mut self, advice: From) {
        let is_early = matches!(advice, From::Kept(_));
        (self.guide.due, self.guide.asked) = (is_early.then_some(self.now), None);
        let new = {
            let schematic = self.halves().find_map(|d| d.pages.as_ref());
            let board = self.halves().find(|d| !d.is_schematic());
            let schematic = schematic.map(|p| (&p.design, &*p.nets));
            let board = board.map(|d| &*d.board);
            let course = self.guide.run.as_ref().map(|r| r.course);
            let (made, checked) = (self.has_made_files(), self.mistakes());
            self.compute.pool.install(|| look(schematic, board, course, made, checked, advice))
        };
        self.guide.take(new);
    }

    /// Opens the card, or closes it.
    pub(crate) fn guide_or_not(&mut self) {
        self.guide.shown = !self.guide.shown;
        self.scripts.hide();
        (self.guide.stage, self.guide.chosen) = (None, None);
    }

    /// Opens the card on one step, and goes to the half of the project that it is about.
    pub fn look_at_stage(&mut self, stage: Stage) {
        if self.guide.shown && self.guide.stage == Some(stage) {
            self.guide.shown = false;
            return;
        }
        (self.guide.shown, self.guide.stage, self.guide.chosen) = (true, Some(stage), None);
        self.scripts.hide();
        match stage {
            Stage::Schematic => self.go_to_half(true),
            Stage::Placement | Stage::Tracks | Stage::Check => self.go_to_half(false),
            Stage::Parts | Stage::Make => {}
        }
    }

    fn go_to_half(&mut self, schematic: bool) {
        if self.on_schematic() != schematic && self.other.is_some() {
            self.select(Vec::new());
            self.run(Command::Switch);
        }
    }

    /// The tip of the open step at this place in its list.
    pub(crate) fn tip_at(&self, i: usize) -> Option<&Tip> {
        self.guide.path()?.step(self.guide.at()?).tips.get(i)
    }

    /// Selects what a tip is about, and brings it into view.
    pub fn show_tip(&mut self, i: usize) {
        let Some(tip) = self.tip_at(i).cloned() else { return };
        // A course goes along with the design by itself.
        if self.guide.run.is_none() {
            self.guide.stage = self.guide.at();
        }
        self.guide.chosen = Some((tip.key, tip.title.clone()));
        self.go_to_tip(&tip);
    }

    /// Goes to the place that a tip is about.
    fn go_to_tip(&mut self, tip: &Tip) {
        if tip.nodes.is_empty() && tip.at.is_none() && tip.marks.is_empty() {
            return;
        }
        self.go_to_half(tip.sheet.is_some());
        // Its marks are on the flat board.
        self.leave_space();
        let Some(doc) = &self.doc else { return };
        if doc.is_schematic() != tip.sheet.is_some() {
            return;
        }
        let goals = match tip.sheet {
            Some(sheet) => {
                let there = |n: &_| Goal::There(sheet, Source::Node(*n));
                tip.nodes.iter().map(there).collect()
            }
            None => doc.targets_of(&tip.nodes).into_iter().map(Goal::Here).collect(),
        };
        self.go_to_all(goals);
        let places = tip.at.into_iter().chain(tip.marks.iter().flat_map(|m| points(&m.shape)));
        let area = Rect::of(places);
        if !area.is_empty() && !self.sees(area.grown(AROUND / 8)) {
            let closest = 24.0 * self.ui.scale as f64 / 1e6;
            self.camera.fly(area.grown(AROUND), self.insets(), closest);
        }
    }

    /// Makes the change that settles a tip.
    pub fn fix_tip(&mut self, i: usize) {
        self.show_tip(i);
        // Never fix what is not so any more.
        self.catch_up();
        let Some(tip) = self.guide.tip().and_then(|i| self.tip_at(i)).cloned() else { return };
        let same = self.guide.chosen.as_ref().is_some_and(|c| c.0 == tip.key && c.1 == tip.title);
        let Some(fix) = tip.fix.clone().filter(|_| same) else { return };
        match fix.change {
            Change::Board(f) if !self.on_schematic() => {
                self.change(&fix.label, |e| f(e).map(|()| None));
            }
            Change::Page(page, f) => {
                let shown = self.doc.as_ref().and_then(|d| d.pages.as_ref());
                if shown.is_some_and(|p| p.design.sheets[p.sheet].page == page) {
                    self.change_page(&fix.label, |e| f(e).map(|()| None));
                }
            }
            Change::Board(_) => {}
        }
        self.guide.chosen = None;
        // The rest of the advice still holds, and is looked at again in the background.
        let advice = self.guide.advice.clone().without(&tip);
        self.look_now(From::Kept(advice));
        // On to the next one like it.
        let next = self.tip_at(i).map(|t| (t.key, t.title.clone()));
        self.guide.chosen = next;
    }

    /// Selects what a tip is about, and starts a command with it.
    pub(crate) fn settle_tip(&mut self, i: usize, command: Command) {
        self.show_tip(i);
        self.take_or_keep(command);
    }

    /// Runs a command, but a tool that is in use already stays, where its key would put it away.
    fn take_or_keep(&mut self, command: Command) {
        let used = self.drawing.as_ref().filter(|d| !d.once).map(|d| d.tool);
        if used.is_none() || command.tool() != used {
            self.run(command);
        }
    }

    /// Leaves the course for good. What was drawn stays.
    pub(crate) fn end_course(&mut self) {
        let path = self.doc.as_ref().map(|d| d.path.with_extension("kicad_sch"));
        self.kept.courses.retain(|c| Some(&c.0) != path.as_ref());
        self.requests.push(Request::Keep);
        (self.guide.run, self.guide.stage) = (None, None);
    }

    /// Starts what a task of a course is about.
    /// Presses the button of the task that is next.
    pub fn do_task(&mut self) {
        if let Some(act) = self.guide.run().map(|r| r.act().clone()) {
            self.act(&act);
        }
    }

    fn act(&mut self, act: &Do) {
        let on_page = matches!(act, Do::Place(_) | Do::Power(_) | Do::Wire | Do::Value);
        if on_page || matches!(act, Do::Footprint) {
            self.go_to_half(true);
        }
        // A part that lacks something is found by itself.
        let lacking = |app: &App, stage, key| {
            let tips = &app.guide.path()?.step(stage).tips;
            tips.iter().find(|t| t.key == key).cloned()
        };
        match act {
            Do::Place(name) | Do::Power(name) => {
                self.choose_named(matches!(act, Do::Power(_)), name);
                self.choose_only_one();
            }
            Do::Wire => self.take_or_keep(Command::Wire),
            Do::Value => {
                if let Some(tip) = lacking(self, Stage::Schematic, "no-value") {
                    self.go_to_tip(&tip);
                }
                self.run(Command::Value);
            }
            Do::Footprint => {
                if let Some(tip) = lacking(self, Stage::Parts, "no-footprint") {
                    self.go_to_tip(&tip);
                }
                self.run(Command::Footprint);
            }
            Do::Update => self.run(Command::Update),
            Do::Outline | Do::Zone => {
                self.go_to_half(false);
                let is_edge = *act == Do::Outline;
                self.take_or_keep(if is_edge { Command::Outline } else { Command::Zone });
            }
            Do::Next => {}
        }
    }

    /// Opens a lesson on top of the one that is read.
    pub fn read(&mut self, id: &str) {
        let Some(lesson) = ecad_guide::lesson(id) else { return };
        if self.guide.lesson().is_none_or(|l| l.id != lesson.id) {
            self.guide.reading.push(lesson);
            self.ui.reveal("lesson", 0.0, 0.0, 0.0);
        }
    }

    /// Closes the lessons. Gives `false` if there was none.
    pub(crate) fn stop_reading(&mut self) -> bool {
        !std::mem::take(&mut self.guide.reading).is_empty()
    }

    /// What the path says comes next.
    pub fn next_step(&self) -> Option<Next> {
        self.guide.path()?.next()
    }

    /// The command that does what comes next.
    pub(crate) fn command_for(act: Act) -> Option<(&'static str, Command)> {
        Some(match act {
            Act::PlacePart => ("Place a part", Command::Part),
            Act::UpdateBoard => ("Update the board", Command::Update),
            Act::RouteAll => ("Route all", Command::Route),
            Act::Make => ("Make the files", Command::Make),
            Act::PlaceAll => ("Place all parts", Command::Arrange),
            Act::Check => ("Check the board", Command::Check),
            Act::Tip(_) => return None,
        })
    }
}

pub(crate) fn points(shape: &Shape) -> Vec<Pt> {
    match shape {
        Shape::Point(p) => vec![*p],
        Shape::Line(all) | Shape::Area(all) => all.clone(),
    }
}

impl Document {
    /// What these nodes of a board are selected as.
    pub(crate) fn targets_of(&self, nodes: &[ecad_sexpr::NodeId]) -> Vec<Target> {
        let parts = (0u32..).zip(&self.board.footprints);
        let part = |n: &_| parts.clone().find(|(_, f)| f.node == *n).map(|(i, _)| Target::Part(i));
        let item = |n: &_| {
            let own = |i: &u32| self.node(Target::Item(*i)) == *n;
            (0..self.scene.items.len() as u32).find(own).map(Target::Item)
        };
        nodes.iter().filter_map(|n| part(n).or_else(|| item(n))).collect()
    }
}
