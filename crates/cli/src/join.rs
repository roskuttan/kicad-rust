use crate::{Outcome, around};
use ecad_helper::join::{connect, links};
use ecad_schematic::{Design, Nets};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;

/// `ecad join SCHEMATIC CHIP CHIP [INTERFACE] [--add]`
pub fn run(top: &str, a: &str, b: &str, words: &[&str]) -> Outcome {
    let (options, wish): (Vec<&str>, Vec<&str>) = words.iter().partition(|w| w.starts_with("--"));
    if let Some(other) = options.iter().find(|o| **o != "--add") {
        return Err(format!("unknown option '{other}'").into());
    }
    let mut design = Design::load(Path::new(top)).map_err(|e| format!("{top}: {e}"))?;
    let part = |r: &str| {
        design.parts.iter().position(|p| p.reference == r).ok_or(format!("there is no part '{r}'"))
    };
    let mut all = links(&design, &Nets::new(&design), part(a)?, part(b)?);
    if let Some(wish) = wish.first() {
        let wish = wish.to_uppercase();
        all.retain(|l| l.name.to_uppercase() == wish || l.bus.word() == wish);
    }
    // The best one of each kind.
    let mut seen = BTreeSet::new();
    all.retain(|l| seen.insert(l.bus));
    if all.is_empty() {
        println!("found no interface that both have, with free pins");
        return Ok(ExitCode::SUCCESS);
    }
    for l in &all {
        println!("{}{}", l.name, if l.is_there() { ", connected already" } else { "" });
        for w in &l.wires {
            let (p, q) = (&w.from, &w.to);
            let there = if w.is_there { ", there already" } else { "" };
            println!(
                "  {}: {} pin {} {} to {} pin {} {}{there}",
                w.signal, p.reference, p.number, p.name, q.reference, q.number, q.name
            );
        }
        l.notes.iter().for_each(|n| println!("  note: {n}"));
    }
    if options.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let [link] = &all[..] else {
        return Err("say which interface to join, such as I2C".into());
    };
    let old = around::texts(&design);
    connect(&mut design, link)?;
    around::save(&design, &old)?;
    Ok(ExitCode::SUCCESS)
}
