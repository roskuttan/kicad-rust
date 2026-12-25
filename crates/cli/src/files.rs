use std::io;
use std::path::{Path, PathBuf};

/// Every file under `paths` with one of these extensions, in a fixed order.
pub fn collect(paths: &[&str], extensions: &[&str]) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut dirs = Vec::new();
    for p in paths {
        let p = PathBuf::from(p);
        // A file named on the command line is always taken, whatever it is called.
        if std::fs::metadata(&p)?.is_dir() {
            dirs.push(p)
        } else {
            found.push(p)
        }
    }
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file() && has_extension(&entry.path(), extensions) {
                found.push(entry.path());
            }
        }
    }
    found.sort();
    Ok(found)
}

pub fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.contains(&e))
}
