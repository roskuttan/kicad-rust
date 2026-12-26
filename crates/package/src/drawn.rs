//! Symbols that show what is inside: transistors, diodes, triacs. Everybody reads these faster than a
//! box with names.

use crate::pins::{Kind, Pin};
use std::fmt::Write;

/// What is drawn instead of a box.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Inside {
    /// With the diode that each of them has inside.
    Mosfet {
        is_p: bool,
    },
    Bipolar {
        is_pnp: bool,
    },
    Igbt {
        has_diode: bool,
    },
    Diode,
    Zener,
    Schottky,
    Thyristor,
    Triac,
}

/// The pins of each part in a package, in the order of its places.
pub(crate) struct Units<'p> {
    pub own: Vec<Vec<Vec<&'p Pin>>>,
    /// Those that all parts have in common.
    pub shared: Vec<Vec<&'p Pin>>,
    /// Two diodes with one lead in common, and whether that is their anode.
    pair: Option<bool>,
}

type Point = (f64, f64);

/// A pin and where it stands: its connection, its place, its angle.
type Place = (&'static str, Point, u32);

const UPRIGHT: f64 = 5.08;
const LEAD: f64 = 2.54;

impl Inside {
    /// Reads it from a title or a description: `N-channel MOSFET`, `Silicon PNP transistor`.
    /// `None` if it says nothing of the kind, or more than one symbol can show.
    pub fn of_words(text: &str) -> Option<Inside> {
        let text = text.to_lowercase().replace(['-', '\u{2010}', '\u{2011}', '\u{2013}'], " ");
        let has = |all: &[&str]| all.iter().any(|w| text.contains(w));
        let words: Vec<&str> =
            text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let is_word = |all: &[&str]| words.iter().any(|w| all.contains(w));
        // Which of two kinds it is. Both or none of them is no answer.
        let one_of = |a: bool, b: bool| (a != b).then_some(b);
        if is_word(&["igbt", "igbts"]) || has(&["insulated gate bipolar"]) {
            return Some(Inside::Igbt { has_diode: is_word(&["diode"]) });
        }
        if has(&["mosfet", "mos fet", "field effect", "power mos"]) || is_word(&["nmos", "pmos"]) {
            // Without the gate of a MOSFET it is another symbol.
            let is_other = has(&["junction", "depletion", "gan ", "hemt"]) || is_word(&["jfet"]);
            let n = has(&["n channel", "n ch ", "nch"]) || is_word(&["nmos"]);
            let p = has(&["p channel", "p ch ", "pch"]) || is_word(&["pmos"]);
            // `N and P-channel`, `N/P-channel`: a pair with one of each.
            let is_pair = words.windows(3).any(|w| {
                matches!(w, ["n", "and", "p"] | ["p", "and", "n"])
                    || matches!(w, ["n", "p", _] | ["p", "n", _])
            });
            let is_other = is_other || is_pair || is_word(&["complementary"]);
            return one_of(n, p).filter(|_| !is_other).map(|is_p| Inside::Mosfet { is_p });
        }
        let (npn, pnp) = (is_word(&["npn"]), is_word(&["pnp"]));
        if npn || pnp {
            let is_other = has(&["darlington", "resistor", "digital transistor", "photo"]);
            return one_of(npn, pnp).filter(|_| !is_other).map(|is_pnp| Inside::Bipolar { is_pnp });
        }
        if is_word(&["triac", "triacs"]) {
            return Some(Inside::Triac);
        }
        if is_word(&["thyristor", "thyristors", "scr"]) {
            return Some(Inside::Thyristor);
        }
        let is_other = has(&["bridge", "photo", "light", "laser", "variable cap", "varactor"])
            || is_word(&["tvs", "led", "esd", "pin", "tunnel", "transistor", "module"]);
        if is_other || !is_word(&["diode", "diodes", "rectifier", "zener", "schottky"]) {
            return None;
        }
        Some(match () {
            _ if is_word(&["zener"]) => Inside::Zener,
            _ if is_word(&["schottky"]) => Inside::Schottky,
            _ => Inside::Diode,
        })
    }

    /// What references start with.
    pub fn reference(self) -> &'static str {
        match self {
            Inside::Diode | Inside::Zener | Inside::Schottky => "D",
            _ => "Q",
        }
    }

    /// In words that `of_words` and the simulation read.
    pub fn about(self) -> &'static str {
        match self {
            Inside::Mosfet { is_p: false } => "N-channel MOSFET",
            Inside::Mosfet { is_p: true } => "P-channel MOSFET",
            Inside::Bipolar { is_pnp: false } => "NPN transistor",
            Inside::Bipolar { is_pnp: true } => "PNP transistor",
            Inside::Igbt { has_diode: false } => "IGBT",
            Inside::Igbt { has_diode: true } => "IGBT with diode",
            Inside::Diode => "Diode",
            Inside::Zener => "Zener diode",
            Inside::Schottky => "Schottky diode",
            Inside::Thyristor => "Thyristor",
            Inside::Triac => "Triac",
        }
    }

    /// What its pins are called.
    pub fn names(self) -> Vec<&'static str> {
        self.places().iter().map(|p| p.0).collect()
    }

    /// Whether the names of the pins say how it is connected.
    pub fn fits(self, pins: &[Pin]) -> bool {
        self.units(&pins.iter().collect::<Vec<_>>()).is_some()
    }

    fn places(self) -> &'static [Place] {
        const TOP: Point = (LEAD, UPRIGHT);
        const LOW: Point = (LEAD, -UPRIGHT);
        const LEFT: Point = (-UPRIGHT, 0.0);
        match self {
            Inside::Mosfet { .. } => &[("G", LEFT, 0), ("D", TOP, 270), ("S", LOW, 90)],
            Inside::Bipolar { .. } => &[("B", LEFT, 0), ("C", TOP, 270), ("E", LOW, 90)],
            Inside::Igbt { .. } => &[("G", LEFT, 0), ("C", TOP, 270), ("E", LOW, 90)],
            Inside::Diode | Inside::Zener | Inside::Schottky => {
                &[("K", (-3.81, 0.0), 0), ("A", (3.81, 0.0), 180)]
            }
            Inside::Thyristor => &[
                ("G", (-UPRIGHT, -LEAD), 0),
                ("A", (0.0, UPRIGHT), 270),
                ("K", (0.0, -UPRIGHT), 90),
            ],
            Inside::Triac => &[
                ("G", (-UPRIGHT, -LEAD), 0),
                ("T2", (0.0, UPRIGHT), 270),
                ("T1", (0.0, -UPRIGHT), 90),
            ],
        }
    }

    /// The connection of a pin, and which of several equal parts in one package it is of: `G` and 2
    /// for `G2`.
    fn role(self, name: &str) -> Option<(usize, usize)> {
        let name = name.trim().to_uppercase();
        let find = |n: &str| self.places().iter().position(|p| p.0 == n);
        if let Some(i) = find(&name) {
            return Some((i, 0));
        }
        let start = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let number = name[start.len()..].parse::<usize>().ok().filter(|n| (1..=8).contains(n))?;
        Some((find(start)?, number))
    }

    /// The pins of each part in the package, in the order of its places. `None` if the names of the
    /// pins say something else than this shape, so that a box is the honest picture.
    pub(crate) fn units<'p>(self, pins: &[&'p Pin]) -> Option<Units<'p>> {
        if let Some(pair) = self.pair(pins) {
            return Some(pair);
        }
        let mut units: Vec<(usize, Vec<Vec<&Pin>>)> = Vec::new();
        for pin in pins.iter().filter(|p| p.kind != Kind::NoConnect) {
            let (place, unit) = self.role(&pin.name)?;
            let at = units.iter().position(|u| u.0 == unit).unwrap_or_else(|| {
                units.push((unit, vec![Vec::new(); self.places().len()]));
                units.len() - 1
            });
            units[at].1[place].push(pin);
        }
        units.sort_by_key(|u| u.0);
        // `S` beside `G1` and `G2` belongs to both.
        let shared =
            if units.len() > 1 && units[0].0 == 0 { units.remove(0).1 } else { Vec::new() };
        let has = |u: &[Vec<&Pin>], i: usize| !u[i].is_empty();
        // With two gates and all else in common it is one transistor of another kind.
        let own =
            (0..self.places().len()).filter(|i| shared.is_empty() || !has(&shared, *i)).count();
        let is_whole = !units.is_empty()
            && own > 1
            && units.iter().all(|u| {
                (0..self.places().len())
                    .all(|i| has(&u.1, i) != (!shared.is_empty() && has(&shared, i)))
            });
        let own = units.into_iter().map(|u| u.1).collect();
        is_whole.then_some(Units { own, shared, pair: None })
    }

    /// Two diodes that share a pin: `A1`, `A2` and `K`, or `K1`, `K2` and `A`.
    fn pair<'p>(self, pins: &[&'p Pin]) -> Option<Units<'p>> {
        if !matches!(self, Inside::Diode | Inside::Zener | Inside::Schottky) {
            return None;
        }
        let named = |n: &str| -> Vec<&'p Pin> {
            pins.iter().copied().filter(|p| p.name.eq_ignore_ascii_case(n)).collect()
        };
        [["A1", "A2", "K"], ["K1", "K2", "A"]].into_iter().find_map(|names| {
            let own = names.map(named).to_vec();
            let used: usize = own.iter().map(Vec::len).sum();
            let free = pins.iter().filter(|p| p.kind != Kind::NoConnect).count();
            let is_whole = own.iter().all(|p| !p.is_empty()) && used == free;
            let pair = Some(names[2] == "A");
            is_whole.then(|| Units { own: vec![own], shared: Vec::new(), pair })
        })
    }

    /// Where reference and value stand, and how their text runs.
    pub(crate) fn texts(self, units: &Units) -> [(Point, &'static str); 2] {
        match self {
            _ if units.pair.is_some() => [((0.0, 2.54), "center"), ((1.27, -2.54), "left")],
            Inside::Diode | Inside::Zener | Inside::Schottky => {
                [((0.0, 2.54), "center"), ((0.0, -2.54), "center")]
            }
            Inside::Thyristor | Inside::Triac => [((3.81, 1.27), "left"), ((3.81, -1.27), "left")],
            _ => [((5.08, 1.27), "left"), ((5.08, -1.27), "left")],
        }
    }

    /// One of the units.
    pub(crate) fn write(self, out: &mut String, units: &Units, at: usize, unused: &[&Pin]) {
        match units.pair {
            Some(is_up) => {
                self.pair_lines(out, is_up);
                let places: [Place; 3] = [
                    ("", (-UPRIGHT, 0.0), 0),
                    ("", (UPRIGHT, 0.0), 180),
                    ("", (0.0, -UPRIGHT), 90),
                ];
                place_pins(out, &places, &units.own[at]);
            }
            None => {
                self.lines(out);
                place_pins(out, self.places(), &units.own[at]);
            }
        }
        for (i, pin) in unused.iter().enumerate() {
            pin_line(out, pin, (-2.54, -2.54 * i as f64), 0, true);
        }
    }

    /// The pins that all units have.
    pub(crate) fn write_shared(self, out: &mut String, units: &Units) {
        place_pins(out, self.places(), &units.shared);
    }

    /// Two diodes side by side with a common lead below, both away from it or both to it.
    fn pair_lines(self, out: &mut String, is_up: bool) {
        polyline(out, &[(-2.54, 0.0), (2.54, 0.0)], THIN, "none");
        polyline(out, &[(0.0, 0.0), (0.0, -2.54)], THIN, "none");
        circle_of(out, (0.0, 0.0), 0.254, "outline");
        for side in [-1.0, 1.0] {
            // From the lead outside to the middle.
            let (bar, wide) = if is_up { (2.286, 0.762) } else { (0.762, 2.286) };
            let bend = if is_up { 0.381 } else { -0.381 };
            let line: Vec<Point> = match self {
                Inside::Zener => vec![(bar - bend, 0.889), (bar, 0.889), (bar, -0.889)],
                Inside::Schottky => vec![
                    (bar - bend, 0.635),
                    (bar - bend, 0.889),
                    (bar, 0.889),
                    (bar, -0.889),
                    (bar + bend, -0.889),
                    (bar + bend, -0.635),
                ],
                _ => vec![(bar, 0.889), (bar, -0.889)],
            };
            let line: Vec<Point> = line.into_iter().map(|(x, y)| (side * x, y)).collect();
            polyline(out, &line, THICK, "none");
            let (tip, end) = ((side * bar, 0.0), side * wide);
            polyline(out, &[(end, 0.889), (end, -0.889), tip, (end, 0.889)], THICK, "none");
        }
    }

    fn lines(self, out: &mut String) {
        let mut line = |points: &[Point], width: f64| polyline(out, points, width, "none");
        match self {
            Inside::Mosfet { .. } | Inside::Igbt { .. } => {
                line(&[(-2.54, 0.0), (-0.635, 0.0)], THIN);
                line(&[(-0.635, 1.905), (-0.635, -1.905)], THICK);
            }
            Inside::Bipolar { .. } => line(&[(-2.54, 0.0), (0.0, 0.0)], THIN),
            _ => {}
        }
        match self {
            Inside::Mosfet { is_p } => {
                for (a, b) in [(2.286, 1.27), (0.508, -0.508), (-1.27, -2.286)] {
                    line(&[(0.0, a), (0.0, b)], THICK);
                }
                line(&[(0.0, 1.778), (LEAD, 1.778), (LEAD, 2.54)], THIN);
                line(&[(0.0, 0.0), (LEAD, 0.0), (LEAD, -2.54)], THIN);
                line(&[(0.0, -1.778), (LEAD, -1.778)], THIN);
                let (tip, end) = if is_p { (1.524, 0.508) } else { (0.254, 1.27) };
                filled(out, &[(tip, 0.0), (end, 0.381), (end, -0.381)]);
                side_diode(out, !is_p);
                circle(out, (1.27, 0.0), 3.302);
            }
            Inside::Igbt { has_diode } => {
                line(&[(0.0, 1.905), (0.0, -1.905)], THICK);
                line(&[(0.0, 0.635), (LEAD, 2.54)], THIN);
                line(&[(0.0, -0.635), (LEAD, -2.54)], THIN);
                arrow(out, (0.0, -0.635), (LEAD, -2.54), 0.85);
                if has_diode {
                    side_diode(out, true);
                    let mut line = |p: &[Point]| polyline(out, p, THIN, "none");
                    line(&[(LEAD, 2.54), (LEAD, 1.778)]);
                    line(&[(LEAD, -2.54), (LEAD, -1.778)]);
                }
                circle(out, (1.27, 0.0), 3.302);
            }
            Inside::Bipolar { is_pnp } => {
                line(&[(0.0, 1.905), (0.0, -1.905)], 0.508);
                line(&[(0.0, 0.635), (LEAD, 2.54)], THIN);
                line(&[(0.0, -0.635), (LEAD, -2.54)], THIN);
                let (bar, end) = ((0.0, -0.635), (LEAD, -2.54));
                if is_pnp {
                    arrow(out, end, bar, 0.8)
                } else {
                    arrow(out, bar, end, 0.85)
                }
                circle(out, (1.27, 0.0), 3.048);
            }
            Inside::Diode | Inside::Zener | Inside::Schottky => {
                line(&[(-1.27, 0.0), (1.27, 0.0)], THIN);
                let bar: &[Point] = match self {
                    Inside::Zener => &[(-0.762, 1.27), (-1.27, 1.27), (-1.27, -1.27)],
                    Inside::Schottky => &[
                        (-0.635, 0.889),
                        (-0.635, 1.27),
                        (-1.27, 1.27),
                        (-1.27, -1.27),
                        (-1.905, -1.27),
                        (-1.905, -0.889),
                    ],
                    _ => &[(-1.27, 1.27), (-1.27, -1.27)],
                };
                line(bar, THICK);
                polyline(
                    out,
                    &[(1.27, 1.27), (1.27, -1.27), (-1.27, 0.0), (1.27, 1.27)],
                    THICK,
                    "none",
                );
            }
            Inside::Thyristor => {
                line(&[(0.0, 2.54), (0.0, -2.54)], THIN);
                line(&[(-1.27, -1.27), (1.27, -1.27)], THICK);
                line(&[(-1.27, 1.27), (1.27, 1.27), (0.0, -1.27), (-1.27, 1.27)], THICK);
                line(&[(-2.54, -2.54), (-1.27, -2.54), (0.0, -1.27)], THIN);
            }
            Inside::Triac => {
                line(&[(0.0, 2.54), (0.0, 1.27)], THIN);
                line(&[(0.0, -1.27), (0.0, -2.54)], THIN);
                line(&[(-2.54, 1.27), (2.54, 1.27)], THICK);
                line(&[(-2.54, -1.27), (2.54, -1.27)], THICK);
                line(&[(-2.286, 1.27), (0.0, 1.27), (-1.143, -1.27), (-2.286, 1.27)], THICK);
                line(&[(0.0, -1.27), (2.286, -1.27), (1.143, 1.27), (0.0, -1.27)], THICK);
                line(&[(-2.54, -2.54), (-2.032, -2.54), (-0.762, -1.27)], THIN);
            }
        }
    }
}

