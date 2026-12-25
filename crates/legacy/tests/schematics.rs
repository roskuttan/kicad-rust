//! Compares with what KiCad makes of old schematics when it opens and saves them.

mod common;

use common::flat;
use ecad_sexpr::Doc;
use std::path::Path;

/// `ECAD_OLD_SCHEMATICS` lists root `.sch` files, each with KiCad's `.kicad_sch` beside it.
#[test]
fn pages_are_those_of_kicad() {
    let Ok(list) = std::env::var("ECAD_OLD_SCHEMATICS") else { return };
    let (mut same, mut all, mut extras) = (0, 0, 0);
    for root in std::fs::read_to_string(list).unwrap().lines() {
        for (path, text) in ecad_legacy::schematic(Path::new(root)).unwrap() {
            let ours = lines(text);
            let theirs = lines(std::fs::read_to_string(&path).unwrap());
            println!("== {}", path.display());
            let mut extra = minus(&ours, &theirs);
            // KiCad does not look for symbols of projects whose cache is lost.
            extra.retain(|l| !l.starts_with("library"));
            let missing = minus(&theirs, &ours);
            extra.iter().for_each(|l| println!("  ours  {l}"));
            missing.iter().for_each(|l| println!("  KiCad {l}"));
            extras += extra.len();
            all += theirs.len();
            same += theirs.len() - missing.len();
        }
    }
    println!("{same} of {all} items are the same, {extras} are not in KiCad's");
    assert_eq!((same, extras), (all, 0));
}

/// Every item of a page as a line, in order.
fn lines(text: String) -> Vec<String> {
    let doc = Doc::parse(text).unwrap();
    let mut out = Vec::new();
    for n in doc.args(doc.root()) {
        match doc.head(n).unwrap_or("") {
            "version" | "generator" | "generator_version" | "uuid" | "embedded_fonts" => {}
            "lib_symbols" => out.extend(doc.args(n).map(|s| format!("library {}", flat(&doc, s)))),
            _ => out.push(flat(&doc, n)),
        }
    }
    out.sort();
    out
}

fn minus(a: &[String], b: &[String]) -> Vec<String> {
    let mut b = b.to_vec();
    let mut out = a.to_vec();
    out.retain(|l| match b.iter().position(|k| k == l) {
        Some(i) => {
            b.swap_remove(i);
            false
        }
        None => true,
    });
    out
}
