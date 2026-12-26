//! Copies of the parts that a project uses, in the folder of the project.
//!
//! So the project opens on every computer, also in KiCad, which knows neither the parts of this
//! program nor packs. Such a library has the same name as the one it is from, and its line in the
//! table of the project says where that was. On the computer that has the same library, that one
//! counts, as it may have been improved, and the copies only stand in for what is gone. Elsewhere
//! the copies count: another library of the same name can have other parts.

use crate::footprints::packed;
use crate::{Footprint, pack};
use crate::{Libraries, Library, LibraryError, Scope, Symbol, SymbolInfo, SymbolLibrary};
use ecad_sexpr::Doc;
use std::path::Path;

/// The folder in a project that has the copies.
pub const FOLDER: &str = "parts";
/// Begins the description of such a library in the table of the project.
const MARK: &str = "Kept with the project, from ";
/// Where a library that is part of the program is from.
pub(crate) const OF_PROGRAM: &str = "the program";
/// The file with the number of the user's own parts, beside them.
const NUMBER: &str = "number";

/// How a table describes copies from there.
pub fn description(origin: &str) -> String {
    format!("{MARK}{origin}")
}

/// Where the user's own parts are from.
pub(crate) fn of_user(number: &str) -> String {
    format!("own parts {number}")
}

/// The number that tells the own parts of one user from those of another. It is a random one and
/// says nothing about the person. Empty if there is none yet.
pub(crate) fn number_of(own: &Path) -> String {
    let text = std::fs::read_to_string(own.join(NUMBER)).unwrap_or_default();
    text.trim().chars().filter(char::is_ascii_alphanumeric).take(32).collect()
}

/// The same, and makes one if there is none.
pub fn number(own: &Path) -> std::io::Result<String> {
    use std::hash::{BuildHasher, RandomState};
    let old = number_of(own);
    if !old.is_empty() {
        return Ok(old);
    }
    // Its keys come from the random numbers of the system.
    let new = format!("{:016x}", RandomState::new().hash_one(0));
    std::fs::create_dir_all(own)?;
    std::fs::write(own.join(NUMBER), format!("{new}\n"))?;
    Ok(new)
}

/// Takes the copies out of a list.
pub(crate) fn take(list: &mut Vec<Library>) -> Vec<Library> {
    let origin = |l: &Library| Some(l.description.strip_prefix(MARK)?.to_owned());
    let is_kept = |l: &mut Library| l.scope == Scope::Project && origin(l).is_some();
    let kept = list.extract_if(.., is_kept);
    kept.map(|l| Library { origin: origin(&l).unwrap_or_default(), ..l }).collect()
}

/// Puts them back, each together with the library that has its name on this computer.
pub(crate) fn give_back(list: &mut Vec<Library>, kept: Vec<Library>) {
    for (i, library) in kept.into_iter().enumerate() {
        match list.iter_mut().find(|l| l.name == library.name) {
            Some(own) => own.kept = Some(Box::new(library)),
            None => list.insert(i, library),
        }
    }
}

impl Library {
    /// Whether copies of parts from here should be with a project, as nobody else may have this
    /// library. Those of KiCad and of the tables are for the user to keep.
    pub fn is_to_keep(&self) -> bool {
        self.scope != Scope::Project
            && !self.origin.is_empty()
            && !(self.scope == Scope::BuiltIn && is_kicads(&self.name))
    }

    /// The library with only what is in the project.
    pub fn kept(&self) -> Option<&Library> {
        self.kept.as_deref()
    }

    /// Whether the copies count, and not this library.
    pub(crate) fn is_from_elsewhere(&self) -> bool {
        self.kept.as_ref().is_some_and(|k| k.origin != self.origin)
    }

    /// Both libraries, the one that counts first.
    fn both(&self) -> [Option<&Library>; 2] {
        match self.is_from_elsewhere() {
            true => [self.kept(), Some(self)],
            false => [Some(self), self.kept()],
        }
    }

    /// From the library that counts, or else from the other one. Nothing is loaded for what the
    /// project has.
    fn first<T>(
        &self,
        is_here: bool,
        read: impl Fn(&Library) -> Result<T, LibraryError>,
    ) -> Result<T, LibraryError> {
        let Some(kept) = self.kept() else { return read(self) };
        if self.is_from_elsewhere() || !is_here {
            return read(kept).or_else(|_| read(self));
        }
        read(self).or_else(|why| read(kept).map_err(|_| why))
    }

    /// What both have, by name.
    fn all<T>(
        &self,
        read: impl Fn(&Library) -> Result<Vec<T>, LibraryError>,
        name: impl Fn(&T) -> &str,
    ) -> Result<Vec<T>, LibraryError> {
        let [Some(first), Some(second)] = self.both() else { return read(self) };
        // One that cannot be read must not take the other one away.
        let (mut all, more) = match (read(first), read(second)) {
            (Ok(all), Ok(more)) => (all, more),
            (Ok(one), Err(_)) | (Err(_), Ok(one)) => return Ok(one),
            (Err(e), Err(_)) => return Err(e),
        };
        let new: Vec<T> = {
            let known: std::collections::HashSet<&str> = all.iter().map(&name).collect();
            more.into_iter().filter(|m| !known.contains(name(m))).collect()
        };
        all.extend(new);
        all.sort_by(|a, b| name(a).cmp(name(b)));
        Ok(all)
    }

    /// The names of the footprints in this library, in order.
    pub fn footprint_names(&self) -> Result<Vec<String>, LibraryError> {
        self.all(Library::own_footprint_names, String::as_str)
    }

