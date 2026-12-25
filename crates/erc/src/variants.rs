//! Symbols that a variant puts in the place of others.

use crate::Kind;
use crate::report::Report;
use ecad_library::Libraries;
use ecad_schematic::{LibPin, LibSymbol, read_lib_symbol};
use std::collections::HashMap;

pub fn check(r: &mut Report, libraries: &Libraries) {
    if !r.wants(Kind::VariantSymbolInvalid) && !r.wants(Kind::VariantSymbolIncompatible) {
        return;
    }
    let design = r.design();
    let names: Vec<String> = design.variants().into_iter().map(|v| v.name).collect();
    let mut known: HashMap<&str, Option<LibSymbol>> = HashMap::new();
    for (i, part) in design.parts.iter().enumerate() {
        let page = &design.pages[design.sheets[part.sheet].page].1;
        let symbol = &page.symbols[part.symbol];
        for name in &names {
            let other = design.difference(part, name).and_then(|d| d.symbol.as_deref());
            let Some(id) = other.filter(|id| *id != symbol.lib_id) else { continue };
            let read = || Some(read_lib_symbol(&libraries.symbol(id).ok()?.doc)?.0);
            let mut say = |kind, message: String| {
                r.say(kind, message, part.sheet, symbol.at, vec![r.part(i)]);
            };
            let Some(other) = known.entry(id).or_insert_with(read) else {
                let message = format!("Variant '{name}': symbol '{id}' not found in libraries");
                say(Kind::VariantSymbolInvalid, message);
                continue;
            };
            let Some(own) = page.lib(symbol) else { continue };
            for issue in differences(own, other) {
                let message = format!("Variant '{name}', alternate '{id}': {issue}");
                say(Kind::VariantSymbolIncompatible, message);
            }
        }
    }
}

fn bodies(s: &LibSymbol) -> u32 {
    let drawn = s.drawings.iter().map(|d| d.body);
    s.pins.iter().map(|p| p.body).chain(drawn).max().unwrap_or(1).max(1)
}

/// Why wires and nets would not stay as they are with the other symbol.
fn differences(own: &LibSymbol, other: &LibSymbol) -> Vec<String> {
    let mut out = Vec::new();
    let (have, need) = (other.units.max(1), own.units.max(1));
    if have < need {
        out.push(format!("Candidate has {have} unit(s), base requires {need}"));
    }
    let (have, need) = (bodies(other), bodies(own));
    if have < need {
        out.push(format!("Candidate has {have} body style(s), base requires {need}"));
    }
    let mut left: Vec<&LibPin> = other.pins.iter().collect();
    for pin in &own.pins {
        let place = format!("Unit {}, body style {}: pin '{}'", pin.unit, pin.body, pin.number);
        let is_same =
            |p: &&LibPin| (&p.number, p.unit, p.body) == (&pin.number, pin.unit, pin.body);
        let best = |good: &dyn Fn(&LibPin) -> bool| left.iter().position(|p| is_same(p) && good(p));
        let found = best(&|p| p.at == pin.at && p.kind == pin.kind)
            .or_else(|| best(&|p| p.at == pin.at))
            .or_else(|| best(&|_| true));
        let Some(found) = found else {
            out.push(format!("{place} not found in candidate"));
            continue;
        };
        let p = left.remove(found);
        if p.at != pin.at {
            // In the unit of KiCad's schematics.
            let [a, b] = [pin.at, p.at].map(|p| format!("({},{})", p.x / 100, p.y / 100));
            out.push(format!("{place} position mismatch {a} vs {b}"));
        }
        if p.kind != pin.kind {
            let (a, b) = (pin.kind.name(), p.kind.name());
            out.push(format!("{place} type mismatch ('{a}' vs '{b}')"));
        }
    }
    for p in left {
        let (unit, body) = (p.unit, p.body);
        out.push(format!("Unit {unit}, body style {body}: candidate has extra pin '{}'", p.number));
    }
    out
}
