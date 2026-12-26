//! Finds where power comes into a board, and connects it there.

use crate::cell::USUAL;
use crate::element::{Curve, Does, Element, End};
use crate::module::Takes;
use crate::stand::{Builder, is_supply};
use crate::view::{Rails, View, is_called};
use ecad_board::NetId;
use ecad_roles::{Kind, NetKind, PadRef};
use std::collections::BTreeSet;

/// Where power comes from.
#[derive(Clone, PartialEq, Debug)]
pub struct Input {
    /// By its place in [`crate::Bench::elements`].
    pub element: usize,
    pub net: NetId,
    /// The connector or battery. `None` if nothing on the board seems to bring this supply.
    pub part: Option<u32>,
    pub volts: f64,
    /// Whether the voltage is a guess.
    pub is_guess: bool,
    /// How many cells of a battery that can be charged are in a row. None if it is something else.
    pub cells: u32,
    /// Whether these are the mains, taken as a voltage that stays.
    pub is_mains: bool,
}

/// Resistors up to this many ohms still pass power on.
const PASSES: f64 = 200.0;

/// Up to so many ohms can be in front of a supply pin that takes nearly nothing.
const TRICKLES: f64 = 1e4;
/// The most that such a pin may lose in them, in volts.
const LOSES: f64 = 0.3;

/// The resistance of a supply with its cable, in ohms.
const CABLE: f64 = 0.01;
/// That of the mains up to a plug.
const WIRES: f64 = 0.4;
/// That of a cell with its contacts and what is inside.
const CELL: f64 = 0.08;

/// The rails that an element passes power between, and whether it does so both ways.
fn passes(b: &Builder, rails: &Rails, e: &Element) -> Option<(u32, u32, bool)> {
    let is_pin = |end: End, ohms: f64| {
        let Some(net) = end.net(&b.view).filter(|&n| b.view.on(n).len() <= 5) else { return false };
        let takes = b.elements.iter().filter(|e| e.ends[0].net(&b.view) == Some(net));
        let takes = takes.filter_map(|e| match e.does {
            Does::Load { normal, .. } => Some(normal),
            _ => None,
        });
        let (count, amps) = takes.fold((0, 0.0), |sum, amps| (sum.0 + 1, sum.1 + amps));
        count > 0 && (b.view.roles.kind(net) == NetKind::Signal || amps * ohms < LOSES)
    };
    let (from, to, is_both) = match e.does {
        Does::Resistor { ohms } if ohms <= PASSES => (0, 1, true),
        Does::Resistor { ohms } if ohms <= TRICKLES && is_pin(e.ends[1], ohms) => (0, 1, false),
        Does::Resistor { ohms } if ohms <= TRICKLES && is_pin(e.ends[0], ohms) => (1, 0, false),
        Does::Diode(Curve::Light(_) | Curve::Zener(_)) => return None,
        Does::Diode(_) | Does::Switch { .. } => (0, 1, false),
        Does::Linear { .. } | Does::Switching { .. } => (0, 1, false),
        Does::Bipolar { .. } | Does::Field { .. } => (0, 2, true),
        _ => return None,
    };
    let v = &b.view;
    let rail = |end: End| {
        let net = end.net(v).filter(|&n| v.roles.kind(n) != NetKind::Ground)?;
        Some(rails.of(net))
    };
    Some((rail(e.ends[from])?, rail(e.ends[to])?, is_both))
}

/// Rails that get power from others that have it.
fn spread(b: &Builder, rails: &Rails, fed: &mut BTreeSet<u32>) {
    let ways: Vec<_> = b.elements.iter().filter_map(|e| passes(b, rails, e)).collect();
    loop {
        let before = fed.len();
        for &(from, to, is_both) in &ways {
            if fed.contains(&from) {
                fed.insert(to);
            } else if is_both && fed.contains(&to) {
                fed.insert(from);
            }
        }
        if fed.len() == before {
            return;
        }
    }
}

