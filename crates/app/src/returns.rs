//! Where the current of a fast signal comes back, drawn over the board: it glows in the colour of the
//! layer that it flows in, and dots go along with it. A panel says in words whether that is good.

use crate::app::{App, Command};
use crate::document::Target;
use crate::film::Films;
use crate::icons::Icon;
use crate::noise::{head, says, short};
use crate::power::{MAP, row};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, text};
use ecad_advice::Advisor;
use ecad_board::{Board, Layer, NetId};
use ecad_geom::{MM, Pt, Rect};
use ecad_project::Picture;
use ecad_returns::{Back, Spread, Step, Way};
use ecad_roles::NetKind;
use ecad_rules::Rules;
use ecad_scene::{Item, Scene, Sheet, Source, Surface, Tile};
use ecad_shape::Places;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

/// Rows of the list, as long as nobody asks for more.
const FEW: usize = 12;
/// So many signals are compared, the longest ones.
const MOST: usize = 80;
/// How many seconds a dot takes from one end to the other.
const LAP: f64 = 3.2;
/// Dots on a track are so far apart, in points.
const APART: f64 = 26.0;
/// Pixels of the glow for each square of the calculation.
const FINE: usize = 3;
/// Where more than this comes back beside the track, it is worth a word.
const GOOD: f64 = 0.6;

/// What the list says of a signal.
#[derive(Clone, PartialEq, Debug)]
struct Brief {
    net: String,
    near: f64,
    aside: f64,
    /// How many times larger the loop is than it had to be. Not for a pair.
    times: Option<f64>,
}

/// The signal that is shown.
struct One {
    back: Back,
    net: NetId,
    /// The ends, and the parts between them.
    from: String,
    to: String,
    /// The name of the ground part near the worst place, and of capacitors that carry much of it.
    near: Option<String>,
    caps: Vec<String>,
}

enum News {
    One(Box<Result<One, String>>),
    Brief(Brief),
    /// How many signals there are to be compared, and of how many.
    Count(usize, usize),
    Done,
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

#[derive(Default)]
pub(crate) struct Returns {
    pub open: bool,
    /// The board that this is about, and the signal of it.
    board: Weak<Board>,
    net: Option<String>,
    /// Somebody has picked it.
    is_picked: bool,
    one: Option<Result<One, String>>,
    list: Vec<Brief>,
    count: (usize, usize),
    /// The shown signal, and the list of all.
    running: Option<Running>,
    listing: Option<Running>,
    is_slow: bool,
    is_whole: bool,
    /// The glow is new.
    is_fresh: bool,
}

enum Pressed {
    Close,
    Net(String),
    Slow(bool),
}

fn sent(news: &Option<Running>) -> Result<News, TryRecvError> {
    news.as_ref().map_or(Err(TryRecvError::Empty), |r| r.news.try_recv())
}

fn advisor(board: &Board, older: Option<Arc<Advisor>>) -> Advisor {
    let rules = Rules::load(board, &Places::new(board));
    match older {
        Some(a) => a.again(board, &rules),
        None => Advisor::new(board, &rules),
    }
}

fn mm(a: Pt, b: Pt) -> f64 {
    a.distance(b) / f64::from(MM)
}

fn one(advisor: &Advisor, board: &Board, net: NetId) -> Result<One, String> {
    let back = Back::of(advisor, board, net).map_err(|e| e.to_string())?;
    let name = |p: u32| board.footprints[p as usize].reference().to_owned();
    let [from, to] = back.ways[0].ends.map(|e| name(e.part));
    let caps = back.quick.jumps.iter().filter(|j| j.amps.abs() > 0.15);
    let mut caps: Vec<String> = caps.filter_map(|j| j.part.map(name)).collect();
    caps.dedup();
    caps.truncate(4);
    let near = back.quick.worst.and_then(|w| {
        let far = |p: &u32| mm(board.footprints[*p as usize].transform.translate, w);
        let parts = (0..board.footprints.len() as u32).filter(|p| far(p) < 6.0);
        parts.min_by(|a, b| far(a).total_cmp(&far(b))).map(name)
    });
    Ok(One { back, net, from, to, near, caps })
}

/// All fast signals of the board, the longest first.
fn fast(advisor: &Advisor, board: &Board) -> Vec<NetId> {
    let mut length = vec![0.0; board.nets.len()];
    for t in &board.tracks {
        length[t.net.0 as usize] += mm(t.start, t.end);
    }
    let all = (0..board.nets.len() as u32).map(NetId);
    let is_fast = |n: &NetId| length[n.0 as usize] > 0.0 && advisor.intent.net(*n).bus.is_fast();
    let mut all: Vec<NetId> = all.filter(is_fast).collect();
    all.sort_by(|a, b| length[b.0 as usize].total_cmp(&length[a.0 as usize]));
    all
}

impl Brief {
    fn is_bad(&self) -> bool {
        self.times.is_some_and(|t| t > 2.5) && self.aside > 3.0
    }
}

/// How much one had to look at a signal: the larger, the sooner.
fn worry(b: &Brief) -> f64 {
    b.times.unwrap_or(0.0)
}

impl App {
    pub(crate) fn returns_or_not(&mut self) {
        let was_whole = self.sees_all();
        self.returns.open = !self.returns.open;
        if self.returns.open {
            self.close_beside(Command::Returns);
        } else {
            (self.returns.running, self.returns.listing) = (None, None);
            // What is only half done is begun anew.
            self.returns.board = Weak::new();
        }
        if was_whole && !self.sees_all() {
            self.run(Command::Fit);
        }
        // The copper is drawn in other colours now.
        self.changed.all();
    }

