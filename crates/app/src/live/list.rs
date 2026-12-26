//! The list beside a running board: how fast it runs, all that can be pressed or turned, what the
//! probes saw, pins of chips without a program, and lights.

use super::scope::{SPAN, Seen};
use super::{Live, brightness, glows, name_of, pin_name, volts};
use crate::app::App;
use crate::document::Document;
use crate::icons::Icon;
use crate::plot::{self, Plot, seconds};
use crate::theme;
use crate::ui::{Area, Side, Ui, id, text};
use ecad_bench::{Drive, Hand, Told, Touch, amps, three};
use ecad_board::NetId;

/// Between lines of a note, and around it.
pub(super) const STEP: f32 = 19.0;
pub(super) const GAP: f32 = 7.0;
/// Rows of each list, as long as nobody asks for more.
const FEW: usize = 6;
/// What stands at the right of a row.
const RIGHT: f32 = 124.0;
/// How fast time goes.
const PACES: [(f64, &str); 5] =
    [(0.0, "Stop"), (1e-3, "1:1000"), (1e-2, "1:100"), (1e-1, "1:10"), (1.0, "1:1")];
/// How often a pin blinks, in hertz.
const BLINKS: [(f64, &str); 4] =
    [(1.0, "1 Hz"), (10.0, "10 Hz"), (100.0, "100 Hz"), (1e3, "1 kHz")];
/// Below this speed it is told, as a part of what is wanted.
const SLOW: f64 = 0.8;
/// The least that a screen shows from bottom to top, in volts.
const LEAST: f64 = 0.1;
/// Room above and below a trace.
const SPARE: f64 = 0.08;

/// Parts of the list that can be opened.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum List {
    Hands,
    Pins,
    Lights,
}

pub(super) fn hertz(hertz: f64) -> String {
    match hertz {
        h if h >= 0.9995e6 => format!("{} MHz", three(h * 1e-6)),
        h if h >= 0.9995e3 => format!("{} kHz", three(h * 1e-3)),
        h => format!("{} Hz", three(h)),
    }
}

fn per_cent(part: f64) -> String {
    format!("{:.0} %", part * 100.0)
}

/// The head of a part of the list.
pub(super) fn head(ui: &mut Ui, at: Area, y: &mut f32, words: &str) {
    *y += GAP;
    let row = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
    *y += theme::ROW;
    ui.text(row, Side::Left, words, text(theme::SMALL, theme::QUIET).medium());
}

pub(super) fn note(ui: &mut Ui, at: Area, y: &mut f32, words: &str) {
    let place = Area::new(at.x + 14.0, *y, at.w - 28.0, 1e4);
    *y += ui.paragraph(place, words, STEP, text(theme::SMALL, theme::QUIET)) + GAP;
}

/// Buttons side by side, one of them lit. Gives the one that was clicked.
fn choice(
    ui: &mut Ui,
    area: Area,
    name: &str,
    words: &[&str],
    lit: Option<usize>,
) -> Option<usize> {
    let mut row = area;
    let w = area.w / words.len() as f32;
    let mut out = None;
    ui.frame(area, theme::SMALL_RADIUS, theme::FIELD, theme::CONTROL);
    for (i, words) in words.iter().enumerate() {
        let place = row.cut_left(w).inset(2.0, 2.0);
        if ui.button(&format!("{name} {i}"), place, words, lit == Some(i)) {
            out = Some(i);
        }
    }
    out
}

impl App {
    pub(crate) fn show_live(&mut self, area: Area) {
        if area.w > 0.0 && self.shows_live() {
            self.dock(area);
            let mut live = std::mem::take(&mut self.live);
            if let Some(doc) = &self.doc {
                live.show(&mut self.ui, doc, area);
            }
            self.live = live;
            self.ask_for_program();
        }
        if let Some(doc) = &self.doc {
            self.live.press(doc);
        }
    }
}

impl Live {
    /// How many of a list are shown.
    fn few(&self, list: List, all: usize) -> usize {
        if all <= FEW + 1 || self.whole.contains(&list) { all } else { FEW }
    }

