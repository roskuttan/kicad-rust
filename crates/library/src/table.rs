use crate::pack::{Pack, PackedLibrary};
use crate::{Places, kept};
use ecad_sexpr::Doc;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Whose table a library is in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Project,
    User,
    /// Part of the program.
    BuiltIn,
    /// In a pack that the user added, see [`crate::outside`].
    Outside,
}

/// A line of a library table.
#[derive(Clone, Debug)]
pub struct Library {
    pub name: String,
    /// As the table has it, with names such as `${KIPRJMOD}`.
    pub uri: String,
    /// `KiCad`, or the program that the library is from.
    pub kind: String,
    pub description: String,
    pub scope: Scope,
    pub disabled: bool,
    /// Left out of lists to choose from.
    pub hidden: bool,
    /// `None` if the path uses a name that is not known here.
    pub path: Option<PathBuf>,
    /// Where it is instead, for libraries that are not files of their own.
    pub pack: Option<Arc<Pack>>,
    /// Tells it from others of the same name on other computers, see [`crate::kept`]. Empty where
    /// nobody knows.
    pub origin: String,
    /// The copies of its parts that are in the project.
    pub(crate) kept: Option<Box<Library>>,
}

/// Tables can name other tables.
const DEEPEST: u32 = 8;

/// The libraries of the tables, and apart from them the copies that are kept with the project.
pub(crate) fn read_all(
    places: &Places,
    name: &str,
    warnings: &mut Vec<String>,
) -> (Vec<Library>, Vec<Library>) {
    let mut out = Vec::new();
    let own = places.project.join(name);
    if own.is_file() {
        read(places, &own, Scope::Project, 0, &mut out, warnings);
    }
    let kept = kept::take(&mut out);
    let mut user = Vec::new();
    // Without a table of the user, KiCad starts with the one that it brings along.
    let settings = [places.settings.join(name), places.installed.join("template").join(name)];
    let given = [&places.settings, &places.installed].map(|p| !p.as_os_str().is_empty());
    let user_table = settings.iter().zip(given).find(|(path, given)| *given && path.is_file());
    if let Some((path, _)) = user_table {
        read(places, path, Scope::User, 0, &mut user, warnings);
    }
    user.retain(|u: &Library| !out.iter().any(|o: &Library| o.name == u.name));
    out.extend(user);
    (out, kept)
}

/// The library with the parts that the user added.
pub const OWN_LIBRARY: &str = "My_Parts";

/// Adds the parts of the user if there are any, before all but the libraries of the project: first
/// those that were added one by one, then whole libraries that came from other programs.
pub(crate) fn add_own(places: &Places, list: &mut Vec<Library>, ending: &str) {
    let all =
        Some(&places.own).filter(|p| !p.as_os_str().is_empty()).and_then(|p| p.read_dir().ok());
    let paths = all.into_iter().flatten().filter_map(|f| Some(f.ok()?.path()));
    let mut own: Vec<(String, PathBuf)> = paths
        .filter(|p| p.extension().is_some_and(|e| e == ending) && p.is_dir())
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_owned(), p)))
        .filter(|(name, _)| !list.iter().any(|l| l.name == *name))
        .collect();
    own.sort_by_key(|(name, _)| (name != OWN_LIBRARY, name.to_lowercase()));
    let number = kept::number_of(&places.own);
    let origin = if number.is_empty() { number } else { kept::of_user(&number) };
    let at = list.iter().take_while(|l| l.scope == Scope::Project).count();
    let library = |(name, path): (String, PathBuf)| {
        let is_first = name == OWN_LIBRARY;
        let about = if is_first { "Parts that you added" } else { "A library that you added" };
        Library {
            name,
            uri: path.to_string_lossy().into_owned(),
            kind: "KiCad".to_owned(),
            description: about.to_owned(),
            scope: Scope::User,
            disabled: false,
            hidden: false,
            path: Some(path),
            pack: None,
            origin: origin.clone(),
            kept: None,
        }
    };
    list.splice(at..at, own.into_iter().map(library));
}

