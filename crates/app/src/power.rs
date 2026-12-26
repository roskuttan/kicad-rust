//! What a board does when it is powered up: how warm it gets, drawn on the board itself, and a
//! list of what needs a look, the warmest parts and the supplies. It follows each change.

use crate::app::{App, Command};
use crate::course;
use crate::document::{Document, Target};
use crate::hum;
use crate::icons::Icon;
use crate::input::Key;
use crate::line::Line;
use crate::plot::{seconds, volts};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_bench::{Course, During, Fed, Hot, Note, Rail, Report, Settings, Story, amps, three};
use ecad_board::{Board, Layer, NetId};
use ecad_geom::{Pt, pt};
use ecad_project::Picture;
use ecad_render::Paint;
use ecad_scene::{Ink, Item, Scene, Sheet, Source, Surface, Tile};
use ecad_schematic::Design;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

/// What the map is drawn on.
pub(crate) const MAP: Surface = Surface::Ink(Ink::Picture, None);
/// Between lines of a note, and around it.
const STEP: f32 = 19.0;
const GAP: f32 = 7.0;
/// Rows of each list, as long as nobody asks for more.
const FEW: usize = 6;
/// Lines of a note that is not picked.
const SHORT: usize = 2;
/// What is shown around a part that is gone to, in nanometres.
const NEAR: i32 = 12_000_000;
/// The value of a condition, and its field.
const FIELD: f32 = 84.0;
/// Of the scale, in points.
const PIECES: usize = 64;
/// How much of the copper and of the print is seen on the map.
const COPPER: f32 = 0.14;
const PRINT: f32 = 0.6;

/// Something that one can know better than the program.
#[derive(Clone, PartialEq, Debug)]
enum Spot {
    /// The voltage of a net that brings power, by its name.
    Volts(String),
    Around,
    Wind,
}

/// What the person said about where the board is used.
#[derive(Clone, PartialEq, Debug)]
struct Conditions {
    volts: Vec<(String, f64)>,
    around: f64,
    wind: f64,
}

impl Default for Conditions {
    fn default() -> Conditions {
        let usual = Settings::default();
        Conditions { volts: Vec::new(), around: usual.around, wind: usual.wind }
    }
}

/// Parts of the list that can be opened.
#[derive(Clone, Copy, PartialEq, Debug)]
enum List {
    Notes,
    Hot,
    Rails,
    Guessed,
}

#[derive(Default)]
pub struct Power {
    pub open: bool,
    /// Of the board that is shown, or of the one before the last change.
    report: Option<Report>,
    /// Why there is none.
    trouble: Option<String>,
    /// The front and the back, ready to be drawn.
    scenes: Option<[Scene; 2]>,
    /// The side that is on the graphics card. True for the back.
    drawn: Option<bool>,
    /// The state of the board that was looked at last.
    seen: Weak<Board>,
    running: Option<Receiver<Result<Report, String>>>,
    conditions: Conditions,
    /// The project that they belong to.
    project: PathBuf,
    typing: Option<(Spot, Line)>,
    /// Where the voltages of supplies can be typed, in pixels.
    places: Vec<(String, [f64; 2])>,
    /// Where a click shows a supply over time.
    rails: Vec<(String, [f64; 2])>,
    /// The note that is shown whole.
    picked: Option<usize>,
    /// The supply that is shown over time, by its name. None at first: then it is the largest.
    watched: Option<String>,
    whole: Vec<List>,
}

/// What a click in the list asks for.
enum Goal {
    Part(u32),
    Net(NetId),
}

impl Power {
    pub fn report(&self) -> Option<&Report> {
        self.report.as_ref()
    }

    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    /// Whether the answer for the board that is shown is still to come.
    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// The name of the supply that is shown over time.
    pub fn watched(&self, doc: &Document) -> Option<String> {
        let largest = || {
            let rail = self.report.as_ref()?.rails.first()?;
            doc.board.nets.get(rail.net.0 as usize).cloned()
        };
        self.watched.clone().or_else(largest)
    }

    /// Where a click changes the voltage of a net that brings power, in pixels.
    pub fn place_of_volts(&self, net: &str) -> Option<[f64; 2]> {
        self.places.iter().find(|p| p.0 == net).map(|p| p.1)
    }

    /// Where a click shows a supply over time, in pixels.
    pub fn place_of_supply(&self, net: &str) -> Option<[f64; 2]> {
        self.rails.iter().find(|p| p.0 == net).map(|p| p.1)
    }

