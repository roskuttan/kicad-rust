//! Shows how a tool is used: a short moving picture under the tools while the pointer rests on
//! one, with a line of words. Beside the list of a job it shows what the line does. The pictures are drawn here, in the colours of the design.

use crate::app::{App, Command};
use crate::jobs::Does;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_board::Layer;
use ecad_scene::{Ink, Surface};
use std::process::{Command as Program, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

mod jobs;

/// Size of a picture as it is drawn below, in points.
const SIZE: At = [136.0, 96.0];
/// How long the pointer rests on a tool before its picture shows, in seconds.
const REST: f64 = 0.45;
/// While one goes from tool to tool, the next picture shows at once.
const STAYS: f64 = 0.6;
/// How long the last picture stands before all begins again.
const HOLD: f32 = 1.1;
/// How often it plays. Then the last picture stays.
const TIMES: f32 = 3.0;
const STEP: f32 = 17.0;
/// Of a track, a wire and a thin line.
const TRACK: f32 = 4.0;
const WIRE: f32 = 1.6;
const THIN: f32 = 0.9;

type At = [f32; 2];

/// What the pictures at the tools do.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Films {
    #[default]
    Moving,
    /// Only the last picture, for those who don't like it when something moves.
    Still,
    Off,
}

impl Films {
    pub const ALL: [Films; 3] = [Films::Moving, Films::Still, Films::Off];

    pub fn name(self) -> &'static str {
        match self {
            Films::Moving => "Moving",
            Films::Still => "Still",
            Films::Off => "Off",
        }
    }
}

/// Asks in the background whether the system was told that things should not move. Windows is not
/// asked yet.
pub fn ask_system(wants_calm: Arc<AtomicBool>) {
    let (program, words, calm) = if cfg!(target_os = "macos") {
        ("defaults", ["read", "com.apple.universalaccess", "reduceMotion"], "1")
    } else if cfg!(target_os = "linux") {
        ("gsettings", ["get", "org.gnome.desktop.interface", "enable-animations"], "false")
    } else {
        return;
    };
    std::thread::spawn(move || {
        let answer = Program::new(program).args(words).stderr(Stdio::null()).output();
        if answer.is_ok_and(|a| String::from_utf8_lossy(&a.stdout).trim() == calm) {
            wants_calm.store(true, Ordering::Relaxed);
        }
    });
}

/// The tool or the line of a list that the pointer rests on.
#[derive(Default)]
pub(crate) struct Watched {
    at: Option<(Does, f64)>,
    /// When a picture was seen last.
    seen: Option<f64>,
}

struct Film {
    seconds: f32,
    words: String,
    draw: fn(&mut Stage),
}

impl Film {
    /// How long it takes until it begins again.
    fn round(&self) -> f32 {
        self.seconds + HOLD
    }
}

impl App {
    /// The pointer or the keyboard is on a tool, or on none.
    pub(crate) fn watch_tool(&mut self, command: Option<Command>) {
        // An open list has the say.
        if !self.has_list() {
            self.watch(command.map(Does::Run));
        }
    }

    pub(crate) fn watch(&mut self, does: Option<Does>) {
        let now = self.now;
        match (does, self.watched.at) {
            (Some(c), Some((old, _))) if c == old => {}
            (Some(c), _) => {
                let goes_on = self.watched.seen.is_some_and(|t| now - t < STAYS);
                self.watched.at = Some((c, if goes_on { now - REST } else { now }));
            }
            (None, _) => self.watched.at = None,
        }
    }

    /// What the pictures do: as somebody chose, or else as the system wants it.
    pub fn films(&self) -> Films {
        let system =
            if self.wants_calm.load(Ordering::Relaxed) { Films::Still } else { Films::Moving };
        self.prefs.films.unwrap_or(system)
    }

    pub(crate) fn watched(&self) -> Option<Does> {
        self.watched.at.map(|w| w.0)
    }

    fn film_of(&self, does: Does) -> Option<Film> {
        let is_free = self.films() != Films::Off && !self.ui.is_held() && self.asked.is_none();
        let film = film(does, self.keys_for(Command::Turn));
        film.filter(|_| is_free)
    }

    /// The tool or line whose picture shows now.
    pub fn film_shown(&self) -> Option<Does> {
        let (does, since) = self.watched.at?;
        (self.now - since >= REST && self.film_of(does).is_some()).then_some(does)
    }

    /// Whether that picture moves now.
    pub fn film_plays(&self) -> bool {
        let film = self.film_shown().and_then(|d| self.film_of(d));
        film.is_some_and(|f| self.films() == Films::Moving && self.played() < TIMES * f.round())
    }

    /// For how long the picture has been there, in seconds.
    fn played(&self) -> f32 {
        self.watched.at.map_or(0.0, |w| (self.now - w.1 - REST).max(0.0)) as f32
    }

    pub(crate) fn time_to_film(&self) -> Option<f64> {
        let (does, since) = self.watched.at?;
        let left = since + REST - self.now;
        (left > 0.0 && self.film_of(does).is_some()).then_some(left)
    }

