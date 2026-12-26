//! Files of OrCAD that belong together: the project, its schematics and its board.

use crate::{find, title};
use ecad_cadence::Names;
use ecad_import::letters::latin;
use std::cell::RefCell;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

/// So many files are looked at to find the board of a schematic or the schematic of a board.
const MOST: usize = 12;

fn has_ending(path: &Path, ending: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ending))
}

/// Whether a file is a project of OrCAD.
pub fn is_project(data: &[u8]) -> bool {
    data.starts_with(b"(ExpressProject")
}

/// The first schematic that a project of OrCAD names and that is there.
pub fn schematic_of(folder: &Path, data: &[u8]) -> Option<PathBuf> {
    let text = latin(data);
    let mut names = text.split('"').skip(1).step_by(2);
    names.find_map(|path| {
        let path = path.trim();
        let is_one = path.get(path.len().checked_sub(4)?..)?.eq_ignore_ascii_case(".dsn");
        // The whole path is often one of another computer.
        let cuts = path.match_indices(['\\', '/']).map(|(i, _)| i + 1);
        let mut parts = std::iter::once(0).chain(cuts).filter(|_| is_one);
        parts.find_map(|i| find(folder, &path[i..]))
    })
}

/// The board of a schematic or the schematic of a board, by what both call their parts and nets.
/// It can be next to it, or in a folder beside, above or below.
pub fn partner(path: &Path, data: &[u8]) -> Option<(PathBuf, Vec<u8>)> {
    let own = Names::read(data)?;
    let ending = if own.is_board() { "dsn" } else { "brd" };
    let path = path.canonicalize().ok()?;
    let inside = |folder: &Path| -> Vec<PathBuf> {
        let all = fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok);
        let mut all: Vec<PathBuf> = all.map(|f| f.path()).collect();
        all.sort();
        all
    };
    let mut all: Vec<PathBuf> = Vec::new();
    for folder in path.ancestors().skip(1).take(2) {
        let here = inside(folder);
        let below = here.iter().filter(|p| p.is_dir()).flat_map(|p| inside(p));
        let below: Vec<PathBuf> = below.filter(|p| has_ending(p, ending)).collect();
        for p in here.into_iter().filter(|p| has_ending(p, ending)).chain(below) {
            if p.is_file() && !all.contains(&p) {
                all.push(p);
            }
        }
    }
    all.retain(|p| begins_well(p));
    let stem = |p: &Path| p.file_stem().map(|n| n.to_ascii_lowercase());
    let (named, others): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| stem(p) == stem(&path));
    let mut left = MOST;
    for (is_named, group) in [(true, named), (false, others)] {
        let mut best: Option<(f64, PathBuf, Vec<u8>)> = None;
        for p in group {
            if left == 0 {
                break;
            }
            left -= 1;
            let Ok(other) = fs::read(&p) else { continue };
            let likeness = Names::read(&other).and_then(|n| own.likeness(&n, is_named));
            if let Some(l) = likeness.filter(|l| best.as_ref().is_none_or(|b| *l > b.0)) {
                best = Some((l, p, other));
            }
        }
        if let Some((_, p, other)) = best {
            return Some((p, other));
        }
    }
    None
}

/// Whether a file begins like one of OrCAD. Many programs use the same endings.
fn begins_well(path: &Path) -> bool {
    let mut head = [0; 64];
    let read = File::open(path).and_then(|mut f| f.read_exact(&mut head));
    read.is_ok() && (ecad_cadence::is_one(&head) || head.starts_with(&[0xd0, 0xcf]))
}

/// The other schematics that are a part of this one. `None` if it is none of OrCAD.
pub fn parts_of(path: &Path, data: &[u8]) -> Option<Vec<PathBuf>> {
    let folder = path.parent().unwrap_or(Path::new(""));
    let used = RefCell::new(Vec::new());
    let files = |other: &str| {
        let file = find(folder, other)?;
        let data = fs::read(&file).ok()?;
        used.borrow_mut().push(file);
        Some(data)
    };
    let is_one = ecad_cadence::visit(&title(path), data, &files);
    is_one.then(|| used.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_name_their_schematics() {
        let folder = std::env::temp_dir().join(format!("ecad-orcad-{}", std::process::id()));
        fs::create_dir_all(folder.join("allegro")).unwrap();
        fs::write(folder.join("Main.DSN"), "").unwrap();
        let project = b"(ExpressProject \"x\" (Folder \"Resources\" (File \".\\gone.dsn\")\n\
            (File \"C:\\work\\old place\\main.dsn\" (Type \"Schematic Design\"))))";
        assert!(is_project(project) && !is_project(b"(kicad_pcb"));
        assert_eq!(schematic_of(&folder, project), Some(folder.join("Main.DSN")));
        assert_eq!(schematic_of(&folder.join("allegro"), project), None);
        // Files of others with these endings.
        fs::write(folder.join("allegro/Main.brd"), "a board").unwrap();
        assert!(partner(&folder.join("allegro/Main.brd"), b"a board").is_none());
        assert!(parts_of(&folder.join("Main.DSN"), b"(pcb").is_none());
        fs::remove_dir_all(&folder).unwrap();
    }
}