    /// What the person said about how the board is used.
    pub(crate) fn settings(&self, doc: &Document) -> Settings {
        let now = &self.conditions;
        let known = now.volts.iter().filter_map(|(net, v)| Some((doc.net_named(net)?, *v)));
        let volts = known.collect();
        Settings { around: now.around, wind: now.wind, volts, ..Settings::default() }
    }

    pub(crate) fn is_typing(&self) -> bool {
        self.open && self.typing.is_some()
    }

    fn settle(&mut self) {
        let Some((spot, line)) = self.typing.take() else { return };
        let words = line.text().trim().replace(',', ".");
        let bare = words.trim_end_matches(|c: char| !c.is_ascii_digit());
        let before = self.conditions.clone();
        let now = &mut self.conditions;
        match (spot, bare.parse::<f64>()) {
            (Spot::Volts(net), value) => {
                now.volts.retain(|v| v.0 != net);
                // An empty field goes back to what the program thinks.
                now.volts.extend(value.ok().map(|v| (net, v)));
            }
            (Spot::Around, Ok(celsius)) => now.around = celsius.clamp(-60.0, 200.0),
            (Spot::Wind, Ok(speed)) => now.wind = speed.clamp(0.0, 50.0),
            (Spot::Wind, Err(_)) => now.wind = 0.0,
            (Spot::Around, Err(_)) => {}
        }
        if self.conditions != before {
            self.seen = Weak::new();
        }
    }

    fn take(&mut self, answer: Result<Report, String>) {
        match answer {
            Ok(mut report) => {
                self.scenes = Some(report.maps.each_mut().map(|map| {
                    let picture = &mut map.picture;
                    let dots = std::mem::take(&mut picture.dots);
                    let (wide, tall) = (picture.width as u32, picture.height as u32);
                    let half = |a: i32, b: i32| ((f64::from(b) - f64::from(a)) / 2.0) as f32;
                    let area = map.area;
                    let size = [half(area.min.x, area.max.x), half(area.min.y, area.max.y)];
                    let tile = Tile {
                        surface: MAP,
                        center: [area.min.x + size[0] as i32, area.min.y + size[1] as i32],
                        across: [size[0], 0.0],
                        down: [0.0, size[1]],
                        opacity: 1.0,
                        picture: Arc::new(Picture::of_pixels(wide, tall, dots)),
                        item: 0,
                    };
                    let (bars, vertices, indices) = (Vec::new(), Vec::new(), Vec::new());
                    Scene {
                        sheets: vec![Sheet { surface: MAP, bars, vertices, indices }],
                        tiles: vec![tile],
                        items: vec![Item { source: Source::Frame(0), net: NetId::NONE }],
                        bounds: area,
                        bad_outlines: Vec::new(),
                    }
                }));
                (self.report, self.trouble) = (Some(report), None);
            }
            Err(trouble) => {
                (self.report, self.scenes, self.trouble) = (None, None, Some(trouble));
            }
        }
        (self.drawn, self.picked) = (None, None);
    }
}

fn watts(watts: f64) -> String {
    amps(watts).replace('A', "W")
}

/// What a supply does over time.
fn course_of(report: &Report, net: NetId) -> Option<(&Story, &Course)> {
    let story = report.story.as_ref()?;
    Some((story, story.courses.iter().find(|c| c.net == net)?))
}

fn degrees(celsius: f64) -> String {
    format!("{celsius:.0} °C")
}

fn on_scale(celsius: f64, (low, high): (f64, f64)) -> Color {
    let [r, g, b] = ecad_heat::color((celsius - low) / (high - low).max(1e-9)).map(|v| v as f32);
    Color::of([r, g, b, 1.0])
}

impl App {
    pub(crate) fn power_up_or_not(&mut self) {
        // A board that was seen whole is still seen whole beside the list.
        let was_whole = self.sees_all();
        self.power.open = !self.power.open;
        if self.power.open {
            self.close_beside(Command::Simulate);
        }
        self.power.typing = None;
        if was_whole && !self.sees_all() {
            self.run(Command::Fit);
        }
        // The copper under it is drawn in other colours now.
        self.changed.all();
    }

    /// The panels that are open beside the board.
    pub fn beside(&self) -> Vec<Command> {
        let all = [
            (self.checks.open, Command::Check),
            (self.wanted.open, Command::Wanted),
            (self.power.open, Command::Simulate),
            (self.live.open, Command::Live),
            (self.analyzer.open, Command::Analyzer),
            (self.signals.open, Command::Signals),
            (self.returns.open, Command::Returns),
        ];
        all.into_iter().filter(|a| a.0).map(|a| a.1).collect()
    }