const THIN: f64 = 0.0;
const THICK: f64 = 0.254;

fn mm(v: f64) -> String {
    let v = (v * 1000.0).round() / 1000.0;
    format!("{}", if v == 0.0 { 0.0 } else { v })
}

fn polyline(out: &mut String, points: &[Point], width: f64, fill: &str) {
    out.push_str("(polyline (pts");
    for (x, y) in points {
        let _ = write!(out, " (xy {} {})", mm(*x), mm(*y));
    }
    let _ = write!(out, ") (stroke (width {}) (type default)) (fill (type {fill})))", mm(width));
}

fn filled(out: &mut String, corners: &[Point; 3]) {
    let [a, b, c] = *corners;
    polyline(out, &[a, b, c, a], THIN, "outline");
}

fn place_pins(out: &mut String, places: &[Place], pins: &[Vec<&Pin>]) {
    for ((_, at, angle), own) in places.iter().zip(pins) {
        for (i, pin) in own.iter().enumerate() {
            pin_line(out, pin, *at, *angle, i > 0);
        }
    }
}

fn circle(out: &mut String, at: Point, radius: f64) {
    circle_of(out, at, radius, "none");
}

fn circle_of(out: &mut String, at: Point, radius: f64, fill: &str) {
    let (x, y, r) = (mm(at.0), mm(at.1), mm(radius));
    let _ = write!(
        out,
        "(circle (center {x} {y}) (radius {r}) (stroke (width {THICK}) (type default)) (fill (type {fill})))"
    );
}

