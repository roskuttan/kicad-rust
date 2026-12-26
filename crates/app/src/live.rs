//! The running board: it lies on the table, plugged in. Its lights shine, its buttons are pressed and
//! its knobs turned where they are, and a click on any copper puts a probe there. The list beside it
//! has the same for the keyboard, and shows each probe over time. The board runs in `live/run.rs`.

mod glass;
mod list;
mod marks;
mod programs;
mod run;
mod scope;
mod turns;
mod wifi;

pub use run::{Shine, Shown, Worker};
pub use scope::Seen;
pub use wifi::Radio;

use crate::app::{App, Command};
use crate::document::{Document, Target};
use crate::icons::Icon;
use crate::line::Line;
use crate::theme::{self, Color};
use crate::ui::{Area, Side, Ui, id, text};
use ecad_bench::{Hand, Loose, Told, Touch, Wifi};
use ecad_board::{Board, Layer, NetId};
use ecad_geom::{Pt, Rect, pt};
use ecad_schematic::Design;
use run::{Kept, Order, Start, Table};
use std::path::PathBuf;
use std::sync::{Arc, Weak};

/// Probes that a person has.
const PROBES: usize = 4;
/// How far a knob is dragged from one end to the other, and what a notch of the wheel does.
const TURN: f32 = 150.0;
const NOTCH: f64 = 0.04;
/// The size of what is pressed on the board, in points, and when it is too small to be of use.
const LARGEST: f32 = 34.0;
const SMALLEST: f32 = 8.0;
/// A light that takes this much looks as bright as it gets, in amperes.
const BRIGHT: f64 = 0.01;
/// Eyes see a hundredth of the light as about a fifth.
const EYES: f64 = 0.4;
/// Below that nothing is seen of a light.
const DARK: f64 = 0.02;
/// What is left of the board's brightness beside its lights.
pub(crate) const DUSK: f32 = 0.5;

/// A net that is looked at.
#[derive(Clone, PartialEq, Debug)]
pub struct Probe {
    pub net: NetId,
    name: String,
    /// Where it touches the board, if a click put it there.
    at: Option<Pt>,
}

/// Where one types.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Typed {
    /// To the serial port of this processor.
    Say(u32),
    /// The name and the password of the router.
    Name,
    Password,
}

/// A knob that is being turned.
#[derive(Clone, Copy)]
struct Grab {
    hand: usize,
    value: f64,
    from: [f32; 2],
}

pub struct Live {
    pub open: bool,
    table: Option<Table>,
    /// The state of the board that was plugged in last.
    seen: Weak<Board>,
    /// Its parts with the number of their pads: what `shown` says is by their places in the list.
    parts: Vec<(String, usize)>,
    shown: Shown,
    /// Seconds on the board for each second at the wall.
    pace: f64,
    /// The one before it was stopped.
    before: f64,
    probes: Vec<Probe>,
    /// What was set by hand, for when the board changes.
    hands: Vec<Kept>,
    /// Pins by part and number.
    pins: Vec<(String, String, Told)>,
    /// What sensors were made to feel.
    felt: Vec<glass::Felt>,
    /// What is felt alike and yet set for each sensor.
    apart: Option<&'static str>,
    /// Programs that were chosen, by the processors that get them.
    programs: Vec<(Option<String>, PathBuf)>,
    /// The processor for which a file is being chosen.
    asks: Option<String>,
    wants_file: bool,
    typing: Option<(Typed, Line)>,
    /// What the router around the board is told.
    wifi: Wifi,
    /// The chip whose network is joined, to open its page then.
    visits: Option<u32>,
    /// An address that the browser is to open.
    opens: Option<String>,
    grab: Option<Grab>,
    /// The button that is held down, and what is held in this pass.
    pressed: Option<usize>,
    holds: Option<usize>,
    /// The knob under the pointer.
    knob: Option<usize>,
    /// The project that all this belongs to.
    project: PathBuf,
    whole: Vec<list::List>,
    /// The chip in the list of which more is told.
    told_of: Option<u32>,
    /// The motor of which all is shown that can be set.
    told_motor: Option<u32>,
    /// How far each motor had turned in the picture before this one.
    turned: Vec<(u32, f64)>,
    /// Lights that have shone, which come first in the list.
    shone: Vec<usize>,
    /// Where things are in the list, in pixels, by their names.
    places: Vec<(String, [f64; 2])>,
}

