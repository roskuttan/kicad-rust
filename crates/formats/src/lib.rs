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
pub const ENDINGS: &[&str] = &["PcbDoc", "CMPcbDoc", "CSPcbDoc", "SWPcbDoc", "SchDoc"];

/// The report, in the folder of the project.
const NOTES: &str = "import-notes.txt";

/// Reads a design. `None` if it is not one of another program.
pub fn read(path: &Path) -> io::Result<Option<Import>> {
    let data = fs::read(path)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let folder = path.parent().unwrap_or(Path::new(""));
    let files = |other: &str| fs::read(find(folder, other)?).ok();
    if let Some(design) = ecad_altium::import_sheet(&name, &data, &files) {
        return Ok(Some(design));
    }
    let Some(file) = Compound::read(&data) else { return Ok(None) };
    Ok(ecad_altium::import_board(&name, &file))
}

/// A file by its path as a program on Windows wrote it, where neither slashes nor capital letters
/// make a difference.
fn find(folder: &Path, path: &str) -> Option<PathBuf> {
    let mut at = folder.to_owned();
    for part in path.split(['\\', '/']).filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            at = at.parent()?.to_owned();
            continue;
        }
        let exact = at.join(part);
        at = if exact.exists() {
            exact
        } else {
            let all = fs::read_dir(&at).ok()?.filter_map(Result::ok);
            let mut same = all.map(|f| f.path()).filter(|p| {
                p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(part))
            });
            same.next()?
        };
    }
    at.is_file().then_some(at)
}

/// Where the project goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal<'a> {
    /// This folder, which must be new or empty.
    Folder(&'a Path),
    /// A new folder next to the file, or in the second place if nothing can be written there.
    Beside(Option<&'a Path>),
}

/// Reads a design and writes it as a project. `None` if it is not one of another program.
pub fn import(path: &Path, goal: Goal) -> io::Result<Option<Imported>> {
    let Some(design) = read(path)? else { return Ok(None) };
    let mut written = design.write();
    if !design.report.notes.is_empty() {
        written.files.insert(NOTES.into(), design.report.to_string().into_bytes());
    }
    let folder = match goal {
        Goal::Folder(f) => {
            written.save(f)?;
            f.to_owned()
        }
        Goal::Beside(other) => {
            let place = path.parent().unwrap_or(Path::new(""));
            let folder = free_folder(place, &written.name);
            match (written.save(&folder), other) {
                (Err(e), Some(other)) if is_closed(&e) => {
                    let folder = free_folder(other, &written.name);
                    written.save(&folder)?;
                    folder
                }
                (done, _) => done.map(|()| folder)?,
            }
        }
    };
    let board = folder.join(format!("{}.kicad_pcb", written.name));
    if design.board.as_ref().is_some_and(has_unpoured) {
        pour(&board)?;
    }
    let project = folder.join(format!("{}.kicad_pro", written.name));
    Ok(Some(Imported { folder, project, source: design.source, report: design.report }))
}

/// Whether nothing can be written to a place, as on a disc or in someone else's folder.
fn is_closed(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem)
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

    /// Two sheets, where a resistor on the lower one is connected to the port of its box.
    #[test]
    fn a_sheet_with_one_below() {
        let head = "|HEADER=Protel for Windows - Schematic Capture Ascii File Version 5.0\n\
            |RECORD=31|SHEETSTYLE=5\n";
        let top = "|RECORD=15|LOCATION.X=200|LOCATION.Y=400|XSIZE=100|YSIZE=100|UNIQUEID=BOX\n\
            |RECORD=16|OWNERINDEX=1|NAME=IN|DISTANCEFROMTOP=2|IOTYPE=2\n\
            |RECORD=32|OWNERINDEX=1|TEXT=Filter\n\
            |RECORD=33|OWNERINDEX=1|TEXT=Below.SchDoc\n\
            |RECORD=27|LOCATIONCOUNT=2|X1=100|Y1=380|X2=200|Y2=380\n\
            |RECORD=25|LOCATION.X=120|LOCATION.Y=380|TEXT=SIGNAL\n";
        let below = "|RECORD=1|LIBREFERENCE=Res|LOCATION.X=300|LOCATION.Y=300|PARTCOUNT=2|CURRENTPARTID=1|UNIQUEID=PART\n\
            |RECORD=2|OWNERINDEX=1|OWNERPARTID=1|PINCONGLOMERATE=26|PINLENGTH=20|LOCATION.X=280|LOCATION.Y=300|DESIGNATOR=1|ELECTRICAL=4\n\
            |RECORD=2|OWNERINDEX=1|OWNERPARTID=1|PINCONGLOMERATE=24|PINLENGTH=20|LOCATION.X=320|LOCATION.Y=300|DESIGNATOR=2|ELECTRICAL=4\n\
            |RECORD=34|OWNERINDEX=1|LOCATION.X=300|LOCATION.Y=320|TEXT=R1\n\
            |RECORD=18|LOCATION.X=160|LOCATION.Y=300|WIDTH=50|NAME=IN|IOTYPE=2\n\
            |RECORD=27|LOCATIONCOUNT=2|X1=210|Y1=300|X2=260|Y2=300\n";
        let folder = std::env::temp_dir().join(format!("ecad-sheets-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Top.SchDoc"), format!("{head}{top}")).unwrap();
        // The way it is written in the box makes no difference.
        fs::write(folder.join("BELOW.SCHDOC"), format!("{head}{below}")).unwrap();
        let done = import(&folder.join("Top.SchDoc"), Goal::Beside(None)).unwrap().unwrap();
        let design = ecad_schematic::Design::load(&done.folder.join("Top.kicad_sch")).unwrap();
        let nets = ecad_schematic::Nets::new(&design);
        let parts = design.components(&nets, ecad_schematic::Audience::Board);
        assert_eq!((parts.len(), parts[0].reference.as_str()), (1, "R1"));
        assert_eq!(parts[0].sheet_name, "/Filter/");
        let nets: Vec<(&str, &str)> =
            parts[0].terminals.iter().map(|t| (t.number.as_str(), t.net.as_str())).collect();
        assert_eq!(nets, [("1", "/SIGNAL"), ("2", "unconnected-(R1-Pad2)")]);
        fs::remove_dir_all(&folder).unwrap();
    }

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