    fn rest(&mut self, ui: &mut Ui, at: Area, y: &mut f32, list: List, all: usize) {
        let few = self.few(list, all);
        if few == all {
            return;
        }
        let row = Area::new(at.x, *y, at.w, theme::ROW);
        *y += theme::ROW;
        let r = ui.sense(id(("more live", list as u8)), row);
        if r.hovered {
            ui.fill(row, 0.0, theme::HOVER);
        }
        let words = format!("{} more", all - few);
        ui.text(row.inset(14.0, 0.0), Side::Left, &words, text(theme::SMALL, theme::QUIET));
        if r.clicked {
            self.whole.push(list);
        }
    }

    pub(super) fn mark(&mut self, ui: &Ui, name: String, area: Area) {
        let middle = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        self.places.push((name, middle.map(|v| f64::from(v * ui.scale))));
    }

    fn show(&mut self, ui: &mut Ui, doc: &Document, area: Area) {
        self.places.clear();
        self.hear(ui);
        let mut rest = area;
        let mut top = rest.cut_top(40.0).inset(14.0, 5.0);
        if ui.icon_button("close live", top.cut_right(30.0), Icon::Close, false) {
            self.open = false;
        }
        ui.text(top, Side::Left, "Running board", text(theme::BODY, theme::TEXT).semibold());
        let is_on = !self.shown.volts.is_empty();
        if is_on {
            let clock = format!("{:.*} s", if self.pace < 0.05 { 5 } else { 1 }, self.shown.time);
            ui.text(top, Side::Right, &clock, text(theme::SMALL, theme::QUIET));
        }
        ui.scrolled("live", rest, |ui, at| {
            let mut y = at.y;
            if let Some(trouble) = &self.shown.trouble {
                let mut letters = trouble.chars();
                let first = letters.next().into_iter().flat_map(char::to_uppercase);
                let words = format!("{}{}.", first.collect::<String>(), letters.as_str());
                note(ui, at, &mut y, &words);
            }
            if !is_on {
                if self.shown.trouble.is_none() {
                    note(ui, at, &mut y, "Plugging the board in. Large boards take some seconds.");
                }
                return y - at.y;
            }
            self.pace(ui, at, &mut y);
            self.hands(ui, doc, at, &mut y);
            self.workers(ui, doc, at, &mut y);
            self.scopes(ui, doc, at, &mut y);
            self.pins(ui, doc, at, &mut y);
            self.lights(ui, doc, at, &mut y);
            self.left_out(ui, doc, at, &mut y);
            y - at.y
        });
    }

    fn pace(&mut self, ui: &mut Ui, at: Area, y: &mut f32) {
        let row = Area::new(at.x, *y, at.w, theme::BUTTON).inset(14.0, 0.0);
        *y += theme::BUTTON;
        let lit = PACES.iter().position(|p| p.0 == self.pace);
        let words = PACES.map(|p| p.1);
        let w = row.w / PACES.len() as f32;
        for (i, words) in words.iter().enumerate() {
            self.mark(ui, (*words).to_owned(), Area { x: row.x + w * i as f32, w, ..row });
        }
        if let Some(i) = choice(ui, row, "pace", &words, lit) {
            // Stopped and pressed again, it goes on as before.
            let is_stop = PACES[i].0 == 0.0 && self.pace == 0.0;
            self.go(if is_stop { self.before } else { PACES[i].0 });
        }
        if self.pace > 0.0 && self.shown.speed < SLOW {
            *y += GAP;
            let words = format!(
                "So much happens here that it only gets to {} of this speed.",
                per_cent(self.shown.speed.max(0.01))
            );
            note(ui, at, y, &words);
        }
    }