impl Default for Live {
    fn default() -> Live {
        Live {
            open: false,
            table: None,
            seen: Weak::new(),
            parts: Vec::new(),
            shown: Shown::default(),
            pace: 1.0,
            before: 1.0,
            probes: Vec::new(),
            hands: Vec::new(),
            pins: Vec::new(),
            felt: Vec::new(),
            apart: None,
            programs: Vec::new(),
            asks: None,
            wants_file: false,
            typing: None,
            wifi: Wifi::default(),
            opens: None,
            visits: None,
            grab: None,
            pressed: None,
            holds: None,
            knob: None,
            project: PathBuf::new(),
            whole: Vec::new(),
            told_of: None,
            told_motor: None,
            turned: Vec::new(),
            shone: Vec::new(),
            places: Vec::new(),
        }
    }
}

impl Live {
    /// What the board does now.
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    pub fn probes(&self) -> &[Probe] {
        &self.probes
    }

    /// Whether the board is plugged in and has been seen.
    pub fn is_on(&self) -> bool {
        self.table.is_some() && !self.shown.volts.is_empty()
    }

    /// Where something is in the list, in pixels: `press SW1`, `pin U1.3`, `high`.
    pub fn place_of(&self, name: &str) -> Option<[f64; 2]> {
        self.places.iter().find(|p| p.0 == name).map(|p| p.1)
    }

    fn take(&mut self, shown: Shown) {
        for (i, light) in shown.lights.iter().enumerate() {
            if brightness(light.amps) > 0.0 && !self.shone.contains(&i) {
                self.shone.push(i);
            }
        }
        self.turned = self.shown.motors.iter().map(|m| (m.part, m.turns)).collect();
        self.shown = shown;
    }

    fn send(&self, order: Order) {
        if let Some(table) = &self.table {
            table.send(order);
        }
    }

    fn watch(&self) {
        self.send(Order::Watch(self.probes.iter().map(|p| p.net).collect()));
    }

    /// Puts a probe on a net, or takes it away.
    fn probe(&mut self, doc: &Document, net: NetId, at: Option<Pt>) {
        match self.probes.iter().position(|p| p.net == net) {
            Some(i) => drop(self.probes.remove(i)),
            None => {
                if self.probes.len() == PROBES {
                    self.probes.remove(0);
                }
                self.probes.push(Probe { net, name: doc.net_name(net).to_owned(), at });
            }
        }
        self.watch();
    }

    fn set(&mut self, doc: &Document, hand: usize, value: f64) {
        let Some(own) = self.shown.hands.get_mut(hand) else { return };
        let value = value.clamp(0.0, 1.0);
        if own.touch != Touch::Button {
            // Shown at once, before the board answers.
            own.value = value;
            let mut kept = kept(doc, own);
            kept.value = value;
            self.hands.retain(|k| {
                (&k.part, &k.net, k.touch, k.place)
                    != (&kept.part, &kept.net, kept.touch, kept.place)
            });
            self.hands.push(kept);
        }
        self.send(Order::Set(hand, value));
    }

    fn tell(&mut self, doc: &Document, pin: usize, told: Told) {
        let Some(own) = self.shown.pins.get_mut(pin) else { return };
        own.told = told;
        let (part, number) = pin_name(doc, own);
        self.pins.retain(|p| (&p.0, &p.1) != (&part, &number));
        self.pins.push((part, number, told));
        self.send(Order::Tell(pin, told));
    }

    fn go(&mut self, pace: f64) {
        if self.pace > 0.0 {
            self.before = self.pace;
        }
        self.pace = pace;
        self.send(Order::Pace(pace));
    }
}

fn kept(doc: &Document, hand: &Hand) -> Kept {
    Kept {
        part: hand.part.map(|p| doc.board.footprints[p as usize].reference().to_owned()),
        touch: hand.touch,
        place: hand.place,
        net: hand.net.and_then(|n| doc.board.nets.get(n.0 as usize)).cloned(),
        value: hand.value,
    }
}

