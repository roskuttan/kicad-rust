//! New projects: an empty page and an empty board in a folder of their own.

use crate::app::App;
use crate::question::Next;
use ecad_edit::new_id;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Writes the files of a new project and gives the path of its schematic. `path` is where it was
/// asked for, as `folder/name`. Files that exist are left alone.
fn create(path: &Path) -> Result<PathBuf, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = ["kicad_pro", "kicad_sch", "kicad_pcb"]
        .iter()
        .find_map(|e| name.strip_suffix(e)?.strip_suffix('.'))
        .unwrap_or(&name)
        .trim();
    if name.is_empty() {
        return Err("it has no name".to_owned());
    }
    let mut folder = path.parent().unwrap_or(Path::new("")).to_owned();
    if folder.file_name().is_none_or(|f| f.to_string_lossy() != name) {
        folder.push(name);
    }
    let file = |ending: &str| folder.join(format!("{name}.{ending}"));
    let project = format!(
        "{{\n  \"meta\": {{\n    \"filename\": {},\n    \"version\": 1\n  }}\n}}\n",
        json(&format!("{name}.kicad_pro"))
    );
    let files = [
        (file("kicad_pro"), project),
        (file("kicad_sch"), crate::shelf::BLANK.replace("UUID", &new_id()) + "\n"),
        (file("kicad_pcb"), crate::update::BLANK.to_owned() + "\n"),
    ];
    if let Some((there, _)) = files.iter().find(|(f, _)| f.exists()) {
        return Err(format!("{} is already there", there.display()));
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    for (path, text) in &files {
        // Never over a file that came meanwhile.
        let new = std::fs::OpenOptions::new().write(true).create_new(true).open(path);
        new.and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| e.to_string())?;
    }
    Ok(file("kicad_sch"))
}

fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

impl App {
    /// Makes a new project at a place that was chosen, and opens it. Gives its schematic.
    pub(crate) fn create(&mut self, path: &Path) -> Option<PathBuf> {
        match create(path) {
            Ok(schematic) => {
                // The guide says how to begin.
                self.guide.greets = Some(schematic.clone());
                self.looking = crate::looking::Looking::No;
                self.leave(Next::Open(schematic.clone()));
                Some(schematic)
            }
            Err(e) => {
                self.tell(format!("Could not make the project: {e}"), true);
                None
            }
        }
    }
}
