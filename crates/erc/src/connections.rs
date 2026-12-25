//! What touches and must not, and what should touch and does not.

use crate::facts::{Fact, Isle, Pin, What};
use crate::report::Report;
use crate::{Involved, Kind};
use ecad_geom::Pt;
use ecad_schematic::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub fn check(r: &mut Report) {
    several_names(r);
    wire_ends(r);
    floating_wires(r);
    buses(r);
    bus_entries(r);
    forbidden_contacts(r);
    no_connect_marks(r);
    open_pins(r);
}

fn several_names(r: &mut Report) {
    if !r.wants(Kind::MultipleNetNames) {
        return;
    }
    let facts = r.facts;
    for isle in facts.reported() {
        let Some(&first) = isle.names.first() else { continue };
        let strong =
            |d: &&&Driver| d.strength >= Strength::HierarchicalLabel && d.name != first.name;
        if first.strength < Strength::HierarchicalLabel {
            continue;
        }
        let Some(second) = isle.names.iter().find(strong) else { continue };
        let (Some(a), Some(b)) =
            (facts.fact(isle.sheet, first.item), facts.fact(isle.sheet, second.item))
        else {
            continue;
        };
        let message = format!(
            "Both {} and {} are attached to the same items; {} will be used in the netlist",
            first.name, second.name, first.name
        );
        let items = vec![r.item(isle.sheet, a), r.item(isle.sheet, b)];
        r.say(Kind::MultipleNetNames, message, isle.sheet, b.at, items);
    }
}

fn wire_ends(r: &mut Report) {
    let kind = Kind::UnconnectedWireEndpoint;
    if !r.wants(kind) {
        return;
    }
    let facts = r.facts;
    for isle in facts.reported() {
        for f in facts.facts_of(isle) {
            let (from, to, message) = match f.what {
                What::Line(l) if !l.is_bus => (l.from, l.to, "Unconnected wire endpoint"),
                What::BusEntry(e) => (e.from, e.to, "Unconnected wire to bus entry"),
                _ => continue,
            };
            if f.open & 1 != 0 {
                r.say(kind, message, isle.sheet, from, vec![r.item(isle.sheet, f)]);
            }
            if f.open & 2 != 0 && !(f.open & 1 != 0 && from == to) {
                r.say(kind, message, isle.sheet, to, vec![r.item(isle.sheet, f)]);
            }
        }
    }
}

fn floating_wires(r: &mut Report) {
    if !r.wants(Kind::WireDangling) {
        return;
    }
    let facts = r.facts;
    for isle in facts.isles.iter().filter(|i| i.names.is_empty()) {
        let is_wire = |f: &&Fact| f.is_wire() || matches!(f.what, What::BusEntry(_));
        let wires: Vec<&Fact> = facts.facts_of(isle).filter(is_wire).take(4).collect();
        if let Some(first) = wires.first() {
            let items = wires.iter().map(|w| r.item(isle.sheet, w)).collect();
            r.add(Kind::WireDangling, isle.sheet, first.at, items);
        }
    }
}

