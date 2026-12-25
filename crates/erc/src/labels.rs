//! Labels that lead nowhere, and names that are easy to mix up.

use crate::connections::count_pins;
use crate::facts::{Facts, What};
use crate::report::Report;
use crate::{Kind, Severity};
use ecad_geom::Pt;
use ecad_schematic::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub fn check(r: &mut Report) {
    lonely_labels(r);
    loose_directives(r);
    single_global_labels(r);
    empty_names(r);
    let names = names(r);
    similar_names(r, &names);
    local_and_global(r, &names);
    net_classes(r);
}

/// What a net has, for judging its labels.
#[derive(Default)]
struct Uses {
    /// Pins, sheet pins, and hierarchical labels.
    count: usize,
    no_connect: bool,
    pins: usize,
    sheets_with_pins: BTreeSet<usize>,
    /// Ways to other sheets, by sheet.
    ports: HashMap<usize, usize>,
    /// Buses that have it, by sheet.
    in_buses: HashMap<usize, usize>,
}

fn uses(facts: &Facts, whole: usize) -> Uses {
    let mut u = Uses::default();
    let mut hierarchical: BTreeSet<(usize, &str)> = BTreeSet::new();
    for isle in facts.wholes[&whole].iter().map(|&i| &facts.isles[i]) {
        u.count += count_pins(facts, isle);
        u.no_connect |= isle.island.has_mark;
        for f in facts.facts_of(isle) {
            match f.what {
                What::Pin(_) => {
                    u.pins += 1;
                    u.sheets_with_pins.insert(isle.sheet);
                }
                What::SheetPin(_) => {
                    u.count += 1;
                    *u.ports.entry(isle.sheet).or_default() += 1;
                }
                What::Label(l) if l.kind == LabelKind::Hierarchical => {
                    let name = isle.names.iter().find(|d| d.item == f.item).map_or("", |d| &d.name);
                    hierarchical.insert((isle.sheet, name));
                }
                _ => {}
            }
        }
    }
    for (sheet, _) in hierarchical {
        *u.ports.entry(sheet).or_default() += 1;
        if facts.design.sheets[sheet].parent.is_some() {
            u.count += 1;
        }
    }
    for (sheet, _) in facts.wiring.in_buses.get(&(whole as u32)).into_iter().flatten() {
        *u.in_buses.entry(*sheet).or_default() += 1;
    }
    u
}

fn lonely_labels(r: &mut Report) {
    if !r.wants(Kind::LabelDangling) && !r.wants(Kind::IsolatedPinLabel) {
        return;
    }
    let facts = r.facts;
    let mut known: HashMap<usize, Uses> = HashMap::new();
    for isle in facts.reported().filter(|i| !i.is_bus) {
        for f in facts.facts_of(isle) {
            let What::Label(label) = f.what else { continue };
            let u = known.entry(isle.whole).or_insert_with(|| uses(facts, isle.whole));
            let elsewhere = u.in_buses.iter().filter(|(s, _)| **s != isle.sheet).map(|(_, n)| n);
            let count = u.count + elsewhere.sum::<usize>();
            let open = u.no_connect || facts.in_closed_bus.contains(&(isle.whole, isle.sheet));
            let ports = u.ports.get(&isle.sheet).copied().unwrap_or(0);
            let passes_on = ports > usize::from(u.in_buses.is_empty());
            let is_orphan = label.kind == LabelKind::Local
                && !u.sheets_with_pins.contains(&isle.sheet)
                && u.pins > 1
                && !open
                && !passes_on;
            let items = vec![r.item(isle.sheet, f)];
            if f.open & 1 != 0 || count == 0 || is_orphan {
                r.add(Kind::LabelDangling, isle.sheet, f.at, items.clone());
            }
            if count == 1 && !open {
                r.add(Kind::IsolatedPinLabel, isle.sheet, f.at, items);
            }
        }
    }
}

