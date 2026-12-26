//! Ready modules that make a supply of their own from another one or from the mains.
//!
//! What they make is in their description, as KiCad writes it, or else in their name. The rest here is
//! usual for modules of their size.

use crate::element::{Does, End};
use crate::figures::{Loss, USUAL};
use crate::stand::Builder;
use crate::view::{Rails, View, pin_name};
use crate::{Conflict, Grade};
use ecad_board::NetId;
use ecad_roles::{NetKind, PadRef};
use ecad_schematic::PinKind;

/// The voltage of the mains, on average, as most of the world has it.
pub const MAINS: f64 = 230.0;

/// What one without regulation makes more than its voltage when nothing takes any, as a part of it. At
/// what it is made for, this is gone.
const LOOSE: f64 = 0.1;

/// What goes into a module.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Takes {
    Mains,
    /// The least, the usual and the most, in volts.
    Volts([f64; 3]),
}

impl Takes {
    pub fn usual(self) -> f64 {
        match self {
            Takes::Mains => MAINS,
            Takes::Volts([_, usual, _]) => usual,
        }
    }
}

/// What a text tells of a module.
#[derive(Clone, PartialEq, Debug)]
pub struct Told {
    pub takes: Takes,
    /// What it makes. Both sides of `±12V` are two.
    pub makes: Vec<f64>,
    /// The most that comes out of each, in amperes.
    pub amps: f64,
    /// Whether what it makes follows its input and falls with its load.
    pub is_loose: bool,
    /// Whether this is only read from its name.
    pub is_named: bool,
}

/// One supply that a module makes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Makes {
    pub out: PadRef,
    /// What it is measured against.
    pub low: PadRef,
    pub volts: f64,
}

/// A module at its place on a board.
#[derive(Clone, PartialEq, Debug)]
pub struct Module {
    pub told: Told,
    /// Where its power comes in, and where that goes back.
    pub input: [PadRef; 2],
    pub makes: Vec<Makes>,
}

/// A number with its unit in a text.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Number<'a> {
    least: f64,
    /// Another than `least` if it is a range, as `9-36V`.
    most: f64,
    is_both: bool,
    unit: &'a str,
    start: usize,
    end: usize,
}

/// All numbers with a unit in a text in capitals: `9-36V`, `±5V`, `84MA`, `3V3`, `1.5KVDC`.
fn numbers(text: &str) -> Vec<Number<'_>> {
    let bytes = text.as_bytes();
    // A number from here on, and where it ends.
    let number = |from: usize| -> Option<(f64, usize)> {
        let is_part = |b: &u8| b.is_ascii_digit() || matches!(b, b'.' | b',');
        let mut end = from + bytes[from..].iter().take_while(|b| is_part(b)).count();
        while end > from && !bytes[end - 1].is_ascii_digit() {
            end -= 1;
        }
        text[from..end].replace(',', ".").parse().ok().map(|n| (n, end))
    };
    let unit = |from: usize| -> (usize, usize) {
        let start = from + bytes[from..].iter().take_while(|b| **b == b' ').count();
        let own = bytes[start..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
        (start, start + own)
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let Some((first, mut end)) = number(at) else { break };
        let start = at;
        let before = &text[..start];
        at = end;
        // Digits in a name.
        if before.ends_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let mut most = first;
        let mut whole = first;
        let (mut from, mut to) = unit(end);
        // The second number of a range, also if both have their unit.
        let gap = if matches!(&text[from..to], "V" | "") { to } else { end };
        let sign = gap + bytes[gap..].iter().take_while(|b| **b == b' ').count();
        if bytes.get(sign) == Some(&b'-')
            && let next = sign + 1 + bytes[sign + 1..].iter().take_while(|b| **b == b' ').count()
            && bytes.get(next).is_some_and(u8::is_ascii_digit)
            && let Some((second, own)) = number(next)
            && second > first
            && text[unit(own).0..].starts_with('V')
        {
            (most, end) = (second, own);
            (from, to) = unit(end);
        }
        // `3V3`.
        if &text[from..to] == "V"
            && from == end
            && most == first
            && let Some(digit) = bytes.get(to).filter(|b| b.is_ascii_digit())
            && !bytes.get(to + 1).is_some_and(u8::is_ascii_alphanumeric)
        {
            whole += f64::from(digit - b'0') / 10.0;
            most = whole;
            at = to + 1;
        } else {
            at = at.max(to);
        }
        if to > from {
            let is_both = before.ends_with('±') || before.ends_with("+/-");
            out.push(Number { least: whole, most, is_both, unit: &text[from..to], start, end: at });
        }
    }
    out
}