    fn hands(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        let hands = self.shown.hands.clone();
        if hands.is_empty() {
            return;
        }
        head(ui, at, y, "Press, switch, turn");
        for (i, hand) in hands.iter().enumerate().take(self.few(List::Hands, hands.len())) {
            let mut row = Area::new(at.x, *y, at.w, theme::BUTTON + 4.0).inset(14.0, 2.0);
            *y += theme::BUTTON + 4.0;
            let place = row.cut_right(RIGHT);
            row.cut_right(8.0);
            let name = name_of(doc, hand);
            self.mark(ui, format!("press {name}"), place);
            let used = ui.text(row, Side::Left, &name, text(theme::BODY, theme::TEXT));
            row.cut_left(used + 8.0);
            let value = hand.part.map_or("", |p| doc.board.footprints[p as usize].value());
            if row.w > 30.0 && !value.eq_ignore_ascii_case(&name) {
                ui.text(row, Side::Left, value, text(theme::SMALL, theme::QUIET));
            }
            self.hand(ui, doc, place, i, hand);
        }
        self.rest(ui, at, y, List::Hands, hands.len());
    }

    fn hand(&mut self, ui: &mut Ui, doc: &Document, place: Area, i: usize, hand: &Hand) {
        let is_on = hand.value >= 0.5;
        let name = format!("live hand {i}");
        let words = match hand.touch {
            Touch::Button => {
                let r = ui.sense(id(&name), place);
                let lit = if is_on || r.held { 1.0 } else { r.hovered as u8 as f32 * 0.5 };
                ui.frame(place, theme::SMALL_RADIUS, theme::PRESSED.fade(lit), theme::CONTROL);
                let style = text(theme::BODY, theme::TEXT).medium();
                ui.text(place, Side::Center, "Press", style);
                return self.hold(doc, i, r.held, r.clicked);
            }
            Touch::Knob => {
                let mut bar = place;
                let value = per_cent(hand.value);
                ui.text(bar.cut_right(40.0), Side::Right, &value, text(theme::SMALL, theme::TEXT));
                if let Some(value) = ui.slider(&name, bar, hand.value as f32) {
                    self.set(doc, i, f64::from(value));
                }
                return;
            }
            Touch::Switch => ["Open", "Closed"],
            Touch::Choice => ["1", "2"],
            Touch::Plug => ["Out", "In"],
        };
        if let Some(new) = choice(ui, place, &name, &words, Some(usize::from(is_on))) {
            // A click on what is lit switches as well, as a real one has only one place to press.
            let new = if new == usize::from(is_on) { 1 - new } else { new };
            self.set(doc, i, new as f64);
        }
    }

    fn scopes(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        head(ui, at, y, "Probes");
        if self.probes.is_empty() {
            note(ui, at, y, "Click a track or a pad to see its voltage over time.");
        }
        for probe in self.probes.clone() {
            let mut row = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
            *y += theme::ROW;
            let close = row.cut_right(24.0);
            let name = format!("take off {}", probe.name);
            if ui.icon_button(&name, close.inset(0.0, 1.0), Icon::Close, false) {
                self.probe(doc, probe.net, None);
            }
            let now = self.shown.volts(probe.net).map_or("–".to_owned(), volts);
            let strong = text(theme::BODY, theme::TEXT).semibold();
            ui.text(row.cut_right(78.0), Side::Right, &now, strong);
            ui.text(row, Side::Left, &probe.name, text(theme::BODY, theme::TEXT));
            let place = at.inset(14.0, 0.0);
            let seen = self.shown.probes.iter().find(|p| p.0 == probe.net);
            if let Some((_, seen)) = seen.filter(|s| s.1.trace.len() > 1) {
                scope(ui, place, y, seen);
            }
            self.pins_of(ui, doc, place, y, probe.net);
        }
    }

