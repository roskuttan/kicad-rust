use crate::Outcome;
use ecad_neat::FaultKind;
use ecad_schematic::Design;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;

/// `ecad tidy FILE [--try]`
pub fn run(top: &str, options: &[&str]) -> Outcome {
    let only_try = match options {
        [] => false,
        ["--try"] => true,
        [other, ..] => return Err(format!("unknown option '{other}'").into()),
    };
    let mut design = Design::load(Path::new(top)).map_err(|e| format!("{top}: {e}"))?;
    let mut seen = BTreeSet::new();
    for sheet in 0..design.sheets.len() {
        let page = design.sheets[sheet].page;
        // Several sheets can show the same page.
        if !seen.insert(page) {
            continue;
        }
        let done = ecad_neat::tidy(&mut design, sheet)?;
        let path = design.pages[page].0.clone();
        if done.is_nothing() {
            println!("{}: nothing to tidy", path.display());
            continue;
        }
        println!(
            "{}: moved {}, new wires for {} nets, new places for {} texts",
            path.display(),
            done.moved.len(),
            done.wires,
            done.texts
        );
        for kind in FaultKind::ALL {
            let (old, new) = (done.before.count(kind), done.after.count(kind));
            if old != new {
                println!("  {}: {old}, now {new}", kind.words());
            }
        }
        if !only_try {
            std::fs::write(&path, design.pages[page].1.doc.write(Default::default()))?;
            eprintln!("saved {}", path.display());
        }
    }
    Ok(ExitCode::SUCCESS)
}
