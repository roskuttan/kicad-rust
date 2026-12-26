//! Finds places for all parts in the background, and lets one choose between the best layouts. The
//! router tries them meanwhile, so that each one comes with its tracks.

use crate::app::{App, Command};
use crate::document::{Goal, Target};
use crate::layers::chosen;
use crate::mini::Mini;
use crate::theme;
use crate::ui::{Area, Side, id, text};
use ecad_arrange::{Options, Proposal, arrange, old_tracks, try_out_with};
use ecad_autoroute::Outcome;
use ecad_board::{Board, EditError};
use ecad_compute::Compute;
use ecad_finish::{Ready, marked, ready};
use ecad_roles::Drawn;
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

/// A board with the parts in their places, and a drawing of it.
struct Made {
    board: Board,
    mini: Option<Mini>,
}

struct Layout {
    proposal: Proposal,
    /// Width and height of the board in millimetres.
    size: [f64; 2],
    placed: Made,
    /// Once the router has tried it.
    routed: Option<Routed>,
}

struct Routed {
    made: Made,
    open: usize,
    wanted: u32,
    /// Millimetres of track.
    length: f64,
    vias: usize,
}

type Answer = Receiver<Result<Found, EditError>>;

/// The layouts, the best one first.
struct Found {
    all: Vec<Layout>,
    /// How many copper layers the board got and why, if that was open.
    layers: Option<String>,
}

struct Running {
    board: Weak<Board>,
    watch: Arc<Watch>,
    result: Answer,
    /// What comes after that.
    trial: Option<Trial>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.watch.stopped.store(true, Ordering::Relaxed);
    }
}

/// The search for the tracks of all layouts.
struct Trial {
    watch: Arc<ecad_compute::Watch>,
    /// The same layouts, the best one first.
    result: Answer,
}

impl Drop for Trial {
    fn drop(&mut self) {
        self.watch.stop();
    }
}

struct Choice {
    /// Shown until the board changes.
    version: usize,
    all: Vec<Layout>,
    layers: Option<String>,
    /// The parts that are not where they are wanted.
    unmet: Vec<String>,
    /// Those that are, though others are there.
    on_others: Vec<String>,
    chosen: usize,
    /// Somebody chose it, so it stays the chosen one.
    is_picked: bool,
    /// Whether the board gets the tracks as well, as soon as they are known.
    with_tracks: bool,
    trial: Option<Trial>,
}

impl Choice {
    fn proposal(&self) -> &Proposal {
        &self.all[self.chosen].proposal
    }

    fn board(&self) -> &Board {
        let l = &self.all[self.chosen];
        l.routed.as_ref().filter(|_| self.with_tracks).map_or(&l.placed.board, |r| &r.made.board)
    }
}

#[derive(Default)]
pub(crate) struct Layouts {
    /// It begins once the copper areas are as they will be. These parts move, or all.
    due: Option<Option<HashSet<NodeId>>>,
    running: Option<Running>,
    /// Whether the tracks come with it, as they do if all parts move.
    gets_tracks: bool,
    choice: Option<Choice>,
}

impl Layouts {
    pub(crate) fn is_placing(&self) -> bool {
        self.due.is_some() || self.running.is_some()
    }

    /// Whether the board of this version has its parts where we put all of them.
    pub(crate) fn made(&self, version: usize) -> bool {
        self.gets_tracks && self.choice.as_ref().is_some_and(|c| c.version == version)
    }
}

/// The board with its parts in their places, with ground, and with these tracks.
fn made(own: &Ready, proposal: &Proposal, routed: Option<&Outcome>) -> Result<Made, EditError> {
    let mut board = own.board.clone();
    let old = old_tracks(&board, proposal);
    let nets = board.nets.clone();
    board.edit("Place parts", |e| {
        e.delete(&old)?;
        proposal.apply(e)
    })?;
    own.add_ground(&mut board)?;
    if let Some(r) = routed {
        board.edit("Lay tracks", |e| r.copper.store(e, &nets))?;
    }
    let mini = Mini::of_board(&board);
    Ok(Made { board, mini })
}

