//! What fast signals do on the board: whether clocks ring, whether receivers see enough, and how
//! loud all of it is for a radio 3 m away. It takes some seconds, so it is worked out when one asks.

use crate::app::{App, Command};
use crate::document::Target;
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::plot::{self, Plot};
use crate::power::row;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_advice::Advisor;
use ecad_bench::three;
use ecad_board::{Board, NetId};
use ecad_channel::{Drive, Eyes, Shape, Step, calming, steps};
use ecad_intent::Bus;
use ecad_noise::{Beat, Change, Known, Noise, Setup, What, limits};
use ecad_rules::Rules;
use ecad_scene::{Ink, Surface};
use ecad_shape::Places;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, Weak};

const STEP: f32 = 18.0;
const GAP: f32 = 7.0;
const FIELD: f32 = 84.0;
/// Rows of a list, as long as nobody asks for more.
const FEW: usize = 6;
/// So many shut ways are looked into: each takes a while.
const LOOKED_INTO: usize = 6;
/// A pin of a small processor at its strongest setting: ohms and seconds.
const STRONG: (f64, f64) = (20.0, 1e-9);
/// How far off the estimate can be, in decibels.
const UNSURE: f64 = 10.0;

/// How an edge arrives where it is the worst.
struct Edge {
    net: String,
    from: String,
    to: String,
    shape: Shape,
    is_wild: bool,
    /// It is calm now, but would ring with the chip's pin at its strongest setting.
    is_touchy: bool,
    /// Seconds, and the part of the whole step.
    trace: Vec<[f64; 2]>,
    /// The resistor that calms it, how far it still goes too far, and how it looks then.
    calm: Option<(f64, f64, Vec<[f64; 2]>)>,
}

/// What a receiver sees of a pair or of a line of a memory.
struct Way {
    net: String,
    to: String,
    /// What there is of what it needs, if that is known.
    part: Option<f64>,
    says: String,
    helps: Vec<String>,
}

struct Loud {
    net: String,
    over: f64,
    says: Vec<String>,
    helps: Vec<String>,
    /// Hertz and decibels.
    levels: Vec<[f64; 2]>,
    is_clock: bool,
    /// Millions in a second.
    speed: f64,
    unit: &'static str,
}

struct Heard {
    signals: Vec<Loud>,
    up_to: f64,
    /// Nets that nothing tells the speed of.
    unknown: Vec<String>,
}

enum News {
    Edges(Vec<Edge>),
    Ways(Vec<Way>),
    /// How much of the noise is done.
    Part(f64),
    Heard(Result<Heard, String>),
}

struct Running {
    stop: Arc<AtomicBool>,
    news: Receiver<News>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum List {
    Edges,
    Ways,
    Loud,
    Unknown,
    Sure,
}

#[derive(Default)]
pub(crate) struct Signals {
    pub open: bool,
    /// The board that this is about.
    board: Weak<Board>,
    is_old: bool,
    running: Option<Running>,
    part: f64,
    edges: Option<Vec<Edge>>,
    ways: Option<Vec<Way>>,
    heard: Option<Result<Heard, String>>,
    /// The row that is shown whole. None at first: then it is the worst one.
    picked: Option<(List, String)>,
    whole: Vec<List>,
    /// How quick signals are where a person said so, in millions a second.
    told: Vec<(String, f64)>,
    typing: Option<(String, Line)>,
    /// Where the speed of a signal can be typed, in pixels.
    fields: Vec<(String, [f64; 2])>,
}

enum Pressed {
    Close,
    Again,
    Net(String),
}

/// Plain logic, which has no eye but edges.
fn is_logic(bus: Bus) -> bool {
    matches!(bus, Bus::Clock | Bus::Spi | Bus::Qspi | Bus::SdCard | Bus::Rgmii)
}

/// An edge as seen, until it is calm.
fn drawn(step: &Step, to: f64) -> Vec<[f64; 2]> {
    let end = step.end();
    (0..=240).map(|i| to * f64::from(i) / 240.0).map(|t| [t, step.at(t) / end]).collect()
}

fn worst(all: &[Step], from: u32) -> Option<&Step> {
    let how = |s: &Step| {
        let shape = s.shape();
        shape.over.max(shape.back) + if shape.is_twice { 1.0 } else { 0.0 }
    };
    all.iter().filter(|s| s.from == from).max_by(|a, b| how(a).total_cmp(&how(b)))
}

fn edges(advisor: &Advisor, board: &Board, stop: &AtomicBool) -> Vec<Edge> {
    // Each line once, also if resistors cut it into several nets.
    let mut lines: BTreeMap<u32, NetId> = BTreeMap::new();
    for net in (0..board.nets.len() as u32).map(NetId) {
        if is_logic(advisor.intent.net(net).bus) {
            lines.entry(advisor.intent.net(net).line).or_insert(net);
        }
    }
    let part = |p: u32| board.footprints[p as usize].reference().to_owned();
    let mut out = Vec::new();
    for &net in lines.values() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let drive = Drive::usual(advisor, net);
        let all = steps(advisor, board, net, Some(drive));
        let mut senders: Vec<u32> = all.iter().map(|s| s.from).collect();
        senders.sort_unstable();
        senders.dedup();
        // A line that several chips can drive is as good as the worst of them.
        let each = senders.into_iter().filter_map(|from| worst(&all, from));
        let Some(step) = each.max_by(|a, b| a.shape().over.total_cmp(&b.shape().over)) else {
            continue;
        };
        let shape = step.shape();
        let to = (1.6 * shape.calm).max(6.0 * drive.edge);
        let calm = shape.is_wild().then(|| calming(advisor, board, net, step.from, drive));
        let calm = calm.flatten().and_then(|(ohms, left)| {
            let drive = Drive { ohms: drive.ohms + ohms, ..drive };
            let all = steps(advisor, board, net, Some(drive));
            let same = all.iter().find(|s| (s.from, s.to) == (step.from, step.to))?;
            Some((ohms, left.over, drawn(same, to)))
        });
        let strong = Drive { ohms: STRONG.0, edge: STRONG.1, ..drive };
        let is_touchy = !shape.is_wild()
            && steps(advisor, board, net, Some(strong)).iter().any(|s| s.shape().is_wild());
        out.push(Edge {
            is_touchy,
            net: board.nets[net.0 as usize].to_string(),
            from: part(step.from),
            to: part(step.to),
            shape,
            is_wild: shape.is_wild(),
            trace: drawn(step, to),
            calm,
        });
    }
    out.sort_by(|a, b| (b.is_wild, b.shape.over).partial_cmp(&(a.is_wild, a.shape.over)).unwrap());
    out
}

