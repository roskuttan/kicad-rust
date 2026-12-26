//! The router on a thread of its own.

use crate::app::Wake;
use crate::beside;
use crate::document::track_length;
use crate::update::BLANK;
use ecad_board::{Board, Layer, NetId, Track, Via};
use ecad_geom::{Nm, Pt};
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_route::{Changes, Copper, Place, Pointer, Refusal, Router, Settings, Spot, Wish};
use ecad_rules::{Item, Rules};
use ecad_scene::Scene;
use ecad_shape::Places;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

/// Whether the two lines of a differential pair are laid together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Lines {
    One,
    /// Both, where a track starts at one line of a pair and the other one is next to it.
    Fitting,
    /// Both, and nothing else.
    Both,
    /// All that start side by side and go to the same part. Where there are none, as `Fitting`.
    All,
}

/// What a track is, or would be if it started here.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Kind {
    #[default]
    One,
    Pair,
    /// Several side by side.
    Several,
}

/// How tracks are laid.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct How {
    pub settings: Settings,
    pub wish: Wish,
    pub lines: Lines,
}

/// What the user does, in order.
#[derive(Clone, Debug)]
pub(crate) enum Ask {
    /// The pointer is here now. Of several in a row only the last one counts.
    To(Pointer),
    /// Starts a track if there is something here to start at.
    Start(Pointer),
    /// Takes what is here along with the next track, or leaves it out again.
    Also(Pointer),
    /// Starts at all of these at once. The pointer is here.
    Several(Vec<Place>, Pointer),
    /// Starts a track, or keeps it up to here. The second click of a `double` one ends it.
    Click {
        at: Pointer,
        double: bool,
    },
    /// Takes hold of tracks and vias. The pointer is at the first one.
    Drag {
        what: Vec<Place>,
        at: Pointer,
    },
    /// Puts a via at the pointer, or takes it away again.
    Via,
    Layer(Layer),
    /// Bends the other way.
    Flip,
    /// Takes the last click back.
    Back,
    /// Ends the track at the last click. What is dragged goes back.
    End,
    /// How to go on from now on.
    Use(How),
}

/// All that the nets of a track have got since it was started.
#[derive(Debug, Default)]
pub(crate) struct Own {
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
}

/// A track that is being laid, or what is being dragged.
#[derive(Clone, Debug)]
pub(crate) struct Laid {
    pub is_drag: bool,
    /// One line of a pair is dragged. The other one may come along.
    pub is_half: bool,
    pub layer: Layer,
    pub places_via: bool,
    /// The vias fit where the track got to.
    pub has_room: bool,
    pub kind: Kind,
    /// One, both of a pair with the positive one first, or all of several.
    pub lines: Vec<LaidLine>,
    /// False if it is too close to something and cannot stay there.
    pub is_ok: bool,
    /// Tracks and vias that are not where they were.
    pub hidden: Vec<Place>,
    /// The new track, or what is dragged.
    pub head: Scene,
    pub own: Arc<Own>,
    /// Other things in their new places.
    pub pushed: Scene,
}

#[derive(Clone, Debug)]
pub(crate) struct LaidLine {
    pub net: NetId,
    /// What it started at.
    pub start: Option<Place>,
    /// Where it got to, which may be short of the pointer.
    pub to: Pt,
    pub length: f64,
}

/// How things are now.
pub(crate) struct Answer {
    /// Where a click would go now, and whether it is on something.
    pub spot: Option<(Pt, bool)>,
    /// What it would be on, if that is on the board.
    pub on: Option<Place>,
    /// Where the other lines would start with a click.
    pub others: Vec<Pt>,
    /// What would start with a click.
    pub kind: Kind,
    /// How many tracks go the same way from here, with this one.
    pub alike: usize,
    /// The width of the track, the gap between lines, and the diameter and drill of a via.
    pub width: Nm,
    pub gap: Nm,
    pub via: (Nm, Nm),
    pub laid: Option<Laid>,
    pub refusal: Option<Refusal>,
    /// What was to be dragged can't be, at least not together.
    pub is_stuck: bool,
}