    /// The footprints in this library by the names that files write, with what a chooser shows of
    /// them. Files that cannot be read are there with their names only.
    pub fn footprint_infos(&self) -> Result<Vec<(String, SymbolInfo)>, LibraryError> {
        self.all(Library::own_footprint_infos, |f| f.0.as_str())
    }

    /// The symbols in this library by the names that files write, with what a chooser shows of
    /// them.
    pub fn symbol_infos(&self) -> Result<Vec<(String, SymbolInfo)>, LibraryError> {
        self.all(Library::own_symbol_infos, |s| s.0.as_str())
    }

    /// Reads a single symbol. This is quick for libraries that are part of the program; of others
    /// it reads all. One from a pack outside may have to be loaded first.
    pub fn symbol(&self, name: &str) -> Result<Symbol, LibraryError> {
        self.first(self.is_here(name, |p| &p.symbols), |l| l.own_symbol(name))
    }

    /// Reads a single footprint. The same holds for one from a pack.
    pub fn footprint(&self, name: &str) -> Result<Footprint, LibraryError> {
        self.first(self.is_here(name, |p| &p.footprints), |l| l.own_footprint(name))
    }

    /// A symbol from the library itself, to be kept with the project. `None` if the one in the
    /// project counts, or is the only one that is on this computer.
    pub fn original_symbol(&self, name: &str) -> Result<Option<Symbol>, LibraryError> {
        let is_here = self.is_here(name, |p| &p.symbols);
        self.original(is_here, |l| l.own_symbol(name))
    }

    /// The same for a footprint.
    pub fn original_footprint(&self, name: &str) -> Result<Option<Footprint>, LibraryError> {
        let is_here = self.is_here(name, |p| &p.footprints);
        self.original(is_here, |l| l.own_footprint(name))
    }

    fn original<T>(
        &self,
        is_here: bool,
        read: impl Fn(&Library) -> Result<T, LibraryError>,
    ) -> Result<Option<T>, LibraryError> {
        let is_kept = || self.kept().is_some_and(|k| read(k).is_ok());
        if (self.is_from_elsewhere() || !is_here) && is_kept() {
            return Ok(None);
        }
        match read(self) {
            // Then the design has a name that leads nowhere, which the checks tell.
            Err(LibraryError::NotFound { .. }) => Ok(None),
            other => other.map(Some),
        }
    }

    /// Whether a symbol can be read without loading it from elsewhere first.
    pub fn has_symbol_here(&self, name: &str) -> bool {
        let is_kept = |l: &Library| l.own_symbol(name).is_ok();
        self.is_here(name, |p| &p.symbols) || self.kept().is_some_and(is_kept)
    }

    /// Whether a footprint can be read without loading it from elsewhere first.
    pub fn has_footprint_here(&self, name: &str) -> bool {
        let is_kept = |l: &Library| l.own_footprint(name).is_ok();
        self.is_here(name, |p| &p.footprints) || self.kept().is_some_and(is_kept)
    }

    fn is_here(&self, name: &str, of: fn(&pack::Pack) -> &[pack::PackedLibrary]) -> bool {
        let Some(pack) = &self.pack else { return true };
        let part = packed(of(pack), self).ok().and_then(|l| l.find(name));
        part.is_none_or(|p| pack.is_here(p))
    }

    /// Reads a symbol library: a file, or a folder of them.
    pub fn read_symbols(&self) -> Result<SymbolLibrary, LibraryError> {
        let [Some(first), Some(second)] = self.both() else { return self.read_own_symbols() };
        match (first.read_own_symbols(), second.read_own_symbols()) {
            (Ok(mut all), Ok(more)) => {
                let path = Path::new(&self.name);
                for (name, text) in more.single_files() {
                    if !all.names().any(|n| n == name) {
                        all.add_text(path, text)?;
                    }
                }
                Ok(all)
            }
            (Ok(one), Err(_)) | (Err(_), Ok(one)) => Ok(one),
            (Err(e), Err(_)) => Err(e),
        }
    }
}

/// Whether KiCad brings along a library of this name.
fn is_kicads(name: &str) -> bool {
    let pack = pack::of_kicad();
    pack.symbols.iter().chain(&pack.footprints).any(|l| l.name == name)
}

impl Libraries {
    /// Reads a footprint, named `Library:Name`.
    pub fn footprint(&self, id: &str) -> Result<Footprint, LibraryError> {
        let (library, name) = Libraries::find(&self.footprints, id)?;
        library.footprint(name)
    }
}

/// The text of a new table, or of this one with these libraries added. They are folders in
/// [`FOLDER`]. `None` if there is nothing to add.
pub fn table(
    old: Option<&str>,
    kind: &str,
    libraries: &[(String, String, String)],
) -> Result<Option<String>, ecad_sexpr::Error> {
    let empty = format!("({kind}\n\t(version 7)\n)\n");
    let mut doc = Doc::parse(old.unwrap_or(&empty).to_owned())?;
    let root = doc.root();
    let mut is_new = false;
    for (name, folder, origin) in libraries {
        let names = |doc: &Doc| {
            let name = |row| Some(doc.text(doc.arg(doc.find(row, "name")?, 0)?).into_owned());
            doc.find_all(root, "lib").filter_map(name).collect::<Vec<_>>()
        };
        if names(&doc).contains(name) {
            continue;
        }
        let quote = |t: &str| format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""));
        let uri = quote(&format!("${{KIPRJMOD}}/{FOLDER}/{folder}"));
        let (name, about) = (quote(name), quote(&description(origin)));
        let row = format!(
            "(lib (name {name}) (type \"KiCad\") (uri {uri}) (options \"\") (descr {about}))"
        );
        let row = doc.new_from_text(&row)?;
        doc.append(root, row);
        is_new = true;
    }
    Ok(is_new.then(|| doc.write(ecad_sexpr::Style::LibraryTable)))
}
