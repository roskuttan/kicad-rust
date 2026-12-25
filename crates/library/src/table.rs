use crate::Places;
use crate::pack::PackedLibrary;
use ecad_sexpr::Doc;
use std::path::{Path, PathBuf};

/// Whose table a library is in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Project,
    User,
    /// Part of the program.
    BuiltIn,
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
}

/// Tables can name other tables.
const DEEPEST: u32 = 8;

pub(crate) fn read_all(places: &Places, name: &str, warnings: &mut Vec<String>) -> Vec<Library> {
    let mut out = Vec::new();
    let own = places.project.join(name);
    if own.is_file() {
        read(places, &own, Scope::Project, 0, &mut out, warnings);
    }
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
    out
}

/// The library with the parts that the user added.
pub const OWN_LIBRARY: &str = "My_Parts";

/// Adds the parts of the user if there are any, before all but the libraries of the project.
pub(crate) fn add_own(places: &Places, list: &mut Vec<Library>, ending: &str) {
    let path = places.own.join(format!("{OWN_LIBRARY}.{ending}"));
    let is_there = !places.own.as_os_str().is_empty() && path.is_dir();
    if !is_there || list.iter().any(|l| l.name == OWN_LIBRARY) {
        return;
    }
    let at = list.iter().take_while(|l| l.scope == Scope::Project).count();
    list.insert(
        at,
        Library {
            name: OWN_LIBRARY.to_owned(),
            uri: path.to_string_lossy().into_owned(),
            kind: "KiCad".to_owned(),
            description: "Parts that you added".to_owned(),
            scope: Scope::User,
            disabled: false,
            hidden: false,
            path: Some(path),
        },
    );
}

/// Adds the libraries of the program that no table has. They also stand in for those that KiCad
/// installs, so that everybody has the same and newest ones, and for those that are not there.
pub(crate) fn add_built_in(places: &Places, list: &mut Vec<Library>, own: &[PackedLibrary]) {
    for packed in own {
        let library = Library {
            name: packed.name.clone(),
            uri: String::new(),
            kind: "KiCad".to_owned(),
            description: packed.description.clone(),
            scope: Scope::BuiltIn,
            disabled: false,
            hidden: false,
            path: None,
        };
        match list.iter_mut().find(|l| l.name == packed.name) {
            None => list.push(library),
            Some(there) if is_from_kicad(places, there) => {
                *there = Library { disabled: there.disabled, hidden: there.hidden, ..library };
            }
            Some(_) => {}
        }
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
