//! Which pins may be on a net together, and whether something drives those that need it.

use crate::describe::kind_name;
use crate::facts::{Fact, Pin};
use crate::report::Report;
use crate::{Kind, Severity};
use ecad_schematic::*;
use std::collections::{BTreeMap, HashMap};

pub fn check(r: &mut Report) {
    nets(r);
    ground(r);
    shared_pins(r);
    same_numbers(r);
    hidden_power(r);
    stacked(r);
}

#[derive(Clone, Copy)]
struct OnNet<'f, 'a> {
    sheet: usize,
    fact: &'f Fact<'a>,
    pin: &'f Pin<'a>,
}

#[derive(Default)]
struct Net<'f, 'a> {
    pins: Vec<OnNet<'f, 'a>>,
    no_connect: bool,
}

/// How much KiCad wants to report a pin of this type rather than the other one.
fn weight(kind: PinKind) -> i32 {
    match kind {
        PinKind::Free => 11,
        PinKind::Unspecified => 10,
        PinKind::Passive => 9,
        PinKind::OpenCollector => 8,
        PinKind::OpenEmitter => 7,
        PinKind::Input => 6,
        PinKind::TriState => 5,
        PinKind::Bidirectional => 4,
        PinKind::Output => 3,
        PinKind::PowerIn => 2,
        PinKind::PowerOut => 1,
        PinKind::NoConnect => 0,
    }
}

fn nets(r: &mut Report) {
    let facts = r.facts;
    let design = facts.design;
    let mut nets: BTreeMap<usize, Net> = BTreeMap::new();
    for isle in facts.isles.iter().filter(|i| facts.is_connected(i)) {
        let net = nets.entry(isle.whole).or_default();
        net.no_connect |= isle.island.has_mark;
        for fact in facts.facts_of(isle) {
            if let Some(pin) = fact.pin() {
                net.no_connect |= pin.place.kind == PinKind::NoConnect;
                net.pins.push(OnNet { sheet: isle.sheet, fact, pin });
            }
        }
    }
    for net in nets.values_mut() {
        net.pins.sort_by(|a, b| {
            let (p, q) = (&design.parts[a.pin.part], &design.parts[b.pin.part]);
            let path = |o: &OnNet| {
                let path = &design.sheets[o.sheet].path;
                (path.matches('/').count(), path)
            };
            natural_order(&p.reference, &q.reference)
                .then_with(|| natural_order(&a.pin.place.pin.number, &b.pin.place.pin.number))
                .then_with(|| path(a).cmp(&path(b)))
                .then_with(|| a.fact.uuid.cmp(&b.fact.uuid))
        });
        conflicts(r, &net.pins);
        undriven(r, net);
    }
}

/// Pins of one part that are drawn on top of each other.
fn is_stacked(a: &OnNet, b: &OnNet) -> bool {
    let quiet = |p: &OnNet| matches!(p.pin.place.kind, PinKind::Passive | PinKind::Free);
    let (p, q) = (&a.pin.place, &b.pin.place);
    a.pin.part == b.pin.part
        && p.at == q.at
        && p.name == q.name
        && (p.kind == q.kind || quiet(a) || quiet(b))
}

fn conflicts(r: &mut Report, pins: &[OnNet]) {
    if !r.wants(Kind::PinToPin) {
        return;
    }
    let mut left: Vec<(usize, usize, Severity)> = Vec::new();
    let mut involved = vec![false; pins.len()];
    for (i, a) in pins.iter().enumerate() {
        for (j, b) in pins.iter().enumerate().skip(i + 1) {
            let bad = r.settings.between(a.pin.place.kind, b.pin.place.kind);
            if bad != Severity::Ignore && !is_stacked(a, b) {
                left.push((i, j, bad));
                involved[i] = true;
                involved[j] = true;
            }
        }
    }
    // Every pin is reported once, together with the nearest one that it does not go with.
    let mut order: Vec<usize> = (0..pins.len()).filter(|&i| involved[i]).collect();
    order.sort_by_key(|&i| -weight(pins[i].pin.place.kind));
    for i in order {
        let own = pins[i];
        let mut nearest: Option<(usize, Severity)> = None;
        let mut distance: Option<f64> = None;
        left.retain(|&(a, b, bad)| {
            if a != i && b != i {
                return true;
            }
            let other = if a == i { b } else { a };
            if pins[other].sheet != own.sheet {
                if distance.is_none() {
                    nearest = Some((other, bad));
                }
                return false;
            }
            let (p, q) = (own.fact.at, pins[other].fact.at);
            let d = ((p.x - q.x) as f64).hypot((p.y - q.y) as f64);
            if distance.is_none_or(|best| d < best) {
                distance = Some(d);
                nearest = Some((other, bad));
            }
            false
        });
        let Some((other, bad)) = nearest else { continue };
        let other = &pins[other];
        let message = format!(
            "Pins of type {} and {} are connected",
            kind_name(own.pin.place.kind),
            kind_name(other.pin.place.kind)
        );
        let items = vec![r.item(own.sheet, own.fact), r.item(other.sheet, other.fact)];
        r.rate(Kind::PinToPin, bad, message, own.sheet, own.fact.at, items);
    }
}

