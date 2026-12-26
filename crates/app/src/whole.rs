//! A finished board from the schematic in one go: numbers and footprints for parts that have none,
//! places for all parts, ground, tracks and a check. It is the same work as `ecad make` does. Meanwhile
//! one sees the board as it is so far, and a single undo takes all of it back.

use crate::app::{App, Command};
use crate::document::Document;
use crate::layers::{chosen, count};
use crate::mini::Mini;
use crate::theme;
use crate::ui::Area;
use ecad_board::{Board, EditError};
use ecad_finish::{Built, Doubt, How, Wish, build_with, is_open};
use ecad_guide::{Stage, State};
use ecad_library::Libraries;
use ecad_outline::Kind;
use ecad_schematic::{Audience, Component};
use ecad_shape::closed::board_area;
use ecad_update::Options;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};
use std::time::Instant;

/// What the change is called.
pub(crate) const LABEL: &str = "Place and route";
/// How far curves may be off when the board's edge is worked out.
const CURVES: i32 = 10_000;

struct Running {
    /// The board as it was then.
    board: Weak<Board>,
    watch: Arc<ecad_compute::Watch>,
    since: Instant,
    again: Again,
    result: Receiver<Result<Built, String>>,
    pictures: Receiver<Option<Mini>>,
    /// How far the board is.
    picture: Option<Mini>,
    /// There are tracks already, which are worth keeping if one does not want to wait for more.
    is_worth: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.watch.stop();
    }
}

/// What a board was made of, to make it again another way.
#[derive(Clone)]
pub(crate) struct Again {
    board: Arc<Board>,
    options: Options,
    libraries: Arc<Libraries>,
}

/// What came of it.
pub(crate) struct Outcome {
    /// Said until the board changes.
    pub version: usize,
    pub facts: String,
    pub is_ready: bool,
}

#[derive(Default)]
pub(crate) struct Whole {
    /// The board is to be finished, once it is clear what the schematic changes on it.
    pub wanted: bool,
    /// Its parts are to be placed, and nothing else.
    pub only_places: bool,
    /// So it is as soon as the parts have their footprints.
    waits: bool,
    /// So it is once a footprint was chosen for a part that has no usual one. So many had none.
    asks: Option<usize>,
    running: Option<Running>,
    pub outcome: Option<Outcome>,
    /// The versions of the board that we made, up to the present one, and what each was made of.
    made: Vec<(usize, Again)>,
}

impl Whole {
    /// What the board of this version was made of, if we made it.
    pub(crate) fn again(&self, version: usize) -> Option<&Again> {
        self.made.last().filter(|m| m.0 == version).map(|m| &m.1)
    }
}

/// What is said while it works.
pub(crate) struct Progress {
    pub title: &'static str,
    pub says: String,
    pub part: Option<(usize, usize)>,
    pub time: String,
    pub button: &'static str,
}

fn lacks_footprint(c: &Component) -> bool {
    c.footprint.is_empty() && !c.dnp
}

pub(crate) fn facts(board: &Board, layers: Option<&str>, unit: crate::facts::Unit) -> String {
    let (w, h) = board_area(board, CURVES).area.bounds().size();
    // Nobody needs to know a board's size to the nanometre.
    let tidy = |nm: i64| ((nm + 50_000) / 100_000 * 100_000) as i32;
    let copper = board.layers.iter().filter(|l| l.layer.is_copper()).count();
    let layers = layers.map_or(format!("{copper} copper layers"), str::to_owned);
    let size = match ecad_outline::find(board).and_then(|f| f.form).map(|f| f.kind()) {
        Some(Kind::Circle) => format!("Round, {}", unit.length(f64::from(tidy(w)))),
        Some(Kind::Ring) => format!("A ring of {}", unit.length(f64::from(tidy(w)))),
        Some(Kind::Ell) => format!("An L of {}", unit.size_of(tidy(w), tidy(h))),
        _ => unit.size_of(tidy(w), tidy(h)),
    };
    format!("{size}, {layers}")
}

impl App {
    /// Makes the board, or goes on with one that has parts already: these stay, and new ones get a
    /// place.
    pub(crate) fn make_whole(&mut self) {
        self.whole.only_places = false;
        self.prepare();
    }

