//! Compares with what KiCad makes of old libraries: `kicad-cli sym upgrade`.

use ecad_legacy::Library;
use ecad_sexpr::{Doc, NodeId};
use std::path::Path;

/// Tokens that are newer than the version we write. KiCad adds them with these values.
const NEWER: [&str; 6] = [
    "(body_styles demorgan)",
    "(show_name no)",
    "(do_not_autoplace no)",
    "(in_pos_files yes)",
    "(duplicate_pin_numbers_are_jumpers no)",
    "(embedded_fonts no)",
];

/// A piece of a file as one line. The order of the parts of a drawing does not matter.
fn flat(doc: &Doc, n: NodeId) -> String {
    if doc.head(n).is_none() {
        return doc.raw(n).to_owned();
    }
    let mut parts: Vec<String> = doc.children(n).map(|c| flat(doc, c)).collect();
    parts.retain(|p| !NEWER.contains(&p.as_str()) && !p.ends_with("_0_0\")"));
    // Fields had this in the look of their text.
    let inside = |p: &str| p.starts_with("(effects") && p.ends_with(" (hide yes))");
    if let Some(look) = parts.iter_mut().find(|p| inside(p)) {
        *look = look.replace(" (hide yes)", "");
        parts.push("(hide yes)".to_owned());
    }
    // The order counts for points, but not for the parts of a drawing.
    if parts[0] != "pts" && parts.iter().skip(1).any(|p| p.starts_with('(')) {
        parts[1..].sort();
    }
    if parts == ["power", "global"] {
        parts.pop();
    }
    format!("({})", parts.join(" "))
}

fn symbols(text: String) -> Vec<(String, String)> {
    let doc = Doc::parse(text).unwrap();
    let all = doc.find_all(doc.root(), "symbol");
    all.map(|n| (doc.raw(doc.arg(n, 0).unwrap()).to_owned(), flat(&doc, n))).collect()
}

/// `ECAD_OLD_LIBRARIES` is a folder of `.lib` and `.dcm` files, each with KiCad's `.kicad_sym`.
#[test]
fn symbols_are_those_of_kicad() {
    let Ok(folder) = std::env::var("ECAD_OLD_LIBRARIES") else { return };
    let (mut same, mut all) = (0, 0);
    for f in std::fs::read_dir(folder).unwrap() {
        let path = f.unwrap().path();
        let Ok(theirs) = std::fs::read_to_string(path.with_extension("kicad_sym")) else {
            continue;
        };
        if path.extension().is_none_or(|e| e != "lib") {
            continue;
        }
        let text =
            |p: &Path| std::fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
        let notes = text(&path.with_extension("dcm"));
        let ours = Library::parse(&text(&path).unwrap(), notes.as_deref()).unwrap().write();
        let (mut ours, mut theirs) = (symbols(ours), symbols(theirs));
        ours.sort();
        theirs.sort();
        for (name, their) in &theirs {
            all += 1;
            match ours.iter().find(|(n, _)| n == name) {
                Some((_, our)) if our == their => same += 1,
                Some((_, our)) => {
                    let at = our.bytes().zip(their.bytes()).take_while(|(a, b)| a == b).count();
                    let cut = |s: &str| {
                        s.chars().skip(at.saturating_sub(60)).take(160).collect::<String>()
                    };
                    println!(
                        "{} {name}\n  ours   {}\n  KiCad  {}",
                        path.display(),
                        cut(our),
                        cut(their)
                    );
                }
                None => println!("{} {name} is missing", path.display()),
            }
        }
        for (name, _) in ours.iter().filter(|o| theirs.iter().all(|t| t.0 != o.0)) {
            println!("{} {name} is not in KiCad's", path.display());
        }
    }
    println!("{same} of {all} symbols are the same");
    assert_eq!(same, all);
}
