//! The tool that makes tracks longer, so that their signals arrive together. The shapes are found
//! beside the window, see `matcher.rs`.

use crate::app::{App, STEADY};
use crate::beside::News;
use crate::camera::Point;
use crate::change::{Kept, LONGER};
use crate::document::Document;
use crate::drawing::Drawing;
use crate::facts::Unit;
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::matcher::{Answer, Ask, Change, How, Lane, Pointed, Shown};
use crate::measure;
use crate::routing::{Ghost, step};
use crate::theme;
use crate::ui::{Area, Side, Ui, id, text};
use ecad_board::{Board, EditError, Layer, LayerSet, NetId};
use ecad_geom::Nm;
use ecad_route::{Corners, Pattern, Pointer};
use ecad_scene::Surface;
use ecad_sexpr::NodeId;
use ecad_tune::{Goal, Options, Told, Want};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

/// How long a frame waits for a shape.
const WAIT: Duration = Duration::from_millis(4);
/// Spaces between the legs of a shape, and heights, that are often used.
const SPACES: [Nm; 11] = [
    200_000, 250_000, 300_000, 400_000, 500_000, 600_000, 800_000, 1_000_000, 1_200_000, 1_500_000,
    2_000_000,
];
const HEIGHTS: [Nm; 14] = [
    200_000, 300_000, 400_000, 500_000, 600_000, 800_000, 1_000_000, 1_500_000, 2_000_000,
    3_000_000, 4_000_000, 5_000_000, 7_000_000, 10_000_000,
];
const PATTERNS: [(Pattern, &str); 4] = [
    (Pattern::Auto, "Auto"),
    (Pattern::Accordion, "Accordion"),
    (Pattern::Trombone, "Trombone"),
    (Pattern::Sawtooth, "Sawtooth"),
];
/// Lengths above this are no limits.
const ENDLESS: i64 = i64::MAX / 8;

/// The tool in use.
#[derive(Default)]
pub(crate) struct Matching {
    /// Starts with the tool, and anew after each change.
    lane: Option<Lane>,
    how: How,
    /// Where the pointer was last.
    at: Option<Pointed>,
    /// Where the mouse button went down.
    pressed: Option<(Point, Pointer)>,
    /// A track of the connection that it is about, wherever the pointer is.
    held: Option<NodeId>,
    /// A shape was taken off the board to put it somewhere else.
    taken_up: bool,
    /// The next click says which net others should be as long as.
    picks: bool,
    /// All that has to have a certain length.
    all: Option<Vec<Want>>,
    shown: Option<Shown>,
    /// How long the net is that others should be like.
    like: Option<i64>,
    /// Items of the board that are not in their place now, in order.
    hidden: Vec<u32>,
    /// A length that is being typed.
    typing: Option<Line>,
    everything: Option<Everything>,
}

/// Matches all lengths on a copy of the board, in the background.
struct Everything {
    /// The board as it was then.
    board: Weak<Board>,
    since: Instant,
    result: Receiver<Result<(Board, Vec<Told>), EditError>>,
}

/// What was pressed in the panel.
enum Pressed {
    Close,
    Goal(Goal),
    Type,
    Pick,
    Pattern(Pattern),
    Corners(Corners),
    Space(Option<bool>),
    Height(Option<bool>),
    Push(bool),
    /// Goes to this one of all.
    Go(usize),
    Next,
    /// Puts down what is shown.
    Put,
    Everything,
}

impl Matching {
    /// Forgets what is begun.
    pub fn clear(&mut self) {
        let old = std::mem::take(self);
        let Matching { how, at, picks, all, like, .. } = old;
        *self = Matching { how, at, picks, all, like, ..Matching::default() };
    }

    /// Whether something would be lost with a change from elsewhere.
    pub fn is_busy(&self) -> bool {
        self.taken_up || self.pressed.is_some() || self.typing.is_some()
    }

    /// Whether it is about one connection and all others don't matter now.
    pub fn is_focused(&self) -> bool {
        self.held.is_some() && self.shown.is_some()
    }

    fn is_due(&self) -> bool {
        self.lane.as_ref().is_some_and(|l| !l.waiting().is_empty()) || self.all.is_none()
    }

    pub fn ghost(&self) -> Ghost<'_> {
        let shown = self.shown.as_ref();
        let (head, pushed) = (shown.map(|s| &s.head), shown.map(|s| &s.pushed));
        Ghost { head, pushed, hidden: &self.hidden, is_ok: true, is_on: shown.is_some() }
    }
}

/// A length or a time as people read it.
fn say(value: i64, is_time: bool, unit: Unit) -> String {
    if is_time {
        // From attoseconds.
        return format!("{:.1} ps", value as f64 / 1e6);
    }
    unit.length((value as f64 / 1e3).round() * 1e3)
}

/// Such as `33 to 34 mm`.
fn range(want: &Want, unit: Unit) -> String {
    let say = |v: i64| say(v, want.is_time, unit);
    match (want.least > 0, want.most < ENDLESS) {
        (true, true) if want.most - want.least < 100_000 => {
            say(i64::midpoint(want.least, want.most))
        }
        (true, true) => {
            let (least, most) = (say(want.least), say(want.most));
            let bare = least.rsplit_once(' ').map_or(&*least, |w| w.0);
            format!("{bare} to {most}")
        }
        (true, false) => format!("at least {}", say(want.least)),
        (false, true) => format!("at most {}", say(want.most)),
        (false, false) => "any length".to_owned(),
    }
}

/// How far off a connection is.
fn off(want: &Want, length: i64) -> i64 {
    match length {
        l if l < want.least => l - want.least,
        l if l > want.most => l - want.most,
        _ => 0,
    }
}

