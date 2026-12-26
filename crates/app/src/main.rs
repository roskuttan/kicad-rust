use ecad_app::{install, start, window};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

const HELP: &str = "\
Falkonda: opens a KiCad project, board or schematic in a window

  ecad-app [--look] [FILE.kicad_pro | FILE.kicad_pcb | FILE.kicad_sch]
  ecad-app --install | --remove

With --look nothing can be changed.

A design of another program, such as FILE.PcbDoc or FILE.brd, becomes a KiCad project in a new folder first.

--install puts the program into the app menu (Linux), --remove takes it away again. So does a double click
on the program while its name begins with \"Install\".
";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    let result = if args.peek().is_some_and(|a| a == "--install") {
        put_in_menu(false)
    } else if args.peek().is_some_and(|a| a == "--remove") {
        take_from_menu()
    } else if args.peek().is_none()
        && std::env::current_exe().is_ok_and(|program| install::is_installer(&program))
    {
        put_in_menu(true)
    } else {
        let looks_only = args.next_if(|a| a == "--look").is_some();
        let file = args.next().map(PathBuf::from);
        let wants_help =
            file.as_ref().is_some_and(|f| f.as_os_str().to_string_lossy().starts_with('-'));
        if wants_help || args.next().is_some() {
            print!("{HELP}");
            return ExitCode::from(2);
        }
        start::run(file, looks_only)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            start::report(&e.to_string());
            ExitCode::FAILURE
        }
    }
}

fn put_in_menu(open: bool) -> Result<(), window::Error> {
    if !cfg!(target_os = "linux") {
        return Err("only Linux has this menu".into());
    }
    let data = install::data_folder().ok_or("there is no home folder")?;
    let program = install::install(&std::env::current_exe()?, &data)
        .map_err(|e| format!("Falkonda could not be installed in {}: {e}", data.display()))?;
    println!("Falkonda is in the app menu now.");
    if open {
        Command::new(program).spawn()?;
    }
    Ok(())
}

fn take_from_menu() -> Result<(), window::Error> {
    let data = install::data_folder().ok_or("there is no home folder")?;
    install::remove(&data).map_err(|e| format!("Falkonda could not be removed: {e}"))?;
    println!("Falkonda is gone from the app menu. Your designs and settings stay.");
    Ok(())
}
