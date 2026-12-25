//! Opens designs of other programs. What a file is shows in its content, not in its name.

use ecad_altium::Compound;
use ecad_board::Board;
pub use ecad_import::{Import, Level, Note, Report};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A design that became a project.
#[derive(Clone, Debug)]
pub struct Imported {
    pub folder: PathBuf,
    /// The file to open: the project.
    pub project: PathBuf,
    /// The program it comes from.
    pub source: String,
    /// What the user has to know.
    pub report: Report,
}

/// The endings of files we may know, for choosing them. Others can be opened too.
pub const ENDINGS: &[&str] = &["PcbDoc", "CMPcbDoc", "CSPcbDoc", "SWPcbDoc"];

/// Reads a design. `None` if it is not one of another program.
pub fn read(path: &Path) -> io::Result<Option<Import>> {
    let data = fs::read(path)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let Some(file) = Compound::read(&data) else { return Ok(None) };
    Ok(ecad_altium::import_board(&name, &file))
}

/// Reads a design and writes it as a project into `folder`, or into a new one next to the file.
/// `None` if it is not one of another program.
pub fn import(path: &Path, folder: Option<&Path>) -> io::Result<Option<Imported>> {
    let Some(design) = read(path)? else { return Ok(None) };
    let written = design.write();
    let folder = match folder {
        Some(f) => f.to_owned(),
        None => free_folder(path.parent().unwrap_or(Path::new("")), &written.name),
    };
    written.save(&folder)?;
    let board = folder.join(format!("{}.kicad_pcb", written.name));
    if design.board.as_ref().is_some_and(has_unpoured) {
        pour(&board)?;
    }
    let project = folder.join(format!("{}.kicad_pro", written.name));
    Ok(Some(Imported { folder, project, source: design.source, report: design.report }))
}

fn has_unpoured(board: &ecad_import::Board) -> bool {
    board.zones.iter().any(|z| z.keepout.is_none() && z.fills.is_empty())
}

/// Fills the zones that have no copper, such as planes, which other programs store without their
/// holes. Those that came with copper keep it as it is.
fn pour(path: &Path) -> io::Result<()> {
    let mut board = Board::open(path).map_err(io::Error::other)?;
    let mut new = ecad_fill::refill(board.clone());
    let empty = |node| board.zones.iter().any(|z| z.node == node && z.fills.is_empty());
    new.zones.retain(|(node, _)| empty(*node));
    board.edit("Fill zones", |e| new.store(e)).map_err(io::Error::other)?;
    fs::write(path, board.doc.write(Default::default()))
}

/// A folder that is not there yet.
fn free_folder(place: &Path, name: &str) -> PathBuf {
    let folder = |i: u32| match i {
        1 => place.join(name),
        _ => place.join(format!("{name} {i}")),
    };
    (1..).map(folder).find(|f| !f.exists()).unwrap_or_else(|| place.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_files_are_not_designs() {
        let folder = std::env::temp_dir().join(format!("ecad-formats-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.PcbDoc");
        fs::write(&file, "(kicad_pcb)").unwrap();
        assert!(read(&file).unwrap().is_none());
        assert_eq!(free_folder(&folder, "b"), folder.join("b"));
        assert_eq!(free_folder(&folder, "a.PcbDoc"), folder.join("a.PcbDoc 2"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