impl Shown {
    /// The line that is furthest from what it should be.
    fn worst(&self) -> Option<&(Want, i64)> {
        self.lines.iter().max_by_key(|(want, _)| off(want, want.length).abs())
    }

    fn is_open(&self) -> bool {
        self.lines.iter().any(|l| l.0.is_open)
    }

    /// Whether all would be right with what is shown.
    fn gets_right(&self) -> bool {
        self.lines.iter().all(|(want, length)| want.allows(*length))
    }

    /// In a few words what is wrong and what a click does.
    fn state(&self, unit: Unit) -> String {
        let Some((want, after)) = self.worst() else { return String::new() };
        let size = |v: i64| say(v, want.is_time, unit);
        let wrong = off(want, want.length);
        match () {
            _ if self.is_open() => "Not connected all the way yet".to_owned(),
            _ if !self.has_goal => "Nothing says how long it should be".to_owned(),
            _ if wrong == 0 => "Right".to_owned(),
            _ if wrong > 0 && self.has > 0 => format!("{} too long, with a shape", size(wrong)),
            _ if wrong > 0 => format!("{} too long, it needs a shorter way", size(wrong)),
            _ if self.is_on_shape => format!("{} too short", size(-wrong)),
            _ if self.new == 0 => format!("{} too short, and no room here", size(-wrong)),
            _ if self.gets_right() => format!("{} too short, and fits here", size(-wrong)),
            _ => format!(
                "{} of {} fit here",
                size(after - want.length),
                size(want.best - want.length)
            ),
        }
    }

    /// The same for beside the pointer, and whether it is good.
    fn tag(&self, unit: Unit) -> (String, bool) {
        let Some((want, after)) = self.worst() else { return (String::new(), true) };
        let size = |v: i64| say(v, want.is_time, unit);
        let wrong = off(want, want.length);
        match () {
            _ if self.is_open() => ("Not connected yet".to_owned(), false),
            _ if !self.has_goal => (size(want.length), true),
            _ if wrong == 0 => (format!("{}, right", size(want.length)), true),
            _ if wrong > 0 => (format!("{} too long", size(wrong)), false),
            _ if self.is_on_shape => (format!("{} too short", size(-wrong)), false),
            _ if self.new == 0 => (format!("No room, {} too short", size(-wrong)), false),
            _ if self.gets_right() => (format!("+{}", size(after - want.length)), true),
            _ => {
                let (fits, needed) = (size(after - want.length), size(want.best - want.length));
                (format!("Only {fits} of {needed}"), false)
            }
        }
    }
}

impl App {
    pub(crate) fn matching(&self) -> Option<&Matching> {
        self.drawing.as_ref()?.matching.as_ref()
    }

    fn matching_mut(&mut self) -> Option<&mut Matching> {
        self.drawing.as_mut()?.matching.as_mut()
    }

    /// Whether a length is being typed.
    pub(crate) fn types_length(&self) -> bool {
        self.matching().is_some_and(|m| m.typing.is_some())
    }

    /// Whether something is still being looked for.
    pub(crate) fn is_matching(&self) -> bool {
        self.matching().is_some_and(Matching::is_due) || self.is_matching_all()
    }

    pub(crate) fn is_matching_all(&self) -> bool {
        self.matching().is_some_and(|m| m.everything.is_some())
    }

    /// Takes up the tool, or puts it away.
    pub(crate) fn take_lengths(&mut self) {
        if self.matching().is_some() {
            self.drop_tool();
            return;
        }
        self.drop_tool();
        self.select(Vec::new());
        self.hover(None);
        self.drag = None;
        let how = self.habits.longer.clone();
        self.drawing = Some(Drawing::matching(Matching { how, ..Matching::default() }));
        self.panels = true;
        if let Some(p) = self.pointer.filter(|_| !self.over_ui()) {
            self.match_to(p);
        }
        self.begin_matcher();
    }

    /// Takes over what is left of the tool when it goes away.
    pub(crate) fn end_matching(&mut self, m: &Matching) {
        if m.taken_up {
            self.undo_or_redo(true);
        }
        self.changed.all();
    }

    /// Puts a shape back that was taken up. Gives `false` if there is none.
    pub(crate) fn put_back(&mut self) -> bool {
        let up = self.matching().is_some_and(|m| m.taken_up);
        if up {
            // This also lets go of it.
            self.undo_or_redo(true);
        }
        up
    }

    /// The board changes in a moment or has changed, so what is known about it is found anew.
    fn begin_matcher(&mut self) {
        let Some(doc) = &self.doc else { return };
        let Some(m) = self.drawing.as_mut().and_then(|d| d.matching.as_mut()) else { return };
        if m.lane.is_some() {
            return;
        }
        let mut lane = Lane::tune(doc.board.clone(), m.how.clone(), self.wake.clone());
        if let Some(at) = &mut m.at {
            at.held = m.held;
            lane.ask(Ask::To(*at));
        }
        m.lane = Some(lane);
    }

    fn ask_matcher(&mut self, ask: Ask) {
        self.begin_matcher();
        if let Some(lane) = self.matching_mut().and_then(|m| m.lane.as_mut()) {
            lane.ask(ask);
        }
    }

    /// The pointer as it is needed to find a track.
    fn match_aim(&self, p: Point) -> Option<Pointer> {
        let side = if self.camera.flipped() { Layer::B_CU } else { Layer::F_CU };
        let layer = match self.doc.as_ref()?.active {
            Some(Surface::Layer(l)) if l.is_copper() => l,
            _ => side,
        };
        Some(Pointer { grid: None, snaps: true, ..self.pointer_on(layer, p)? })
    }

