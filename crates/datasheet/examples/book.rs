//! Gathers the sizes of packages by their makers' codes from many data sheets, and compares them:
//! `book BOOK.txt FILE.pdf...`. Only packages without a doubt get in.

use ecad_datasheet::book;
use ecad_datasheet::outline::Outline;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("BOOK.txt FILE.pdf...")?;
    let files: Vec<String> = args.collect();
    // How many sheets name a code, and the sizes that they give for it.
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    let mut all: BTreeMap<String, Vec<(String, Outline)>> = BTreeMap::new();
    let next = AtomicUsize::new(0);
    let read = || {
        let mut found = Vec::new();
        while let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            let Some(pages) = std::fs::read(f).ok().and_then(|d| ecad_datasheet::read(d).ok())
            else {
                continue;
            };
            let words = pages.iter().flat_map(|p| &p.words);
            let codes: BTreeSet<String> = words
                .map(|w| w.text.trim_matches(['(', ')', ',', '.']))
                .filter(|w| ecad_datasheet::jeita::own_code(w).is_some())
                .map(str::to_owned)
                .collect();
            let sheet = f.rsplit('/').next().unwrap_or(f).to_owned();
            found.push((sheet, codes, ecad_datasheet::outline::read(&pages)));
        }
        found
    };
    let found: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = (0..4).map(|_| s.spawn(read)).collect();
        all.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    for (sheet, codes, outlines) in found {
        for code in codes {
            *named.entry(code).or_default() += 1;
        }
        for o in outlines.into_iter().filter(|o| !o.code.is_empty()) {
            all.entry(o.code.clone()).or_default().push((sheet.clone(), o));
        }
    }
    let mut lines = Vec::new();
    for (code, found) in &all {
        let good: Vec<&(String, Outline)> =
            found.iter().filter(|f| f.1.doubts.is_empty()).collect();
        for (sheet, o) in found.iter().filter(|f| !f.1.doubts.is_empty()) {
            println!("{code} {sheet}: {}", o.doubts.join("; "));
        }
        // The sizes that most sheets give.
        let votes = |o: &Outline| good.iter().filter(|g| g.1.sizes == o.sizes).count();
        let Some((_, best)) = good.iter().max_by_key(|g| votes(&g.1)) else { continue };
        let same = votes(best);
        for (sheet, o) in good.iter().filter(|g| g.1.sizes != best.sizes) {
            for (key, size) in &o.sizes {
                if best.sizes.get(key) != Some(size) {
                    println!(
                        "{code} {sheet}: {key} is {}, not {}",
                        o.answer(key),
                        best.answer(key)
                    );
                }
            }
        }
        named.remove(code);
        lines.push(book::write(best, same));
    }
    for (code, sheets) in &named {
        println!("no sizes for {code}, named in {sheets} sheets");
    }
    println!("{} packages", lines.len());
    std::fs::write(file, lines.join("\n") + "\n")?;
    Ok(())
}
