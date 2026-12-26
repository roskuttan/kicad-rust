//! How many chips of KiCad's libraries do their work on a running board: `known [LIBRARY]`. With the
//! name of a library, it lists its chips that don't.

use ecad_bench::work_of;
use ecad_library::{Libraries, Places, pack::built_in};
use ecad_schematic::PinKind;
use std::collections::BTreeMap;

fn main() {
    let only = std::env::args().nth(1);
    let libraries = Libraries::with(&Places { built_in: true, ..Places::default() });
    let mut all: Vec<(usize, usize, &str)> = Vec::new();
    let mut by_work: BTreeMap<&str, usize> = BTreeMap::new();
    for library in &built_in().symbols {
        if only.as_ref().is_some_and(|o| *o != library.name) {
            continue;
        }
        let (mut done, mut count) = (0, 0);
        for part in library.parts.iter().filter(|p| p.info.reference == "U") {
            let Ok(symbol) = libraries.symbol(&format!("{}:{}", library.name, part.name)) else {
                continue;
            };
            let doc = &symbol.doc;
            let mut pins = Vec::new();
            for whole in doc.children(doc.root()).filter(|c| doc.head(*c) == Some("symbol")) {
                for unit in std::iter::once(whole).chain(doc.find_all(whole, "symbol")) {
                    for pin in doc.find_all(unit, "pin") {
                        let text = |head| {
                            let own = doc.find(pin, head).and_then(|n| doc.arg(n, 0));
                            own.map(|a| doc.text(a).into_owned()).unwrap_or_default()
                        };
                        let kind = doc.arg(pin, 0).and_then(|a| PinKind::parse(&doc.text(a)));
                        pins.push((text("number"), text("name"), kind.unwrap_or(PinKind::Unspecified)));
                    }
                }
            }
            pins.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
            pins.dedup();
            let pins: Vec<_> = pins.iter().map(|(a, b, k)| (&**a, &**b, *k)).collect();
            count += 1;
            match work_of(&part.name, &part.info.description, &pins) {
                Some(work) => {
                    done += 1;
                    *by_work.entry(work).or_default() += 1;
                }
                None if only.is_some() => println!("{}", part.name),
                None => {}
            }
        }
        if count > 0 {
            all.push((count, done, &library.name));
        }
    }
    all.sort_unstable_by_key(|a| std::cmp::Reverse(a.0 - a.1));
    for (count, done, name) in &all {
        println!("{done:5} of {count:5}  {name}");
    }
    let sum = |k: fn(&(usize, usize, &str)) -> usize| all.iter().map(k).sum::<usize>();
    println!("{} of {}: {by_work:?}", sum(|a| a.1), sum(|a| a.0));
}