/// The part and the number of a pin.
fn pin_name(doc: &Document, pin: &Loose) -> (String, String) {
    let part = &doc.board.footprints[pin.pad.part as usize];
    (part.reference().to_owned(), part.pads[pin.pad.pad as usize].number.clone())
}

/// `SW1`, or `SW1.3` for the third of several.
fn name_of(doc: &Document, hand: &Hand) -> String {
    let part = hand.part.map(|p| doc.board.footprints[p as usize].reference());
    let name = part.unwrap_or_else(|| hand.net.map_or("", |n| doc.net_name(n)));
    hand.place.map_or(name.to_owned(), |n| format!("{name}.{n}"))
}

/// A voltage in letters that don't jump about while it changes.
fn volts(volts: f64) -> String {
    match volts.abs() {
        v if v < 5e-4 => "0 V".to_owned(),
        v if v < 0.0995 => format!("{:.0} mV", volts * 1e3),
        v if v < 99.95 => format!("{volts:.2} V"),
        _ => format!("{volts:.0} V"),
    }
}

/// The last part of a net's name, which is enough beside a probe.
fn short(name: &str) -> &str {
    name.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(name)
}

/// How bright a light looks, from 0 to 1.
fn brightness(amps: f64) -> f64 {
    let bright = (amps / BRIGHT).max(0.0).powf(EYES).min(1.0);
    if bright < DARK { 0.0 } else { bright }
}

/// The lights of each part together, and how bright they are.
fn glows(lights: &[Shine]) -> Vec<(u32, Color, f32)> {
    let mut out: Vec<(u32, [f64; 3])> = Vec::new();
    for light in lights {
        let bright = brightness(light.amps);
        if bright == 0.0 {
            continue;
        }
        if out.last().is_none_or(|o| o.0 != light.part) {
            out.push((light.part, [0.0; 3]));
        }
        let last = out.len() - 1;
        out[last].1.iter_mut().zip(light.colour).for_each(|(sum, c)| {
            *sum += f64::from(c) / 255.0 * bright;
        });
    }
    let one = |(part, sum): (u32, [f64; 3])| {
        let most = sum.iter().copied().fold(1e-9, f64::max);
        let [r, g, b] = sum.map(|c| (c / most) as f32);
        (part, Color::of([r, g, b, 1.0]), most.min(1.0) as f32)
    };
    out.into_iter().map(one).collect()
}

/// A round thing to press on the board, a switch, a knob, or a plug.
fn draw_hand(ui: &mut Ui, area: Area, hand: &Hand, is_near: bool) {
    let is_on = hand.value >= 0.5;
    let edge = if is_near { theme::TEXT } else { theme::CONTROL };
    let back = theme::PANEL.fade(0.92);
    let [x, y] = [area.x + area.w / 2.0, area.y + area.h / 2.0];
    let r = area.w / 2.0;
    let disc = |r: f32| Area::new(x - r, y - r, 2.0 * r, 2.0 * r);
    match hand.touch {
        Touch::Button => {
            ui.frame(area, r, back, edge);
            let (r, color) = if is_on { (0.78, theme::TEXT) } else { (0.62, theme::CONTROL) };
            ui.fill(disc(area.w / 2.0 * r), area.w / 2.0 * r, color);
        }
        Touch::Switch | Touch::Choice => {
            let half = area.w * 0.29;
            let pill = Area::new(area.x, y - half, area.w, 2.0 * half);
            let is_lit = is_on && hand.touch == Touch::Switch;
            let (back, own) = if is_lit { (theme::TEXT, theme::INK) } else { (back, theme::TEXT) };
            ui.frame(pill, half, back, if is_lit { theme::TEXT } else { edge });
            let r = half * 0.68;
            let to = if is_on { area.right() - half } else { area.x + half };
            ui.fill(Area::new(to - r, y - r, 2.0 * r, 2.0 * r), r, own);
        }
        Touch::Knob => {
            ui.frame(area, r, back, edge);
            // From half past seven to half past four.
            let turn = (hand.value as f32 * 270.0 - 135.0).to_radians();
            let (sin, cos) = turn.sin_cos();
            let at = |k: f32| [x + sin * r * k, y - cos * r * k];
            ui.line(at(0.15), at(0.72), (r * 0.18).max(1.5), theme::TEXT);
        }
        Touch::Plug => {
            let (back, ink) = if is_on { (theme::TEXT, theme::INK) } else { (back, theme::QUIET) };
            ui.frame(area, r, back, edge);
            ui.icon(area, Icon::Plug, area.w * 0.68, ink);
        }
    }
}

