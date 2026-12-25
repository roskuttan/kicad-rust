//! Writes an import as files KiCad 10 and newer read.

mod board;
mod project;
mod rules;
mod text;

pub use text::Text;

use crate::Import;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// The files of a project, by their place in its folder.
#[derive(Clone, Debug, Default)]
pub struct Written {
    /// The project's name, so also that of its main files.
    pub name: String,
    pub files: BTreeMap<PathBuf, Vec<u8>>,
}

impl Written {
    fn add(&mut self, path: impl Into<PathBuf>, content: impl Into<Vec<u8>>) {
        self.files.insert(path.into(), content.into());
    }

    pub fn text(&self, path: impl AsRef<Path>) -> Option<&str> {
        std::str::from_utf8(self.files.get(path.as_ref())?).ok()
    }

    /// Puts the files into `folder`, which must not exist yet or be empty.
    pub fn save(&self, folder: &Path) -> io::Result<()> {
        if folder.read_dir().is_ok_and(|mut all| all.next().is_some()) {
            let there = format!("{} is not empty", folder.display());
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, there));
        }
        for (path, content) in &self.files {
            let path = folder.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(path, content)?;
        }
        Ok(())
    }
}

impl Import {
    /// All files of the project.
    pub fn write(&self) -> Written {
        let name = file_name(&self.name);
        let mut out = Written { name: name.clone(), files: BTreeMap::new() };
        out.add(format!("{name}.kicad_pro"), project::write(self, &name));
        if let Some(b) = &self.board {
            out.add(format!("{name}.kicad_pcb"), board::write(b));
            let footprints = board::library(b);
            let mut table = String::from("(fp_lib_table\n  (version 7)\n");
            let mut last = "";
            for (library, footprint, content) in &footprints {
                if library != last {
                    table += &format!(
                        "  (lib (name {n})(type \"KiCad\")(uri {u})(options \"\")(descr \"\"))\n",
                        n = text::quoted(library),
                        u = text::quoted(&format!("${{KIPRJMOD}}/{}.pretty", file_name(library))),
                    );
                    last = library;
                }
                let file = format!("{}.kicad_mod", file_name(footprint));
                out.add(
                    Path::new(&format!("{}.pretty", file_name(library))).join(file),
                    content.as_str(),
                );
            }
            if !footprints.is_empty() {
                out.add("fp-lib-table", table + ")\n");
            }
        }
        if let Some(rules) = rules::write(&self.rules) {
            out.add(format!("{name}.kicad_dru"), rules);
        }
        for (file, content) in &self.models {
            out.add(Path::new(MODELS).join(file), content.as_slice());
        }
        out
    }
}

/// The folder for 3D models.
const MODELS: &str = "models";

/// A name without what file systems do not allow.
pub fn file_name(name: &str) -> String {
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    let clean: String = name.trim().chars().map(|c| if bad(c) { '_' } else { c }).collect();
    let clean = clean.trim_end_matches(['.', ' ']);
    if clean.is_empty() { "unnamed".to_owned() } else { clean.to_owned() }
}