    /// Shows how the tool works in `area` under the tools. Gives `false` if there is no room.
    pub(crate) fn show_film(&mut self, mut area: Area) -> bool {
        let shown = self.film_shown().filter(|_| !self.has_list());
        let Some(does) = shown else { return true };
        let Some(film) = self.film_of(does) else { return true };
        let style = text(theme::SMALL, theme::QUIET);
        area.cut_top(14.0);
        let k = area.w / SIZE[0];
        let inner = area.w - 2.0 * theme::PADDING;
        let lines = self.ui.wrapped(&film.words, inner, 6, style);
        if area.h < SIZE[1] * k + 8.0 + lines.len() as f32 * STEP + 6.0 {
            return false;
        }
        let whole = area;
        self.play(&film, area.cut_top(SIZE[1] * k));
        area.cut_top(8.0);
        for line in &lines {
            self.ui.text(area.cut_top(STEP).inset(theme::PADDING, 0.0), Side::Left, line, style);
        }
        // It comes softly, but the next one is there at once.
        let near = self.ui.appear(id("film"));
        if near < 1.0 {
            self.ui.fill(whole, 0.0, theme::PANEL.fade(1.0 - near));
        }
        true
    }

    /// The same beside a tool, where the tools have no names or there is no room under them. Gives
    /// `false` if there is nothing to show yet.
    pub(crate) fn film_beside(&mut self, under: Area, command: Command, window: Area) -> bool {
        if self.film_shown() != Some(Does::Run(command)) {
            return false;
        }
        let head = (command.title(self.doc.as_ref()), self.keys_for(command));
        self.film_panel(under, Some(head), window)
    }

    /// The same beside a list. Its line has the name and the keys already.
    pub(crate) fn film_at_list(&mut self, list: Area, window: Area) {
        self.film_panel(list, None, window);
    }

    /// To the right of something, or else to its left. Gives `false` if it fits nowhere.
    fn film_panel(&mut self, by: Area, head: Option<(&str, &str)>, window: Area) -> bool {
        const K: f32 = 1.6;
        let Some(film) = self.film_shown().and_then(|d| self.film_of(d)) else { return false };
        let (main, side) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
        let [w, h] = SIZE.map(|v| v * K);
        let lines = self.ui.wrapped(&film.words, w - 24.0, 6, side);
        let whole = h + if head.is_some() { 34.0 } else { 8.0 } + lines.len() as f32 * STEP + 10.0;
        let right = by.right() + 8.0;
        let x = if right + w <= window.w { right } else { by.x - 8.0 - w };
        let y = by.y.min(window.h - whole - 8.0).max(8.0);
        if x < 0.0 || whole + 8.0 > window.h {
            return false;
        }
        let area = Area::new(x, y, w, whole);
        self.ui.panel(area.inset(-1.0, -1.0));
        let mut rest = area;
        self.play(&film, rest.cut_top(h));
        rest = rest.inset(12.0, 0.0);
        match head {
            Some((title, keys)) => {
                let row = rest.cut_top(32.0);
                self.ui.text(row, Side::Left, title, main.semibold());
                self.ui.text(row, Side::Right, keys, side);
            }
            None => _ = rest.cut_top(8.0),
        }
        for line in &lines {
            self.ui.text(rest.cut_top(STEP), Side::Left, line, side);
        }
        true
    }

    fn play(&mut self, film: &Film, area: Area) {
        let plays = self.film_plays();
        let gone = self.played() % film.round();
        let t = if plays { gone.min(film.seconds) } else { film.seconds };
        self.watched.seen = Some(self.now);
        self.ui.fill(area, 0.0, theme::GROUND);
        let (k, turn) = (area.w / SIZE[0], self.keys_for(Command::Turn));
        let is_page = self.on_schematic();
        self.ui.clipped(area, |ui| {
            (film.draw)(&mut Stage { ui, o: [area.x, area.y], k, t, turn, is_page });
        });
        self.ui.moving |= plays;
    }
}

/// Where a picture is drawn, at a time in seconds.
struct Stage<'a> {
    ui: &'a mut Ui,
    o: At,
    k: f32,
    t: f32,
    /// The key that turns things.
    turn: &'a str,
    is_page: bool,
}

