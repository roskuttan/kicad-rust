use crate::Outcome;
use ecad_formats::Goal;
use std::path::Path;
use std::process::ExitCode;

/// Makes a project of a design from another program.
pub fn run(file: &str, folder: Option<&str>) -> Outcome {
    let goal = match folder {
        Some(f) => Goal::Folder(Path::new(f)),
        None => Goal::Beside(None),
    };
    let Some(done) = ecad_formats::import(Path::new(file), goal)? else {
        return Err(format!("{file} is not a design of a program we know").into());
    };
    println!("{} design in {}", done.source, done.project.display());
    print!("{}", done.report);
    Ok(ExitCode::SUCCESS)
}
