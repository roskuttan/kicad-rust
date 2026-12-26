//! Makes the symbol of a part from its pins: a box with supplies at the top, grounds at the bottom,
//! inputs at the left and outputs at the right, and what belongs together side by side.

use crate::drawn::Inside;
use crate::pins::{Kind, Pin, Side};
use crate::{Wrong, wrong};
use ecad_sexpr::{Doc, Style};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

/// The distance of pins, on the grid of schematics.
const STEP: f64 = 2.54;
/// Of a letter, a little more than usual.
const LETTER: f64 = 1.25;
/// With more pins at its sides than this, a symbol is split.
const MOST_AT_SIDES: usize = 100;
const IN_UNIT: usize = 64;

/// A symbol that is to be made.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Symbol {
    /// The name of the part, such as `TPS54331`.
    pub name: String,
    pub pins: Vec<Pin>,
    /// What references start with. `U` if it is empty.
    pub reference: String,
    pub description: String,
    pub keywords: String,
    /// `Library:Name`.
    pub footprint: String,
    pub datasheet: String,
    /// Electrical figures for the simulation, as `ecad_library::Facts` reads them. May be empty.
    pub figures: String,
    /// What it is inside, if that says more than a box. The pins have to be named for it: `G`, `D`
    /// and `S`, or `G1` for the first of several. With other names it stays a box.
    pub inside: Option<Inside>,
}

/// A finished symbol.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MadeSymbol {
    pub name: String,
    /// A library file with this symbol.
    pub text: String,
    pub units: usize,
}

impl Symbol {
    pub fn make(&self) -> Result<MadeSymbol, Wrong> {
        let name = self.name.trim();
        if name.is_empty() {
            return wrong("The part needs a name");
        }
        if self.pins.is_empty() {
            return wrong("There are no pins yet");
        }
        let mut seen: HashMap<&str, &str> = HashMap::new();
        for pin in &self.pins {
            if pin.number.trim().is_empty() {
                return wrong(format!("The pin '{}' has no number", pin.name));
            }
            if let Some(other) = seen.insert(&pin.number, &pin.name) {
                let (n, name) = (&pin.number, &pin.name);
                return wrong(format!("Pin {n} is there twice, as '{other}' and as '{name}'"));
            }
        }
        if let Some(made) = self.inside.and_then(|s| self.drawn(name, s)) {
            return made;
        }
        // Files write these differently in names.
        let in_file = name.replace('/', "{slash}").replace(':', "{colon}");
        let units = self.units();
        let mut out = String::from("(kicad_symbol_lib (version 20241209) (generator \"ecad\")");
        let _ = write!(out, "(symbol {} (pin_names (offset 1.016))", quote(&in_file));
        out.push_str("(exclude_from_sim no) (in_bom yes) (on_board yes)");
        let boxes: Vec<Plan> = units.iter().map(|u| Plan::new(&u.pins)).collect();
        let first = &boxes[0];
        let reference = if self.reference.is_empty() { "U" } else { &self.reference };
        let top = first.top + STEP / 2.0;
        let (left, right) = first.free_top();
        let fields = [
            ("Reference", reference, (left, top), if first.has_top() { "right" } else { "left" }),
            (
                "Value",
                name,
                if first.has_top() { (right, top) } else { (left, first.low - STEP / 2.0) },
                "left",
            ),
            ("Footprint", &self.footprint, (0.0, 0.0), ""),
            ("Datasheet", &self.datasheet, (0.0, 0.0), ""),
            ("Description", &self.description, (0.0, 0.0), ""),
            ("ki_keywords", &self.keywords, (0.0, 0.0), ""),
            ("Figures", &self.figures, (0.0, 0.0), ""),
        ];
        let is_needed = |f: &&(&str, &str, (f64, f64), &str)| f.0 != "Figures" || !f.1.is_empty();
        for (field, text, at, justify) in fields.iter().filter(is_needed) {
            property(&mut out, field, text, *at, justify);
        }
        for (i, (unit, plan)) in units.iter().zip(&boxes).enumerate() {
            let _ = write!(out, "(symbol {}", quote(&format!("{in_file}_{}_1", i + 1)));
            if units.len() > 1 {
                let _ = write!(out, "(unit_name {})", quote(&unit.name));
            }
            plan.write(&mut out);
            out.push(')');
        }
        out.push_str("))");
        let doc = Doc::parse(out).map_err(|e| Wrong(e.to_string()))?;
        let text = doc.write(Style::Normal);
        Ok(MadeSymbol { name: name.to_owned(), text, units: units.len() })
    }

