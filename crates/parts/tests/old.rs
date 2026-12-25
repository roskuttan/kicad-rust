//! Old symbol libraries against what KiCad makes of them.

use ecad_library::SymbolLibrary;
use ecad_parts::Found;
use ecad_sexpr::{Doc, NodeId};
use std::path::PathBuf;

/// Lists of words, numbers rounded, in any order. What both leave out as usual is dropped.
fn facts(doc: &Doc, n: NodeId, out: &mut Vec<String>) {
    for c in doc.args(n) {
        let head = doc.head(c).unwrap_or("");
        match head {
            "symbol" => facts(doc, c, out),
            "property" | "pin" | "arc" | "circle" | "rectangle" | "polyline" | "text"
            | "bezier" | "power" | "pin_names" | "pin_numbers" => {
                let mut words = vec![head.to_owned()];
                flat(doc, c, &mut words);
                let words = words.join(" ");
                // The usual distance, and what KiCad leaves of names that are empty.
                let words = words.replace("offset 0.51", "").replace("name ~ ", "name  ");
                let words =
                    words.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
                let words = one_way(&words);
                if words == "pin_names" {
                    continue;
                }
                // Newer files have it beside the effects, not in them.
                let shown = words.replace(" hide yes", "");
                out.push(if shown == words { shown } else { shown + " hide yes" });
            }
            _ => {}
        }
    }
}

/// An arc can start at either end.
fn one_way(arc: &str) -> String {
    let parts: Vec<&str> = arc.split(' ').collect();
    let ["arc", "start", a, b, "mid", mid @ .., "end", c, d] = &parts[..parts.len().min(10)] else {
        return arc.to_owned();
    };
    // KiCad rounds the middle to its own grid.
    let near = |v: &str| v.parse::<f64>().map_or(0, |v| ((v.abs() + 0.03) * 10.0) as i32);
    let mut ends = [[*a, *b], [*c, *d]];
    ends.sort_unstable();
    let mid: Vec<i32> = mid.iter().map(|v| near(v)).collect();
    format!("arc {ends:?} {mid:?} {}", parts[10..].join(" "))
}

fn flat(doc: &Doc, n: NodeId, out: &mut Vec<String>) {
    for c in doc.args(n) {
        if let Some(head) = doc.head(c) {
            // Newer files say more.
            if ["uuid", "show_name", "do_not_autoplace"].contains(&head) {
                continue;
            }
            let mut own = vec![head.to_owned()];
            flat(doc, c, &mut own);
            out.push(own.join(" "));
        } else {
            let text = doc.text(c);
            out.push(text.parse::<f64>().map_or(text.to_string(), |v| format!("{:.2}", v + 0.0)));
        }
    }
}

/// `ECAD_OLD_SYMBOLS` is a folder with `.lib` files, `ECAD_NEW_SYMBOLS` one with the same made by
/// `kicad-cli sym upgrade`.
#[test]
#[ignore = "needs ECAD_OLD_SYMBOLS and ECAD_NEW_SYMBOLS"]
fn symbols_are_those_of_kicad() {
    let folder = |name| PathBuf::from(std::env::var(name).unwrap());
    let (old, new) = (folder("ECAD_OLD_SYMBOLS"), folder("ECAD_NEW_SYMBOLS"));
    let (mut same, mut all) = (0, 0);
    let mut shown = 0;
    for file in std::fs::read_dir(old).unwrap().map(|f| f.unwrap().path()) {
        if file.extension().is_none_or(|e| e != "lib") {
            continue;
        }
        let stem = file.file_stem().unwrap().to_string_lossy().into_owned();
        let theirs = new.join(format!("{stem}.kicad_sym"));
        if !theirs.is_file() {
            println!("KiCad made no {stem}");
            continue;
        }
        let theirs = SymbolLibrary::open(&stem, &[theirs]).unwrap();
        let mut found = Found::default();
        found.open(&file);
        found.open(&file.with_extension("dcm"));
        assert!(found.left_out.is_empty(), "{stem}: {:?}", found.left_out);
        for name in theirs.names() {
            all += 1;
            let plain = name.replace("{slash}", "/");
            let Some(own) = found.symbols.get(name).or(found.symbols.get(&plain)) else {
                println!("{stem}:{name} is missing");
                continue;
            };
            let theirs = theirs.symbol(name).unwrap().doc;
            let list = |doc: &Doc| {
                let mut out = Vec::new();
                facts(doc, doc.find(doc.root(), "symbol").unwrap(), &mut out);
                out.sort();
                out
            };
            let (a, b) = (list(own), list(&theirs));
            if a == b {
                same += 1;
            } else if shown < 12 {
                shown += 1;
                println!("{stem}:{name}");
                a.iter().filter(|x| !b.contains(x)).take(3).for_each(|x| println!("  ours   {x}"));
                b.iter().filter(|x| !a.contains(x)).take(3).for_each(|x| println!("  theirs {x}"));
            }
        }
    }
    println!("{same} of {all} the same");
    assert!(same * 100 >= all * 98);
}