/// Adds the libraries of the program that no table has. They also stand in for those that KiCad
/// installs, so that everybody has the same and newest ones, and for those that are not there.
pub(crate) fn add_built_in(
    places: &Places,
    list: &mut Vec<Library>,
    pack: &Arc<Pack>,
    own: &[PackedLibrary],
) {
    for packed in own {
        let library = in_pack(Scope::BuiltIn, pack, packed, kept::OF_PROGRAM);
        match list.iter_mut().find(|l| l.name == packed.name) {
            None => list.push(library),
            Some(there) if is_from_kicad(places, there) => {
                *there = Library { disabled: there.disabled, hidden: there.hidden, ..library };
            }
            Some(_) => {}
        }
    }
}

/// Adds the libraries of a pack that nothing else has.
pub(crate) fn add_outside(
    list: &mut Vec<Library>,
    pack: &Arc<Pack>,
    own: &[PackedLibrary],
    origin: &str,
) {
    for packed in own {
        if !list.iter().any(|l| l.name == packed.name) {
            list.push(in_pack(Scope::Outside, pack, packed, origin));
        }
    }
}

fn in_pack(scope: Scope, pack: &Arc<Pack>, packed: &PackedLibrary, origin: &str) -> Library {
    Library {
        name: packed.name.clone(),
        uri: String::new(),
        kind: "KiCad".to_owned(),
        description: packed.description.clone(),
        scope,
        disabled: false,
        hidden: false,
        path: None,
        pack: Some(pack.clone()),
        origin: origin.to_owned(),
        kept: None,
    }
}

/// Whether a table means the library that comes with KiCad, and not a changed one elsewhere.
fn is_from_kicad(places: &Places, library: &Library) -> bool {
    let variable = library.uri.strip_prefix("${").or_else(|| library.uri.strip_prefix("$("));
    let is_standard = variable.is_some_and(|v| v.starts_with("KICAD") || v.starts_with("KISYSMOD"));
    let installed = &places.installed;
    let is_installed = |p: &PathBuf| !installed.as_os_str().is_empty() && p.starts_with(installed);
    is_standard && library.path.as_ref().is_none_or(|p| is_installed(p) || !p.exists())
}

fn read(
    places: &Places,
    path: &Path,
    scope: Scope,
    depth: u32,
    out: &mut Vec<Library>,
    warnings: &mut Vec<String>,
) {
    let mut warn =
        |why: &dyn std::fmt::Display| warnings.push(format!("{}: {why}", path.display()));
    if depth > DEEPEST {
        return warn(&"library tables name each other in a circle");
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return warn(&e),
    };
    let doc = match Doc::parse(text) {
        Ok(doc) => doc,
        Err(e) => return warn(&e),
    };
    for row in doc.find_all(doc.root(), "lib") {
        let value = |name: &str| {
            let node = doc.find(row, name).and_then(|n| doc.arg(n, 0));
            node.map_or_else(String::new, |n| doc.text(n).into_owned())
        };
        let given = |name: &str| {
            doc.find(row, name).is_some_and(|n| doc.arg(n, 0).is_none_or(|a| doc.raw(a) != "no"))
        };
        let uri = value("uri");
        let library = Library {
            name: value("name"),
            path: places.path(&uri),
            uri,
            kind: value("type"),
            description: value("descr"),
            scope,
            disabled: given("disabled"),
            hidden: given("hidden"),
            pack: None,
            origin: String::new(),
            kept: None,
        };
        if library.kind != "Table" {
            if !out.iter().any(|o| o.name == library.name && o.scope == scope) {
                out.push(library);
            }
        } else if !library.disabled {
            match &library.path {
                Some(path) => read(places, path, scope, depth + 1, out, warnings),
                None => warnings.push(format!("cannot find the library table {}", library.uri)),
            }
        }
    }
}