/// The part of the power that comes out, at what a module of so many watts is made for.
fn efficiency(takes: Takes, watts: f64) -> f64 {
    let table: &[(f64, f64)] = match takes {
        Takes::Mains => &[(5.0, 0.74), (15.0, 0.8), (60.0, 0.86)],
        Takes::Volts(_) => &[(1.5, 0.78), (3.0, 0.8), (10.0, 0.84), (40.0, 0.88)],
    };
    table.iter().find(|t| watts <= t.0).map_or(0.9, |t| t.1)
}

/// The voltages that two digits in the name of a module stand for.
fn coded(digits: &str) -> Option<f64> {
    Some(match digits {
        "03" | "33" => 3.3,
        "05" | "06" | "09" | "12" | "15" | "18" | "24" | "28" | "36" | "48" => digits.parse().ok()?,
        _ => return None,
    })
}

/// What a module makes by its name: `B0505S-1W`, `IA2412D`, `HLK-PM03`, `IRM-05-12`.
fn by_name(names: &str, is_mains: bool, is_dual: bool) -> Option<Told> {
    let all = numbers(names);
    let watts = all.iter().find(|n| n.unit == "W").map(|n| n.least);
    let runs = names.split(|c: char| !c.is_ascii_digit()).filter(|r| !r.is_empty());
    let (takes, volts, watts) = if is_mains {
        // Those of Hi-Link count from 1.
        let volts = match names {
            _ if names.contains("PM01") => 5.0,
            _ if names.contains("PM24") => 24.0,
            _ => runs.filter(|r| r.len() <= 2).filter_map(|r| match r {
                "5" | "9" => r.parse().ok(),
                _ => coded(r),
            })
            .last()?,
        };
        (Takes::Mains, volts, watts.unwrap_or(3.0))
    } else {
        // Traco counts its voltages in most families, and others have the power in front.
        let is_counted =
            names.starts_with('T') && !["TMA", "TME", "TMV", "TMH"].iter().any(|w| names.starts_with(w));
        if is_counted || names.starts_with("JT") {
            return None;
        }
        let mut pairs = runs.filter(|r| r.len() == 4);
        let (from, to) =
            pairs.find_map(|r| Some((coded(&r[..2])?, coded(&r[2..])?)))?;
        (Takes::Volts([0.9 * from, from, 1.1 * from]), to, watts.unwrap_or(1.0))
    };
    let makes = if is_dual { vec![volts, -volts] } else { vec![volts] };
    let amps = watts / volts / makes.len() as f64;
    let is_loose = !is_mains && watts <= 3.0;
    Some(Told { takes, makes, amps, is_loose, is_named: true })
}

