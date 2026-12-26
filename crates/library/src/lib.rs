//! The libraries that a project can take footprints and symbols from: those in its own tables, those
//! of the user, and the ones that are part of the program ([`pack::built_in`]).
//!
//! ```no_run
//! use ecad_library::Libraries;
//! let libraries = Libraries::for_project("my-board/".as_ref());
//! let footprint = libraries.footprint("Resistor_SMD:R_0603_1608Metric")?;
//! # Ok::<(), ecad_library::LibraryError>(())
//! ```

pub mod facts;
mod footprints;
pub mod kept;
pub mod outside;
pub mod pack;
pub mod passive;
mod python;
mod places;
pub mod search;
mod skim;
mod symbols;
mod table;

pub use facts::{Fact, Facts, facts, facts_of};
pub use footprints::Footprint;
pub use places::{Places, own_folder};
pub use python::Python;
pub use skim::skim;
pub use symbols::{Symbol, SymbolInfo, SymbolLibrary, converted};
pub use table::{Library, OWN_LIBRARY, Scope};

use std::fmt;
use std::path::{Path, PathBuf};

/// The library tables of a project together with those of the user.
#[derive(Clone, Debug, Default)]
pub struct Libraries {
    /// In the order of the tables, the project's own first. A library of the project hides one
    /// with the same name in the user's table, which is then not in the list.
    pub footprints: Vec<Library>,
    pub symbols: Vec<Library>,
    /// What went wrong with the tables themselves.
    pub warnings: Vec<String>,
}

impl Libraries {
    /// Reads the tables of the project in this folder, and the user's.
    pub fn for_project(folder: &Path) -> Libraries {
        Libraries::with(&Places::of_user(folder))
    }

    /// Reads the tables from other places than the usual ones.
    pub fn with(places: &Places) -> Libraries {
        let mut warnings = Vec::new();
        let mut read = |name| table::read_all(places, name, &mut warnings);
        let (mut footprints, kept_footprints) = read("fp-lib-table");
        let (mut symbols, kept_symbols) = read("sym-lib-table");
        table::add_own(places, &mut footprints, "pretty");
        table::add_own(places, &mut symbols, "kicad_symdir");
        if places.built_in {
            let pack = pack::built_in();
            table::add_built_in(places, &mut footprints, pack, &pack.footprints);
            table::add_built_in(places, &mut symbols, pack, &pack.symbols);
        }
        if !places.own.as_os_str().is_empty() {
            let (packs, wrong) = outside::Outside::in_own(&places.own).all();
            warnings.extend(wrong);
            for added in &packs {
                let (pack, origin) = (&added.pack, added.origin());
                table::add_outside(&mut footprints, pack, &pack.footprints, &origin);
                table::add_outside(&mut symbols, pack, &pack.symbols, &origin);
            }
        }
        kept::give_back(&mut footprints, kept_footprints);
        kept::give_back(&mut symbols, kept_symbols);
        Libraries { footprints, symbols, warnings }
    }

    /// Splits `Library:Name` and finds the library in one of the lists.
    fn find<'a>(list: &'a [Library], id: &'a str) -> Result<(&'a Library, &'a str), LibraryError> {
        let (library, name) =
            id.split_once(':').ok_or_else(|| LibraryError::NoLibrary(id.to_owned()))?;
        let missing = || LibraryError::UnknownLibrary(library.to_owned());
        let found = list.iter().find(|l| l.name == library).ok_or_else(missing)?;
        if found.disabled {
            return Err(LibraryError::Disabled(library.to_owned()));
        }
        Ok((found, name))
    }
}

#[derive(Debug)]
pub enum LibraryError {
    /// The name says no library.
    NoLibrary(String),
    /// No table has a library of this name.
    UnknownLibrary(String),
    Disabled(String),
    /// The library is of a type that cannot be read yet.
    Unsupported {
        library: String,
        kind: String,
    },
    /// The library has nothing of this name.
    NotFound {
        library: String,
        name: String,
    },
    File(PathBuf, std::io::Error),
    Syntax(PathBuf, ecad_sexpr::Error),
    /// A library of KiCad 5 or older that cannot be read.
    Old(PathBuf, ecad_legacy::Error),
    /// The file holds something else.
    WrongFile(PathBuf),
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LibraryError::NoLibrary(id) => {
                write!(f, "'{id}' does not say which library it is from")
            }
            LibraryError::UnknownLibrary(l) => {
                write!(f, "there is no library '{l}' in the library tables")
            }
            LibraryError::Disabled(l) => write!(f, "the library '{l}' is turned off"),
            LibraryError::Unsupported { library, kind } => {
                write!(f, "the library '{library}' is of type {kind}, which cannot be read yet")
            }
            LibraryError::NotFound { library, name } => {
                write!(f, "the library '{library}' has no '{name}'")
            }
            LibraryError::File(path, e) => write!(f, "{}: {e}", path.display()),
            LibraryError::Syntax(path, e) => write!(f, "{}: {e}", path.display()),
            LibraryError::Old(path, e) => write!(f, "{}: {e}", path.display()),
            LibraryError::WrongFile(path) => write!(f, "{} is not a library file", path.display()),
        }
    }
}

impl std::error::Error for LibraryError {}