    /// What is pointed at, with the stretch that is being marked.
    fn pointed(&self, p: Point) -> Option<Pointed> {
        let at = self.match_aim(p)?;
        let m = self.matching()?;
        let steady = STEADY * self.ui.scale as f64;
        let from = m.pressed.filter(|(q, _)| (p[0] - q[0]).hypot(p[1] - q[1]) > steady);
        Some(Pointed { at, from: from.map(|f| f.1), held: m.held })
    }

    /// Follows the pointer.
    pub(crate) fn match_to(&mut self, p: Point) {
        let at = self.pointed(p);
        let Some(m) = self.matching_mut().filter(|m| m.at != at && !m.picks) else { return };
        m.at = at;
        if let Some(at) = at {
            self.ask_matcher(Ask::To(at));
        }
    }

    pub(crate) fn match_down(&mut self, p: Point) {
        let Some(at) = self.match_aim(p) else { return };
        let Some(d) = &mut self.drawing else { return };
        d.held = true;
        if let Some(m) = &mut d.matching {
            m.pressed = Some((p, at));
        }
    }

    pub(crate) fn match_up(&mut self) {
        let at = self.pointer.and_then(|p| Some((p, self.pointed(p)?)));
        let shift = self.ui.input.mods.shift;
        let Some(d) = self.drawing.as_mut().filter(|d| d.held) else { return };
        d.held = false;
        let Some(m) = &mut d.matching else { return };
        m.pressed = None;
        let Some((p, at)) = at else { return };
        if m.picks || shift && at.from.is_none() {
            return self.match_like(p);
        }
        m.at = Some(at);
        self.ask_matcher(Ask::Click(at));
    }

    /// Makes others as long as the track at a place.
    fn match_like(&mut self, p: Point) {
        let net = self.doc.as_ref().and_then(|doc| {
            let mut nets = self.pick(p).into_iter().map(|t| doc.net_of(t));
            nets.find(|&n| n != NetId::NONE && doc.board.tracks.iter().any(|t| t.net == n))
        });
        match net {
            Some(net) => self.match_goal(Goal::Like(net)),
            None => {
                self.tell("Click on the track that others should be as long as".to_owned(), false)
            }
        }
    }

    fn match_goal(&mut self, goal: Goal) {
        if let Some(m) = self.matching_mut() {
            (m.picks, m.typing) = (false, None);
        }
        self.match_with(|how| how.goal = goal);
    }

    /// Changes how shapes are made.
    fn match_with(&mut self, change: impl FnOnce(&mut How)) {
        let Some(m) = self.matching_mut() else { return };
        change(&mut m.how);
        let how = m.how.clone();
        // What was asked for one board says nothing about the next one.
        self.habits.longer = How { goal: Goal::Rules, ..how.clone() };
        self.ask_matcher(Ask::Use(how));
    }

    /// Takes the next larger or smaller space, or the one that fits the track.
    fn match_space(&mut self, larger: Option<bool>) {
        let now = self
            .matching()
            .and_then(|m| m.how.tuning.space.or(m.shown.as_ref()?.sizes.map(|s| s.0)));
        let next = larger.map(|l| step(&SPACES, now.unwrap_or(SPACES[4]), l));
        if next != Some(None) {
            self.match_with(|how| how.tuning.space = next.flatten());
        }
    }

    fn match_height(&mut self, larger: Option<bool>) {
        let now = self
            .matching()
            .and_then(|m| m.how.tuning.height.or(m.shown.as_ref()?.sizes.map(|s| s.1)));
        let next = larger.map(|l| step(&HEIGHTS, now.unwrap_or(HEIGHTS[6]), l));
        if next != Some(None) {
            self.match_with(|how| how.tuning.height = next.flatten());
        }
    }

    /// Gives `false` for keys that mean nothing here.
    pub(crate) fn match_key(&mut self, key: Key) -> bool {
        let (shift, alt) = (self.ui.input.mods.shift, self.ui.input.mods.alt);
        let Some(m) = self.matching_mut() else { return false };
        match key {
            Key::Escape if m.picks => m.picks = false,
            Key::Escape if m.taken_up => drop(self.put_back()),
            Key::Escape if m.held.is_some() => self.match_only(None),
            Key::Escape => drop(self.drop_tool()),
            _ if alt => return false,
            Key::Letter(c @ '0'..='9') => {
                let mut line = Line::default();
                line.insert(&c.to_string());
                (m.typing, m.picks) = (Some(line), false);
                self.panels = true;
            }
            Key::Enter => {
                let Some(at) = m.at else { return true };
                self.ask_matcher(Ask::Click(at));
            }
            Key::Backspace | Key::Delete => {
                let Some(at) = m.at else { return true };
                self.ask_matcher(Ask::TakeOff(at));
            }
            Key::Letter('s') => {
                let now = PATTERNS.iter().position(|p| p.0 == m.how.tuning.pattern).unwrap_or(0);
                let next = PATTERNS[(now + 1) % PATTERNS.len()].0;
                self.match_with(|how| how.tuning.pattern = next);
            }
            Key::Letter('w') => self.match_space(Some(!shift)),
            Key::Letter('.') => self.match_height(Some(true)),
            Key::Letter(',') => self.match_height(Some(false)),
            Key::Letter('p') => self.match_with(|how| how.pushes = !how.pushes),
            Key::Letter('j') => self.match_next(),
            _ => return false,
        }
        true
    }

