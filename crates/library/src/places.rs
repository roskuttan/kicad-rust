//! Where KiCad keeps its settings and libraries on this computer.

use ecad_project::expand;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where to look for library tables, and what the names in their paths stand for.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// The project's folder, `${KIPRJMOD}`.
    pub project: PathBuf,
    /// The folder with the user's own tables. Empty if there is none.
    pub settings: PathBuf,
    /// Where KiCad's own libraries are installed. Empty if they are not.
    pub installed: PathBuf,
    /// More names, `KICAD10_FOOTPRINT_DIR` for example. Those of the environment are asked first.
    pub variables: HashMap<String, String>,
    /// The folder with the parts that the user added. Empty if there is none.
    pub own: PathBuf,
    /// Whether the libraries that are part of the program are there too.
    pub built_in: bool,
}

impl Places {
    /// The usual places for the user who runs this.
    pub fn of_user(project: &Path) -> Places {
        let settings = settings_folder().unwrap_or_default();
        let variables = std::fs::read(settings.join("kicad_common.json")).ok();
        let variables = variables.and_then(|text| serde_json::from_slice::<Value>(&text).ok());
        let variables = variables.as_ref().and_then(|v| v["environment"]["vars"].as_object());
        let text = |(name, v): (&String, &Value)| Some((name.clone(), v.as_str()?.to_owned()));
        // The folder of a file that is named without one.
        let project = if project.as_os_str().is_empty() { Path::new(".") } else { project };
        Places {
            project: std::path::absolute(project).unwrap_or_else(|_| project.to_owned()),
            variables: variables.into_iter().flatten().filter_map(text).collect(),
            installed: installed_folder().unwrap_or_default(),
            settings,
            own: own_folder().unwrap_or_default(),
            built_in: true,
        }
    }

    fn variable(&self, name: &str) -> Option<String> {
        if name == "KIPRJMOD" {
            return Some(self.project.to_string_lossy().into_owned());
        }
        let own =
            |name: &str| std::env::var(name).ok().or_else(|| self.variables.get(name).cloned());
        if let Some(value) = own(name) {
            return Some(value);
        }
        // `KICAD6_FOOTPRINT_DIR` in an old project means the libraries of the KiCad there is now.
        let what = match name {
            "KISYSMOD" => "FOOTPRINT_DIR",
            _ => versioned(name)?,
        };
        let newest = |names: &mut dyn Iterator<Item = String>| {
            names.filter(|n| versioned(n) == Some(what)).max_by_key(|n| (n.len(), n.clone()))
        };
        let names = newest(&mut std::env::vars_os().filter_map(|(n, _)| n.into_string().ok()));
        let names = names.or_else(|| newest(&mut self.variables.keys().cloned()));
        if let Some(value) = names.and_then(|n| own(&n)) {
            return Some(value);
        }
        let folder = match what {
            "FOOTPRINT_DIR" => "footprints",
            "SYMBOL_DIR" => "symbols",
            "TEMPLATE_DIR" => "template",
            "3DMODEL_DIR" => "3dmodels",
            _ => return None,
        };
        (!self.installed.as_os_str().is_empty())
            .then(|| self.installed.join(folder).to_string_lossy().into_owned())
    }

    /// The path that a table means. `None` if it uses a name that nobody knows.
    pub fn path(&self, uri: &str) -> Option<PathBuf> {
        // Old tables write `$(NAME)`.
        let mut text = String::with_capacity(uri.len());
        let mut rest = uri;
        while let Some((before, name, after)) = old_variable(rest) {
            text.push_str(&format!("{before}${{{name}}}"));
            rest = after;
        }
        text.push_str(rest);
        let text = expand(&text, 0, &|name, _| self.variable(name));
        if text.contains("${") {
            return None;
        }
        Some(self.project.join(text.replace('\\', "/")))
    }
}

fn old_variable(text: &str) -> Option<(&str, &str, &str)> {
    let (before, inside) = text.split_once("$(")?;
    let (name, after) = inside.split_once(')')?;
    Some((before, name, after))
}

/// `FOOTPRINT_DIR` for `KICAD10_FOOTPRINT_DIR`.
fn versioned(name: &str) -> Option<&str> {
    let (number, what) = name.strip_prefix("KICAD")?.split_once('_')?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(what)
}

/// The folder where the program keeps the parts that the user added.
pub fn own_folder() -> Option<PathBuf> {
    let env = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        env("APPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else {
        env("XDG_DATA_HOME").or_else(|| Some(env("HOME")?.join(".local/share")))?
    };
    Some(base.join("ecad").join("parts"))
}

/// The settings of the newest KiCad that has some.
fn settings_folder() -> Option<PathBuf> {
    let env = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let all = if let Some(folder) = env("KICAD_CONFIG_HOME") {
        folder
    } else if cfg!(windows) {
        env("APPDATA")?.join("kicad")
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Preferences/kicad")
    } else {
        env("XDG_CONFIG_HOME").or_else(|| Some(env("HOME")?.join(".config")))?.join("kicad")
    };
    newest_in(&all, |f| f.join("fp-lib-table").is_file() || f.join("sym-lib-table").is_file())
}

fn installed_folder() -> Option<PathBuf> {
    let there = |f: &Path| f.join("footprints").is_dir() || f.join("symbols").is_dir();
    if cfg!(windows) {
        let programs = PathBuf::from(std::env::var_os("ProgramFiles")?).join("KiCad");
        return newest_in(&programs, |f| there(&f.join("share/kicad")))
            .map(|f| f.join("share/kicad"));
    }
    let usual = [
        "/usr/share/kicad",
        "/usr/local/share/kicad",
        "/Applications/KiCad/KiCad.app/Contents/SharedSupport",
    ];
    usual.iter().map(PathBuf::from).find(|f| there(f))
}

/// The folder named after the highest version, such as `10.0`.
fn newest_in(folder: &Path, good: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let version = |path: &Path| {
        let numbers = path.file_name()?.to_str()?.split('.').map(|n| n.parse::<u32>().ok());
        numbers.collect::<Option<Vec<u32>>>()
    };
    let folders = std::fs::read_dir(folder).ok()?.filter_map(|e| Some(e.ok()?.path()));
    folders.filter(|f| version(f).is_some() && good(f)).max_by_key(|f| version(f))
}