fn buses(r: &mut Report) {
    let facts = r.facts;
    let known = &facts.wiring.buses;
    for isle in facts.reported() {
        // Names that are those of buses, and labels that are not.
        let bus_names: Vec<(&Driver, &Bus)> =
            isle.names.iter().filter_map(|d| Some((*d, known.get(&d.name)?))).collect();
        let is_text = |d: &&&Driver| matches!(d.item, Item::Label(_) | Item::SheetPin { .. });
        let labels = isle.names.iter().filter(is_text);
        let (bus_label, net_label) =
            labels.fold((false, false), |(b, n), d| match known.contains_key(&d.name) {
                true => (true, n),
                false => (b, true),
            });
        let island = isle.island;
        let mixed = (island.has_wire && (island.has_bus || isle.is_bus))
            || (island.has_bus && !isle.is_bus)
            || ((island.has_wire || net_label) && bus_label)
            || (island.has_bus && net_label);
        if mixed && r.wants(Kind::BusToNetConflict) {
            bus_with_net(r, isle, &bus_names);
        }
        if !r.wants(Kind::BusToBusConflict) {
            continue;
        }
        let item = |d: &Driver| facts.fact(isle.sheet, d.item);
        if let Some((first, bus)) = bus_names.first()
            && let Some((second, _)) = bus_names.iter().find(|(_, b)| b.is_vector != bus.is_vector)
            && let (Some(a), Some(b)) = (item(first), item(second))
        {
            let items = vec![r.item(isle.sheet, a), r.item(isle.sheet, b)];
            let message = "Bus vector and bus group are graphically connected";
            r.say(Kind::BusToBusConflict, message, isle.sheet, a.at, items);
            continue;
        }
        if !isle.is_bus {
            continue;
        }
        let mut texts = bus_names.iter().filter(|(d, _)| is_text(&d));
        let Some((first, bus)) = texts.next() else { continue };
        let apart = texts.find(|(_, b)| b.members.is_disjoint(&bus.members));
        if let Some((second, _)) = apart
            && let (Some(a), Some(b)) = (item(first), item(second))
        {
            let items = vec![r.item(isle.sheet, a), r.item(isle.sheet, b)];
            r.add(Kind::BusToBusConflict, isle.sheet, a.at, items);
        }
    }
}

fn bus_with_net(r: &mut Report, isle: &Isle, bus_names: &[(&Driver, &Bus)]) {
    let facts = r.facts;
    let (mut net, mut bus) = (None, None);
    for f in facts.facts_of(isle) {
        let is_bus = match f.what {
            What::Line(l) => l.is_bus,
            What::Label(_) | What::SheetPin(_) => bus_names.iter().any(|(d, _)| d.item == f.item),
            _ => continue,
        };
        let slot = if is_bus { &mut bus } else { &mut net };
        slot.get_or_insert(f);
    }
    if let (Some(net), Some(bus)) = (net, bus) {
        let items = vec![r.item(isle.sheet, net), r.item(isle.sheet, bus)];
        r.add(Kind::BusToNetConflict, isle.sheet, net.at, items);
    }
}

fn bus_entries(r: &mut Report) {
    if !r.wants(Kind::NetNotBusMember) {
        return;
    }
    let facts = r.facts;
    let nets = &facts.wiring.nets.all;
    for isle in facts.reported() {
        let mut buses: BTreeMap<usize, usize> = BTreeMap::new();
        let place = &facts.sheets[isle.sheet].place;
        for (entry, bus) in &isle.island.from_bus {
            let (Some(&entry), Some(&bus)) = (place.get(entry), place.get(bus)) else { continue };
            let known = buses.entry(entry).or_insert(bus);
            *known = bus.min(*known);
        }
        let global = isle.names.first().is_none_or(|d| d.strength >= Strength::GlobalPower);
        if isle.is_bus || global {
            continue;
        }
        let Some(net) = nets.get(isle.whole) else { continue };
        for (entry, bus) in buses {
            let of_bus = &facts.isles[facts.sheets[isle.sheet].isle[bus]];
            let Some(whole) = nets.get(of_bus.whole).filter(|_| of_bus.is_bus) else { continue };
            // The bus can know the net by another of its names.
            let called = |i: &usize| facts.isles[*i].island.drivers.iter().map(|d| d.name.as_str());
            let mut names = facts.wholes[&isle.whole].iter().flat_map(called);
            let bus_name = of_bus.names.first().and_then(|d| facts.wiring.buses.get(&d.name));
            if whole.members.contains(&net.name)
                || bus_name.is_some_and(|b| names.any(|n| b.members.contains(n)))
            {
                continue;
            }
            let (entry, bus) =
                (&facts.sheets[isle.sheet].items[entry], &facts.sheets[isle.sheet].items[bus]);
            let message = format!(
                "Net {} is graphically connected to bus {} but is not a member of that bus",
                unescape(&net.name),
                unescape(&whole.name)
            );
            let items = vec![r.item(isle.sheet, entry), r.item(isle.sheet, bus)];
            r.say(Kind::NetNotBusMember, message, isle.sheet, entry.at, items);
        }
    }
}