/// What a hand would do there.
fn says(doc: &Document, hand: &Hand) -> String {
    let name = name_of(doc, hand);
    let is_on = hand.value >= 0.5;
    match hand.touch {
        Touch::Button => format!("Press {name}"),
        Touch::Switch if is_on => format!("Open {name}"),
        Touch::Switch => format!("Close {name}"),
        Touch::Choice => format!("Switch {name}"),
        Touch::Knob => format!("Turn {name}: {:.0} %", hand.value * 100.0),
        Touch::Plug if is_on => format!("Pull out {name}"),
        Touch::Plug => format!("Plug in {name}"),
    }
}

/// Words at a place on the board.
fn tag(ui: &mut Ui, at: [f32; 2], name: &str, value: &str) {
    let strong = text(theme::SMALL, theme::TEXT).medium();
    let quiet = text(theme::SMALL, theme::QUIET);
    let first = if name.is_empty() { 0.0 } else { ui.width(name, quiet).min(150.0) + 6.0 };
    let w = first + ui.width(value, strong) + 13.0;
    let label = Area::new(at[0], at[1], w, 20.0);
    ui.fill(label, theme::SMALL_RADIUS, theme::PANEL);
    let mut inner = label.inset(6.0, 0.0);
    ui.text(inner.cut_left(first), Side::Left, name, quiet);
    ui.text(Area { w: inner.w + 1.0, ..inner }, Side::Left, value, strong);
}

fn parts_of(board: &Board) -> impl Iterator<Item = (&str, usize)> {
    board.footprints.iter().map(|f| (f.reference(), f.pads.len()))
}

impl App {
    /// A changed board is plugged in again only when that is possible. Until then nothing is said
    /// of it if it has other parts than the one that ran.
    fn drop_old_live(&mut self) {
        let Some(doc) = &self.doc else { return };
        let live = &mut self.live;
        let is_same = std::ptr::eq(live.seen.as_ptr(), Arc::as_ptr(&doc.board));
        if !is_same && !parts_of(&doc.board).eq(live.parts.iter().map(|(n, p)| (n.as_str(), *p))) {
            live.shown = Shown::default();
            (live.grab, live.pressed, live.knob) = (None, None, None);
            live.shone.clear();
        }
    }

    pub(crate) fn plug_in_or_not(&mut self) {
        let was_whole = self.sees_all();
        self.live.open = !self.live.open;
        if self.live.open {
            self.checks.open = false;
            if self.power.open {
                self.power_up_or_not();
            }
            self.wanted.open = false;
            if self.analyzer.open {
                self.analyzer_or_not();
            }
            self.drop_tool();
            self.select(Vec::new());
        } else {
            self.pull_out();
        }
        if was_whole && !self.sees_all() {
            self.run(Command::Fit);
        }
    }

    /// Ends the simulation. What was set by hand is kept.
    fn pull_out(&mut self) {
        let live = &mut self.live;
        (live.table, live.seen, live.shown) = (None, Weak::new(), Shown::default());
        (live.grab, live.pressed, live.knob) = (None, None, None);
        live.shone.clear();
    }

    /// Whether the board that is seen runs.
    pub(crate) fn shows_live(&self) -> bool {
        self.live.open && !self.is_at_start() && self.doc.is_some() && !self.on_schematic()
    }