    /// Places all parts of the board, or those that are selected. If there are none on it yet, they
    /// come from the schematic first.
    pub(crate) fn place_from_anywhere(&mut self) {
        if self.on_schematic()
            && let Some(loading) = &mut self.loading_other
        {
            loading.then = Some(Command::Arrange);
            return;
        }
        let board = self.halves().find(|d| !d.is_schematic());
        let is_empty = board.is_none_or(|d| d.board.footprints.is_empty());
        if is_empty && self.halves().any(Document::is_schematic) {
            self.whole.only_places = true;
            return self.prepare();
        }
        if self.on_schematic() {
            self.select(Vec::new());
            self.switch();
        }
        self.place_all();
    }

    /// Gives all parts what they need for the board, and goes on with what is wanted of it.
    fn prepare(&mut self) {
        if self.refuses() || self.whole.running.is_some() {
            return;
        }
        if let Some(loading) = &mut self.loading_other {
            let places = self.whole.only_places;
            loading.then = Some(if places { Command::Arrange } else { Command::Whole });
            return;
        }
        let Some(pages) = self.halves().find_map(|d| d.pages.as_ref()) else {
            return self.tell("There is no schematic next to this board".to_owned(), false);
        };
        let parts = pages.design.components(&pages.nets, Audience::Board);
        if parts.is_empty() {
            let keys = self.keys_for(Command::Part);
            return self.tell(format!("There are no parts yet. {keys} places one"), false);
        }
        let lacks_number = parts.iter().any(|c| c.reference.ends_with('?'));
        let lacks_footprint = parts.iter().any(lacks_footprint);
        if (lacks_number || lacks_footprint) && !self.on_schematic() {
            self.select(Vec::new());
            self.switch();
        }
        if lacks_number {
            self.number_new_parts();
        }
        if lacks_footprint {
            self.whole.waits = true;
            return self.usual_footprints();
        }
        self.go_on_with_whole();
    }

    /// Once all parts have what can be given to them.
    pub(crate) fn go_on_with_whole(&mut self) {
        self.whole.waits = false;
        if self.ask_for_footprint() {
            return;
        }
        self.review_whole();
    }

    /// Begins, unless something on the board is worth a look first.
    pub(crate) fn review_whole(&mut self) {
        self.whole.wanted = true;
        self.review_update();
        self.whole.wanted &= self.review.is_some();
    }