/// The thread, seen from the window.
pub(crate) type Lane = beside::Lane<Ask, Answer, Changes>;

impl Lane {
    pub fn route(board: Arc<Board>, how: How, wake: Wake) -> Lane {
        Lane::new(wake, move |asked, tell| {
            let end = work(&board, how, asked, tell);
            // First, so that changing the board does not have to copy it.
            drop(board);
            end
        })
    }
}

/// Does what is asked for until there is something to change on the board. Gives that, and how
/// many things it has done.
fn work(
    board: &Board,
    how: How,
    asked: &Receiver<Ask>,
    tell: &mut dyn FnMut(Answer, usize) -> bool,
) -> Option<(Changes, usize)> {
    let rules = Rules::load(board, &Places::new(board));
    let places = Places::with_rules(board, &rules);
    let (mut router, intent) = std::thread::scope(|s| {
        let intent = s.spawn(|| Intent::of(board, &Roles::of(board), &rules));
        let router = Router::new(rules.on(board, &places), how.settings);
        (router, intent.join().expect("nets can be read"))
    });
    router.add_pairs(intent.pairs());
    router.set_wish(how.wish);
    let mut hand = Hand {
        board,
        router,
        wish: how.wish,
        lines: how.lines,
        paired: intent.pairs().flat_map(|(p, n)| [p, n]).collect(),
        blank: blank_like(board),
        at: None,
        start: None,
        dragged: None,
        is_stuck: false,
        kind: Kind::One,
        picked: Vec::new(),
        alike: None,
        starts: Vec::new(),
        clicks: 0,
        kept: None,
    };
    let mut count = 0;
    while let Ok(first) = asked.recv() {
        let mut all = std::iter::once(first).chain(asked.try_iter()).peekable();
        let mut refusal = None;
        while let Some(ask) = all.next() {
            count += 1;
            match ask {
                // The pointer has moved on since.
                Ask::To(_) if matches!(all.peek(), Some(Ask::To(_))) => {}
                ask => match hand.does(ask) {
                    Ok(None) => {}
                    Ok(Some(changes)) => return Some((changes, count)),
                    Err(why) => refusal = Some(why),
                },
            }
        }
        if !tell(hand.answer(refusal), count) {
            break;
        }
    }
    None
}

/// What holds the track.
struct Hand<'a> {
    board: &'a Board,
    router: Router<'a>,
    wish: Wish,
    lines: Lines,
    /// The nets of pairs that signals run on. Others only have such names, as `BAT+` and `BAT-`.
    paired: HashSet<NetId>,
    /// A board to draw on.
    blank: Board,
    /// Where the pointer is, and what it has jumped to.
    at: Option<(Spot, Pointer)>,
    /// Where the track or drag started, and whether it is a drag.
    start: Option<(Spot, bool)>,
    /// What is dragged, and where it was taken.
    dragged: Option<(Vec<Place>, Pointer)>,
    is_stuck: bool,
    /// What it was to be.
    kind: Kind,
    /// Where the lines start that were taken one by one.
    picked: Vec<Spot>,
    /// What goes the same way as a track from the last place, on this layer.
    alike: Option<(Spot, Layer, Vec<Spot>)>,
    /// What each net started at.
    starts: Vec<(NetId, Place)>,
    /// Those that have kept a part of the track.
    clicks: usize,
    /// What was laid before the router was told to go on in another way.
    kept: Option<Changes>,
}