    /// Lets go of another board.
    pub(crate) fn forget_live(&mut self) {
        let path = self.doc.as_ref().map(|d| d.path.with_extension("")).unwrap_or_default();
        let old = std::mem::take(&mut self.live);
        let new = Live { open: old.open, project: path, ..Live::default() };
        self.live = if old.project == new.project {
            let Live { pace, before, probes, hands, pins, felt, programs, .. } = old;
            Live { pace, before, probes, hands, pins, felt, programs, ..new }
        } else {
            new
        };
    }

    /// Plugs the board in, again after each change, and takes what is new.
    pub(crate) fn look_at_live(&mut self) {
        if !self.shows_live() {
            if self.live.table.is_some() {
                self.pull_out();
            }
            return;
        }
        if let Some(table) = &self.live.table {
            let has_stopped = table.has_stopped();
            if let Some(shown) = table.take() {
                self.live.take(shown);
            } else if has_stopped && self.live.shown.trouble.is_none() {
                let words = "the simulation stopped because of a fault in this program";
                self.live.shown.trouble = Some(words.to_owned());
            }
        }
        self.drop_old_live();
        let Some(doc) = &self.doc else { return };
        let is_same = std::ptr::eq(self.live.seen.as_ptr(), Arc::as_ptr(&doc.board));
        if is_same || self.moving.is_some() || self.copper_is_coming() || self.auto.is_busy() {
            return;
        }
        let design: Option<Design> =
            self.halves().find_map(|d| Some(d.pages.as_ref()?.design.clone()));
        let live = &mut self.live;
        live.seen = Arc::downgrade(&doc.board);
        live.parts = parts_of(&doc.board).map(|(name, pads)| (name.to_owned(), pads)).collect();
        live.shown = Shown::default();
        (live.grab, live.pressed) = (None, None);
        live.shone.clear();
        // Nets may have other numbers now, or be gone.
        live.probes.retain_mut(|p| {
            let net = doc.net_named(&p.name);
            p.net = net.unwrap_or(NetId::NONE);
            net.is_some()
        });
        let start = Start {
            board: doc.board.clone(),
            design,
            settings: self.power.settings(doc),
            pace: live.pace,
            probes: live.probes.iter().map(|p| p.net).collect(),
            hands: live.hands.clone(),
            pins: live.pins.clone(),
            felt: live.felt.clone(),
            folder: doc.path.parent().map(|p| p.to_owned()),
            programs: live.programs.clone(),
            wifi: live.wifi.clone(),
        };
        live.table = Some(Table::new(start, &self.compute, self.wake.clone()));
    }

    /// A box on the board as an area of the window, in points.
    pub(crate) fn on_screen(&self, r: Rect) -> Area {
        let k = f64::from(self.ui.scale);
        let at = |p: Pt| self.camera.to_screen([f64::from(p.x), f64::from(p.y)]).map(|v| v / k);
        let ([ax, ay], [bx, by]) = (at(r.min), at(r.max));
        let (x, y) = (ax.min(bx), ay.min(by));
        Area::new(x as f32, y as f32, (ax - bx).abs() as f32, (ay - by).abs() as f32)
    }

    /// Where a hand reaches for something on the side that is seen.
    fn reach(&self, doc: &Document, hand: &Hand) -> Option<Area> {
        let part = hand.part?;
        let footprint = doc.board.footprints.get(part as usize)?;
        if (footprint.side == Layer::B_CU) != self.camera.flipped() {
            return None;
        }
        let body = self.on_screen(doc.body(part));
        let (mut size, mut at) =
            (body.w.min(body.h), [body.x + body.w / 2.0, body.y + body.h / 2.0]);
        if let Some(place) = hand.place {
            // One of a row is between its two pads.
            let is_own = |n: usize| move |p: &ecad_board::Pad| p.number == n.to_string();
            let numbered = footprint.pads.iter().filter(|p| p.number.parse::<u32>().is_ok());
            let count = numbered.count();
            let find = |n: usize| {
                let pad = footprint.pads.iter().position(is_own(n))?;
                let item = doc.pad_item(part, pad as u32)?;
                let r = self.on_screen(doc.bounds_of(&[Target::Item(item)]));
                Some([r.x + r.w / 2.0, r.y + r.h / 2.0])
            };
            let place = place as usize;
            let (a, b) = (find(place)?, find((count + 1).checked_sub(place)?)?);
            at = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            size = body.w.max(body.h) / (count as f32 / 2.0);
        }
        let size = (size * 0.8).min(LARGEST);
        let area = Area::new(at[0] - size / 2.0, at[1] - size / 2.0, size, size);
        (size >= SMALLEST).then_some(area)
    }

