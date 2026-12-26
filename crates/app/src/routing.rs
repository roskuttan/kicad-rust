//! The tool that lays tracks, and drags them. The router itself works beside the window, see
//! `lane.rs`.

use crate::app::{App, DOUBLE_CLICK, STEADY};
use crate::beside::News;
use crate::camera::Point;
use crate::document::{Document, Target};
use crate::drawing::Drawing;
use crate::fanout::Fanout;
use crate::guide_view::color_of;
use crate::icons::Icon;
use crate::input::Key;
use crate::lane::{Answer, Ask, How, Kind, Laid, LaidLine, Lane, Lines};
use crate::matching::Matching;
use crate::theme;
use crate::ui::{Area, Side, text};
use ecad_advice::Reason;
use ecad_board::{Layer, LayerSet, NetId};
use ecad_geom::{Nm, Pt, pt};
use ecad_route::{Changes, Grid, Mode, Place, Pointer, Refusal, Settings, Wish};
use ecad_rules::Item;
use ecad_scene::{Scene, Source, Surface};
use std::collections::HashSet;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

/// How near the pointer has to come to jump to a pad, a via or a track, in points.
const PULL: f64 = 9.0;
/// The router drags up to so many tracks and vias at once. More of them move as they are.
const MOST_DRAGGED: usize = 60;
/// How long a frame waits for the router. Most steps take less, and so are seen at once.
const WAIT: Duration = Duration::from_millis(4);
/// How long a command waits for a track to be put on the board.
const PATIENCE: Duration = Duration::from_secs(2);
/// Widths that are often used.
pub(crate) const WIDTHS: [Nm; 13] = [
    100_000, 150_000, 200_000, 250_000, 300_000, 400_000, 500_000, 600_000, 800_000, 1_000_000,
    1_500_000, 2_000_000, 3_000_000,
];
/// Gaps that are often used between the lines of a pair.
const GAPS: [Nm; 10] =
    [100_000, 125_000, 150_000, 175_000, 200_000, 250_000, 300_000, 400_000, 500_000, 1_000_000];
/// Vias that are often used: diameter and drill.
pub(crate) const VIAS: [(Nm, Nm); 7] = [
    (450_000, 200_000),
    (500_000, 250_000),
    (600_000, 300_000),
    (800_000, 400_000),
    (1_000_000, 500_000),
    (1_200_000, 600_000),
    (1_600_000, 800_000),
];
/// What the user has chosen for all tracks.
#[derive(Clone)]
pub(crate) struct Ways {
    pub mode: Mode,
    pub wish: Wish,
    /// Lay both lines of a pair together.
    pub pairs: bool,
    /// Make tracks narrower at small pads.
    pub necks: bool,
}

impl Default for Ways {
    fn default() -> Ways {
        Ways { mode: Mode::Shove, wish: Wish::default(), pairs: true, necks: true }
    }
}

impl Ways {
    pub(crate) fn settings(&self) -> Settings {
        let allow_violations = self.mode == Mode::MarkObstacles;
        Settings { mode: self.mode, allow_violations, necks: self.necks, ..Settings::default() }
    }

    fn lines(&self) -> Lines {
        if self.pairs { Lines::Fitting } else { Lines::One }
    }
}

/// Copper that is not on the board yet.
pub(crate) struct Ghost<'a> {
    pub head: Option<&'a Scene>,
    /// Other things in their new places.
    pub pushed: Option<&'a Scene>,
    /// Items of the board that are not in their place now, in order.
    pub hidden: &'a [u32],
    pub is_ok: bool,
    pub is_on: bool,
}

/// The tool in use.
pub(crate) struct Laying {
    /// Asked for with the first step.
    lane: Option<Lane>,
    /// A track is begun, or something is being dragged. The router may not have said so yet.
    pub is_on: bool,
    /// Where the pointer was last.
    at: Option<Pointer>,
    layer: Layer,
    /// The layer that was on top before.
    before: Option<Surface>,
    /// Where the mouse button went down.
    pressed: Point,
    /// Where a click would go, and whether it is on something.
    spot: Option<(Pt, bool)>,
    /// What the pointer is on.
    on: Option<Place>,
    /// Where the other lines would start that are laid together with this one.
    others: Vec<Pt>,
    /// What a click would start.
    kind: Kind,
    /// How many tracks go the same way from here, with this one.
    alike: usize,
    width: Nm,
    gap: Nm,
    via: (Nm, Nm),
    /// The sizes that the router was told to take.
    wish: Wish,
    lines: Lines,
    /// Taken up for pairs, and for nothing else.
    only_pairs: bool,
    pub laid: Option<Laid>,
    /// Items of the board that are not in their place now, in order.
    pub hidden: Vec<u32>,
}

impl Laying {
    fn new(layer: Layer, before: Option<Surface>, wish: Wish, lines: Lines) -> Laying {
        Laying {
            lane: None,
            is_on: false,
            at: None,
            layer,
            before,
            pressed: [0.0; 2],
            spot: None,
            on: None,
            others: Vec::new(),
            kind: Kind::One,
            alike: 0,
            width: 0,
            gap: 0,
            via: (0, 0),
            wish,
            lines,
            only_pairs: false,
            laid: None,
            hidden: Vec::new(),
        }
    }

    /// Forgets what is begun.
    pub fn clear(&mut self) {
        let Laying { layer, before, wish, lines, .. } = *self;
        let Laying { width, gap, via, only_pairs, .. } = *self;
        let new = Laying::new(layer, before, wish, lines);
        *self = Laying { width, gap, via, only_pairs, ..new };
    }

    /// What is being laid, or would be from here.
    fn kind(&self) -> Kind {
        self.laid.as_ref().map_or(self.kind, |l| l.kind)
    }

    /// Whether a pair is being laid, or would be from here.
    pub fn takes_pair(&self) -> bool {
        self.kind() == Kind::Pair
    }

