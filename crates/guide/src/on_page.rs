//! What a schematic still needs before a board can be made from it.

use crate::tip::{Basis, Fix, Level, Mark, Tip};
use ecad_geom::{Pt, format_mm};
use ecad_schematic::{Component, Design, Item, Net, Nets, Node, PinKind, Power, unescape};
use std::collections::HashMap;

/// More tips of one kind than this say the same thing over and over.
const MOST: usize = 200;

/// Whether this is the only pin on its net, with nothing that says it is meant to be.
pub fn is_open_pin(net: &Net) -> Option<&Node> {
    let mut nodes = net.nodes.iter();
    let first = nodes.next()?;
    let is_alone = nodes.all(|n| n.reference == first.reference && n.pin == first.pin);
    let is_free = matches!(first.kind, PinKind::NoConnect | PinKind::Free);
    (is_alone && !is_free && !first.no_connect && net.members.is_empty()).then_some(first)
}

/// Where the pins of parts are, by reference and number.
struct Places<'a> {
    design: &'a Design,
    pins: HashMap<(&'a str, String), (usize, Pt)>,
}

impl<'a> Places<'a> {
    fn new(design: &'a Design) -> Places<'a> {
        let mut pins = HashMap::new();
        for (i, part) in design.parts.iter().enumerate() {
            for p in design.pins(part) {
                let pad = design.pad(part, &p.pin.number);
                pins.entry((part.reference.as_str(), pad)).or_insert((i, p.at));
            }
        }
        Places { design, pins }
    }

    fn of(&self, n: &Node) -> Option<(usize, Pt)> {
        self.pins.get(&(n.reference.as_str(), n.pin.clone())).copied()
    }

    /// The values of the power symbols on a net.
    fn powers<'b>(&'b self, net: &'b Net) -> impl Iterator<Item = &'b str> {
        net.items.iter().filter_map(|(_, item)| {
            let Item::Pin { part, .. } = *item else { return None };
            let part = &self.design.parts[part as usize];
            let lib = self.design.page(part.sheet).lib(self.design.symbol(part))?;
            (lib.power != Power::No).then_some(part.value.as_str())
        })
    }

    /// Somebody says that power comes in here.
    fn is_flagged(&self, net: &Net) -> bool {
        self.powers(net).any(|v| v == "PWR_FLAG")
    }

    fn has_power_symbol(&self, net: &Net) -> bool {
        self.powers(net).any(|v| v != "PWR_FLAG")
    }

    /// Points a tip at a pin.
    fn point(&self, tip: Tip, n: &Node) -> Tip {
        let Some((part, at)) = self.of(n) else { return tip };
        let part = &self.design.parts[part];
        tip.about([self.design.symbol(part).node]).on_sheet(part.sheet).at(at)
    }
}

/// `pin 3 (CV)`, or without a name that says nothing.
fn pin_words(n: &Node) -> String {
    let name = unescape(&n.name);
    let says = name != n.pin && name.chars().any(char::is_alphabetic) && !name.starts_with("Pin_");
    if says { format!("{} ({name})", n.pin) } else { n.pin.clone() }
}

/// The name people call a net by.
pub(crate) fn short(net: &str) -> String {
    let name = unescape(net);
    name.rsplit('/').next().unwrap_or(&name).to_owned()
}

pub(crate) fn open_points(design: &Design, nets: &Nets) -> Vec<Tip> {
    let places = Places::new(design);
    let mut tips = unnamed(design);
    tips.extend(nets.all.iter().filter_map(|n| fight(n, &places)));
    tips.extend(nets.all.iter().filter_map(|n| unfed(n, nets, &places)));
    let open = nets.all.iter().filter_map(is_open_pin);
    tips.extend(open.take(MOST).map(|n| open_pin(n, &places)));
    tips.extend(bridged(design, nets));
    tips.extend(without_value(design));
    tips
}

fn open_pin(n: &Node, places: &Places) -> Tip {
    let title = format!("Pin {} of {} is open", pin_words(n), n.reference);
    let says = "Nothing is connected to it. Draw a wire to it, or mark it as unused if that is \
                what you want.";
    let tip = Tip::new("open-pin", Level::Problem, title).says(says).lesson("open-pin");
    let mut tip = places.point(tip, n);
    if let (Some(at), Some(sheet)) = (tip.at, tip.sheet) {
        let mark = format!("(no_connect (at {} {}))", format_mm(at.x), format_mm(at.y));
        let page = places.design.sheets[sheet].page;
        let fix = Fix::page("Mark as unused", page, move |e| e.add(&mark).map(drop));
        tip = tip.fix(fix.with_ghost(vec![Mark::point(at)]));
    }
    tip
}

/// Two outputs on one net work against each other.
fn fight(net: &Net, places: &Places) -> Option<Tip> {
    let strong = |n: &&Node| matches!(n.kind, PinKind::Output | PinKind::PowerOut);
    let mut out = net.nodes.iter().filter(strong);
    let first = out.next()?;
    // Several pins of one part may well be joined, such as those of a regulator.
    let second = out.find(|n| n.reference != first.reference)?;
    let title = format!("Two outputs meet on {}", short(&net.name));
    let says = format!(
        "{} and {} both drive this net. When one says high and the other low, a large current \
         flows between them.",
        first.reference, second.reference
    );
    let tip = Tip::new("two-outputs", Level::Problem, title).says(says).lesson("outputs");
    Some(places.point(tip, first))
}

/// A supply that parts take from, but nothing gives to.
fn unfed(net: &Net, nets: &Nets, places: &Places) -> Option<Tip> {
    let taker = net.nodes.iter().find(|n| n.kind == PinKind::PowerIn)?;
    if net.nodes.iter().any(|n| n.no_connect) || is_open_pin(net).is_some() {
        // It is not used, or an open pin, which says more.
        return None;
    }
    // Anything but a capacitor or resistor may bring power in: a connector, a battery, a coil.
    let is_kind = |n: &Node, stem| is_stem(&n.reference, stem);
    let gives = |n: &Node| {
        let only_helps = is_kind(n, "C") || is_kind(n, "R");
        n.kind == PinKind::PowerOut || (n.kind != PinKind::PowerIn && !only_helps)
    };
    if places.is_flagged(net) || net.nodes.iter().any(gives) {
        return None;
    }
    // Small currents are often taken through a resistor, from a net that is a supply itself. Any
    // other net at a resistor is a signal that is only pulled up.
    let is_supply = |n: &Net| {
        let is_one = places.has_power_symbol(n) || n.nodes.iter().any(|n| n.kind == PinKind::PowerIn);
        places.is_flagged(n) || (is_one && n.nodes.iter().any(gives))
    };
    let beyond = |r: &Node| {
        let is_other = |n: &Node| n.reference == r.reference && n.pin != r.pin;
        nets.all.iter().filter(|n| !std::ptr::eq(*n, net)).find(|n| n.nodes.iter().any(is_other))
    };
    if net.nodes.iter().filter(|n| is_kind(n, "R")).filter_map(beyond).any(is_supply) {
        return None;
    }
    let name = short(&net.name);
    let title = format!("Nothing feeds {name}");
    let says = format!(
        "{} takes power from {name}, but no connector, battery or regulator is on this net.",
        taker.reference
    );
    let tip = Tip::new("no-supply", Level::Problem, title).says(says).lesson("power");
    Some(places.point(tip, taker))
}

/// Parts that do nothing, as all of their pins are on one net. A wire that runs over another one
/// leads to this.
fn bridged(design: &Design, nets: &Nets) -> Vec<Tip> {
    let places = Places::new(design);
    let mut pins: HashMap<&str, usize> = HashMap::new();
    for (reference, _) in places.pins.keys() {
        *pins.entry(reference).or_default() += 1;
    }
    let tip = |net: &Net| {
        let two = |n: &&Node| {
            let is_kind = ["R", "C", "L", "D"].iter().any(|stem| is_stem(&n.reference, stem));
            is_kind && pins.get(n.reference.as_str()) == Some(&2)
        };
        let mut seen: HashMap<&str, &Node> = HashMap::new();
        let mut found = Vec::new();
        for n in net.nodes.iter().filter(two) {
            if seen.insert(&n.reference, n).is_some_and(|first| first.pin != n.pin) {
                let title = format!("{} is bridged", n.reference);
                let says = "Both of its pins are on the same net, so no current goes through it. \
                            Look for a wire that touches another one.";
                let tip = Tip::new("bridged", Level::Advice, title).says(says).lesson("net");
                found.push(places.point(tip, n));
            }
        }
        found
    };
    nets.all.iter().flat_map(tip).take(MOST).collect()
}

/// Whether a reference is these letters and a number.
fn is_stem(reference: &str, stem: &str) -> bool {
    let rest = reference.strip_prefix(stem);
    rest.is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit() || c == '?'))
}

