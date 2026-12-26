//! Gathers the sizes of packages by their makers' codes from many data sheets, and compares them:
//! `book BOOK.txt FILE.pdf...`. Only packages without a doubt get in.

use ecad_datasheet::book;
use ecad_datasheet::outline::Outline;
use std::collections::BTreeMap;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("BOOK.txt FILE.pdf...")?;
    let mut all: BTreeMap<String, Vec<(String, Outline)>> = BTreeMap::new();
    for f in args {
        let Ok(pages) = ecad_datasheet::read(std::fs::read(&f)?) else { continue };
        let sheet = f.rsplit('/').next().unwrap_or(&f).to_owned();
        for o in ecad_datasheet::outline::read(&pages) {
            if !o.code.is_empty() {
                all.entry(o.code.clone()).or_default().push((sheet.clone(), o));
            }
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
        lines.push(book::write(best, same));
    }
    println!("{} packages", lines.len());
    std::fs::write(file, lines.join("\n") + "\n")?;
    Ok(())
}
