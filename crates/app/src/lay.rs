//! Finds places for all parts in the background, and lets one choose between the best layouts.

use crate::app::{App, Command};
use crate::document::{Goal, Target};
use crate::mini::Mini;
use crate::theme;
use crate::ui::{Area, Side, id, text};
use ecad_arrange::{Options, Proposal, arrange, old_tracks};
use ecad_board::{Board, EditError};
use ecad_roles::{Drawn, Roles};
use ecad_sexpr::NodeId;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

const STEP: f32 = 18.0;
/// Height of the drawing of a layout.
const PICTURE: f32 = 96.0;

/// How far it is, shared with the search.
#[derive(Default)]
struct Watch {
    /// In thousandths.
    done: AtomicU32,
    stopped: AtomicBool,
}

struct Layout {
    board: Board,
    mini: Option<Mini>,
    /// Width and height of the board in millimetres.
    size: [f64; 2],
    proposal: Proposal,
}

struct Running {
    board: Weak<Board>,
    watch: Arc<Watch>,
    result: Receiver<Result<Vec<Layout>, EditError>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.watch.stopped.store(true, Ordering::Relaxed);
    }
}

struct Choice {
    /// Shown until the board changes.
    version: usize,
    all: Vec<Layout>,
    chosen: usize,
}

#[derive(Default)]
pub(crate) struct Layouts {
    /// It begins once the copper areas are as they will be. These parts move, or all.
    due: Option<Option<HashSet<NodeId>>>,
    running: Option<Running>,
    choice: Option<Choice>,
}

fn work(
    own: &Board,
    drawn: &Drawn,
    options: &Options,
    watch: &Watch,
) -> Result<Vec<Layout>, EditError> {
    let goes_on = |part: f64| {
        watch.done.fetch_max((part * 1000.0) as u32, Ordering::Relaxed);
        !watch.stopped.load(Ordering::Relaxed)
    };
    let all = arrange(own, Roles::with_hints(own, drawn), options, &goes_on);
    let made = all.into_iter().map(|proposal| {
        let mut board = own.clone();
        let old = old_tracks(&board, &proposal);
        board.edit("Place parts", |e| {
            e.delete(&old)?;
            proposal.apply(e)
        })?;
        let mini = Mini::of_board(&board);
        let edge = ecad_shape::closed::board_area(&board, 10_000).area.bounds();
        let (w, h) = edge.size();
        Ok(Layout { mini, size: [w as f64 / 1e6, h as f64 / 1e6], board, proposal })
    });
    made.collect()
}

impl App {
    /// Begins to place the parts that are selected, or all, or stops that.
    pub(crate) fn place_all(&mut self) {
        if self.shows_layouts() && self.layouts.choice.is_none() {
            self.layouts = Layouts::default();
            return;
        }
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let part = |t: &Target| match *t {
            Target::Part(p) => Some(doc.board.footprints[p as usize].node),
            _ => None,
        };
        let some: HashSet<NodeId> = doc.selection.iter().filter_map(part).collect();
        let is_all = some.is_empty() || some.len() == doc.board.footprints.len();
        self.cancel_move();
        self.layouts = Layouts { due: Some((!is_all).then_some(some)), ..Layouts::default() };
        self.select(Vec::new());
        self.panels = true;
        self.leave_space();
        self.look_at_layouts();
    }

    pub(crate) fn shows_layouts(&self) -> bool {
        self.layouts.due.is_some()
            || self.layouts.running.is_some()
            || self.layouts.choice.is_some()
    }

    /// Seconds until its progress is to be drawn again.
    pub(crate) fn time_to_lay(&self) -> Option<f64> {
        self.layouts.running.is_some().then_some(0.1)
    }

