//! Finds the files that a schematic names: beside it, inside it, or in a folder for models.

use ecad_library::Places;
use ecad_project::{embedded_file, embedded_file_in};
use ecad_schematic::Design;
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

/// What the names of files start with that are inside the schematic.
const EMBEDDED: &str = "kicad-embed://";

/// Where the libraries of a schematic are.
#[derive(Debug, Default)]
pub struct Sources {
    places: Places,
    /// A folder with models that all projects use.
    shared: Option<PathBuf>,
    embedded: HashMap<String, Vec<u8>>,
}

impl Sources {
    /// The usual places for the user who runs this.
    pub fn of(design: &Design) -> Sources {
        let folder = design.pages.first().and_then(|(path, _)| path.parent());
        Sources {
            places: Places::of_user(folder.unwrap_or(Path::new(""))),
            shared: std::env::var_os("SPICE_LIB_DIR").map(PathBuf::from),
            embedded: embedded(design),
        }
    }

    /// The project's folder.
    pub fn folder(&self) -> &Path {
        &self.places.project
    }

    /// Finds a file that a schematic names, or a library in the folder `beside`.
    pub fn find(&self, name: &str, beside: Option<&Path>) -> Option<PathBuf> {
        if let Some(file) = name.strip_prefix(EMBEDDED) {
            return self.embedded.contains_key(file).then(|| PathBuf::from(name));
        }
        let plain = name.replace('\\', "/");
        let beside = beside.map(|folder| folder.join(&plain));
        let shared = || Some(self.shared.as_ref()?.join(&plain));
        let is_there = |path: &PathBuf| path.is_file();
        let usual = || self.places.path(name).filter(is_there);
        beside.filter(is_there).or_else(usual).or_else(|| shared().filter(is_there))
    }

    /// Whether this file is inside the schematic.
    pub fn is_embedded(&self, path: &Path) -> bool {
        inside(&path.to_string_lossy()).is_some()
    }

    pub fn read(&self, path: &Path) -> Result<Vec<u8>> {
        let text = path.to_string_lossy();
        match inside(&text) {
            Some(name) => {
                self.embedded.get(name).cloned().ok_or_else(|| Error::from(ErrorKind::NotFound))
            }
            None => std::fs::read(path),
        }
    }
}

/// The name of an embedded file. SPICE may have put a folder in front of it.
fn inside(path: &str) -> Option<&str> {
    path.rfind(EMBEDDED).map(|at| &path[at + EMBEDDED.len()..])
}

/// The files inside the schematic that a field of a symbol names.
fn embedded(design: &Design) -> HashMap<String, Vec<u8>> {
    let mut all = HashMap::new();
    let fields = design.pages.iter().flat_map(|(_, p)| &p.symbols).flat_map(|s| &s.fields);
    for name in fields.filter_map(|f| f.value.strip_prefix(EMBEDDED)) {
        let mut pages = design.pages.iter();
        if !all.contains_key(name)
            && let Some(file) = pages.find_map(|(_, page)| {
                let mut symbols = page.library.iter();
                let in_symbol = || symbols.find_map(|l| embedded_file_in(&page.doc, l.node, name));
                embedded_file(&page.doc, name).or_else(in_symbol)
            })
        {
            all.insert(name.to_owned(), file);
        }
    }
    all
}
