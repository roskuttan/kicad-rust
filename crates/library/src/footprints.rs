use crate::pack::{PackedLibrary, built_in};
use crate::{Libraries, Library, LibraryError, Scope, SymbolInfo, skim};
use ecad_sexpr::Doc;
use std::path::{Path, PathBuf};

/// The file of a footprint in a library.
#[derive(Clone, Debug)]
pub struct Footprint {
    /// `Library:Name`.
    pub id: String,
    /// For one that is part of the program, only a name for messages.
    pub path: PathBuf,
    /// Its root is the footprint.
    pub doc: Doc,
}

/// A built-in library of this name among these.
pub(crate) fn packed<'a>(
    list: &'a [PackedLibrary],
    library: &Library,
) -> Result<&'a PackedLibrary, LibraryError> {
    let unknown = || LibraryError::UnknownLibrary(library.name.clone());
    list.iter().find(|l| l.name == library.name).ok_or_else(unknown)
}

impl Library {
    /// Where the library is, if it can be read.
    pub(crate) fn place(&self) -> Result<&Path, LibraryError> {
        // `Legacy` is what tables say about symbol libraries of KiCad 5 and older.
        let old = |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lib"));
        let known =
            self.kind == "KiCad" || (self.kind == "Legacy" && self.path.as_deref().is_none_or(old));
        if !known {
            return Err(LibraryError::Unsupported {
                library: self.name.clone(),
                kind: self.kind.clone(),
            });
        }
        self.path.as_deref().ok_or_else(|| {
            let why = "a name in the path of the library is not known on this computer";
            LibraryError::File(
                self.uri.clone().into(),
                std::io::Error::new(std::io::ErrorKind::NotFound, why),
            )
        })
    }

    /// The names of the footprints in this library, in order.
    pub fn footprint_names(&self) -> Result<Vec<String>, LibraryError> {
        if self.scope == Scope::BuiltIn {
            let library = packed(&built_in().footprints, self)?;
            return Ok(library.parts.iter().map(|p| p.name.clone()).collect());
        }
        let folder = self.place()?;
        let files =
            std::fs::read_dir(folder).map_err(|e| LibraryError::File(folder.to_owned(), e))?;
        let names = files.filter_map(|f| {
            let name = f.ok()?.file_name().into_string().ok()?;
            Some(name.strip_suffix(".kicad_mod")?.to_owned())
        });
        let mut names: Vec<String> = names.collect();
        names.sort();
        Ok(names)
    }

    /// The footprints in this library by the names that files write, with what a chooser shows of
    /// them. Files that cannot be read are there with their names only.
    pub fn footprint_infos(&self) -> Result<Vec<(String, SymbolInfo)>, LibraryError> {
        if self.scope == Scope::BuiltIn {
            let library = packed(&built_in().footprints, self)?;
            return Ok(library.parts.iter().map(|p| (p.name.clone(), p.info.clone())).collect());
        }
        let folder = self.place()?;
        let info = |name: String| {
            let text = std::fs::read_to_string(folder.join(format!("{name}.kicad_mod")));
            let info = text.map(|t| skim(&t)).unwrap_or_default();
            (name.clone(), SymbolInfo { name, ..info })
        };
        Ok(self.footprint_names()?.into_iter().map(info).collect())
    }
}

impl Libraries {
    /// Reads a footprint, named `Library:Name`.
    pub fn footprint(&self, id: &str) -> Result<Footprint, LibraryError> {
        let (library, name) = Libraries::find(&self.footprints, id)?;
        if library.scope == Scope::BuiltIn {
            let pack = built_in();
            let missing =
                || LibraryError::NotFound { library: library.name.clone(), name: name.to_owned() };
            let part = packed(&pack.footprints, library)?.find(name).ok_or_else(missing)?;
            let path = PathBuf::from(format!("{}.pretty/{name}.kicad_mod", library.name));
            let text = pack.text(part).map_err(|e| LibraryError::File(path.clone(), e))?;
            let doc = Doc::parse(text).map_err(|e| LibraryError::Syntax(path.clone(), e))?;
            return Ok(Footprint { id: id.to_owned(), path, doc });
        }
        let folder = library.place()?;
        let missing =
            || LibraryError::NotFound { library: library.name.clone(), name: name.to_owned() };
        // A name must not lead out of the library.
        if name.is_empty() || name.contains(['/', '\\']) {
            return Err(missing());
        }
        let path = folder.join(format!("{name}.kicad_mod"));
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && folder.is_dir() => {
                return Err(missing());
            }
            Err(e) => return Err(LibraryError::File(path, e)),
        };
        let doc = match Doc::parse(text) {
            Ok(doc) => doc,
            Err(e) => return Err(LibraryError::Syntax(path, e)),
        };
        if !matches!(doc.head(doc.root()), Some("footprint" | "module")) {
            return Err(LibraryError::WrongFile(path));
        }
        Ok(Footprint { id: id.to_owned(), path, doc })
    }
}
