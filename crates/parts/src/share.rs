//! Makes a pack of own libraries, which others can add by an address or as a file.

use crate::Store;
use ecad_library::pack::{About, Packer, compress};
use ecad_library::{LibraryError, OWN_LIBRARY, SymbolLibrary};
use ecad_project::embed_model;
use ecad_sexpr::{Doc, NodeId, Style};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

/// A pack that is ready to be written to a file.
#[derive(Debug, Default)]
pub struct Shared {
    pub bytes: Vec<u8>,
    pub symbols: usize,
    pub footprints: usize,
    /// 3D files that are inside now.
    pub models: usize,
    /// What the pack doesn't have, or has in another way.
    pub notes: Vec<String>,
}

impl Store {
    /// The libraries in this place, by name.
    pub fn libraries(&self) -> io::Result<Vec<String>> {
        let name = |path: PathBuf| {
            let is_one = path.extension().is_some_and(|e| e == "kicad_symdir" || e == "pretty");
            Some(path.file_stem()?.to_str()?.to_owned()).filter(|_| is_one)
        };
        let all = self.folder().read_dir()?.map(|f| Ok(name(f?.path())));
        let all = all.filter_map(Result::transpose).collect::<io::Result<BTreeSet<_>>>()?;
        Ok(all.into_iter().collect())
    }

    /// How many symbols and footprints there are.
    pub fn count_parts(&self) -> Result<(usize, usize), LibraryError> {
        if !self.folder().is_dir() {
            return Ok((0, 0));
        }
        let failed = |e| LibraryError::File(self.folder().to_owned(), e);
        let (mut symbols, mut footprints) = (0, 0);
        for own in self.libraries().map_err(failed)? {
            let store = self.library(&own);
            if store.symbols().is_dir() {
                let files = ecad_library::pack::files(&store.symbols(), "kicad_sym").map_err(failed)?;
                symbols += SymbolLibrary::open(&own, &files)?.names().count();
            }
            if store.footprints().is_dir() {
                let files = ecad_library::pack::files(&store.footprints(), "kicad_mod");
                footprints += files.map_err(failed)?.len();
            }
        }
        Ok((symbols, footprints))
    }

    /// Packs these libraries, or all if none is named. The 3D files are put into the footprints,
    /// and no path of this computer is left in what others get.
    pub fn share(&self, libraries: &[String], about: About) -> Result<Shared, LibraryError> {
        let failed = |e| LibraryError::File(self.folder().to_owned(), e);
        let there = self.libraries().map_err(failed)?;
        if let Some(unknown) = libraries.iter().find(|l| !there.contains(l)) {
            return Err(LibraryError::UnknownLibrary(unknown.clone()));
        }
        let chosen = if libraries.is_empty() { &there[..] } else { libraries };
        // Everybody has a library of this name, so in a pack it is called like the pack.
        let shown = match crate::store::file_name(&about.name) {
            name if there.contains(&name) => format!("{name}_Parts"),
            name => name,
        };
        let mut packer = Packer::new(about);
        let mut out = Shared::default();
        for own in chosen {
            let store = self.library(own);
            let name = if own == OWN_LIBRARY { &shown } else { own };
            let mut symbols = SymbolLibrary::open(name, &[])?;
            for (path, mut doc) in read_all(&store.symbols(), "kicad_sym")? {
                without_paths(&mut doc, &file_name(&path), &mut out.notes);
                lead_to(&mut doc, &shown);
                symbols.add_text(&path, doc.write(Style::Normal))?;
            }
            out.symbols += symbols.names().count();
            let mut footprints = Vec::new();
            for (path, mut doc) in read_all(&store.footprints(), "kicad_mod")? {
                let own = file_name(&path);
                out.models += take_models_in(&mut doc, &own, true, &mut out.notes);
                without_paths(&mut doc, &own, &mut out.notes);
                footprints.push(Ok((own, doc.write(Style::Normal))));
                out.footprints += 1;
            }
            if symbols.names().next().is_some() {
                packer.add_symbol_library(name, "", &symbols)?;
            }
            if !footprints.is_empty() {
                packer.add_footprint_texts(name, "", footprints).map_err(failed)?;
            }
        }
        out.bytes = packer.write(compress);
        Ok(out)
    }
}

