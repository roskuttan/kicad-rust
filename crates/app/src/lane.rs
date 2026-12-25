//! The router on a thread of its own. The window sends what the user does and shows what comes
//! back, so a step that takes long never holds up a frame.

use crate::app::Wake;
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
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// Whether the two lines of a differential pair are laid together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Lines {
    One,
    /// Both, where a track starts at one line of a pair and the other one is next to it.
    Fitting,
    /// Both, and nothing else.
    Both,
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
    /// One, or both of a pair with the positive one first.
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

/// How things are once `count` things that were asked for are done.
pub(crate) struct Answer {
    pub count: usize,
    /// Where a click would go now, and whether it is on something.
    pub spot: Option<(Pt, bool)>,
    /// What it would be on, if that is on the board.
    pub on: Option<Place>,
    /// Where the second line of a pair would start with a click.
    pub second: Option<Pt>,
    /// The width of the track, the gap of a pair, and the diameter and drill of a via.
    pub width: Nm,
    pub gap: Nm,
    pub via: (Nm, Nm),
    pub laid: Option<Laid>,
    pub refusal: Option<Refusal>,
    /// What was to be dragged can't be, at least not together.
    pub is_stuck: bool,
}

#[allow(clippy::large_enum_variant)] // There are only few of them at any time.
pub(crate) enum News {
    Now(Answer),
    /// What to change on the board, after so many things that were asked for. The thread ends with
    /// this, as it needs the new board.
    Done(Changes, usize),
}

/// The thread, seen from the window. It ends when this goes away.
pub(crate) struct Lane {
    asks: Sender<Ask>,
    news: Receiver<News>,
    /// What it has not done yet, as far as it has said so.
    waiting: VecDeque<Ask>,
    /// How many things it has done.
    done: usize,
}

impl Lane {
    pub fn new(board: Arc<Board>, how: How, wake: Wake) -> Lane {
        let (asks, asked) = channel();
        let (send, news) = channel();
        std::thread::spawn(move || {
            let tell = |n: News| {
                let heard = send.send(n).is_ok();
                wake();
                heard
            };
            let end = work(&board, how, &asked, |a| tell(News::Now(a)));
            // First, so that changing the board does not have to copy it.
            drop(board);
            if let Some((changes, count)) = end {
                tell(News::Done(changes, count));
            }
        });
        Lane { asks, news, waiting: VecDeque::new(), done: 0 }
    }

    pub fn ask(&mut self, ask: Ask) {
        self.waiting.push_back(ask.clone());
        // Once it has ended, what waits is for the next one.
        let _ = self.asks.send(ask);
    }

    /// What it has not done yet, in order.
    pub fn waiting(&self) -> &VecDeque<Ask> {
        &self.waiting
    }

    /// What it has found out, if there is something new by then.
    pub fn hear(&mut self, until: Instant) -> Result<News, RecvTimeoutError> {
        let left = match self.waiting.is_empty() {
            true => Duration::ZERO,
            false => until.saturating_duration_since(Instant::now()),
        };
        let news = self.news.recv_timeout(left)?;
        let (News::Done(_, count) | News::Now(Answer { count, .. })) = &news;
        self.waiting.drain(..count - self.done);
        self.done = *count;
        Ok(news)
    }
}

/// Does what is asked for until there is something to change on the board. Gives that, and how
/// many things it has done.
fn work(
    board: &Board,
    how: How,
    asked: &Receiver<Ask>,
    mut tell: impl FnMut(Answer) -> bool,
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
        for_pair: false,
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
        if !tell(hand.answer(count, refusal)) {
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
    /// Whether it was to be a pair.
    for_pair: bool,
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
                let changes = self.start.is_some_and(|s| self.takes_pair(s.0) != self.for_pair);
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
        let mut items = [spot.item, None];
        self.for_pair = self.takes_pair(spot);
        let as_pair = self.for_pair.then(|| {
            items[1] = self.router.starts_of_pair(spot).map(|s| s.items[1]);
            self.router.start_pair(spot, layer, self.wish)
        });
        match as_pair {
            Some(Ok(())) => {}
            Some(Err(why)) if self.lines == Lines::Both => return Err(why),
            _ => self.router.start_route(spot, layer, self.wish)?,
        }
        if self.kept.is_none() {
            self.starts.clear();
        }
        for item in items.into_iter().flatten() {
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
            Lines::Fitting => {
                self.is_paired(spot)
                    && self.router.starts_of_pair(spot).is_some_and(|s| s.is_likely)
            }
        }
    }

    fn end(&mut self) -> Option<Changes> {
        self.start = None;
        self.clicks = 0;
        // What the router gives has all that was kept before.
        self.router.finish(false).or(self.kept.take())
    }

    /// The track so far stays, and a new one goes on from there.
    fn go_on_with(&mut self, settings: Settings) -> Result<(), Refusal> {
        let pointer = self.at.map(|a| a.1.at);
        let from = self.router.all_ends().into_iter().map(|e| e.0);
        // If only one line of a pair goes on, it is the one that the user points at.
        let from = from.min_by_key(|p| pointer.map(|at| p.distance_sq(at)));
        let layer = self.router.layer().or(self.at.map(|a| a.1.layer));
        let (Some(from), Some(layer)) = (from.or(self.start.map(|s| s.0.at)), layer) else {
            return Ok(());
        };
        self.kept = self.router.finish(false).or(self.kept.take());
        self.router.settings = settings;
        let here =
            Pointer { at: from, reach: 0, grid: None, snaps: true, layer, ..self.at_or(from) };
        let spot = self.router.spot(&here);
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

    fn answer(&mut self, count: usize, refusal: Option<Refusal>) -> Answer {
        let (spot, layer) = self.at.map_or((Spot::default(), Layer::F_CU), |(s, p)| (s, p.layer));
        let is_new = self.start.is_none() && self.takes_pair(spot);
        let second = self.router.starts_of_pair(spot).filter(|_| is_new).map(|s| s.at[1]);
        let sizes = second.and_then(|_| self.router.pair_sizes(spot, layer));
        let sizes = sizes.unwrap_or_else(|| self.router.sizes(spot, layer));
        Answer {
            count,
            spot: self.at.map(|(s, _)| (s.at, s.item.is_some())),
            on: spot.item.and_then(|i| self.router.place(i)),
            second,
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
            lines,
            is_ok: self.router.is_ok(),
            hidden: changes.hidden().collect(),
            pushed: self.draw(pushed),
            head: self.draw(head),
            own: Arc::new(all),
        })
    }

    fn draw(&mut self, all: Vec<Copper>) -> Scene {
        self.blank.tracks.clear();
        self.blank.vias.clear();
        for copper in all {
            match copper {
                Copper::Track(t) => self.blank.tracks.push(t),
                Copper::Via(v) => self.blank.vias.push(*v),
            }
        }
        ecad_scene::build(&self.blank)
    }
}

fn copper_net(c: &Copper) -> NetId {
    match c {
        Copper::Track(t) => t.net,
        Copper::Via(v) => v.net,
    }
}

/// An empty board that draws tracks and vias as this one does.
fn blank_like(board: &Board) -> Board {
    let mut blank = Board::parse(BLANK).expect("the blank board is a board");
    blank.layers.clone_from(&board.layers);
    blank.nets.clone_from(&board.nets);
    (blank.margins, blank.tented) = (board.margins, board.tented);
    blank
}