/// Pins that must stay open, but that something touches.
fn forbidden_contacts(r: &mut Report) {
    let kind = Kind::NoConnectConnected;
    if !r.wants(kind) {
        return;
    }
    let facts = r.facts;
    for sheet in 0..facts.sheets.len() {
        let mut groups: BTreeMap<(i32, i32), [BTreeSet<usize>; 2]> = BTreeMap::new();
        let on = &facts.sheets[sheet];
        for (a, b) in facts.wiring.islands[sheet].iter().flat_map(|i| &i.refused) {
            let (Some(&a), Some(&b)) = (on.place.get(a), on.place.get(b)) else { continue };
            let is_open =
                |i: usize| on.items[i].pin().is_some_and(|p| p.place.kind == PinKind::NoConnect);
            let is_flag = |i: usize| on.items[i].pin().is_some_and(Pin::is_flag);
            if is_open(a) == is_open(b) || is_flag(a) || is_flag(b) {
                continue;
            }
            let (pin, other) = if is_open(a) { (a, b) } else { (b, a) };
            if matches!(on.items[other].what, What::NoConnect) {
                continue;
            }
            let at = on.items[pin].at;
            let [pins, others] = groups.entry((at.x, at.y)).or_default();
            pins.insert(pin);
            others.insert(other);
        }
        for ((x, y), [pins, others]) in groups {
            let pins = pins.into_iter().take(3);
            let items: Vec<usize> = pins.chain(others).take(4).collect();
            let items = items.into_iter().map(|i| r.item(sheet, &on.items[i])).collect();
            r.say(kind, "Pin with 'no connection' type is connected", sheet, Pt { x, y }, items);
        }
    }
}

/// Pins of parts, but not those that only say that a net has power.
fn is_real_pin(f: &Fact) -> bool {
    f.pin().is_some_and(|p| !p.is_flag())
}

/// How many pins there are, where those that are drawn on top of each other count once.
pub fn count_pins(facts: &crate::facts::Facts, isle: &Isle) -> usize {
    let real = facts.facts_of(isle).filter_map(|f| f.pin()).filter(|p| !p.on_power_symbol);
    real.map(|p| p.group).collect::<BTreeSet<_>>().len()
}

fn no_connect_marks(r: &mut Report) {
    let facts = r.facts;
    for isle in facts.reported().filter(|i| i.island.has_mark && !i.is_bus) {
        let mark = facts.facts_of(isle).find(|f| matches!(f.what, What::NoConnect));
        let Some(mark) = mark else { continue };
        let is_port = |f: &Fact| match f.what {
            What::SheetPin(_) => true,
            What::Label(l) => l.kind == LabelKind::Hierarchical,
            _ => false,
        };
        let has_port = facts.facts_of(isle).any(is_port);
        // A mark on a pin of a sheet, or at a pin that is open anyway, is where it should be.
        let on_port = facts.facts_of(isle).any(|f| is_port(f) && f.at == mark.at);
        let on_open_pin = isle.island.refused.iter().any(|&(a, b)| {
            let other = match mark.item {
                i if i == a => b,
                i if i == b => a,
                _ => return false,
            };
            let pin = facts.fact(isle.sheet, other).and_then(|f| f.pin());
            pin.is_some_and(|p| p.place.kind == PinKind::NoConnect)
        });
        let only_port = has_port
            && !facts.facts_of(isle).any(|f| {
                is_real_pin(f)
                    || (f.is_label() && !is_port(f))
                    || matches!(f.what, What::Directive(_))
            });
        if on_port || on_open_pin || only_port {
            continue;
        }
        let all: Vec<&Isle> = facts.wholes[&isle.whole].iter().map(|&i| &facts.isles[i]).collect();
        let pins: usize = all.iter().map(|i| count_pins(facts, i)).sum();
        let has_label = all.iter().any(|i| facts.facts_of(i).any(Fact::is_label));
        let flag = r.item(isle.sheet, mark);
        if pins > 1 && r.wants(Kind::NoConnectConnected) {
            let pin = facts.facts_of(isle).find(|f| is_real_pin(f));
            let at = pin.map_or(mark.at, |p| p.at);
            let items = pin.map(|p| r.item(isle.sheet, p)).into_iter().chain([flag]).collect();
            r.add(Kind::NoConnectConnected, isle.sheet, at, items);
        } else if pins == 0 && !has_label && r.wants(Kind::NoConnectDangling) {
            r.add(Kind::NoConnectDangling, isle.sheet, mark.at, vec![flag]);
        }
    }
}

