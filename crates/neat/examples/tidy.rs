//! Tidies all pages of schematics and tells what it did: `tidy [-o FOLDER] FILE.kicad_sch...`
//!
//! With `-o`, each design goes to a folder of its own there. The files themselves stay as they are.

use ecad_neat::{FaultKind, tidy};
use ecad_schematic::Design;
use rayon::prelude::*;
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let mut folder: Option<PathBuf> = None;
    if files.first().is_some_and(|f| f == "-o") {
        folder = files.get(1).map(PathBuf::from);
        files.drain(..2.min(files.len()));
    }
    let results: Vec<_> = files
        .par_iter()
        .with_max_len(1)
        .map(|f| {
            let mut out = String::new();
            let mut sums = ([0usize; 8], [0usize; 8], 0.0, 0.0);
            let mut design = match Design::load(f.as_ref()) {
                Ok(d) => d,
                Err(e) => return (format!("{f}: {e}\n"), sums),
            };
            let mut seen = Vec::new();
            for i in 0..design.sheets.len() {
                let page = design.sheets[i].page;
                if seen.contains(&page) {
                    continue;
                }
                seen.push(page);
                let start = Instant::now();
                let name = design.pages[page].0.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                match tidy(&mut design, i) {
                    Ok(t) => {
                        for (k, kind) in FaultKind::ALL.iter().enumerate() {
                            sums.0[k] += t.before.count(*kind);
                            sums.1[k] += t.after.count(*kind);
                        }
                        sums.2 += t.before.bends as f64;
                        sums.3 += t.after.bends as f64;
                        let counts = FaultKind::ALL.map(|k| format!(" {}>{}", t.before.count(k), t.after.count(k)));
                        out += &format!(
                            "{name:<30} {:>4.0} > {:<4.0} {} bends {}>{}  moved {} texts {} wires {}  {:.2} s\n",
                            t.before.score(), t.after.score(), counts.concat(), t.before.bends, t.after.bends,
                            t.moved.len(), t.texts, t.wires, start.elapsed().as_secs_f64(),
                        );
                    }
                    Err(e) => out += &format!("{name}: {e}\n"),
                }
            }
            if let Some(folder) = &folder {
                // One folder for each design, with the pages in it as they were.
                let root = std::path::Path::new(f);
                let folder = folder.join(root.file_stem().unwrap_or_default());
                let from = root.parent().unwrap_or(std::path::Path::new(""));
                let mut write = |path: &std::path::Path, text: &[u8]| {
                    let name = path.strip_prefix(from).unwrap_or(path.file_name().unwrap_or_default().as_ref());
                    let to = folder.join(name);
                    let made = to.parent().map_or(Ok(()), std::fs::create_dir_all);
                    if let Err(e) = made.and_then(|()| std::fs::write(&to, text)) {
                        out += &format!("{}: {e}\n", to.display());
                    }
                };
                // Net classes and settings are in the project.
                let project = root.with_extension("kicad_pro");
                if let Ok(text) = std::fs::read(&project) {
                    write(&project, &text);
                }
                for (path, page) in &design.pages {
                    write(path, page.doc.write(Default::default()).as_ref());
                }
            }
            (out, sums)
        })
        .collect();
    let mut all = ([0usize; 8], [0usize; 8], 0.0, 0.0);
    for (text, s) in results {
        print!("{text}");
        for k in 0..8 {
            all.0[k] += s.0[k];
            all.1[k] += s.1[k];
        }
        all.2 += s.2;
        all.3 += s.3;
    }
    for (k, kind) in FaultKind::ALL.iter().enumerate() {
        println!("{:>6} > {:<6} {}", all.0[k], all.1[k], kind.words());
    }
    println!("{:>6} > {:<6} bends", all.2, all.3);
}