    /// The symbol with a picture of what is inside. `None` if the pins don't fit it.
    fn drawn(&self, name: &str, inside: Inside) -> Option<Result<MadeSymbol, Wrong>> {
        let pins: Vec<&Pin> = self.pins.iter().collect();
        let units = inside.units(&pins)?;
        let unused: Vec<&Pin> =
            pins.iter().copied().filter(|p| p.kind == Kind::NoConnect).collect();
        let in_file = name.replace('/', "{slash}").replace(':', "{colon}");
        let mut out = String::from("(kicad_symbol_lib (version 20241209) (generator \"ecad\")");
        let _ = write!(out, "(symbol {} (pin_names (offset 0) (hide yes))", quote(&in_file));
        out.push_str("(exclude_from_sim no) (in_bom yes) (on_board yes)");
        let reference =
            if self.reference.is_empty() { inside.reference() } else { &self.reference };
        let [(a, a_side), (b, b_side)] = inside.texts(&units);
        let fields = [
            ("Reference", reference, a, a_side),
            ("Value", name, b, b_side),
            ("Footprint", &self.footprint, (0.0, 0.0), ""),
            ("Datasheet", &self.datasheet, (0.0, 0.0), ""),
            ("Description", &self.description, (0.0, 0.0), ""),
            ("ki_keywords", &self.keywords, (0.0, 0.0), ""),
            ("Figures", &self.figures, (0.0, 0.0), ""),
        ];
        for (field, text, at, justify) in fields {
            if field != "Figures" || !text.is_empty() {
                property(&mut out, field, text, at, justify);
            }
        }
        if !units.shared.is_empty() {
            let _ = write!(out, "(symbol {}", quote(&format!("{in_file}_0_1")));
            inside.write_shared(&mut out, &units);
            out.push(')');
        }
        let count = units.own.len();
        for i in 0..count {
            let _ = write!(out, "(symbol {}", quote(&format!("{in_file}_{}_1", i + 1)));
            inside.write(&mut out, &units, i, if i == 0 { &unused } else { &[] });
            out.push(')');
        }
        out.push_str("))");
        let doc = match Doc::parse(out) {
            Ok(d) => d,
            Err(e) => return Some(Err(Wrong(e.to_string()))),
        };
        let text = doc.write(Style::Normal);
        Some(Ok(MadeSymbol { name: name.to_owned(), text, units: count }))
    }

    /// The parts of the symbol: one, or for a large part its supplies and groups of its signals.
    fn units(&self) -> Vec<Unit<'_>> {
        let is_supply = |p: &&Pin| matches!(p.side, Some(Side::Top | Side::Bottom));
        let (supplies, signals): (Vec<&Pin>, Vec<&Pin>) = self.pins.iter().partition(is_supply);
        if signals.len() <= MOST_AT_SIDES {
            return vec![Unit { name: String::new(), pins: self.pins.iter().collect() }];
        }
        let mut units: Vec<Unit> = Vec::new();
        for family in families(&signals) {
            for part in family.pins.chunks(IN_UNIT) {
                match units.last_mut() {
                    Some(u) if u.pins.len() + part.len() <= IN_UNIT => {
                        u.pins.extend(part);
                        if !family.name.is_empty() && !u.name.contains(&family.name) {
                            let space = if u.name.is_empty() { "" } else { ", " };
                            if u.name.len() < 30 {
                                u.name = format!("{}{space}{}", u.name, family.name);
                            }
                        }
                    }
                    _ => units.push(Unit { name: family.name.clone(), pins: part.to_vec() }),
                }
            }
        }
        for (i, u) in units.iter_mut().enumerate().filter(|(_, u)| u.name.is_empty()) {
            u.name = format!("Signals {}", i + 1);
        }
        if !supplies.is_empty() {
            units.push(Unit { name: "Power".to_owned(), pins: supplies });
        }
        units
    }
}