fn mix(a: At, b: At, t: f32) -> At {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Things start and stop softly.
fn soft(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where something is that comes to each place at a time.
fn on_way(way: &[(f32, At)], t: f32) -> At {
    let next = way.iter().position(|w| w.0 > t).unwrap_or(way.len());
    match (next.checked_sub(1).map(|i| way[i]), way.get(next)) {
        (Some((from, a)), Some(&(to, b))) => mix(a, b, soft((t - from) / (to - from))),
        (Some((_, a)), None) => a,
        (None, first) => first.map_or([0.0; 2], |f| f.1),
    }
}

/// The way of a track or wire: straight, then at half a right angle.
fn bend([x, y]: At, b: At) -> [At; 3] {
    let (dx, dy) = (b[0] - x, b[1] - y);
    let slant = dx.abs().min(dy.abs());
    let long = [dx - slant * dx.signum(), dy - slant * dy.signum()];
    [[x, y], [x + long[0], y + long[1]], b]
}

fn layer(l: Layer) -> Color {
    theme::surface(Surface::Layer(l)).on(theme::GROUND)
}

/// Of a bare board: green, but light on a light ground, so that all on it can be seen.
fn laminate() -> Color {
    theme::GROUND.mix(Color::hex(0x2E7A5C), 0.38)
}

fn ink(i: Ink) -> Color {
    theme::surface(Surface::Ink(i, None)).on(theme::GROUND)
}

impl Stage<'_> {
    fn at(&self, p: At) -> At {
        [self.o[0] + p[0] * self.k, self.o[1] + p[1] * self.k]
    }

    /// How far something is that begins at a time and takes a while, 0 to 1.
    fn since(&self, from: f32, takes: f32) -> f32 {
        soft((self.t - from) / takes)
    }

    fn line(&mut self, points: &[At], width: f32, color: Color) {
        for pair in points.windows(2) {
            let (a, b) = (self.at(pair[0]), self.at(pair[1]));
            self.ui.line(a, b, width * self.k, color);
        }
    }

    /// The lines around a shape.
    fn ring(&mut self, points: &[At], width: f32, color: Color) {
        self.line(points, width, color);
        if let [first, .., last] = points {
            self.line(&[*last, *first], width, color);
        }
    }

    fn dot(&mut self, p: At, r: f32, color: Color) {
        let ([x, y], r) = (self.at(p), r * self.k);
        self.ui.fill(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, color);
    }

    fn field(&mut self, a: At, b: At, round: f32, color: Color) {
        let ([x, y], [r, s]) = (self.at([a[0].min(b[0]), a[1].min(b[1])]), {
            self.at([a[0].max(b[0]), a[1].max(b[1])])
        });
        self.ui.fill(Area::new(x, y, r - x, s - y), round * self.k, color);
    }

    /// A pad with a hole.
    fn pad(&mut self, p: At, color: Color) {
        self.dot(p, 6.0, color);
        self.dot(p, 2.6, theme::GROUND);
    }

    fn words(&mut self, p: At, words: &str, size: f32, color: Color) {
        let [x, y] = self.at(p);
        let h = 20.0 * self.k;
        let style = text(size * self.k, color).medium();
        self.ui.text(Area::new(x, y - h / 2.0, 200.0, h), Side::Left, words, style);
    }

    /// As much of the words as is typed at a rate of ten letters a second.
    fn typed<'w>(&self, words: &'w str, from: f32) -> &'w str {
        let n = ((self.t - from) * 10.0).max(0.0) as usize;
        words.char_indices().nth(n).map_or(words, |(i, _)| &words[..i])
    }

    /// A field with words and the caret behind them.
    fn typing(&mut self, a: At, w: f32, words: &str, from: f32) {
        let typed = self.typed(words, from);
        let ([x, y], k) = (self.at(a), self.k);
        let area = Area::new(x, y, w * k, 18.0 * k);
        self.ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, theme::CONTROL);
        self.words([a[0] + 6.0, a[1] + 9.0], typed, 11.0, theme::TEXT);
        let style = text(11.0 * k, theme::TEXT).medium();
        let caret = a[0] + 7.0 + self.ui.width(typed, style) / k;
        self.line(&[[caret, a[1] + 4.5], [caret, a[1] + 13.5]], 1.0, theme::TEXT);
    }

    /// A key that is pressed at a time.
    fn key(&mut self, p: At, keys: &str, at: f32) {
        let near = self.since(at - 0.25, 0.2) - self.since(at + 0.7, 0.3);
        if near <= 0.0 {
            return;
        }
        let k = self.k;
        let style = text(11.0 * k, theme::INK.fade(near)).semibold();
        let w = self.ui.width(keys, style) / k + 12.0;
        let down = if (at..at + 0.18).contains(&self.t) { 1.5 } else { 0.0 };
        let (a, b) = ([p[0] - w / 2.0, p[1] - 9.0], [p[0] + w / 2.0, p[1] + 9.0]);
        self.field([a[0], a[1] + 2.0], [b[0], b[1] + 2.0], 3.0, theme::CONTROL.fade(near));
        let fill = theme::TEXT.fade(near);
        self.field([a[0], a[1] + down], [b[0], b[1] + down], 3.0, fill);
        self.words([a[0] + 6.0, p[1] + down], keys, 11.0, theme::INK.fade(near));
    }

    /// The pointer on its way. A ring spreads where it clicks. In the end it steps aside, so that
    /// one sees what was made.
    fn hand(&mut self, way: &[(f32, At)], clicks: &[f32]) {
        for &at in clicks {
            let gone = (self.t - at) / 0.45;
            if (0.0..1.0).contains(&gone) {
                let ([x, y], r) = (self.at(on_way(way, at)), (4.0 + 9.0 * gone) * self.k);
                let area = Area::new(x - r, y - r, 2.0 * r, 2.0 * r);
                self.ui.frame(area, r, Color::CLEAR, theme::TEXT.fade(1.0 - gone));
            }
        }
        let end = way.last().map_or(0.0, |w| w.0).max(clicks.last().copied().unwrap_or(0.0));
        let [x, y] = on_way(way, self.t);
        let aside = if y < 60.0 { [18.0, 20.0] } else { [22.0, -6.0] };
        let aside = [(x + aside[0]).min(122.0), y + aside[1]];
        let [x, y] = mix([x, y], aside, self.since(end + 0.45, 0.4));
        // Its tip is where it points at. Dark around it, so that it is seen on everything.
        let form = [[0.0, 0.0], [0.0, 11.5], [3.1, 8.8], [7.8, 8.5]].map(|p| [x + p[0], y + p[1]]);
        self.ring(&form, 3.2, theme::GROUND);
        for i in 0..=12 {
            let t = i as f32 / 12.0;
            self.line(&[form[0], mix(form[1], form[3], t)], 1.2, theme::TEXT);
        }
        self.line(&[form[0], form[2]], 1.6, theme::TEXT);
    }

    /// A part with two ends, turned by an angle: a resistor on a page, or its two pads on a board.
    /// Gives its ends.
    fn part(&mut self, p: At, angle: f32, is_page: bool) -> [At; 2] {
        let (sin, cos) = angle.sin_cos();
        let on = |x: f32, y: f32| [p[0] + x * cos - y * sin, p[1] + x * sin + y * cos];
        let form = |x: f32, y: f32| [on(-x, -y), on(x, -y), on(x, y), on(-x, y)];
        if is_page {
            let body = ink(Ink::Body);
            self.line(&[on(-18.0, 0.0), on(-10.0, 0.0)], WIRE, body);
            self.line(&[on(10.0, 0.0), on(18.0, 0.0)], WIRE, body);
            self.ring(&form(10.0, 4.5), WIRE, body);
            return [on(-18.0, 0.0), on(18.0, 0.0)];
        }
        let silk = layer(Layer::F_SILK);
        for y in [-7.5, 7.5] {
            self.line(&[on(-4.0, y), on(4.0, y)], 1.2, silk);
        }
        for x in [-10.0, 10.0] {
            for i in -4..=4 {
                let x = x + i as f32 * 0.9;
                self.line(&[on(x, -4.5), on(x, 4.5)], 1.6, layer(Layer::F_CU));
            }
        }
        [on(-10.0, 0.0), on(10.0, 0.0)]
    }

    /// The end of a pin that comes from the left or right.
    fn pin(&mut self, p: At, from: f32) {
        self.line(&[[p[0] + from, p[1]], p], WIRE, ink(Ink::Pin));
    }

    fn chip(&mut self, a: At, b: At) {
        self.field(a, b, 0.0, theme::surface(Surface::Ink(Ink::BodyFill, None)));
        self.ring(&[a, [b[0], a[1]], b, [a[0], b[1]]], WIRE, ink(Ink::Body));
    }

    fn led(&mut self, [x, y]: At) {
        let c = ink(Ink::Body);
        self.line(&[[x - 18.0, y], [x - 6.0, y]], WIRE, c);
        self.line(&[[x + 6.0, y], [x + 18.0, y]], WIRE, c);
        self.ring(&[[x - 6.0, y - 7.0], [x - 6.0, y + 7.0], [x + 6.0, y]], WIRE, c);
        self.line(&[[x + 6.0, y - 7.0], [x + 6.0, y + 7.0]], WIRE, c);
        for d in [0.0, 6.0] {
            let tip = [x + 5.0 + d, y - 16.0];
            self.line(&[[x - 1.0 + d, y - 10.0], tip], 1.2, c);
            self.line(&[[tip[0] - 3.5, tip[1]], tip, [tip[0], tip[1] + 3.5]], 1.2, c);
        }
    }

    /// Ground, by its top.
    fn ground(&mut self, [x, y]: At) {
        let c = ink(Ink::Body);
        self.line(&[[x, y], [x, y + 7.0]], WIRE, c);
        self.ring(&[[x - 8.0, y + 7.0], [x + 8.0, y + 7.0], [x, y + 15.0]], WIRE, c);
    }

    /// The part of a circle between two angles.
    fn arc(&mut self, m: At, r: f32, from: f32, to: f32, width: f32, color: Color) {
        let on = |i: usize| {
            let a = from + (to - from) * i as f32 / 40.0;
            [m[0] + r * a.cos(), m[1] + r * a.sin()]
        };
        let points: Vec<At> = (0..=40).map(on).collect();
        self.line(&points, width, color);
    }
}