    /// How many lines are being laid, or would be from here.
    fn count(&self) -> usize {
        self.laid.as_ref().map_or(self.others.len(), |l| l.lines.len())
    }

    /// Whether the router still has something to do.
    fn is_due(&self) -> bool {
        self.lane.as_ref().is_some_and(|l| !l.waiting().is_empty())
    }
}

/// The next one up or down.
pub(crate) fn step<T: Copy + Ord>(all: &[T], now: T, up: bool) -> Option<T> {
    match up {
        true => all.iter().copied().filter(|&v| v > now).min(),
        false => all.iter().copied().filter(|&v| v < now).max(),
    }
}

fn why_not(why: Refusal) -> String {
    let words = match why {
        Refusal::NotCopper => "Tracks go on copper layers. Choose one first",
        Refusal::BareHole => "This hole has no copper to connect to",
        Refusal::RuleArea(name) if name.is_empty() => "No tracks are allowed in this area",
        Refusal::RuleArea(name) => return format!("No tracks are allowed in the area {name}"),
        Refusal::Text => "Tracks cannot start at a text",
        Refusal::TooClose => "Too close to something else to start here",
        Refusal::NoPair => {
            "Start at one half of a pair: nets with the same name but for + and -, or P and N, at the end"
        }
        Refusal::NoOtherHalf => "The other net of the pair has nothing to connect here",
        Refusal::NothingBeside => "Nothing beside it goes to the same part",
        Refusal::OnOtherLayers => "These tracks start on different layers. Take only those of one",
    };
    words.to_owned()
}

impl App {
    pub(crate) fn laying(&self) -> Option<&Laying> {
        self.drawing.as_ref()?.laying.as_ref()
    }

    fn laying_mut(&mut self) -> Option<&mut Laying> {
        self.drawing.as_mut()?.laying.as_mut()
    }

    /// Whether a track is begun or dragged.
    pub(crate) fn is_laying(&self) -> bool {
        self.laying().is_some_and(|t| t.is_on)
    }

    /// Whether the router still works on what was asked for.
    pub fn is_routing(&self) -> bool {
        let fans = self.fanout().is_some_and(Fanout::is_due);
        self.laying().is_some_and(Laying::is_due) || self.is_matching() || fans
    }

    /// What is being laid, dragged or made longer, other copper that moves aside, and the items
    /// of the board that are hidden meanwhile.
    pub fn laid(&self) -> Option<(&Scene, &Scene, &[u32])> {
        let ghost = self.ghost()?;
        Some((ghost.head?, ghost.pushed?, ghost.hidden))
    }