/// References that are missing, or that two parts have.
fn unnamed(design: &Design) -> Vec<Tip> {
    let mut seen: HashMap<(&str, u32), usize> = HashMap::new();
    let mut tips = Vec::new();
    for (i, part) in design.parts.iter().enumerate() {
        if part.reference.starts_with('#') {
            continue;
        }
        let page = design.page(part.sheet);
        let symbol = design.symbol(part);
        let units = page.lib(symbol).map_or(1, |l| l.units);
        let unit = if units > 1 { part.unit } else { 0 };
        let point = |tip: Tip| tip.about([symbol.node]).on_sheet(part.sheet).lesson("reference");
        if part.reference.ends_with('?') || part.reference.is_empty() {
            let title = format!("{} has no number yet", part.reference);
            let tip = Tip::new("no-reference", Level::Problem, title);
            tips.push(point(tip.says("The board finds each part by its name, such as R1.")));
        } else if let Some(first) = seen.insert((&part.reference, unit), i) {
            // The same symbol on a sheet that is used twice is meant to be there twice, but
            // under two names.
            if first != i {
                let title = format!("Two parts are called {}", part.reference);
                let tip = Tip::new("same-reference", Level::Problem, title);
                tips.push(point(tip.says("Each part needs a name of its own. Rename one with E.")));
            }
        }
    }
    tips.truncate(MOST);
    tips
}