    pub(crate) fn shows_returns(&self) -> bool {
        self.returns.open && !self.is_at_start() && self.doc.is_some() && !self.on_schematic()
    }

    /// Whether a way back is drawn on the board.
    pub(crate) fn shows_glow(&self) -> bool {
        self.shows_returns() && !self.in_space() && matches!(self.returns.one, Some(Ok(_)))
    }

    /// Lets go of another board.
    pub(crate) fn forget_returns(&mut self) {
        self.returns = Returns { open: self.returns.open, ..Returns::default() };
    }

    /// The signal that is selected, if it is one with tracks.
    fn picked_signal(&self) -> Option<String> {
        let doc = self.doc.as_ref()?;
        let net = doc.selection.iter().map(|t| doc.net_of(*t)).find(|n| *n != NetId::NONE)?;
        let has_track = doc.board.tracks.iter().any(|t| t.net == net);
        (has_track && NetKind::of_name(doc.net_name(net)).is_none())
            .then(|| doc.board.nets[net.0 as usize].to_string())
    }

    pub(crate) fn look_at_returns(&mut self) {
        if !self.shows_returns() || self.moving.is_some() {
            return;
        }
        loop {
            match sent(&self.returns.running) {
                Ok(News::One(one)) => {
                    self.returns.one = Some(*one);
                    (self.returns.is_fresh, self.returns.running) = (true, None);
                    self.changed.all();
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.returns.one = Some(Err("this program has a fault there".to_owned()));
                    self.returns.running = None;
                }
            }
        }
        let mut better = None;
        loop {
            let of = &mut self.returns;
            match sent(&of.listing) {
                Ok(News::Brief(b)) => {
                    let at = of.list.partition_point(|o| worry(o) >= worry(&b));
                    of.list.insert(at, b);
                }
                Ok(News::Count(shown, all)) => of.count = (shown, all),
                Ok(_) | Err(TryRecvError::Disconnected) => {
                    of.listing = None;
                    // The one with the largest loop is the one to look at.
                    let worst = of.list.first().filter(|b| b.is_bad() && !of.is_picked);
                    better = worst.map(|b| b.net.clone());
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        let picked = self.picked_signal();
        let Some(doc) = &self.doc else { return };
        if doc.filling.is_busy() || self.auto.is_busy() {
            return;
        }
        let is_new = !std::ptr::eq(self.returns.board.as_ptr(), Arc::as_ptr(&doc.board));
        let board = doc.board.clone();
        if is_new {
            self.returns.board = Arc::downgrade(&board);
            (self.returns.list, self.returns.count) = (Vec::new(), (0, 0));
            self.returns.listing = Some(self.list_signals(board.clone()));
        }
        // The first of the list is the one to look at, if nobody has picked one.
        let first = || self.returns.list.first().map(|b| b.net.clone());
        let is_picked = picked.is_some();
        let goal = picked.or(better).or_else(|| self.returns.net.clone()).or_else(first);
        self.returns.is_picked |= is_picked;
        if goal.is_some() && (is_new || goal != self.returns.net) {
            let net = goal.as_ref().and_then(|g| board.nets.iter().position(|n| **n == **g));
            self.returns.net = goal;
            match net {
                Some(net) => {
                    self.returns.running = Some(self.look_at_signal(board, NetId(net as u32)))
                }
                None => (self.returns.one, self.returns.net) = (None, None),
            }
        }
    }

    fn look_at_signal(&self, board: Arc<Board>, net: NetId) -> Running {
        let (send, news) = channel();
        let (older, wake) = (self.guide.advisor(), self.wake.clone());
        self.compute.pool.spawn(move || {
            let own = Board::clone(&board);
            // Whoever changes the board next need not copy it.
            drop(board);
            let one = one(&advisor(&own, older), &own, net);
            if send.send(News::One(Box::new(one))).is_ok() {
                wake();
            }
        });
        Running { stop: Arc::default(), news }
    }

    fn list_signals(&self, board: Arc<Board>) -> Running {
        let (sender, news) = channel();
        let stop: Arc<AtomicBool> = Arc::default();
        let (older, wake, compute) =
            (self.guide.advisor(), self.wake.clone(), self.compute.clone());
        let is_stopped = stop.clone();
        std::thread::spawn(move || {
            let own = Board::clone(&board);
            drop(board);
            let send = |news| {
                if sender.send(news).is_ok() {
                    wake();
                }
            };
            let advisor = compute.pool.install(|| advisor(&own, older));
            let all = fast(&advisor, &own);
            send(News::Count(all.len().min(MOST), all.len()));
            let mut done: Vec<NetId> = Vec::new();
            for &net in &all[..all.len().min(MOST)] {
                if is_stopped.load(Ordering::Relaxed) {
                    return;
                }
                if done.contains(&net) {
                    continue;
                }
                let Ok(back) = compute.pool.install(|| Back::of(&advisor, &own, net)) else {
                    continue;
                };
                done.extend(back.ways.iter().flat_map(|w| &w.nets));
                let (q, is_pair) = (&back.quick, back.ways.len() == 2);
                send(News::Brief(Brief {
                    net: own.nets[net.0 as usize].to_string(),
                    near: q.near,
                    aside: q.aside,
                    times: (!is_pair).then(|| q.area / back.least.max(1e-6)),
                }));
            }
            send(News::Done);
        });
        Running { stop, news }
    }

    /// The glow, if it is another one than before.
    pub(crate) fn new_glow(&mut self) -> Option<Scene> {
        if !self.shows_glow() || !std::mem::take(&mut self.returns.is_fresh) {
            return None;
        }
        let Some(Ok(one)) = &self.returns.one else { return None };
        Some(glow(&one.back, self.returns.is_slow))
    }

    /// The signal with dots that go along it, and those that come back.
    pub(crate) fn draw_returns(&mut self, window: Area) {
        if !self.shows_glow() {
            return;
        }
        let Some(Ok(one)) = &self.returns.one else { return };
        let k = f64::from(self.ui.scale);
        let design = self.rooms(window).design;
        let camera = &self.camera;
        let at = |p: Pt| camera.to_screen([f64::from(p.x), f64::from(p.y)]).map(|v| (v / k) as f32);
        let point = camera.scale() / k * f64::from(MM);
        let is_moving = self.films() == Films::Moving;
        let lap = if is_moving { (self.now / LAP).fract() } else { 0.0 };
        let is_slow = self.returns.is_slow && one.back.slow.is_some();
        let (back, spread) = (&one.back, one.back.spread(self.returns.is_slow));
        self.ui.clipped(design, |ui| {
            for way in &back.ways {
                draw_way(ui, way, &at, point);
            }
            // The way back first, so that the signal is above it.
            let near = |[x, y]: [f32; 2]| design.has([x, y]);
            let count = spread.paths.len().max(1) as f64;
            for (i, path) in spread.paths.iter().enumerate() {
                let line = Lengths::of(path.iter().map(|d| d.at));
                let many = (line.all() * point / (APART * 6.0)).round().clamp(1.0, 8.0);
                for j in 0..many as usize {
                    let t =
                        (lap + i as f64 * 0.618_034 + j as f64 / many + i as f64 / count).fract();
                    let (n, p) = line.place(t);
                    let layer = path[n.min(path.len() - 1)].layer;
                    let p = at(p);
                    if near(p) {
                        dot(ui, p, 1.9, glows_in(layer).mix(theme::TEXT, 0.45));
                    }
                }
            }
            if let (true, Some(p)) = (one.is_far() && !is_slow, spread.worst) {
                let ([x, y], r) = (at(p), 9.0);
                let ring = Area::new(x - r, y - r, 2.0 * r, 2.0 * r);
                ui.frame(ring, r, theme::WARNING.fade(0.25), theme::WARNING);
            }
            for (way, sign) in back.ways.iter().zip([1.0, -1.0]) {
                let line = Lengths::of(points(way).into_iter());
                let many = (line.all() * point / APART).round().clamp(2.0, 60.0);
                for j in 0..many as usize {
                    let t = (sign * lap + j as f64 / many).rem_euclid(1.0);
                    let p = at(line.place(t).1);
                    if near(p) {
                        dot(ui, p, 3.0, theme::TEXT);
                    }
                }
            }
        });
        self.ui.moving |= is_moving;
    }

    pub(crate) fn show_returns(&mut self, area: Area) {
        if area.w <= 0.0 || !self.shows_returns() {
            return;
        }
        self.dock(area);
        let mut of = std::mem::take(&mut self.returns);
        let mut pressed = None;
        let mut helps = Vec::new();
        if let (Some(Ok(one)), Some(path)) = (&of.one, self.guide.path()) {
            helps = path
                .steps
                .iter()
                .flat_map(|s| &s.tips)
                .filter(|t| is_about(t, one, self.doc.as_ref()))
                .map(|t| t.says.clone())
                .collect();
        }
        if let Some(doc) = &self.doc {
            pressed = of.show(&mut self.ui, doc, area, &helps);
        }
        self.returns = of;
        match pressed {
            None => {}
            Some(Pressed::Close) => self.returns_or_not(),
            Some(Pressed::Slow(is_slow)) => {
                (self.returns.is_slow, self.returns.is_fresh) = (is_slow, true);
                self.changed.all();
            }
            Some(Pressed::Net(name)) => {
                let net = self.doc.as_ref().and_then(|d| d.net_named(&name));
                self.select(net.map(Target::Net).into_iter().collect());
                self.zoom_to_selection();
            }
        }
    }

    /// The signal whose way back is shown: its name, the part of the current near the track, and how far
    /// half of it goes aside in millimetres. Or why there is none.
    pub fn way_back(&self) -> Option<Result<(&str, f64, f64), &str>> {
        let name = self.returns.net.as_deref()?;
        Some(match self.returns.one.as_ref()? {
            Ok(one) => {
                let s = one.back.spread(self.returns.is_slow);
                Ok((name, s.near, s.aside))
            }
            Err(e) => Err(e),
        })
    }
}

/// A tip about the way back of this signal.
fn is_about(tip: &ecad_guide::Tip, one: &One, doc: Option<&crate::document::Document>) -> bool {
    let of = |n: &NetId| {
        doc.is_some_and(|d| {
            let name = short(d.net_name(*n));
            tip.title.split(' ').any(|w| w == name)
        })
    };
    matches!(tip.key, "plane-gap" | "return-via")
        && one.back.ways.iter().flat_map(|w| &w.nets).any(of)
}

/// The colour of what flows in a layer.
fn glows_in(layer: Layer) -> Color {
    theme::surface(Surface::Layer(layer))
}

fn dot(ui: &mut Ui, [x, y]: [f32; 2], r: f32, color: Color) {
    let disc = |r: f32| Area::new(x - r, y - r, 2.0 * r, 2.0 * r);
    ui.fill(disc(r + 1.0), r + 1.0, theme::GROUND.fade(0.6));
    ui.fill(disc(r), r, color);
}

fn draw_way(ui: &mut Ui, way: &Way, at: &impl Fn(Pt) -> [f32; 2], point: f64) {
    for step in &way.steps {
        match *step {
            Step::Track { layer, width, from, to } => {
                let width = (width * point).max(2.5) as f32;
                ui.line(at(from), at(to), width, glows_in(layer));
            }
            Step::Part { from, to, .. } => ui.line(at(from), at(to), 2.0, theme::TEXT.fade(0.6)),
            Step::Hole { at: p, drill, .. } => {
                let r = (drill * point).max(5.0) as f32;
                let [x, y] = at(p);
                let ring = Area::new(x - r, y - r, 2.0 * r, 2.0 * r);
                ui.frame(ring, r, theme::GROUND, theme::TEXT.fade(0.7));
            }
        }
    }
}

/// The points of a way, one after the other.
fn points(way: &Way) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for step in &way.steps {
        match *step {
            Step::Track { from, to, .. } | Step::Part { from, to, .. } => out.extend([from, to]),
            Step::Hole { at, .. } => out.push(at),
        }
    }
    out.dedup();
    out
}

/// Points with how far each of them is from the first, in millimetres.
struct Lengths(Vec<(f64, Pt)>);

impl Lengths {
    fn of(points: impl Iterator<Item = Pt>) -> Lengths {
        let mut out: Vec<(f64, Pt)> = Vec::new();
        for p in points {
            let far = out.last().map_or(0.0, |l| l.0 + mm(l.1, p));
            out.push((far, p));
        }
        Lengths(out)
    }

    fn all(&self) -> f64 {
        self.0.last().map_or(0.0, |l| l.0)
    }

    /// A place by the part of the way that is behind it, and the number of the point before.
    fn place(&self, part: f64) -> (usize, Pt) {
        let far = part * self.all();
        let next = self.0.partition_point(|p| p.0 < far).clamp(1, self.0.len().max(2) - 1);
        let (Some(a), Some(b)) = (self.0.get(next - 1), self.0.get(next)) else {
            return (0, self.0.first().map_or(Pt { x: 0, y: 0 }, |p| p.1));
        };
        let t = (far - a.0) / (b.0 - a.0).max(1e-9);
        let on = |a: i32, b: i32| a + (f64::from(b - a) * t) as i32;
        (next - 1, Pt { x: on(a.1.x, b.1.x), y: on(a.1.y, b.1.y) })
    }
}

/// How strong the current is in each square of all layers, in amperes for each millimetre.
fn strengths(s: &Spread) -> Vec<Vec<f32>> {
    s.flats.iter().map(|f| f.flow.iter().map(|[x, y]| x.hypot(*y)).collect()).collect()
}

/// The current as light in the colours of the layers.
fn glow(back: &Back, is_slow: bool) -> Scene {
    let [w, h] = back.grid.count;
    let all = strengths(back.spread(is_slow));
    // What counts as bright is the same for quick and slow ones, so that one can compare them.
    let mut order: Vec<f32> =
        strengths(&back.quick).into_iter().flatten().filter(|v| *v > 0.0).collect();
    order.sort_by(f32::total_cmp);
    let bright = order.get(order.len() * 99 / 100).copied().unwrap_or(1.0).max(1e-6);
    let colors: Vec<[f32; 4]> = back.quick.flats.iter().map(|f| glows_in(f.layer).rgba()).collect();
    let (wide, tall) = (w * FINE, h * FINE);
    let mut dots = Vec::with_capacity(wide * tall * 4);
    for i in 0..wide * tall {
        // Between the middles of four squares.
        let place = |v: usize, count: usize| {
            let v = ((v as f32 + 0.5) / FINE as f32 - 0.5).clamp(0.0, (count - 1) as f32);
            (v as usize, (v as usize + 1).min(count - 1), v.fract())
        };
        let ((x0, x1, x), (y0, y1, y)) = (place(i % wide, w), place(i / wide, h));
        let (mut sum, mut color) = (0.0, [0.0; 3]);
        for (layer, c) in all.iter().zip(&colors) {
            let v = (layer[y0 * w + x0] * (1.0 - x) + layer[y0 * w + x1] * x) * (1.0 - y)
                + (layer[y1 * w + x0] * (1.0 - x) + layer[y1 * w + x1] * x) * y;
            sum += v;
            (0..3).for_each(|d| color[d] += v * c[d]);
        }
        let light = (sum / bright).sqrt().min(1.0);
        dots.extend(color.map(|c| (c / sum.max(1e-9) * 255.0) as u8));
        dots.push((light * 235.0) as u8);
    }
    let [a, b] = [[-0.5, -0.5], [w as f64 - 0.5, h as f64 - 0.5]].map(|p| back.grid.at(p));
    let size = [(b.x - a.x) as f32 / 2.0, (b.y - a.y) as f32 / 2.0];
    let tile = Tile {
        surface: MAP,
        center: [a.x + size[0] as i32, a.y + size[1] as i32],
        across: [size[0], 0.0],
        down: [0.0, size[1]],
        opacity: 1.0,
        picture: Arc::new(Picture::of_pixels(wide as u32, tall as u32, dots)),
        item: 0,
    };
    let (bars, vertices, indices) = (Vec::new(), Vec::new(), Vec::new());
    Scene {
        sheets: vec![Sheet { surface: MAP, bars, vertices, indices }],
        tiles: vec![tile],
        items: vec![Item { source: Source::Frame(0), net: NetId::NONE }],
        bounds: Rect { min: a, max: b },
        bad_outlines: Vec::new(),
    }
}

/// How much of the current flows in each layer, from 0 to 1.
fn shares(s: &Spread) -> Vec<(Layer, f64)> {
    let each: Vec<f64> =
        strengths(s).iter().map(|f| f.iter().map(|v| f64::from(*v)).sum()).collect();
    let all: f64 = each.iter().sum::<f64>().max(1e-9);
    let mut out: Vec<(Layer, f64)> =
        s.flats.iter().map(|f| f.layer).zip(each.iter().map(|e| e / all)).collect();
    out.retain(|o| o.1 > 0.02);
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out
}

impl One {
    /// Whether half of the current goes around something.
    fn is_far(&self) -> bool {
        self.back.ways.len() == 1 && self.back.quick.aside > 3.0 * self.back.reach
    }

    /// What is good or bad about it, in one line, and why that matters.
    fn verdict(&self, is_slow: bool) -> (String, Color, String) {
        let s = &self.back.quick;
        if self.back.ways.len() == 2 {
            let other = 100.0 * s.near;
            let head = format!("{other:.0} % comes back on the other line");
            let why = "The two lines of a pair carry the same current in opposite ways, so they are the way back of each other. Keep them side by side all the way.";
            return (head, theme::TEXT, why.to_owned());
        }
        if is_slow {
            let head = "A slow signal takes the shortest way".to_owned();
            let why = "Slow currents go where the resistance is least, all over the copper. Fast ones stay right below their track, as that makes the smallest magnetic field.";
            return (head, theme::TEXT, why.to_owned());
        }
        let far = self.is_far();
        if !far && s.near >= GOOD {
            let head = "Good: it comes back right below".to_owned();
            let why = "Signal and way back are close to each other, so the loop is small. A small loop sends little noise and picks up little.";
            return (head, theme::TEXT, why.to_owned());
        }
        if far {
            let place = self.near.as_ref().map_or(String::new(), |p| format!(" near {p}"));
            let head = format!("Half of it goes {:.0} mm aside", s.aside);
            let why = format!(
                "The copper below the track does not lead it back, and it takes a detour{place}. Signal and way back make a large loop there, which works like an antenna."
            );
            return (head, theme::WARNING, why);
        }
        let head = "It spreads beside the track".to_owned();
        let why = "The copper below is far away or has gaps, so the way back is wider than it could be. A layer of ground right below the track would hold it together.";
        (head, theme::WARNING, why.to_owned())
    }
}

/// A line with a value at the right.
fn fact(ui: &mut Ui, at: Area, y: &mut f32, words: &str, value: &str, swatch: Option<Color>) {
    let mut line = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
    *y += theme::ROW;
    if let Some(color) = swatch {
        let mark = line.cut_left(20.0);
        ui.fill(Area::new(mark.x, mark.y + mark.h / 2.0 - 5.0, 10.0, 10.0), 5.0, color);
    }
    ui.text(line, Side::Right, value, text(theme::BODY, theme::TEXT).medium());
    ui.text(line, Side::Left, words, text(theme::BODY, theme::QUIET));
}

fn square_mm(v: f64) -> String {
    if v < 10.0 { format!("{v:.1} mm²") } else { format!("{v:.0} mm²") }
}

impl Returns {
    fn show(
        &mut self,
        ui: &mut Ui,
        doc: &crate::document::Document,
        area: Area,
        helps: &[String],
    ) -> Option<Pressed> {
        let mut pressed = None;
        let mut rest = area;
        let mut top = rest.cut_top(40.0).inset(14.0, 5.0);
        if ui.icon_button("close returns", top.cut_right(30.0), Icon::Close, false) {
            pressed = Some(Pressed::Close);
        }
        ui.text(
            top,
            Side::Left,
            "Where the current flows",
            text(theme::BODY, theme::TEXT).semibold(),
        );
        let is_busy = self.running.is_some();
        ui.scrolled("returns", rest, |ui, at| {
            let mut y = at.y;
            match &self.one {
                None if is_busy || self.listing.is_some() => says(ui, at, &mut y, "Working…", theme::QUIET),
                None => says(ui, at, &mut y, "No fast signal is known on this board. Click on any track to see where its current comes back.", theme::QUIET),
                Some(Err(e)) => {
                    let name = self.net.as_deref().map_or("", short);
                    says(ui, at, &mut y, &format!("{name}: {e}."), theme::WARNING);
                    says(ui, at, &mut y, "Click on another track to see its current.", theme::QUIET);
                }
                Some(Ok(one)) => {
                    if let Some(p) = show_one(ui, doc, at, &mut y, one, self.is_slow, is_busy, helps) {
                        pressed = Some(p);
                    }
                }
            }
            if !self.list.is_empty() || self.listing.is_some() {
                let (shown, all) = self.count;
                let count = match self.listing.is_some() {
                    true => "Working…".to_owned(),
                    false if shown < all => format!("the {shown} longest of {all}"),
                    false => String::new(),
                };
                head(ui, at, &mut y, "Fast signals, the largest loops first", &count);
            }
            let few = if self.is_whole || self.list.len() <= FEW + 1 { self.list.len() } else { FEW };
            for b in &self.list[..few] {
                let is_now = self.net.as_ref() == Some(&b.net);
                let (inner, clicked) = row(ui, at, &mut y, theme::ROW, ("signal back", &b.net));
                let (value, color) = match b.times {
                    None => (format!("pair, {:.0} %", 100.0 * b.near), theme::QUIET),
                    Some(t) if b.is_bad() => (format!("{t:.0}× too large"), theme::WARNING),
                    Some(_) if b.near < GOOD => (format!("{:.0} % below", 100.0 * b.near), theme::TEXT),
                    Some(_) => (format!("{:.0} % below", 100.0 * b.near), theme::QUIET),
                };
                let style = text(theme::BODY, theme::TEXT);
                let used = ui.text(inner, Side::Right, &value, text(theme::BODY, color));
                let name = Area { w: inner.w - used - 8.0, ..inner };
                ui.text(name, Side::Left, short(&b.net), if is_now { style.semibold() } else { style });
                if clicked {
                    pressed = Some(Pressed::Net(b.net.clone()));
                }
            }
            if few < self.list.len() {
                let (inner, clicked) = row(ui, at, &mut y, theme::ROW, "more signals back");
                let words = format!("{} more", self.list.len() - few);
                ui.text(inner, Side::Left, &words, text(theme::SMALL, theme::QUIET));
                self.is_whole |= clicked;
            }
            y += 10.0;
            says(ui, at, &mut y, "Click on any track to see its current. Worked out from the copper as it is filled. What it can't know is how the current goes on inside of the chips.", theme::QUIET);
            y - at.y
        });
        pressed
    }
}

fn show_one(
    ui: &mut Ui,
    doc: &crate::document::Document,
    at: Area,
    y: &mut f32,
    one: &One,
    is_slow: bool,
    is_busy: bool,
    helps: &[String],
) -> Option<Pressed> {
    let mut pressed = None;
    let (back, s) = (&one.back, one.back.spread(is_slow));
    let mut name = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
    *y += theme::ROW + 4.0;
    let far = match is_busy {
        true => "Working…".to_owned(),
        false => format!("{} to {}, {:.0} mm", one.from, one.to, back.ways[0].length()),
    };
    let used = ui.text(name, Side::Right, &far, text(theme::SMALL, theme::QUIET));
    name.cut_right(used + 8.0);
    ui.text(
        name,
        Side::Left,
        short(doc.net_name(one.net)),
        text(theme::TITLE, theme::TEXT).semibold(),
    );
    if back.slow.is_some() {
        let choice = Area::new(at.x, *y, at.w, 30.0).inset(14.0, 0.0);
        *y += 40.0;
        let half = (choice.w - 6.0) / 2.0;
        for (i, (label, slow)) in
            [("As it is, fast", false), ("If it were slow", true)].into_iter().enumerate()
        {
            let place = Area::new(choice.x + i as f32 * (half + 6.0), choice.y, half, choice.h);
            if ui.button(
                if slow { "slow current" } else { "fast current" },
                place,
                label,
                slow == is_slow,
            ) && slow != is_slow
            {
                pressed = Some(Pressed::Slow(slow));
            }
        }
    }
    let (words, color, why) = one.verdict(is_slow);
    let place = Area::new(at.x + 14.0, *y, at.w - 28.0, 1e4);
    *y += ui.paragraph(place, &words, 20.0, text(theme::BODY, color).semibold()) + 4.0;
    says(ui, at, y, &why, theme::QUIET);
    if !is_slow {
        for words in helps {
            says(ui, at, y, words, theme::TEXT);
        }
    }
    if back.ways.len() == 1 {
        let within = format!("Within {} mm of the track", ecad_bench::three(back.reach));
        fact(ui, at, y, &within, &format!("{:.0} %", 100.0 * s.near), None);
        fact(ui, at, y, "The loop", &square_mm(s.area), None);
        fact(ui, at, y, "At best it could be", &square_mm(back.least), None);
        if !one.caps.is_empty() && !is_slow {
            fact(ui, at, y, "Through capacitors", &one.caps.join(", "), None);
        }
    }
    let mut on: Vec<String> = Vec::new();
    for step in back.ways.iter().flat_map(|w| &w.steps) {
        if let Step::Track { layer, .. } = step {
            let name = doc.layer_name(*layer);
            if !on.contains(&name) {
                on.push(name);
            }
        }
    }
    head(ui, at, y, "Drawn on the board", "");
    let on = if on.len() > 3 { format!("{} layers", on.len()) } else { on.join(", ") };
    fact(ui, at, y, "The signal", &on, Some(theme::TEXT));
    // The two lines of a pair do most of it by themselves.
    let whole = if back.ways.len() == 2 { 1.0 - s.near } else { 1.0 };
    for (layer, part) in shares(s) {
        let words = format!("Back in {}", doc.layer_name(layer));
        fact(ui, at, y, &words, &format!("{:.0} %", 100.0 * part * whole), Some(glows_in(layer)));
    }
    if one.is_far() && !is_slow {
        fact(ui, at, y, "The largest detour", "", Some(theme::WARNING));
    }
    pressed
}