/// The rails that a rail could get its power from, itself first.
fn upstream(ways: &[(u32, u32, bool)], rail: u32) -> Vec<u32> {
    let mut out = vec![rail];
    let mut next = 0;
    while next < out.len() {
        let here = out[next];
        for &(from, to, is_both) in ways {
            let before = if to == here {
                from
            } else if is_both && from == here {
                to
            } else {
                continue;
            };
            if !out.contains(&before) {
                out.push(before);
            }
        }
        next += 1;
    }
    out
}

/// How much a part looks like the place where power comes in, up to 6. From 3 on there probably is a
/// cable at it.
pub(crate) fn looks(v: &View, part: u32) -> u32 {
    let own = v.part(part);
    let text = format!("{} {}", v.about(part), own.reference.to_uppercase());
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    match own.kind {
        Kind::Battery => 6,
        _ if has(&[
            "USB_C",
            "USB-C",
            "USB_B",
            "USB-B",
            "USB_MI",
            "USB-MI",
            "MICRO-USB",
            "TYPE-C",
            "TYPEC",
        ]) =>
        {
            6
        }
        _ if has(&[
            "BARREL", "JACK_DC", "DC-0", "DC-IN", "DC_IN", "POWER", "PWR", "TERMINAL", "SUPPLY",
            "BATT", "SOLAR",
        ]) =>
        {
            5
        }
        _ if v.by_number(part).len() <= 3 => 3,
        _ if has(&["USB", "BUS_"]) => 3,
        _ => 1,
    }
}

/// How much a pad looks like that place, up to 9.
fn rank(v: &View, r: PadRef) -> u32 {
    let name = v.net_name(v.net(r)).to_uppercase();
    let is_input = ["VIN", "VBUS", "BAT", "EXT", "DCIN", "_IN", "SOLAR", "RAW"]
        .iter()
        .any(|w| name.contains(w));
    looks(v, r.part) + if is_input { 2 } else { 0 }
}

/// The voltage of a cell and how many are in a row, as holders have it in their names: `2xAA`,
/// `1x2032`, `3x18650`.
fn holder(text: &str) -> Option<(f64, u32)> {
    text.split(|c: char| !c.is_ascii_alphanumeric()).find_map(|word| {
        let (count, cell) = word.split_once('X')?;
        let count = count.parse().ok().filter(|n| (1..=12).contains(n))?;
        let is_number = |n: usize| cell.len() == n && cell.bytes().all(|b| b.is_ascii_digit());
        let volts = match cell {
            "AA" | "AAA" => 1.5,
            _ if is_number(5) => USUAL,
            _ if is_number(4) && ["12", "16", "20", "23", "24"].contains(&&cell[..2]) => 3.0,
            _ => return None,
        };
        Some((volts, count))
    })
}

/// The voltage of one cell of a battery, or of one that is always whole.
fn battery_volts(text: &str) -> f64 {
    if let Some((volts, _)) = holder(text) {
        return volts;
    }
    let is = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if is(&["CR20", "CR16", "CR12", "CR24", "COIN", "LITHIUM_PRIMARY"]) {
        3.0
    } else if is(&["9V", "PP3"]) {
        9.0
    } else if is(&["AAA", "AA_", "AA-", "_AA", "MIGNON"]) {
        1.5
    } else {
        USUAL
    }
}

/// Whether a battery is plugged in at a connector.
fn is_cell(v: &View, r: PadRef) -> bool {
    let text = v.about(r.part);
    v.by_number(r.part).len() <= 3
        && (["BATT", "LI-ION", "LIION", "LIPO", "18650", "21700"].iter().any(|w| text.contains(w))
            || is_called(&v.net_name(v.net(r)).to_uppercase(), &["VBAT", "BAT", "BATT", "+BATT"]))
}

/// What hangs on a rail, also behind what passes its power on.
struct Behind {
    /// A voltage that something there has by its name.
    volts: Option<f64>,
    /// The least that its regulators need.
    least: f64,
    has_amplifiers: bool,
    /// Whether something there is made for the mains.
    is_mains: bool,
}

