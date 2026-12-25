use ecad_board::{BLANK, Board};
use ecad_library::Libraries;
use ecad_schematic::{Audience, Design, Nets};
use ecad_update::Options;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

pub fn run(schematic: &str, board: &str, words: &[&str]) -> crate::Outcome {
    let mut options = Options::default();
    let mut write = false;
    for &word in words {
        match word {
            "--write" => write = true,
            "--by-reference" => options.by_reference = true,
            "--keep-footprints" => options.replace_footprints = false,
            "--delete-extra" => options.delete_extra = true,
            "--locked-too" => options.override_locks = true,
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    let path = Path::new(board);
    let design = Design::load(schematic.as_ref())?;
    let new = !path.exists();
    let mut board = if new { Board::open_as(path, BLANK)? } else { Board::open(path)? };
    let libraries = Libraries::for_project(path.parent().unwrap_or(Path::new("")));
    libraries.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let components = design.components(&Nets::new(&design), Audience::Board);
    let variants = design.variants();
    let start = Instant::now();
    let report = match write {
        true => ecad_update::apply(&mut board, &components, &variants, &libraries, &options)?,
        false => ecad_update::preview(&mut board, &components, &variants, &libraries, &options)?,
    };
    let took = start.elapsed();
    report.changes.iter().for_each(|c| println!("{c}"));
    report.notes.iter().for_each(|n| println!("note: {n}"));
    if write && (new || !report.is_empty()) {
        std::fs::write(path, board.doc.write(Default::default()))?;
    }
    let done = if write { "made" } else { "to make" };
    let parts = components.len();
    eprintln!("{} changes {done} for {parts} parts, in {took:.1?}", report.changes.len());
    Ok(ExitCode::SUCCESS)
}
