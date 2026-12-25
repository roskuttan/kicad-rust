use crate::Outcome;
use ecad_helper::join::slips;
use ecad_schematic::{Design, Nets};
use std::path::Path;
use std::process::ExitCode;

/// `ecad mistakes SCHEMATIC`
pub fn run(top: &str) -> Outcome {
    let design = Design::load(Path::new(top)).map_err(|e| format!("{top}: {e}"))?;
    let all = slips(&design, &Nets::new(&design));
    for s in &all {
        let page = s.sheet.map(|i| design.pages[design.sheets[i].page].0.display().to_string());
        println!("{}\n  {}\n  {}", s.message, s.kind.remedy(), page.unwrap_or_default());
    }
    println!("{} found", all.len());
    Ok(if all.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