/// What the description of a module says.
fn by_words(text: &str, is_mains: bool, is_dual: bool) -> Option<Told> {
    let all = numbers(text);
    let (mut takes, mut makes, mut unsure) = (None, Vec::new(), Vec::new());
    for (i, n) in all.iter().enumerate() {
        // The voltage that its isolation stands is something else, as is that for the mains.
        if n.unit != "V" && !(n.unit == "VIN" || n.unit == "VOUT") {
            continue;
        }
        let next = all.get(i + 1).map_or(text.len(), |n| n.start);
        let after = text[n.end..next].split([',', ';', '/']).next().unwrap_or("");
        let last = if i == 0 { 0 } else { all[i - 1].end };
        let before = text[last..n.start].rsplit([',', ';']).next().unwrap_or("");
        if after.trim_start().starts_with("ISOL") {
            continue;
        }
        // The first word about it counts, that behind it before the one in front.
        let side = |words: &str| -> Option<bool> {
            let mut words = words.split(|c: char| !c.is_ascii_alphanumeric());
            words.find_map(|w| match w {
                "INPUT" | "VIN" | "IN" => Some(true),
                "OUTPUT" | "VOUT" | "OUT" => Some(false),
                _ => None,
            })
        };
        let own = match n.unit {
            "VIN" => Some(true),
            "VOUT" => Some(false),
            _ => side(after).or_else(|| side(before)),
        };
        // `+15V/-9V Vout`: the second is negative, and both are what comes out.
        let is_below = text[..n.start].ends_with("/-");
        match own {
            Some(true) if takes.is_none() => takes = Some((n.least, n.most)),
            Some(true) => {}
            Some(false) if is_below => {
                makes.append(&mut unsure);
                makes.push(-n.least);
            }
            Some(false) if n.is_both => makes.extend([n.least, -n.least]),
            Some(false) => makes.push(n.least),
            None => unsure.push(n.least),
        }
    }
    if makes.is_empty() {
        // `5V to 12V 84mA`: the first goes in.
        if takes.is_none() && !is_mains && unsure.len() >= 2 {
            let from = unsure.remove(0);
            takes = Some((from, from));
        }
        makes = unsure;
    }
    // Several to choose from say it with an `or`.
    makes.truncate(2);
    if makes.len() == 1 && is_dual {
        makes.push(-makes[0]);
    }
    if !is_dual {
        makes.truncate(1);
    }
    let first = *makes.first().filter(|v| **v > 0.5)?;
    let takes = match (is_mains, takes) {
        (true, _) => Takes::Mains,
        // One voltage is meant with a tenth more and less.
        (_, Some((a, b))) if a == b => Takes::Volts([0.9 * a, a, 1.1 * a]),
        // `4.5-5.5V` is 5 V, but `9-36V` has 24 V in the middle of its kind.
        (_, Some((a, b))) if b < 1.4 * a => Takes::Volts([a, (a + b) / 2.0, b]),
        (_, Some((a, b))) => {
            let off = |v: &f64| (v / (a * b).sqrt()).ln().abs();
            let common = [5.0, 12.0, 24.0, 48.0, 110.0].into_iter();
            Takes::Volts([a, common.min_by(|x, y| off(x).total_cmp(&off(y)))?, b])
        }
        _ => return None,
    };
    let of = |units: &[&str]| all.iter().find(|n| units.contains(&n.unit)).map(|n| n.least);
    let amps = of(&["MA"]).map(|a| a / 1e3).or_else(|| of(&["A"]));
    let watts = of(&["W", "WATT", "WATTS"]);
    let both: f64 = makes.iter().map(|v| v.abs()).sum();
    let amps = amps.or_else(|| Some(watts? / both))?;
    let is_wide = matches!(takes, Takes::Volts([a, _, b]) if b > 1.3 * a);
    let is_loose = !is_mains
        && (text.contains("UNREGULATED")
            || !text.contains("REGULATED") && !is_wide && amps * first.abs() < 3.5);
    Some(Told { takes, makes, amps, is_loose, is_named: false })
}

/// What a pin of a module is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pin {
    High,
    Low,
    Mains,
    Plus,
    Minus,
    Middle,
    First,
    Second,
}

fn pin(name: &str) -> Option<Pin> {
    Some(match name {
        "+VIN" | "VIN+" | "+IN" | "IN+" | "+VI" | "VI+" => Pin::High,
        "-VIN" | "VIN-" | "-IN" | "IN-" | "-VI" | "VI-" => Pin::Low,
        "AC/L" | "AC/N" | "AC(L)" | "AC(N)" | "AC" | "L" | "N" | "ACL" | "ACN" | "AC_L" | "AC_N"
        | "AC1" | "AC2" | "VAC(L)" | "VAC(N)" => Pin::Mains,
        "+VOUT" | "VOUT+" | "+OUT" | "OUT+" | "+VO" | "VO+" | "DC+" | "+DC" | "+VDC" => Pin::Plus,
        "-VOUT" | "VOUT-" | "-OUT" | "OUT-" | "-VO" | "VO-" | "DC-" | "-DC" | "-VDC" => Pin::Minus,
        "COM" | "COMMON" | "0V" | "CM" => Pin::Middle,
        "VOUT1" => Pin::First,
        "VOUT2" => Pin::Second,
        _ => return None,
    })
}