fn ways(advisor: &Advisor, board: &Board, stop: &AtomicBool) -> Vec<Way> {
    let eyes = Eyes::new(advisor, board, |_| None);
    let mut sights = eyes.sights(|_| !stop.load(Ordering::Relaxed));
    let part = |s: &ecad_channel::Sight| s.traffic.limit.map(|l| s.height() / l.volts);
    let sorted = |s: &ecad_channel::Sight| part(s).unwrap_or(f64::INFINITY);
    sights.sort_by(|a, b| sorted(a).total_cmp(&sorted(b)));
    let mut out = Vec::new();
    for s in &sights {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let height = 1e3 * s.height();
        let says = match s.traffic.limit {
            Some(l) => format!("{height:.0} mV arrive, {:.0} mV are needed.", 1e3 * l.volts),
            None => format!("{height:.0} mV arrive. How much it needs is not known."),
        };
        let mut helps = Vec::new();
        if s.is_open() == Some(false) && out.len() < LOOKED_INTO {
            for c in eyes.changes(board, s) {
                let then = if c.is_open { ", which is enough" } else { "" };
                helps.push(format!("{}: {:.0} mV{then}.", c.what, 1e3 * c.height));
            }
        }
        out.push(Way {
            net: board.nets[s.nets[0].0 as usize].to_string(),
            to: board.footprints[s.to as usize].reference().to_owned(),
            part: part(s),
            says,
            helps,
        });
    }
    out
}

fn loud(board: &Board, s: &ecad_noise::Loud) -> Loud {
    let part = |p: u32| board.footprints[p as usize].reference();
    let (is_clock, speed) = match s.source.beat {
        Beat::Clock(f) => (true, f / 1e6),
        Beat::Data(f) => (false, f / 1e6),
    };
    let unit = if is_clock { "MHz" } else { "Mbit/s" };
    let w = &s.worst;
    let side = if w.over() > 0.0 { "over" } else { "under" };
    let with = match &w.setup {
        Setup::Alone => "by itself".to_owned(),
        Setup::Cable(p) => format!("with a cable at {}", part(*p)),
        Setup::All => "with all cables".to_owned(),
    };
    let by = w.over().abs();
    let mut says =
        vec![format!("{by:.0} dB {side} the limit at {:.0} MHz, {with}.", w.hertz / 1e6)];
    let known = match s.source.known {
        Known::Told => "",
        Known::Named => ", as its name or part says",
        Known::Usual => ", the most that such a line does",
        Known::Guessed => ", which is a guess",
    };
    let speed_words = format!("{} {unit}{known}", three(speed));
    let mut helps = Vec::new();
    let is_regulator = matches!(s.what, What::Regulator { .. });
    match &s.what {
        What::Signal { bare, .. } => {
            says.push(format!("Sent by {} at {speed_words}.", part(s.from)));
            if *bare > 0.5 {
                helps.push(format!(
                    "{bare:.1} mm of it have no ground plane below. Close that gap first."
                ));
            }
        }
        What::Regulator { with, around, .. } => {
            says.push(format!("The regulator {} switches at {speed_words}.", part(s.from)));
            if let Some(c) = with {
                let c = part(*c);
                helps.push(format!(
                    "Its loop with {c} is {around:.0} mm around. Closer is quieter."
                ));
            }
        }
    }
    for c in &s.changes {
        helps.push(match c {
            Change::Slower(by) if is_regulator => {
                format!("{by:.0} dB less with a resistor of a few ohms at its boot capacitor.")
            }
            Change::Slower(by) => {
                format!(
                    "{by:.0} dB less with a slower setting of the pin, or a resistor right at it."
                )
            }
            Change::Ferrite(by) => format!("{by:.0} dB less with a ferrite around the cable."),
        });
    }
    Loud {
        net: board.nets[s.nets[0].0 as usize].to_string(),
        over: w.over(),
        says,
        helps,
        levels: s.levels.iter().map(|l| [l.hertz, l.field]).collect(),
        is_clock,
        speed,
        unit,
    }
}