    /// Goes on with this connection wherever the pointer is, or with what the pointer is on.
    fn match_only(&mut self, node: Option<NodeId>) {
        let Some(m) = self.matching_mut() else { return };
        m.held = node;
        let Some(at) = &mut m.at else { return };
        at.held = node;
        let at = *at;
        self.ask_matcher(Ask::To(at));
    }

    /// Goes to the next connection that is not as long as it should be.
    fn match_next(&mut self) {
        let Some(m) = self.matching() else { return };
        let wrong = m.wrong();
        let now = wrong.iter().position(|&i| m.is_held(i));
        match wrong.get(now.map_or(0, |n| (n + 1) % wrong.len())) {
            Some(&next) => self.match_go(next),
            None => self.tell("Nothing here is too short or too long".to_owned(), false),
        }
    }

    /// Shows one of all connections, and holds on to it.
    fn match_go(&mut self, i: usize) {
        self.put_back();
        let (Some(m), Some(doc)) = (self.matching(), &self.doc) else { return };
        let Some(want) = m.all.as_ref().and_then(|a| a.get(i)) else { return };
        let own = |n: &&NodeId| doc.board.tracks.iter().any(|t| t.node == **n);
        let Some(&node) = want.items.iter().find(own) else { return };
        let items: Vec<Kept> = want.items.iter().map(|&n| Kept::Node(n)).collect();
        let area = doc.bounds_of(&doc.found(&items));
        // The first shape is near its middle, until the pointer comes back to the board.
        let long = doc.board.tracks.iter().filter(|t| want.items.contains(&t.node));
        let long = long.max_by(|a, b| a.start.distance(a.end).total_cmp(&b.start.distance(b.end)));
        let middle = long.map(|t| crate::change::middle(ecad_geom::Rect::of([t.start, t.end])));
        let at = Pointer {
            at: middle.unwrap_or_default(),
            reach: 0,
            grid: None,
            snaps: true,
            layer: Layer::F_CU,
            shown: LayerSet::ALL_COPPER,
        };
        let at = Pointed { at, from: None, held: Some(node) };
        if let Some(m) = self.matching_mut() {
            (m.held, m.at, m.picks) = (Some(node), Some(at), false);
        }
        self.zoom_to(area);
        self.ask_matcher(Ask::To(at));
    }

