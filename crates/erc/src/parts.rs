//! References, units and footprints of parts.

use crate::Kind;
use crate::facts::full_uuid;
use crate::report::Report;
use ecad_schematic::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub fn check(r: &mut Report) {
    references(r);
    units(r);
    footprints(r);
    pin_maps(r);
}

struct Numbered<'a> {
    part: usize,
    prefix: &'a str,
    /// Empty if the part has no number.
    digits: &'a str,
    value: &'a str,
    units: u32,
}

/// `R12` is `R` and `12`. Spaces belong to the number.
fn split(reference: &str) -> (&str, &str) {
    if let Some(prefix) = reference.strip_suffix('?') {
        return (prefix, "");
    }
    if !reference.ends_with(|c: char| c.is_ascii_digit()) {
        return (reference, "");
    }
    let prefix = reference.trim_end_matches(|c: char| c <= ' ' || c.is_ascii_digit());
    (prefix, &reference[prefix.len()..])
}

/// What comes behind a reference for one of several units.
fn unit_name(design: &Design, part: usize, unit: u32) -> String {
    let mut p = design.parts[part].clone();
    p.unit = unit;
    p.reference = String::new();
    design.reference_with_unit(&p)
}

fn references(r: &mut Report) {
    let design = r.design();
    let mut parts: Vec<Numbered> = Vec::new();
    for (part, p) in design.parts.iter().enumerate().filter(|(i, _)| !design.is_virtual(*i)) {
        let symbol = design.symbol(p);
        let lib = design.page(p.sheet).lib(symbol);
        let (prefix, digits) = split(&p.reference);
        let raw = symbol.field("Value").filter(|v| v.contains("${"));
        let units = lib.map_or(0, |l| l.units);
        parts.push(Numbered { part, prefix, digits, value: raw.unwrap_or(&p.value), units });
    }
    parts.sort_by(|a, b| {
        let more = |n: &Numbered| {
            let p = &design.parts[n.part];
            let symbol = design.symbol(p);
            let page = design.sheets[p.sheet].number.trim().parse().unwrap_or(0i32);
            (p.unit, page, symbol.at.x, symbol.at.y, full_uuid(&symbol.uuid))
        };
        let whole = |n: &Numbered| design.parts[n.part].reference.as_str();
        natural_order(&whole(a).to_uppercase(), &whole(b).to_uppercase())
            .then_with(|| whole(a).cmp(whole(b)))
            .then_with(|| natural_order(a.value, b.value))
            .then_with(|| a.value.cmp(b.value))
            .then_with(|| more(a).cmp(&more(b)))
    });
    // KiCad stops at the first of these, because then the numbers are not finished.
    for n in &parts {
        let p = &design.parts[n.part];
        let at = design.symbol(p).at;
        if n.digits.is_empty() {
            let unit = if n.units > 1 && p.unit > 0 {
                format!(" (unit {})", p.unit)
            } else {
                String::new()
            };
            let message = format!("Item not annotated: {}?{unit}", n.prefix);
            r.say(Kind::Unannotated, message, p.sheet, at, vec![r.part(n.part)]);
            break;
        }
        if n.units > 0 && n.units < p.unit {
            let message = format!(
                "Error: symbol {}{} (unit {}) exceeds units defined ({})",
                p.reference,
                unit_name(design, n.part, p.unit),
                p.unit,
                n.units
            );
            r.say(Kind::ExtraUnits, message, p.sheet, at, vec![r.part(n.part)]);
            break;
        }
    }
    let number = |n: &Numbered| n.digits.trim().parse().unwrap_or(-1i64);
    for pair in parts.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if a.prefix == b.prefix && number(a) == number(b) {
            same_reference(r, a, b);
        }
    }
}

