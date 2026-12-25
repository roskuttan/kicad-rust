use ecad_erc::{Settings, check};
use ecad_library::{Libraries, Places};
use ecad_schematic::Design;
use rayon::prelude::*;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// Where it is, what kind, how bad, what it says, and the items with their places.
type Said = (String, String, String, String, Vec<(String, i64, i64)>);

/// Compares with what KiCad finds. `ECAD_ERC` is a folder with the JSON report of KiCad for each
/// line of the list in `ECAD_SCHEMATICS`, named by its index: `kicad-cli sch erc --format json
/// --severity-all`. Set `ECAD_ERC_SHOW` to a kind to see what differs.
#[test]
fn findings_are_those_of_kicad() {
    let var = |name| std::env::var(name).ok();
    let (Some(list), Some(folder)) = (var("ECAD_SCHEMATICS"), var("ECAD_ERC")) else { return };
    let list = std::fs::read_to_string(list).unwrap();
    let paths: Vec<(usize, &str)> = list.lines().enumerate().collect();
    let results: Vec<(&str, Vec<Said>, Vec<Said>)> = paths
        .into_par_iter()
        .filter_map(|(i, path)| {
            let theirs = std::fs::read(Path::new(&folder).join(format!("{i}.json"))).ok()?;
            let theirs = kicads(&serde_json::from_slice(&theirs).unwrap());
            Some((path, ours(Path::new(path))?, theirs))
        })
        .collect();
    let show = var("ECAD_ERC_SHOW");
    let mut counts: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    let mut exact = 0;
    for (path, ours, theirs) in &results {
        let mut left: BTreeMap<&Said, i64> = BTreeMap::new();
        theirs.iter().for_each(|t| *left.entry(t).or_default() += 1);
        ours.iter().for_each(|o| *left.entry(o).or_default() -= 1);
        exact += left.values().all(|&n| n == 0) as usize;
        for t in theirs {
            counts.entry(t.1.clone()).or_default()[0] += 1;
        }
        for (said, n) in left.into_iter().filter(|(_, n)| *n != 0) {
            counts.entry(said.1.clone()).or_default()[if n > 0 { 1 } else { 2 }] +=
                n.unsigned_abs() as usize;
            if show.as_ref().is_some_and(|s| *s == said.1 || s == "all") {
                println!("{path}\n  {} {n} {said:?}", if n > 0 { "KiCad" } else { "ours" });
            }
        }
    }
    println!("{exact} of {} projects the same", results.len());
    for (kind, [all, missed, extra]) in &counts {
        println!("{kind:32} {all:6} missed {missed:5} extra {extra:5}");
    }
}

/// KiCad writes millimetres with four places.
fn step(mm: f64) -> i64 {
    (mm * 10_000.0).round() as i64
}

fn kicads(report: &Value) -> Vec<Said> {
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_owned();
    let mut out = Vec::new();
    for sheet in report["sheets"].as_array().unwrap() {
        for v in sheet["violations"].as_array().unwrap() {
            let item = |i: &Value| {
                let at = |axis: &str| step(i["pos"][axis].as_f64().unwrap());
                (text(&i["description"]), at("x"), at("y"))
            };
            let items = v["items"].as_array().unwrap().iter().map(item).collect();
            out.push((
                text(&sheet["path"]),
                text(&v["type"]),
                text(&v["severity"]),
                text(&v["description"]),
                items,
            ));
        }
    }
    out
}

fn ours(path: &Path) -> Option<Vec<Said>> {
    let design = Design::load(path).ok()?;
    // Only the libraries of the project, whatever this computer has.
    let project = path.parent()?.to_owned();
    let libraries = Libraries::with(&Places { project, ..Places::default() });
    let found = check(&design, &Settings::of(&design), Some(&libraries));
    // The command line of KiCad leaves out the links to footprints.
    let found = found.into_iter().filter(|f| f.kind != ecad_erc::Kind::FootprintLinkIssues);
    let said = found.map(|f| {
        // The report has only the first two items.
        let item = |i: ecad_erc::Involved| {
            let mm = |v: i32| v as i64 / 100;
            (i.name.trim().to_owned(), mm(i.at.x), mm(i.at.y))
        };
        use ecad_erc::Kind::*;
        // KiCad lists what is wrong with numbers under the first sheet, wherever it is.
        let of_numbers = [Unannotated, ExtraUnits, DuplicateReference, UnitValueMismatch];
        let sheet = f.sheet.filter(|_| !of_numbers.contains(&f.kind)).unwrap_or(0);
        (
            design.sheets[sheet].name.clone(),
            f.kind.key().to_owned(),
            f.severity.name().to_owned(),
            f.message.trim().to_owned(),
            f.items.into_iter().take(2).map(item).collect(),
        )
    });
    Some(said.collect())
}