/// Works all of it out, the quick things first.
fn work(
    board: &Board,
    older: Option<Arc<Advisor>>,
    told: &[(String, f64)],
    stop: &AtomicBool,
    send: &(impl Fn(News) + Sync),
) {
    let rules = Rules::load(board, &Places::new(board));
    let advisor = match older {
        Some(a) => a.again(board, &rules),
        None => Advisor::new(board, &rules),
    };
    send(News::Edges(edges(&advisor, board, stop)));
    if stop.load(Ordering::Relaxed) {
        return;
    }
    send(News::Ways(ways(&advisor, board, stop)));
    let speed = |n: NetId| {
        let name = &*board.nets[n.0 as usize];
        told.iter().find(|t| t.0 == name).map(|t| 1e6 * t.1)
    };
    let percent = AtomicUsize::new(0);
    let goes_on = |part: f64| {
        let now = (100.0 * part) as usize;
        if percent.fetch_max(now, Ordering::Relaxed) < now {
            send(News::Part(part));
        }
        !stop.load(Ordering::Relaxed)
    };
    let heard = Noise::of(&advisor, board, speed, &goes_on);
    if stop.load(Ordering::Relaxed) {
        return;
    }
    send(News::Heard(heard.map_err(|e| e.to_string()).map(|n| Heard {
        signals: n.signals.iter().map(|s| loud(board, s)).collect(),
        up_to: n.up_to,
        unknown: n.unknown.iter().map(|n| board.nets[n.0 as usize].to_string()).collect(),
    })));
}

impl App {
    pub(crate) fn signals_or_not(&mut self) {
        let was_whole = self.sees_all();
        self.signals.open = !self.signals.open;
        self.signals.typing = None;
        if self.signals.open {
            self.close_beside(Command::Signals);
        } else if self.signals.running.take().is_some() {
            // What is only half done is begun anew.
            self.signals.board = Weak::new();
        }
        if was_whole && !self.sees_all() {
            self.run(Command::Fit);
        }
    }

    pub(crate) fn shows_signals(&self) -> bool {
        self.signals.open && !self.is_at_start() && self.doc.is_some() && !self.on_schematic()
    }

    /// Lets go of another board.
    pub(crate) fn forget_signals(&mut self) {
        self.signals = Signals { open: self.signals.open, ..Signals::default() };
    }

    pub(crate) fn look_at_signals(&mut self) {
        if !self.shows_signals() || self.moving.is_some() {
            return;
        }
        let Some(doc) = &self.doc else { return };
        let of = &mut self.signals;
        while let Some(running) = &of.running {
            match running.news.try_recv() {
                Ok(News::Edges(all)) => of.edges = Some(all),
                Ok(News::Ways(all)) => of.ways = Some(all),
                Ok(News::Part(part)) => of.part = part,
                Ok(News::Heard(all)) => (of.heard, of.running) = (Some(all), None),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    of.heard = Some(Err("this program has a fault there".to_owned()));
                    of.running = None;
                }
            }
        }
        let is_same = std::ptr::eq(of.board.as_ptr(), Arc::as_ptr(&doc.board));
        // It takes long, so another board is only worked out when one asks for it.
        let is_new = of.board.ptr_eq(&Weak::new());
        of.is_old = !is_same && !is_new;
        if !is_new || doc.filling.is_busy() || self.auto.is_busy() {
            return;
        }
        let board = doc.board.clone();
        let older = self.guide.advisor();
        let (sender, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        (of.board, of.part, of.is_old) = (Arc::downgrade(&board), 0.0, false);
        (of.edges, of.ways, of.heard) = (None, None, None);
        of.running = Some(Running { stop: stop.clone(), news });
        let (compute, wake, told) = (self.compute.clone(), self.wake.clone(), of.told.clone());
        std::thread::spawn(move || {
            let own = Board::clone(&board);
            // Whoever changes the board next need not copy it.
            drop(board);
            let sender: Mutex<Sender<News>> = Mutex::new(sender);
            let send = |news| {
                let is_heard = sender.lock().is_ok_and(|s| s.send(news).is_ok());
                if is_heard {
                    wake();
                }
            };
            compute.pool.install(|| work(&own, older, &told, &stop, &send));
        });
    }