    /// What a pin does that a program would move, if there is one on this net.
    fn pins_of(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32, net: NetId) {
        for (i, pin) in self.shown.pins.clone().iter().enumerate() {
            let pad = &doc.board.footprints[pin.pad.part as usize].pads[pin.pad.pad as usize];
            if pad.net != net {
                continue;
            }
            let (part, number) = pin_name(doc, pin);
            let label = Area { y: *y, h: STEP, ..at };
            *y += STEP;
            let words = format!("{part} drives it from pin {number}");
            ui.text(label, Side::Left, &words, text(theme::SMALL, theme::QUIET));
            if pin.is_run {
                *y += GAP;
                continue;
            }
            let row = Area { y: *y, h: theme::BUTTON, ..at };
            *y += theme::BUTTON + GAP;
            let words = ["Free", "Low", "High", "Blink"];
            for (n, word) in words.iter().enumerate() {
                let w = row.w / 4.0;
                let place = Area { x: row.x + w * n as f32, w, ..row };
                self.mark(ui, format!("{part}.{number} {word}"), place);
            }
            let (lit, blinks) = match pin.told {
                Told::Is(Drive::Off) => (0, None),
                Told::Is(Drive::Low) => (1, None),
                Told::Is(Drive::High) => (2, None),
                Told::Blinks { hertz, high } => (3, Some((hertz, high))),
            };
            let name = format!("pin {i}");
            if let Some(n) = choice(ui, row, &name, &words, Some(lit)) {
                let blink = Told::Blinks { hertz: BLINKS[0].0, high: 0.5 };
                let told =
                    [Told::Is(Drive::Off), Told::Is(Drive::Low), Told::Is(Drive::High), blink];
                if n != lit {
                    self.tell(doc, i, told[n]);
                }
            }
            let Some((hertz, high)) = blinks else { continue };
            let row = Area { y: *y, h: theme::BUTTON, ..at };
            *y += theme::BUTTON;
            let lit = BLINKS.iter().position(|b| b.0 == hertz);
            if let Some(n) = choice(ui, row, &format!("rate {i}"), &BLINKS.map(|b| b.1), lit) {
                self.tell(doc, i, Told::Blinks { hertz: BLINKS[n].0, high });
            }
            let mut row = Area { y: *y, h: theme::BUTTON, ..at };
            *y += theme::BUTTON + GAP;
            let small = text(theme::SMALL, theme::QUIET);
            ui.text(row.cut_left(36.0), Side::Left, "High", small);
            ui.text(row.cut_right(40.0), Side::Right, &per_cent(high), small);
            if let Some(new) = ui.slider(&format!("high {i}"), row, high as f32) {
                self.tell(doc, i, Told::Blinks { hertz, high: f64::from(new) });
            }
        }
    }

    fn pins(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        let mut pins = self.shown.pins.clone();
        pins.retain(|p| !p.is_run);
        if pins.is_empty() {
            return;
        }
        head(ui, at, y, "Pins that wait for a program");
        for pin in pins.iter().take(self.few(List::Pins, pins.len())) {
            let row = Area::new(at.x, *y, at.w, theme::ROW);
            *y += theme::ROW;
            let (part, number) = pin_name(doc, pin);
            self.mark(ui, format!("pin {part}.{number}"), row);
            let r = ui.sense(id(("live pin", &part, &number)), row);
            if r.hovered {
                ui.fill(row, 0.0, theme::HOVER);
            }
            let mut inner = row.inset(14.0, 0.0);
            let told = match pin.told {
                Told::Is(Drive::Off) => "Free".to_owned(),
                Told::Is(Drive::Low) => "Low".to_owned(),
                Told::Is(Drive::High) => "High".to_owned(),
                Told::Blinks { hertz: h, .. } => hertz(h),
            };
            let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
            ui.text(inner.cut_right(60.0), Side::Right, &told, small);
            let used = ui.text(inner, Side::Left, &format!("{part}.{number}"), body);
            inner.cut_left(used + 8.0);
            let net = doc.board.footprints[pin.pad.part as usize].pads[pin.pad.pad as usize].net;
            ui.text(inner, Side::Left, doc.net_name(net), small);
            // A probe there brings its buttons along.
            if r.clicked && self.probes.iter().all(|p| p.net != net) {
                self.probe(doc, net, None);
            }
        }
        self.rest(ui, at, y, List::Pins, pins.len());
    }