/// What a module with such pins is, by its description and its name, both in capitals. The numbers are
/// those of its pins: input and back, and each output with what it is measured against.
fn find(
    names: &str,
    about: &str,
    pins: &[(String, Option<PinKind>)],
) -> Option<(Told, [usize; 2], Vec<(usize, usize, f64)>)> {
    // Amplifiers have such names at inputs and outputs of signals.
    let is_power = |k: Option<PinKind>| {
        !matches!(k, Some(PinKind::Input | PinKind::Output | PinKind::NoConnect))
    };
    let own: Vec<Option<Pin>> =
        pins.iter().map(|(name, kind)| pin(name).filter(|_| is_power(*kind))).collect();
    let at = |wanted: Pin| own.iter().position(|p| *p == Some(wanted));
    let plain = |wanted: &[&str]| pins.iter().position(|(name, _)| wanted.contains(&&**name));
    let mut mains = (0..own.len()).filter(|&i| own[i] == Some(Pin::Mains));
    let (plus, minus, middle) = (at(Pin::Plus), at(Pin::Minus), at(Pin::Middle));
    let makes_two = at(Pin::First).zip(at(Pin::Second));
    let (is_mains, input) = match (mains.next(), mains.next()) {
        (Some(a), Some(b)) => {
            // The one that is called so is the live one.
            let is_back = pins[a].0.contains('N') && !pins[b].0.contains('N');
            (true, if is_back { [b, a] } else { [a, b] })
        }
        _ => {
            let high = at(Pin::High).or_else(|| plain(&["VIN", "VI", "VCC"]))?;
            let low = at(Pin::Low).or_else(|| plain(&["GND", "GNDIN"]))?;
            (false, [high, low])
        }
    };
    let places: Vec<(usize, usize)> = match (plus, minus, middle) {
        (Some(p), Some(m), Some(c)) => vec![(p, c), (m, c)],
        (Some(p), Some(m), None) => vec![(p, m)],
        (Some(p), None, Some(c)) => vec![(p, c)],
        (None, _, Some(c)) => {
            let (a, b) = makes_two?;
            vec![(a, c), (b, c)]
        }
        _ => return None,
    };
    let is_dual = places.len() == 2;
    let is_said = ["DC/DC", "DC-DC", "AC/DC", "AC-DC", "ACDC", "ISOLATED", "OUTPUT EMC"]
        .iter()
        .any(|w| about.contains(w));
    let told = is_said.then(|| by_words(about, is_mains, is_dual)).flatten();
    let told = told.or_else(|| by_name(names, is_mains, is_dual))?;
    let makes = places.iter().zip(&told.makes).map(|(&(a, b), &volts)| {
        // Two of the same kind both are above.
        let volts = if makes_two.is_some() && plus.is_none() { volts.abs() } else { volts };
        (a, b, volts)
    });
    let makes = makes.collect();
    Some((told, input, makes))
}

/// The same for a chip of a library.
pub fn is_module(names: &str, about: &str, pins: &[(&str, &str, PinKind)]) -> bool {
    let bare = |name: &str| name.replace(['{', '}', '~', '$'], "").replace("_", "").to_uppercase();
    let own: Vec<_> = pins.iter().map(|(_, name, kind)| (bare(name), Some(*kind))).collect();
    find(names, &about.to_uppercase(), &own).is_some()
}

impl View<'_> {
    /// The module that a part is, if it is one.
    pub fn module(&self, part: u32) -> Option<Module> {
        let pads: Vec<PadRef> = self.pads(part).collect();
        if !(4..=40).contains(&pads.len()) {
            return None;
        }
        let pins: Vec<_> = pads
            .iter()
            .map(|&r| {
                let pad = self.roles.pad(r);
                (pin_name(pad), pad.pin.filter(|_| pad.net != NetId::NONE))
            })
            .collect();
        // Most parts have no such pin, and this is asked often.
        if !pins.iter().any(|(name, _)| matches!(pin(name), Some(Pin::Plus | Pin::First))) {
            return None;
        }
        let (told, input, places) = find(&self.names(part), &self.about(part), &pins)?;
        let is_low = |r: PadRef| self.kind(r) == NetKind::Ground;
        let makes = places.into_iter().filter_map(|(a, b, volts)| {
            let (out, low) = (pads[a], pads[b]);
            // With its upper side at ground it makes a negative voltage.
            let is_turned = is_low(out) && !is_low(low);
            let (out, low, volts) = if is_turned { (low, out, -volts) } else { (out, low, volts) };
            (self.net(out) != NetId::NONE).then_some(Makes { out, low, volts })
        });
        let makes = makes.collect();
        Some(Module { told, input: input.map(|i| pads[i]), makes })
    }

    /// The pads at the input of a module, and those at its output.
    pub fn module_sides(&self, part: u32) -> [Vec<PadRef>; 2] {
        let mut out = [Vec::new(), Vec::new()];
        for r in self.pads(part) {
            let name = self.pin(r);
            let is_told = |words: &[&str]| words.iter().any(|w| name.contains(w));
            let side = match pin(&name) {
                Some(Pin::High | Pin::Low | Pin::Mains) => 0,
                Some(_) => 1,
                // What senses or trims the output is at it, what turns it on is at the input.
                None if is_told(&["SENSE", "TRIM"]) => 1,
                None if is_told(&["REMOTE", "ONOFF", "ON/OFF", "CTRL", "CONTROL", "BUS", "UVLO"])
                    || is_told(&["VIN", "GND", "V(CAP)"]) => 0,
                None => continue,
            };
            out[side].push(r);
        }
        out
    }

    /// Whether the current of a module goes back through a net that has no name of a ground. What is
    /// isolated has its own.
    pub fn is_return(&self, net: NetId) -> bool {
        let is_named = || self.intent.net(net).volts.is_some_and(|v| v != 0.0);
        if self.roles.kind(net) == NetKind::Ground {
            return false;
        }
        self.on(net).iter().any(|r| {
            let Some(own) = self.module(r.part) else { return false };
            // A switch or transistor may be in the way of what goes in.
            let is_plugged = || self.on(net).iter().any(|r| self.is_entry(r.part));
            let is_back = own.makes.iter().any(|m| self.net(m.low) == net)
                || self.net(own.input[1]) == net
                    && (own.told.takes == Takes::Mains || is_plugged());
            is_back && !is_named()
        })
    }
}

