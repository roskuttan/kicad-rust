use std::path::Path;
use std::process::ExitCode;

/// `ecad new FOLDER/NAME`
pub fn run(path: &str) -> crate::Outcome {
    let schematic = ecad_finish::create(Path::new(path))?;
    println!("made {} with an empty page, and an empty board beside it", schematic.display());
    Ok(ExitCode::SUCCESS)
}