fn work(own: &Ready, options: &Options, watch: &Watch) -> Result<Vec<Layout>, EditError> {
    let goes_on = |part: f64| {
        watch.done.fetch_max((part * 1000.0) as u32, Ordering::Relaxed);
        !watch.stopped.load(Ordering::Relaxed)
    };
    let all = arrange(&own.board, own.roles.clone(), options, &goes_on);
    all.into_iter().map(|proposal| layout(own, proposal, None)).collect()
}

fn layout(own: &Ready, proposal: Proposal, routed: Option<Routed>) -> Result<Layout, EditError> {
    let placed = made(own, &proposal, None)?;
    let edge = ecad_shape::closed::board_area(&placed.board, 10_000).area.bounds();
    let (w, h) = edge.size();
    Ok(Layout { size: [w as f64 / 1e6, h as f64 / 1e6], placed, proposal, routed })
}

/// Lets the router find out which layout is the best one.
fn try_all(
    own: &Ready,
    all: Vec<Proposal>,
    compute: &Compute,
    watch: &ecad_compute::Watch,
) -> Result<Vec<Layout>, EditError> {
    let with_ground = |b: &mut Board| own.add_ground(b);
    let tried = try_out_with(&own.board, all, compute, watch, &with_ground)?;
    let one = |t: ecad_arrange::Trial| {
        let r = &t.routed;
        let routed = Routed {
            made: made(own, &t.proposal, Some(r))?,
            open: r.open.len(),
            wanted: r.wanted,
            length: r.copper.length(),
            vias: r.copper.vias.len(),
        };
        layout(own, t.proposal, Some(routed))
    };
    tried.into_iter().map(one).collect()
}