    /// Draws what shines, what can be pressed and what is probed, and takes what hands do there.
    pub(crate) fn draw_live(&mut self, window: Area) {
        self.live.holds = None;
        self.live.knob = None;
        if !self.shows_live() || self.in_space() {
            return;
        }
        self.drop_old_live();
        let mut live = std::mem::take(&mut self.live);
        let design = self.rooms(window).design;
        let is_free = !self.in_window();
        let Some(doc) = self.doc.take() else { return };
        for (part, color, bright) in glows(&live.shown.lights) {
            let Some(footprint) = doc.board.footprints.get(part as usize) else { continue };
            if (footprint.side == Layer::B_CU) != self.camera.flipped() {
                continue;
            }
            let body = self.on_screen(doc.body(part));
            let [x, y] = [body.x + body.w / 2.0, body.y + body.h / 2.0];
            let disc = |r: f32| Area::new(x - r, y - r, 2.0 * r, 2.0 * r);
            let own = (body.w.min(body.h) / 2.0).clamp(2.5, 60.0);
            let far = (own * 2.2).max(9.0) * (0.6 + 0.4 * bright);
            self.ui.shadow(disc(far), far, far * 1.3, color.fade(0.34 * bright));
            self.ui.shadow(disc(own), own, own * 0.6, color.fade(0.25 + 0.75 * bright));
            let white = Color::of([1.0, 1.0, 1.0, 1.0]);
            let core = own * 0.55;
            self.ui.shadow(disc(core), core, core * 0.5, color.mix(white, 0.75).fade(bright));
        }

        self.draw_screens(&doc, &live.shown.screens, design);
        self.draw_motors(&doc, &live, design);
        let pointer = self.ui.input.pointer.filter(|p| design.has(*p) && is_free);
        let mut near = self.draw_marks(&doc, &live.shown.marks, design, pointer);
        for (i, hand) in live.shown.hands.clone().iter().enumerate() {
            let Some(area) = self.reach(&doc, hand) else { continue };
            let r = self.ui.clipped(design, |ui| {
                let r = if is_free { ui.feel(id(("hand", i)), area) } else { Default::default() };
                draw_hand(ui, area, hand, r.hovered || r.held);
                r
            });
            if r.hovered || r.held {
                near = Some((area, says(&doc, hand)));
            }
            match hand.touch {
                Touch::Button => live.hold(&doc, i, r.held, r.clicked),
                Touch::Knob => {
                    if r.hovered {
                        live.knob = Some(i);
                    }
                    live.turn(&doc, i, r.held, self.ui.input.pointer);
                }
                _ if r.clicked => live.set(&doc, i, 1.0 - hand.value.round()),
                _ => {}
            }
        }

        let k = f64::from(self.ui.scale);
        for probe in &live.probes {
            let Some(at) = probe.at else { continue };
            let at = self.camera.to_screen([f64::from(at.x), f64::from(at.y)]);
            let [x, y] = at.map(|v| (v / k) as f32);
            let value = live.shown.volts(probe.net).map_or("–".to_owned(), volts);
            self.ui.clipped(design, |ui| {
                for (r, color) in [(6.0, theme::GROUND), (4.5, theme::TEXT), (2.0, theme::GROUND)] {
                    ui.fill(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, color);
                }
                tag(ui, [x + 9.0, y - 10.0], short(&probe.name), &value);
            });
        }

        if let Some((area, words)) = near {
            tag(&mut self.ui, [area.right() + 6.0, area.y + area.h / 2.0 - 10.0], "", &words);
        } else if let (Some([x, y]), None) = (pointer, self.drag)
            && let Some(net) = self.pointer.and_then(|p| self.net_at(&doc, p))
            && live.probes.iter().all(|p| p.net != net || p.at.is_none())
            && let Some(value) = live.shown.volts(net)
        {
            tag(&mut self.ui, [x + 14.0, y + 12.0], short(doc.net_name(net)), &volts(value));
        }
        (self.doc, self.live) = (Some(doc), live);
    }

