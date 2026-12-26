//! Repairs for mistakes on a board. Each is worked out and proven in the background as soon as one
//! looks at a mistake, and shown on the board as it would be, before anyone takes it.

use crate::app::App;
use crate::checks::{Finding, Kind, renamed};
use crate::document::{Document, Target};
use crate::theme;
use ecad_board::Board;
use ecad_compute::Watch;
use ecad_geom::Pt;
use ecad_mend::{Done, Mender, Refusal, can_help};
use ecad_scene::Scene;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(crate) struct Repairs {
    /// What is wrong with the board that was looked at last.
    mender: Option<(Weak<Board>, Arc<Mender>)>,
    try_out: Option<Try>,
    all: Option<All>,
}

/// The repair of one mistake.
struct Try {
    board: Weak<Board>,
    finding: usize,
    watch: Arc<Watch>,
    work: Option<Receiver<(Arc<Mender>, Result<Preview, Refusal>)>>,
    found: Option<Result<Preview, Refusal>>,
}

/// The board as it would be.
struct Preview {
    board: Board,
    words: String,
    scene: Scene,
    /// Only what is new.
    lit: Scene,
    /// Where the tracks were that go.
    old: Vec<[Pt; 2]>,
}

/// The repair of everything.
struct All {
    board: Weak<Board>,
    watch: Arc<Watch>,
    work: Receiver<(Mender, Vec<Done>)>,
}

/// What is known about the repair of the mistake that is shown.
pub(crate) enum State {
    Working,
    Ready(String),
    /// Why there is none.
    No(&'static str),
}

impl Drop for Try {
    fn drop(&mut self) {
        self.watch.stop();
    }
}

impl Drop for All {
    fn drop(&mut self) {
        self.watch.stop();
    }
}

impl Repairs {
    pub fn state(&self, finding: usize) -> Option<State> {
        let own = self.try_out.as_ref().filter(|t| t.finding == finding)?;
        Some(match &own.found {
            Some(Ok(preview)) => State::Ready(preview.words.clone()),
            Some(Err(why)) => State::No(why.words()),
            None if own.work.is_some() => State::Working,
            None => {
                State::No("This repair could not be worked out, as this program has a fault there.")
            }
        })
    }

    /// How many mistakes are settled of how many, while all are being repaired.
    pub fn progress(&self) -> Option<(u32, u32)> {
        self.all.as_ref().map(|a| a.watch.progress())
    }

    pub fn stop(&self) {
        self.all.iter().for_each(|a| a.watch.stop());
    }
}

/// Whether it is worth trying.
pub(crate) fn may_help(f: &Finding) -> bool {
    matches!(f.kind, Kind::Board(kind) if can_help(kind))
}

impl Preview {
    fn new(old: &Board, path: &std::path::Path, mend: ecad_mend::Mend) -> Preview {
        // What only gets another size is seen well enough.
        let is_gone = |n| mend.gone.contains(n) && !mend.new.contains(n);
        let tracks = old.tracks.iter().filter(|t| is_gone(&t.node));
        let lines = tracks.flat_map(|t| match t.mid {
            Some(mid) => vec![[t.start, mid], [mid, t.end]],
            None => vec![[t.start, t.end]],
        });
        let old = lines.collect();
        let doc = Document::new(path.to_owned(), mend.board.clone());
        let new: Vec<Target> = mend.new.iter().filter_map(|&n| doc.item_at(n)).collect();
        let lit = doc.extract(&new);
        Preview { board: mend.board, words: mend.words, scene: doc.scene, lit, old }
    }
}

impl App {
    /// Follows the mistake that is shown: begins to work on its repair, or takes what was found.
    pub(crate) fn look_at_repairs(&mut self) {
        self.hear_repairs();
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let other = self.other.as_ref().map(|o| &o.doc);
        let shown = self.checks.shown_on(doc, other).filter(|(_, f)| may_help(f));
        let is_open = self.checks.open && !self.auto.is_busy() && self.repairs.all.is_none();
        let shown = shown.filter(|_| is_open);
        let now = shown.as_ref().map(|s| s.0);
        let same = |t: &Try| {
            Some(t.finding) == now && std::ptr::eq(t.board.as_ptr(), Arc::as_ptr(&doc.board))
        };
        if self.repairs.try_out.as_ref().is_some_and(same) {
            return;
        }
        if self.repairs.try_out.take().is_some_and(|t| matches!(t.found, Some(Ok(_)))) {
            self.changed.all();
        }
        let Some((finding, f)) = shown else { return };
        let Kind::Board(kind) = f.kind else { return };
        let f = renamed(f.clone(), kind);
        let known = self.repairs.mender.as_ref();
        let known = known.filter(|m| std::ptr::eq(m.0.as_ptr(), Arc::as_ptr(&doc.board)));
        let known = known.map(|m| m.1.clone());
        let (send, work) = channel();
        let (board, path) = (doc.board.clone(), doc.path.clone());
        let (compute, wake, watch) =
            (self.compute.clone(), self.wake.clone(), Arc::new(Watch::default()));
        let stops = watch.clone();
        let weak = Arc::downgrade(&board);
        std::thread::spawn(move || {
            let mender = known.unwrap_or_else(|| Arc::new(Mender::new(Board::clone(&board))));
            let found = mender.mend(&f, &compute, &stops);
            let found = found.map(|m| Preview::new(&board, &path, m));
            // Whoever changes the board next need not copy it.
            drop(board);
            if send.send((mender, found)).is_ok() {
                wake();
            }
        });
        self.repairs.try_out =
            Some(Try { board: weak, finding, watch, work: Some(work), found: None });
    }