    pub(crate) fn show_signals(&mut self, area: Area) {
        if area.w <= 0.0 || !self.shows_signals() {
            return;
        }
        self.dock(area);
        let mut of = std::mem::take(&mut self.signals);
        let pressed = of.show(&mut self.ui, area);
        self.signals = of;
        match pressed {
            None => {}
            Some(Pressed::Close) => self.signals_or_not(),
            Some(Pressed::Again) => {
                (self.signals.board, self.signals.running) = (Weak::new(), None);
            }
            Some(Pressed::Net(name)) => {
                let net = self.doc.as_ref().and_then(|d| d.net_named(&name));
                self.select(net.map(Target::Net).into_iter().collect());
            }
        }
    }

    /// How edges arrive, once that is known: the net, whether it rings, and the ohms that calm it.
    pub fn edges_found(&self) -> Option<Vec<(&str, bool, Option<f64>)>> {
        let all = self.signals.edges.as_ref()?.iter();
        Some(all.map(|e| (e.net.as_str(), e.is_wild, e.calm.as_ref().map(|c| c.0))).collect())
    }

    /// The nets that a radio hears and by how many decibels they are over the limit, or why that is
    /// not known.
    pub fn noise_found(&self) -> Option<Result<Vec<(&str, f64)>, &str>> {
        Some(match self.signals.heard.as_ref()? {
            Ok(h) => Ok(h.signals.iter().map(|s| (s.net.as_str(), s.over)).collect()),
            Err(e) => Err(e),
        })
    }

    /// Whether the board was changed since that was worked out.
    pub fn is_noise_old(&self) -> bool {
        self.signals.is_old
    }

    /// Where a click changes the speed of a signal, in pixels.
    pub fn place_of_speed(&self, net: &str) -> Option<[f64; 2]> {
        self.signals.fields.iter().find(|p| p.0 == net).map(|p| p.1)
    }
}

/// A name as people say it.
pub(crate) fn short(net: &str) -> &str {
    net.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(net)
}

/// The green of what carries current, for what a change would make of it.
fn better() -> Color {
    theme::surface(Surface::Ink(Ink::Wire, None)).on_panel()
}

pub(crate) fn head(ui: &mut Ui, at: Area, y: &mut f32, words: &str, count: &str) {
    *y += GAP;
    let row = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
    *y += theme::ROW;
    ui.text(row, Side::Left, words, text(theme::SMALL, theme::QUIET).medium());
    ui.text(row, Side::Right, count, text(theme::SMALL, theme::QUIET));
}

pub(crate) fn says(ui: &mut Ui, at: Area, y: &mut f32, words: &str, color: Color) {
    let place = Area::new(at.x + 14.0, *y, at.w - 28.0, 1e4);
    *y += ui.paragraph(place, words, STEP, text(theme::SMALL, color)) + GAP;
}

/// The name of a signal with a value, that opens and closes. Gives whether it was clicked.
fn line(
    ui: &mut Ui,
    at: Area,
    y: &mut f32,
    (list, name, is_open): (List, &str, bool),
    (value, color): (&str, Color),
) -> bool {
    let (mut inner, clicked) = row(ui, at, y, theme::ROW, ("signal", list, name));
    let icon = if is_open { Icon::Below } else { Icon::After };
    ui.icon(inner.cut_left(16.0), icon, 14.0, theme::QUIET);
    let used = ui.text(inner, Side::Right, value, text(theme::BODY, color).medium());
    inner.cut_right(used + 8.0);
    ui.text(inner, Side::Left, short(name), text(theme::BODY, theme::TEXT));
    clicked
}

/// A clock as an instrument shows it: a needle at each of its multiples.
fn needles(levels: &[[f64; 2]], low: f64) -> Vec<[f64; 2]> {
    levels.iter().flat_map(|&[f, v]| [[f, low], [f, v.max(low)], [f, low]]).collect()
}

fn mega(hertz: f64) -> String {
    if hertz >= 0.9995e9 {
        format!("{} GHz", three(hertz / 1e9))
    } else {
        format!("{} MHz", three(hertz / 1e6))
    }
}

