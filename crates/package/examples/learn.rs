//! Learns from the built-in library what pins with a certain name do and at which side they stand.
//! `cargo run --release -p ecad-package --example learn > crates/package/data/pin-names.txt`

use ecad_library::{Libraries, Places};
use ecad_package::plain_pin_name;
use std::collections::{BTreeMap, BTreeSet};

/// A family of nearly equal parts must not outvote all others.
const MOST_PER_LIBRARY: u32 = 4;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let places = Places { built_in: true, ..Places::default() };
    // Name, then library, then kind and side, with how often.
    let mut seen: BTreeMap<String, BTreeMap<String, Votes>> = BTreeMap::new();
    for library in Libraries::with(&places).symbols {
        let skip = ["Connector", "Simulation", "power", "Device", "Graphic", "Mechanical"];
        if skip.iter().any(|s| library.name.starts_with(s)) || library.name.ends_with("_IEEE") {
            continue;
        }
        let doc_of = library.read_symbols()?;
        for (name, info) in library.symbol_infos()? {
            if info.based_on.is_some() || info.is_power {
                continue;
            }
            let symbol = doc_of.symbol(&name)?;
            let doc = &symbol.doc;
            let mut own = BTreeSet::new();
            let root = doc.find(doc.root(), "symbol").ok_or("no symbol")?;
            for part in doc.find_all(root, "symbol") {
                for pin in doc.find_all(part, "pin") {
                    let text = |head| {
                        let a = doc.find(pin, head).and_then(|n| doc.arg(n, 0));
                        a.map_or(String::new(), |a| doc.text(a).into_owned())
                    };
                    let angle = doc.find(pin, "at").and_then(|n| doc.arg(n, 2));
                    let side = match angle.map_or("", |a| doc.raw(a)) {
                        "90" => 'B',
                        "180" => 'R',
                        "270" => 'T',
                        _ => 'L',
                    };
                    if doc.find(pin, "hide").is_some() {
                        continue;
                    }
                    let kind = doc.arg(pin, 0).map_or("", |a| doc.raw(a));
                    let plain = plain_pin_name(&text("name"));
                    if plain.chars().any(char::is_alphabetic) {
                        own.insert((plain, kind.to_owned(), side));
                    }
                }
            }
            for (pin, kind, side) in own {
                let n = seen.entry(pin).or_default().entry(library.name.clone()).or_default();
                *n.entry((kind, side)).or_default() += 1;
            }
        }
    }
    // How well half of the libraries tell what the other half does.
    let is_first = |library: &str| library.bytes().map(u32::from).sum::<u32>().is_multiple_of(2);
    let (mut known, mut right, mut all) = (0.0, 0.0, 0.0);
    for libraries in seen.values() {
        let guess = usual(libraries, |l| is_first(l));
        for (_, votes) in libraries.iter().filter(|(l, _)| !is_first(l)) {
            for ((kind, _), n) in votes {
                all += f64::from(*n);
                if let Some((guess, _)) = &guess {
                    known += f64::from(*n);
                    right += if guess == kind { f64::from(*n) } else { 0.0 };
                }
            }
        }
    }
    eprintln!(
        "{:.1} % of {all} pins known, {:.1} % of them right",
        100.0 * known / all,
        100.0 * right / known
    );
    println!(
        "# Learned from KiCad's libraries (licence: crates/library/data) by examples/learn.rs"
    );
    for (name, libraries) in &seen {
        let is_useful = name.len() <= 16 && !name.contains(' ') && name.matches('/').count() < 2;
        if let Some((kind, side)) = usual(libraries, |_| true).filter(|_| is_useful) {
            println!("{name} {kind} {side}");
        }
    }
    Ok(())
}

type Votes = BTreeMap<(String, char), u32>;

/// The kind and side that most have, if they are clear enough.
fn usual(
    libraries: &BTreeMap<String, Votes>,
    takes: impl Fn(&str) -> bool,
) -> Option<(&str, char)> {
    let (mut kinds, mut sides) = (BTreeMap::new(), BTreeMap::new());
    for (_, votes) in libraries.iter().filter(|(l, _)| takes(l)) {
        let all: u32 = votes.values().sum();
        for ((kind, side), n) in votes {
            let n = f64::from(*n) * f64::from(all.min(MOST_PER_LIBRARY)) / f64::from(all);
            *kinds.entry(kind.as_str()).or_insert(0.0) += n;
            *sides.entry(*side).or_insert(0.0) += n;
        }
    }
    let total: f64 = kinds.values().sum();
    let (kind, k) = kinds.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let (side, s) = sides.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let is_clear = total >= 3.0 && k / total >= 0.6;
    // What goes both ways stands where there is room.
    let has_side = s / total >= 0.7 && kind != "bidirectional";
    is_clear.then_some((kind, if has_side { side } else { '-' }))
}