fn same_reference(r: &mut Report, a: &Numbered, b: &Numbered) {
    let design = r.design();
    let (p, q) = (&design.parts[a.part], &design.parts[b.part]);
    let shown = |n: &Numbered| {
        let digits = if n.digits.is_empty() { "?" } else { n.digits };
        format!("{}{digits}", n.prefix)
    };
    let name = |unit| unit_name(design, a.part, unit);
    let (kind, message) = if p.unit == q.unit {
        let unit = if a.units > 1 { name(p.unit) } else { String::new() };
        (Kind::DuplicateReference, format!("Duplicate items {}{unit}", shown(a)))
    } else if a.units > 0 && b.units > 0 && a.units != b.units {
        let (one, other) = (name(p.unit), name(q.unit));
        let message =
            format!("Differing unit counts for item {}{one} and {}{other}", shown(a), shown(b));
        (Kind::DuplicateReference, message)
    } else if a.value != b.value {
        let message = format!(
            "Different values for {}{} ({}) and {}{} ({})",
            shown(a),
            name(p.unit),
            a.value,
            shown(b),
            name(q.unit),
            b.value
        );
        (Kind::UnitValueMismatch, message)
    } else {
        return;
    };
    let items = vec![r.part(a.part), r.part(b.part)];
    r.say(kind, message, p.sheet, design.symbol(p).at, items);
}

/// The parts with several units, by reference and in the order of the pages.
fn packages(design: &Design) -> BTreeMap<&str, Vec<usize>> {
    let mut all: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, p) in design.parts.iter().enumerate() {
        let lib = design.page(p.sheet).lib(design.symbol(p));
        let has_units = lib.is_some_and(|l| l.units > 1);
        if has_units && !p.reference.is_empty() && !p.reference.ends_with('?') {
            all.entry(&p.reference).or_default().push(i);
        }
    }
    for parts in all.values_mut() {
        parts.sort_by_cached_key(|&i| {
            let p = &design.parts[i];
            (p.sheet, full_uuid(&design.symbol(p).uuid))
        });
    }
    all
}

fn units(r: &mut Report) {
    let kinds = [
        (Kind::MissingUnit, "has unplaced units", ""),
        (Kind::MissingPowerPin, "has input power pins in units", " that are not placed"),
        (Kind::MissingInputPin, "has input pins in units", " that are not placed"),
        (Kind::MissingBidiPin, "has bidirectional pins in units", " that are not placed"),
    ];
    let design = r.design();
    for (reference, parts) in packages(design) {
        let first = &design.parts[parts[0]];
        let Some(lib) = design.page(first.sheet).lib(design.symbol(first)) else { continue };
        let placed: BTreeSet<u32> = parts.iter().map(|&i| design.parts[i].unit).collect();
        let missing: Vec<u32> = (1..=lib.units).filter(|u| !placed.contains(u)).collect();
        let has = |unit: u32, kind: PinKind| {
            lib.pins.iter().any(|p| (p.unit == 0 || p.unit == unit) && p.kind == kind)
        };
        for (kind, what, end) in kinds {
            let counts = |u: &&u32| match kind {
                Kind::MissingPowerPin => has(**u, PinKind::PowerIn),
                Kind::MissingInputPin => has(**u, PinKind::Input),
                Kind::MissingBidiPin => has(**u, PinKind::Bidirectional),
                _ => true,
            };
            let units: Vec<u32> = missing.iter().filter(counts).copied().collect();
            if units.is_empty() || !r.wants(kind) {
                continue;
            }
            let name = |&u: &u32| {
                let own = lib.unit_names.iter().find(|(n, _)| *n == u).map(|(_, n)| n.clone());
                own.unwrap_or_else(|| design.project.unit_name(u))
            };
            let mut names: Vec<String> = units.iter().take(3).map(name).collect();
            if units.len() > 3 {
                names.push("...".to_owned());
            }
            let message = format!("Symbol {reference} {what} [ {} ]{end}", names.join(", "));
            r.say(kind, message, first.sheet, design.symbol(first).at, vec![r.part(parts[0])]);
        }
    }
}

