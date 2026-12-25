//! The boards opened last, kept in a small text file.

use std::path::PathBuf;

/// Where the app keeps something of its own. Linux has a folder for each kind of thing, named by
/// a variable or else at a usual place.
pub(crate) fn own_file(name: &str, variable: &str, usual: &str) -> Option<PathBuf> {
    let dir = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        dir("APPDATA")?
    } else if cfg!(target_os = "macos") {
        dir("HOME")?.join("Library/Application Support")
    } else {
        dir(variable).or_else(|| Some(dir("HOME")?.join(usual)))?
    };
    Some(base.join("ecad").join(name))
}

/// How many are listed.
pub(crate) const MOST: usize = 8;

fn file() -> Option<PathBuf> {
    own_file("recent", "XDG_STATE_HOME", ".local/state")
}

/// Those that still exist, the newest first.
pub fn load() -> Vec<PathBuf> {
    let text = file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines().map(PathBuf::from).filter(|p| p.is_file()).collect()
}

/// Saves the list, with those that another window has opened meanwhile. Not being able to is no reason to bother anyone.
pub fn save(paths: &[PathBuf]) {
    let Some(file) = file() else { return };
    let others = load().into_iter().filter(|p| !paths.contains(p));
    let mut all: Vec<PathBuf> = paths.iter().cloned().chain(others).collect();
    all.truncate(MOST);
    let lines: Vec<String> = all
        .iter()
        .filter_map(|p| std::path::absolute(p).ok()?.to_str().map(str::to_owned))
        .collect();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, lines.join("\n"));
}
