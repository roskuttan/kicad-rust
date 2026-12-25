//! Compares with what KiCad makes of old libraries: `kicad-cli sym upgrade`.

mod common;

use common::flat;
use ecad_legacy::Library;
use ecad_sexpr::Doc;
use std::path::Path;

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