impl Module {
    /// What it loses for each of its outputs, which makes `volts`.
    fn loss(&self, volts: f64) -> Loss {
        let Told { takes, amps, ref makes, is_loose, .. } = self.told;
        let each = amps * volts.abs();
        let watts: f64 = makes.iter().map(|v| v.abs() * amps).sum();
        let lost = 1.0 / efficiency(takes, watts) - 1.0;
        // A quarter of that is lost whatever it gives, but modules for the mains must take little.
        let most = if takes == Takes::Mains { 0.15 / makes.len() as f64 } else { f64::INFINITY };
        let idle = (0.25 * lost * each).min(most);
        let usual = takes.usual();
        Loss {
            efficiency: 1.0 / (1.0 + lost - idle / each),
            idle: idle / usual,
            follows: is_loose.then_some(usual),
            holds: if is_loose { LOOSE * volts.abs() / amps } else { 0.0 },
            ..USUAL
        }
    }

    /// What it makes without anything that takes it.
    fn open(&self, volts: f64) -> f64 {
        if self.told.is_loose { (1.0 + LOOSE) * volts } else { volts }
    }

    /// How long it takes to come up, in seconds.
    pub fn start(&self) -> f64 {
        match self.told.takes {
            Takes::Mains => 0.03,
            _ if self.told.is_loose => 2e-3,
            _ => 1e-2,
        }
    }

    /// From what input on it works, and from where on it stops again.
    pub fn works(&self) -> Option<[f64; 2]> {
        match self.told.takes {
            Takes::Mains => Some([80.0, 65.0]),
            Takes::Volts([least, ..]) => (!self.told.is_loose).then_some([0.95 * least, 0.85 * least]),
        }
    }

    pub fn most(&self) -> f64 {
        match self.told.takes {
            Takes::Mains => 277.0,
            Takes::Volts([.., most]) => most,
        }
    }
}