/// The head of an arrow on the line between two points, with its tip at a part of the way.
fn arrow(out: &mut String, from: Point, to: Point, part: f64) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let all = dx.hypot(dy);
    let (dx, dy) = (dx / all, dy / all);
    let tip = (from.0 + dx * all * part, from.1 + dy * all * part);
    let end = (tip.0 - 1.143 * dx, tip.1 - 1.143 * dy);
    let side = |s: f64| (end.0 - s * dy, end.1 + s * dx);
    filled(out, &[tip, side(0.457), side(-0.457)]);
}

/// The diode beside a transistor, between its upper and its lower connection.
fn side_diode(out: &mut String, is_up: bool) {
    let up = if is_up { 1.0 } else { -1.0 };
    let (x, h) = (3.81, 0.508);
    let mut line = |p: &[Point]| polyline(out, p, THIN, "none");
    line(&[(LEAD, 1.778), (x, 1.778), (x, -1.778), (LEAD, -1.778)]);
    line(&[(x - h, up * 0.381), (x + h, up * 0.381)]);
    filled(out, &[(x, up * 0.381), (x + h, up * -0.508), (x - h, up * -0.508)]);
}

fn pin_line(out: &mut String, pin: &Pin, at: Point, angle: u32, is_hidden: bool) {
    let kind = match &*pin.name {
        _ if pin.kind == Kind::NoConnect => Kind::NoConnect,
        _ if is_hidden => Kind::Passive,
        n if n.starts_with(['G', 'B']) => Kind::Input,
        _ => Kind::Passive,
    };
    let (x, y) = (mm(at.0), mm(at.1));
    let _ = write!(out, "(pin {} line (at {x} {y} {angle}) (length {LEAD})", kind.in_file());
    if is_hidden {
        out.push_str("(hide yes)");
    }
    for (head, text) in [("name", &pin.name), ("number", &pin.number)] {
        let text = crate::symbol::quote(text);
        let _ = write!(out, "({head} {text} (effects (font (size 1.27 1.27))))");
    }
    out.push(')');
}
