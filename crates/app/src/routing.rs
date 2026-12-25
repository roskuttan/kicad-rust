//! The tool that lays tracks, and drags them. The router itself works beside the window, see
//! `lane.rs`.

use crate::advice::why;
use crate::app::{App, DOUBLE_CLICK, STEADY};
use crate::camera::Point;
use crate::document::{Document, Target};
use crate::drawing::Drawing;
use crate::guide_view::color_of;
use crate::icons::Icon;
use crate::input::Key;
use crate::lane::{Answer, Ask, Laid, Lane, News};
use crate::theme;
use crate::ui::{Area, Side, text};
use ecad_board::{Layer, LayerSet, NetId};
use ecad_geom::{Nm, Pt, pt};
use ecad_route::{Changes, Grid, Mode, Place, Pointer, Refusal, Settings, Wish};
use ecad_rules::Item;
use ecad_scene::{Source, Surface};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

/// How near the pointer has to come to jump to a pad, a via or a track, in points.
const PULL: f64 = 9.0;
/// How long a frame waits for the router. Most steps take less, and so are seen at once.
const WAIT: Duration = Duration::from_millis(4);
/// How long a command waits for a track to be put on the board.
const PATIENCE: Duration = Duration::from_secs(2);
/// Widths that are often used.
const WIDTHS: [Nm; 13] = [
    100_000, 150_000, 200_000, 250_000, 300_000, 400_000, 500_000, 600_000, 800_000, 1_000_000,
    1_500_000, 2_000_000, 3_000_000,
];
/// Vias that are often used: diameter and drill.
const VIAS: [(Nm, Nm); 7] = [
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
}

impl Default for Ways {
    fn default() -> Ways {
        Ways { mode: Mode::Shove, wish: Wish::default() }
    }
}

impl Ways {
    fn settings(&self) -> Settings {
        let allow_violations = self.mode == Mode::MarkObstacles;
        Settings { mode: self.mode, allow_violations, ..Settings::default() }
    }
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
    width: Nm,
    via: (Nm, Nm),
    /// The sizes that the router was told to take.
    wish: Wish,
    pub laid: Option<Laid>,
    /// Items of the board that are not in their place now, in order.
    pub hidden: Vec<u32>,
}

impl Laying {
    fn new(layer: Layer, before: Option<Surface>, wish: Wish) -> Laying {
        Laying {
            lane: None,
            is_on: false,
            at: None,
            layer,
            before,
            pressed: [0.0; 2],
            spot: None,
            on: None,
            width: 0,
            via: (0, 0),
            wish,
            laid: None,
            hidden: Vec::new(),
        }
    }

    /// Forgets what is begun.
    pub fn clear(&mut self) {
        let (layer, before) = (self.layer, self.before);
        let (width, via) = (self.width, self.via);
        *self = Laying { width, via, ..Laying::new(layer, before, self.wish) };
    }

    /// Whether the router still has something to do.
    fn is_due(&self) -> bool {
        self.lane.as_ref().is_some_and(|l| !l.waiting().is_empty())
    }
}

