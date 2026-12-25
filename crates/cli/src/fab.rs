use crate::Outcome;
use ecad_board::Board;
use ecad_fab::{
    ExcellonOptions, GerberOptions, Job, PlaceOptions, Stamp, excellon, gerbers, origin, place,
};
use ecad_geom::Pt;
use std::path::Path;
use std::process::ExitCode;

/// Writes everything a board house needs into `folder`.
pub fn run(board: &str, folder: &str, options: &[&str]) -> Outcome {
    let from_origin = match options {
        [] => false,
        ["--drill-origin"] => true,
        _ => return Err(format!("unknown options: {}", options.join(" ")).into()),
    };
    let path = Path::new(board);
    let board = Board::open(path)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let job = Job { board: &board, name: &name, stamp: &Stamp::now() };
    let origin = if from_origin { origin(&board) } else { Pt::default() };

    let mut files = gerbers(&job, &GerberOptions { origin, ..GerberOptions::default() });
    files.extend(excellon(&job, &ExcellonOptions { origin, ..ExcellonOptions::default() }));
    files.push(place(&job, &PlaceOptions { origin, csv: true, ..PlaceOptions::default() }));
    std::fs::create_dir_all(folder)?;
    for f in &files {
        std::fs::write(Path::new(folder).join(&f.name), &f.text)?;
        println!("{}", f.name);
    }
    Ok(ExitCode::SUCCESS)
}
