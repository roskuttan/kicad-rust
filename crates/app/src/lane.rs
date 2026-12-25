//! The router on a thread of its own. The window sends what the user does and shows what comes
//! back, so a step that takes long never holds up a frame.

use crate::app::Wake;
use crate::document::track_length;
use crate::update::BLANK;
use ecad_board::{Board, Layer, NetId, Track, Via};
use ecad_geom::{Nm, Pt};
use ecad_route::{Changes, Copper, Place, Pointer, Refusal, Router, Settings, Spot, Wish};
use ecad_rules::{Item, Rules};
use ecad_scene::Scene;
use ecad_shape::Places;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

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
    /// Takes hold of a track or via.
    Drag {
        what: Place,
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
    Use(Settings, Wish),
}

/// All that the net of a track has got since it was started.
#[derive(Debug, Default)]
pub(crate) struct Own {
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
}

/// A track that is being laid, or what is being dragged.
#[derive(Clone, Debug)]
pub(crate) struct Laid {
    pub is_drag: bool,
    pub net: NetId,
    pub layer: Layer,
    pub places_via: bool,
    /// What the track started at.
    pub start: Option<Place>,
    /// Where it got to, which may be short of the pointer.
    pub to: Pt,
    pub length: f64,
    /// False if what is dragged is too close to something.
    pub is_ok: bool,
    /// Tracks and vias that are not where they were.
    pub hidden: Vec<Place>,
    /// The new track, or what is dragged.
    pub head: Scene,
    pub own: Arc<Own>,
    /// Other things in their new places.
    pub pushed: Scene,
}