fn behind(b: &Builder, rails: &Rails, rail: u32) -> Behind {
    let v = &b.view;
    let ways: Vec<_> = b
        .elements
        .iter()
        .filter_map(|e| {
            let is_regulator = matches!(e.does, Does::Linear { .. } | Does::Switching { .. });
            passes(b, rails, e).filter(|_| !is_regulator)
        })
        .collect();
    let mut found = BTreeSet::from([rail]);
    while ways.iter().any(|&(from, to, _)| found.contains(&from) && found.insert(to)) {}
    let on = |end: End| end.net(v).is_some_and(|n| found.contains(&rails.of(n)));
    let volts = found.iter().find_map(|&r| rails.volts[r as usize]);
    let mut out = Behind { volts, least: 0.0, has_amplifiers: false, is_mains: false };
    for e in &b.elements {
        let is_fed = matches!(e.does, Does::Switching { .. }) && on(e.ends[0]);
        if let Some(own) = is_fed.then(|| v.module(e.part)).flatten() {
            out.volts = out.volts.or(Some(own.told.takes.usual()));
            out.is_mains |= own.told.takes == Takes::Mains;
            continue;
        }
        let least = match e.does {
            Does::Linear { volts, drop, .. } if on(e.ends[0]) => volts.abs() + drop.max(0.2) + 0.3,
            Does::Switching { volts, is_up: false, .. } if on(e.ends[0]) => volts.abs() + 1.0,
            Does::Switching { .. } if on(e.ends[0]) => 3.5,
            Does::Amplifier | Does::Comparator { .. } if on(e.ends[3]) => {
                out.has_amplifiers = true;
                continue;
            }
            _ => continue,
        };
        out.least = out.least.max(least);
    }
    out
}

/// The voltage that a rail probably has. `text` tells about the part that brings it.
fn guess(b: &Builder, rails: &Rails, rail: u32, entry: Option<(Kind, &str)>) -> f64 {
    let v = &b.view;
    let Behind { volts, least, has_amplifiers, .. } = behind(b, rails, rail);
    let called = |words: &[&str]| {
        rails.nets[rail as usize].iter().any(|&n| is_called(&v.net_name(n).to_uppercase(), words))
    };
    if let Some((_, text)) =
        entry.filter(|e| e.0 == Kind::Battery || called(&["VBAT", "BAT", "BATT", "+BATT"]))
    {
        // As many cells as it takes.
        let cell = battery_volts(text);
        let count = match holder(text) {
            Some((_, count)) if count > 1 => count as f64,
            _ => (volts.unwrap_or(least) / cell / 1.15).ceil().max(1.0),
        };
        return cell * count;
    }
    if let Some(volts) = volts {
        return volts;
    }
    if least > 0.0 {
        return [5.0, 9.0, 12.0, 24.0, 48.0].into_iter().find(|&v| v >= least).unwrap_or(least);
    }
    if has_amplifiers {
        12.0
    } else if entry.is_some() && !called(&["VDD", "3V"]) || called(&["VBUS", "VUSB", "VCC", "VIN"])
    {
        5.0
    } else {
        3.3
    }
}

/// Rails that something takes power from, whether or not they are called supplies.
pub(crate) fn wanted(b: &Builder, rails: &Rails) -> (BTreeSet<u32>, BTreeSet<u32>) {
    let v = &b.view;
    let (mut all, mut before) = (BTreeSet::new(), BTreeSet::new());
    let mut add = |end: End, is_before: bool| {
        let is_upper = |n: &NetId| v.roles.kind(*n) != NetKind::Ground && !v.is_low(*n);
        if let Some(net) = end.net(v).filter(is_upper) {
            all.insert(rails.of(net));
            if is_before {
                before.insert(rails.of(net));
            }
        }
    };
    for e in &b.elements {
        match e.does {
            Does::Load { .. } => e.ends.iter().for_each(|&end| add(end, false)),
            Does::Linear { .. } | Does::Switching { .. } | Does::Switch { .. } => {
                add(e.ends[0], true)
            }
            Does::Amplifier | Does::Comparator { .. } => {
                e.ends[3..].iter().for_each(|&end| add(end, false))
            }
            _ => {}
        }
    }
    for (i, _) in v.board.nets.iter().enumerate() {
        let net = NetId(i as u32);
        if is_supply(v, net) && v.on(net).len() >= 2 {
            add(End::Net(net), false);
        }
    }
    (all, before)
}

