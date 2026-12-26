//! Keeps the copper of areas right. After a change it flows around things anew, as a part of that
//! change. Where that takes long it waits until it is asked for.

use crate::app::App;
use crate::document::Document;
use ecad_board::{Board, LayerSet};
use ecad_fill::Refill;
use ecad_route::{Changes, Rejoined, Settings};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Copper that takes longer than this does not follow each change by itself.
const PATIENCE: Duration = Duration::from_secs(2);
const LABEL: &str = "Fill the copper areas";
const JOIN: &str = "Join again";
/// How long the router may look for ways to join what an area does not reach any more.
const JOINING: Duration = Duration::from_secs(1);

/// The copper of a board's areas compared with everything else on it.
#[derive(Default)]
pub(crate) struct Filling {
    /// The version of the board that was looked at last.
    seen: usize,
    /// Something has changed since it was found.
    old: bool,
    /// It is to be found as soon as nothing else is going on, and who wants that.
    due: Option<Wish>,
    running: Option<Running>,
    is_slow: bool,
    /// The board before tracks made way for something, and the version of the one after it. What
    /// only an area joined, and does not any more, gets a track.
    before: Option<(usize, Arc<Board>)>,
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Wish {
    /// It follows from a change.
    Change,
    Person,
}

struct Running {
    /// Of this state of the board. Weak, so that the next change need not copy the board.
    board: Weak<Board>,
    wish: Wish,
    result: Receiver<(Refill, Option<Rejoined>, Duration)>,
}

impl Filling {
    /// Whether something may have changed since the areas were filled.
    pub fn is_old(&self) -> bool {
        self.old
    }

    pub fn is_busy(&self) -> bool {
        self.due.is_some() || self.running.is_some()
    }
}

/// Whether there is something to fill.
fn has_areas(board: &Board) -> bool {
    let copper = |l: LayerSet| !(l & LayerSet::ALL_COPPER).is_empty();
    board.zones.iter().any(|z| z.keepout.is_none() && copper(z.layers))
}

/// Fills the areas, and looks for what they joined in `before`.
fn find(board: Board, before: Option<&Board>, settings: Settings) -> (Refill, Option<Rejoined>) {
    let Some(before) = before else { return (ecad_fill::refill(board), None) };
    let mut filled = board.clone();
    let found = ecad_fill::refill(board);
    if filled.edit(LABEL, |e| found.store(e)).is_err() {
        return (found, None);
    }
    let rejoined = ecad_route::rejoin(before, &filled, settings, JOINING);
    (found, rejoined)
}

impl Document {
    /// The board that tells what the areas join, before a change by the router. That is the one
    /// before an earlier such change, if the copper has not followed that yet.
    pub(crate) fn board_to_join(&self) -> Option<Arc<Board>> {
        let filling = &self.filling;
        if filling.is_old() {
            let now = self.versions.now();
            return filling.before.as_ref().filter(|b| b.0 == now).map(|b| b.1.clone());
        }
        has_areas(&self.board).then(|| self.board.clone())
    }

    /// The areas are filled again soon after a change by the router. What they joined in
    /// `before`, and do not any more after that, is joined by tracks.
    pub(crate) fn join_again_later(&mut self, before: Option<Arc<Board>>) {
        self.filling.before = before.map(|b| (self.versions.now(), b));
    }

    /// Puts tracks on the board that belong to the last change.
    fn add_tracks(&mut self, new: &Changes) -> bool {
        let kept = self.kept();
        if Arc::make_mut(&mut self.board).edit_along(JOIN, |e| new.apply(e)).is_err() {
            return false;
        }
        self.versions.became_another();
        self.redraw();
        self.selection = self.found(&kept);
        true
    }

    /// Puts new copper into the areas. `along` with the last change, or else as one of its own.
    fn fill(&mut self, new: &Refill, along: bool) -> bool {
        let kept = self.kept();
        let board = Arc::make_mut(&mut self.board);
        let done = match along {
            true => board.edit_along(LABEL, |e| new.store(e)),
            false => board.edit(LABEL, |e| new.store(e)),
        };
        if done.is_err() {
            return false;
        }
        match along {
            true => self.versions.became_another(),
            false => self.versions.went_on(),
        }
        self.redraw();
        self.selection = self.found(&kept);
        true
    }
}

impl App {
    /// If the board has changed, its copper may have to flow anew.
    pub(crate) fn copper_is_old(&mut self) {
        let Some(doc) = self.doc.as_mut().filter(|d| !d.is_schematic()) else { return };
        let filling = &mut doc.filling;
        let now = doc.versions.now();
        if std::mem::replace(&mut filling.seen, now) == now {
            return;
        }
        if !has_areas(&doc.board) {
            (filling.old, filling.due) = (false, None);
            return;
        }
        filling.old = true;
        if !filling.is_slow {
            filling.due = filling.due.or(Some(Wish::Change));
        }
    }

    /// An earlier or later state of the board is back, with the copper that it had. `unsure` if
    /// a change may have overtaken the copper of the one before.
    pub(crate) fn copper_is_back(&mut self, unsure: bool) {
        if let Some(doc) = &mut self.doc {
            (doc.filling.old, doc.filling.due) = (unsure, None);
        }
    }