fn undriven(r: &mut Report, net: &Net) {
    let is_power = |p: &OnNet| p.pin.place.kind == PinKind::PowerIn;
    let has_power = net.pins.iter().any(is_power);
    let drives = |p: &OnNet| match p.pin.place.kind {
        PinKind::PowerOut => true,
        PinKind::Output | PinKind::Passive | PinKind::TriState | PinKind::Bidirectional => {
            !has_power
        }
        _ => false,
    };
    if net.no_connect || net.pins.iter().any(drives) {
        return;
    }
    let mut chosen: Option<&OnNet> = None;
    let needs = |p: &&OnNet| matches!(p.pin.place.kind, PinKind::Input | PinKind::PowerIn);
    for p in net.pins.iter().filter(needs) {
        let is_better = chosen.is_none_or(|c| {
            (c.pin.is_hidden() && !p.pin.is_hidden())
                || (has_power != is_power(c) && has_power == is_power(p))
        });
        if is_better {
            chosen = Some(p);
        }
    }
    if has_power {
        chosen = net.pins.iter().find(|p| is_power(p));
    }
    if let Some(p) = chosen {
        let kind = if has_power { Kind::PowerPinNotDriven } else { Kind::PinNotDriven };
        r.add(kind, p.sheet, p.fact.at, vec![r.item(p.sheet, p.fact)]);
    }
}

fn is_ground(name: &str) -> bool {
    let name = name.to_uppercase();
    name.contains("GND") || name.starts_with("EARTH_") || matches!(&*name, "EARTH" | "VSS" | "VSSA")
}

/// If one pin of a part is on ground, those that are called so should be too.
fn ground(r: &mut Report) {
    if !r.wants(Kind::GroundPinNotGround) {
        return;
    }
    let facts = r.facts;
    for (sheet, on) in facts.sheets.iter().enumerate() {
        let mut parts: BTreeMap<usize, (bool, Vec<&Fact>)> = BTreeMap::new();
        for (i, f) in on.items.iter().enumerate() {
            let Some(p) = f.pin() else { continue };
            if !matches!(p.place.kind, PinKind::PowerIn | PinKind::PowerOut) {
                continue;
            }
            // The name without the sheets.
            let net = facts.net(sheet, i).unwrap_or("");
            let on_ground = is_ground(net.rsplit('/').next().unwrap_or(net));
            let (has_ground, others) = parts.entry(p.part).or_default();
            *has_ground |= on_ground;
            if is_ground(p.place.name) && !on_ground {
                others.push(f);
            }
        }
        for f in parts.into_values().filter(|(has, _)| *has).flat_map(|(_, others)| others) {
            let name = f.pin().map_or("", |p| p.place.name);
            let message = format!("Pin {name} not connected to ground net");
            r.say(Kind::GroundPinNotGround, message, sheet, f.at, vec![r.item(sheet, f)]);
        }
    }
}

