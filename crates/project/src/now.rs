//! Text variables that are not written down anywhere: the time, and the state of the git folder.

use std::fs::read_to_string;
use std::path::{Path, PathBuf};

pub(crate) fn variable(name: &str, folder: &Path) -> Option<String> {
    let time = |format: &str| Some(jiff::Zoned::now().strftime(format).to_string());
    let commit = || commit(folder).unwrap_or_else(|| "no hash".to_owned());
    match name {
        "CURRENT_DATE" => time("%Y-%m-%d"),
        // Without colons, so that file names can have it.
        "CURRENT_TIME_HH_MM_SS" => time("%Hh%Mm%Ss"),
        "CURRENT_TIME_LOCALE" => time("%H:%M:%S"),
        "VCSHASH" => Some(commit()),
        "VCSSHORTHASH" => Some(commit().chars().take(8).collect()),
        _ => None,
    }
}

/// The hash of the last commit.
fn commit(folder: &Path) -> Option<String> {
    let folder = folder.canonicalize().ok()?;
    let git = folder.ancestors().map(|f| f.join(".git")).find(|f| f.exists())?;
    // In a second working tree or a submodule it is a file that names the true folder.
    let git = match read_to_string(&git) {
        Ok(text) => git.parent()?.join(text.trim().strip_prefix("gitdir:")?.trim()),
        Err(_) => git,
    };
    let head = read_to_string(git.join("HEAD")).ok()?;
    let Some(name) = head.trim().strip_prefix("ref:").map(str::trim) else {
        return Some(head.trim().to_owned());
    };
    let shared = read_to_string(git.join("commondir")).ok();
    let shared: PathBuf = shared.map_or(git.clone(), |c| git.join(c.trim()));
    let loose = read_to_string(git.join(name)).or_else(|_| read_to_string(shared.join(name)));
    if let Ok(hash) = loose {
        return Some(hash.trim().to_owned());
    }
    let packed = read_to_string(shared.join("packed-refs")).ok()?;
    let mut lines = packed.lines().filter_map(|l| l.split_once(' '));
    lines.find(|(_, n)| *n == name).map(|(hash, _)| hash.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_commit() {
        let folder = std::env::temp_dir().join(format!("ecad-now-{}", std::process::id()));
        let (git, inside) = (folder.join(".git"), folder.join("a/b"));
        std::fs::create_dir_all(&git).unwrap();
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(git.join("packed-refs"), "# pack\n0123456789abcdef refs/heads/main\n").unwrap();
        assert_eq!(variable("VCSSHORTHASH", &inside).unwrap(), "01234567");
        assert_eq!(variable("CURRENT_DATE", &inside).unwrap().len(), 10);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