/// The files of a library in order. There are none if it has no such folder.
fn read_all(folder: &Path, ending: &str) -> Result<Vec<(PathBuf, Doc)>, LibraryError> {
    if !folder.is_dir() {
        return Ok(Vec::new());
    }
    let failed = |e| LibraryError::File(folder.to_owned(), e);
    let read = |path: PathBuf| {
        let text = std::fs::read_to_string(&path);
        let text = text.map_err(|e| LibraryError::File(path.clone(), e))?;
        match Doc::parse(text) {
            Ok(doc) => Ok((path, doc)),
            Err(e) => Err(LibraryError::Syntax(path, e)),
        }
    };
    ecad_library::pack::files(folder, ending).map_err(failed)?.into_iter().map(read).collect()
}

fn file_name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Whether a text is the path of a file on this computer. These often have the name of a person.
fn is_local(text: &str) -> bool {
    let mut letters = text.chars();
    let drive = letters.next().is_some_and(|c| c.is_ascii_alphabetic())
        && letters.next() == Some(':')
        && matches!(letters.next(), Some('/' | '\\'));
    let home = text.starts_with('~') && text[1..].starts_with(['/', '\\']);
    let root = text.starts_with('/') && text[1..].contains('/');
    drive || home || root || text.starts_with("\\\\") || text.starts_with("file:")
}

/// Puts the 3D files that a footprint names into it, and gives their number. For others, a path
/// that leads nowhere is taken out.
pub(crate) fn take_models_in(
    doc: &mut Doc,
    own: &str,
    for_others: bool,
    notes: &mut Vec<String>,
) -> usize {
    let root = doc.root();
    let models: Vec<NodeId> = doc.find_all(root, "model").collect();
    let mut inside: Vec<String> = Vec::new();
    let mut lines = String::new();
    for model in models {
        let Some(name) = doc.arg(model, 0) else { continue };
        let path = doc.text(name).into_owned();
        // Those of KiCad are in the program, others are named by a variable that everybody has.
        if !is_local(&path) {
            continue;
        }
        let file = path.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
        match std::fs::read(&path) {
            Ok(bytes) => {
                if !inside.contains(&file) {
                    lines += &embed_model(&file, &bytes);
                    inside.push(file.clone());
                }
                doc.set_str(name, &format!("kicad-embed://{file}"));
            }
            Err(e) => {
                notes.push(format!("{own}: its 3D file {file} could not be taken along: {e}"));
                if for_others {
                    doc.remove_where(root, |_, c| c == model);
                }
            }
        }
    }
    if inside.is_empty() {
        return 0;
    }
    let old = doc.find(root, "embedded_files");
    let text = format!("(embedded_files {lines})");
    if let Ok(new) = doc.new_from_text(&text) {
        match old {
            Some(old) => {
                let files: Vec<NodeId> = doc.children(new).skip(1).collect();
                files.into_iter().for_each(|f| doc.append(old, f));
            }
            None => doc.append(root, new),
        }
    }
    inside.len()
}

/// Gives footprints of the own library the name that it has in the pack.
fn lead_to(doc: &mut Doc, shown: &str) {
    let symbols: Vec<NodeId> = doc.find_all(doc.root(), "symbol").collect();
    for symbol in symbols {
        let fields: Vec<NodeId> = doc.find_all(symbol, "property").collect();
        for field in fields {
            let (Some(name), Some(value)) = (doc.arg(field, 0), doc.arg(field, 1)) else {
                continue;
            };
            let old = doc.text(value).into_owned();
            let footprint = old.strip_prefix(OWN_LIBRARY).and_then(|f| f.strip_prefix(':'));
            if let Some(footprint) = footprint.filter(|_| doc.text(name) == "Footprint") {
                doc.set_str(value, &format!("{shown}:{footprint}"));
            }
        }
    }
}

/// Empties fields that name a file of this computer.
fn without_paths(doc: &mut Doc, own: &str, notes: &mut Vec<String>) {
    let mut open = vec![doc.root()];
    while let Some(list) = open.pop() {
        open.extend(doc.children(list).filter(|&c| doc.head(c).is_some()));
        if doc.head(list) != Some("property") {
            continue;
        }
        let (Some(name), Some(value)) = (doc.arg(list, 0), doc.arg(list, 1)) else { continue };
        if is_local(&doc.text(value)) {
            let name = doc.text(name).into_owned();
            notes.push(format!(
                "{own}: its field {name} named a file of this computer, so it is empty"
            ));
            doc.set_str(value, "");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_local;

    #[test]
    fn paths_of_this_computer_are_known() {
        for path in ["/home/a/x.step", "C:\\Users\\a\\x.step", "D:/x.step", "~/x.pdf", "file:///x"]
        {
            assert!(is_local(path), "{path}");
        }
        for text in ["", "~", "/", "https://a.b/c.pdf", "${KICAD10_3DMODEL_DIR}/a.step", "SOT-23"] {
            assert!(!is_local(text), "{text}");
        }
    }
}