/// The next one up or down.
fn step<T: Copy + Ord>(all: &[T], now: T, up: bool) -> Option<T> {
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
            "This net is not half of a pair. Name both the same, but for + and - or P and N at the end"
        }
        Refusal::NoOtherHalf => "The other net of the pair has nothing to connect here",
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
        self.laying().is_some_and(Laying::is_due)
    }

    /// The track that is being laid or dragged, its other copper that moves aside, and the items
    /// of the board that are hidden meanwhile.
    pub fn laid(&self) -> Option<(&ecad_scene::Scene, &ecad_scene::Scene, &[u32])> {
        let t = self.laying()?;
        t.laid.as_ref().map(|l| (&l.head, &l.pushed, t.hidden.as_slice()))
    }

    /// Takes up the tool. If it is in use already, it starts a track where the pointer is, or
    /// goes away if nothing is there.
    pub(crate) fn take_track(&mut self) {
        let aim = self.pointer.filter(|_| !self.over_ui()).map(|p| (p, self.aim(p)));
        if let Some(t) = self.laying().filter(|_| !self.is_dragging_copper()) {
            match aim.filter(|_| t.spot.is_some_and(|s| s.1)) {
                Some((_, Some(at))) => self.route(Ask::Start(at)),
                _ => drop(self.drop_tool()),
            }
            return;
        }
        let Some(doc) = &self.doc else { return };
        let goal = doc.shown_ends();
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
        self.drawing = Some(Drawing::laying(Laying::new(layer, before, wish)));
        self.show_track_layer();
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

    /// The only track or via among these, for the router to drag.
    pub(crate) fn one_copper(&self, targets: &[Target]) -> Option<Place> {
        let (doc, &[Target::Item(i)]) = (self.doc.as_ref()?, targets) else { return None };
        match doc.item(i).source {
            Source::Track(n) => Some(Place::Track(n)),
            Source::Via(n) => Some(Place::Via(n)),
            _ => None,
        }
    }

    /// Whether a track or via is being dragged.
    pub(crate) fn is_dragging_copper(&self) -> bool {
        self.drawing.as_ref().is_some_and(|d| d.laying.is_some() && d.once)
    }

    /// Lets a track or via follow the pointer, and all that is connected to it or in its way.
    pub(crate) fn drag_copper(&mut self, what: Place, target: Target, held_at: Option<Point>) {
        let Some(doc) = &self.doc else { return };
        let layer = match what {
            Place::Track(i) => doc.board.tracks[i as usize].layer,
            _ => Layer::F_CU,
        };
        let grab = held_at.or(self.pointer.filter(|_| !self.over_ui()));
        let at = grab.map(|p| self.board_point(p));
        let at = at.unwrap_or(crate::change::middle(doc.bounds_of(&[target])));
        self.select(vec![target]);
        self.hover(None);
        self.drag = None;
        let wish = self.habits.ways.wish;
        let mut drawing = Drawing::laying(Laying { is_on: true, ..Laying::new(layer, None, wish) });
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
        let new = || Lane::new(doc.board.clone(), settings, t.wish, self.wake.clone());
        t.lane.get_or_insert_with(new).ask(ask);
    }

    /// The pointer as the router needs it.
    fn aim(&self, p: Point) -> Option<Pointer> {
        let layer = self.laying().map_or(Layer::F_CU, |t| t.layer);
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
        let Some(d) = &mut self.drawing else { return };
        let Some(t) = &mut d.laying else { return };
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
        let shift = self.ui.input.mods.shift;
        let drags = self.is_dragging_copper();
        let Some(t) = self.laying_mut() else { return false };
        let ask = match key {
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
            Ok(News::Now(a)) => self.take_answer(a),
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
        (t.width, t.via) = (a.width, a.via);
        t.laid = a.laid;
        if !t.is_due() {
            t.is_on = t.laid.is_some();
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
        if once && !is_on {
            self.drop_tool();
        }
    }

    /// Puts the result on the board.
    fn put_track(&mut self, changes: &Changes) {
        let drags = self.is_dragging_copper();
        let before = self.laying_mut().and_then(|t| t.lane.take());
        let label = if drags { "Drag a track" } else { "Lay a track" };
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

    fn use_ways(&mut self) {
        let mut wish = self.habits.ways.wish;
        wish.width = wish.width.or(self.needed_width().map(|n| n.0));
        let settings = self.habits.ways.settings();
        if let Some(t) = self.laying_mut() {
            t.wish = wish;
        }
        self.route(Ask::Use(settings, wish));
    }

    /// Tells the router when a track needs other sizes than before.
    pub(crate) fn keep_sizes(&mut self) {
        let Some(t) = self.laying().filter(|_| !self.is_dragging_copper()) else { return };
        let chosen = self.habits.ways.wish.width;
        if t.wish.width != chosen.or(self.needed_width().map(|n| n.0)) {
            self.use_ways();
        }
    }

    /// The net and layer of the track, or of what one could start at now, and what it starts at.
    pub(crate) fn track_net(&self) -> Option<(NetId, Layer, Option<Place>)> {
        let (t, doc) = (self.laying()?, self.doc.as_ref()?);
        if let Some(l) = &t.laid {
            return (l.net != NetId::NONE).then_some((l.net, l.layer, l.start));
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
        let chosen = self.habits.ways.wish.width;
        let now = chosen.or(self.needed_width().map(|n| n.0)).unwrap_or(t.width);
        let Some(width) = step(&WIDTHS, now, wider) else { return };
        self.habits.ways.wish.width = Some(width);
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
        let Some((at, caught)) = self.laying().and_then(|t| t.spot) else { return };
        let k = self.ui.scale as f64;
        let [x, y] = self.camera.to_screen([at.x as f64, at.y as f64]);
        let r = if caught { 6.0 } else { 2.5 };
        let fill = if caught { self.ui.light.fade(0.18) } else { self.ui.light };
        let place = Area::new((x / k) as f32 - r, (y / k) as f32 - r, 2.0 * r, 2.0 * r);
        self.ui.frame(place, r, fill, self.ui.light);
    }

    pub(crate) fn track_note(&self) -> Option<String> {
        let (t, doc) = (self.laying()?, self.doc.as_ref()?);
        let name = |l: &Laid| match l.net {
            NetId::NONE => String::new(),
            n => format!("{}   ", ecad_schematic::unescape(doc.net_name(n))),
        };
        Some(match &t.laid {
            Some(l) if l.is_drag && !l.is_ok => {
                format!("{}Too close here, it would go back   Esc cancels", name(l))
            }
            Some(l) if l.is_drag => format!("{}Others move aside   Esc cancels", name(l)),
            Some(l) if l.places_via => {
                format!("{}Click puts the via down, V takes it away", name(l))
            }
            Some(l) => format!(
                "{}Click sets a corner, double click ends   V via   F other bend   W wider",
                name(l)
            ),
            None if t.is_on => return None,
            None => {
                let layer = doc.layer_name(t.layer);
                format!("Track   Click on a pad or track to start   On {layer}")
            }
        })
    }

    /// From the tip of the track to where its net still has to go, and which group of the net the
    /// track belongs to.
    pub(crate) fn track_goal(&self) -> Option<(NetId, u32, Option<[Pt; 2]>)> {
        let (doc, laid) = (self.doc.as_ref()?, self.laying()?.laid.as_ref()?);
        if laid.is_drag {
            return None;
        }
        let node = doc.node(Target::Item(doc.item_of(laid.start?)?));
        let places = doc.loose.as_ref()?.places_of(laid.net);
        let group = places.iter().find(|a| a.node == node)?.group;
        let others = places.iter().filter(|a| a.group != group).map(|a| a.at);
        let nearest = others.min_by_key(|p| p.distance_sq(laid.to));
        Some((laid.net, group, nearest.map(|p| [laid.to, p])))
    }

    /// What the track is like and what can be chosen, at the side.
    pub(crate) fn track_panel(&mut self, area: Area) {
        let (Some(t), Some(doc)) = (self.laying(), &self.doc) else { return };
        let (title, length) = match &t.laid {
            Some(l) if l.net != NetId::NONE => {
                (ecad_schematic::unescape(doc.net_name(l.net)), Some(l.length))
            }
            Some(l) => ("No net".to_owned(), Some(l.length)),
            None => ("New track".to_owned(), None),
        };
        let unit = self.unit;
        let layer = doc.layer_name(t.layer).to_owned();
        let ways = self.habits.ways.clone();
        let width = ways.wish.width.unwrap_or(t.width);
        let via = ways.wish.via.unwrap_or(t.via);
        let size = |v: Nm| if v > 0 { unit.length(v as f64) } else { "by the rules".to_owned() };
        let short = |v: Nm| unit.length(v as f64).split(' ').next().unwrap_or("").to_owned();
        let via = if via.0 > 0 { format!("{} / {}", short(via.0), size(via.1)) } else { size(0) };

        let needs = self.needed_width().map(|(w, s)| (w, s.width, why(&s.reason, doc)));
        let mut rest = area;
        let head = rest.cut_top(62.0).inset(theme::PADDING, 0.0);
        let kind = Area { y: head.y + 10.0, h: 18.0, ..head };
        self.ui.text(kind, Side::Left, "Track", text(theme::SMALL, theme::QUIET));
        let name = Area { y: head.y + 29.0, h: 22.0, w: head.w - 28.0, ..head };
        self.ui.text(name, Side::Left, &title, text(theme::TITLE, theme::TEXT).semibold());
        let close = Area::new(area.right() - 36.0, area.y + 8.0, 28.0, 28.0);
        if self.ui.icon_button("no track", close, Icon::Close, false) {
            self.drop_tool();
            return;
        }
        let length = length.map_or("–".to_owned(), |l| unit.length((l / 1e3).round() * 1e3));
        let rows = [("Layer", layer), ("Length", length)];
        for (label, value) in rows {
            let row = rest.cut_top(theme::ROW).inset(theme::PADDING, 0.0);
            self.ui.text(row, Side::Left, label, text(theme::BODY, theme::QUIET));
            self.ui.text(row, Side::Right, &value, text(theme::BODY, theme::TEXT));
        }
        let mut resize = None;
        let sizes = [
            ("Width", size(width), ways.wish.width.is_some()),
            ("Via", via, ways.wish.via.is_some()),
        ];
        for (label, value, is_chosen) in sizes {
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
            if let Some((used, needed, why)) = needs.as_ref().filter(|_| label == "Width") {
                let line = match width == *needed || (!is_chosen && used == needed) {
                    true => why.clone(),
                    false => format!("{}: {why}", unit.length(*needed as f64)),
                };
                let row = rest.cut_top(20.0).inset(theme::PADDING, 0.0);
                self.ui.text(row, Side::Right, &line, text(theme::SMALL, theme::QUIET));
            }
        }
        match resize {
            Some(("Width", Some(more))) => self.widen(more),
            Some((_, Some(more))) => self.resize_via(more),
            Some((label, None)) => {
                let wish = &mut self.habits.ways.wish;
                if label == "Width" {
                    wish.width = None
                } else {
                    wish.via = None
                }
                self.use_ways();
            }
            None => {}
        }
        let caption = rest.cut_top(26.0).inset(theme::PADDING, 0.0);
        let quiet = text(theme::SMALL, theme::QUIET);
        self.ui.text(
            Area { y: caption.y + 3.0, ..caption },
            Side::Left,
            "What is in the way",
            quiet,
        );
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