impl Edge {
    fn show(&self, ui: &mut Ui, at: Area, y: &mut f32) {
        let to = self.trace.last().map_or(1e-9, |p| p[0]);
        let all = self.trace.iter().chain(self.calm.iter().flat_map(|c| &c.2));
        let (low, high) = all.fold((0.0f64, 1.0f64), |m, p| (m.0.min(p[1]), m.1.max(p[1])));
        let plot = Plot {
            words: &format!("The edge at {}", self.to),
            trace: self.trace.clone(),
            more: self.calm.iter().map(|c| (c.2.clone(), better())).collect(),
            band: None,
            along: [0.0, to],
            up: [low - 0.08, high + 0.08],
            ticks: plot::times([0.0, to], 0.0),
            levels: [(1.0, "100 %"), (0.0, "0 %")]
                .map(|(v, words)| (v, words.to_owned(), theme::PANEL_EDGE))
                .into(),
            limit: None,
            dot: None,
        };
        plot.show(ui, at.inset(14.0, 0.0), y, |t, v| {
            format!("{}: {:.0} %", plot::seconds(t), 100.0 * v)
        });
        if !self.is_wild {
            let words = match self.shape.calm < 1e-12 {
                true => format!("It gets there from {} without ringing.", self.from),
                false => {
                    let calm = plot::seconds(self.shape.calm);
                    format!("It is calm {calm} after it left {}.", self.from)
                }
            };
            says(ui, at, y, &words, theme::QUIET);
            if self.is_touchy {
                let words = format!(
                    "With the pin of {} at its strongest setting it would ring. Leave it at a lower one.",
                    self.from
                );
                says(ui, at, y, &words, theme::TEXT);
            }
            return;
        }
        let mut words = if self.shape.over >= self.shape.back {
            format!(
                "The voltage shoots {:.0} % past where it should stop.",
                100.0 * self.shape.over
            )
        } else {
            format!("The voltage falls {:.0} % back after it arrived.", 100.0 * self.shape.back)
        };
        if self.shape.is_twice {
            words += &format!(" {} may count it twice.", self.to);
        }
        says(ui, at, y, &words, theme::TEXT);
        match &self.calm {
            Some((ohms, left, _)) => {
                let left = 100.0 * left;
                let words = format!(
                    "Put {ohms:.0} ohms into the line right at {}. Then {left:.0} % are left.",
                    self.from
                );
                says(ui, at, y, &words, better());
            }
            None => {
                let words = "No resistor alone calms it: its branches are too long. Lead the track from chip to chip instead.";
                says(ui, at, y, words, theme::QUIET);
            }
        }
    }
}

impl Loud {
    fn show(&self, ui: &mut Ui, at: Area, y: &mut f32, up_to: f64) {
        let ends = [30e6, up_to.max(300e6)].map(f64::log10);
        let count = 160;
        let limit = (0..=count).filter_map(|i| {
            let x = ends[0] + (ends[1] - ends[0]) * f64::from(i) / f64::from(count);
            Some([x, limits::strictest(10f64.powf(x).max(30.001e6))?])
        });
        let limit: Vec<[f64; 2]> = limit.collect();
        let top = self.levels.iter().chain(&limit).map(|p| p[1]).fold(50.0, f64::max);
        let own: Vec<[f64; 2]> = self.levels.iter().map(|p| [p[0].log10(), p[1]]).collect();
        let ticks = [30e6, 100e6, 300e6, 1e9, 3e9, 10e9].into_iter();
        let ticks = ticks.filter(|f: &f64| f.log10() < ends[1] - 0.02).map(|f| {
            let words = if f < 0.9e9 { three(f / 1e6) } else { format!("{} GHz", f / 1e9) };
            (f.log10(), words)
        });
        let plot = Plot {
            words: "Decibels, and the limit in red",
            trace: if self.is_clock { needles(&own, 0.0) } else { own },
            more: vec![(limit, theme::ERROR)],
            band: None,
            along: ends,
            up: [0.0, top + 6.0],
            ticks: ticks.collect(),
            levels: [20.0, 40.0, 60.0, 80.0]
                .into_iter()
                .filter(|v| *v < top)
                .map(|v| (v, format!("{v:.0}"), theme::PANEL_EDGE))
                .collect(),
            limit: None,
            dot: None,
        };
        // Between the needles of a clock is nothing to read.
        let nearest = |x: f64| {
            let far = |p: &&[f64; 2]| (p[0].log10() - x).abs();
            self.levels.iter().min_by(|a, b| far(a).total_cmp(&far(b)))
        };
        plot.show(ui, at.inset(14.0, 0.0), y, |x, _| {
            nearest(x).map_or(String::new(), |&[f, v]| format!("{}: {v:.0} dB", mega(f)))
        });
        for words in &self.says {
            says(ui, at, y, words, theme::TEXT);
        }
        for words in &self.helps {
            says(ui, at, y, words, better());
        }
    }
}

