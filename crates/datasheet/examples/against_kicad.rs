//! Reads data sheets that KiCad's symbols name, and compares the pins with those symbols:
//! `against_kicad [all] FILE.pdf...`. The name of the file has to be that in the address.

use ecad_datasheet::part::{Part, Sure, read};
use ecad_datasheet::pinout::plain;
use ecad_library::pack::built_in;

/// Number and name of each pin in the text of a symbol.
fn pins_of(text: &str) -> Vec<(String, String)> {
    let word = |t: &str, key: &str| -> Option<String> {
        let at = t.find(key)? + key.len();
        Some(t[at..].split('"').next()?.to_owned())
    };
    let all = text.split("(pin ").skip(1);
    all.filter_map(|p| Some((word(p, "(number \"")?, word(p, "(name \"")?))).collect()
}

/// Whether the names are the same, but for how they are written.
fn is_same(ours: &[String], theirs: &str) -> bool {
    let a = plain(theirs);
    ours.iter().any(|o| {
        let o = plain(o);
        o == a || o.is_empty() || o.len() > 1 && a.contains(&o) || a.len() > 1 && o.contains(&a)
    })
}

fn compare(part: &Part, theirs: &[(String, String)]) -> Option<(usize, usize, Vec<String>)> {
    let ours: Vec<_> = part.pins.iter().filter(|p| p.0.number != "EP").collect();
    let count = theirs.iter().filter(|(n, _)| n.parse::<usize>().is_ok_and(|n| n <= ours.len()));
    if count.count() < ours.len().max(1) {
        return None;
    }
    let mut wrong = Vec::new();
    let (mut good, mut none) = (0, 0);
    for (p, sure) in &ours {
        let (_, name) = theirs.iter().find(|(n, _)| *n == p.number)?;
        // KiCad draws gates and amplifiers without names.
        if plain(name).is_empty() {
            none += 1;
            continue;
        }
        let mut names = vec![p.name.clone()];
        names.extend(p.alternates.iter().cloned());
        if let Sure::Differ(other) = sure {
            names.push(other.clone());
        }
        if is_same(&names, name) {
            good += 1;
        } else {
            wrong.push(format!("{} {} is {name} ({sure:?})", p.number, p.name));
        }
    }
    (good > 0).then(|| (good, ours.len() - none, wrong))
}

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let all = files.first().is_some_and(|f| f == "all");
    if all {
        files.remove(0);
    }
    let pack = built_in();
    let (mut found, mut none, mut right, mut pins, mut good) = (0, 0, 0, 0, 0);
    for f in files {
        let name = f.rsplit('/').next().unwrap_or(&f).trim_end_matches(".pdf").to_owned();
        let first = name.split('-').find(|p| p.len() > 2).unwrap_or(&name);
        let stem = first.trim_end_matches('e').to_owned();
        let Some(pages) = std::fs::read(&f).ok().and_then(|d| ecad_datasheet::read(d).ok()) else {
            println!("{name}: can't be read");
            continue;
        };
        let parts = read(&pages);
        for library in &pack.symbols {
            for p in &library.parts {
                let sheet = p.info.datasheet.to_lowercase();
                let is_theirs =
                    ["renesas", "intersil", "idt.com"].iter().any(|m| sheet.contains(m));
                let last = sheet.rsplit('/').next().unwrap_or_default();
                if !is_theirs || !last.starts_with(&stem) {
                    continue;
                }
                let base = p.info.based_on.as_ref().and_then(|b| library.find(b)).unwrap_or(p);
                let theirs = pins_of(&pack.text(base).unwrap_or_default());
                let best = parts.iter().filter_map(|q| Some((q, compare(q, &theirs)?)));
                let best =
                    best.max_by_key(|(_, (good, all, _))| (*good * 1000 / all.max(&1), *all));
                let Some((q, (g, n, wrong))) = best else {
                    none += 1;
                    println!("{name}: {} with {} pins not found", p.name, theirs.len());
                    continue;
                };
                found += 1;
                right += usize::from(g == n);
                pins += n;
                good += g;
                if g != n || all {
                    println!("{name}: {} {g} of {n}, sure {}", p.name, q.is_sure());
                    wrong.iter().for_each(|w| println!("    {w}"));
                }
            }
        }
    }
    println!("{found} symbols found, {right} the same; {good} of {pins} pins; {none} not found");
}