/// Pins that are drawn on top of each other and are the same thing.
fn is_same_pin(a: &Pin, b: &Pin) -> bool {
    let quiet = |p: &Pin| matches!(p.place.kind, PinKind::Passive | PinKind::Free);
    a.group == b.group
        || (a.part == b.part
            && a.place.at == b.place.at
            && a.place.name == b.place.name
            && (a.place.kind == b.place.kind || quiet(a) || quiet(b)))
}

fn open_pins(r: &mut Report) {
    if !r.wants(Kind::PinNotConnected) {
        return;
    }
    let facts = r.facts;
    let mut useful: HashMap<usize, bool> = HashMap::new();
    let is_text = |f: &Fact| matches!(f.what, What::Label(_) | What::SheetPin(_));
    for isle in facts.reported().filter(|i| !i.island.has_mark) {
        if facts.in_closed_bus.contains(&(isle.whole, isle.sheet)) {
            continue;
        }
        let pins: Vec<&Fact> = facts.facts_of(isle).filter(|f| is_real_pin(f)).collect();
        let mut chosen: Option<&Fact> = None;
        for f in &pins {
            let Some(p) = f.pin() else { continue };
            if matches!(p.place.kind, PinKind::NoConnect | PinKind::Free) {
                continue;
            }
            if !p.on_power_symbol {
                let is_better = chosen.and_then(|c| c.pin()).is_none_or(|c| {
                    let power = |p: &Pin| p.place.kind == PinKind::PowerIn;
                    (c.is_hidden() && !p.is_hidden())
                        || (c.is_hidden() == p.is_hidden() && power(p) && !power(c))
                });
                if is_better {
                    chosen = Some(f);
                }
                continue;
            }
            let is_used = *useful.entry(isle.whole).or_insert_with(|| {
                let has_use = |f: &Fact| is_text(f) || f.pin().is_some_and(|p| !p.on_power_symbol);
                let in_bus = facts.wiring.in_buses.contains_key(&(isle.whole as u32));
                in_bus
                    || facts.wholes[&isle.whole]
                        .iter()
                        .any(|&i| facts.facts_of(&facts.isles[i]).any(has_use))
            });
            if f.open & 1 != 0 || f.open & TOUCHED == 0 || !is_used {
                r.add(Kind::PinNotConnected, isle.sheet, f.at, vec![r.item(isle.sheet, f)]);
            }
        }
        let Some(chosen) = chosen else { continue };
        let Some(own) = chosen.pin() else { continue };
        if facts.facts_of(isle).any(is_text) {
            continue;
        }
        let parts: Vec<&Pin> =
            pins.iter().filter_map(|f| f.pin()).filter(|p| !p.on_power_symbol).collect();
        let here = parts
            .iter()
            .enumerate()
            .any(|(i, a)| parts[i + 1..].iter().any(|b| !is_same_pin(a, b)));
        // Or something elsewhere gives it a name.
        let elsewhere = || {
            facts.wholes[&isle.whole].iter().map(|&i| &facts.isles[i]).any(|other| {
                other.names.iter().filter(|d| d.strength >= Strength::HierarchicalLabel).any(|d| {
                    let pin = facts.fact(other.sheet, d.item).and_then(|f| f.pin());
                    !pin.is_some_and(Pin::is_flag)
                        && (other.sheet != isle.sheet || !pin.is_some_and(|p| is_same_pin(p, own)))
                })
            })
        };
        let in_bus = facts.wiring.in_buses.contains_key(&(isle.whole as u32));
        if !here && !in_bus && !elsewhere() {
            r.add(Kind::PinNotConnected, isle.sheet, chosen.at, vec![r.item(isle.sheet, chosen)]);
        }
    }
}