/// Whether two proposals put every part to the same place.
fn is_same(a: &Proposal, b: &Proposal) -> bool {
    let places = |p: &Proposal| p.moves.iter().map(|m| (m.node, m.to)).collect::<Vec<_>>();
    a.outline == b.outline && places(a) == places(b)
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
        let due = Some((!is_all).then_some(some));
        self.layouts = Layouts { due, gets_tracks: is_all, ..Layouts::default() };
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
        let is_trying = self.layouts.choice.as_ref().is_some_and(|c| c.trial.is_some());
        (self.layouts.running.is_some() || is_trying).then_some(0.1)
    }

    pub(crate) fn look_at_layouts(&mut self) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        if self.layouts.due.is_some() && !doc.filling.is_busy() {
            let only = self.layouts.due.take().flatten();
            let (send, result) = channel();
            let (board, watch) = (doc.board.clone(), Arc::new(Watch::default()));
            let (send_tried, tried) = channel();
            let routing = Arc::new(ecad_compute::Watch::default());
            let trial = Some(Trial { watch: routing.clone(), result: tried });
            let running =
                Running { board: Arc::downgrade(&board), watch: watch.clone(), result, trial };
            let design = self.halves().find_map(|d| d.pages.as_ref()).map(|p| p.design.clone());
            let (compute, wake) = (self.compute.clone(), self.wake.clone());
            let is_new = only.is_none();
            // Its own thread, as the work itself spreads over the pool.
            std::thread::spawn(move || {
                let drawn = design.map_or_else(Drawn::default, |d| Drawn::of(&d));
                // The board is to be free again before anyone looks at the result.
                let own = Board::clone(&board);
                drop(board);
                let wish = chosen(&own);
                let own = if is_new { marked(own) } else { own };
                let own = match ready(own, &drawn, is_new, wish) {
                    Ok(own) => own,
                    Err(e) => {
                        let _ = send.send(Err(e));
                        return wake();
                    }
                };
                let options = Options { only, ..Options::default() };
                let made = compute.pool.install(|| work(&own, &options, &watch));
                let all = made.iter().flatten().map(|l| l.proposal.clone());
                let all: Vec<Proposal> = all.collect();
                let found = |all| Found { all, layers: own.layers.clone() };
                if send.send(made.map(found)).is_err() {
                    return;
                }
                wake();
                if !all.is_empty()
                    && !routing.is_stopped()
                    && send_tried.send(try_all(&own, all, &compute, &routing).map(found)).is_ok()
                {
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
            return self.look_at_trial();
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
        let trial = self.layouts.running.take().and_then(|mut r| r.trial.take());
        match made {
            Err(e) => self.tell(format!("The parts could not be placed: {e}"), true),
            Ok(found) if found.all.is_empty() => {
                self.tell("There is nothing that may move".to_owned(), false);
            }
            Ok(Found { all, layers }) => {
                let choice = Choice {
                    version: 0,
                    all,
                    layers,
                    unmet: Vec::new(),
                    on_others: Vec::new(),
                    chosen: 0,
                    is_picked: false,
                    with_tracks: self.layouts.gets_tracks,
                    trial,
                };
                self.take_layout(choice, false);
                self.run(Command::Fit);
            }
        }
    }

    /// Takes what the router found for the layouts. The best one comes to the top, and onto the
    /// board if nobody has chosen another.
    fn look_at_trial(&mut self) {
        if self.has_hands_full() {
            return;
        }
        let Some(choice) = &mut self.layouts.choice else { return };
        let Some(trial) = &choice.trial else { return };
        let tried = match trial.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("this program has a fault there".to_owned()),
            Ok(tried) => tried.map_err(|e| e.to_string()),
        };
        choice.trial = None;
        let all = match tried {
            Ok(found) => found.all,
            Err(e) => return self.tell(format!("The layouts could not be routed: {e}"), true),
        };
        let Some(mut choice) = self.layouts.choice.take() else { return };
        let before = &choice.all[choice.chosen].proposal;
        let same = all.iter().position(|l| is_same(&l.proposal, before)).unwrap_or(0);
        choice.chosen = if choice.is_picked { same } else { 0 };
        choice.all = all;
        if !choice.with_tracks && choice.chosen == same {
            self.layouts.choice = Some(choice);
            return;
        }
        let is_other = choice.chosen != same;
        self.take_layout(choice, true);
        if is_other {
            self.run(Command::Fit);
        }
    }

    /// Whether the tracks of the layout on the board are known, but not on it. Then they come.
    pub(crate) fn take_known_tracks(&mut self) -> bool {
        let is_known = |c: &mut Choice| !c.with_tracks && c.all[c.chosen].routed.is_some();
        let Some(mut choice) = self.layouts.choice.take_if(is_known) else {
            // The router is wanted for this one alone now.
            if let Some(choice) = &mut self.layouts.choice {
                choice.trial = None;
            }
            return false;
        };
        choice.with_tracks = true;
        self.take_layout(choice, true);
        true
    }

    /// Goes on with one of the layouts, in place of the one before.
    fn take_layout(&mut self, mut choice: Choice, instead: bool) {
        self.drop_tool();
        if instead {
            self.run(Command::Undo);
        }
        let Some(doc) = &mut self.doc else { return };
        let old = Board::clone(&doc.board);
        doc.take_board(choice.board().clone().in_place_of(old, "Place parts"));
        choice.version = doc.versions.now();
        let moved: Vec<NodeId> = choice.proposal().moves.iter().map(|m| m.node).collect();
        let unmet = ecad_arrange::wish::misplaced(&doc.board).into_iter();
        let name = |n: NodeId| doc.board.footprints.iter().find(|f| f.node == n);
        let names = unmet.filter(|b| moved.contains(&b.node)).filter_map(|b| name(b.node));
        choice.unmet = names.map(|f| f.reference().to_owned()).collect();
        let names = choice.proposal().on_others.iter().filter_map(|n| name(*n));
        choice.on_others = names.map(|f| f.reference().to_owned()).collect();
        self.layouts.choice = Some(choice);
        self.after_change();
        self.notice = None;
    }

    /// Puts away what is said about finished work at the side. Says whether there was something.
    pub(crate) fn close_results(&mut self) -> bool {
        if self.has_selection() || self.on_schematic() {
            return false;
        }
        // Tracks that are still being looked for would be lost.
        let layout = self.layouts.choice.take_if(|c| c.trial.is_none());
        layout.is_some() | self.auto.outcome.take().is_some()
    }

    /// Takes another of the layouts, if there are so many.
    pub fn choose_layout(&mut self, i: usize) {
        if let Some(mut choice) = self.layouts.choice.take_if(|c| i < c.all.len()) {
            (choice.chosen, choice.is_picked) = (i, true);
            self.take_layout(choice, true);
            self.run(Command::Fit);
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
        let head = match (choice.all.len(), choice.proposal().moves.len()) {
            (2.., _) => "Choose a layout".to_owned(),
            (_, 1) if !self.layouts.gets_tracks => "1 part is placed".to_owned(),
            (_, n) if !self.layouts.gets_tracks => format!("{n} parts are placed"),
            _ => "All parts are placed".to_owned(),
        };
        self.ui.text(row, Side::Left, &head, title);
        let (keys, is_all) = (self.keys_for(Command::Arrange), self.layouts.gets_tracks);
        let mut said = Vec::new();
        for (names, what) in
            [(&choice.unmet, "No room"), (&choice.on_others, "Something is in the way")]
        {
            let names = names.join(", ");
            match is_all {
                _ if names.is_empty() => {}
                true => said.push(format!("{what} where they are wanted: {names}")),
                false => said.push(format!(
                    "{what} for {names} at that place while the others stay. {keys} places all anew."
                )),
            }
        }
        for words in said {
            let warning = text(theme::SMALL, theme::WARNING);
            for line in self.ui.wrapped(&words, rest.w, 3, warning) {
                self.ui.text(rest.cut_top(STEP), Side::Left, &line, warning);
            }
        }
        let words = choice.layers.as_deref().map(|l| self.ui.wrapped(l, rest.w, 3, quiet));
        for line in words.iter().flatten() {
            self.ui.text(rest.cut_top(STEP), Side::Left, line, quiet);
        }
        rest.cut_top(8.0);
        let mut switch = false;
        if let Some(trial) = &choice.trial {
            let (done, total) = trial.watch.progress();
            let mut row = rest.cut_top(20.0);
            if total > 0 {
                let part = format!("{} %", 100 * done.min(total) / total);
                self.ui.text(row.cut_right(40.0), Side::Right, &part, quiet);
            }
            self.ui.text(row, Side::Left, "Finding the tracks", quiet);
            let line = rest.cut_top(4.0);
            self.ui.fill(line, 2.0, theme::PRESSED);
            let part = done as f32 / total.max(1) as f32;
            self.ui.fill(Area { w: line.w * part.min(1.0), ..line }, 2.0, self.ui.light);
            rest.cut_top(8.0);
        } else if choice.all[choice.chosen].routed.is_some() {
            let row = rest.cut_top(24.0);
            switch = self.ui.check("with tracks", row, "With its tracks", choice.with_tracks);
            rest.cut_top(8.0);
        }
        let (mut pick, mut go) = (None, None);
        let place = Area { x: area.x, w: area.w, ..rest };
        let doc = self.doc.as_ref();
        self.ui.scrolled("layouts", place, |ui, at| {
            let mut y = at.y;
            for (i, l) in choice.all.iter().enumerate() {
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
                let made = l.routed.as_ref().map_or(&l.placed, |r| &r.made);
                if let Some(mini) = &made.mini {
                    mini.draw(ui, inner.cut_left(116.0));
                }
                inner.cut_left(12.0);
                inner.cut_top(12.0);
                let [w, h] = l.size;
                let size = format!("{w:.0} × {h:.0} mm");
                let name = text(theme::BODY, theme::TEXT).medium();
                ui.text(inner.cut_top(20.0), Side::Left, &size, name);
                let warning = text(theme::SMALL, theme::WARNING);
                if let Some(r) = &l.routed {
                    let (words, style) = match r.open {
                        0 => (format!("All {} connected", r.wanted), quiet),
                        n => (format!("{n} of {} open", r.wanted), warning),
                    };
                    ui.text(inner.cut_top(STEP), Side::Left, &words, style);
                    let vias = if r.vias == 1 { "via" } else { "vias" };
                    let words = format!("{:.0} mm, {} {vias}", r.length, r.vias);
                    ui.text(inner.cut_top(STEP), Side::Left, &words, quiet);
                } else {
                    let track = format!("About {:.0} mm of track", l.proposal.report.length);
                    ui.text(inner.cut_top(STEP), Side::Left, &track, quiet);
                }
                let bad = l.proposal.no_room.len();
                if bad > 0 {
                    let words = format!("{bad} without room");
                    ui.text(inner.cut_top(STEP), Side::Left, &words, warning);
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
        } else if switch {
            if let Some(mut choice) = self.layouts.choice.take() {
                choice.with_tracks = !choice.with_tracks;
                self.take_layout(choice, true);
            }
        } else if let Some(i) = pick {
            self.choose_layout(i);
        } else if let Some(targets) = go {
            self.go_to_all(targets.into_iter().map(Goal::Here).collect());
        }
    }
}