    /// There is room for one panel beside the board. Closes all but one.
    pub(crate) fn close_beside(&mut self, keep: Command) {
        self.checks.open &= keep == Command::Check;
        self.wanted.open &= keep == Command::Wanted;
        if self.power.open && keep != Command::Simulate {
            self.power_up_or_not();
        }
        if self.live.open && keep != Command::Live {
            self.plug_in_or_not();
        }
        if self.analyzer.open && keep != Command::Analyzer {
            self.analyzer_or_not();
        }
        if self.signals.open && keep != Command::Signals {
            self.signals_or_not();
        }
        if self.returns.open && keep != Command::Returns {
            self.returns_or_not();
        }
    }

    /// Whether all of the board is in view.
    pub(crate) fn sees_all(&self) -> bool {
        let Some(doc) = self.doc.as_ref().filter(|_| !self.in_space()) else { return false };
        let area = doc.outline();
        let [w, h] = self.camera.size();
        let [left, top, right, bottom] = self.insets();
        [area.min, area.max].iter().all(|p| {
            let [x, y] = self.camera.to_screen([f64::from(p.x), f64::from(p.y)]);
            (left..=w - right).contains(&x) && (top..=h - bottom).contains(&y)
        })
    }

    pub(crate) fn shows_power(&self) -> bool {
        self.power.open && !self.is_at_start() && self.doc.is_some() && !self.on_schematic()
    }

    /// Whether the warmth is drawn on the board.
    pub(crate) fn shows_map(&self) -> bool {
        self.shows_power() && self.power.scenes.is_some() && !self.in_space()
    }

    /// Lets go of what was found on another board.
    pub(crate) fn forget_power(&mut self) {
        let path = self.doc.as_ref().map(|d| d.path.with_extension("")).unwrap_or_default();
        let old = std::mem::take(&mut self.power);
        let conditions = if old.project == path { old.conditions } else { Conditions::default() };
        self.power = Power { open: old.open, conditions, project: path, ..Power::default() };
    }

    /// Powers the board up in the background if it has changed.
    pub(crate) fn look_at_power(&mut self) {
        if !self.shows_power() {
            return;
        }
        let answer = self.power.running.as_ref().map(Receiver::try_recv);
        match answer {
            Some(Err(TryRecvError::Empty)) => return,
            Some(Err(TryRecvError::Disconnected)) => {
                self.power.running = None;
                let words = "the simulation stopped because of a fault in this program";
                self.power.take(Err(words.to_owned()));
            }
            Some(Ok(answer)) => {
                self.power.running = None;
                self.power.take(answer);
                self.changed.all();
            }
            None => {}
        }
        let Some(doc) = &self.doc else { return };
        let is_same = std::ptr::eq(self.power.seen.as_ptr(), Arc::as_ptr(&doc.board));
        if is_same || self.moving.is_some() || self.copper_is_coming() || self.auto.is_busy() {
            return;
        }
        let settings = self.power.settings(doc);
        let design: Option<Design> =
            self.halves().find_map(|d| Some(d.pages.as_ref()?.design.clone()));
        let board = doc.board.clone();
        let (send, running) = channel();
        let wake = self.wake.clone();
        self.power.seen = Arc::downgrade(&board);
        self.power.running = Some(running);
        self.compute.pool.spawn(move || {
            let own = Board::clone(&board);
            // Whoever changes the board next need not copy it.
            drop(board);
            if send.send(Report::of(own, design.as_ref(), &settings)).is_ok() {
                wake();
            }
        });
    }

    /// The picture of the warmth, if the side that is seen is another than before.
    pub(crate) fn new_map(&mut self) -> Option<&Scene> {
        let side = self.camera.flipped();
        if !self.shows_map() || self.power.drawn.replace(side) == Some(side) {
            return None;
        }
        self.power.scenes.as_ref().map(|s| &s[usize::from(side)])
    }

    pub(crate) fn map_paints() -> Vec<Paint> {
        vec![Paint { surface: MAP, color: [1.0; 4] }]
    }

    /// The board as it is drawn over the warmth, which needs all colours for itself.
    pub(crate) fn over_map(&self, paints: &[Paint]) -> Vec<Paint> {
        let [copper, print] = match self.camera.flipped() {
            false => [Layer::F_CU, Layer::F_SILK],
            true => [Layer::B_CU, Layer::B_SILK],
        };
        let paint = |p: &Paint| {
            let [r, g, b, _] = theme::TEXT.rgba();
            let part = match p.surface {
                Surface::Layer(l) if l == copper => COPPER,
                Surface::Layer(l) if l == print => PRINT,
                Surface::Layer(l) if l == Layer::EDGE => 1.0,
                Surface::PlatedHoles | Surface::BareHoles => {
                    let [r, g, b, _] = theme::GROUND.rgba();
                    return Some(Paint { surface: p.surface, color: [r, g, b, 0.7] });
                }
                _ => return None,
            };
            Some(Paint { surface: p.surface, color: [r, g, b, part] })
        };
        paints.iter().filter_map(paint).collect()
    }

