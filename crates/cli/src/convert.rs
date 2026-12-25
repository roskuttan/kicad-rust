use ecad_schematic::Design;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Makes files of today from schematics, with their project, and symbol libraries of KiCad 5 and
/// older. The old ones stay as they are.
pub fn run(files: &[&str]) -> crate::Outcome {
    let (force, files): (Vec<_>, Vec<_>) = files.iter().copied().partition(|f| *f == "--replace");
    for file in files {
        let path = Path::new(file);
        let new = converted(path).map_err(|e| format!("{file}: {e}"))?;
        let there = new.iter().find(|(p, _)| p.exists());
        if let Some((there, _)) = there.filter(|_| force.is_empty()) {
            return Err(
                format!("{} is there already; --replace overwrites it", there.display()).into()
            );
        }
        for (path, text) in new {
            std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
            println!("{}", path.display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

type Files = Vec<(PathBuf, String)>;

fn converted(path: &Path) -> Result<Files, Box<dyn std::error::Error>> {
    if ecad_schematic::is_old(path) {
        let design = Design::load(path)?;
        design.warnings.iter().for_each(|w| eprintln!("{w}"));
        let pages = design.pages.into_iter();
        let mut files: Files =
            pages.map(|(p, page)| (p, page.doc.write(Default::default()))).collect();
        let project = path.with_extension("kicad_pro");
        if let (false, Some(json)) = (project.exists(), ecad_project::new_beside(path)) {
            files.push((project, format!("{json:#}\n")));
        }
        return Ok(files);
    }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lib")) {
        let text = ecad_library::converted(path)?;
        let text = ecad_sexpr::Doc::parse(text)?.write(Default::default());
        return Ok(vec![(path.with_extension("kicad_sym"), text)]);
    }
    Err("expected a .sch or .lib file of KiCad 5 or older".into())
}

/// Reads a schematic for a command that changes it.
pub fn load_to_change(path: &Path) -> Result<Design, Box<dyn std::error::Error>> {
    if ecad_schematic::is_old(path) {
        let path = path.display();
        let why =
            format!("{path} is of KiCad 5 or older. Make new files with `ecad convert {path}`");
        return Err(why.into());
    }
    Ok(Design::load(path)?)
}
