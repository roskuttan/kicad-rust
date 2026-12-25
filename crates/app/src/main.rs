use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
ecad-app: opens a KiCad project, board or schematic in a window

  ecad-app [FILE.kicad_pro | FILE.kicad_pcb | FILE.kicad_sch]

A design of another program, such as FILE.PcbDoc or FILE.brd, becomes a KiCad project in a new folder first.
";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let file = args.next().map(PathBuf::from);
    let wants_help =
        file.as_ref().is_some_and(|f| f.as_os_str().to_string_lossy().starts_with('-'));
    if wants_help || args.next().is_some() {
        print!("{HELP}");
        return ExitCode::from(2);
    }
    match ecad_app::window::run(file) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