    fn net_at(&self, doc: &Document, p: [f64; 2]) -> Option<NetId> {
        let reach = crate::app::REACH * f64::from(self.ui.scale) / self.camera.scale();
        let found = doc.pick(self.board_point(p), reach, self.camera.flipped());
        found.into_iter().map(|t| doc.net_of(t)).find(|n| *n != NetId::NONE)
    }

    /// A click on copper puts a probe there, or takes it away.
    pub(crate) fn click_live(&mut self, p: [f64; 2]) {
        let Some(doc) = self.doc.take() else { return };
        if let Some(net) = self.net_at(&doc, p).filter(|n| self.live.shown.volts(*n).is_some()) {
            let [x, y] = self.camera.to_board(p);
            self.live.probe(&doc, net, Some(pt(x as i32, y as i32)));
        }
        self.doc = Some(doc);
    }

    /// Turns the knob under the pointer. Tells whether there is one.
    pub(crate) fn turn_knob(&mut self, notches: f64) -> bool {
        self.drop_old_live();
        let (Some(hand), Some(doc)) = (self.live.knob, &self.doc) else { return false };
        if !self.shows_live() || self.in_space() {
            return false;
        }
        let value = self.live.shown.hands.get(hand).map_or(0.0, |h| h.value);
        self.live.set(doc, hand, value + notches * NOTCH);
        true
    }
}

impl Live {
    /// A button on the board or in the list, while the pointer or the keyboard is at it.
    fn hold(&mut self, doc: &Document, hand: usize, is_held: bool, was_clicked: bool) {
        if is_held {
            self.holds = Some(hand);
        }
        if was_clicked && self.pressed != Some(hand) {
            // By the keyboard, or so fast that it was never seen held.
            self.set(doc, hand, 1.0);
            self.set(doc, hand, 0.0);
            self.holds = None;
        }
    }

    /// Lets go of a button that is no longer held, and presses one that is.
    fn press(&mut self, doc: &Document) {
        if self.holds == self.pressed {
            return;
        }
        if let Some(old) = std::mem::replace(&mut self.pressed, self.holds) {
            self.set(doc, old, 0.0);
        }
        if let Some(new) = self.pressed {
            self.set(doc, new, 1.0);
        }
    }

    fn turn(&mut self, doc: &Document, hand: usize, is_held: bool, pointer: Option<[f32; 2]>) {
        let grab = self.grab.filter(|g| g.hand == hand);
        let (true, Some(p)) = (is_held, pointer) else {
            if grab.is_some() {
                self.grab = None;
            }
            return;
        };
        let value = self.shown.hands[hand].value;
        let Some(grab) = grab else {
            self.grab = Some(Grab { hand, value, from: p });
            return;
        };
        // To the right and up is more, as on every screen.
        let way = (p[0] - grab.from[0]) + (grab.from[1] - p[1]);
        let new = (grab.value + f64::from(way / TURN)).clamp(0.0, 1.0);
        if (new - value).abs() > 1e-4 {
            self.set(doc, hand, new);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lights_of_one_part_mix() {
        let shine = |part, colour, amps| Shine { part, colour, amps };
        let red = [255, 0, 0];
        let green = [0, 255, 0];
        let all = [shine(3, red, 0.01), shine(3, green, 0.01), shine(5, red, 1e-7)];
        let glows = glows(&all);
        assert_eq!(glows.len(), 1);
        assert_eq!((glows[0].0, glows[0].1.rgba(), glows[0].2), (3, [1.0, 1.0, 0.0, 1.0], 1.0));
        // A tenth of the current looks more than a third as bright.
        assert!((brightness(1e-3) - 0.398).abs() < 0.01);
    }

    #[test]
    fn voltages_keep_their_width() {
        for (v, words) in [(3.3, "3.30 V"), (0.0, "0 V"), (-12.0, "-12.00 V"), (0.05, "50 mV")] {
            assert_eq!(volts(v), words);
        }
    }
}