    fn hear_repairs(&mut self) {
        if let Some(t) = &mut self.repairs.try_out {
            match t.work.as_ref().map(Receiver::try_recv) {
                Some(Ok((mender, found))) => {
                    t.work = None;
                    if found.is_ok() {
                        self.changed.all();
                    }
                    t.found = Some(found);
                    self.repairs.mender = Some((t.board.clone(), mender));
                }
                Some(Err(TryRecvError::Disconnected)) => t.work = None,
                Some(Err(TryRecvError::Empty)) | None => {}
            }
        }
        let Some(all) = &self.repairs.all else { return };
        let Some(doc) = &self.doc else {
            self.repairs.all = None;
            return;
        };
        if !std::ptr::eq(all.board.as_ptr(), Arc::as_ptr(&doc.board)) {
            self.repairs.all = None;
            return self.tell("Repairing has stopped, as the board was changed".to_owned(), false);
        }
        // What is being drawn would be lost.
        if self.has_hands_full() {
            return;
        }
        let (mender, done) = match all.work.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.repairs.all = None;
                let text = "The board could not be repaired, as this program has a fault there";
                return self.tell(text.to_owned(), true);
            }
            Ok(found) => found,
        };
        self.repairs.all = None;
        let settled: usize = done.iter().map(|d| d.settled).sum();
        if settled == 0 {
            return self.tell("No repair was found. Each mistake says why".to_owned(), false);
        }
        let words = match settled {
            1 => "1 mistake is repaired".to_owned(),
            n => format!("{n} mistakes are repaired"),
        };
        self.take_repaired(mender.board().clone(), words);
        let nodes = |all: &[ecad_finding::Involved]| all.iter().map(|i| i.node).collect::<Vec<_>>();
        self.checks.settle(|_, f| {
            let is_it = |d: &Done| f.kind == Kind::Board(d.finding.kind);
            done.iter().any(|d| is_it(d) && nodes(&d.finding.items) == nodes(&f.items))
        });
    }

    fn take_repaired(&mut self, board: Board, words: String) {
        self.drop_tool();
        self.repairs = Repairs::default();
        let Some(doc) = &mut self.doc else { return };
        doc.take_board(board);
        self.after_change();
        self.select(Vec::new());
        self.tell(words, false);
    }

    /// Takes the repair that is shown.
    pub fn repair(&mut self) {
        if self.refuses() {
            return;
        }
        let is_ready =
            self.repairs.try_out.as_ref().is_some_and(|t| matches!(t.found, Some(Ok(_))));
        if !is_ready {
            return;
        }
        let Some(mut t) = self.repairs.try_out.take() else { return };
        if let Some(Ok(preview)) = t.found.take() {
            self.take_repaired(preview.board, preview.words);
            self.checks.settle(|i, _| i == t.finding);
        }
    }

    /// Repairs all that can be, one after the other, or stops that and keeps what is done.
    pub fn repair_all(&mut self) {
        if self.repairs.all.is_some() {
            return self.repairs.stop();
        }
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else {
            return self.tell("Only mistakes on a board can be repaired so far".to_owned(), false);
        };
        let board = doc.board.clone();
        if self.refuses() || self.auto.is_busy() {
            return;
        }
        self.checks.open = true;
        self.repairs.try_out = None;
        self.changed.all();
        let (send, work) = channel();
        let (compute, wake, watch) =
            (self.compute.clone(), self.wake.clone(), Arc::new(Watch::default()));
        let (weak, own) = (Arc::downgrade(&board), watch.clone());
        std::thread::spawn(move || {
            let mender = Mender::new(Board::clone(&board));
            drop(board);
            // Tracks that are still missing are for the autorouter.
            let (mender, done, _) = mender.mend_all(false, &compute, &own);
            if send.send((mender, done)).is_ok() {
                wake();
            }
        });
        self.repairs.all = Some(All { board: weak, watch, work });
    }

    /// The board as it would be after the repair that is shown, and what is new on it.
    pub fn repaired(&self) -> Option<(&Scene, &Scene)> {
        let preview = self.preview()?;
        Some((&preview.scene, &preview.lit))
    }

    fn preview(&self) -> Option<&Preview> {
        let is_free = self.moving.is_none() && self.drawing.is_none();
        let t = self.repairs.try_out.as_ref().filter(|_| is_free)?;
        t.found.as_ref()?.as_ref().ok()
    }

    /// Draws where the tracks are now that a repair would take away.
    pub(crate) fn old_ways(&mut self) {
        let Some(preview) = self.preview() else { return };
        let lines: Vec<_> = preview.old.iter().map(|l| (*l, 1.5, theme::ERROR)).collect();
        self.draw_lines(lines);
    }
}