impl Signals {
    pub(crate) fn is_typing(&self) -> bool {
        self.open && self.typing.is_some()
    }

    /// Takes the speed that was typed. Gives whether it is another one than before.
    fn settle(&mut self) {
        let Some((net, line)) = self.typing.take() else { return };
        let words = line.text().trim().replace(',', ".");
        let bare = words.trim_end_matches(|c: char| !c.is_ascii_digit());
        let speed = bare.parse::<f64>().ok().filter(|v| (1e-3..=1e5).contains(v));
        let before = self.told.clone();
        self.told.retain(|t| t.0 != net);
        // An empty field goes back to what the program thinks.
        self.told.extend(speed.map(|v| (net.clone(), v)));
        if self.told != before {
            (self.board, self.running) = (Weak::new(), None);
            self.picked = Some((List::Loud, net));
        }
    }

    fn hear(&mut self, ui: &mut Ui) {
        if self.typing.is_none() || ui.blocked {
            return;
        }
        let typed = std::mem::take(&mut ui.input.text);
        if let Some((_, line)) = self.typing.as_mut().filter(|_| !typed.is_empty()) {
            line.insert(&typed);
        }
        for key in std::mem::take(&mut ui.input.keys) {
            match (key, &mut self.typing) {
                (Key::Escape, _) => self.typing = None,
                (Key::Enter | Key::Tab, _) => self.settle(),
                (key, Some((_, line))) => {
                    line.key(key, ui.input.mods);
                }
                _ => {}
            }
        }
    }