/// How things are once `count` things that were asked for are done.
pub(crate) struct Answer {
    pub count: usize,
    /// Where a click would go now, and whether it is on something.
    pub spot: Option<(Pt, bool)>,
    /// What it would be on, if that is on the board.
    pub on: Option<Place>,
    /// The width of the track, and the diameter and drill of a via.
    pub width: Nm,
    pub via: (Nm, Nm),
    pub laid: Option<Laid>,
    pub refusal: Option<Refusal>,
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
    pub fn new(board: Arc<Board>, settings: Settings, wish: Wish, wake: Wake) -> Lane {
        let (asks, asked) = channel();
        let (send, news) = channel();
        std::thread::spawn(move || {
            let tell = |n: News| {
                let heard = send.send(n).is_ok();
                wake();
                heard
            };
            let end = work(&board, settings, wish, &asked, |a| tell(News::Now(a)));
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
    settings: Settings,
    wish: Wish,
    asked: &Receiver<Ask>,
    mut tell: impl FnMut(Answer) -> bool,
) -> Option<(Changes, usize)> {
    let rules = Rules::load(board, &Places::new(board));
    let places = Places::with_rules(board, &rules);
    let mut hand = Hand {
        board,
        router: Router::new(rules.on(board, &places), settings),
        wish,
        blank: blank_like(board),
        at: None,
        start: None,
        clicks: 0,
        kept: None,
    };
    hand.router.set_wish(wish);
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
    /// A board to draw on.
    blank: Board,
    /// Where the pointer is, and what it has jumped to.
    at: Option<(Spot, Pointer)>,
    /// Where the track or drag started, and whether it is a drag.
    start: Option<(Spot, bool)>,
    /// Those that have kept a part of the track.
    clicks: usize,
    /// What was laid before the router was told to go on in another way.
    kept: Option<Changes>,
}

impl Hand<'_> {
    /// Gives the changes to the board once a track or drag is complete.
    fn does(&mut self, ask: Ask) -> Result<Option<Changes>, Refusal> {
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
                // The first click of this one has only started the track.
                let is_new = self.clicks == 0 && self.kept.is_none();
                if double && is_new && self.start.is_some_and(|(s, _)| s.at == spot.at) {
                    return Ok(None);
                }
                // If it cannot go on from the last click, it ends there.
                if self.router.fix(spot, double) || double && !is_new {
                    return Ok(self.end());
                }
                self.clicks += 1;
                // The next piece starts with what the click left behind.
                self.go_to(at);
            }
            Ask::Start(_) => {}
            Ask::Drag { what, at } => {
                let spot = self.router.spot_on(what, &at);
                if let Some(spot) = spot.filter(|&s| self.router.start_drag(s, false)) {
                    self.start = Some((spot, true));
                    self.go_to(at);
                }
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
            Ask::Use(settings, wish) => {
                self.wish = wish;
                if !is_drag && self.start.is_some() && settings != self.router.settings {
                    self.go_on_with(settings);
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

    fn begin(&mut self, spot: Spot, layer: Layer) -> Result<(), Refusal> {
        self.router.start_route(spot, layer, self.wish)?;
        self.start = Some((spot, false));
        self.clicks = 0;
        Ok(())
    }

    fn end(&mut self) -> Option<Changes> {
        self.start = None;
        self.clicks = 0;
        // What the router gives has all that was kept before.
        self.router.finish(false).or(self.kept.take())
    }

    /// The track so far stays, and a new one goes on from there.
    fn go_on_with(&mut self, settings: Settings) {
        let (Some((from, _)), Some(layer)) = (self.router.ends(), self.router.layer()) else {
            return;
        };
        self.kept = self.router.finish(false).or(self.kept.take());
        self.router.settings = settings;
        let here =
            Pointer { at: from, reach: 0, grid: None, snaps: true, layer, ..self.at_or(from) };
        let spot = self.router.spot(&here);
        // It was there a moment ago, so there is room for it.
        if self.router.start_route(spot, layer, self.wish).is_err() {
            self.start = None;
        }
        self.clicks = 0;
        if let Some((_, at)) = self.at {
            self.go_to(at);
        }
    }

    fn at_or(&self, at: Pt) -> Pointer {
        let shown = ecad_board::LayerSet::ALL_COPPER;
        let any = Pointer { at, reach: 0, grid: None, snaps: true, layer: Layer::F_CU, shown };
        self.at.map_or(any, |a| a.1)
    }

    fn answer(&mut self, count: usize, refusal: Option<Refusal>) -> Answer {
        let (spot, layer) = self.at.map_or((Spot::default(), Layer::F_CU), |(s, p)| (s, p.layer));
        let sizes = self.router.sizes(spot, layer);
        Answer {
            count,
            spot: self.at.map(|(s, _)| (s.at, s.item.is_some())),
            on: spot.item.and_then(|i| self.router.place(i)),
            width: sizes.width,
            via: (sizes.via_diameter, sizes.via_drill),
            laid: self.laid(),
            refusal,
        }
    }

    /// How it all looks now.
    fn laid(&mut self) -> Option<Laid> {
        let (start, is_drag) = self.start?;
        let net = *self.router.nets().first()?;
        let changes = self.router.changes();
        let mut head = self.router.head();
        let (mut own, mut pushed) = (Vec::new(), Vec::new());
        for copper in changes.shown().filter(|&c| !head.contains(c)) {
            // What earlier clicks have kept is a part of the track.
            let is_own = !is_drag && copper_net(copper) == net;
            if is_own { own.push(copper.clone()) } else { pushed.push(copper.clone()) }
        }
        head.append(&mut own);
        // All that the net has got, less what went away for it.
        let lost = changes.hidden().map(|p| match p.on(self.board) {
            Item::Track(t) if t.net == net => track_length(t),
            _ => 0.0,
        });
        let new = head.iter().chain(&pushed).map(|c| match c {
            Copper::Track(t) if t.net == net => track_length(t),
            _ => 0.0,
        });
        let mut all = Own::default();
        for copper in head.iter().filter(|_| !is_drag) {
            match copper {
                Copper::Track(t) => all.tracks.push(t.clone()),
                Copper::Via(v) => all.vias.push((**v).clone()),
            }
        }
        Some(Laid {
            is_drag,
            net,
            layer: self.router.layer().unwrap_or(Layer::F_CU),
            places_via: self.router.is_placing_via(),
            start: start.item.and_then(|i| self.router.place(i)),
            to: self.router.ends().map_or(start.at, |e| e.1),
            length: new.sum::<f64>() - lost.sum::<f64>(),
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