impl Builder<'_> {
    /// One output of a module.
    pub fn module(
        &mut self,
        rails: &mut Rails,
        part: u32,
        own: &Module,
        out: PadRef,
        conflicts: &mut Vec<Conflict>,
    ) {
        let v = self.view;
        let Some(&Makes { low, volts, .. }) = own.makes.iter().find(|m| m.out == out) else { return };
        if own.told.takes == Takes::Mains {
            rails.learn(v.net(own.input[0]), MAINS);
        }
        let net = v.net(out);
        let named = rails.volts(net);
        if let Some(named) = named.filter(|n| (volts - n).abs() > 0.08 * n.abs()) {
            conflicts.push(Conflict { part, net, made: volts, named, by_resistors: false });
        }
        rails.learn(net, volts);
        let does = Does::Switching { volts: own.open(volts), loss: own.loss(volts), is_up: true };
        let ends = [
            End::Pad(own.input[0]),
            End::Pad(out),
            End::Pad(low),
            End::Net(net),
            End::Pad(own.input[1]),
        ];
        self.add(part, does, ends);
        let all: Vec<String> = own.makes.iter().map(|m| crate::three(m.volts)).collect();
        let from = match own.told.takes {
            Takes::Mains => " from the mains",
            _ if own.told.is_loose => ", which follow its input and its load",
            _ => "",
        };
        let from = if all.len() == 1 { from.replace("follow ", "follows ") } else { from.to_owned() };
        let by = if own.told.is_named { "by its name" } else { "by its description" };
        let grade = if own.told.is_named { Grade::Guess } else { Grade::Known };
        let amps = crate::amps(own.told.amps);
        let says = format!("a module that makes {} V{from}, up to {amps}, {by}", all.join(" and "));
        self.say(part, grade, says);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str, is_mains: bool, is_dual: bool) -> Told {
        by_words(&text.to_uppercase(), is_mains, is_dual).unwrap_or_else(|| panic!("{text}"))
    }

    #[test]
    fn reads_descriptions() {
        let own = words(
            "XP Power 1W, 1000 VDC Isolated DC/DC Converter Module, Dual Output Voltage ±12V, ±42mA, 24V Input Voltage, DIP",
            false,
            true,
        );
        assert_eq!((own.makes, own.amps, own.is_loose), (vec![12.0, -12.0], 0.042, true));
        assert_eq!(own.takes.usual(), 24.0);
        let own = words(
            "8W DC/DC industrial converter regulated, 18-75V input, 5V fixed output voltage, 1600mA output, 1.5kVDC isolation, SIP-8",
            false,
            false,
        );
        assert_eq!((own.makes, own.amps, own.is_loose), (vec![5.0], 1.6, false));
        assert!(matches!(own.takes, Takes::Volts([18.0, u, 75.0]) if u == 48.0));
        let own = words("1W, 1000 VDC isolated DC/DC converter, 15V input, 9V output, SIP", false, false);
        assert_eq!((own.makes, own.takes.usual(), own.is_loose), (vec![9.0], 15.0, true));
        assert!((own.amps - 1.0 / 9.0).abs() < 1e-9);
        let own = words("5.2kVDC Isolated 2W Gate Drive, 15V Vin, +15V/-9V Vout", false, true);
        assert_eq!((own.makes, own.takes.usual()), (vec![15.0, -9.0], 15.0));
        let own = words("1W 5V to 12V 84mA DC-DC Converter with 1.5kV isolation", false, false);
        assert_eq!((own.makes, own.takes.usual(), own.amps), (vec![12.0], 5.0, 0.084));
        let own = words("Meanwell AC/DC converter, 80-264VAC, output 24V, 10 watts", true, false);
        assert_eq!((own.makes, own.takes), (vec![24.0], Takes::Mains));
        let own = words("Compact AC/DC board mount power module 3W 3.3V", true, false);
        assert!((own.amps - 3.0 / 3.3).abs() < 1e-9);
    }

    #[test]
    fn reads_names() {
        let own = by_name("B0505S-1W", false, false).unwrap();
        assert_eq!((own.makes, own.amps, own.takes.usual()), (vec![5.0], 0.2, 5.0));
        assert_eq!(by_name("IA2412D", false, true).unwrap().makes, [12.0, -12.0]);
        assert_eq!(by_name("HLK-PM01", true, false).unwrap().makes, [5.0]);
        assert_eq!(by_name("HLK-PM03", true, false).unwrap().makes, [3.3]);
        assert_eq!(by_name("IRM-05-12", true, false).unwrap().makes, [12.0]);
        for name in ["AMC1200", "TEL12-2415WI", "JTD1524D05"] {
            assert_eq!(by_name(name, false, false), None);
        }
    }

    /// At what it is made for, all that comes in is told by the efficiency.
    #[test]
    fn losses_add_up() {
        let r = |pad| PadRef { part: 0, pad };
        let told = words("2W DC/DC converter unregulated, 4.5-5.5V input, 5V output voltage, 400mA output", false, false);
        let own = Module { told, input: [r(0), r(1)], makes: vec![] };
        let loss = own.loss(5.0);
        assert!((own.open(5.0) - 0.4 * loss.holds - 5.0).abs() < 1e-9);
        let takes = 2.0 / loss.efficiency + 5.0 * loss.idle;
        assert!((2.0 / takes - 0.8).abs() < 1e-9);
    }
}
