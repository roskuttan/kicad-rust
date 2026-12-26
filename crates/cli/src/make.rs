use crate::route::follow;
use ecad_board::{BLANK, Board};
use ecad_compute::{Choice, Compute};
use ecad_erc::{Settings, Severity};
use ecad_finish::{How, Wish};
use ecad_library::Libraries;
use ecad_schematic::Design;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

/// The folder for the files, next to the board.
const FOLDER: &str = "fabrication";

/// `ecad make SCHEMATIC [-o BOARD] [--to FOLDER] [--layers N] [--shape SHAPE|DRAWING] [--seconds N] [--anyway]`
pub fn run(schematic: &str, options: &[&str]) -> crate::Outcome {
    let schematic = Path::new(schematic);
    let (mut path, mut folder, mut seconds) = (schematic.with_extension("kicad_pcb"), None, None);
    let (mut anyway, mut layers, mut shape) = (false, None, None);
    let mut taken = crate::shape::Taken::default();
    let mut options = options.iter();
    while let Some(o) = options.next() {
        let mut next = || options.next().ok_or(format!("expected something after {o}"));
        match *o {
            "-o" => path = PathBuf::from(next()?),
            "--to" => folder = Some(PathBuf::from(next()?)),
            "--seconds" => seconds = Some(Duration::from_secs(next()?.parse()?)),
            "--layers" => layers = Some(crate::layers::number(next()?)?),
            "--shape" => shape = Some(next()?),
            "--anyway" => anyway = true,
            name @ ("--line" | "--gap" | "--unit") => drop(taken.option(name, next()?)?),
            _ => return Err(format!("unknown option {o}").into()),
        }
    }
    let shape = shape.map(|words| crate::shape::Shape::of(words, &taken)).transpose()?;
    let folder = folder.unwrap_or_else(|| path.with_file_name(FOLDER));

    let design = Design::load(schematic)?;
    design.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let libraries = Libraries::for_project(schematic.parent().unwrap_or(Path::new("")));
    libraries.warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    let found = ecad_erc::check(&design, &Settings::of(&design), Some(&libraries));
    let is_error =
        |f: &&ecad_erc::Finding<_>| f.severity == Severity::Error && f.excluded.is_none();
    let mistakes = found.iter().filter(is_error).count();

    let is_new = !path.exists();
    let mut board = if is_new { Board::open_as(&path, BLANK)? } else { Board::open(&path)? };
    if let Some(form) = &shape {
        crate::shape::draw(&mut board, form)?;
    }
    let compute = Compute::new(Choice::default());
    let update = ecad_update::Options::default();
    let wish = Wish { update: &update, anew: false, layers, how: How::default(), show: &|_| {} };
    let (built, is_stopped) = follow(seconds, |watch| {
        ecad_finish::build_with(&design, board, &libraries, wish, &compute, watch)
    });
    let mut built = built?;
    std::fs::write(&path, built.board.doc.write(Default::default()))?;
    ecad_finish::keep(&mut built.board, &path)?;
    let board = &built.board;
    crate::parts::keep_with(&design, schematic)?;
    println!(
        "{} {}: {} parts, {} tracks and {} vias",
        if is_new { "made" } else { "changed" },
        path.display(),
        board.footprints.len(),
        board.tracks.len(),
        board.vias.len(),
    );
    built.layers.iter().for_each(|l| println!("  {l}"));
    built.signals.told().iter().for_each(|l| println!("  {l}"));
    built.notes.iter().for_each(|l| println!("  {l}"));
    built.update.notes.iter().filter(|n| n.kind.is_error()).for_each(|n| println!("  {n}"));

    if mistakes > 0 {
        eprintln!("The schematic has {mistakes} mistakes; `ecad erc` lists them");
    }
    crate::fab::tell(&built.doubts);
    crate::names::tell(&crate::names::find(board));
    if is_stopped {
        eprintln!("The time was up before everything was tried");
    }
    let is_good = mistakes == 0 && built.doubts.is_empty();
    if !is_good && !anyway {
        eprintln!("So there are no files for the factory yet; --anyway writes them all the same");
        return Ok(ExitCode::FAILURE);
    }
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    std::fs::create_dir_all(&folder)?;
    for f in ecad_finish::files(board, &name) {
        let file = folder.join(&f.name);
        std::fs::write(&file, &f.bytes)?;
        println!("wrote {}: {}", file.display(), f.about);
    }
    crate::fab::tell_unordered(board);
    Ok(if is_good { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
