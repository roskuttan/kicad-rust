//! Copies the parts that a design uses into the folder of its project, see [`ecad_library::kept`].

use crate::share::take_models_in;
use crate::store::{file_name, write};
use ecad_library::{Libraries, Library, LibraryError, Places, kept};
use ecad_sexpr::Style;
use std::collections::BTreeSet;
use std::path::Path;

/// What was done for a project.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Kept {
    /// The names of the parts that are new in the project, or newer than before.
    pub new: Vec<String>,
    /// What people have to know about it.
    pub notes: Vec<String>,
}

/// Keeps these symbols and footprints, named `Library:Name`, with the project of `places`. Only
/// those that others may not have are copied. What is in the project already and not used any more
/// stays. Without `loads`, parts of packs that are not on this computer are left out.
pub fn keep(
    places: &Places,
    [symbols, footprints]: &[BTreeSet<String>; 2],
    loads: bool,
) -> Result<Kept, LibraryError> {
    if places.own.is_dir() {
        // Without a number, nobody could tell these parts from those of others.
        kept::number(&places.own).map_err(|e| LibraryError::File(places.own.clone(), e))?;
    }
    let all = Libraries::with(places);
    let mut out = Kept::default();
    let folder = places.project.join(kept::FOLDER);
    let copy = |library: &Library, name: &str, ending: [&str; 2], text: String| {
        let of = format!("{}.{}", file_name(&library.name), ending[0]);
        let path = folder.join(&of).join(format!("{}.{}", file_name(name), ending[1]));
        if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
            return Ok(false);
        }
        write(&path, text.as_bytes()).map_err(|e| LibraryError::File(path, e))?;
        Ok(true)
    };
    let mut rows = Vec::new();
    for (library, name) in wanted(&all.footprints, footprints) {
        if !loads && !library.has_footprint_here(name) {
            continue;
        }
        let mut doc = match library.original_footprint(name) {
            Ok(Some(footprint)) => footprint.doc,
            Ok(None) => continue,
            Err(e) => {
                out.notes.push(e.to_string());
                continue;
            }
        };
        take_models_in(&mut doc, name, false, &mut out.notes);
        if copy(library, name, ["pretty", "kicad_mod"], doc.write(Style::Normal))? {
            out.new.push(format!("{}:{name}", library.name));
        }
        rows.push(row(library, "pretty"));
    }
    add_rows(&places.project.join("fp-lib-table"), "fp_lib_table", rows)?;
    let mut rows = Vec::new();
    for (library, name) in wanted(&all.symbols, symbols) {
        if !loads && !library.has_symbol_here(name) {
            continue;
        }
        let doc = match library.original_symbol(name) {
            Ok(Some(symbol)) => symbol.doc,
            Ok(None) => continue,
            Err(e) => {
                out.notes.push(e.to_string());
                continue;
            }
        };
        if copy(library, name, ["kicad_symdir", "kicad_sym"], doc.write(Style::Normal))? {
            out.new.push(format!("{}:{name}", library.name));
        }
        rows.push(row(library, "kicad_symdir"));
    }
    add_rows(&places.project.join("sym-lib-table"), "sym_lib_table", rows)?;
    out.new.sort();
    out.new.dedup();
    Ok(out)
}

/// The libraries that others may not have, with the names of what is used of them.
fn wanted<'a>(
    libraries: &'a [Library],
    ids: &'a BTreeSet<String>,
) -> impl Iterator<Item = (&'a Library, &'a str)> {
    ids.iter().filter_map(|id| {
        let (library, name) = id.split_once(':')?;
        let library = libraries.iter().find(|l| l.name == library)?;
        library.is_to_keep().then_some((library, name))
    })
}

/// Name, folder and origin of a library, for the table.
fn row(library: &Library, ending: &str) -> (String, String, String) {
    let folder = format!("{}.{ending}", file_name(&library.name));
    (library.name.clone(), folder, library.origin.clone())
}

fn add_rows(
    path: &Path,
    kind: &str,
    mut rows: Vec<(String, String, String)>,
) -> Result<(), LibraryError> {
    rows.dedup();
    let failed = |e| LibraryError::File(path.to_owned(), e);
    let old = match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(failed(e)),
    };
    let new = kept::table(old.as_deref(), kind, &rows)
        .map_err(|e| LibraryError::Syntax(path.to_owned(), e))?;
    new.map_or(Ok(()), |text| write(path, text.as_bytes()).map_err(failed))
}