pub(crate) fn footprint(design: &Design, part: usize) -> String {
    let p = &design.parts[part];
    let symbol = design.symbol(p);
    design.symbol_value(symbol, symbol.field("Footprint").unwrap_or(""), p.sheet)
}

fn footprints(r: &mut Report) {
    let design = r.design();
    if r.wants(Kind::DifferentUnitFootprint) {
        for parts in packages(design).into_values() {
            let own: HashMap<usize, String> =
                parts.iter().map(|&i| (i, footprint(design, i))).collect();
            let Some(&first) = parts.iter().find(|i| !own[i].is_empty()) else { continue };
            for &other in parts.iter().filter(|i| !own[i].is_empty() && own[i] != own[&first]) {
                let name = |i: usize| design.reference_with_unit(&design.parts[i]);
                let message =
                    format!("Different footprints assigned to {} and {}", name(first), name(other));
                let p = &design.parts[other];
                let items = vec![r.part(first), r.part(other)];
                r.say(Kind::DifferentUnitFootprint, message, p.sheet, design.symbol(p).at, items);
            }
        }
    }
    if !r.wants(Kind::FootprintFilter) {
        return;
    }
    for (i, p) in design.parts.iter().enumerate() {
        let symbol = design.symbol(p);
        let Some(lib) = design.page(p.sheet).lib(symbol).filter(|l| !l.filters.is_empty()) else {
            continue;
        };
        let id = footprint(design, i).to_lowercase();
        let name = id.split_once(':').map_or(id.as_str(), |(_, n)| n);
        let fits = |f: &String| {
            let f = f.to_lowercase();
            matches(&f, if f.contains(':') { &id } else { name })
        };
        if !lib.filters.iter().any(fits) {
            let message = format!(
                "Assigned footprint ({name}) doesn't match footprint filters ({})",
                lib.filters.join(" ")
            );
            r.say(Kind::FootprintFilter, message, p.sheet, symbol.at, vec![r.part(i)]);
        }
    }
}

/// Whether a text fits a pattern with `*` and `?`.
fn matches(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut i, mut k) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while k < t.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, k));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == t[k]) {
            i += 1;
            k += 1;
        } else if let Some((s, from)) = star {
            i = s + 1;
            k = from + 1;
            star = Some((s, from + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// Tables from pins to pads that name pins which the symbol does not have, or a pad twice.
fn pin_maps(r: &mut Report) {
    if !r.wants(Kind::PinMapStalePin) && !r.wants(Kind::PinMapDuplicatePad) {
        return;
    }
    let design = r.design();
    let mut seen = BTreeSet::new();
    for (i, p) in design.parts.iter().enumerate() {
        let symbol = design.symbol(p);
        let Some(lib) = design.page(p.sheet).lib(symbol) else { continue };
        if lib.pin_maps.is_empty() || !seen.insert((design.sheets[p.sheet].page, p.symbol)) {
            continue;
        }
        let pins: BTreeSet<&str> = lib.pins.iter().map(|p| p.number.as_str()).collect();
        let joined =
            |a: &String, b: &String| lib.jumpers.iter().any(|j| j.contains(a) && j.contains(b));
        for map in &lib.pin_maps {
            let mut pads: HashMap<&str, &String> = HashMap::new();
            for (pin, pad) in &map.entries {
                if !pins.contains(pin.as_str()) {
                    let message = format!(
                        "Pin map '{}' refers to pin {pin}, which the symbol does not have",
                        map.name
                    );
                    r.say(Kind::PinMapStalePin, message, p.sheet, symbol.at, vec![r.part(i)]);
                    continue;
                }
                match pads.insert(pad, pin) {
                    Some(other) if other != pin && !joined(other, pin) => {
                        let message = format!(
                            "Pin map '{}' connects pins {other} and {pin} to the same pad {pad}",
                            map.name
                        );
                        r.say(
                            Kind::PinMapDuplicatePad,
                            message,
                            p.sheet,
                            symbol.at,
                            vec![r.part(i)],
                        );
                    }
                    _ => {}
                }
            }
        }
    }
}