    fn lights(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        // In the order in which they first shone, then the others.
        let mut order: Vec<usize> = self.shone.clone();
        order.extend((0..self.shown.lights.len()).filter(|i| !self.shone.contains(i)));
        let own = |i: &usize| self.shown.lights.get(*i).copied();
        let lights: Vec<_> = order.iter().filter_map(own).collect();
        if lights.is_empty() {
            return;
        }
        head(ui, at, y, "Lights");
        for light in lights.iter().take(self.few(List::Lights, lights.len())) {
            let mut row = Area::new(at.x, *y, at.w, theme::ROW).inset(14.0, 0.0);
            *y += theme::ROW;
            let sign = row.cut_left(20.0);
            let dot = Area::new(sign.x, sign.y + sign.h / 2.0 - 5.0, 10.0, 10.0);
            let bright = brightness(light.amps) as f32;
            ui.frame(dot, 5.0, theme::GROUND, theme::CONTROL);
            if let Some(glow) = glows(&[*light]).first() {
                ui.fill(dot, 5.0, glow.1.fade(0.2 + 0.8 * bright));
            }
            let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
            let words = if bright > 0.0 { amps(light.amps) } else { "Off".to_owned() };
            ui.text(row.cut_right(76.0), Side::Right, &words, small);
            let part = &doc.board.footprints[light.part as usize];
            let used = ui.text(row, Side::Left, part.reference(), body);
            row.cut_left(used + 8.0);
            ui.text(row, Side::Left, part.value(), small);
        }
        self.rest(ui, at, y, List::Lights, lights.len());
    }

    /// Says which chips only take current.
    fn left_out(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        let idle = &self.shown.idle;
        if idle.is_empty() {
            return;
        }
        head(ui, at, y, "Not at work");
        let name = |p: &u32| doc.board.footprints[*p as usize].reference();
        let mut names: Vec<&str> = idle.iter().take(8).map(name).collect();
        let more = format!("{} more", idle.len().saturating_sub(8));
        if idle.len() > 8 {
            names.push(&more);
        }
        let words = format!(
            "{}: they take their current, but what they do isn't simulated yet.",
            names.join(", ")
        );
        note(ui, at, y, &words);
    }
}

/// What a probe saw.
fn scope(ui: &mut Ui, area: Area, y: &mut f32, seen: &Seen) {
    // A few microvolts are nothing to look at.
    let low = seen.least.min(0.0);
    let high = seen.most.max(low + LEAST);
    let spare = SPARE * (high - low);
    let words = match seen.beat {
        Some((rate, high)) => format!("{}, high {}", hertz(rate), per_cent(high)),
        None if seen.most - seen.least < 2e-3 => "Steady".to_owned(),
        None => format!("{} to {}", volts(seen.least), volts(seen.most)),
    };
    let [from, to] = seen.along;
    let ticks = if seen.stands {
        plot::times(seen.along, from)
    } else {
        // Counted back from now.
        let each = plot::step(to - from, SPAN + 0.5);
        let count = ((to - from) / each - 1e-6) as i32;
        let tick = |i: i32| {
            let words = if i == 0 {
                "now".to_owned()
            } else {
                format!("−{}", seconds(f64::from(i) * each))
            };
            (to - f64::from(i) * each, words)
        };
        (0..=count).map(tick).collect()
    };
    let level = |v: f64| (v, volts(v), theme::PANEL_EDGE);
    let mut levels = vec![level(0.0)];
    for v in [seen.least, seen.most] {
        if v.abs() > 0.02 * (high - low) {
            levels.insert(0, level(v));
        }
    }
    let plot = Plot {
        words: &words,
        trace: seen.trace.clone(),
        along: seen.along,
        up: [low - spare, high + spare],
        ticks,
        levels,
        limit: None,
        dot: None,
    };
    let (start, stands) = (if seen.stands { from } else { to }, seen.stands);
    plot.show(ui, area, y, |t, v| {
        let when = seconds((t - start).abs());
        if stands { format!("{} at {when}", volts(v)) } else { format!("{}, {when} ago", volts(v)) }
    });
}
