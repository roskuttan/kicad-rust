//! Finds programs near a project, where the usual tools leave them.

use super::python::is_python;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// So many folders deep: `.pio/build/uno/firmware.elf`, `build/arduino.avr.uno/lamp.ino.hex`.
const DEEP: usize = 5;
/// No more files than this are looked at.
const MANY: usize = 20_000;

/// Whether a file can be a program, by its name.
pub fn is_program(path: &Path) -> bool {
    let end = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    matches!(end.as_deref(), Some("hex" | "ihex" | "elf" | "bin" | "py"))
}

/// Whether a file goes into the flash beside a program, by its name.
fn is_beside(name: &str) -> bool {
    let words = ["bootloader", "partition", "boot_app0", "ota_data", "spiffs", "littlefs", "fatfs"];
    words.iter().any(|w| name.to_ascii_lowercase().contains(w))
}

/// Plain bytes can be anything, so their beginning has to tell: that of a program for a chip of Espressif,
/// or the end of the memory and the start of a program for an ARM.
fn is_bytes(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin"))
}

fn runs(path: &Path) -> bool {
    let mut head = [0; 8];
    let file = std::fs::File::open(path);
    let is_read = file.is_ok_and(|mut f| f.read_exact(&mut head).is_ok());
    is_read && (head[0] == 0xE9 || head[3] == 0x20 && head[7] == 0x08)
}

/// Whether a file is a program by more than its name. One in Python is called `main.py` and works with pins,
/// as others may be tools of the project.
fn is_good(path: &Path) -> bool {
    if is_python(path) {
        let is_main = path.file_name().is_some_and(|n| n == "main.py");
        return is_main && std::fs::read_to_string(path).is_ok_and(|t| t.contains("machine"));
    }
    !is_bytes(path) || runs(path)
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
            } else if is_program(&path) && !is_beside(&name) && is_good(&path) {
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
