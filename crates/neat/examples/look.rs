//! Counts what makes schematics hard to read: `look FILE.kicad_sch...`

use ecad_neat::{FaultKind, faults};
use ecad_schematic::Design;

fn main() {
    print!("{:<40}", "");
    println!("{:>7}  {}", "score", FaultKind::ALL.map(|k| k.words()).join(", "));
    for f in std::env::args().skip(1) {
        let design = match Design::load(f.as_ref()) {
            Ok(d) => d,
            Err(e) => {
                println!("{f}: {e}");
                continue;
            }
        };
        for (i, s) in design.sheets.iter().enumerate() {
            let found = faults(&design, i);
            let counts = FaultKind::ALL.map(|k| format!("{:>5}", found.count(k))).concat();
            let name = design.pages[s.page].0.file_stem().unwrap_or_default().to_string_lossy();
            println!("{name:<40}{:>7.0}{counts}  {:>5} bends", found.score(), found.bends);
        }
    }
}