    /// Takes over what was found out. Waits a moment for it, so that the shape is where the
    /// pointer is.
    pub(crate) fn hear_matcher(&mut self) {
        if self.matching().is_none() {
            return;
        }
        self.begin_matcher();
        self.hear_everything();
        let until = Instant::now() + WAIT;
        let mut heard = false;
        while let Some(lane) = self.matching_mut().and_then(|m| m.lane.as_mut()) {
            match lane.hear(until) {
                Ok(News::Now(a, _)) => self.take_match(a),
                Ok(News::Done(change, _)) => self.put_match(change),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    self.drop_tool();
                    self.tell("Matching lengths stopped unexpectedly".to_owned(), true);
                }
            }
            heard = true;
        }
        if heard {
            self.pass(0.0);
        }
    }

    fn take_match(&mut self, a: Answer) {
        let unit = self.unit;
        let Some(doc) = &self.doc else { return };
        let Some(m) = self.drawing.as_mut().and_then(|d| d.matching.as_mut()) else { return };
        if let Some(all) = a.all {
            // Only the list. What there is to see comes with the next one.
            m.all = Some(all);
            return;
        }
        let places = a.shown.iter().flat_map(|s| &s.hidden);
        let mut hidden: Vec<u32> = places.filter_map(|&p| doc.item_of(p)).collect();
        hidden.sort_unstable();
        self.changed.hidden |= hidden != m.hidden;
        (self.changed.selection, self.changed.hover) = (true, true);
        (m.shown, m.hidden, m.like) = (a.shown, hidden, a.like);
        if a.refuses {
            let why = match &m.shown {
                None => "Point at a track, a via or a pad".to_owned(),
                Some(s) if !s.has_goal => {
                    "Nothing says how long this should be. Type a length, or Shift click on a track \
                     that it should be as long as"
                        .to_owned()
                }
                Some(s) => s.state(unit),
            };
            self.tell(why, false);
        }
    }

    /// Puts a shape on the board, or takes one off.
    fn put_match(&mut self, change: Change) {
        let is_pressed = self.drawing.as_ref().is_some_and(|d| d.held);
        let Some(m) = self.matching_mut() else { return };
        let (before, along) = (m.lane.take(), m.taken_up);
        let mut held = None;
        match change {
            Change::Put(found) => {
                // It is where it should be now.
                m.taken_up = false;
                m.count_as_done();
                let Some(doc) = &mut self.doc else { return };
                let done = doc.put_shapes(&found, along);
                if let Err(e) = done {
                    self.tell(format!("The shape could not be laid: {e}"), true);
                }
                self.after_change();
            }
            Change::Off { shape, taken_up } => {
                let is_whole = self.doc.as_ref().is_some_and(|d| shape.lines(&d.board).is_some());
                if !is_whole {
                    let words =
                        "The tracks of this shape were changed by hand. Undo that, or delete them";
                    self.tell(words.to_owned(), false);
                } else {
                    let mut new = Vec::new();
                    self.change(LONGER, |e| {
                        new = shape.take_off(e)?;
                        Ok(Some(Vec::new()))
                    });
                    held = new.first().copied().filter(|_| taken_up);
                }
            }
        }
        // A click that began before the board changed still counts.
        self.drawing.iter_mut().for_each(|d| d.held = is_pressed);
        let Some(m) = self.matching_mut() else { return };
        (m.held, m.taken_up) = (held, held.is_some());
        self.begin_matcher();
        // The next thread does what the one before did not get to.
        for ask in before.iter().flat_map(|l| l.waiting().clone()) {
            let now = |at: Pointed| Pointed { held, ..at };
            self.ask_matcher(match ask {
                Ask::To(at) => Ask::To(now(at)),
                Ask::Click(at) => Ask::Click(now(at)),
                Ask::TakeOff(at) => Ask::TakeOff(now(at)),
                // It began with this.
                Ask::Use(_) => continue,
            });
        }
    }

    // All at once

    /// Begins to match the lengths of all connections by the rules.
    pub fn match_everything(&mut self) {
        self.put_back();
        let Some(doc) = &self.doc else { return };
        let Some(m) = self.drawing.as_mut().and_then(|d| d.matching.as_mut()) else { return };
        if m.everything.is_some() {
            return;
        }
        let (own, wake) = (doc.board.clone(), self.wake.clone());
        let (send, result) = channel();
        let options = Options { tuning: m.how.tuning.clone(), ..Options::default() };
        m.everything =
            Some(Everything { board: Arc::downgrade(&own), since: Instant::now(), result });
        std::thread::spawn(move || {
            let mut board = Arc::unwrap_or_clone(own);
            let done = ecad_tune::tune(&mut board, &ecad_tune::Ask::Rules, &options);
            if send.send(done.map(|d| (board, d.all))).is_ok() {
                wake();
            }
        });
    }

    fn hear_everything(&mut self) {
        let (busy, doc) = (self.has_hands_full(), self.doc.as_ref());
        let Some(running) = self.matching().and_then(|m| m.everything.as_ref()) else { return };
        let is_same =
            doc.is_some_and(|d| std::ptr::eq(running.board.as_ptr(), Arc::as_ptr(&d.board)));
        let result = match running.result.try_recv() {
            _ if !is_same => None,
            _ if busy => return,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Some(Err("this program has a fault there".to_owned()))
            }
            Ok(done) => Some(done.map_err(|e| e.to_string())),
        };
        if let Some(m) = self.matching_mut() {
            m.everything = None;
        }
        match result {
            None => self
                .tell("The board was changed, so its lengths were not matched".to_owned(), false),
            Some(Err(e)) => self.tell(format!("The lengths could not be matched: {e}"), true),
            Some(Ok((board, all))) => {
                if let Some(doc) = &mut self.doc {
                    doc.take_board(board);
                }
                self.after_change();
                let right = all.iter().filter(|t| t.is_good() && !t.want.is_open).count();
                let words = if right == all.len() {
                    format!("All {right} connections are as long as they should be")
                } else {
                    format!("{right} of {} connections are as long as they should be", all.len())
                };
                self.tell(words, false);
            }
        }
    }

    // What is seen

    /// Says beside the pointer how much is missing.
    pub(crate) fn match_mark(&mut self) {
        let unit = self.unit;
        let Some(m) = self.matching() else { return };
        let (Some(shown), Some(p)) = (&m.shown, self.pointer.filter(|_| !self.over_ui())) else {
            return;
        };
        let (words, is_good) = shown.tag(unit);
        let k = self.ui.scale;
        let [x, y] = p.map(|v| v as f32 / k);
        let color = if is_good { theme::TEXT } else { theme::WARNING };
        let style = text(theme::SMALL, color).medium();
        let label = Area::new(x + 14.0, y + 14.0, self.ui.width(&words, style) + 12.0, 20.0);
        self.ui.fill(label, theme::SMALL_RADIUS, theme::PANEL);
        self.ui.text(label, Side::Center, &words, style);
    }

    /// What the foot says about the tool.
    pub fn match_note(&self) -> String {
        let Some(m) = self.matching() else { return String::new() };
        if m.picks {
            return "Click on the track that others should be as long as   Esc cancels".to_owned();
        }
        if m.all.is_none() {
            return "Measuring the tracks…".to_owned();
        }
        let Some(s) = &m.shown else {
            return "Lengths   Point at a track   Type a length, or Shift click on a track to copy it"
                .to_owned();
        };
        let words = match () {
            _ if m.taken_up && s.new > 0 => "Click puts it down   S other shape   Esc puts it back",
            _ if m.taken_up => "No room here, point somewhere else   Esc puts it back",
            _ if s.is_on_shape => "Click takes this shape up, Del takes it off",
            _ if s.new > 0 => {
                "Click puts it down, or drag along a stretch   S other shape   P push others"
            }
            _ if s.is_open() => "Connect it first",
            _ if !s.has_goal => {
                "Type a length, or Shift click on a track that it should be as long as"
            }
            _ if s.gets_right() => "As long as it should be",
            _ if s.has > 0 => "Click on its shape to take it up",
            _ => "Point somewhere else on it   P push others   S other shape",
        };
        words.to_owned()
    }

    /// Hands what was typed to the field.
    fn match_typed(&mut self) {
        if !self.types_length() || self.ui.blocked {
            return;
        }
        let typed = std::mem::take(&mut self.ui.input.text);
        let keys = std::mem::take(&mut self.ui.input.keys);
        let mods = self.ui.input.mods;
        if let Some(line) =
            self.matching_mut().and_then(|m| m.typing.as_mut()).filter(|_| !typed.is_empty())
        {
            line.insert(&typed);
        }
        for key in keys {
            let Some(m) = self.matching_mut() else { return };
            match key {
                Key::Escape => m.typing = None,
                Key::Enter | Key::Tab => self.settle_length(),
                key => {
                    if let Some(line) = &mut m.typing {
                        line.key(key, mods);
                    }
                }
            }
        }
    }

    /// Takes the length that was typed. Nothing means by the rules.
    fn settle_length(&mut self) {
        let unit = self.unit;
        let Some(line) = self.matching_mut().and_then(|m| m.typing.take()) else { return };
        let words = line.text().trim();
        match measure::length(words, unit) {
            _ if words.is_empty() => self.match_goal(Goal::Rules),
            Some(to) if to > 0 => self.match_goal(Goal::Length(to)),
            _ => {
                self.tell(format!("\u{201c}{words}\u{201d} is not a length, such as 25.4 mm"), true)
            }
        }
    }

    /// The connection under the pointer, and what can be chosen, at the side.
    pub(crate) fn lengths_panel(&mut self, area: Area) {
        self.match_typed();
        let (Some(m), Some(doc)) =
            (&mut self.drawing.as_mut().and_then(|d| d.matching.as_mut()), &self.doc)
        else {
            return;
        };
        let mut typing = m.typing.take();
        let was_typing = typing.is_some();
        let mut pressed = None;
        let mut rest = area;
        let head = rest.cut_top(36.0);
        let close = Area::new(area.right() - 36.0, head.y + 5.0, 28.0, 28.0);
        let kind = Area { y: head.y + 10.0, h: 18.0, ..head.inset(theme::PADDING, 0.0) };
        self.ui.text(kind, Side::Left, "Lengths", text(theme::SMALL, theme::QUIET));
        if self.ui.icon_button("no lengths", close, Icon::Close, false) {
            pressed = Some(Pressed::Close);
        }
        self.ui.scrolled("lengths", rest, |ui, at| {
            let mut view = View { ui, unit: self.unit, doc, m, rest: Area { h: f32::MAX, ..at } };
            let more = view.connection().or(view.everything()).or(view.goal(&mut typing));
            let more = more.or(view.shape()).or(view.list(area));
            pressed = more.or(pressed.take());
            view.rest.y - at.y
        });
        m.typing = typing;
        let has_settled = was_typing && m.typing.is_some() && self.ui.input.pressed.is_some();
        if has_settled && !self.ui.hovers(area) {
            self.settle_length();
        }
        match pressed {
            None => {}
            Some(Pressed::Close) => drop(self.drop_tool()),
            Some(Pressed::Goal(goal)) => self.match_goal(goal),
            Some(Pressed::Type) => {
                let bare = |m: &Matching| match m.how.goal {
                    Goal::Length(to) => {
                        let words = self.unit.length(f64::from(to));
                        words.split(' ').next().unwrap_or("").to_owned()
                    }
                    _ => String::new(),
                };
                let line = self.matching().map(|m| Line::new(bare(m)));
                if let Some(m) = self.matching_mut() {
                    (m.typing, m.picks) = (line, false);
                }
            }
            Some(Pressed::Pick) => {
                if let Some(m) = self.matching_mut() {
                    m.picks = !m.picks;
                }
            }
            Some(Pressed::Pattern(p)) => self.match_with(|how| how.tuning.pattern = p),
            Some(Pressed::Corners(c)) => self.match_with(|how| how.tuning.corners = c),
            Some(Pressed::Space(larger)) => self.match_space(larger),
            Some(Pressed::Height(larger)) => self.match_height(larger),
            Some(Pressed::Push(on)) => self.match_with(|how| how.pushes = on),
            Some(Pressed::Go(i)) => self.match_go(i),
            Some(Pressed::Next) => self.match_next(),
            Some(Pressed::Put) => {
                if let Some(at) = self.matching().and_then(|m| m.at) {
                    self.ask_matcher(Ask::Click(at));
                }
            }
            Some(Pressed::Everything) => self.match_everything(),
        }
    }
}

