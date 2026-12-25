use crate::{Libraries, Library, LibraryError};
use ecad_sexpr::Doc;
use std::path::{Path, PathBuf};

/// The file of a footprint in a library.
#[derive(Clone, Debug)]
pub struct Footprint {
    /// `Library:Name`.
    pub id: String,
    pub path: PathBuf,
    /// Its root is the footprint.
    pub doc: Doc,
}

impl Library {
    /// Where the library is, if it can be read.
    pub(crate) fn place(&self) -> Result<&Path, LibraryError> {
        if self.kind != "KiCad" {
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
}

impl Libraries {
    /// Reads a footprint, named `Library:Name`.
    pub fn footprint(&self, id: &str) -> Result<Footprint, LibraryError> {
        let (library, name) = Libraries::find(&self.footprints, id)?;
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