fn film(does: Does, turn: &str) -> Option<Film> {
    let of_job =
        |(seconds, words, draw): (f32, &str, _)| Film { seconds, words: words.to_owned(), draw };
    let Does::Run(command) = does else { return jobs::film(does).map(of_job) };
    let (seconds, words, draw): (f32, &str, fn(&mut Stage)) = match command {
        Command::Pointer => {
            let words = match turn {
                "" => "Drag a part to move it.".to_owned(),
                turn => format!("Drag a part to move it. {turn} turns it."),
            };
            return Some(Film { seconds: 4.0, words, draw: moving });
        }
        Command::Track => (4.5, "Click a pad, then where it goes. V changes sides.", track),
        Command::Lengths => (3.4, "Drag along a track to make it longer.", lengths),
        Command::Fanout => (3.6, "Click a chip. Each pad gets its own way out.", ways_out),
        Command::Outline => (3.0, "Pull it open, or type its size.", outline),
        Command::Zone => (3.0, "Enter fills the board with copper, or click corners.", zone),
        Command::Line => (4.2, "Click each corner, double click to end.", lines),
        Command::Arc => (4.0, "Click both ends, then where it goes through.", arc),
        Command::Rectangle => (3.0, "Click a corner, then the one across.", rectangle),
        Command::Circle => (3.0, "Click the middle, then the edge.", circle),
        Command::Polygon => (4.2, "Click each corner, double click to fill it.", polygon),
        Command::BoardText => (3.5, "Click where it goes, then type.", board_text),
        Command::Part => (3.7, "Type what you need, then click where it goes.", part),
        Command::Power => (2.8, "Pick a supply or ground, then click a pin.", power),
        Command::Wire => (3.2, "Click a pin, then the pin it goes to.", wire),
        Command::Bus => (4.0, "Click along it. One thick line for many wires.", bus),
        Command::Label => (4.6, "Wires with the same name are joined, without a line.", label),
        Command::Unused => (2.4, "Click a pin that stays open on purpose.", unused),
        Command::Text => (3.5, "Click where it goes, then type.", page_text),
        _ => return jobs::film(does).map(of_job),
    };
    Some(Film { seconds, words: words.to_owned(), draw })
}