impl Builder<'_> {
    /// Where power comes into a board without chips, such as one with a lamp and its resistor. No
    /// supply is found there, as nothing says that it takes one.
    fn only_way_in(&self, rails: &Rails, entries: &[bool]) -> Option<PadRef> {
        let v = &self.view;
        let parts = (0..entries.len() as u32).filter(|&p| !v.is_absent(p));
        let is_chip = |p: u32| matches!(v.part_kind(p), Kind::Chip | Kind::Regulator);
        if parts.clone().any(|p| is_chip(p) && !v.is_plug(p)) {
            return None;
        }
        let ways = parts.filter(|&p| entries[p as usize] && v.ground(p) != End::Ground);
        let is_upper = |r: &PadRef| {
            v.kind(*r) != NetKind::Ground && !v.is_low(v.net(*r)) && v.on(v.net(*r)).len() >= 2
        };
        let rank = |r: PadRef| {
            let name = v.net_name(v.net(r)).to_uppercase();
            let is_supply = rails.volts(v.net(r)).is_some()
                || ecad_intent::volts(&name).is_some()
                || is_called(&name, &["VCC", "VDD", "VDC", "V+"]);
            rank(v, r) + if is_supply { 3 } else { 0 }
        };
        let pads = ways.flat_map(|p| v.pads(p)).filter(is_upper).map(|r| (rank(r), r));
        // The first of the best.
        pads.filter(|p| p.0 >= 5).reduce(|a, b| if b.0 > a.0 { b } else { a }).map(|p| p.1)
    }

    /// Connects power at a pad of a connector or battery.
    fn feed(&mut self, rails: &mut Rails, inputs: &mut Vec<Input>, r: PadRef) {
        let v = self.view;
        let rail = rails.of(v.net(r));
        let about = v.about(r.part);
        let told = rails.volts[rail as usize].or_else(|| {
            (about.contains("USB") && is_called(&v.pin(r), &["VBUS", "VCC", "V+"])).then_some(5.0)
        });
        let volts =
            told.unwrap_or_else(|| guess(self, rails, rail, Some((v.part(r.part).kind, &about))));
        rails.learn(v.net(r), volts);
        let element = self.elements.len();
        let is_battery = v.part(r.part).kind == Kind::Battery || is_cell(&v, r);
        let is_mains = behind(self, rails, rail).is_mains;
        let ohms = match (is_battery, is_mains) {
            (true, _) => CELL,
            (_, true) => WIRES,
            _ => CABLE,
        };
        self.add(r.part, Does::Source { volts, ohms }, [End::Pad(r), v.ground(r.part)]);
        let (net, part) = (rails.main(&v, rail), Some(r.part));
        let cells = if is_battery && battery_volts(&about) == USUAL {
            (volts / USUAL).round().max(1.0) as u32
        } else {
            0
        };
        inputs.push(Input { element, net, part, volts, is_guess: told.is_none(), cells, is_mains });
    }

    /// Connects power at every connector that seems to bring it. `is_last`: whatever still has none
    /// gets it out of nowhere.
    pub fn inputs(&mut self, rails: &mut Rails, inputs: &mut Vec<Input>, is_last: bool) {
        let v = self.view;
        let mut fed: BTreeSet<u32> = BTreeSet::new();
        // Whatever a regulator makes has power, once it is found out how.
        for e in &self.elements {
            let out = match e.does {
                Does::Linear { .. } | Does::Switching { .. } | Does::Switch { .. } => e.ends[1],
                Does::Source { .. } => e.ends[0],
                _ => continue,
            };
            fed.extend(out.net(&v).map(|n| rails.of(n)));
        }
        // And what one makes that is off has none.
        fed.extend(self.off.iter().map(|&(_, n)| rails.of(n)));
        let made = fed.clone();
        let (all, before) = wanted(self, rails);
        // Bipolar transistors and resistors rather belong to signals.
        let brings = |e: &&Element| match e.does {
            Does::Resistor { ohms } => !(10.0..=PASSES).contains(&ohms),
            _ => !matches!(e.does, Does::Bipolar { .. }),
        };
        let ways: Vec<_> =
            self.elements.iter().filter(brings).filter_map(|e| passes(self, rails, e)).collect();
        // Modules take power through their connectors, but bring none.
        let takes = |part: u32| {
            self.elements.iter().any(|e| e.part == part && !matches!(e.does, Does::Source { .. }))
        };
        let entries: Vec<bool> =
            (0..self.parts.len() as u32).map(|p| v.is_entry(p) && !takes(p)).collect();
        loop {
            spread(self, rails, &mut fed);
            let mut best: Option<(u32, PadRef, u32)> = None;
            let least = if is_last { 1 } else { 3 };
            for &goal in all.iter().filter(|r| !fed.contains(r)) {
                for rail in upstream(&ways, goal) {
                    for &net in &rails.nets[rail as usize] {
                        for &r in v.on(net).iter().filter(|r| entries[r.part as usize]) {
                            let rank = rank(&v, r);
                            let is_enough = rank >= least || before.contains(&rail);
                            if is_enough && best.is_none_or(|b| rank > b.2) {
                                best = Some((rail, r, rank));
                            }
                        }
                    }
                }
            }
            // A connector that brings power brings all the supplies at its pins.
            let more = all.iter().find_map(|&rail| {
                let mut nets = rails.nets[rail as usize].iter();
                let is_open = rails.volts[rail as usize].is_some()
                    && !made.contains(&rail)
                    && !inputs.iter().any(|i| rails.of(i.net) == rail);
                let used = |r: &&PadRef| inputs.iter().any(|i| i.part == Some(r.part));
                let pad = nets.find_map(|&net| v.on(net).iter().find(used).copied())?;
                is_open.then_some((rail, pad, 9))
            });
            let Some((rail, r, _)) = best.or(more) else { break };
            self.feed(rails, inputs, r);
            fed.insert(rail);
        }
        if !is_last {
            return;
        }
        let is_dead = inputs.is_empty() && made.is_empty();
        if let Some(r) = is_dead.then(|| self.only_way_in(rails, &entries)).flatten() {
            if let Some(volts) = ecad_intent::volts(v.net_name(v.net(r))) {
                rails.learn(v.net(r), volts);
            }
            self.feed(rails, inputs, r);
            fed.insert(rails.of(v.net(r)));
            spread(self, rails, &mut fed);
        }
        let used: BTreeSet<u32> = self
            .elements
            .iter()
            .filter(|e| !matches!(e.does, Does::Capacitor { .. }))
            .flat_map(|e| e.ends.iter().filter_map(|end| end.net(&v)))
            .map(|net| rails.of(net))
            .collect();
        for rail in all {
            if fed.contains(&rail) || !used.contains(&rail) {
                continue;
            }
            let net = rails.main(&v, rail);
            let told = rails.volts[rail as usize];
            let volts = told.unwrap_or_else(|| guess(self, rails, rail, None));
            rails.learn(net, volts);
            let element = self.elements.len();
            self.add(NOBODY, Does::Source { volts, ohms: CABLE }, [End::Net(net), End::Ground]);
            inputs.push(Input {
                element,
                net,
                part: None,
                volts,
                is_guess: told.is_none(),
                cells: 0,
                is_mains: behind(self, rails, rail).is_mains,
            });
            fed.insert(rail);
            spread(self, rails, &mut fed);
        }
    }
}

/// The part of an element that belongs to none.
pub(crate) const NOBODY: u32 = u32::MAX;

#[cfg(test)]
mod tests {
    use super::holder;

    #[test]
    fn reads_holders() {
        assert_eq!(holder("BATTERY:BATTERYHOLDER_KEYSTONE_2462_2XAA"), Some((1.5, 2)));
        assert_eq!(holder("BATTERYHOLDER_KEYSTONE_3034_1X20MM"), None);
        assert_eq!(holder("BATTERYHOLDER_KEYSTONE_3000_1X12MM CR2032"), None);
        assert_eq!(holder("BATTERYHOLDER_KEYSTONE_1060_1X2032"), Some((3.0, 1)));
        assert_eq!(holder("BATTERYHOLDER_KEYSTONE_1042_1X18650"), Some((super::USUAL, 1)));
        assert_eq!(holder("JST_XH_1X02"), None);
    }
}
