//! Lays all the tracks that a board still needs, in the background.

use crate::app::App;
use crate::theme;
use crate::ui::{Area, Side, id, text};
use ecad_autoroute::{Open, Why, loose_copper, route, strip};
use ecad_board::{Board, EditError};
use ecad_compute::Watch;
use ecad_geom::Rect;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// Room around a connection that is shown, in nanometres.
const AROUND: i32 = 3_000_000;
const STEP: f32 = 19.0;

struct Found {
    board: Board,
    open: Vec<Open>,
    wanted: usize,
    /// Millimetres of track.
    length: f64,
    vias: usize,
    took: Duration,
}

/// What came out of it.
pub struct Outcome {
    /// Shown until the board changes.
    version: usize,
    pub open: Vec<Open>,
    pub wanted: usize,
    length: f64,
    vias: usize,
    took: Duration,
    stopped: bool,
    /// The one that was gone to last.
    shown: Option<usize>,
}

struct Running {
    /// The board as it was then.
    board: Weak<Board>,
    watch: Arc<Watch>,
    since: Instant,
    result: Receiver<Result<Found, EditError>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.watch.stop();
    }
}

#[derive(Default)]
pub struct Auto {
    /// It begins once the copper areas are as they will be. `true` takes the old tracks off.
    due: Option<bool>,
    running: Option<Running>,
    pub outcome: Option<Outcome>,
}

impl Auto {
    pub fn is_busy(&self) -> bool {
        self.due.is_some() || self.running.is_some()
    }
}

/// Routes a copy of the board. With `again` from the start, without the tracks that it has.
fn work(
    own: Arc<Board>,
    again: bool,
    compute: &ecad_compute::Compute,
    watch: &Watch,
) -> Result<Found, EditError> {
    let start = Instant::now();
    let mut board = Arc::unwrap_or_clone(own);
    let old = if again { loose_copper(&board) } else { Vec::new() };
    let mut bare = board.clone();
    if again {
        strip(&mut bare)?;
    }
    let rules = Rules::load(&bare, &Places::new(&bare));
    let found = route(&bare, &rules, compute, watch);
    board.edit("Route all", |e| {
        e.delete(&old)?;
        found.copper.store(e, &bare.nets)
    })?;
    Ok(Found {
        board,
        length: found.copper.length(),
        vias: found.copper.vias.len(),
        open: found.open,
        wanted: found.wanted as usize,
        took: start.elapsed(),
    })
}

fn time(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 { format!("{s} s") } else { format!("{}:{:02} min", s / 60, s % 60) }
}

impl App {
    /// Begins to lay all tracks, or stops that and keeps what is there.
    pub(crate) fn route_all(&mut self) {
        if let Some(running) = &self.auto.running {
            running.watch.stop();
        } else if !self.take_known_tracks() {
            self.begin_routing(false);
        }
    }

    fn begin_routing(&mut self, again: bool) {
        self.auto = Auto { due: Some(again), ..Auto::default() };
        self.select(Vec::new());
        self.panels = true;
        self.look_at_auto();
    }

    /// Seconds until its progress is to be drawn again.
    pub(crate) fn time_to_count(&self) -> Option<f64> {
        (self.auto.running.is_some() || self.is_matching_all()).then_some(0.1)
    }