fn moving(s: &mut Stage) {
    let way = [(0.1, [92.0, 80.0]), (0.7, [36.0, 32.0]), (0.9, [36.0, 32.0]), (2.0, [82.0, 34.0])];
    let shift = on_way(&way, s.t.max(0.9));
    let turns = if s.turn.is_empty() { 0.0 } else { s.since(2.3, 0.15) };
    let angle = turns * std::f32::consts::FRAC_PI_2;
    let far = [82.0, 80.0];
    if (0.7..3.1).contains(&s.t) {
        let lit = theme::TEXT.fade(0.16);
        s.dot(shift, 19.0, lit);
    }
    let [_, end] = s.part(shift, angle, s.is_page);
    // What it is connected with stays joined.
    if s.is_page {
        s.line(&[end, [end[0], far[1]], [140.0, far[1]]], WIRE + 0.4, ink(Ink::Wire));
    } else {
        s.line(&[end, far], THIN, theme::QUIET);
        s.pad(far, layer(Layer::F_CU));
    }
    if !s.turn.is_empty() {
        s.key([116.0, 34.0], s.turn, 2.3);
    }
    let mut way = way.to_vec();
    way.push((3.1, way[3].1));
    s.hand(&way, &[0.8]);
}

fn track(s: &mut Stage) {
    let (from, to, via) = ([20.0, 28.0], [116.0, 66.0], [56.0, 40.0]);
    let (front, back) = (layer(Layer::F_CU), layer(Layer::B_CU));
    let way = [(0.1, [40.0, 76.0]), (0.7, from), (0.9, from), (1.8, via), (2.5, via), (3.5, to)];
    let hand = on_way(&way, s.t);
    if s.t < 3.6 {
        s.line(&[if s.t > 0.8 { hand } else { from }, to], THIN, theme::QUIET);
    }
    if s.t > 2.2 {
        s.line(&bend(via, hand), TRACK, back);
    }
    // Another track is in the way on the front.
    s.line(&[[84.0, 0.0], [84.0, 96.0]], TRACK, front.mix(theme::GROUND, 0.45));
    if s.t > 0.8 {
        let end = if s.t > 2.2 { via } else { hand };
        s.line(&bend(from, end), TRACK, front);
    }
    s.pad(from, front);
    s.pad(to, front);
    if s.t > 2.2 {
        s.dot(via, 5.0, theme::TEXT.mix(theme::GROUND, 0.25));
        s.dot(via, 2.3, theme::GROUND);
    }
    s.key([56.0, 74.0], "V", 2.2);
    s.hand(&way, &[0.8, 3.6]);
}

fn lengths(s: &mut Stage) {
    let (front, y) = (layer(Layer::F_CU), 34.0);
    let way = [(0.1, [60.0, 82.0]), (0.7, [30.0, y]), (0.9, [30.0, y]), (2.5, [106.0, y])];
    let x = on_way(&way, s.t.max(0.9))[0];
    let mut points = vec![[-4.0, y]];
    let mut at = 30.0;
    while at + 13.0 <= x {
        points.extend([[at, y], [at, y + 24.0], [at + 6.5, y + 24.0], [at + 6.5, y]]);
        at += 13.0;
    }
    points.push([140.0, y]);
    s.line(&points, 2.6, front);
    // The one it should be as long as.
    s.line(&[[-4.0, 76.0], [140.0, 76.0]], 2.6, front.mix(theme::GROUND, 0.45));
    s.line(&[[-4.0, 20.0], [140.0, 20.0]], 2.6, front.mix(theme::GROUND, 0.45));
    s.hand(&way, &[0.8]);
}