    pub(crate) fn fill_copper(&mut self) {
        let Some(doc) = self.doc.as_mut().filter(|d| !d.is_schematic()) else { return };
        if !has_areas(&doc.board) {
            return self.tell("There is no copper area yet. Press P to draw one".to_owned(), false);
        }
        doc.filling.due = Some(Wish::Person);
        self.look_at_copper();
    }

    /// Whether new copper would get in the way now.
    pub(crate) fn has_hands_full(&self) -> bool {
        let draws = self.drawing.as_ref().is_some_and(|d| d.is_busy() || d.is_held());
        draws
            || self.moving.is_some()
            || self.drag.is_some()
            || self.typing.is_some()
            || self.menu.is_some()
            || self.review.is_some()
            || self.question.is_some()
    }

    /// Whether new copper for the board that is shown will be there soon.
    pub(crate) fn copper_is_coming(&self) -> bool {
        let doc = self.doc.as_ref().filter(|d| !d.is_schematic());
        doc.is_some_and(|d| d.filling.is_busy()) && !self.has_hands_full()
    }

    /// Finds new copper in the background, and takes over what was found.
    pub(crate) fn look_at_copper(&mut self) {
        let full = self.has_hands_full();
        let Some(doc) = self.doc.as_mut().filter(|d| !d.is_schematic()) else { return };
        let filling = &mut doc.filling;
        if let Some(running) = &filling.running {
            let is_same = std::ptr::eq(running.board.as_ptr(), Arc::as_ptr(&doc.board));
            if full && is_same {
                return;
            }
            match running.result.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    (filling.running, filling.due) = (None, None);
                    return self.tell("The copper areas could not be filled".to_owned(), true);
                }
                Ok((new, rejoined, took)) => {
                    let wish = running.wish;
                    filling.running = None;
                    filling.is_slow = took > PATIENCE;
                    if is_same {
                        filling.old = false;
                        // It may have been asked for in the meantime.
                        let wish =
                            filling.due.take().map_or(wish, |d| if d > wish { d } else { wish });
                        filling.before = None;
                        self.take_copper(&new, wish);
                        return rejoined.into_iter().for_each(|r| self.take_joins(&r));
                    }
                    if wish == Wish::Person {
                        filling.due = Some(wish);
                    } else if filling.is_slow {
                        filling.due = filling.due.filter(|d| *d == Wish::Person);
                    }
                }
            }
        }
        if full {
            return;
        }
        let Some(wish) = filling.due.take() else { return };
        let (send, result) = channel();
        let (wake, board) = (self.wake.clone(), doc.board.clone());
        let now = doc.versions.now();
        let before = doc.filling.before.take().filter(|b| b.0 == now);
        doc.filling.before.clone_from(&before);
        let settings = self.habits.ways.settings();
        self.compute.pool.spawn(move || {
            let start = Instant::now();
            let own = Arc::unwrap_or_clone(board);
            let (found, rejoined) = find(own, before.as_ref().map(|b| &*b.1), settings);
            if send.send((found, rejoined, start.elapsed())).is_ok() {
                wake();
            }
        });
        doc.filling.running = Some(Running { board: Arc::downgrade(&doc.board), wish, result });
    }

    fn take_copper(&mut self, new: &Refill, wish: Wish) {
        let Some(doc) = &mut self.doc else { return };
        let asked = wish == Wish::Person;
        if !new.is_empty() {
            if !doc.fill(new, !asked) {
                return self.tell("The copper areas could not be filled".to_owned(), true);
            }
            self.why_again();
            self.changed.all();
            self.unsettle();
            self.retitle();
        }
        if asked {
            let words = match new.zones.len() {
                0 => "The copper areas are filled already".to_owned(),
                1 => "Filled 1 copper area".to_owned(),
                n => format!("Filled {n} copper areas"),
            };
            self.tell(words, false);
        }
    }

    /// Joins what an area does not reach any more.
    fn take_joins(&mut self, new: &Rejoined) {
        if !new.changes.is_empty() {
            let Some(doc) = &mut self.doc else { return };
            if !doc.add_tracks(&new.changes) {
                return self.tell("New tracks could not be put on the board".to_owned(), true);
            }
            self.changed.all();
            self.unsettle();
            self.retitle();
            // The copper has to flow around them.
            self.copper_is_old();
        }
        if let Some(words) = self.open_words(&new.left) {
            self.tell(format!("{words}. Ctrl Z takes it back"), true);
        }
    }

    /// What is going on in the background and is worth waiting for.
    pub(crate) fn work_note(&self) -> Option<String> {
        if let Some(now) = self.whole_progress().filter(|_| !self.guide.shown || !self.panels) {
            return Some(format!("{}, {}", now.title, now.time));
        }
        if self.is_making_boards() && !self.is_comparing() {
            return Some("Making boards to compare…".to_owned());
        }
        if self.tidying.is_some() {
            return Some("Tidying up the page…".to_owned());
        }
        let filling = &self.doc.as_ref()?.filling;
        let running = filling.running.as_ref()?;
        let asked = running.wish == Wish::Person || filling.due == Some(Wish::Person);
        (asked && !self.has_hands_full()).then(|| "Filling the copper areas…".to_owned())
    }
}