    /// What a tool for tracks shows instead of the board as it is.
    pub(crate) fn ghost(&self) -> Option<Ghost<'_>> {
        let d = self.drawing.as_ref()?;
        if let Some(t) = &d.laying {
            let laid = t.laid.as_ref();
            let is_ok = laid.is_none_or(|l| l.is_ok);
            let (head, pushed) = (laid.map(|l| &l.head), laid.map(|l| &l.pushed));
            return Some(Ghost { head, pushed, hidden: &t.hidden, is_ok, is_on: t.is_on });
        }
        d.matching.as_ref().map(Matching::ghost).or(d.fanout.as_ref().map(Fanout::ghost))
    }

    /// Takes up the tool. If it is in use already, it starts a track where the pointer is, or
    /// goes away if nothing is there. `only_pairs` lays both lines of a pair and nothing else.
    pub(crate) fn take_track(&mut self, only_pairs: bool) {
        let aim = self.pointer.filter(|_| !self.over_ui()).map(|p| (p, self.aim(p)));
        let lines = if only_pairs { Lines::Both } else { self.habits.ways.lines() };
        // A click with another tool is not the first one of a double click.
        self.last_click = None;
        if let Some(t) = self.laying().filter(|_| !self.is_dragging_copper()) {
            let is_other = t.only_pairs != only_pairs;
            let start = aim.filter(|_| t.spot.is_some_and(|s| s.1)).and_then(|a| a.1);
            if is_other {
                self.lay_lines(lines, only_pairs);
            }
            match start {
                Some(at) => self.route(Ask::Start(at)),
                None if is_other => {}
                None => drop(self.drop_tool()),
            }
            return;
        }
        let Some(doc) = &self.doc else { return };
        let goal = doc.shown_ends();
        let several = self.starts_of_selection();
        let before = doc.active;
        let side = if self.camera.flipped() { Layer::B_CU } else { Layer::F_CU };
        let layer = match doc.active {
            Some(Surface::Layer(l)) if l.is_copper() => l,
            _ => side,
        };
        self.select(Vec::new());
        self.hover(None);
        self.drag = None;
        let wish = self.habits.ways.wish;
        let laying = Laying { only_pairs, ..Laying::new(layer, before, wish, lines) };
        self.drawing = Some(Drawing::laying(laying));
        self.show_track_layer();
        if several.len() > 1 {
            // Those that were selected, from where they are to the pointer.
            let first = self.place_at(several[0]);
            let any = Pointer {
                at: first.unwrap_or_default(),
                reach: 0,
                grid: None,
                snaps: true,
                layer,
                shown: LayerSet::ALL_COPPER,
            };
            let at = aim.and_then(|(p, _)| self.aim(p)).unwrap_or(any);
            self.route(Ask::Several(several, at));
            if let Some(t) = self.laying_mut() {
                t.is_on = true;
            }
            return;
        }
        let Some(goal) = goal else {
            // By key, it starts at once if the pointer is on something.
            if let Some((p, _)) = aim
                && let Some(at) = self.aim(p)
            {
                self.route(Ask::Start(at));
            }
            return;
        };
        // After a look at an open connection, this is the one to lay.
        let near = aim.map_or(goal[0], |(p, _)| self.board_point(p));
        let from = if near.distance_sq(goal[1]) < near.distance_sq(goal[0]) { 1 } else { 0 };
        let any = Pointer {
            at: goal[from],
            reach: 0,
            grid: None,
            snaps: true,
            layer,
            shown: LayerSet::ALL_COPPER,
        };
        self.route(Ask::Start(any));
        if let Some((p, _)) = aim {
            self.track_to(p);
        }
    }

    /// The pads and vias that are selected, one of each net, if there is nothing else among them.
    fn starts_of_selection(&self) -> Vec<Place> {
        let Some(doc) = &self.doc else { return Vec::new() };
        let place = |t: &Target| match *t {
            Target::Item(i) => match doc.item(i).source {
                Source::Pad { footprint, pad } => Some(Place::Pad(footprint, pad)),
                Source::Via(n) => Some(Place::Via(n)),
                _ => None,
            },
            _ => None,
        };
        let all: Option<Vec<Place>> = doc.selection.iter().map(place).collect();
        // One of each net is enough, and one alone is no group.
        let mut nets = HashSet::new();
        let is_new = |p: &Place| match p.on(&doc.board) {
            Item::Pad(_, p) => nets.insert(p.net),
            Item::Via(v) => nets.insert(v.net),
            _ => false,
        };
        all.unwrap_or_default().into_iter().filter(is_new).collect()
    }

    /// The middle of a pad or via.
    fn place_at(&self, place: Place) -> Option<Pt> {
        match place.on(&self.doc.as_ref()?.board) {
            Item::Pad(_, p) => Some(p.position),
            Item::Via(v) => Some(v.position),
            _ => None,
        }
    }

    /// These as tracks and vias for the router to drag. None if there is something else among
    /// them, or more than anyone would push through a board.
    pub(crate) fn all_copper(&self, targets: &[Target]) -> Option<Vec<Place>> {
        let doc = self.doc.as_ref()?;
        let place = |t: &Target| match *t {
            Target::Item(i) => match doc.item(i).source {
                Source::Track(n) => Some(Place::Track(n)),
                Source::Via(n) => Some(Place::Via(n)),
                _ => None,
            },
            _ => None,
        };
        let fits = !targets.is_empty() && targets.len() <= MOST_DRAGGED;
        fits.then(|| targets.iter().map(place).collect()).flatten()
    }

    /// Whether a track or via is being dragged.
    pub(crate) fn is_dragging_copper(&self) -> bool {
        self.drawing.as_ref().is_some_and(|d| d.laying.is_some() && d.once)
    }

    /// Lets tracks and vias follow the pointer, and all that is connected to them or in their way.
    /// The pointer is at the first one that it is on.
    pub(crate) fn drag_copper(
        &mut self,
        mut what: Vec<Place>,
        targets: Vec<Target>,
        held_at: Option<Point>,
    ) {
        let grab = held_at.or(self.pointer.filter(|_| !self.over_ui()));
        let below = grab.map(|p| self.pick(p)).unwrap_or_default();
        let first = below.iter().find_map(|b| targets.iter().position(|t| t == b)).unwrap_or(0);
        what.swap(0, first);
        let Some(doc) = &self.doc else { return };
        let layer = match what[0] {
            Place::Track(i) => doc.board.tracks[i as usize].layer,
            _ => Layer::F_CU,
        };
        let at = grab.map(|p| self.board_point(p));
        let at = at.unwrap_or(crate::change::middle(doc.bounds_of(&[targets[first]])));
        self.select(targets);
        self.hover(None);
        self.drag = None;
        let (wish, lines) = (self.habits.ways.wish, self.habits.ways.lines());
        let laying = Laying { is_on: true, ..Laying::new(layer, None, wish, lines) };
        let mut drawing = Drawing::laying(laying);
        (drawing.held, drawing.once) = (held_at.is_some(), true);
        self.drawing = Some(drawing);
        let grid = Some(Grid { origin: pt(0, 0), step: self.snap_step() });
        let at = Pointer { at, reach: 0, grid, snaps: false, layer, shown: LayerSet::ALL_COPPER };
        self.route(Ask::Drag { what, at });
    }

    /// Hands something on to the router, in order.
    pub(crate) fn route(&mut self, ask: Ask) {
        let Some(doc) = &self.doc else { return };
        let Some(t) = self.drawing.as_mut().and_then(|d| d.laying.as_mut()) else { return };
        let settings = self.habits.ways.settings();
        let how = How { settings, wish: t.wish, lines: t.lines };
        let new = || Lane::route(doc.board.clone(), how, self.wake.clone());
        t.lane.get_or_insert_with(new).ask(ask);
    }

    /// The pointer as the router needs it.
    fn aim(&self, p: Point) -> Option<Pointer> {
        self.pointer_on(self.laying().map_or(Layer::F_CU, |t| t.layer), p)
    }

    pub(crate) fn pointer_on(&self, layer: Layer, p: Point) -> Option<Pointer> {
        let doc = self.doc.as_ref()?;
        let mut shown = LayerSet::EMPTY;
        for l in doc.layers.iter().filter(|r| r.visible).filter_map(|r| r.layer()) {
            if l.is_copper() {
                shown.insert(l);
            }
        }
        let free = self.ui.input.mods.alt;
        Some(Pointer {
            at: self.board_point(p),
            reach: (PULL * self.ui.scale as f64 / self.camera.scale()) as Nm,
            grid: (!free).then(|| Grid { origin: pt(0, 0), step: self.snap_step() }),
            snaps: !free,
            layer,
            shown,
        })
    }

    /// Follows the pointer.
    pub(crate) fn track_to(&mut self, p: Point) {
        let at = self.aim(p);
        let Some(t) = self.laying_mut().filter(|t| t.at != at) else { return };
        t.at = at;
        if let Some(at) = at {
            self.route(Ask::To(at));
        }
    }

    pub(crate) fn track_down(&mut self, p: Point) {
        let Some(at) = self.aim(p) else { return };
        let steady = STEADY * self.ui.scale as f64;
        let before = self.last_click.take().filter(|(t, q)| {
            self.now - t < DOUBLE_CLICK && (p[0] - q[0]).hypot(p[1] - q[1]) <= steady
        });
        let double = before.is_some();
        self.last_click = (!double).then_some((self.now, p));
        let adds = self.ui.input.mods.shift && !self.is_dragging_copper();
        let Some(d) = &mut self.drawing else { return };
        let Some(t) = &mut d.laying else { return };
        if adds && !t.is_on {
            self.last_click = None;
            return self.route(Ask::Also(at));
        }
        d.held = true;
        t.pressed = p;
        t.at = Some(at);
        t.is_on |= !double;
        self.route(Ask::Click { at, double });
    }

    /// A track can also be pulled from one place to the next.
    pub(crate) fn track_up(&mut self) {
        let steady = STEADY * self.ui.scale as f64;
        let Some(d) = self.drawing.as_mut().filter(|d| d.held) else { return };
        d.held = false;
        let once = d.once;
        let (Some(p), Some(t)) = (self.pointer, &d.laying) else { return };
        let moved = (p[0] - t.pressed[0]).hypot(p[1] - t.pressed[1]) > steady;
        if let Some(at) = self.aim(p).filter(|_| moved || once) {
            self.route(Ask::Click { at, double: false });
        }
    }

    /// Gives `false` for keys that mean nothing here.
    pub(crate) fn track_key(&mut self, key: Key) -> bool {
        let (shift, alt) = (self.ui.input.mods.shift, self.ui.input.mods.alt);
        let drags = self.is_dragging_copper();
        let Some(t) = self.laying_mut() else { return false };
        let is_all = t.lines == Lines::All;
        let ask = match key {
            Key::Letter(_) if alt => return false,
            Key::Letter('b') => {
                if !drags && t.kind() == Kind::Several {
                    self.lay_lines(Lines::One, false);
                    return true;
                }
                let is_pair = t.takes_pair();
                let has_line = !drags && (t.laid.is_some() || is_pair);
                let before = if has_line { is_pair } else { self.habits.ways.pairs };
                self.use_pairs(!before);
                return true;
            }
            Key::Letter('g') if !drags && !shift => {
                self.take_alike(!is_all);
                return true;
            }
            Key::Escape if t.is_on && !drags => {
                t.is_on = false;
                Ask::End
            }
            Key::Escape => {
                self.drop_tool();
                return true;
            }
            Key::Enter if t.is_on => {
                let Some(at) = t.at else { return true };
                Ask::Click { at, double: true }
            }
            Key::Letter('w') if !drags => {
                self.widen(!shift);
                return true;
            }
            _ if drags || !t.is_on => return false,
            Key::Backspace | Key::Delete => Ask::Back,
            Key::Letter('v') => Ask::Via,
            Key::Letter('f' | '/') if !shift => Ask::Flip,
            _ => return false,
        };
        self.route(ask);
        true
    }

    /// Takes the last click back instead of the last change. Gives `false` if there is none.
    pub(crate) fn track_back(&mut self) -> bool {
        let lays = self.is_laying() && !self.is_dragging_copper();
        if lays {
            self.route(Ask::Back);
        }
        lays
    }

    /// Ends the track at its last click and waits for it, so that it is not lost when something
    /// else comes.
    pub(crate) fn settle_track(&mut self) {
        if !self.is_laying() {
            return;
        }
        self.route(Ask::End);
        if let Some(t) = self.laying_mut() {
            t.is_on = false;
        }
        let until = Instant::now() + PATIENCE;
        while self.is_routing() && self.hear_once(until) {}
    }

    /// Takes over what the router has found out. Waits a moment for it, so that the track is
    /// where the pointer is.
    pub(crate) fn hear_router(&mut self) {
        let until = Instant::now() + WAIT;
        let mut heard = false;
        while self.hear_once(until) {
            heard = true;
        }
        if heard {
            self.pass(0.0);
        }
    }

    /// Gives `false` if there is nothing new by then.
    fn hear_once(&mut self, until: Instant) -> bool {
        let Some(lane) = self.laying_mut().and_then(|t| t.lane.as_mut()) else { return false };
        match lane.hear(until) {
            Ok(News::Now(a, _)) => self.take_answer(a),
            Ok(News::Done(changes, _)) => self.put_track(&changes),
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => {
                self.drop_begun();
                self.tell("The router stopped unexpectedly".to_owned(), true);
                return false;
            }
        }
        true
    }

    fn take_answer(&mut self, a: Answer) {
        let once = self.is_dragging_copper();
        let Some(doc) = &self.doc else { return };
        let Some(t) = self.drawing.as_mut().and_then(|d| d.laying.as_mut()) else { return };
        let mut hidden: Vec<u32> = match &a.laid {
            Some(l) => l.hidden.iter().filter_map(|&p| doc.item_of(p)).collect(),
            None => Vec::new(),
        };
        hidden.sort_unstable();
        self.changed.hidden |= hidden != t.hidden;
        self.changed.selection |= a.laid.is_some() || t.laid.is_some();
        self.changed.hover |= a.laid.is_some() || t.laid.is_some();
        (t.spot, t.on, t.hidden) = (a.spot, a.on, hidden);
        (t.others, t.kind, t.alike) = (a.others, a.kind, a.alike);
        (t.width, t.gap, t.via) = (a.width, a.gap, a.via);
        t.laid = a.laid;
        if !t.is_due() {
            t.is_on = t.laid.is_some();
        }
        if a.refusal.is_some() && !t.only_pairs {
            // The router goes on as before.
            t.lines = match &t.laid {
                Some(l) if l.kind == Kind::Several => Lines::All,
                Some(l) if l.kind == Kind::Pair => Lines::Both,
                Some(_) => Lines::One,
                None => self.habits.ways.lines(),
            };
        }
        let (is_on, layer) = (t.is_on, t.laid.as_ref().filter(|l| !l.is_drag).map(|l| l.layer));
        if let Some(layer) = layer.filter(|&l| l != t.layer) {
            t.layer = layer;
            self.show_track_layer();
        }
        if let Some(why) = a.refusal {
            self.tell(why_not(why), false);
        }
        self.keep_sizes();
        if once && a.is_stuck {
            // It still moves, but nothing makes way.
            let held = self.drawing.as_ref().is_some_and(|d| d.held);
            self.drop_tool();
            self.move_alone(self.pointer.filter(|_| held));
        } else if once && !is_on {
            self.drop_tool();
        }
    }

    /// Puts the result on the board.
    fn put_track(&mut self, changes: &Changes) {
        let drags = self.is_dragging_copper();
        let lines = self.habits.ways.lines();
        if let Some(t) = self.laying_mut().filter(|t| !t.only_pairs && t.lines != Lines::All) {
            t.lines = lines;
        }
        let before = self.laying_mut().and_then(|t| t.lane.take());
        let is_several = self.laying().is_some_and(|t| t.kind() == Kind::Several);
        let label = match (drags, is_several) {
            (true, _) => "Drag a track",
            (false, true) => "Lay several tracks",
            (false, false) => "Lay a track",
        };
        // This also puts the tool away if it was only there to drag something.
        self.change(label, |e| {
            changes.apply(e)?;
            Ok((!drags).then(Vec::new))
        });
        // The next router does what the one before did not get to.
        let waiting = before.iter().flat_map(Lane::waiting);
        for ask in waiting.filter(|a| !matches!(a, Ask::Use(..))) {
            let begins = matches!(ask, Ask::Click { .. });
            self.route(ask.clone());
            if let Some(t) = self.laying_mut().filter(|_| begins) {
                t.is_on = true;
            }
        }
    }

    // The layer

    /// Goes on with the layer that was brought to the top, if `take` says that one was chosen.
    /// Otherwise shows the layer that the track is on.
    pub(crate) fn keep_track_layer(&mut self, take: bool) {
        let chosen = match self.doc.as_ref().and_then(|d| d.active) {
            Some(Surface::Layer(l)) if take && l.is_copper() => Some(l),
            _ => None,
        };
        let drags = self.is_dragging_copper();
        let Some(t) = self.laying_mut().filter(|_| !drags) else { return };
        if let Some(l) = chosen {
            if t.is_on {
                self.route(Ask::Layer(l));
            } else {
                t.layer = l;
            }
        }
        self.show_track_layer();
    }

    fn show_track_layer(&mut self) {
        let Some(t) = self.drawing.as_ref().and_then(|d| d.laying.as_ref()) else { return };
        let (surface, Some(doc)) = (Surface::Layer(t.layer), &mut self.doc) else { return };
        if doc.active != Some(surface) || !doc.is_visible(surface) {
            doc.active = None;
            doc.activate(surface);
        }
    }

    /// Puts the layers back as they were. For a tool that was put away.
    pub(crate) fn end_laying(&mut self, t: &Laying, once: bool) {
        if let Some(doc) = self.doc.as_mut().filter(|_| !once) {
            doc.active = t.before;
        }
        self.changed.hidden |= !t.hidden.is_empty();
        (self.changed.selection, self.changed.hover) = (true, true);
    }

    // The sizes

    /// The sizes as chosen, or else as the track needs them.
    fn wanted_sizes(&self) -> Wish {
        let (wish, needed) = (self.habits.ways.wish, self.needed_sizes());
        let width = wish.width.or(needed.as_ref().map(|n| n.width));
        Wish { width, gap: wish.gap.or(needed.and_then(|n| n.gap)), ..wish }
    }

    fn use_ways(&mut self) {
        let (settings, wish) = (self.habits.ways.settings(), self.wanted_sizes());
        let Some(t) = self.laying_mut() else { return };
        t.wish = wish;
        let lines = t.lines;
        self.route(Ask::Use(How { settings, wish, lines }));
    }

    /// Tells the router when a track needs other sizes than before.
    pub(crate) fn keep_sizes(&mut self) {
        let Some(t) = self.laying().filter(|_| !self.is_dragging_copper()) else { return };
        let wanted = self.wanted_sizes();
        if (t.wish.width, t.wish.gap) != (wanted.width, wanted.gap) {
            self.use_ways();
        }
    }

    /// Makes tracks narrower at small pads from now on, or keeps their width.
    pub fn use_necks(&mut self, on: bool) {
        self.habits.ways.necks = on;
        self.use_ways();
    }

    /// Lays both lines of pairs together from now on, or each by itself.
    fn use_pairs(&mut self, both: bool) {
        self.habits.ways.pairs = both;
        self.lay_lines(if both { Lines::Both } else { Lines::One }, false);
    }

    /// The same for the track that is being laid. If there is none yet, both lines are for where
    /// they fit.
    fn lay_lines(&mut self, lines: Lines, only_pairs: bool) {
        let usual = self.habits.ways.lines();
        let Some(t) = self.laying_mut() else { return };
        t.only_pairs = only_pairs;
        let stays = t.is_on || only_pairs || lines == Lines::All;
        t.lines = if stays { lines } else { usual };
        self.use_ways();
    }

    /// Lays all tracks at once that start side by side and go to the same part, or only one.
    pub(crate) fn take_alike(&mut self, all: bool) {
        self.lay_lines(if all { Lines::All } else { self.habits.ways.lines() }, false);
    }

    /// The net and layer of the track, or of what one could start at now, and what it starts at.
    pub(crate) fn track_net(&self) -> Option<(NetId, Layer, Option<Place>)> {
        let (t, doc) = (self.laying()?, self.doc.as_ref()?);
        if let Some(l) = &t.laid {
            let line = l.lines.first().filter(|l| l.net != NetId::NONE)?;
            return Some((line.net, l.layer, line.start));
        }
        let on = t.on?;
        let net = match on.on(&doc.board) {
            Item::Track(t) => t.net,
            Item::Via(v) => v.net,
            Item::Pad(_, p) => p.net,
            _ => return None,
        };
        (net != NetId::NONE).then_some((net, t.layer, t.on))
    }

    /// Takes the next wider or narrower track.
    fn widen(&mut self, wider: bool) {
        let Some(t) = self.laying() else { return };
        let now = self.wanted_sizes().width.unwrap_or(t.width);
        let Some(width) = step(&WIDTHS, now, wider) else { return };
        self.habits.ways.wish.width = Some(width);
        self.use_ways();
    }

    fn part_lines(&mut self, further: bool) {
        let Some(t) = self.laying() else { return };
        let now = self.wanted_sizes().gap.unwrap_or(t.gap);
        let Some(gap) = step(&GAPS, now, further) else { return };
        self.habits.ways.wish.gap = Some(gap);
        self.use_ways();
    }

    fn resize_via(&mut self, larger: bool) {
        let Some(t) = self.laying() else { return };
        let now = self.habits.ways.wish.via.unwrap_or(t.via);
        let Some(via) = step(&VIAS, now, larger) else { return };
        self.habits.ways.wish.via = Some(via);
        self.use_ways();
    }

    // What is seen

    /// Marks where a click would go.
    pub(crate) fn track_mark(&mut self) {
        if self.is_dragging_copper() {
            return;
        }
        let marks = self.marks_of(self.track_tips().iter().map(|t| (t, false)));
        self.mark(marks);
        let Some(t) = self.laying() else { return };
        let spots = t.spot.into_iter().chain(t.others.iter().map(|&at| (at, true)));
        let k = self.ui.scale as f64;
        for (at, caught) in spots.collect::<Vec<_>>() {
            let [x, y] = self.camera.to_screen([at.x as f64, at.y as f64]);
            let r = if caught { 6.0 } else { 2.5 };
            let fill = if caught { self.ui.light.fade(0.18) } else { self.ui.light };
            let place = Area::new((x / k) as f32 - r, (y / k) as f32 - r, 2.0 * r, 2.0 * r);
            // On copper of its own layer, its colour could not be seen.
            self.ui.frame(place, r, fill, if caught { theme::TEXT } else { self.ui.light });
        }
    }

    /// What the track belongs to: `USB_D+` for one net, and `USB_D+ / -` for a pair.
    fn laid_name(&self) -> Option<String> {
        let (laid, doc) = (self.laying()?.laid.as_ref()?, self.doc.as_ref()?);
        let nets: Vec<NetId> = laid.lines.iter().map(|l| l.net).collect();
        doc.name_of_nets(&nets)
    }

    /// What the foot says about the track.
    pub fn track_note(&self) -> Option<String> {
        let (t, doc) = (self.laying()?, self.doc.as_ref()?);
        let name = self.laid_name().map_or(String::new(), |n| format!("{n}   "));
        let others = match self.habits.ways.mode {
            Mode::Shove => "Others move aside   ",
            Mode::WalkAround => "Goes around others   ",
            Mode::MarkObstacles => "",
        };
        let (is_pair, kind, count) = (t.takes_pair(), t.kind(), t.count());
        Some(match &t.laid {
            Some(l) if l.is_drag && !l.is_ok => {
                format!("{name}Too close here, it would go back   Esc cancels")
            }
            Some(l) if l.is_drag => {
                let lines = match (l.is_half, self.habits.ways.pairs) {
                    (true, true) => "B one line   ",
                    (true, false) => "B both lines   ",
                    (false, _) => "",
                };
                format!("{name}{others}{lines}Esc cancels")
            }
            Some(l) if l.places_via && !l.has_room => {
                let what = match kind {
                    Kind::One => "the via".to_owned(),
                    Kind::Pair => "both vias".to_owned(),
                    Kind::Several => format!("{count} vias"),
                };
                format!("{name}No room for {what} here, point somewhere else   V none")
            }
            Some(l) if !l.is_ok && kind == Kind::Several => format!(
                "{name}No room for all {count} here   Shift W narrower   V vias   G only one"
            ),
            Some(l) if !l.is_ok => {
                format!("{name}No room for both lines here   Shift W narrower   B one line")
            }
            Some(l) if l.places_via && kind != Kind::One => {
                format!("{name}Click puts the vias down, V takes them away")
            }
            Some(l) if l.places_via => {
                format!("{name}Click puts the via down, V takes it away")
            }
            Some(_) if is_pair => format!(
                "{name}Click sets a corner, double click ends   V vias   F other bend   B one line"
            ),
            Some(_) if kind == Kind::Several => format!(
                "{name}Click sets a corner, double click ends   V vias   W wider   G only one"
            ),
            Some(_) => format!(
                "{name}Click sets a corner, double click ends   V via   F other bend   W wider"
            ),
            None if t.is_on => return None,
            None => {
                let layer = doc.layer_name(t.layer);
                match (is_pair, t.only_pairs) {
                    _ if kind == Kind::Several => format!(
                        "{count} tracks   Click lays them side by side, Shift click takes one more or less   On {layer}"
                    ),
                    (false, false) if t.alike > 1 => format!(
                        "Track   Click starts it, G takes all {} that go the same way   On {layer}",
                        t.alike
                    ),
                    (true, true) => format!("Pair   Click lays both lines   On {layer}"),
                    (true, false) => {
                        format!("Pair   Click lays both lines, B only one   On {layer}")
                    }
                    (false, true) => {
                        format!("Pair   Click on one of its pads to start   On {layer}")
                    }
                    _ => format!("Track   Click on a pad or track to start   On {layer}"),
                }
            }
        })
    }

    /// For each net of the track, which group of it the track belongs to, and the line from the
    /// tip to where the net still has to go.
    pub(crate) fn track_goals(&self) -> Vec<(NetId, u32, Option<[Pt; 2]>)> {
        let (Some(doc), Some(t)) = (&self.doc, self.laying()) else { return Vec::new() };
        let Some(laid) = t.laid.as_ref().filter(|l| !l.is_drag) else { return Vec::new() };
        let goal = |l: &LaidLine| {
            let node = doc.node(Target::Item(doc.item_of(l.start?)?));
            let places = doc.loose.as_ref()?.places_of(l.net);
            let group = places.iter().find(|a| a.node == node)?.group;
            let others = places.iter().filter(|a| a.group != group).map(|a| a.at);
            let nearest = others.min_by_key(|p| p.distance_sq(l.to));
            Some((l.net, group, nearest.map(|p| [l.to, p])))
        };
        laid.lines.iter().filter_map(goal).collect()
    }

    /// What the track is like and what can be chosen, at the side.
    pub(crate) fn track_panel(&mut self, area: Area) {
        let (Some(t), Some(doc)) = (self.laying(), &self.doc) else { return };
        let (kind, count) = (t.kind(), t.count());
        let alike = t.alike.max(if kind == Kind::Several { count } else { 0 });
        let lengths = t.laid.iter().flat_map(|l| &l.lines).map(|l| l.length);
        let (length, shorter) = (lengths.clone().reduce(f64::max), lengths.reduce(f64::min));
        let apart = length.zip(shorter).filter(|_| kind != Kind::One).map(|(a, b)| a - b);
        let title = match (&t.laid, kind) {
            (Some(_), _) => self.laid_name().unwrap_or("No net".to_owned()),
            (None, Kind::Pair) => "New pair".to_owned(),
            (None, Kind::Several) => "New tracks".to_owned(),
            (None, Kind::One) => "New track".to_owned(),
        };
        let unit = self.unit;
        let layer = doc.layer_name(t.layer).to_owned();
        let ways = self.habits.ways.clone();
        let width = ways.wish.width.unwrap_or(t.width);
        let gap = ways.wish.gap.unwrap_or(t.gap);
        let via = ways.wish.via.unwrap_or(t.via);
        let size = |v: Nm| if v > 0 { unit.length(v as f64) } else { "by the rules".to_owned() };
        let short = |v: Nm| unit.length(v as f64).split(' ').next().unwrap_or("").to_owned();
        let via = if via.0 > 0 { format!("{} / {}", short(via.0), size(via.1)) } else { size(0) };

        let needs = self.needed_sizes().filter(|n| n.sizing.reason != Reason::Class);
        let needs = needs.map(|n| (n.width, n.sizing.reason.says(|l| doc.layer_name(l))));
        let mut rest = area;
        let head = rest.cut_top(62.0).inset(theme::PADDING, 0.0);
        let place = Area { y: head.y + 10.0, h: 18.0, ..head };
        let word = match kind {
            Kind::One => "Track".to_owned(),
            Kind::Pair => "Pair".to_owned(),
            Kind::Several => format!("{count} tracks side by side"),
        };
        self.ui.text(place, Side::Left, &word, text(theme::SMALL, theme::QUIET));
        let name = Area { y: head.y + 29.0, h: 22.0, w: head.w - 28.0, ..head };
        self.ui.text(name, Side::Left, &title, text(theme::TITLE, theme::TEXT).semibold());
        let close = Area::new(area.right() - 36.0, area.y + 8.0, 28.0, 28.0);
        if self.ui.icon_button("no track", close, Icon::Close, false) {
            self.drop_tool();
            return;
        }
        let shown = |l: f64| unit.length((l / 1e3).round() * 1e3);
        let rows = [
            Some(("Layer", layer)),
            Some(("Length", length.map_or("–".to_owned(), shown))),
            apart.map(|a| ("One line is longer by", shown(a))),
        ];
        for (label, value) in rows.into_iter().flatten() {
            let row = rest.cut_top(theme::ROW).inset(theme::PADDING, 0.0);
            self.ui.text(row, Side::Left, label, text(theme::BODY, theme::QUIET));
            self.ui.text(row, Side::Right, &value, text(theme::BODY, theme::TEXT));
        }
        let mut resize = None;
        let sizes = [
            Some(("Width", size(width), ways.wish.width.is_some())),
            (kind != Kind::One).then(|| ("Gap", size(gap), ways.wish.gap.is_some())),
            Some(("Via", via, ways.wish.via.is_some())),
        ];
        for (label, value, is_chosen) in sizes.into_iter().flatten() {
            let mut row = rest.cut_top(theme::BUTTON).inset(theme::PADDING, 1.0);
            let more = row.cut_right(24.0);
            let mut place = row;
            let used = self.ui.text(place, Side::Left, label, text(theme::BODY, theme::QUIET));
            place.cut_left(used + 10.0);
            if is_chosen {
                let auto = place.cut_left(40.0);
                if self.ui.button(&format!("{label} auto"), auto, "Auto", false) {
                    resize = Some((label, None));
                }
            }
            let less = place.cut_left(0.0);
            let style = text(theme::BODY, theme::TEXT);
            let w = self.ui.width(&value, style) + 8.0;
            let value_at = place.cut_right(w);
            let less = Area { x: value_at.x - 24.0, w: 24.0, ..less };
            self.ui.text(value_at, Side::Center, &value, style);
            if self.ui.button(&format!("{label} less"), less, "−", false) {
                resize = Some((label, Some(false)));
            }
            if self.ui.button(&format!("{label} more"), more, "+", false) {
                resize = Some((label, Some(true)));
            }
            // Why it is so wide, or how wide it should be.
            if let Some((needed, why)) = needs.as_ref().filter(|_| label == "Width") {
                let line = match width == *needed || !is_chosen {
                    true => why.clone(),
                    false => format!("{}: {why}", unit.length(*needed as f64)),
                };
                let row = rest.cut_top(20.0).inset(theme::PADDING, 0.0);
                self.ui.text(row, Side::Right, &line, text(theme::SMALL, theme::QUIET));
            }
        }
        match resize {
            Some(("Width", Some(more))) => self.widen(more),
            Some(("Gap", Some(more))) => self.part_lines(more),
            Some((_, Some(more))) => self.resize_via(more),
            Some((label, None)) => {
                let wish = &mut self.habits.ways.wish;
                match label {
                    "Width" => wish.width = None,
                    "Gap" => wish.gap = None,
                    _ => wish.via = None,
                }
                self.use_ways();
            }
            None => {}
        }
        let quiet = text(theme::SMALL, theme::QUIET);
        let caption = |rest: &mut Area| {
            let row = rest.cut_top(26.0).inset(theme::PADDING, 0.0);
            Area { y: row.y + 3.0, ..row }
        };
        if !self.laying().is_some_and(|t| t.only_pairs) {
            self.ui.text(caption(&mut rest), Side::Left, "At a pair of nets, such as USB", quiet);
            let mut row = rest.cut_top(theme::BUTTON).inset(theme::PADDING - 2.0, 0.0);
            let w = row.w / 2.0;
            for (both, label) in [(true, "Lay both lines"), (false, "Lay one line")] {
                let place = row.cut_left(w).inset(2.0, 0.0);
                if self.ui.button(label, place, label, ways.pairs == both) && ways.pairs != both {
                    self.use_pairs(both);
                }
            }
        }
        if alike > 1 && !self.laying().is_some_and(|t| t.only_pairs) {
            self.ui.text(caption(&mut rest), Side::Left, "Beside it, to the same part", quiet);
            let mut row = rest.cut_top(theme::BUTTON).inset(theme::PADDING - 2.0, 0.0);
            let w = row.w / 2.0;
            let is_all = kind == Kind::Several;
            for (all, label) in
                [(true, format!("Lay all {alike}")), (false, "Lay only one".to_owned())]
            {
                let place = row.cut_left(w).inset(2.0, 0.0);
                if self.ui.button(&label, place, &label, is_all == all) && is_all != all {
                    self.take_alike(all);
                }
            }
        }
        self.ui.text(caption(&mut rest), Side::Left, "At pads smaller than the track", quiet);
        let mut row = rest.cut_top(theme::BUTTON).inset(theme::PADDING - 2.0, 0.0);
        let w = row.w / 2.0;
        for (necks, label) in [(true, "Get narrower"), (false, "Keep the width")] {
            let place = row.cut_left(w).inset(2.0, 0.0);
            if self.ui.button(label, place, label, ways.necks == necks) && ways.necks != necks {
                self.use_necks(necks);
            }
        }
        self.ui.text(caption(&mut rest), Side::Left, "What is in the way", quiet);
        let mut row = rest.cut_top(theme::BUTTON).inset(theme::PADDING - 2.0, 0.0);
        let modes = [
            (Mode::Shove, "Push"),
            (Mode::WalkAround, "Go around"),
            (Mode::MarkObstacles, "Ignore"),
        ];
        let w = row.w / 3.0;
        for (mode, label) in modes {
            let place = row.cut_left(w).inset(2.0, 0.0);
            if self.ui.button(label, place, label, ways.mode == mode) && ways.mode != mode {
                self.habits.ways.mode = mode;
                self.use_ways();
            }
        }
        rest.cut_top(10.0);
        for tip in self.track_tips().to_vec() {
            let mut line = rest.cut_top(theme::ROW).inset(theme::PADDING, 0.0);
            let dot = line.cut_left(14.0);
            let dot = Area::new(dot.x, dot.y + dot.h / 2.0 - 3.0, 6.0, 6.0);
            self.ui.fill(dot, 3.0, color_of(tip.level));
            self.ui.text(line, Side::Left, &tip.title, text(theme::BODY, theme::TEXT).semibold());
            let says = Area { x: line.x, w: line.w, ..rest };
            let used = self.ui.paragraph(says, &tip.says, 18.0, text(theme::SMALL, theme::QUIET));
            rest.cut_top(used + 6.0);
            if rest.h < theme::ROW + 18.0 {
                break;
            }
        }
    }
}

impl Document {
    /// `USB_D+` for one net, `USB_D+ / -` for a pair, and `USB_D+ and 2 more` for others.
    pub(crate) fn name_of_nets(&self, nets: &[NetId]) -> Option<String> {
        let name = |n: &NetId| ecad_schematic::unescape(self.net_name(*n));
        let mut names = nets.iter().filter(|&&n| n != NetId::NONE).map(name);
        let (first, second, more) = (names.next()?, names.next(), names.count());
        Some(match second {
            Some(second) if more == 0 => {
                let same = first.chars().zip(second.chars()).take_while(|(a, b)| a == b).count();
                format!("{first} / {}", second.chars().skip(same).collect::<String>())
            }
            Some(_) => format!("{first} and {} more", more + 1),
            None => first,
        })
    }

    /// What was drawn for a track or via.
    pub(crate) fn item_of(&self, p: Place) -> Option<u32> {
        match p {
            Place::Track(i) => Some(self.first_track + i),
            Place::Via(i) => Some(self.first_via + i),
            Place::Pad(f, i) => self.pad_item(f, i),
            _ => None,
        }
    }
}