    pub(crate) fn look_at_auto(&mut self) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        if self.auto.due.is_some() && !doc.filling.is_busy() {
            let again = self.auto.due.take().unwrap_or_default();
            let (send, result) = channel();
            let (board, watch) = (doc.board.clone(), Arc::new(Watch::default()));
            let running = Running {
                board: Arc::downgrade(&board),
                watch: watch.clone(),
                since: Instant::now(),
                result,
            };
            let (compute, wake) = (self.compute.clone(), self.wake.clone());
            // Its own thread, as the work itself spreads over the pool.
            std::thread::spawn(move || {
                if send.send(work(board, again, &compute, &watch)).is_ok() {
                    wake();
                }
            });
            self.auto.running = Some(running);
            return;
        }
        let Some(running) = &self.auto.running else {
            let version = doc.versions.now();
            if self.auto.outcome.as_ref().is_some_and(|o| o.version != version) {
                self.auto.outcome = None;
            }
            return;
        };
        if !std::ptr::eq(running.board.as_ptr(), Arc::as_ptr(&doc.board)) {
            self.auto.running = None;
            let text = "Routing has stopped, as the board was changed. Shift W begins again";
            return self.tell(text.to_owned(), false);
        }
        // What is being drawn would be lost.
        if self.has_hands_full() {
            return;
        }
        let found = match running.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("this program has a fault there".to_owned()),
            Ok(found) => found.map_err(|e| e.to_string()),
        };
        let Some(running) = self.auto.running.take() else { return };
        let found = match found {
            Ok(found) => found,
            Err(e) => return self.tell(format!("The board could not be routed: {e}"), true),
        };
        let stopped = running.watch.is_stopped();
        drop(running);
        self.drop_tool();
        let Some(doc) = &mut self.doc else { return };
        doc.take_board(found.board);
        self.auto.outcome = Some(Outcome {
            version: doc.versions.now(),
            open: found.open,
            wanted: found.wanted,
            length: found.length,
            vias: found.vias,
            took: found.took,
            stopped,
            shown: None,
        });
        self.after_change();
    }

    /// Whether routing has something to say at the side.
    pub(crate) fn shows_auto(&self) -> bool {
        self.auto.is_busy() || self.auto.outcome.is_some()
    }

    pub(crate) fn auto_panel(&mut self, area: Area) {
        let mut rest = area.inset(theme::PADDING, 10.0);
        let title = text(theme::TITLE, theme::TEXT).semibold();
        let (body, quiet) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        if self.auto.is_busy() {
            let running = self.auto.running.as_ref();
            let (done, total) = running.map_or((0, 0), |r| r.watch.progress());
            self.ui.text(rest.cut_top(26.0), Side::Left, "Routing", title);
            let words = match total {
                0 => "Looking at the board…".to_owned(),
                n => format!("{done} of {n} connections"),
            };
            let mut row = rest.cut_top(22.0);
            let since = running.map_or(Duration::ZERO, |r| r.since.elapsed());
            self.ui.text(row.cut_right(70.0), Side::Right, &time(since), quiet);
            self.ui.text(row, Side::Left, &words, body);
            rest.cut_top(6.0);
            let line = rest.cut_top(4.0);
            self.ui.fill(line, 2.0, theme::PRESSED);
            let part = done as f32 / total.max(1) as f32;
            self.ui.fill(Area { w: line.w * part.min(1.0), ..line }, 2.0, self.ui.light);
            rest.cut_top(14.0);
            let stopping = running.is_some_and(|r| r.watch.is_stopped());
            let label = if stopping { "Stopping…" } else { "Stop and keep these" };
            if self.ui.side_button("stop routing", rest.cut_top(theme::BUTTON), label) {
                self.route_all();
            }
            return;
        }
        let Some(o) = &self.auto.outcome else { return };
        let words = match (o.wanted, o.open.len()) {
            (0, _) => "Nothing to route".to_owned(),
            (_, 0) => "All connected".to_owned(),
            (n, open) => format!("{} of {n} connected", n.saturating_sub(open)),
        };
        self.ui.text(rest.cut_top(26.0), Side::Left, &words, title);
        let facts = match o.wanted {
            0 => "Every pad has its connection already.".to_owned(),
            _ => format!("{:.0} mm of track, {} vias, {}", o.length.abs(), o.vias, time(o.took)),
        };
        self.ui.text(rest.cut_top(22.0), Side::Left, &facts, quiet);
        rest.cut_top(10.0);
        let mut row = rest.cut_top(theme::BUTTON);
        let done = self.ui.main_button("Done", row.cut_left(80.0));
        row.cut_left(8.0);
        let again = self.ui.side_button("route again", row, "Start over, all new");
        rest.cut_top(12.0);

        let mut go = None;
        if !o.open.is_empty() {
            let head = "Still open. A click goes there.";
            self.ui.text(rest.cut_top(22.0), Side::Left, head, quiet);
            let list = Area { x: area.x, w: area.w, ..rest };
            let doc = self.doc.as_ref();
            self.ui.scrolled("open connections", list, |ui, at| {
                for (i, open) in o.open.iter().enumerate() {
                    let h = 2.0 * STEP + 10.0;
                    let area = Area::new(at.x, at.y + i as f32 * h, at.w, h);
                    if area.bottom() < list.y || area.y > list.bottom() {
                        continue;
                    }
                    let r = ui.sense(id(("open connection", i)), area);
                    if o.shown == Some(i) {
                        ui.fill(area, 0.0, theme::PRESSED);
                    } else if r.hovered {
                        ui.fill(area, 0.0, theme::HOVER);
                    }
                    if r.clicked {
                        go = Some(i);
                    }
                    let mut inner = area.inset(theme::PADDING, 5.0);
                    let name = doc.map_or("", |d| d.net_name(open.net));
                    ui.text(inner.cut_top(STEP), Side::Left, name, body);
                    let why = match open.why {
                        Why::NoRoom => "No room between parts and edges",
                        Why::Apart(_) => "The wide gap that the rules ask for leaves no way",
                        Why::Forbidden => "A rule forbids tracks or vias there",
                        Why::Crowded if o.stopped => "Not reached before the stop",
                        Why::Crowded => "No way found past the other tracks",
                    };
                    ui.text(inner, Side::Left, why, quiet);
                }
                o.open.len() as f32 * (2.0 * STEP + 10.0)
            });
        }
        if again {
            self.begin_routing(true);
        } else if done {
            self.auto.outcome = None;
        } else if let Some(i) = go {
            self.show_open(i);
        }
    }

    fn show_open(&mut self, i: usize) {
        let Some(outcome) = &mut self.auto.outcome else { return };
        let Some(open) = outcome.open.get(i) else { return };
        outcome.shown = Some(i);
        let area = Rect::of([open.from, open.to]).grown(AROUND);
        let closest = 60.0 * self.ui.scale as f64 / 1e6;
        self.camera.fly(area, self.insets(), closest);
    }
}