/// A text of the symbol. Without a side to start from it is hidden.
fn property(out: &mut String, field: &str, text: &str, at: (f64, f64), justify: &str) {
    let (x, y) = (mm(at.0), mm(at.1));
    let _ = write!(out, "(property {} {} (at {x} {y} 0)", quote(field), quote(text));
    out.push_str("(effects (font (size 1.27 1.27))");
    match justify {
        "" => out.push_str("(hide yes)"),
        "center" => {}
        side => {
            let _ = write!(out, "(justify {side})");
        }
    }
    out.push_str("))");
}

struct Unit<'p> {
    name: String,
    pins: Vec<&'p Pin>,
}

/// Pins that belong together, such as those of a port or a bus.
struct Family<'p> {
    name: String,
    pins: Vec<&'p Pin>,
}

const BUSES: &[(&str, &[&str])] = &[
    ("I2C", &["SDA", "SCL"]),
    ("SPI", &["SCK", "SCLK", "MOSI", "MISO", "SDI", "SDO", "CS", "SS", "CSN", "NSS"]),
    ("UART", &["TXD", "RXD", "TX", "RX", "RTS", "CTS", "DTR", "DSR", "DCD", "RI"]),
    ("USB", &["D+", "D-", "DP", "DM", "UD+", "UD-", "USB_DP", "USB_DM", "USBDP", "USBDM"]),
    (
        "Clock",
        &[
            "XIN", "XOUT", "XI", "XO", "OSC_IN", "OSC_OUT", "OSCI", "OSCO", "XTAL1", "XTAL2",
            "CLKIN", "XTALIN", "XTALOUT", "OSC1", "OSC2",
        ],
    ),
    ("Debug", &["SWDIO", "SWCLK", "SWO", "TCK", "TMS", "TDI", "TDO", "TRST"]),
];
/// These come first, in this order.
const CONTROL: &[&str] =
    &["RESET", "NRST", "RST", "RSTN", "MCLR", "EN", "ENABLE", "CE", "SHDN", "BOOT", "BOOT0"];

fn bare(name: &str) -> String {
    name.replace("~{", "").replace('}', "").to_uppercase()
}

/// `PA` and 10 for `PA10`, `D` and 3 for `D3`.
fn split_number(name: &str) -> Option<(&str, u32)> {
    let letters = name.trim_end_matches(|c: char| c.is_ascii_digit());
    Some((letters, name[letters.len()..].parse().ok()?)).filter(|(l, _)| !l.is_empty())
}

/// Puts pins into groups, and these in the order of their first pins.
fn families<'p>(pins: &[&'p Pin]) -> Vec<Family<'p>> {
    let names: Vec<String> = pins.iter().map(|p| bare(&p.name)).collect();
    let mut starts: HashMap<&str, usize> = HashMap::new();
    let mut numbered: HashMap<&str, usize> = HashMap::new();
    for name in &names {
        if let Some((start, _)) = name.split_once('_') {
            *starts.entry(start).or_default() += 1;
        }
        if let Some((start, _)) = split_number(name) {
            *numbered.entry(start).or_default() += 1;
        }
    }
    let mut all: BTreeMap<(u8, usize, String), Vec<(u32, usize)>> = BTreeMap::new();
    let mut order: HashMap<String, usize> = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        let bus = BUSES.iter().find(|(_, all)| all.contains(&name.as_str()));
        let control = CONTROL.iter().position(|c| c == name);
        let (rank, key, place) = if let Some(c) = control {
            (0, "Control".to_owned(), c as u32)
        } else if let Some((bus, all)) = bus {
            let place = all.iter().position(|a| a == name).unwrap_or(0);
            (1, (*bus).to_owned(), place as u32)
        } else if let Some((start, n)) = split_number(name).filter(|(s, _)| numbered[s] > 1) {
            (1, start.trim_end_matches('_').to_owned(), n)
        } else if let Some((start, _)) = name.split_once('_').filter(|(s, _)| starts[s] > 1) {
            (1, start.to_owned(), i as u32)
        } else {
            (1, String::new(), i as u32)
        };
        let first = *order.entry(key.clone()).or_insert(i);
        // Pins that belong to nothing come after the groups.
        let rank = if key.is_empty() { 2 } else { rank };
        all.entry((rank, first, key)).or_default().push((place, i));
    }
    let family = |((_, _, name), mut own): ((u8, usize, String), Vec<(u32, usize)>)| {
        own.sort_unstable();
        Family { name, pins: own.into_iter().map(|(_, i)| pins[i]).collect() }
    };
    all.into_iter().map(family).collect()
}

