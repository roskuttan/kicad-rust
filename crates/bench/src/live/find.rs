//! Finds programs near a project, where the usual tools leave them.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// So many folders deep: `.pio/build/uno/firmware.elf`, `build/arduino.avr.uno/lamp.ino.hex`.
const DEEP: usize = 5;
/// No more files than this are looked at.
const MANY: usize = 20_000;

/// Whether a file can be a program, by its name.
pub fn is_program(path: &Path) -> bool {
    let end = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    matches!(end.as_deref(), Some("hex" | "ihex" | "elf"))
}

/// Programs in a folder and below, the newest first. Of one that is there in several forms only the
/// ELF file counts, and those with a bootloader don't.
pub fn programs_near(folder: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    // A file that is named without its folder lies in this one.
    let is_here = folder.as_os_str().is_empty();
    let mut folders = vec![(if is_here { ".".into() } else { folder.to_owned() }, 0)];
    let mut looked = 0;
    while let Some((folder, deep)) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            looked += 1;
            if looked > MANY {
                break;
            }
            let (path, name) = (entry.path(), entry.file_name());
            let name = name.to_string_lossy();
            let Ok(about) = entry.metadata() else { continue };
            if about.is_dir() {
                // Of hidden folders, only that of PlatformIO has programs.
                let is_hidden = name.starts_with('.') && name != ".pio";
                if deep < DEEP && !is_hidden && name != "node_modules" {
                    folders.push((path, deep + 1));
                }
            } else if is_program(&path) && !name.contains("bootloader") {
                found.push((about.modified().unwrap_or(SystemTime::UNIX_EPOCH), path));
            }
        }
    }
    let all: Vec<PathBuf> = found.iter().map(|f| f.1.clone()).collect();
    found.retain(|(_, p)| {
        let own = p.with_extension("elf");
        *p == own || !all.contains(&own)
    });
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    found.into_iter().map(|f| f.1).collect()
}
