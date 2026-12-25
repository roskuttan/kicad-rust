use ecad_schematic::{Design, Nets};
use std::process::ExitCode;
use std::time::Instant;

pub fn run(schematic: &str) -> crate::Outcome {
    let start = Instant::now();
    let design = Design::load(schematic.as_ref())?;
    let read = start.elapsed();
    let nets = Nets::new(&design);
    let connected = start.elapsed() - read;
    print!("{}", nets.to_netlist(&design));
    for w in &design.warnings {
        eprintln!("warning: {w}");
    }
    eprintln!(
        "{} sheets, {} symbols, {} nets, read in {read:.1?}, connected in {connected:.1?}",
        design.sheets.len(),
        design.parts.len(),
        nets.all.len(),
    );
    Ok(ExitCode::SUCCESS)
}