/// A chip with rows of pads. The outer ones leave on the front, those behind them go through a via
/// and leave on the back.
fn ways_out(s: &mut Stage) {
    let (front, back) = (layer(Layer::F_CU), layer(Layer::B_CU));
    let middle = [68.0, 48.0];
    let way = [(0.1, [112.0, 84.0]), (0.9, middle), (3.6, middle)];
    let grown = s.since(1.1, 1.4);
    let pitch = 13.0;
    let place = |x: i32, y: i32| {
        [middle[0] + (x as f32 + 0.5) * pitch, middle[1] + (y as f32 + 0.5) * pitch]
    };
    let far = |from: At, to: At, by: f32| {
        [from[0] + (to[0] - from[0]) * by, from[1] + (to[1] - from[1]) * by]
    };
    let outward = |v: i32| if v < 0 { -1.0 } else { 1.0 };
    for x in -2..2i32 {
        for y in -2..2i32 {
            let p = place(x, y);
            let is_inner = [x, y].iter().all(|v| (-1..1).contains(v));
            let is_side = !(-1..1).contains(&x);
            if is_inner {
                // First to its via, then on below the others.
                let via = [p[0] + outward(x) * pitch / 2.0, p[1] + outward(y) * pitch / 2.0];
                let end = [via[0] + outward(x) * 40.0, via[1]];
                if grown > 0.5 {
                    s.line(&[via, far(via, end, (grown - 0.5) * 2.0)], 2.6, back);
                }
                s.line(&[p, far(p, via, (grown * 2.0).min(1.0))], 2.6, front);
                if grown > 0.45 {
                    s.dot(via, 3.4, theme::TEXT.mix(theme::GROUND, 0.25));
                    s.dot(via, 1.5, theme::GROUND);
                }
            } else {
                let end = if is_side {
                    [p[0] + outward(x) * 27.0, p[1]]
                } else {
                    [p[0], p[1] + outward(y) * 21.0]
                };
                s.line(&[p, far(p, end, grown)], 2.6, front);
            }
            s.dot(p, 3.6, front.mix(theme::TEXT, 0.35));
        }
    }
    s.hand(&way, &[1.0]);
}

/// The corners of a rectangle that is pulled from one to the other.
fn pulled(a: At, b: At) -> [At; 4] {
    [a, [b[0], a[1]], b, [a[0], b[1]]]
}

fn outline(s: &mut Stage) {
    let (a, b) = ([22.0, 14.0], [114.0, 78.0]);
    let way = [(0.1, [60.0, 50.0]), (0.7, a), (0.9, a), (2.1, b)];
    if s.t > 0.8 {
        let hand = on_way(&way, s.t);
        s.field(a, hand, 0.0, laminate());
        s.ring(&pulled(a, hand), 1.6, layer(Layer::EDGE));
    }
    s.part([50.0, 34.0], 0.0, false);
    s.part([88.0, 54.0], std::f32::consts::FRAC_PI_2, false);
    s.hand(&way, &[0.8, 2.1]);
}

fn zone(s: &mut Stage) {
    let (a, b) = ([12.0, 10.0], [124.0, 86.0]);
    let front = layer(Layer::F_CU);
    let filled = s.since(1.1, 0.5);
    s.field([a[0] + 3.0, a[1] + 3.0], [b[0] - 3.0, b[1] - 3.0], 2.0, front.fade(0.55 * filled));
    s.ring(&pulled(a, b), 1.6, layer(Layer::EDGE));
    let line = bend([34.0, 30.0], [100.0, 52.0]);
    s.line(&line, TRACK + 7.0, theme::GROUND);
    s.dot(line[0], 9.5, theme::GROUND);
    s.dot(line[2], 9.5, theme::GROUND);
    s.line(&line, TRACK, front);
    s.pad(line[0], front);
    s.pad(line[2], front);
    // Ground is joined with the copper by four arms.
    let ground = [44.0, 66.0];
    s.dot(ground, 9.5, theme::GROUND);
    for arm in [[10.5, 0.0], [0.0, 10.5]] {
        let ends = [-1.0, 1.0].map(|v| [ground[0] + v * arm[0], ground[1] + v * arm[1]]);
        s.line(&ends, 2.6, front.fade(0.75 * filled));
    }
    s.pad(ground, front);
    s.key([96.0, 72.0], "Enter", 1.0);
}

fn lines(s: &mut Stage) {
    let all = [[20.0, 70.0], [48.0, 24.0], [82.0, 62.0], [116.0, 26.0]];
    let way = [
        (0.1, [60.0, 84.0]),
        (0.6, all[0]),
        (0.8, all[0]),
        (1.4, all[1]),
        (1.6, all[1]),
        (2.2, all[2]),
        (2.4, all[2]),
        (3.0, all[3]),
    ];
    corners(s, &way, &all, &[0.7, 1.5, 2.3, 3.1], false);
    s.hand(&way, &[0.7, 1.5, 2.3, 3.1, 3.3]);
}