/// Where the pins of a unit stand around its box. Up is positive, as in library files.
struct Plan<'p> {
    /// Each with its place and angle. Those that share a place are the same connection.
    pins: Vec<(&'p Pin, f64, f64, u32, bool)>,
    length: f64,
    half: f64,
    top: f64,
    low: f64,
    top_ends: Option<(f64, f64)>,
}

impl<'p> Plan<'p> {
    fn new(pins: &[&'p Pin]) -> Plan<'p> {
        let on = |side| {
            pins.iter()
                .copied()
                .filter(|p| p.side == Some(side) && p.kind != Kind::NoConnect)
                .collect::<Vec<_>>()
        };
        let unused: Vec<&Pin> =
            pins.iter().copied().filter(|p| p.kind == Kind::NoConnect).collect();
        let (left, right) = (on(Side::Left), on(Side::Right));
        let (above, below) = (same_together(&on(Side::Top)), same_together(&on(Side::Bottom)));
        let free: Vec<&Pin> = pins
            .iter()
            .copied()
            .filter(|p| p.side.is_none() && p.kind != Kind::NoConnect)
            .collect();
        let mut sides = [families(&left), families(&right)];
        // Large groups first, each to the side with more room.
        let mut more = families(&free);
        more.sort_by_key(|f| std::cmp::Reverse(f.pins.len()));
        let count = |side: &[Family]| -> usize { side.iter().map(|f| f.pins.len() + 1).sum() };
        let all = count(&sides[0]) + count(&sides[1]) + count(&more);
        for family in more {
            let (l, r) = (count(&sides[0]), count(&sides[1]));
            let to = usize::from(r < l);
            // A group that is longer than all the rest stands at both sides.
            if family.pins.len() > 8 && l.min(r) + family.pins.len() > all * 2 / 3 {
                let here =
                    ((l.max(r) - l.min(r) + family.pins.len()).div_ceil(2)).min(family.pins.len());
                let (a, b) = family.pins.split_at(here);
                sides[to].push(Family { name: family.name.clone(), pins: a.to_vec() });
                if !b.is_empty() {
                    sides[1 - to].push(Family { name: family.name, pins: b.to_vec() });
                }
            } else {
                sides[to].push(family);
            }
        }
        let rows = sides.map(|s| rows(&s));
        // Unused pins stand on the edge of the box, where no wire goes by accident.
        let count = rows[0].len().max(rows[1].len()).max(unused.len().div_ceil(2)).max(1);
        let letters = |p: &Pin| width(&p.name);
        let widest =
            |r: &[Option<&Pin>]| r.iter().flatten().map(|p| letters(p)).fold(0.0, f64::max);
        let high = |all: &[Vec<&Pin>]| all.iter().map(|p| letters(p[0])).fold(0.0, f64::max);
        let (wide_left, wide_right) = (widest(&rows[0]), widest(&rows[1]));
        let between = above.len().max(below.len()) as f64 * STEP;
        // Half of the box in steps, so that all pins are on the grid.
        let half = ((wide_left + wide_right + between + STEP) / 2.0 / STEP).ceil().max(2.0) * STEP;
        let needed = ((high(&above) + high(&below) + STEP) / STEP).ceil() as usize;
        let steps = (count + 1).max(needed);
        let top = steps.div_ceil(2) as f64 * STEP;
        let low = top - steps as f64 * STEP;
        let most = pins.iter().map(|p| p.number.chars().count()).max().unwrap_or(1);
        let length = if most > 2 { 2.0 * STEP } else { STEP };
        let mut placed = Vec::new();
        for (side, own) in rows.iter().enumerate() {
            // The shorter side stands in the middle.
            let first = (steps - 1).saturating_sub(own.len()) / 2;
            for (i, pin) in own.iter().enumerate() {
                let y = top - (first + i + 1) as f64 * STEP;
                let (x, angle) = if side == 0 { (-half - length, 0) } else { (half + length, 180) };
                placed.extend(pin.map(|p| (p, x, y, angle, false)));
            }
        }
        // Above and below there is only room between the names at the sides.
        let middle = (((wide_left - wide_right) / 2.0) / STEP).round() * STEP;
        let across = |n: usize, i: usize| middle + (i as f64 - (n - 1).div_ceil(2) as f64) * STEP;
        for (own, y, angle) in [(&above, top + length, 270), (&below, low - length, 90)] {
            for (i, same) in own.iter().enumerate() {
                for (k, pin) in same.iter().enumerate() {
                    placed.push((*pin, across(own.len(), i), y, angle, k > 0));
                }
            }
        }
        let top_ends = (!above.is_empty())
            .then(|| (across(above.len(), 0), across(above.len(), above.len() - 1)));
        for (i, pin) in unused.iter().enumerate() {
            let y = top - (i / 2 + 1) as f64 * STEP;
            let (x, angle) = if i % 2 == 0 { (half, 180) } else { (-half, 0) };
            placed.push((pin, x, y, angle, true));
        }
        Plan { pins: placed, length, half, top, low, top_ends }
    }

    fn has_top(&self) -> bool {
        self.top_ends.is_some()
    }

    /// Where a text can end at the left, and start at the right, without touching a pin.
    fn free_top(&self) -> (f64, f64) {
        let ends = self.top_ends.map(|(a, b)| (a - STEP, b + STEP / 2.0));
        ends.unwrap_or((-self.half, -self.half))
    }

    fn write(&self, out: &mut String) {
        let [x, top, low] = [self.half, self.top, self.low].map(mm);
        let _ = write!(
            out,
            "(rectangle (start -{x} {top}) (end {x} {low}) (stroke (width 0.254) (type default)) \
             (fill (type background)))"
        );
        for (i, &(pin, x, y, angle, is_hidden)) in self.pins.iter().enumerate() {
            // Only one of several pins at the same place takes part in electrical checks, and only
            // one of several outputs with one name: outside they are joined, which is no short.
            let is_out = matches!(pin.kind, Kind::Output | Kind::PowerOut);
            let is_again = is_out && self.pins[..i].iter().any(|p| p.0.name == pin.name);
            let is_same = is_again || is_hidden && pin.kind != Kind::NoConnect;
            let kind = if is_same { Kind::Passive } else { pin.kind };
            let (x, y, length) = (mm(x), mm(y), mm(self.length));
            let _ =
                write!(out, "(pin {} line (at {x} {y} {angle}) (length {length})", kind.in_file());
            if is_hidden {
                out.push_str("(hide yes)");
            }
            for (head, text) in [("name", &pin.name), ("number", &pin.number)] {
                let text = quote(text);
                let _ = write!(out, "({head} {text} (effects (font (size 1.27 1.27))))");
            }
            for other in &pin.alternates {
                let kind = if pin.kind == Kind::Passive { Kind::Both } else { pin.kind };
                let _ = write!(out, "(alternate {} {} line)", quote(other), kind.in_file());
            }
            out.push(')');
        }
    }
}

/// Supplies with the same name are one connection and stand at one place.
fn same_together<'p>(pins: &[&'p Pin]) -> Vec<Vec<&'p Pin>> {
    let mut all: Vec<Vec<&Pin>> = Vec::new();
    for pin in pins {
        let same = |p: &&mut Vec<&Pin>| {
            p[0].name == pin.name
                && p[0].kind == pin.kind
                && matches!(pin.kind, Kind::PowerIn | Kind::PowerOut)
        };
        match all.iter_mut().find(same) {
            Some(own) => own.push(pin),
            None => all.push(vec![pin]),
        }
    }
    all
}

/// One pin in each row, with a free row between groups.
fn rows<'p>(families: &[Family<'p>]) -> Vec<Option<&'p Pin>> {
    let mut out: Vec<Option<&Pin>> = Vec::new();
    let mut last = 0;
    for f in families {
        if last > 0 && (last > 1 || f.pins.len() > 1) {
            out.push(None);
        }
        out.extend(f.pins.iter().copied().map(Some));
        last = f.pins.len();
    }
    out
}

fn width(name: &str) -> f64 {
    let shown = name.replace("~{", "").replace('}', "");
    shown.chars().count() as f64 * LETTER + 1.016
}

fn mm(v: f64) -> String {
    let v = (v * 1000.0).round() / 1000.0;
    format!("{}", if v == 0.0 { 0.0 } else { v })
}

pub(crate) fn quote(text: &str) -> String {
    let text = text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    format!("\"{text}\"")
}