impl Hand<'_> {
    /// Gives the changes to the board once a track or drag is complete.
    fn does(&mut self, ask: Ask) -> Result<Option<Changes>, Refusal> {
        if self.is_stuck {
            // The window has not heard of it yet.
            return Ok(None);
        }
        let is_drag = matches!(self.start, Some((_, true)));
        match ask {
            Ask::To(at) => {
                self.go_to(at);
            }
            Ask::Start(at) if self.start.is_none() => {
                let spot = self.go_to(at);
                if spot.item.is_some() {
                    self.begin(spot, at.layer)?;
                }
            }
            Ask::Also(at) if self.start.is_none() => {
                let spot = self.go_to(at);
                self.pick(spot, at.layer);
            }
            Ask::Several(all, at) if self.start.is_none() => {
                let spots = all.iter().filter_map(|&p| self.router.spot_on(p, &at));
                self.picked = spots.collect();
                if let Some(&first) = self.picked.first() {
                    self.begin(first, at.layer)?;
                }
                self.go_to(at);
            }
            Ask::Also(_) | Ask::Several(..) => {}
            Ask::Click { at, double } if self.start.is_none() => {
                let spot = self.go_to(at);
                if !double {
                    self.begin(spot, at.layer)?;
                }
            }
            Ask::Start(at) | Ask::Click { at, .. } if is_drag => {
                self.go_to(at);
                return Ok(self.end());
            }
            Ask::Click { at, double } => {
                let spot = self.go_to(at);
                let is_new = self.clicks == 0 && self.kept.is_none();
                let is_at_start = self.start.is_some_and(|(s, _)| s.at == spot.at);
                // There is nothing to lay yet. It is the second click of a double one, or the
                // track was started by key.
                if is_new && is_at_start && !self.router.is_placing_via() {
                    return Ok(None);
                }
                // A click on something to connect to is enough, even if the way there has more
                // corners than the track takes by itself.
                let is_led = spot.item.is_some() && self.router.lead_to(spot, double);
                // If it cannot go on from the last click, it ends there.
                let is_end =
                    if is_led { self.router.is_done() } else { self.router.fix(spot, double) };
                if is_end || double && !is_new {
                    return Ok(self.end());
                }
                self.clicks += 1;
                // The next piece starts with what the click left behind.
                self.go_to(at);
            }
            Ask::Start(_) => {}
            Ask::Drag { what, at } => {
                self.dragged = Some((what, at));
                self.is_stuck = !self.drag(at);
            }
            Ask::Via if self.router.is_placing_via() => self.router.remove_via(),
            Ask::Via => {
                let front = self.router.layer() == Some(Layer::F_CU);
                self.router.add_via(if front { Layer::B_CU } else { Layer::F_CU });
            }
            Ask::Layer(l) => self.router.set_layer(l),
            Ask::Flip => self.router.flip(),
            Ask::Back if is_drag => {}
            Ask::Back if self.clicks == 0 => {
                if self.kept.is_none() {
                    self.router.cancel();
                    self.start = None;
                    if self.lines == Lines::All {
                        self.picked.clear();
                    }
                }
            }
            Ask::Back => {
                self.clicks -= 1;
                self.router.undo();
                if let Some((_, at)) = self.at {
                    self.go_to(at);
                }
            }
            Ask::End if is_drag => {
                self.router.cancel();
                self.start = None;
            }
            Ask::End => return Ok(self.end()),
            Ask::Use(How { settings, wish, lines }) => {
                self.wish = wish;
                let before = std::mem::replace(&mut self.lines, lines);
                if is_drag {
                    self.router.settings = settings;
                    if (before == Lines::One) != (lines == Lines::One) {
                        // Once more from the start.
                        self.is_stuck =
                            !self.drag(self.at.map_or(self.at_or(Pt::default()), |a| a.1));
                    }
                    return Ok(None);
                }
                let lays = self.start.is_some();
                if lines != before {
                    self.picked.clear();
                }
                let layer = self.router.layer();
                let now = self.start.zip(layer).map(|(s, l)| self.kind_at(s.0, l).0);
                if lines == Lines::All && before != lines && lays && now != Some(Kind::Several) {
                    self.lines = before;
                    return Err(Refusal::NothingBeside);
                }
                let changes = now.is_some_and(|k| k != self.kind);
                if lays && (changes || settings != self.router.settings) {
                    if let Err(why) = self.go_on_with(settings.clone()) {
                        // As before, then.
                        self.lines = before;
                        self.go_on_with(settings)?;
                        return Err(why);
                    }
                } else {
                    self.router.settings = settings;
                    self.router.set_wish(wish);
                }
            }
        }
        Ok(None)
    }

    fn go_to(&mut self, at: Pointer) -> Spot {
        let spot = self.router.spot(&at);
        self.at = Some((spot, at));
        self.router.go_to(spot);
        spot
    }

    /// Takes hold of what is dragged, and brings it to the pointer. False if that is not possible.
    fn drag(&mut self, to: Pointer) -> bool {
        self.router.cancel();
        self.start = None;
        let Some((what, from)) = &self.dragged else { return false };
        let Some(spot) = what.first().and_then(|&w| self.router.spot_on(w, from)) else {
            return false;
        };
        let others = if what.len() > 1 { self.router.items_of(&what[1..]) } else { Vec::new() };
        let usual = self.router.settings.drag_pairs;
        self.router.settings.drag_pairs = self.lines != Lines::One && self.is_paired(spot);
        let starts = self.router.start_drag_with(spot, &others, false);
        self.router.settings.drag_pairs = usual;
        if starts {
            self.start = Some((spot, true));
            self.go_to(to);
        }
        starts
    }

    /// Whether this belongs to a net of a pair that signals run on.
    fn is_paired(&self, spot: Spot) -> bool {
        spot.item.is_some_and(|i| self.paired.contains(&self.router.net_of(i)))
    }

    fn begin(&mut self, spot: Spot, layer: Layer) -> Result<(), Refusal> {
        let (kind, others) = self.kind_at(spot, layer);
        self.kind = kind;
        let mut items: Vec<_> = spot.item.into_iter().collect();
        let begun = match kind {
            Kind::One => Err(Refusal::NoPair),
            Kind::Pair => {
                items.extend(self.router.starts_of_pair(spot).map(|s| s.items[1]));
                self.router.start_pair(spot, layer, self.wish)
            }
            Kind::Several => {
                items = others.iter().filter_map(|s| s.item).collect();
                self.router.start_several(&others, layer, self.wish)
            }
        };
        match begun {
            // From now on it is about these, also on other layers.
            Ok(()) => self.picked = others,
            Err(why) if kind == Kind::Several || self.lines == Lines::Both => return Err(why),
            Err(_) => self.router.start_route(spot, layer, self.wish)?,
        }
        if self.kept.is_none() {
            self.starts.clear();
        }
        for item in items {
            let (net, place) = (self.router.net_of(item), self.router.place(item));
            if self.starts.iter().all(|s| s.0 != net) {
                self.starts.extend(place.map(|p| (net, p)));
            }
        }
        self.start = Some((spot, false));
        self.clicks = 0;
        Ok(())
    }

    /// Whether a pair would start here, and not a single track.
    fn takes_pair(&self, spot: Spot) -> bool {
        match self.lines {
            Lines::One => false,
            Lines::Both => true,
            Lines::Fitting | Lines::All => {
                self.is_paired(spot)
                    && self.router.starts_of_pair(spot).is_some_and(|s| s.is_likely)
            }
        }
    }

    /// What would start here. If it is several tracks, also where each of them starts.
    fn kind_at(&mut self, spot: Spot, layer: Layer) -> (Kind, Vec<Spot>) {
        if self.picked.len() > 1 {
            return (Kind::Several, self.picked.clone());
        }
        let takes_pair = self.takes_pair(spot);
        let all = match self.lines {
            Lines::All => self.alike(spot, layer),
            _ => Vec::new(),
        };
        match all.len() {
            0..=1 if !takes_pair => (Kind::One, Vec::new()),
            0..=2 if takes_pair => (Kind::Pair, Vec::new()),
            _ => (Kind::Several, all),
        }
    }

    /// Where the tracks start that go the same way as one from here, with this one.
    fn alike(&mut self, spot: Spot, layer: Layer) -> Vec<Spot> {
        if spot.item.is_none() {
            return Vec::new();
        }
        match &self.alike {
            Some((s, l, all)) if (s.item, *l) == (spot.item, layer) => all.clone(),
            _ => {
                let all = self.router.alike(spot, layer);
                self.alike = Some((spot, layer, all.clone()));
                all
            }
        }
    }

    /// Takes one more track along, or leaves it out again.
    fn pick(&mut self, spot: Spot, layer: Layer) {
        let Some(item) = spot.item else { return };
        if self.picked.is_empty() && self.lines == Lines::All {
            self.picked = self.alike(spot, layer);
        }
        let net = self.router.net_of(item);
        let before = self.picked.len();
        let router = &self.router;
        self.picked.retain(|s| s.item.is_some_and(|i| router.net_of(i) != net));
        if self.picked.len() == before && net != NetId::NONE {
            self.picked.push(spot);
        }
    }

    /// What is being laid. It was to be a pair, maybe, but there was no other half.
    fn kind_now(&self) -> Kind {
        match self.kind {
            Kind::Pair if !self.router.is_laying_pair() => Kind::One,
            kind => kind,
        }
    }

    fn end(&mut self) -> Option<Changes> {
        self.start = None;
        self.picked.clear();
        self.alike = None;
        self.clicks = 0;
        // What the router gives has all that was kept before.
        self.router.finish(false).or(self.kept.take())
    }

    /// The track so far stays, and a new one goes on from there.
    fn go_on_with(&mut self, settings: Settings) -> Result<(), Refusal> {
        let pointer = self.at.map(|a| a.1.at);
        let from: Vec<Pt> = self.router.all_ends().into_iter().map(|e| e.0).collect();
        let all = if self.picked.len() > 1 { from.clone() } else { Vec::new() };
        // If only one line of a pair goes on, it is the one that the user points at.
        let from = from.into_iter().min_by_key(|p| pointer.map(|at| p.distance_sq(at)));
        let layer = self.router.layer().or(self.at.map(|a| a.1.layer));
        let (Some(from), Some(layer)) = (from.or(self.start.map(|s| s.0.at)), layer) else {
            return Ok(());
        };
        self.kept = self.router.finish(false).or(self.kept.take());
        self.alike = None;
        self.router.settings = settings;
        let here = |at| Pointer { at, reach: 0, grid: None, snaps: true, layer, ..self.at_or(at) };
        let spot = self.router.spot(&here(from));
        self.picked = all.into_iter().map(|at| self.router.spot(&here(at))).collect();
        self.begin(spot, layer)?;
        if let Some((_, at)) = self.at {
            self.go_to(at);
        }
        Ok(())
    }

    fn at_or(&self, at: Pt) -> Pointer {
        let shown = ecad_board::LayerSet::ALL_COPPER;
        let any = Pointer { at, reach: 0, grid: None, snaps: true, layer: Layer::F_CU, shown };
        self.at.map_or(any, |a| a.1)
    }

    fn answer(&mut self, refusal: Option<Refusal>) -> Answer {
        let (spot, layer) = self.at.map_or((Spot::default(), Layer::F_CU), |(s, p)| (s, p.layer));
        let is_new = self.start.is_none();
        let (kind, all) = match is_new {
            true => self.kind_at(spot, layer),
            false => (self.kind_now(), Vec::new()),
        };
        let second = self.router.starts_of_pair(spot).filter(|_| is_new && kind == Kind::Pair);
        let taken = if self.picked.is_empty() || !is_new { &all } else { &self.picked };
        let mut others: Vec<Pt> = taken.iter().map(|s| s.at).collect();
        others.extend(second.map(|s| s.at[1]));
        let alike = if is_new { self.alike(spot, layer).len() } else { 0 };
        let sizes = second.and_then(|_| self.router.pair_sizes(spot, layer));
        let sizes = sizes.unwrap_or_else(|| self.router.sizes(spot, layer));
        Answer {
            spot: self.at.map(|(s, _)| (s.at, s.item.is_some())),
            on: spot.item.and_then(|i| self.router.place(i)),
            others,
            kind,
            alike,
            width: sizes.width,
            gap: sizes.gap,
            via: (sizes.via_diameter, sizes.via_drill),
            laid: self.laid(),
            refusal,
            is_stuck: self.is_stuck,
        }
    }

    /// How it all looks now.
    fn laid(&mut self) -> Option<Laid> {
        let (start, is_drag) = self.start?;
        let nets = self.router.nets();
        let changes = self.router.changes();
        let mut head = self.router.head();
        let (mut own, mut pushed) = (Vec::new(), Vec::new());
        for copper in changes.shown().filter(|&c| !head.contains(c)) {
            // What earlier clicks have kept is a part of the track.
            let is_own = !is_drag && nets.contains(&copper_net(copper));
            if is_own { own.push(copper.clone()) } else { pushed.push(copper.clone()) }
        }
        let has_room = head.iter().any(|c| matches!(c, Copper::Via(_)));
        head.append(&mut own);
        // All that a net has got, less what went away for it.
        let length = |net: NetId| {
            let lost = changes.hidden().map(|p| match p.on(self.board) {
                Item::Track(t) if t.net == net => track_length(t),
                _ => 0.0,
            });
            let new = head.iter().chain(&pushed).map(|c| match c {
                Copper::Track(t) if t.net == net => track_length(t),
                _ => 0.0,
            });
            new.sum::<f64>() - lost.sum::<f64>()
        };
        let ends = self.router.all_ends();
        let line = |(i, &net): (usize, &NetId)| LaidLine {
            net,
            start: self.starts.iter().find(|s| s.0 == net).map(|s| s.1),
            to: ends.get(i).map_or(start.at, |e| e.1),
            length: length(net),
        };
        let lines: Vec<LaidLine> = nets.iter().enumerate().map(line).collect();
        let mut all = Own::default();
        for copper in head.iter().filter(|_| !is_drag) {
            match copper {
                Copper::Track(t) => all.tracks.push(t.clone()),
                Copper::Via(v) => all.vias.push((**v).clone()),
            }
        }
        Some(Laid {
            is_drag,
            is_half: is_drag && self.is_paired(start),
            layer: self.router.layer().unwrap_or(Layer::F_CU),
            places_via: self.router.is_placing_via(),
            has_room,
            kind: if is_drag { Kind::One } else { self.kind_now() },
            lines,
            is_ok: self.router.is_ok(),
            hidden: changes.hidden().collect(),
            pushed: self.draw(pushed),
            head: self.draw(head),
            own: Arc::new(all),
        })
    }

    fn draw(&mut self, all: Vec<Copper>) -> Scene {
        draw(&mut self.blank, all)
    }
}

/// Draws nothing but these.
pub(crate) fn draw(blank: &mut Board, all: Vec<Copper>) -> Scene {
    blank.tracks.clear();
    blank.vias.clear();
    for copper in all {
        match copper {
            Copper::Track(t) => blank.tracks.push(t),
            Copper::Via(v) => blank.vias.push(*v),
        }
    }
    ecad_scene::build(blank)
}

pub(crate) fn copper_net(c: &Copper) -> NetId {
    match c {
        Copper::Track(t) => t.net,
        Copper::Via(v) => v.net,
    }
}

/// An empty board that draws tracks and vias as this one does.
pub(crate) fn blank_like(board: &Board) -> Board {
    let mut blank = Board::parse(BLANK).expect("the blank board is a board");
    blank.layers.clone_from(&board.layers);
    blank.nets.clone_from(&board.nets);
    (blank.margins, blank.tented) = (board.margins, board.tented);
    blank
}