/// Pins that all units of a part have must be on the same net everywhere.
fn shared_pins(r: &mut Report) {
    if !r.wants(Kind::DifferentUnitNet) {
        return;
    }
    let facts = r.facts;
    let design = facts.design;
    let mut pins: BTreeMap<(&str, &str), Vec<(&str, usize, &Fact)>> = BTreeMap::new();
    for (sheet, on) in facts.sheets.iter().enumerate() {
        for (i, f) in on.items.iter().enumerate() {
            let Some(p) = f.pin() else { continue };
            let part = &design.parts[p.part];
            let lib = design.page(sheet).lib(design.symbol(part));
            if lib.is_none_or(|l| l.units < 2) {
                continue;
            }
            if let Some(net) = facts.net(sheet, i) {
                pins.entry((&part.reference, &p.place.pin.number))
                    .or_default()
                    .push((net, sheet, f));
            }
        }
    }
    for ((_, number), mut pins) in pins {
        pins.sort_by(|a, b| {
            let path =
                |s: usize| (design.sheets[s].path.matches('/').count(), &design.sheets[s].path);
            (a.0, &a.2.uuid, path(a.1)).cmp(&(b.0, &b.2.uuid, path(b.1)))
        });
        let (first_net, first_sheet, first) = pins[0];
        let Some(&(net, sheet, other)) = pins.iter().find(|p| p.0 != first_net) else { continue };
        let message = format!("Pin {number} is connected to both {net} and {first_net}");
        let items = vec![r.item(sheet, other), r.item(first_sheet, first)];
        r.say(Kind::DifferentUnitNet, message, sheet, other.at, items);
    }
}

/// Pins of a symbol with the same number must be on the same net.
fn same_numbers(r: &mut Report) {
    if !r.wants(Kind::DuplicatePins) {
        return;
    }
    let facts = r.facts;
    let design = facts.design;
    for (part, p) in design.parts.iter().enumerate() {
        let lib = design.page(p.sheet).lib(design.symbol(p));
        if lib.is_none_or(|l| l.same_number_joined) {
            continue;
        }
        let on = &facts.sheets[p.sheet];
        let mut by_number: BTreeMap<&str, Vec<(usize, &str)>> = BTreeMap::new();
        for place in design.pins(p) {
            let item = Item::Pin { part: part as u32, pin: place.index as u32 };
            let Some(&i) = on.place.get(&item) else { continue };
            let net = facts.net(p.sheet, i).unwrap_or("");
            by_number.entry(&place.pin.number).or_default().push((i, net));
        }
        for (number, pins) in by_number {
            let Some(other) = pins.iter().find(|q| q.1 != pins[0].1) else { continue };
            let shown =
                |net: &str| if net.is_empty() { "<no net>".to_owned() } else { net.to_owned() };
            let message = format!(
                "Pin {number} on symbol '{}' is connected to different nets: {} and {}",
                p.reference,
                shown(pins[0].1),
                shown(pins[1].1)
            );
            let (a, b) = (&on.items[pins[0].0], &on.items[other.0]);
            let items = vec![r.item(p.sheet, a), r.item(p.sheet, b)];
            r.say(Kind::DuplicatePins, message, p.sheet, a.at, items);
        }
    }
}

/// Hidden power pins connect by their name. With a wire they do so twice.
fn hidden_power(r: &mut Report) {
    if !r.wants(Kind::WiredImplicitPower) {
        return;
    }
    let facts = r.facts;
    for (sheet, on) in facts.sheets.iter().enumerate() {
        let mut groups: HashMap<usize, ()> = HashMap::new();
        for (i, f) in on.items.iter().enumerate() {
            let Some(p) = f.pin() else { continue };
            let is_hidden = p.power == Power::Global && p.is_hidden() && !p.on_power_symbol;
            if !is_hidden || !facts.isles[on.isle[i]].island.has_wire {
                continue;
            }
            if groups.insert(p.group, ()).is_none() {
                r.add(Kind::WiredImplicitPower, sheet, f.at, vec![r.item(sheet, f)]);
            }
        }
    }
}

/// Numbers that look like `[1-3]` but cannot be read so.
fn stacked(r: &mut Report) {
    let facts = r.facts;
    for (sheet, on) in facts.sheets.iter().enumerate() {
        for f in &on.items {
            let Some(p) = f.pin() else { continue };
            let number = &p.place.pin.number;
            if number.contains(['[', ']']) && stacked_numbers(number)[..] == [number.clone()] {
                r.add(Kind::StackedPinName, sheet, f.at, vec![r.item(sheet, f)]);
            }
        }
    }
}
