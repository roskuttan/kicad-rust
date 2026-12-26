use crate::Outcome;
use ecad_fab::{ExcellonOptions, GerberOptions, Job, Stamp, assembly, excellon, gerbers, origin, test_points};
use ecad_finish::Doubt;
use ecad_geom::Pt;
use std::path::Path;
use std::process::ExitCode;

/// Writes everything a board house needs into `folder`.
pub fn run(board: &str, folder: &str, options: &[&str]) -> Outcome {
    let (variant, options) = crate::variants::taken(options)?;
    let from_origin = match options[..] {
        [] => false,
        ["--drill-origin"] => true,
        _ => return Err(format!("unknown options: {}", options.join(" ")).into()),
    };
    let path = Path::new(board);
    let mut board = crate::variants::board(path, variant)?;
    ecad_connect::settle_nets(&mut board);
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let job = Job { board: &board, name: &name, stamp: &Stamp::now() };
    let origin = if from_origin { origin(&board) } else { Pt::default() };

    let mut files = gerbers(&job, &GerberOptions { origin, ..GerberOptions::default() });
    files.extend(excellon(&job, &ExcellonOptions { origin, ..ExcellonOptions::default() }));
    files.push(test_points(&job, origin));
    files.extend(assembly(&job, origin).into_iter().flat_map(|a| [a.places, a.parts]));
    std::fs::create_dir_all(folder)?;
    for f in &files {
        std::fs::write(Path::new(folder).join(&f.name), &f.text)?;
        println!("{}", f.name);
    }
    if let Some(map) = ecad_paper::drill_map(&board, &name) {
        let file = format!("{name}-drill-map.pdf");
        std::fs::write(Path::new(folder).join(&file), map)?;
        println!("{file}");
    }
    let doubts = ecad_finish::doubts(&board, false);
    tell(&doubts);
    tell_unordered(&board);
    Ok(if doubts.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// Says what is not finished, so that nobody orders such a board without knowing.
pub fn tell(doubts: &[Doubt]) {
    for (i, d) in doubts.iter().enumerate() {
        eprintln!("{}{}", if i == 0 { "Not finished: " } else { "              " }, d.text);
    }
}

/// Says which parts nobody can order yet. The board can be made all the same.
pub fn tell_unordered(board: &ecad_board::Board) {
    const SHOWN: usize = 12;
    let all = ecad_fab::without_order_number(board);
    if all.is_empty() {
        return;
    }
    let more = all.len().saturating_sub(SHOWN);
    let names = all[..all.len() - more].join(", ");
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    eprintln!("No order number in the list of parts: {names}{more}. The field MPN is the place for it");
}