    pub(crate) fn look_at_layouts(&mut self) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        if self.layouts.due.is_some() && !doc.filling.is_busy() {
            let only = self.layouts.due.take().flatten();
            let (send, result) = channel();
            let (board, watch) = (doc.board.clone(), Arc::new(Watch::default()));
            let running = Running { board: Arc::downgrade(&board), watch: watch.clone(), result };
            let design = self.halves().find_map(|d| d.pages.as_ref()).map(|p| p.design.clone());
            let (pool, wake) = (self.compute.pool.clone(), self.wake.clone());
            // Its own thread, as the work itself spreads over the pool.
            std::thread::spawn(move || {
                let drawn = design.map_or_else(Drawn::default, |d| Drawn::of(&d));
                let options = Options { only, ..Options::default() };
                let made = pool.install(|| work(&board, &drawn, &options, &watch));
                // The board is to be free again before anyone looks at the result.
                drop(board);
                if send.send(made).is_ok() {
                    wake();
                }
            });
            self.layouts.running = Some(running);
            return;
        }
        let Some(running) = &self.layouts.running else {
            let version = doc.versions.now();
            if self.layouts.choice.as_ref().is_some_and(|c| c.version != version) {
                self.layouts.choice = None;
            }
            return;
        };
        if !std::ptr::eq(running.board.as_ptr(), Arc::as_ptr(&doc.board)) {
            self.layouts.running = None;
            let text = "Placing has stopped, as the board was changed";
            return self.tell(text.to_owned(), false);
        }
        if self.has_hands_full() {
            return;
        }
        let made = match running.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("this program has a fault there".to_owned()),
            Ok(made) => made.map_err(|e| e.to_string()),
        };
        self.layouts.running = None;
        match made {
            Err(e) => self.tell(format!("The parts could not be placed: {e}"), true),
            Ok(all) if all.is_empty() => {
                self.tell("There is nothing that may move".to_owned(), false);
            }
            Ok(all) => self.take_layout(all, 0, false),
        }
    }

    /// Goes on with one of the layouts, in place of the one before.
    fn take_layout(&mut self, all: Vec<Layout>, chosen: usize, instead: bool) {
        self.drop_tool();
        if instead {
            self.run(Command::Undo);
        }
        let Some(doc) = &mut self.doc else { return };
        doc.take_board(all[chosen].board.clone());
        self.layouts.choice = Some(Choice { version: doc.versions.now(), all, chosen });
        self.after_change();
        self.notice = None;
        self.run(Command::Fit);
    }

    /// Takes another of the layouts, if there are so many.
    pub fn choose_layout(&mut self, i: usize) {
        if let Some(choice) = self.layouts.choice.take_if(|c| i < c.all.len()) {
            self.take_layout(choice.all, i, true);
        }
    }

    pub(crate) fn layouts_panel(&mut self, area: Area) {
        let mut rest = area.inset(theme::PADDING, 10.0);
        let title = text(theme::TITLE, theme::TEXT).semibold();
        let quiet = text(theme::SMALL, theme::QUIET);
        let Some(choice) = &self.layouts.choice else {
            let done = self.layouts.running.as_ref();
            let done = done.map_or(0, |r| r.watch.done.load(Ordering::Relaxed)) as f32 / 1000.0;
            self.ui.text(rest.cut_top(26.0), Side::Left, "Placing the parts", title);
            let words = "Trying thousands of places for each of them";
            self.ui.text(rest.cut_top(22.0), Side::Left, words, quiet);
            rest.cut_top(6.0);
            let line = rest.cut_top(4.0);
            self.ui.fill(line, 2.0, theme::PRESSED);
            self.ui.fill(Area { w: line.w * done.min(1.0), ..line }, 2.0, self.ui.light);
            rest.cut_top(14.0);
            if self.ui.side_button("stop placing", rest.cut_top(theme::BUTTON), "Stop") {
                self.layouts = Layouts::default();
            }
            return;
        };
        let mut row = rest.cut_top(theme::BUTTON);
        let done = self.ui.main_button("Done", row.cut_right(72.0));
        let head = if choice.all.len() > 1 { "Choose a layout" } else { "All parts are placed" };
        self.ui.text(row, Side::Left, head, title);
        rest.cut_top(8.0);
        let (mut pick, mut go) = (None, None);
        let place = Area { x: area.x, w: area.w, ..rest };
        let doc = self.doc.as_ref();
        self.ui.scrolled("layouts", place, |ui, at| {
            let mut y = at.y;
            for (i, l) in choice.all.iter().enumerate().filter(|_| choice.all.len() > 1) {
                let row = Area::new(at.x, y, at.w, PICTURE);
                y += PICTURE;
                let r = ui.sense(id(("layout", i)), row);
                let is_chosen = i == choice.chosen;
                if is_chosen || r.hovered {
                    let color = if is_chosen { theme::PRESSED } else { theme::HOVER };
                    ui.fill(row, 0.0, color);
                }
                if is_chosen {
                    ui.fill(Area { w: 3.0, ..row }, 0.0, ui.light);
                }
                if r.clicked && !is_chosen {
                    pick = Some(i);
                }
                let mut inner = row.inset(theme::PADDING, 8.0);
                if let Some(mini) = &l.mini {
                    mini.draw(ui, inner.cut_left(116.0));
                }
                inner.cut_left(12.0);
                inner.cut_top(12.0);
                let [w, h] = l.size;
                let size = format!("{w:.0} × {h:.0} mm");
                let name = text(theme::BODY, theme::TEXT).medium();
                ui.text(inner.cut_top(20.0), Side::Left, &size, name);
                let track = format!("{:.0} mm of track", l.proposal.report.length);
                ui.text(inner.cut_top(STEP), Side::Left, &track, quiet);
                let bad = l.proposal.no_room.len();
                if bad > 0 {
                    let words = format!("{bad} without room");
                    let style = text(theme::SMALL, theme::WARNING);
                    ui.text(inner.cut_top(STEP), Side::Left, &words, style);
                }
            }
            let head = Area::new(at.x, y + 8.0, at.w, 24.0).inset(theme::PADDING, 0.0);
            ui.text(head, Side::Left, "Why each part is where it is", quiet);
            y += 34.0;
            let l = &choice.all[choice.chosen];
            for (i, m) in l.proposal.moves.iter().enumerate().filter(|(_, m)| !m.reason.is_empty())
            {
                let w = at.w - 2.0 * theme::PADDING - 44.0;
                let lines = ui.wrapped(&m.reason, w, 4, quiet);
                let row = Area::new(at.x, y, at.w, lines.len() as f32 * STEP + 8.0);
                y += row.h;
                if row.bottom() < place.y || row.y > place.bottom() {
                    continue;
                }
                let r = ui.sense(id(("reason", i)), row);
                if r.hovered {
                    ui.fill(row, 0.0, theme::HOVER);
                }
                if r.clicked {
                    go = doc.map(|d| d.targets_of(&[m.node]));
                }
                let mut inner = row.inset(theme::PADDING, 4.0);
                let mut name = inner.cut_left(44.0);
                let style = text(theme::BODY, theme::TEXT).medium();
                ui.text(name.cut_top(STEP), Side::Left, &m.reference, style);
                for line in &lines {
                    ui.text(inner.cut_top(STEP), Side::Left, line, quiet);
                }
            }
            y - at.y
        });
        if done {
            self.layouts.choice = None;
        } else if let Some(i) = pick {
            self.choose_layout(i);
        } else if let Some(targets) = go {
            self.go_to_all(targets.into_iter().map(Goal::Here).collect());
        }
    }
}
