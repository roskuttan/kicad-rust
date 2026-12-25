use crate::Outcome;
use ecad_helper::{Advice, End, Helper};
use ecad_schematic::{Design, Nets};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;

/// `ecad around SCHEMATIC [CHIP...] [--add]`
pub fn run(top: &str, words: &[&str]) -> Outcome {
    let (options, chips): (Vec<&str>, Vec<&str>) = words.iter().partition(|w| w.starts_with("--"));
    if let Some(other) = options.iter().find(|o| **o != "--add") {
        return Err(format!("unknown option '{other}'").into());
    }
    let mut design = Design::load(Path::new(top)).map_err(|e| format!("{top}: {e}"))?;
    if let Some(c) = chips.iter().find(|c| !design.parts.iter().any(|p| p.reference == **c)) {
        return Err(format!("there is no part '{c}'").into());
    }
    let nets = Nets::new(&design);
    let among: Vec<usize> =
        (0..design.parts.len()).filter(|&p| chips.contains(&design.parts[p].reference.as_str())).collect();
    let all = Helper::built_in().missing(&design, &nets, (!chips.is_empty()).then_some(&among));
    // The likely ones come first.
    let (likely, maybe): (Vec<Advice>, Vec<Advice>) = all.into_iter().partition(Advice::is_likely);
    if likely.is_empty() && maybe.is_empty() {
        println!("nothing seems to be missing");
        return Ok(ExitCode::SUCCESS);
    }
    for (k, a) in likely.iter().chain(&maybe).enumerate() {
        if k == likely.len() {
            println!("\nmaybe, if nothing else does it already:");
        }
        let count = if a.count > 1 { format!("{} x ", a.count) } else { String::new() };
        let value = a.value_text().unwrap_or("value from the datasheet".to_owned());
        let end = match &a.end {
            End::Ground => "ground".to_owned(),
            End::Supply(_) => "the supply".to_owned(),
            End::Pin(p) => format!("pin {p}"),
            End::Signal => "the signal, in series".to_owned(),
        };
        let kind = a.kind.word();
        println!("{} pin {} {}: {count}{kind} {value} to {end}", a.reference, a.pin, a.name);
        println!("  {}{}", a.why, if a.ask { "; check the value in the datasheet" } else { "" });
        println!("  {:.0}% sure: {}", a.sure * 100.0, a.source());
    }
    if options.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let old = texts(&design);
    let added = ecad_helper::add(&mut design, &likely)?;
    println!("added {}", if added.parts.is_empty() { "nothing".to_owned() } else { added.parts.join(", ") });
    let mut told = BTreeSet::new();
    for (i, why) in &added.left {
        let a = &likely[*i];
        if told.insert((&a.reference, &a.pin, why)) {
            println!("left to you: {} pin {} {}: {why}", a.reference, a.pin, a.name);
        }
    }
    save(&design, &old)?;
    Ok(ExitCode::SUCCESS)
}

/// What the files of a design say now.
pub fn texts(design: &Design) -> Vec<String> {
    design.pages.iter().map(|(_, p)| p.doc.write(Default::default()).to_string()).collect()
}

/// Writes the pages that are not as they were.
pub fn save(design: &Design, old: &[String]) -> std::io::Result<()> {
    for (((path, _), old), new) in design.pages.iter().zip(old).zip(texts(design)) {
        if new != *old {
            std::fs::write(path, new)?;
            eprintln!("saved {}", path.display());
        }
    }
    Ok(())
}