    /// How warm the board is under the pointer.
    pub fn warmth_here(&self) -> Option<f64> {
        let p = self.pointer.filter(|_| self.shows_map() && !self.over_ui())?;
        let [x, y] = self.camera.to_board(p);
        let map = &self.power.report.as_ref()?.maps[usize::from(self.camera.flipped())];
        let place = pt(x as i32, y as i32);
        map.area.contains(place).then(|| map.at(place)).flatten()
    }

    /// Marks the warmest place of the side that is seen.
    pub(crate) fn mark_warmest(&mut self) {
        if !self.shows_map() {
            return;
        }
        let side = usize::from(self.camera.flipped());
        let warmest = self.power.report.as_ref().and_then(|r| r.maps[side].warmest);
        let Some((Pt { x, y }, celsius)) = warmest else { return };
        let k = self.ui.scale;
        let [x, y] = self.camera.to_screen([f64::from(x), f64::from(y)]).map(|v| v as f32 / k);
        for (r, color) in [(9.0, theme::GROUND), (7.5, theme::TEXT)] {
            let ring = Area::new(x - r, y - r, 2.0 * r, 2.0 * r);
            self.ui.frame(ring, r, Color::CLEAR, color);
        }
        let words = degrees(celsius);
        let style = text(theme::SMALL, theme::TEXT).medium();
        let w = self.ui.width(&words, style) + 12.0;
        let label = Area::new(x + 13.0, y - 10.0, w, 20.0);
        self.ui.fill(label, theme::SMALL_RADIUS, theme::PANEL);
        self.ui.text(label, Side::Center, &words, style);
    }

    pub(crate) fn show_power(&mut self, area: Area) {
        if area.w <= 0.0 || !self.shows_power() {
            return;
        }
        self.dock(area);
        let here = self.warmth_here();
        let mut power = std::mem::take(&mut self.power);
        let mut goal = None;
        if let Some(doc) = &self.doc {
            goal = power.show(&mut self.ui, doc, area, here);
        }
        let was_open = std::mem::replace(&mut self.power, power).open;
        debug_assert!(!was_open);
        if !self.power.open {
            self.changed.all();
        }
        match goal {
            Some(Goal::Part(part)) => self.go_to_warm(Target::Part(part)),
            Some(Goal::Net(net)) => self.select(vec![Target::Net(net)]),
            None => {}
        }
    }

    fn go_to_warm(&mut self, target: Target) {
        let Some(doc) = &self.doc else { return };
        let Target::Part(part) = target else { return };
        if part as usize >= doc.board.footprints.len() {
            return;
        }
        // Parts on the other side are only seen from there.
        let is_back = doc.board.footprints[part as usize].side == Layer::B_CU;
        let place = doc.body(part).grown(NEAR);
        if is_back != self.camera.flipped() && !self.in_space() {
            self.camera.flip();
        }
        self.select(vec![target]);
        self.camera.fly(place, self.insets(), f64::MAX);
    }
}

/// The head of a part of the list, with how many there are.
fn head(ui: &mut Ui, at: Area, y: &mut f32, words: &str, count: Option<usize>) {
    *y += GAP;
    let row = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
    *y += theme::ROW;
    ui.text(row, Side::Left, words, text(theme::SMALL, theme::QUIET).medium());
    if let Some(count) = count {
        ui.text(row, Side::Right, &count.to_string(), text(theme::SMALL, theme::FAINT));
    }
}

/// A row that can be clicked. Gives its inside, and whether it was.
pub(crate) fn row(
    ui: &mut Ui,
    at: Area,
    y: &mut f32,
    h: f32,
    name: impl std::hash::Hash,
) -> (Area, bool) {
    let row = Area::new(at.x, *y, at.w, h);
    *y += h;
    let r = ui.sense(id(name), row);
    if r.hovered {
        ui.fill(row, 0.0, theme::HOVER);
    }
    (row.inset(14.0, 0.0), r.clicked)
}

impl Power {
    /// How many of a list are shown, with a row for the rest.
    fn shown(&self, list: List, all: usize) -> usize {
        if all <= FEW + 1 || self.whole.contains(&list) { all } else { FEW }
    }