impl Matching {
    /// Those of all that are too short or too long, the furthest off first.
    fn wrong(&self) -> Vec<usize> {
        let all = self.all.as_deref().unwrap_or_default();
        let mut wrong: Vec<usize> = (0..all.len()).collect();
        wrong.retain(|&i| !all[i].is_open && !all[i].is_good());
        wrong.sort_by_key(|&i| {
            let share = off(&all[i], all[i].length).abs() as f64 / all[i].best.max(1) as f64;
            std::cmp::Reverse((share * 1e9) as i64)
        });
        wrong
    }

    /// Counts what is shown as done, until all is measured again.
    fn count_as_done(&mut self) {
        let (Some(all), Some(shown)) = (&mut self.all, &self.shown) else { return };
        for (want, length) in &shown.lines {
            let same = |w: &&mut Want| w.items == want.items && w.why == want.why;
            all.iter_mut().filter(same).for_each(|w| w.length = *length);
        }
    }

    fn is_held(&self, i: usize) -> bool {
        let want = self.all.as_ref().and_then(|a| a.get(i));
        self.held.zip(want).is_some_and(|(held, w)| w.items.contains(&held))
    }
}

impl Document {
    /// The name of a connection, or of both lines of a pair.
    fn name_of_lines(&self, lines: &[(Want, i64)]) -> Option<String> {
        let nets: Vec<NetId> = lines.iter().filter_map(|l| l.0.nets.first().copied()).collect();
        self.name_of_nets(&nets)
    }
}

/// What the panel shows, from top to bottom.
struct View<'a> {
    ui: &'a mut Ui,
    unit: Unit,
    doc: &'a Document,
    m: &'a Matching,
    rest: Area,
}