/// Draws from corner to corner, and to the pointer.
fn corners(s: &mut Stage, way: &[(f32, At)], all: &[At], clicks: &[f32], is_area: bool) {
    let silk = layer(Layer::F_SILK);
    let done = clicks.iter().filter(|c| **c <= s.t).count();
    let mut points = all[..done].to_vec();
    if (1..all.len()).contains(&done) {
        points.push(on_way(way, s.t));
    }
    if is_area && points.len() > 2 {
        s.ring(&points, 1.6, silk);
    } else {
        s.line(&points, 1.6, silk);
    }
}

fn arc(s: &mut Stage) {
    let (a, b, top) = ([28.0, 68.0], [108.0, 68.0], [68.0, 28.0]);
    let silk = layer(Layer::F_SILK);
    let way = [(0.1, [70.0, 86.0]), (0.6, a), (0.8, a), (1.6, b), (1.8, b), (3.0, top)];
    let hand = on_way(&way, s.t);
    if s.t > 1.7 {
        // Through both ends and the pointer: the middle lies straight above the middle.
        let (half, rise) = (40.0, 68.0 - hand[1]);
        let (dx, m) = (hand[0] - 68.0, |r: f32| 68.0 - r);
        let y = (dx * dx + rise * rise - half * half) / (2.0 * rise.max(0.5));
        let r = half.hypot(y);
        if r < 900.0 && rise > 0.5 {
            let end = (y / r).asin();
            let (from, to) = (std::f32::consts::PI - end, std::f32::consts::TAU + end);
            s.arc([68.0, m(y)], r, from, to, 1.6, silk);
        } else {
            s.line(&[a, b], 1.6, silk);
        }
        s.dot(b, 1.8, silk);
    } else if s.t > 0.7 {
        s.line(&[a, hand], 1.6, silk);
    }
    if s.t > 0.7 {
        s.dot(a, 1.8, silk);
    }
    s.hand(&way, &[0.7, 1.7, 3.1]);
}

fn rectangle(s: &mut Stage) {
    let (a, b) = ([28.0, 22.0], [108.0, 70.0]);
    let way = [(0.1, [60.0, 60.0]), (0.7, a), (0.9, a), (2.0, b)];
    if s.t > 0.8 {
        s.ring(&pulled(a, on_way(&way, s.t)), 1.6, layer(Layer::F_SILK));
    }
    s.hand(&way, &[0.8, 2.1]);
}

fn circle(s: &mut Stage) {
    let (m, edge) = ([62.0, 48.0], [96.0, 48.0]);
    let way = [(0.1, [100.0, 82.0]), (0.7, m), (0.9, m), (2.0, edge)];
    let silk = layer(Layer::F_SILK);
    if s.t > 0.8 {
        let r = on_way(&way, s.t)[0] - m[0];
        s.arc(m, r, 0.0, std::f32::consts::TAU, 1.6, silk);
        s.dot(m, 1.4, silk);
    }
    s.hand(&way, &[0.8, 2.1]);
}

fn polygon(s: &mut Stage) {
    let all = [[30.0, 72.0], [40.0, 22.0], [104.0, 30.0], [92.0, 72.0]];
    let way = [
        (0.1, [70.0, 50.0]),
        (0.6, all[0]),
        (0.8, all[0]),
        (1.4, all[1]),
        (1.6, all[1]),
        (2.2, all[2]),
        (2.4, all[2]),
        (3.0, all[3]),
    ];
    let filled = s.since(3.3, 0.2);
    if filled > 0.0 {
        // Strips from the left side to the right one.
        for i in 0..=60 {
            let t = i as f32 / 60.0;
            let ends = [mix(all[1], all[0], t), mix(all[2], all[3], t)];
            s.line(&ends, 1.4, layer(Layer::F_SILK).fade(filled));
        }
    }
    corners(s, &way, &all, &[0.7, 1.5, 2.3, 3.1], true);
    s.hand(&way, &[0.7, 1.5, 2.3, 3.1, 3.3]);
}

fn write(s: &mut Stage, words: &str, color: Color) {
    let p = [36.0, 34.0];
    let way = [(0.1, [90.0, 84.0]), (0.7, p), (1.0, p), (1.4, [104.0, 76.0])];
    if s.t > 0.8 {
        let typed = s.typed(words, 1.3).to_owned();
        s.words(p, &typed, 17.0, color);
        if s.t < 2.6 {
            s.typing([30.0, 52.0], 76.0, words, 1.3);
        }
    }
    s.key([68.0, 80.0], "Enter", 2.5);
    s.hand(&way, &[0.8]);
}

fn board_text(s: &mut Stage) {
    write(s, "Made by me", layer(Layer::F_SILK));
}

fn page_text(s: &mut Stage) {
    write(s, "Set to 5 V", ink(Ink::Note));
}

