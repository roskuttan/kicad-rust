//! Compares logic parts with those in KiCad's libraries that do the same: which pins are inputs,
//! outputs and supply. `logic FILE.pdf...`

use ecad_library::pack::of_kicad;
use ecad_package::{Density, Kind};
use std::collections::HashMap;

/// `74HC138` and `HD74LS138P` both do what a 138 does.
fn function(name: &str) -> Option<String> {
    let rest = &name[name.find("74")? + 2..];
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_uppercase());
    let number: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (number.len() > 1 || name.contains("00")).then_some(number)
}

fn class(kind: &str) -> &'static str {
    match kind {
        "input" => "in",
        "output" | "tri_state" | "open_collector" | "open_emitter" => "out",
        "bidirectional" => "both",
        "power_in" | "power_out" => "supply",
        "no_connect" => "none",
        _ => "?",
    }
}

/// Number and class of each pin in the text of a symbol.
fn kinds_of(text: &str) -> HashMap<String, &'static str> {
    let all = text.split("(pin ").skip(1);
    all.filter_map(|p| {
        let kind = p.split_whitespace().next()?;
        let at = p.find("(number \"")? + 9;
        Some((p[at..].split('"').next()?.to_owned(), class(kind)))
    })
    .collect()
}

fn main() {
    let pack = of_kicad();
    let mut known: HashMap<String, Vec<(String, HashMap<String, &str>)>> = HashMap::new();
    for part in pack.symbols.iter().filter(|l| l.name.starts_with("74xx")).flat_map(|l| &l.parts) {
        if let (Some(f), Ok(text)) = (function(&part.name), pack.text(part)) {
            known.entry(f).or_default().push((part.name.clone(), kinds_of(&text)));
        }
    }
    let (mut same, mut other, mut unknown) = (0, 0, 0);
    for f in std::env::args().skip(1) {
        let Some(pages) = std::fs::read(&f).ok().and_then(|d| ecad_datasheet::read(d).ok()) else {
            continue;
        };
        let mut seen = Vec::new();
        for r in ecad_datasheet::make::parts(&pages, Density::default()) {
            if !r.open.is_empty() || seen.contains(&r.name) {
                continue;
            }
            seen.push(r.name.clone());
            let count = r.pins.iter().filter(|p| p.number != "EP").count();
            let theirs = function(&r.name).and_then(|f| known.get(&f));
            let theirs = theirs.into_iter().flatten().filter(|t| t.1.len() == count);
            let wrong = |t: &HashMap<String, &str>| -> Vec<String> {
                let one = |p: &&ecad_package::Pin| {
                    let mine = if p.kind == Kind::Passive { "?" } else { class(p.kind.in_file()) };
                    let kind = t.get(&p.number).copied().unwrap_or("missing");
                    let kind = if mine == "both" && kind == "out" { mine } else { kind };
                    mine != "?" && kind != "?" && mine != kind
                };
                let text = |p: &ecad_package::Pin| {
                    format!("{} {} is {}", p.number, p.name, t.get(&p.number).unwrap_or(&"missing"))
                };
                r.pins.iter().filter(one).map(text).collect()
            };
            let best = theirs.map(|t| (wrong(&t.1), &t.0)).min_by_key(|w| w.0.len());
            match best {
                None => unknown += 1,
                Some((w, _)) if w.is_empty() => same += 1,
                Some((w, name)) => {
                    other += 1;
                    println!("{} against {name}: {}", r.name, w.join(", "));
                }
            }
        }
    }
    println!("{same} the same, {other} differ, {unknown} not in KiCad");
}
