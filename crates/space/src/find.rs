//! Finds the files of models. Boards often name files that have since been moved or replaced.

use crate::Source;
use ecad_board::Board;
use ecad_library::Places;
use ecad_sexpr::NodeId;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Best first.
const ENDINGS: [&str; 8] = ["step", "stp", "stpz", "step.gz", "stp.gz", "wrl", "wrz", "wrl.gz"];

/// Remembers what it has seen of the disk, so make a new one to look again.
#[derive(Debug, Default)]
pub struct Finder {
    places: Places,
    known: HashMap<String, Option<Source>>,
    /// Files by their plain names, for each folder.
    folders: HashMap<PathBuf, HashMap<String, PathBuf>>,
    /// The folders `*.3dshapes` of KiCad's library.
    library: Option<Vec<PathBuf>>,
}

impl Finder {
    pub fn new(places: Places) -> Finder {
        Finder { places, ..Finder::default() }
    }

    /// A model of this footprint. Files that are inside are in the footprint or in the board.
    pub fn find(&mut self, board: &Board, footprint: NodeId, name: &str) -> Option<Source> {
        if let Some(inside) = name.strip_prefix("kicad-embed://") {
            let doc = &board.doc;
            let word = |f, what| Some(doc.text(doc.arg(doc.find(f, what)?, 0)?).into_owned());
            let is_it = |f: &NodeId| word(*f, "name").is_some_and(|n| n == inside);
            let look = |node| {
                let file = doc.find_all(doc.find(node, "embedded_files")?, "file").find(is_it)?;
                Some(word(file, "checksum").unwrap_or_default())
            };
            let sum = look(footprint).or_else(|| look(doc.root()))?;
            return Some(Source::Embedded(inside.to_owned(), sum));
        }
        if let Some(found) = self.known.get(name) {
            return found.clone();
        }
        let found = self.look(name);
        self.known.insert(name.to_owned(), found.clone());
        found
    }

    /// Files come first, as they may be newer or changed. The program's own models are there when
    /// KiCad's are not.
    fn look(&mut self, name: &str) -> Option<Source> {
        self.file(name).map(Source::File).or_else(|| built_in(name).map(Source::BuiltIn))
    }

    fn file(&mut self, name: &str) -> Option<PathBuf> {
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

/// The program's own model of this name, also if it has moved to another library.
fn built_in(name: &str) -> Option<usize> {
    static KNOWN: OnceLock<HashMap<String, Vec<(&str, usize)>>> = OnceLock::new();
    let known = KNOWN.get_or_init(|| {
        let mut known: HashMap<String, Vec<_>> = HashMap::new();
        for (i, name) in ecad_models::built_in().names().enumerate() {
            let (folder, own) = name.split_once('/').unwrap_or(("", name));
            known.entry(plain(own)).or_default().push((folder, i));
        }
        known
    });
    let name = name.replace('\\', "/");
    let mut parts = name.rsplit('/');
    let all = known.get(&plain(parts.next()?))?;
    // The names say what a package is, whatever the folder is called.
    let folder = parts.next().filter(|f| f.ends_with(".3dshapes"))?;
    Some(all.iter().find(|(f, _)| *f == folder).or(all.first())?.1)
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
    fn has_models_without_kicad() {
        let board = Board::parse("(kicad_pcb (version 20240108))").unwrap();
        let mut finder = Finder::default();
        let mut find = |name: &str| match finder.find(&board, board.doc.root(), name) {
            Some(Source::BuiltIn(i)) => ecad_models::built_in().names().nth(i),
            _ => None,
        };
        let r = Some("Resistor_SMD.3dshapes/R_0603_1608Metric");
        assert_eq!(find("${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.step"), r);
        assert_eq!(find("${KISYS3DMOD}/Resistor_SMD.3dshapes/R_0603_1608Metric.wrl"), r);
        assert_eq!(find("C:\\old\\Resistors.3dshapes\\R_0603_1608Metric.wrl"), r);
        assert_eq!(find("/home/me/R_0603_1608Metric.step"), None);
        assert_eq!(find("${KICAD10_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0604.step"), None);
        assert_eq!(find(""), None);
    }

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
        let mut find = |name: &str| match finder.find(&board, board.doc.root(), name) {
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