impl View<'_> {
    fn line(&mut self, h: f32) -> Area {
        self.rest.cut_top(h).inset(theme::PADDING, 0.0)
    }

    fn caption(&mut self, words: &str) {
        let row = self.line(26.0);
        let row = Area { y: row.y + 3.0, ..row };
        self.ui.text(row, Side::Left, words, text(theme::SMALL, theme::QUIET));
    }

    /// Words over as many lines as they need.
    fn words(&mut self, words: &str) {
        let place = Area { h: 200.0, ..self.rest.inset(theme::PADDING, 0.0) };
        let used = self.ui.paragraph(place, words, 18.0, text(theme::SMALL, theme::QUIET));
        self.rest.cut_top(used + 6.0);
    }

    /// Choices beside each other. Gives the one that was pressed if it is another one.
    fn choices<T: Copy>(&mut self, all: &[(T, &str, bool)]) -> Option<T> {
        let mut row = self.rest.cut_top(theme::BUTTON).inset(theme::PADDING - 2.0, 0.0);
        let w = row.w / all.len() as f32;
        let mut pressed = None;
        for &(what, label, on) in all {
            let place = row.cut_left(w).inset(2.0, 0.0);
            if self.ui.button(&format!("lengths {label}"), place, label, on) && !on {
                pressed = Some(what);
            }
        }
        pressed
    }

    /// The connection under the pointer.
    fn connection(&mut self) -> Option<Pressed> {
        let Some(shown) = &self.m.shown else {
            self.words(
                "Point at a track. If it is too short, the shape that is missing shows there, and \
                 a click puts it down.",
            );
            return None;
        };
        let unit = self.unit;
        let (want, _) = shown.worst()?;
        let say = |v: i64| say(v, want.is_time, unit);
        let name = self.doc.name_of_lines(&shown.lines).unwrap_or("No net".to_owned());
        let row = self.line(24.0);
        self.ui.text(row, Side::Left, &name, text(theme::TITLE, theme::TEXT).semibold());
        self.rest.cut_top(4.0);
        let lengths = shown.lines.iter().map(|l| l.0.length);
        let apart = lengths.clone().max().zip(lengths.min()).map(|(a, b)| a - b);
        let rows = [
            Some(("Length", say(want.length))),
            shown.has_goal.then(|| ("Should be", range(want, unit))),
            (!want.why.is_empty()).then(|| match want.why.strip_prefix("rule '") {
                Some(rule) => ("Rule", rule.trim_end_matches('\'').to_owned()),
                None => ("Because it is a", want.why.clone()),
            }),
            apart.filter(|_| shown.lines.len() > 1).map(|a| ("One line is longer by", say(a))),
        ];
        for (label, value) in rows.into_iter().flatten() {
            let mut row = self.line(theme::ROW);
            let used = self.ui.text(row, Side::Left, label, text(theme::BODY, theme::QUIET));
            row.cut_left(used + 10.0);
            self.ui.text(row, Side::Right, &value, text(theme::BODY, theme::TEXT));
        }
        let (_, is_good) = shown.tag(unit);
        let color = if is_good { theme::TEXT } else { theme::WARNING };
        let row = self.line(theme::ROW);
        self.ui.text(row, Side::Left, &shown.state(unit), text(theme::BODY, color).medium());
        self.rest.cut_top(4.0);
        // With the pointer on the board, a click there does it.
        if self.m.held.is_some() && shown.new > 0 {
            let row = self.line(theme::BUTTON);
            if self.ui.main_button("Put it down", row) {
                return Some(Pressed::Put);
            }
            self.rest.cut_top(8.0);
        }
        None
    }

    /// How all of the board is.
    fn everything(&mut self) -> Option<Pressed> {
        let Some(all) = &self.m.all else {
            self.words("Measuring the tracks…");
            return None;
        };
        if let Some(running) = &self.m.everything {
            let seconds = running.since.elapsed().as_secs();
            self.words(&format!("Matching all lengths, {seconds} s"));
            return None;
        }
        let open = all.iter().filter(|w| w.is_open).count();
        let (wrong, count) = (self.m.wrong(), all.len() - open);
        let words = match (count, wrong.len()) {
            (0, _) => {
                "No rule asks for a length here, and there are no pairs of fast signals.".to_owned()
            }
            (1, 0) => "The one connection that has to have a certain length is right.".to_owned(),
            (n, 0) => format!("All {n} connections that have to have a certain length are right."),
            (n, wrong) => format!("{wrong} of {n} connections are too short or too long."),
        };
        let more = match open {
            0 => String::new(),
            1 => " One more is not connected yet.".to_owned(),
            n => format!(" {n} more are not connected yet."),
        };
        self.words(&(words + &more));
        if wrong.is_empty() {
            return None;
        }
        let mut row = self.line(theme::BUTTON);
        let next = row.cut_right(row.w * 0.4);
        row.cut_right(8.0);
        // What is shown for one of them comes first.
        let all = match self.m.held {
            None => self.ui.main_button("Match all", row),
            Some(_) => self.ui.side_button("match all", row, "Match all"),
        };
        let next = self.ui.side_button("next wrong length", next, "Next one");
        self.rest.cut_top(4.0);
        all.then_some(Pressed::Everything).or(next.then_some(Pressed::Next))
    }

    /// How long they should be.
    fn goal(&mut self, typing: &mut Option<Line>) -> Option<Pressed> {
        let (goal, picks) = (self.m.how.goal, self.m.picks);
        self.caption("How long tracks should be");
        let types = typing.is_some();
        let is_rule = goal == Goal::Rules && !picks && !types;
        let is_length = types || matches!(goal, Goal::Length(_)) && !picks;
        let is_like = picks || matches!(goal, Goal::Like(_)) && !types;
        let pressed = self.choices(&[
            (0, "By the rules", is_rule),
            (1, "A length", is_length),
            (2, "Like another", is_like),
        ]);
        if is_length {
            self.rest.cut_top(4.0);
            let field = self.line(theme::BUTTON);
            let r = self.ui.sense(id("length field"), field);
            let edge = if types { self.ui.light } else { theme::CONTROL };
            self.ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, edge);
            let (inner, style) = (field.inset(8.0, 0.0), text(theme::BODY, theme::TEXT));
            if let Some(line) = typing {
                self.ui.typed(id("length typed"), inner, line, 20.0, style);
            } else if let Goal::Length(to) = goal {
                self.ui.text(inner, Side::Left, &self.unit.length(f64::from(to)), style);
                if r.clicked {
                    return Some(Pressed::Type);
                }
            }
        } else if picks {
            self.caption("Click on the track that is as long as that");
        } else if let Goal::Like(net) = goal {
            let row = self.line(theme::ROW);
            let name = self.doc.name_of_nets(&[net]).unwrap_or_default();
            let length = self.m.like.map_or(String::new(), |l| say(l, false, self.unit));
            let mut row = row;
            let style = text(theme::BODY, theme::TEXT);
            let used = self.ui.width(&length, style);
            self.ui.text(row.cut_right(used + 10.0), Side::Right, &length, style);
            self.ui.text(row, Side::Left, &name, style);
        }
        Some(match pressed? {
            0 => Pressed::Goal(Goal::Rules),
            1 => Pressed::Type,
            _ => Pressed::Pick,
        })
    }

    /// How they get longer.
    fn shape(&mut self) -> Option<Pressed> {
        let tuning = &self.m.how.tuning;
        self.caption("Shape");
        let mut pressed = None;
        for two in PATTERNS.chunks(2) {
            let two: Vec<_> = two.iter().map(|&(p, l)| (p, l, p == tuning.pattern)).collect();
            pressed = pressed.or(self.choices(&two).map(Pressed::Pattern));
        }
        let corners = [(Corners::Round, "Round corners"), (Corners::Chamfered, "Cut corners")];
        let corners = corners.map(|(c, l)| (c, l, c == tuning.corners));
        pressed = pressed.or(self.choices(&corners).map(Pressed::Corners));
        self.rest.cut_top(4.0);
        let sizes = self.m.shown.as_ref().and_then(|s| s.sizes);
        let space = self.size("Space", tuning.space, sizes.map(|s| s.0));
        let height = self.size("Height", tuning.height, sizes.map(|s| s.1));
        self.caption("Where there is no room");
        let push = [(false, "Leave others"), (true, "Push others")];
        let push = self.choices(&push.map(|(on, l)| (on, l, on == self.m.how.pushes)));
        pressed
            .or(space.map(Pressed::Space))
            .or(height.map(Pressed::Height))
            .or(push.map(Pressed::Push))
    }

    /// A size with buttons for less and more, and one to go back to what fits.
    fn size(&mut self, label: &str, chosen: Option<Nm>, now: Option<Nm>) -> Option<Option<bool>> {
        let mut row = self.rest.cut_top(theme::BUTTON).inset(theme::PADDING, 1.0);
        let more = row.cut_right(24.0);
        let mut place = row;
        let used = self.ui.text(place, Side::Left, label, text(theme::BODY, theme::QUIET));
        place.cut_left(used + 10.0);
        let mut out = None;
        if chosen.is_some() {
            let auto = place.cut_left(40.0);
            if self.ui.button(&format!("{label} auto"), auto, "Auto", false) {
                out = Some(None);
            }
        }
        let value = chosen.or(now).map_or("Auto".to_owned(), |v| self.unit.length(f64::from(v)));
        let style = text(theme::BODY, theme::TEXT);
        let w = self.ui.width(&value, style) + 8.0;
        let value_at = place.cut_right(w);
        let less = Area { x: value_at.x - 24.0, w: 24.0, ..value_at };
        self.ui.text(value_at, Side::Center, &value, style);
        if self.ui.button(&format!("{label} less"), less, "−", false) {
            out = Some(Some(false));
        }
        if self.ui.button(&format!("{label} more"), more, "+", false) {
            out = Some(Some(true));
        }
        out
    }

    /// Those that are not right. A click goes there.
    fn list(&mut self, seen: Area) -> Option<Pressed> {
        let wrong = self.m.wrong();
        let all = self.m.all.as_ref().filter(|_| !wrong.is_empty())?;
        self.rest.cut_top(6.0);
        self.caption("Too short or too long. A click goes there.");
        let mut pressed = None;
        for i in wrong {
            let row = self.rest.cut_top(theme::ROW);
            if row.bottom() < seen.y || row.y > seen.bottom() {
                continue;
            }
            let want = &all[i];
            let r = self.ui.sense(id(("wrong length", i)), row);
            let is_held = self.m.is_held(i);
            if is_held || r.hovered {
                self.ui.fill(row, 0.0, if is_held { theme::PRESSED } else { theme::HOVER });
            }
            let mut row = row.inset(theme::PADDING, 0.0);
            let off = off(want, want.length);
            let sign = if off < 0 { "−" } else { "+" };
            let words = format!("{sign}{}", say(off.abs(), want.is_time, self.unit));
            let style = text(theme::BODY, theme::TEXT);
            let used = self.ui.width(&words, style);
            self.ui.text(row.cut_right(used + 10.0), Side::Right, &words, style);
            let name = self.doc.name_of_nets(&want.nets[..1]).unwrap_or_default();
            self.ui.text(row, Side::Left, &name, if is_held { style.semibold() } else { style });
            if r.clicked {
                pressed = Some(Pressed::Go(i));
            }
        }
        self.rest.cut_top(8.0);
        pressed
    }
}
