//! Puts the program into the app menu of a Linux desktop, for one user and without a password.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ICON: &str = include_str!("../linux/ecad-app.svg");
const KINDS: &str = include_str!("../linux/ecad-app.xml");

/// What is installed, below the folder for the data of programs.
const PROGRAM: &str = "ecad/ecad-app";
const ENTRY: &str = "applications/ecad-app.desktop";
const PICTURE: &str = "icons/hicolor/scalable/apps/ecad-app.svg";
const KINDS_FILE: &str = "mime/packages/ecad-app.xml";

/// The download is this same program under the name "Install Falkonda", so a double click is enough.
pub fn is_installer(program: &Path) -> bool {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    cfg!(target_os = "linux") && name.to_lowercase().starts_with("install")
}

/// Where the programs of this user keep their data.
pub fn data_folder() -> Option<PathBuf> {
    let dir = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    dir("XDG_DATA_HOME").or_else(|| Some(dir("HOME")?.join(".local/share")))
}

/// Copies the program and makes its entry in the menu. Gives the installed program.
pub fn install(program: &Path, data: &Path) -> io::Result<PathBuf> {
    let to = data.join(PROGRAM);
    // Someone may start the installed one with the option.
    if std::fs::canonicalize(program).ok() != std::fs::canonicalize(&to).ok() {
        // An older one may be running, so it is replaced and not written over.
        let new = to.with_extension("new");
        std::fs::create_dir_all(data.join("ecad"))?;
        if let Err(e) = std::fs::copy(program, &new).and_then(|_| std::fs::rename(&new, &to)) {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
    }
    for (file, text) in [(PICTURE, ICON), (KINDS_FILE, KINDS), (ENTRY, &entry(&to))] {
        let file = data.join(file);
        std::fs::create_dir_all(file.parent().unwrap_or(data))?;
        std::fs::write(file, text)?;
    }
    refresh(data);
    Ok(to)
}

/// Takes away what `install` made. Designs, settings and unsaved work stay.
pub fn remove(data: &Path) -> io::Result<()> {
    for file in [ENTRY, PICTURE, KINDS_FILE, PROGRAM] {
        match std::fs::remove_file(data.join(file)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    // Only if nothing else is in it.
    let _ = std::fs::remove_dir(data.join("ecad"));
    refresh(data);
    Ok(())
}

/// Desktops keep lists of the entries. Most notice a change themselves, so these may be missing.
fn refresh(data: &Path) {
    for (tool, folder) in
        [("update-mime-database", "mime"), ("update-desktop-database", "applications")]
    {
        let mut call = Command::new(tool);
        call.arg(data.join(folder)).stdout(Stdio::null()).stderr(Stdio::null());
        let _ = call.status();
    }
}

fn entry(program: &Path) -> String {
    let program = quoted(&program.to_string_lossy());
    format!(
        "[Desktop Entry]
Type=Application
Name=Falkonda
GenericName=Circuit board design
Comment=Draw schematics, make circuit boards and try them out
Exec={program} %f
Icon=ecad-app
Terminal=false
StartupWMClass=ecad-app
Categories=Development;Electronics;Engineering;
Keywords=ecad;pcb;kicad;schematic;board;circuit;electronics;
MimeType=application/x-kicad-project;application/x-kicad-schematic;application/x-kicad-pcb;
Actions=remove;

[Desktop Action remove]
Name=Remove Falkonda
Exec={program} --remove
"
    )
}

/// A path as the entry wants it: first the rules for arguments, then those for all values.
fn quoted(path: &str) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => out.extend(['\\', '\\', c]),
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out + "\""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strange_folders_are_quoted() {
        assert_eq!(quoted("/home/a b/ecad"), "\"/home/a b/ecad\"");
        assert_eq!(quoted("/50%/$x"), "\"/50%%/\\\\$x\"");
    }

    #[test]
    fn only_the_download_installs() {
        assert!(!is_installer(Path::new("/x/install/ecad-app")));
        assert_eq!(is_installer(Path::new("/x/Install Falkonda")), cfg!(target_os = "linux"));
    }
}