fn loose_directives(r: &mut Report) {
    let facts = r.facts;
    for (sheet, on) in facts.sheets.iter().enumerate() {
        for f in on.items.iter().filter(|f| matches!(f.what, What::Directive(_)) && f.open & 1 != 0)
        {
            r.add(Kind::LabelDangling, sheet, f.at, vec![r.item(sheet, f)]);
        }
    }
}

fn single_global_labels(r: &mut Report) {
    if !r.wants(Kind::SingleGlobalLabel) {
        return;
    }
    let facts = r.facts;
    let mut labels: BTreeMap<&str, Vec<(usize, Item)>> = BTreeMap::new();
    for isle in &facts.isles {
        for d in isle.island.drivers.iter().filter(|d| d.strength == Strength::GlobalLabel) {
            labels.entry(&d.name).or_default().push((isle.sheet, d.item));
        }
    }
    for places in labels.into_values() {
        if let [(sheet, item)] = places[..]
            && let Some(f) = facts.fact(sheet, item)
        {
            r.add(Kind::SingleGlobalLabel, sheet, f.at, vec![r.item(sheet, f)]);
        }
    }
}

fn empty_names(r: &mut Report) {
    let facts = r.facts;
    for (sheet, on) in facts.sheets.iter().enumerate() {
        let mut parts = BTreeSet::new();
        for f in &on.items {
            let kind = match &f.what {
                What::Label(l) if l.text.trim().is_empty() => Kind::EmptyLabelName,
                What::Pin(p) if p.power != Power::No && p.on_power_symbol => {
                    let empty = facts.design.parts[p.part].value.trim().is_empty();
                    if !empty || !parts.insert(p.part) {
                        continue;
                    }
                    Kind::EmptyPowerValue
                }
                _ => continue,
            };
            r.add(kind, sheet, f.at, vec![r.item(sheet, f)]);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Named {
    Local,
    Hierarchical,
    Global,
    LocalPower,
    GlobalPower,
}

impl Named {
    fn is_power(self) -> bool {
        matches!(self, Named::LocalPower | Named::GlobalPower)
    }

    fn is_global(self) -> bool {
        matches!(self, Named::Global | Named::GlobalPower)
    }
}

/// Something with a name that people chose.
struct Name {
    text: String,
    kind: Named,
    sheet: usize,
    /// Its place among the items of the sheet.
    item: usize,
    at: Pt,
}

fn names(r: &Report) -> Vec<Name> {
    let design = r.design();
    let mut names = Vec::new();
    for (sheet, on) in r.facts.sheets.iter().enumerate() {
        for (item, f) in on.items.iter().enumerate() {
            let (text, kind) = match &f.what {
                What::Label(l) => {
                    let kind = match l.kind {
                        LabelKind::Local => Named::Local,
                        LabelKind::Hierarchical => Named::Hierarchical,
                        LabelKind::Global => Named::Global,
                    };
                    (design.shown(&l.text, sheet, &l.fields), kind)
                }
                What::Pin(p) if p.power != Power::No => {
                    let text = match p.on_power_symbol {
                        true => design.parts[p.part].value.clone(),
                        false => p.place.pin.name.clone(),
                    };
                    let is_local = p.power == Power::Local;
                    (text, if is_local { Named::LocalPower } else { Named::GlobalPower })
                }
                _ => continue,
            };
            let text = text.replace("{slash}", "/");
            names.push(Name { text, kind, sheet, item, at: f.at });
        }
    }
    names
}

/// The same for names that look much the same: `+3V3` and `3v3`.
fn rough(name: &str) -> String {
    let name = name.trim();
    let Some(last) = name.rfind(|c: char| c.is_ascii_digit()) else { return name.to_lowercase() };
    let (front, unit) = name.split_at(last + 1);
    let digits = front.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let (prefix, value) = front.split_at(digits.len());
    let prefix = if prefix == "+" { "" } else { prefix };
    let unit = unit.replace(['\u{b5}', '\u{3bc}'], "u");
    format!("{prefix}{value}{unit}").to_lowercase()
}

fn conflict(r: &mut Report, kind: Kind, a: &Name, b: &Name) {
    let item = |n: &Name| r.item(n.sheet, &r.facts.sheets[n.sheet].items[n.item]);
    let items = vec![item(a), item(b)];
    r.add(kind, a.sheet, a.at, items);
}

fn similar_names(r: &mut Report, names: &[Name]) {
    let kinds = [Kind::SimilarLabels, Kind::SimilarPower, Kind::SimilarLabelAndPower];
    if kinds.iter().all(|&k| r.settings.severity(k) == Severity::Ignore) {
        return;
    }
    let mut alike: BTreeMap<String, Vec<&Name>> = BTreeMap::new();
    for n in names {
        alike.entry(rough(&n.text)).or_default().push(n);
    }
    for mut group in alike.into_values() {
        if group.iter().all(|n| n.text == group[0].text) {
            continue;
        }
        let path = |n: &Name| r.design().sheets[n.sheet].path.as_str();
        group.sort_by(|a, b| path(a).cmp(path(b)).then(a.item.cmp(&b.item)));
        for (i, a) in group.iter().enumerate() {
            for b in group[i + 1..].iter().filter(|b| b.text != a.text) {
                if (a.kind, b.kind) == (Named::Local, Named::Local) && a.sheet != b.sheet {
                    continue;
                }
                let kind = match (a.kind.is_power(), b.kind.is_power()) {
                    (true, true) => Kind::SimilarPower,
                    (false, false) => Kind::SimilarLabels,
                    _ => Kind::SimilarLabelAndPower,
                };
                conflict(r, kind, a, b);
            }
        }
    }
}

fn local_and_global(r: &mut Report, names: &[Name]) {
    let facts = r.facts;
    // The first of each name, by whether it is global.
    let mut first: [BTreeMap<&str, &Name>; 2] = Default::default();
    let order = |n: &Name| {
        let path = facts.design.sheets[n.sheet].path.as_str();
        (facts.sheets[n.sheet].items[n.item].uuid.as_str(), path.matches('/').count(), path)
    };
    for n in names.iter().filter(|n| n.kind != Named::Hierarchical) {
        let best = first[usize::from(n.kind.is_global())].entry(&n.text).or_insert(n);
        if order(n) < order(best) {
            *best = n;
        }
    }
    let [local, global] = first;
    for (text, global) in global {
        let Some(local) = local.get(text) else { continue };
        let kind = match global.kind.is_power() && local.kind.is_power() {
            true => Kind::SameLocalGlobalPower,
            false => Kind::SameLocalGlobalLabel,
        };
        conflict(r, kind, global, local);
    }
}

/// Net classes that something asks for, but that the project does not have.
fn net_classes(r: &mut Report) {
    let facts = r.facts;
    let design = facts.design;
    let classes = &design.project.classes;
    let is_known = |name: &str| {
        name.is_empty()
            || name == classes.default.name
            || classes.all.iter().any(|c| c.name == name)
    };
    for (sheet, on) in facts.sheets.iter().enumerate() {
        for f in &on.items {
            let fields = match &f.what {
                What::Directive(d) => &d.fields,
                What::Label(l) => &l.fields,
                _ => continue,
            };
            for field in fields.iter().filter(|f| ["Netclass", "Net Class"].contains(&&*f.name)) {
                let name = design.shown(&field.value, sheet, fields);
                if !is_known(&name) {
                    let message = format!("Netclass {name} is not defined");
                    r.say(Kind::UndefinedNetclass, message, sheet, f.at, vec![r.item(sheet, f)]);
                }
            }
        }
        for part in design.sheets[sheet].parts.clone() {
            let symbol = design.symbol(&design.parts[part]);
            for field in symbol.fields.iter().filter(|f| f.name == "Netclass") {
                let name = design.symbol_value(symbol, &field.value, sheet);
                if !is_known(&name) {
                    let message = format!("Netclass {name} is not defined");
                    r.say(Kind::UndefinedNetclass, message, sheet, symbol.at, vec![r.part(part)]);
                }
            }
        }
    }
}
