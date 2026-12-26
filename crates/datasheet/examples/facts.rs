//! Writes the lines of `crates/library/data/facts.txt`: `facts LIST.tsv FILE.pdf...`, where the
//! list is the maker's own, or `-`. What was left out goes to the other output.

use ecad_datasheet::{electrical, facts, make, sold};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Line {
    names: Vec<String>,
    count: usize,
    text: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let list = args.next().ok_or("LIST.tsv FILE.pdf...")?;
    let list = if list == "-" { Vec::new() } else { sold::read(&std::fs::read_to_string(list)?) };
    let files: Vec<String> = args.collect();
    let at = AtomicUsize::new(0);
    let read = || {
        let mut out: Vec<Line> = Vec::new();
        while let Some(f) = files.get(at.fetch_add(1, Ordering::Relaxed)) {
            let stem = f.rsplit('/').next().unwrap_or(f).trim_end_matches(".pdf");
            let Some(pages) = std::fs::read(f).ok().and_then(|d| ecad_datasheet::read(d).ok())
            else {
                continue;
            };
            let names = make::names(&pages);
            let figures = electrical::figures(&pages);
            if figures.is_empty() {
                continue;
            }
            let title = facts::way(&facts::title(&pages, &names));
            for name in &names {
                let of = |s: &&sold::Sold| s.sheet == stem && s.is_of(name);
                let listed = list.iter().find(of).and_then(|s| facts::way(&s.group));
                let way = match (title, listed) {
                    (Some(a), Some(b)) if a != b => {
                        eprintln!("{stem}\t{name}\tis {a} by its title and {b} by the list");
                        continue;
                    }
                    (a, b) => a.or(b),
                };
                let Some(way) = way else {
                    eprintln!("{stem}\t{name}\tof what kind it is wasn't found");
                    continue;
                };
                let all = facts::facts(&figures, way, name, &names);
                for o in &all.open {
                    eprintln!("{stem}\t{name}\t{o}");
                }
                if all.all.len() < 3 {
                    eprintln!("{stem}\t{name}\tonly {} figures", all.all.len());
                    continue;
                }
                eprintln!("{stem}\t{name}\tis written");
                let line = all.line("");
                let text = format!("sheet={}{line}", facts::sheet(&pages).replace(' ', "_"));
                let same = out.iter_mut().find(|l| l.text == text);
                match same {
                    Some(l) => l.names.push(name.to_uppercase()),
                    None => out.push(Line {
                        names: vec![name.to_uppercase()],
                        count: all.all.len(),
                        text,
                    }),
                }
            }
        }
        out
    };
    let mut all: Vec<Line> = std::thread::scope(|s| {
        let work: Vec<_> = (0..4).map(|_| s.spawn(read)).collect();
        work.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    // Where two sheets have one part, the one that says more counts.
    all.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.text.cmp(&b.text)));
    let mut taken = std::collections::HashSet::new();
    let mut lines: BTreeMap<String, String> = BTreeMap::new();
    for l in all {
        let names: Vec<String> =
            l.names.into_iter().filter(|n| n.len() > 3 && taken.insert(n.clone())).collect();
        if !names.is_empty() {
            lines.insert(names.join("|"), l.text);
        }
    }
    for (names, text) in &lines {
        println!("{names} {text}");
    }
    Ok(())
}