fn part(s: &mut Stage) {
    let to = [68.0, 58.0];
    let way = [(1.7, [112.0, 84.0]), (2.7, to)];
    if s.t < 1.6 {
        s.typing([18.0, 16.0], 100.0, "led", 0.3);
        if s.t > 0.8 {
            s.field([18.0, 37.0], [118.0, 53.0], 2.0, theme::PRESSED);
            s.words([24.0, 45.0], "LED", 11.0, theme::TEXT);
        }
        s.key([98.0, 76.0], "Enter", 1.35);
        return;
    }
    s.led(on_way(&way, s.t));
    s.hand(&way, &[2.8]);
}

fn power(s: &mut Stage) {
    let pin = [82.0, 42.0];
    s.chip([18.0, 18.0], [62.0, 66.0]);
    s.pin(pin, -20.0);
    s.words([42.0, 42.0], "GND", 9.0, ink(Ink::PinName));
    let way = [(0.2, [112.0, 70.0]), (1.6, pin)];
    s.ground(on_way(&way, s.t));
    s.hand(&way, &[1.8]);
}

fn wire(s: &mut Stage) {
    let (a, b) = ([46.0, 28.0], [90.0, 66.0]);
    let green = ink(Ink::Wire);
    s.part([28.0, 28.0], 0.0, true);
    s.part([108.0, 66.0], 0.0, true);
    let way = [(0.1, [70.0, 84.0]), (0.7, a), (0.9, a), (2.2, b)];
    if s.t > 0.8 {
        let hand = on_way(&way, s.t);
        s.line(&[a, [hand[0], a[1]], hand], WIRE + 0.4, green);
    }
    s.hand(&way, &[0.8, 2.3]);
}

fn bus(s: &mut Stage) {
    let (x, blue, green) = (68.0, ink(Ink::Bus), ink(Ink::Wire));
    let way = [(0.1, [100.0, 50.0]), (0.7, [x, 8.0]), (0.9, [x, 8.0]), (1.9, [x, 88.0])];
    for (i, y) in [20.0, 40.0, 60.0].into_iter().enumerate() {
        let near = s.since(2.3 + 0.35 * i as f32, 0.25);
        if near > 0.0 {
            let color = green.fade(near);
            s.line(&[[26.0, y], [x - 8.0, y], [x, y + 8.0]], WIRE, color);
            s.line(&[[110.0, y], [x + 8.0, y], [x, y + 8.0]], WIRE, color);
            s.words([28.0, y - 6.0], &format!("D{i}"), 9.0, ink(Ink::LocalLabel).fade(near));
            s.words([96.0, y - 6.0], &format!("D{i}"), 9.0, ink(Ink::LocalLabel).fade(near));
        }
    }
    if s.t > 0.8 {
        s.line(&[[x, 8.0], [x, on_way(&way, s.t)[1]]], 4.0, blue);
    }
    s.hand(&way, &[0.8, 2.0]);
}

fn label(s: &mut Stage) {
    let green = ink(Ink::Wire);
    let ends = [[36.0, 28.0], [88.0, 68.0]];
    s.part([18.0, 28.0], 0.0, true);
    s.part([118.0, 68.0], 0.0, true);
    s.line(&[ends[0], [62.0, 28.0]], WIRE + 0.4, green);
    s.line(&[[74.0, 68.0], [100.0, 68.0]], WIRE + 0.4, green);
    let way = [
        (0.1, [64.0, 84.0]),
        (0.6, [44.0, 28.0]),
        (1.5, [44.0, 28.0]),
        (2.2, [80.0, 68.0]),
        (3.2, [80.0, 68.0]),
    ];
    for (i, from) in [(0, 0.8), (1, 2.4)] {
        let typed = s.typed("OUT", from).to_owned();
        let at = [[44.0, 21.0], [76.0, 61.0]][i];
        s.words(at, &typed, 11.0, ink(Ink::LocalLabel));
    }
    // Then both are one net, and light up together.
    let lit = s.since(3.3, 0.3);
    if lit > 0.0 {
        let bright = theme::TEXT.fade(lit);
        s.line(&[ends[0], [62.0, 28.0]], WIRE + 0.8, bright);
        s.line(&[[74.0, 68.0], [100.0, 68.0]], WIRE + 0.8, bright);
    }
    s.hand(&way, &[0.7, 2.3]);
}

fn unused(s: &mut Stage) {
    let pins = [[84.0, 30.0], [84.0, 54.0]];
    s.chip([22.0, 14.0], [66.0, 70.0]);
    for p in pins {
        s.pin(p, -18.0);
    }
    s.line(&[pins[0], [140.0, 30.0]], WIRE + 0.4, ink(Ink::Wire));
    let way = [(0.1, [112.0, 86.0]), (1.0, pins[1])];
    if s.t > 1.1 {
        let ([x, y], c) = (pins[1], ink(Ink::NoConnect));
        s.line(&[[x - 5.0, y - 5.0], [x + 5.0, y + 5.0]], WIRE, c);
        s.line(&[[x - 5.0, y + 5.0], [x + 5.0, y - 5.0]], WIRE, c);
    }
    s.hand(&way, &[1.1]);
}
