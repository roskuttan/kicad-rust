//! Finds the files of models. Boards often name files that have since been moved or replaced.

use crate::Source;
use ecad_board::Board;
use ecad_library::Places;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Best first.
const ENDINGS: [&str; 8] = ["step", "stp", "stpz", "step.gz", "stp.gz", "wrl", "wrz", "wrl.gz"];

/// Remembers what it has seen of the disk, so make a new one to look again.
#[derive(Debug, Default)]
pub struct Finder {
    places: Places,
    known: HashMap<String, Option<PathBuf>>,
    /// Files by their plain names, for each folder.
    folders: HashMap<PathBuf, HashMap<String, PathBuf>>,
    /// The folders `*.3dshapes` of KiCad's library.
    library: Option<Vec<PathBuf>>,
}

impl Finder {
    pub fn new(places: Places) -> Finder {
        Finder { places, ..Finder::default() }
    }

    pub fn find(&mut self, board: &Board, name: &str) -> Option<Source> {
        if let Some(inside) = name.strip_prefix("kicad-embed://") {
            let doc = &board.doc;
            let all = doc.find(doc.root(), "embedded_files")?;
            let word = |f, what| Some(doc.text(doc.arg(doc.find(f, what)?, 0)?).into_owned());
            let file = doc
                .find_all(all, "file")
                .find(|f| word(*f, "name").is_some_and(|n| n == inside))?;
            let sum = word(file, "checksum").unwrap_or_default();
            return Some(Source::Embedded(inside.to_owned(), sum));
        }
        if let Some(found) = self.known.get(name) {
            return found.clone().map(Source::File);
        }
        let found = self.look(name);
        self.known.insert(name.to_owned(), found.clone());
        found.map(Source::File)
    }

    fn look(&mut self, name: &str) -> Option<PathBuf> {
        if name.is_empty() {
            return None;
        }
        // What older versions called the library.
        let name = name.replace("KISYS3DMOD", "KICAD6_3DMODEL_DIR").replace('\\', "/");
        let path = self.places.path(&name);
        if let Some(p) = path.as_ref().filter(|p| p.is_file()) {
            return Some(p.clone());
        }
        let wanted = plain(name.rsplit('/').next()?);
        // The same model in another format, or written a little differently.
        if let Some(p) =
            path.as_deref().and_then(Path::parent).and_then(|f| self.in_folder(f, &wanted))
        {
            return Some(p);
        }
        // From a folder of KiCad's library, wherever that was.
        let folder = name.rsplit('/').nth(1).filter(|f| f.ends_with(".3dshapes"))?.to_owned();
        let project = self.places.project.clone();
        if let Some(p) = self.in_folder(&project.join(&folder), &wanted) {
            return Some(p);
        }
        let folders = self.library().to_vec();
        let same = |f: &&PathBuf| f.file_name().is_some_and(|n| *n == *folder);
        let (first, others): (Vec<_>, Vec<_>) = folders.iter().partition(same);
        first.into_iter().chain(others).find_map(|f| self.in_folder(f, &wanted))
    }

    fn library(&mut self) -> &[PathBuf] {
        let places = &self.places;
        self.library.get_or_insert_with(|| {
            let root = places.path("${KICAD10_3DMODEL_DIR}");
            let inside = root.and_then(|r| std::fs::read_dir(r).ok());
            let paths = inside.into_iter().flatten().filter_map(|e| Some(e.ok()?.path()));
            let mut out: Vec<_> =
                paths.filter(|p| p.extension().is_some_and(|e| e == "3dshapes")).collect();
            out.sort();
            out
        })
    }

    fn in_folder(&mut self, folder: &Path, wanted: &str) -> Option<PathBuf> {
        if let Some(files) = self.folders.get(folder) {
            return files.get(wanted).cloned();
        }
        let mut files: HashMap<String, PathBuf> = HashMap::new();
        let inside = std::fs::read_dir(folder).into_iter().flatten();
        for path in inside.filter_map(|e| Some(e.ok()?.path())) {
            let rank = |p: &Path| {
                let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase());
                ENDINGS.iter().position(|e| {
                    name.as_ref().and_then(|n| n.strip_suffix(e)).is_some_and(|n| n.ends_with('.'))
                })
            };
            let (Some(own), Some(name)) = (rank(&path), path.file_name()) else { continue };
            let slot = files.entry(plain(&name.to_string_lossy())).or_insert_with(|| path.clone());
            if rank(slot).is_none_or(|r| own < r) {
                *slot = path;
            }
        }
        let found = files.get(wanted).cloned();
        self.folders.insert(folder.to_owned(), files);
        found
    }
}

/// A file's name without its ending and without what tends to change.
fn plain(name: &str) -> String {
    let name = name.to_lowercase();
    let name = name.strip_suffix(".gz").unwrap_or(&name);
    let stem = name.rsplit_once('.').filter(|(_, e)| ENDINGS.contains(e)).map_or(name, |n| n.0);
    stem.replace(['-', ' '], "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_moved_and_renamed_files() {
        let root = std::env::temp_dir().join(format!("ecad-find-{}", std::process::id()));
        let library = root.join("library/3dmodels");
        for file in ["R_SMD.3dshapes/R_0603.step", "C.3dshapes/C_1.wrl", "C.3dshapes/C_1.step"] {
            let path = library.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        let places = Places {
            project: root.join("project"),
            installed: root.join("library"),
            ..Places::default()
        };
        let mut finder = Finder::new(places);
        let board = Board::parse("(kicad_pcb (version 20240108))").unwrap();
        let mut find = |name: &str| match finder.find(&board, name) {
            Some(Source::File(p)) => {
                p.strip_prefix(&library).ok().map(|p| p.to_string_lossy().replace('\\', "/"))
            }
            _ => None,
        };
        let r = Some("R_SMD.3dshapes/R_0603.step".to_owned());
        assert_eq!(find("${KICAD6_3DMODEL_DIR}/R_SMD.3dshapes/R_0603.wrl"), r);
        assert_eq!(find("${KISYS3DMOD}/R_SMD.3dshapes/r-0603.wrl"), r);
        assert_eq!(find("C:\\old\\Resistors.3dshapes\\R_0603.wrl"), r);
        // Asked for by its whole name.
        assert_eq!(
            find("${KICAD9_3DMODEL_DIR}/C.3dshapes/C_1.wrl"),
            Some("C.3dshapes/C_1.wrl".to_owned())
        );
        assert_eq!(
            find("${KICAD9_3DMODEL_DIR}/C.3dshapes/C_1.stp"),
            Some("C.3dshapes/C_1.step".to_owned())
        );
        assert_eq!(find("${KICAD9_3DMODEL_DIR}/C.3dshapes/C_2.wrl"), None);
        assert_eq!(find("kicad-embed://R_0603.step"), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