    fn rest(&mut self, ui: &mut Ui, at: Area, y: &mut f32, list: List, all: usize) {
        let shown = self.shown(list, all);
        if shown < all {
            let (inner, clicked) = row(ui, at, y, theme::ROW, ("more power", list as u8));
            let words = format!("{} more", all - shown);
            ui.text(inner, Side::Left, &words, text(theme::SMALL, theme::QUIET));
            if clicked {
                self.whole.push(list);
            }
        }
    }

    fn show(&mut self, ui: &mut Ui, doc: &Document, area: Area, here: Option<f64>) -> Option<Goal> {
        let mut goal = None;
        let mut rest = area;
        let mut top = rest.cut_top(40.0).inset(14.0, 5.0);
        if ui.icon_button("close power", top.cut_right(30.0), Icon::Close, false) {
            self.open = false;
        }
        let used =
            ui.text(top, Side::Left, "Power and heat", text(theme::BODY, theme::TEXT).semibold());
        top.cut_left(used + 10.0);
        if self.running.is_some() {
            ui.text(top, Side::Right, "Working…", text(theme::SMALL, theme::QUIET));
        }
        self.hear(ui);
        let watched = self.watched(doc);
        let report = self.report.take();
        if let Some(r) = &report {
            scale(ui, rest.cut_top(52.0).inset(14.0, 0.0), r.scale, here);
        }
        ui.scrolled("power", rest, |ui, at| {
            let mut y = at.y;
            let says = |ui: &mut Ui, y: &mut f32, words: &str| {
                let place = Area::new(at.x + 14.0, *y, at.w - 28.0, 1e4);
                *y += ui.paragraph(place, words, STEP, text(theme::SMALL, theme::QUIET)) + GAP;
            };
            let Some(report) = &report else {
                let words = match &self.trouble {
                    Some(trouble) => {
                        let mut letters = trouble.chars();
                        let first = letters.next().into_iter().flat_map(char::to_uppercase);
                        format!("{}{}.", first.collect::<String>(), letters.as_str())
                    }
                    None => "Powering the board up. Large boards take some seconds.".to_owned(),
                };
                says(ui, &mut y, &words);
                return y - at.y;
            };
            let name = |part: u32| doc.board.footprints[part as usize].reference();
            let label = |part: u32| {
                doc.board.footprints.get(part as usize).map_or("", |f| f.reference()).to_owned()
            };
            // The board may have lost parts since.
            let is_there = |part: u32| (part as usize) < doc.board.footprints.len();
            let has_net = |net: NetId| (net.0 as usize) < doc.board.nets.len();
            let own_name = |net: NetId| doc.board.nets[net.0 as usize].as_str();

            if !report.notes.is_empty() {
                head(ui, at, &mut y, "To look at", Some(report.notes.len()));
                let few = self.shown(List::Notes, report.notes.len());
                for (i, note) in report.notes[..few].iter().enumerate() {
                    let was_clicked = self.note(ui, at, &mut y, i, note);
                    if self.picked == Some(i) {
                        self.drawing(ui, at.inset(14.0, 0.0), &mut y, report, note, label);
                    }
                    if was_clicked {
                        goal = match (note.part, note.net) {
                            (Some(p), _) if is_there(p) => Some(Goal::Part(p)),
                            (_, Some(n)) if has_net(n) => Some(Goal::Net(n)),
                            _ => None,
                        };
                    }
                }
                self.rest(ui, at, &mut y, List::Notes, report.notes.len());
            }

            let hot: Vec<&Hot> = report.hot.iter().filter(|h| is_there(h.part)).collect();
            head(ui, at, &mut y, "Warmest inside, all at their most", Some(hot.len()));
            for h in &hot[..self.shown(List::Hot, hot.len())] {
                let (mut inner, clicked) = row(ui, at, &mut y, theme::ROW, ("hot", h.part));
                if clicked {
                    goal = Some(Goal::Part(h.part));
                }
                let sign = inner.cut_left(18.0);
                let dot = Area::new(sign.x, sign.y + sign.h / 2.0 - 5.0, 10.0, 10.0);
                ui.frame(dot, 2.0, on_scale(h.celsius, report.scale), theme::CONTROL);
                let (body, small) =
                    (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
                ui.text(inner.cut_right(54.0), Side::Right, &degrees(h.celsius), body);
                ui.text(inner.cut_right(62.0), Side::Right, &watts(h.most), small);
                ui.text(inner.cut_left(50.0), Side::Left, name(h.part), body);
                inner.cut_right(4.0);
                let value = doc.board.footprints[h.part as usize].value();
                ui.text(inner, Side::Left, value, small);
            }
            self.rest(ui, at, &mut y, List::Hot, hot.len());

            head(ui, at, &mut y, "Power comes from", None);
            self.places.clear();
            for f in report.fed.iter().filter(|f| has_net(f.net)) {
                self.fed(ui, at, &mut y, doc, f);
            }

            let rails: Vec<&Rail> = report.rails.iter().filter(|r| has_net(r.net)).collect();
            head(ui, at, &mut y, "Supplies, at most", Some(rails.len()));
            self.rails.clear();
            for r in &rails[..self.shown(List::Rails, rails.len())] {
                let course = course_of(report, r.net);
                let hum = hum::of(&report.noise, r.net);
                let can_open = course.is_some() || hum.is_some();
                let is_watched = can_open && watched.as_deref() == Some(own_name(r.net));
                let lost = r.lost.filter(|l| l.0 > 0.01 * r.volts.abs() && is_there(l.1));
                let mut words: Vec<String> = Vec::new();
                match course.map(|c| c.1.up) {
                    Some(Some(up)) => words.push(format!("Up after {}", seconds(up))),
                    Some(None) => words.push("Doesn't come up".to_owned()),
                    None => {}
                }
                words.extend(lost.map(|(v, part)| format!("{} less at {}", volts(v), name(part))));
                let h = theme::ROW + if words.is_empty() { 0.0 } else { STEP - 3.0 };
                let (mut inner, clicked) = row(ui, at, &mut y, h, ("rail", r.net.0));
                let middle = [inner.x + inner.w / 2.0, inner.y + inner.h / 2.0];
                let place = middle.map(|v| f64::from(v * ui.scale));
                self.rails.push((own_name(r.net).to_owned(), place));
                if clicked {
                    goal = Some(Goal::Net(r.net));
                    // An empty name is that of no supply.
                    let now = if is_watched { "" } else { own_name(r.net) };
                    self.watched = Some(now.to_owned());
                }
                let (body, small) =
                    (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
                let sign = inner.cut_left(16.0);
                if can_open {
                    let icon = if is_watched { Icon::Below } else { Icon::After };
                    ui.icon(Area { h: theme::ROW, ..sign }, icon, 14.0, theme::QUIET);
                }
                let mut line = inner.cut_top(theme::ROW);
                ui.text(line.cut_right(62.0), Side::Right, &amps(r.most), small);
                let value = format!("{} V", three(r.volts));
                ui.text(line.cut_right(66.0), Side::Right, &value, body);
                line.cut_right(6.0);
                ui.text(line, Side::Left, doc.net_name(r.net), body);
                if !words.is_empty() {
                    let line = Area { y: inner.y - 4.0, h: STEP, ..inner };
                    ui.text(line, Side::Left, &words.join(", "), small);
                }
                if !is_watched {
                    continue;
                }
                y += 2.0;
                let place = at.inset(14.0, 0.0);
                if let Some((story, course)) = course {
                    course::show(ui, place, &mut y, (story, course), None, label);
                    let own = story.plugged.iter().find(|p| p.net == r.net);
                    let first = own.map_or(0.0, |p| p.peak);
                    if first > 1.5 * r.most {
                        let words = format!("Takes up to {} at first.", amps(first));
                        let place = Area { y, h: STEP, ..place };
                        ui.text(place, Side::Left, &words, small);
                        y += STEP + GAP;
                    }
                }
                if let Some(hum) = hum {
                    let parts = doc.selection.iter().filter_map(|t| match t {
                        Target::Part(part) => Some(*part),
                        _ => None,
                    });
                    let mut parts = parts.filter(|p| hum.chips.iter().any(|c| c.part == *p));
                    let hum = (&report.noise, hum);
                    hum::show(ui, place, &mut y, hum, None, parts.next(), label);
                }
            }
            self.rest(ui, at, &mut y, List::Rails, rails.len());

            head(ui, at, &mut y, "Around the board", None);
            let now = &self.conditions;
            let around = (Spot::Around, "Air", degrees(now.around));
            let wind =
                if now.wind > 0.0 { format!("{} m/s", three(now.wind)) } else { "None".into() };
            for (spot, words, value) in [around, (Spot::Wind, "Wind from a fan", wind)] {
                let mut line = Area::new(at.x, y, at.w, theme::BUTTON + 4.0).inset(14.0, 2.0);
                y += theme::BUTTON + 4.0;
                self.field(ui, line.cut_right(FIELD), spot, &value);
                ui.text(line, Side::Left, words, text(theme::BODY, theme::TEXT));
            }
            y += GAP;

            self.models(ui, at, &mut y, doc, report);
            y - at.y
        });
        self.report = report;
        goal
    }

    /// Takes what is typed into the field.
    fn hear(&mut self, ui: &mut Ui) {
        if self.typing.is_none() || ui.blocked {
            return;
        }
        let typed = std::mem::take(&mut ui.input.text);
        if let Some((_, line)) = self.typing.as_mut().filter(|_| !typed.is_empty()) {
            line.insert(&typed);
        }
        for key in std::mem::take(&mut ui.input.keys) {
            match key {
                Key::Escape => self.typing = None,
                Key::Enter | Key::Tab => self.settle(),
                key => {
                    if let Some((_, line)) = &mut self.typing {
                        line.key(key, ui.input.mods);
                    }
                }
            }
        }
    }

    /// A value that can be typed over.
    fn field(&mut self, ui: &mut Ui, area: Area, spot: Spot, value: &str) {
        let name = format!("{spot:?}");
        let r = ui.sense(id(("power field", &name)), area);
        let is_now = self.typing.as_ref().is_some_and(|t| t.0 == spot);
        let edge = if is_now { ui.light } else { theme::CONTROL };
        ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, edge);
        let inner = area.inset(8.0, 0.0);
        let style = text(theme::BODY, theme::TEXT);
        if let Some((_, line)) = self.typing.as_mut().filter(|_| is_now) {
            ui.typed(id(("power typed", &name)), inner, line, 20.0, style);
            // A click elsewhere is an answer, too.
            if ui.input.pressed.is_some() && !r.hovered {
                self.settle();
            }
            return;
        }
        ui.text(inner, Side::Right, value, style);
        if r.clicked {
            self.settle();
            let bare = value.trim_end_matches(|c: char| !c.is_ascii_digit());
            self.typing = Some((spot, Line::new(bare.to_owned())));
        }
    }

    /// Where power comes in, with its voltage, which is often a guess.
    fn fed(&mut self, ui: &mut Ui, at: Area, y: &mut f32, doc: &Document, f: &Fed) {
        let net = doc.net_name(f.net).to_owned();
        let known = self.conditions.volts.iter().find(|v| v.0 == net).map(|v| v.1);
        let h = theme::BUTTON + STEP;
        let mut place = Area::new(at.x, *y, at.w, h).inset(14.0, 2.0);
        *y += h;
        let field = Area { h: theme::BUTTON - 4.0, ..place.cut_right(FIELD) };
        let middle = [field.x + field.w / 2.0, field.y + field.h / 2.0];
        self.places.push((net.clone(), middle.map(|v| f64::from(v * ui.scale))));
        let value = format!("{} V", three(known.unwrap_or(f.volts)));
        self.field(ui, field, Spot::Volts(net.clone()), &value);
        place.cut_right(8.0);
        let from = f.part.filter(|&p| (p as usize) < doc.board.footprints.len());
        let from = from.map(|p| doc.board.footprints[p as usize].reference().to_owned());
        let name = match &from {
            Some(part) => format!("{net} at {part}"),
            None => net,
        };
        ui.text(
            place.cut_top(theme::BUTTON - 4.0),
            Side::Left,
            &name,
            text(theme::BODY, theme::TEXT),
        );
        let is_guess = f.is_guess && known.is_none();
        let color = if is_guess { theme::WARNING } else { theme::QUIET };
        let sure = match (is_guess, f.is_mains && known.is_none()) {
            (true, _) => ". The voltage is a guess",
            (_, true) => ". The mains, 120 V in some countries",
            _ => "",
        };
        let words = format!("{} at most{sure}", amps(f.amps.abs()));
        let line = Area { h: STEP - 3.0, w: at.w - 28.0, ..place };
        ui.text(line, Side::Left, &words, text(theme::SMALL, color));
    }

    /// One thing to look at. Gives whether it was clicked.
    fn note(&mut self, ui: &mut Ui, at: Area, y: &mut f32, i: usize, note: &Note) -> bool {
        let body = text(theme::SMALL, theme::TEXT);
        let is_picked = self.picked == Some(i);
        let mut lines = ui.wrapped(&note.text, at.w - 44.0, 12, body);
        if !is_picked && lines.len() > SHORT {
            // The last line ends in dots.
            let rest = lines.split_off(SHORT - 1).join(" ");
            lines.push(rest);
        }
        let h = lines.len() as f32 * STEP + GAP;
        let (inner, clicked) = row(ui, at, y, h, ("power note", i));
        if is_picked {
            ui.fill(Area { x: at.x, w: at.w, ..inner }, 0.0, theme::PRESSED);
        }
        let mut inner = inner.inset(0.0, GAP / 2.0);
        let sign = inner.cut_left(16.0);
        let color = if note.is_bad { theme::ERROR } else { theme::WARNING };
        ui.fill(Area::new(sign.x, sign.y + 6.0, 7.0, 7.0), 3.5, color);
        for line in &lines {
            ui.text(inner.cut_top(STEP), Side::Left, line, body);
        }
        if clicked {
            self.picked = if is_picked { None } else { Some(i) };
        }
        clicked && !is_picked
    }

    /// What a note tells about, over time or over frequency.
    fn drawing(
        &self,
        ui: &mut Ui,
        area: Area,
        y: &mut f32,
        report: &Report,
        note: &Note,
        name: impl Fn(u32) -> String,
    ) {
        let (Some(net), Some(during)) = (note.net, note.during) else { return };
        match during {
            During::Start | During::Burst => {
                let Some(course) = course_of(report, net) else { return };
                *y += 4.0;
                course::show(ui, area, y, course, Some(during), name);
            }
            During::Steps | During::Switching => {
                let Some(hum) = hum::of(&report.noise, net) else { return };
                *y += 4.0;
                hum::show(ui, area, y, (&report.noise, hum), Some(during), note.part, name);
            }
        }
    }

    /// How much of this to believe.
    fn models(&mut self, ui: &mut Ui, at: Area, y: &mut f32, doc: &Document, report: &Report) {
        let names = |parts: &[u32]| {
            let all = parts.iter().filter_map(|&p| doc.board.footprints.get(p as usize));
            all.map(|f| f.reference()).collect::<Vec<_>>().join(", ")
        };
        let lists = [
            ("Take a guessed current", &report.guessed),
            (
                "Have typical values that nobody has checked against their data sheet",
                &report.typical,
            ),
            ("Left out", &report.left_out),
            ("Run a program, which is not simulated", &report.programs),
        ];
        let is_open = self.whole.contains(&List::Guessed);
        let (mut inner, clicked) = row(ui, at, y, theme::ROW, "power models");
        let sign = if is_open { Icon::Below } else { Icon::After };
        ui.icon(inner.cut_left(16.0), sign, 14.0, theme::QUIET);
        let small = text(theme::SMALL, theme::QUIET);
        ui.text(inner, Side::Left, "How sure this is", small);
        match (clicked, is_open) {
            (true, true) => self.whole.retain(|l| *l != List::Guessed),
            (true, false) => self.whole.push(List::Guessed),
            _ => {}
        }
        if !is_open {
            return;
        }
        for (words, parts) in lists.into_iter().filter(|l| !l.1.is_empty()) {
            let place = Area::new(at.x + 30.0, *y, at.w - 44.0, 1e4);
            let words = format!("{words}: {}", names(parts));
            *y += ui.paragraph(place, &words, STEP, small) + GAP;
        }
    }
}

/// The colours with their temperatures, and a mark at that under the pointer.
fn scale(ui: &mut Ui, area: Area, (low, high): (f64, f64), here: Option<f64>) {
    let mut rest = area;
    let bar = rest.cut_top(22.0);
    let bar = Area { y: bar.y + 8.0, h: 12.0, ..bar };
    let step = bar.w / PIECES as f32;
    for i in 0..PIECES {
        let celsius = low + (high - low) * (i as f64 + 0.5) / PIECES as f64;
        // A little over the next one, so that no seam is seen.
        let w = if i + 1 < PIECES { step + 0.5 } else { step };
        let piece = Area { x: bar.x + i as f32 * step, w, ..bar };
        ui.fill(piece, 0.0, on_scale(celsius, (low, high)));
    }
    let place = |celsius: f64| {
        let part = ((celsius - low) / (high - low).max(1e-9)).clamp(0.0, 1.0);
        bar.x + bar.w * part as f32
    };
    let small = text(theme::SMALL, theme::QUIET);
    if let Some(here) = here {
        let x = place(here);
        let mark = Area::new(x - 1.5, bar.y - 4.0, 3.0, bar.h + 8.0);
        ui.fill(mark.inset(-1.0, -1.0), 0.0, theme::PANEL);
        ui.fill(mark, 0.0, theme::TEXT);
        let words = format!("{} here", degrees(here));
        let w = ui.width(&words, small) + 4.0;
        let x = (x - w / 2.0).min(area.right() - w).max(area.x);
        ui.text(Area::new(x, bar.bottom() + 4.0, w, 18.0), Side::Center, &words, small);
        return;
    }
    let steps = ecad_heat::steps(low, high);
    for celsius in steps {
        let words = format!("{celsius:.0}");
        let w = ui.width(&words, small) + 2.0;
        let x = (place(celsius) - w / 2.0).min(area.right() - w).max(area.x);
        ui.text(Area::new(x, bar.bottom() + 4.0, w, 18.0), Side::Center, &words, small);
    }
}