/// Resistors and the like that nobody has given a value.
fn without_value(design: &Design) -> Vec<Tip> {
    let lacks = |part: &&ecad_schematic::Part| {
        let known = [("R", "resistor"), ("C", "capacitor"), ("L", "inductor")];
        let symbol = design.symbol(part);
        let name = symbol.lib_id.rsplit(':').next().unwrap_or("");
        let is_kind = known.iter().any(|(stem, _)| is_stem(&part.reference, stem));
        let value = part.value.trim();
        let is_power = design.page(part.sheet).lib(symbol).is_some_and(|l| l.power != Power::No);
        is_kind && !is_power && (value.is_empty() || value == "~" || value == name)
    };
    let tip = |part: &ecad_schematic::Part| {
        let example = match part.reference.as_bytes().first() {
            Some(b'C') => "100n",
            Some(b'L') => "10u",
            _ => "10k",
        };
        let says = format!("Select it and press V to type one, such as {example}.");
        Tip::new("no-value", Level::Advice, format!("{} has no value yet", part.reference))
            .says(says)
            .lesson("value")
            .about([design.symbol(part).node])
            .on_sheet(part.sheet)
    };
    design.parts.iter().filter(lacks).take(MOST).map(tip).collect()
}

/// Parts without a footprint cannot be on the board.
pub(crate) fn without_footprint<'a>(
    design: &Design,
    components: impl Iterator<Item = &'a Component>,
) -> Vec<Tip> {
    let missing = components.filter(|c| c.footprint.is_empty() && !c.dnp);
    let tip = |c: &Component| {
        let part = &design.parts[c.part];
        let says = "The footprint is the copper and outline that the part gets on the board. \
                    Select the part and press Shift P to choose one.";
        Tip::new("no-footprint", Level::Problem, format!("{} has no footprint", c.reference))
            .says(says)
            .basis(Basis::Fact)
            .lesson("footprint")
            .about([design.symbol(part).node])
            .on_sheet(part.sheet)
    };
    missing.take(MOST).map(tip).collect()
}