/// What depends only on where things are.
pub fn check_places(r: &mut Report) {
    off_grid(r);
    four_ways(r);
    labels_on_wires(r);
}

fn off_grid(r: &mut Report) {
    let kind = Kind::EndpointOffGrid;
    if !r.wants(kind) {
        return;
    }
    let grid = r.settings.grid;
    let is_off = |p: Pt| p.x % grid != 0 || p.y % grid != 0;
    let mut seen = BTreeSet::new();
    let facts = r.facts;
    for (sheet, on) in facts.sheets.iter().enumerate() {
        if !seen.insert(facts.design.sheets[sheet].page) {
            continue;
        }
        let mut parts = BTreeSet::new();
        for f in &on.items {
            let mut ends: Vec<Pt> = Vec::new();
            match &f.what {
                What::Line(l) => {
                    ends.extend([l.from, l.to].into_iter().filter(|&p| is_off(p)).take(1))
                }
                What::BusEntry(e) => ends.extend([e.from, e.to].into_iter().filter(|&p| is_off(p))),
                What::Pin(p) if p.place.kind != PinKind::NoConnect && is_off(f.at) => {
                    if parts.insert(p.part) {
                        ends.push(f.at);
                    }
                }
                _ => {}
            }
            for at in ends {
                r.add(kind, sheet, at, vec![r.item(sheet, f)]);
            }
        }
    }
}

/// As KiCad writes places in its messages, in steps of 100 nm.
fn place(p: Pt) -> String {
    format!("{}, {}", p.x / 100, p.y / 100)
}

fn four_ways(r: &mut Report) {
    if !r.wants(Kind::FourWayJunction) {
        return;
    }
    let facts = r.facts;
    for (sheet, on) in facts.sheets.iter().enumerate() {
        // One pin of each part, and the ends of lines.
        let mut places: BTreeMap<(i32, i32), (BTreeMap<usize, usize>, Vec<usize>)> =
            BTreeMap::new();
        for (i, f) in on.items.iter().enumerate() {
            match &f.what {
                What::Pin(p) => {
                    let pins = &mut places.entry((f.at.x, f.at.y)).or_default().0;
                    let best = pins.entry(p.part).or_insert(i);
                    let hidden = |i: usize| on.items[i].pin().is_some_and(|p| p.is_hidden());
                    if hidden(*best) && !p.is_hidden() {
                        *best = i;
                    }
                }
                What::Line(l) => {
                    for p in [l.from, l.to] {
                        places.entry((p.x, p.y)).or_default().1.push(i);
                    }
                }
                _ => {}
            }
        }
        for ((x, y), (pins, lines)) in places {
            if pins.len() + lines.len() < 4 {
                continue;
            }
            let pins: BTreeSet<usize> = pins.into_values().collect();
            let items = pins.into_iter().chain(lines).take(4);
            let items = items.map(|i| r.item(sheet, &on.items[i])).collect();
            let at = Pt { x, y };
            r.say(
                Kind::FourWayJunction,
                format!("Four items connected at {}", place(at)),
                sheet,
                at,
                items,
            );
        }
    }
}

fn labels_on_wires(r: &mut Report) {
    if !r.wants(Kind::LabelMultipleWires) {
        return;
    }
    let facts = r.facts;
    for (sheet, on) in facts.sheets.iter().enumerate() {
        let page = facts.design.page(sheet);
        let mut seen = BTreeSet::new();
        for f in on.items.iter().filter(|f| f.is_label()) {
            let mut lines: Vec<usize> = page
                .lines_through(f.at)
                .filter_map(|l| on.place.get(&Item::Line(l as u32)).copied())
                .collect();
            if lines.len() < 2 || !seen.insert((f.at.x, f.at.y)) {
                continue;
            }
            lines.sort_unstable();
            let wires = lines.into_iter().take(3).map(|i| r.item(sheet, &on.items[i]));
            let items: Vec<Involved> = [r.item(sheet, f)].into_iter().chain(wires).collect();
            let message = format!("Label connects more than one wire at {}", place(f.at));
            r.say(Kind::LabelMultipleWires, message, sheet, f.at, items);
        }
    }
}