    /// How quick a signal is, which can be typed over.
    fn field(&mut self, ui: &mut Ui, area: Area, net: &str, value: Option<(f64, &str)>) {
        let middle = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        self.fields.push((net.to_owned(), middle.map(|v| f64::from(v * ui.scale))));
        let r = ui.sense(id(("speed field", net)), area);
        let is_now = self.typing.as_ref().is_some_and(|t| t.0 == net);
        let edge = if is_now { ui.light } else { theme::CONTROL };
        ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, edge);
        let inner = area.inset(8.0, 0.0);
        let style = text(theme::BODY, theme::TEXT);
        if let Some((_, line)) = self.typing.as_mut().filter(|_| is_now) {
            ui.typed(id(("speed typed", net)), inner, line, 20.0, style);
            // A click elsewhere is an answer, too.
            if ui.input.pressed.is_some() && !r.hovered {
                self.settle();
            }
            return;
        }
        match value {
            Some((v, unit)) => ui.text(inner, Side::Right, &format!("{} {unit}", three(v)), style),
            None => ui.text(inner, Side::Right, "? MHz", text(theme::BODY, theme::QUIET)),
        };
        if r.clicked {
            self.settle();
            let known = value.map(|v| three(v.0)).unwrap_or_default();
            self.typing = Some((net.to_owned(), Line::new(known)));
        }
    }

    fn is_open(&self, list: List, net: &str, is_first: bool) -> bool {
        match &self.picked {
            Some((l, n)) => *l == list && n == net,
            None => is_first,
        }
    }

    fn shown(&self, list: List, all: usize) -> usize {
        if all <= FEW + 1 || self.whole.contains(&list) { all } else { FEW }
    }

    fn rest(&mut self, ui: &mut Ui, at: Area, y: &mut f32, list: List, words: &str) {
        let (inner, clicked) = row(ui, at, y, theme::ROW, ("more signals", list));
        ui.text(inner, Side::Left, words, text(theme::SMALL, theme::QUIET));
        if clicked {
            self.whole.push(list);
        }
    }

    /// Opens a row, or closes it.
    fn press(&mut self, list: List, net: &str, is_open: bool) -> Option<Pressed> {
        // An empty name is that of no signal.
        let name = if is_open { String::new() } else { net.to_owned() };
        self.picked = Some((list, name));
        (!is_open).then(|| Pressed::Net(net.to_owned()))
    }

    fn show(&mut self, ui: &mut Ui, area: Area) -> Option<Pressed> {
        let mut pressed = None;
        let mut rest = area;
        let mut top = rest.cut_top(40.0).inset(14.0, 5.0);
        if ui.icon_button("close signals", top.cut_right(30.0), Icon::Close, false) {
            pressed = Some(Pressed::Close);
        }
        let title = text(theme::BODY, theme::TEXT).semibold();
        ui.text(top, Side::Left, "Signals and radio noise", title);
        self.hear(ui);
        self.fields.clear();
        if self.is_old && self.running.is_none() {
            let mut row = rest.cut_top(theme::BUTTON + 10.0).inset(14.0, 5.0);
            if ui.side_button("signals again", row.cut_right(100.0), "Look again") {
                pressed = Some(Pressed::Again);
            }
            ui.text(row, Side::Left, "The board has changed", text(theme::SMALL, theme::WARNING));
        }
        let (edges, ways, heard) = (self.edges.take(), self.ways.take(), self.heard.take());
        let is_wild = edges.as_ref().is_some_and(|e| e.iter().any(|e| e.is_wild));
        let is_shut = |w: &Way| w.part.is_some_and(|p| p < 1.0);
        let has_shut = ways.as_ref().is_some_and(|w| w.iter().any(is_shut));
        ui.scrolled("signals", rest, |ui, at| {
            let mut y = at.y;
            let waits = "Working…";

            let count = edges.as_ref().map_or(waits.to_owned(), |all| {
                let wild = all.iter().filter(|e| e.is_wild).count();
                match (all.len(), wild) {
                    (0, _) => "none".to_owned(),
                    (_, 0) => "all calm".to_owned(),
                    (n, wild) => format!("{wild} of {n} ring"),
                }
            });
            head(ui, at, &mut y, "Clocks and plain logic", &count);
            if let Some(all) = &edges {
                let wild = all.iter().filter(|e| e.is_wild).count();
                let shown = if self.whole.contains(&List::Edges) { all.len() } else { wild.min(FEW) };
                for (i, e) in all[..shown].iter().enumerate() {
                    let is_open = self.is_open(List::Edges, &e.net, i == 0 && e.is_wild);
                    let value = match e.is_wild {
                        true => (format!("{:.0} %", 100.0 * e.shape.over.max(e.shape.back)), theme::WARNING),
                        false => ("Calm".to_owned(), theme::QUIET),
                    };
                    let row = (List::Edges, e.net.as_str(), is_open);
                    if line(ui, at, &mut y, row, (&value.0, value.1)) {
                        pressed = self.press(List::Edges, &e.net, is_open);
                    }
                    if is_open {
                        e.show(ui, at, &mut y);
                    }
                }
                if shown < all.len() {
                    let left = all.len() - shown;
                    let words = match shown {
                        0 => format!("Show the {left}"),
                        _ => format!("{left} more"),
                    };
                    self.rest(ui, at, &mut y, List::Edges, &words);
                }
            }

            let count = ways.as_ref().map_or(waits.to_owned(), |all| {
                let known = all.iter().filter(|w| w.part.is_some()).count();
                let shut = all.iter().filter(|w| is_shut(w)).count();
                match (all.len(), known, shut) {
                    (0, ..) => "none".to_owned(),
                    (_, 0, _) => "no limit known".to_owned(),
                    (_, _, 0) => "all arrive".to_owned(),
                    (_, n, shut) => format!("{shut} of {n} too weak"),
                }
            });
            head(ui, at, &mut y, "Fast pairs and memory", &count);
            if let Some(all) = &ways {
                let shut = all.iter().filter(|w| is_shut(w)).count();
                let shown = if self.whole.contains(&List::Ways) { all.len() } else { shut.min(FEW) };
                if shown > 0 {
                    let words = "What arrives, against what the receiver needs. Below 100 % is too little.";
                    says(ui, at, &mut y, words, theme::QUIET);
                }
                for (i, w) in all[..shown].iter().enumerate() {
                    // A pair may lead to several chips.
                    let name = format!("{} at {}", w.net, w.to);
                    let is_first = i == 0 && has_shut && !is_wild;
                    let is_open = self.is_open(List::Ways, &name, is_first);
                    let value = match w.part {
                        Some(p) => (format!("{:.0} %", 100.0 * p), p < 1.0),
                        None => ("?".to_owned(), false),
                    };
                    let color = if value.1 { theme::WARNING } else { theme::QUIET };
                    if line(ui, at, &mut y, (List::Ways, &name, is_open), (&value.0, color)) {
                        pressed = self.press(List::Ways, &name, is_open);
                        if let Some(Pressed::Net(net)) = &mut pressed {
                            net.clone_from(&w.net);
                        }
                    }
                    if is_open {
                        says(ui, at, &mut y, &w.says, theme::TEXT);
                        for words in &w.helps {
                            says(ui, at, &mut y, words, better());
                        }
                    }
                }
                if shown < all.len() {
                    let left = all.len() - shown;
                    let words = if shown == 0 { format!("Show the {left}") } else { format!("{left} more") };
                    self.rest(ui, at, &mut y, List::Ways, &words);
                }
            }

            let count = match &heard {
                None if ways.is_some() => format!("{:.0} %", 100.0 * self.part),
                None => String::new(),
                Some(Ok(h)) if h.signals.is_empty() => "none".to_owned(),
                Some(_) => "estimated".to_owned(),
            };
            head(ui, at, &mut y, "Radio noise, against FCC and CE", &count);
            match &heard {
                None => says(ui, at, &mut y, "This takes 10 to 30 seconds.", theme::QUIET),
                Some(Err(e)) => {
                    let words = format!("Not known: {e}.");
                    says(ui, at, &mut y, &words, theme::WARNING);
                }
                Some(Ok(h)) => {
                    if !h.signals.is_empty() {
                        let words = "Up to 10 dB off either way, so this is never a pass. It says where to look first.";
                        says(ui, at, &mut y, words, theme::QUIET);
                    }
                    let shown = self.shown(List::Loud, h.signals.len());
                    for (i, s) in h.signals[..shown].iter().enumerate() {
                        let is_first = i == 0 && !is_wild && !has_shut;
                        let is_open = self.is_open(List::Loud, &s.net, is_first);
                        let color = match s.over {
                            o if o > 0.0 => theme::ERROR,
                            o if o > -UNSURE => theme::WARNING,
                            _ => theme::QUIET,
                        };
                        let side = if s.over > 0.0 { "over" } else { "under" };
                        let value = format!("{:.0} dB {side}", s.over.abs());
                        let row = (List::Loud, s.net.as_str(), is_open);
                        if line(ui, at, &mut y, row, (&value, color)) {
                            pressed = self.press(List::Loud, &s.net, is_open);
                        }
                        if is_open {
                            s.show(ui, at, &mut y, h.up_to);
                            let mut row = Area::new(at.x, y, at.w, theme::BUTTON).inset(14.0, 2.0);
                            y += theme::BUTTON + GAP;
                            self.field(ui, row.cut_right(FIELD + 16.0), &s.net, Some((s.speed, s.unit)));
                            ui.text(row, Side::Left, "Its real speed", text(theme::BODY, theme::TEXT));
                        }
                    }
                    if shown < h.signals.len() {
                        let words = format!("{} more", h.signals.len() - shown);
                        self.rest(ui, at, &mut y, List::Loud, &words);
                    }
                    if !h.unknown.is_empty() {
                        head(ui, at, &mut y, "How fast are these?", &h.unknown.len().to_string());
                        let words = "Nothing says it, so they are left out. Type the speed of those that are fast.";
                        says(ui, at, &mut y, words, theme::QUIET);
                        let shown = self.shown(List::Unknown, h.unknown.len());
                        for net in &h.unknown[..shown] {
                            let mut row = Area::new(at.x, y, at.w, theme::BUTTON).inset(14.0, 2.0);
                            y += theme::BUTTON;
                            let told = self.told.iter().find(|t| t.0 == *net).map(|t| (t.1, "MHz"));
                            self.field(ui, row.cut_right(FIELD), net, told);
                            row.cut_right(8.0);
                            let r = ui.sense(id(("unknown signal", net)), row);
                            if r.clicked {
                                pressed = Some(Pressed::Net(net.clone()));
                            }
                            ui.text(row, Side::Left, short(net), text(theme::BODY, theme::TEXT));
                        }
                        if shown < h.unknown.len() {
                            let words = format!("{} more", h.unknown.len() - shown);
                            self.rest(ui, at, &mut y, List::Unknown, &words);
                        }
                    }
                }
            }
            self.sure(ui, at, &mut y);
            y + GAP - at.y
        });
        (self.edges, self.ways, self.heard) = (edges, ways, heard);
        pressed
    }

    fn sure(&mut self, ui: &mut Ui, at: Area, y: &mut f32) {
        *y += GAP;
        let is_open = self.whole.contains(&List::Sure);
        let (mut inner, clicked) = row(ui, at, y, theme::ROW, "how sure of signals");
        let icon = if is_open { Icon::Below } else { Icon::After };
        ui.icon(inner.cut_left(16.0), icon, 14.0, theme::QUIET);
        ui.text(inner, Side::Left, "How sure this is", text(theme::SMALL, theme::QUIET));
        if clicked {
            match is_open {
                true => self.whole.retain(|l| *l != List::Sure),
                false => self.whole.push(List::Sure),
            }
        }
        if !is_open {
            return;
        }
        for words in [
            "Noise: a board that a university measured came out 1.6 dB too high on average, and 9 dB at worst. On yours the speed and the edges of most signals are only what is usual. Only a test house can say that a device passes.",
            "Not in it: supply planes that ring, cables that carry signals themselves, and what goes back into the supply.",
            "Edges: how strong and steep a chip is depends on its settings. Pins at their quickest setting ring more, so leave them at a slower one.",
            "Fast pairs: the worst case of all bits, without the jitter and noise of the chips.",
        ] {
            says(ui, at, y, words, theme::QUIET);
        }
    }
}
