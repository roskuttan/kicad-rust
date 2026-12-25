use crate::Outcome;
use std::path::Path;
use std::process::ExitCode;

/// Makes a project of a design from another program.
pub fn run(file: &str, folder: Option<&str>) -> Outcome {
    let Some(done) = ecad_formats::import(Path::new(file), folder.map(Path::new))? else {
        return Err(format!("{file} is not a design of a program we know").into());
    };
    println!("{} design in {}", done.source, done.project.display());
    print!("{}", done.report);
    Ok(ExitCode::SUCCESS)
}