    /// Lets one choose a footprint for the first part that has none.
    fn ask_for_footprint(&mut self) -> bool {
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return false };
        let parts = pages.design.components(&pages.nets, Audience::Board);
        let mut open = parts.iter().filter(|c| lacks_footprint(c));
        let Some(first) = open.next() else { return false };
        let goal = pages.part_goal(&pages.design.parts[first.part]);
        self.whole.asks = Some(1 + open.count());
        self.go_to(goal);
        self.choose_footprint();
        true
    }

    /// Goes on once that is done. Without a choice the review tells what the board will lack.
    fn hear_footprint(&mut self) {
        let Some(before) = self.whole.asks.filter(|_| self.chooser.is_none()) else { return };
        self.whole.asks = None;
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let parts = pages.design.components(&pages.nets, Audience::Board);
        match parts.iter().filter(|c| lacks_footprint(c)).count() < before {
            true => self.prepare(),
            false => self.review_whole(),
        }
    }

    /// The usual footprints are there now.
    pub(crate) fn footprints_are_given(&mut self) {
        if self.whole.waits {
            self.go_on_with_whole();
        }
    }

    /// Whether a board is on its way.
    pub fn is_making_whole(&self) -> bool {
        self.whole.waits || self.whole.running.is_some()
    }

    /// Says so if one is about to change the board that is being made.
    pub(crate) fn whole_is_in_the_way(&mut self) -> bool {
        let is_busy = self.whole.running.is_some();
        if is_busy {
            self.tell("The board is being made. Stop that first to change it".to_owned(), false);
        }
        is_busy
    }

    /// Begins with the work itself, in the background.
    pub(crate) fn begin_whole(&mut self, options: Options, libraries: Libraries) {
        let Some(board) = self.halves().find(|d| !d.is_schematic()).map(|d| d.board.clone()) else {
            return;
        };
        let wish = chosen(&board);
        self.make(Again { board, options, libraries: Arc::new(libraries) }, wish);
    }

    /// Makes the board again with another number of layers. One undo brings the last one back.
    pub(crate) fn make_again(&mut self, mut again: Again, layers: &ecad_stackup::Choice) {
        if count(&again.board) > 2 {
            again.board = Arc::new(ecad_stackup::with_layers(&again.board, layers));
        }
        self.make(again, Some(layers.layers()));
    }

    /// Makes the board again in another shape. One undo brings the last one back.
    pub(crate) fn make_in_shape(
        &mut self,
        mut again: Again,
        edge: impl FnOnce(&mut Board) -> Result<(), EditError>,
        layers: Option<usize>,
    ) -> Result<(), EditError> {
        let mut board = Board::clone(&again.board);
        edge(&mut board)?;
        again.board = Arc::new(board);
        self.make(again, layers);
        Ok(())
    }

    fn make(&mut self, again: Again, layers: Option<usize>) {
        let made = std::mem::take(&mut self.whole.made);
        self.whole = Whole { made, ..Whole::default() };
        self.cancel_move();
        self.select(Vec::new());
        self.leave_space();
        if self.on_schematic() {
            self.switch();
        }
        (self.auto, self.layouts) = Default::default();
        let Some(design) = self.halves().find_map(|d| d.pages.as_ref()).map(|p| p.design.clone())
        else {
            return;
        };
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let shown = Arc::downgrade(&doc.board);
        let watch = Arc::new(ecad_compute::Watch::default());
        let (send, result) = channel();
        let (show, pictures) = channel();
        self.whole.running = Some(Running {
            board: shown,
            watch: watch.clone(),
            since: Instant::now(),
            again: again.clone(),
            result,
            pictures,
            picture: None,
            is_worth: false,
        });
        let (compute, wake) = (self.compute.clone(), self.wake.clone());
        // Its own thread, as the work itself spreads over the pool.
        std::thread::spawn(move || {
            let own = Board::clone(&again.board);
            let anew = is_open(&own);
            let picture = |b: &Board| {
                if show.send(Mini::of_board(b)).is_ok() {
                    wake();
                }
            };
            let wish =
                Wish { update: &again.options, anew, layers, how: How::default(), show: &picture };
            let built = build_with(&design, own, &again.libraries, wish, &compute, &watch);
            if send.send(built.map_err(|e| e.to_string())).is_ok() {
                wake();
            }
        });
        // What the schematic says is on its way to the board.
        self.behind = false;
        self.notice = None;
        self.panels = true;
        self.guide.show_next();
        self.unsettle();
    }

    /// Ends it. What has tracks already is kept.
    pub(crate) fn stop_whole(&mut self) {
        if self.whole.waits {
            (self.whole.waits, self.usual) = (false, false);
        }
        let Some(running) = &self.whole.running else { return };
        if running.is_worth {
            return running.watch.stop();
        }
        self.whole.running = None;
        self.behind = true;
        self.tell("Stopped. The board is as it was".to_owned(), false);
    }

    pub(crate) fn look_at_whole(&mut self) {
        self.hear_footprint();
        // If they could not be given, nothing goes on.
        self.whole.waits &= self.usual;
        let board = self.halves().find(|d| !d.is_schematic());
        let now = board.map(|d| (Arc::as_ptr(&d.board), d.versions.now()));
        // Another change may follow on an undo, with the number of the one that is gone.
        let last = now.map_or(0, |n| n.1);
        self.whole.made.retain(|m| m.0 <= last);
        let Some(running) = &mut self.whole.running else {
            if self.whole.outcome.as_ref().is_some_and(|o| now.is_none_or(|n| n.1 != o.version)) {
                self.whole.outcome = None;
            }
            return;
        };
        if now.is_none_or(|n| n.0 != running.board.as_ptr()) {
            self.whole.running = None;
            self.behind = true;
            let text = "Making the board has stopped, as the board was changed";
            return self.tell(text.to_owned(), false);
        }
        if let Some(new) = running.pictures.try_iter().flatten().last() {
            running.picture = Some(new);
        }
        running.is_worth |= running.watch.stage().contains("laying");
        let built = match running.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("this program has a fault there".to_owned()),
            Ok(built) => built,
        };
        let again = running.again.clone();
        self.whole.running = None;
        match built {
            Ok(built) => self.take_whole(built, again),
            Err(e) => {
                self.behind = true;
                self.tell(format!("The board could not be made: {e}"), true);
            }
        }
    }

    fn take_whole(&mut self, built: Built, again: Again) {
        let Built { board, doubts, layers, .. } = built;
        let facts = facts(&board, layers.as_deref(), self.unit);
        let on_board = !self.on_schematic();
        let mut all = self.doc.iter_mut().chain(self.other.iter_mut().map(|o| &mut o.doc));
        let Some(doc) = all.find(|d| !d.is_schematic()) else { return };
        doc.selection.clear();
        let old = Board::clone(&doc.board);
        doc.take_board(board.in_place_of(old, LABEL));
        let version = doc.versions.now();
        self.whole.outcome = Some(Outcome { version, facts, is_ready: doubts.is_empty() });
        self.whole.made.push((version, again));
        self.agree_on_variant();
        self.after_change();
        if on_board {
            self.run(Command::Fit);
        }
        match doubts.as_slice() {
            [] if on_board => {}
            [] => {
                let keys = self.keys_for(Command::Switch);
                self.tell(format!("The board is ready. {keys} shows it"), false);
            }
            [Doubt { text, .. }, rest @ ..] => {
                let more = if rest.is_empty() { "" } else { ", and more" };
                self.tell(format!("The board is made, but not finished. {text}{more}"), false);
            }
        }
    }

    /// Seconds until its progress is to be drawn again.
    pub(crate) fn time_to_make(&self) -> Option<f64> {
        self.whole.running.is_some().then_some(0.1)
    }

    /// What it does right now.
    pub(crate) fn whole_progress(&self) -> Option<Progress> {
        if self.whole.waits {
            return Some(Progress {
                title: "Choosing the usual footprints",
                says: "Reading the libraries.".to_owned(),
                part: None,
                time: String::new(),
                button: "Stop",
            });
        }
        let running = self.whole.running.as_ref()?;
        let (done, total) = running.watch.progress();
        let is_count = total > 0;
        let (title, says) = match running.watch.stage() {
            "placing the parts" => {
                ("Placing the parts", "Trying thousands of places for each of them.".to_owned())
            }
            "trying a smaller board" => {
                ("Making the board smaller", "As long as everything still gets connected.".to_owned())
            }
            "laying tracks" => {
                ("Laying the tracks", "The layout with the best tracks is taken.".to_owned())
            }
            "laying what is still open" => {
                ("Laying the tracks", "Joining what is still open.".to_owned())
            }
            "filling the copper areas" => {
                ("Filling the copper areas", "Copper flows around tracks and pads.".to_owned())
            }
            "checking the board" => {
                ("Checking the board", "Every distance, hole and connection.".to_owned())
            }
            _ => ("Bringing the parts to the board", "With their connections.".to_owned()),
        };
        let lays = title == "Laying the tracks" && is_count;
        let s = running.since.elapsed().as_secs();
        Some(Progress {
            title,
            says,
            part: lays.then_some((done.min(total) as usize, total as usize)),
            time: if s < 60 { format!("{s} s") } else { format!("{}:{:02} min", s / 60, s % 60) },
            button: match (running.watch.is_stopped(), running.is_worth) {
                (true, _) => "Stopping…",
                (_, true) => "Stop and keep this",
                _ => "Stop",
            },
        })
    }

    /// The step on the way that it is at.
    pub(crate) fn whole_stage(&self) -> Option<Stage> {
        Some(match self.whole.running.as_ref()?.watch.stage() {
            "" => Stage::Parts,
            "placing the parts" | "trying a smaller board" => Stage::Placement,
            "checking the board" => Stage::Check,
            _ => Stage::Tracks,
        })
    }

    /// Size and layers of a board that was just finished without anything left to do.
    pub(crate) fn finished_whole(&self) -> Option<&str> {
        // What the schematic says about the board counts too, such as pins without a pad.
        let is_wrong = |path: &ecad_guide::Path| {
            [Stage::Parts, Stage::Check].iter().any(|s| path.step(*s).problems() > 0)
        };
        let is_wrong = self.guide.path().is_some_and(is_wrong);
        let is_new = |o: &&Outcome| o.is_ready && !is_wrong && !self.has_made_files();
        let outcome = self.whole.outcome.as_ref().filter(is_new)?;
        Some(&outcome.facts)
    }

    /// Whether the schematic is done and nobody began with the board.
    pub(crate) fn offers_whole(&self) -> bool {
        let Some(path) = self.guide.path().filter(|_| self.guide.run().is_none()) else {
            return false;
        };
        let is_done = path.step(Stage::Schematic).state == State::Done;
        let board = self.halves().find(|d| !d.is_schematic());
        let is_new = board.is_none_or(|d: &Document| is_open(&d.board));
        is_done && is_new && !self.is_making_whole() && !self.looks_only()
    }

    /// The board as it is so far, over the one that waits for it.
    pub(crate) fn show_whole(&mut self, area: Area) {
        if self.on_schematic() || self.in_space() {
            return;
        }
        let Some(running) = &self.whole.running else { return };
        self.ui.fill(area, 0.0, theme::GROUND);
        self.ui.covered |= self.ui.hovers(area);
        if let Some(picture) = &running.picture {
            picture.draw(&mut self.ui, area.inset(40.0, 32.0));
        }
    }
}
