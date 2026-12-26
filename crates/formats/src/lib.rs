//! Opens designs of other programs. What a file is shows in its content, not in its name.

use ecad_board::Board;
use ecad_import::Compound;
pub use ecad_import::{Import, Level, Note, Report};
use ecad_schematic::Design;
pub use kind::{Files, Kind, kind};
pub use library::{Library, is_archive, read_library};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

mod kind;
mod library;
mod orcad;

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
pub const ENDINGS: &[&str] = &[
    "PrjPcb", "PcbDoc", "CMPcbDoc", "CSPcbDoc", "SWPcbDoc", "SchDoc", "brd", "sch", "json", "zip",
    "epro", "epro2", "epcb", "esch", "dsn", "opj", "asc",
];

/// The report, in the folder of the project.
const NOTES: &str = "import-notes.txt";

/// Reads a design. `None` if it is not one of another program. A file that belongs to a project
/// brings the whole project along.
pub fn read(path: &Path) -> io::Result<Option<Import>> {
    let data = fs::read(path)?;
    let name = title(path);
    let folder = path.parent().unwrap_or(Path::new(""));
    if orcad::is_project(&data) {
        return orcad::schematic_of(folder, &data).map_or(Ok(None), |design| read(&design));
    }
    let files = |other: &str| fs::read(find(folder, other)?).ok();
    if let Some((partner, other)) = orcad::partner(path, &data) {
        // Paths in the schematic count from its folder.
        let there = partner.parent().unwrap_or(Path::new(""));
        let files = |path: &str| files(path).or_else(|| fs::read(find(there, path)?).ok());
        if let Some(mut design) = ecad_cadence::import_pair(&name, &data, &other, &files) {
            let file = partner.file_name().unwrap_or_default().to_string_lossy();
            let text = format!("{file} was brought along, because it has the same parts and nets");
            design.report.add(Level::Info, text);
            return Ok(Some(design));
        }
    }
    if let Some(design) = ecad_cadence::import(&name, &data, &files) {
        return Ok(Some(design));
    }
    if let Some(design) = ecad_pads::import(&name, &data) {
        return Ok(Some(design));
    }
    if let Some(design) = ecad_eagle::import(&name, &data, &files) {
        return Ok(Some(design));
    }
    if let Some((title, _, other)) = twin(path, &data)
        && let Some(design) = ecad_easyeda::import_pair(&title, &data, &other)
    {
        return Ok(Some(design));
    }
    if let Some(design) = ecad_easyeda::import(&name, &data) {
        return Ok(Some(design));
    }
    if let Some(design) = ecad_altium::import_project(&name, &data, &files) {
        return Ok(Some(design));
    }
    let sheet = ecad_altium::import_sheet(&name, &data, &files);
    let design =
        sheet.or_else(|| ecad_altium::import_board(&name, &Compound::read(&data)?, &files));
    if design.is_some()
        && let Some(project) = project_of(path)
        && let Some(mut design) = read(&project)?
    {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let text =
            format!("{file} belongs to the project {}, so all of it was brought over", design.name);
        design.report.add(Level::Info, text);
        return Ok(Some(design));
    }
    Ok(design)
}

/// Whether a file that could also hold parts is a design. Zips and `.json` files can be both.
pub fn is_design(path: &Path) -> bool {
    let ending = path.extension().unwrap_or_default().to_ascii_lowercase();
    (ending == "json" || ending == "zip")
        && fs::read(path).is_ok_and(|data| ecad_easyeda::has_design(&data))
}

/// EasyEDA exports the schematic and the board of a design as `SCH_Name_2023-09-02.json` and
/// `PCB_PCB_Name_2023-09-02.json`. The name of the design, and the path and content of the other
/// file if it is next to this one.
fn twin(path: &Path, data: &[u8]) -> Option<(String, PathBuf, Vec<u8>)> {
    let (kind, title, date) = exported(path)?;
    let all = fs::read_dir(path.parent()?).ok()?.filter_map(|f| Some(f.ok()?.path()));
    let fits = |p: PathBuf| {
        let (other, name, day) = exported(&p)?;
        (other != kind && name == title).then_some((day == date, day, p))
    };
    // Of several, the one of the same day, or the newest.
    let mut others: Vec<_> = all.filter_map(fits).collect();
    others.sort();
    others.into_iter().rev().find_map(|(_, _, p)| {
        let other = fs::read(&p).ok().filter(|o| ecad_easyeda::is_pair(data, o))?;
        Some((title.clone(), p, other))
    })
}

/// What a design is called: like its file, without what EasyEDA adds to the names.
pub fn title(path: &Path) -> String {
    if let Some((_, title, _)) = exported(path) {
        return title;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let own = stem.strip_prefix("ProProject_").map(|t| without_date(t).0);
    own.filter(|t| !t.is_empty()).unwrap_or(&stem).to_owned()
}

/// `Name_2023-09-02` without the day, and the day.
fn without_date(name: &str) -> (&str, &str) {
    let is_date = |d: &str| {
        let fits =
            |(i, b): (usize, u8)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() };
        d.len() == 10 && d.bytes().enumerate().all(fits)
    };
    name.rsplit_once('_').filter(|(_, d)| is_date(d)).unwrap_or((name, ""))
}

/// Whether an exported file is a board or a schematic, with the name of the design and the day.
fn exported(path: &Path) -> Option<(&'static str, String, String)> {
    path.extension().filter(|e| e.eq_ignore_ascii_case("json"))?;
    let stem = path.file_stem()?.to_str()?;
    let kind = ["PCB", "SCH"].into_iter().find(|k| stem.starts_with(&format!("{k}_")))?;
    let mut title = stem;
    while let Some(rest) = title.strip_prefix("PCB_").or_else(|| title.strip_prefix("SCH_")) {
        title = rest;
    }
    let (title, date) = without_date(title);
    (!title.is_empty()).then(|| (kind, title.to_owned(), date.to_owned()))
}

/// The project a file belongs to: one next to it or in the folder above that names it.
fn project_of(path: &Path) -> Option<PathBuf> {
    let same = |a: &Path| a.canonicalize().ok() == path.canonicalize().ok();
    for folder in path.canonicalize().ok()?.ancestors().skip(1).take(2) {
        let all = fs::read_dir(folder).ok()?.filter_map(Result::ok).map(|f| f.path());
        let mut projects: Vec<PathBuf> = all
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("PrjPcb")))
            .collect();
        projects.sort();
        for project in projects {
            let files = fs::read(&project).ok().and_then(|d| ecad_altium::project_files(&d));
            let mut files = files.into_iter().flatten().filter_map(|f| find(folder, &f));
            if files.any(|f| same(&f)) {
                return Some(project);
            }
        }
    }
    None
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
    let Some(mut design) = read(path)? else { return Ok(None) };
    let others = std::mem::take(&mut design.more);
    let written = design.write();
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
    for other in others {
        let written = other.write();
        let own = folder.join(&written.name);
        let text = "The file has several designs. The others are projects of their own, with their own notes, in folders of this one";
        design.report.item(Level::Info, text, written.name.as_str());
        written.save(&own)?;
        finish(other, &own, &written.name)?;
    }
    finish(design, &folder, &written.name).map(Some)
}

/// What is left to do for a project that was written.
fn finish(design: Import, folder: &Path, name: &str) -> io::Result<Imported> {
    let mut report = design.report;
    let board = folder.join(format!("{name}.kicad_pcb"));
    if design.board.as_ref().is_some_and(has_unpoured) {
        pour(&board)?;
    }
    if design.schematic.is_some() {
        accept_designators(&folder.join(format!("{name}.kicad_sch")), &mut report)?;
    }
    if !report.notes.is_empty() {
        fs::write(folder.join(NOTES), report.to_string())?;
    }
    let project = folder.join(format!("{name}.kicad_pro"));
    Ok(Imported { folder: folder.to_owned(), project, source: design.source, report })
}

/// KiCad takes designators that end in a letter, such as `C10C`, for unfinished ones. The names
/// stay, because they are on the board and in parts lists.
fn accept_designators(path: &Path, report: &mut Report) -> io::Result<()> {
    let design = Design::load(path).map_err(io::Error::other)?;
    let odd = |r: &str| {
        !r.starts_with('#')
            && r.contains(|c: char| c.is_ascii_digit())
            && r.ends_with(char::is_alphabetic)
    };
    let names: Vec<&str> =
        design.parts.iter().map(|p| p.reference.as_str()).filter(|r| odd(r)).collect();
    let Some(one) = names.first() else { return Ok(()) };
    let text = "Designators that end in a letter count as unfinished here. They stay as they are, and the check of them is told so";
    report.item(Level::Info, text, format!("{one} and others like it"));
    let mut settings = ecad_erc::Settings::of(&design);
    let found = ecad_erc::check(&design, &settings, None);
    // The check stops at the first one, so this is one finding at most.
    let known = |message: &str| names.iter().any(|n| message.contains(&format!(" {n}?")));
    for f in found.iter().filter(|f| f.kind == ecad_erc::Kind::Unannotated && known(&f.message)) {
        settings.exclude(&design, f, "The designator is meant to end in a letter");
    }
    settings.save(&design)
}

/// Whether nothing can be written to a place, as on a disc or in someone else's folder.
fn is_closed(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem)
}

fn has_unpoured(board: &ecad_import::Board) -> bool {
    board.zones.iter().any(|z| z.keepout.is_none() && z.fills.is_empty() && !z.empty)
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
pub fn free_folder(place: &Path, name: &str) -> PathBuf {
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
        let design = Design::load(&done.folder.join("Top.kicad_sch")).unwrap();
        let nets = ecad_schematic::Nets::new(&design);
        let parts = design.components(&nets, ecad_schematic::Audience::Board);
        assert_eq!((parts.len(), parts[0].reference.as_str()), (1, "R1"));
        assert_eq!(parts[0].sheet_name, "/Filter/");
        let nets: Vec<(&str, &str)> =
            parts[0].terminals.iter().map(|t| (t.number.as_str(), t.net.as_str())).collect();
        assert_eq!(nets, [("1", "/SIGNAL"), ("2", "unconnected-(R1-Pad2)")]);

        // With a project, any of its sheets brings all of it, also from a folder below.
        fs::create_dir_all(folder.join("Sheets")).unwrap();
        fs::rename(folder.join("Top.SchDoc"), folder.join("Sheets/Top.SchDoc")).unwrap();
        let below = below.replace("TEXT=R1", "TEXT=R1C");
        fs::write(folder.join("Sheets/Below.SchDoc"), format!("{head}{below}")).unwrap();
        let list = "[Design]\nHierarchyMode=0\n[Document1]\nDocumentPath=Sheets\\Top.SchDoc\n\
            [Document2]\nDocumentPath=Sheets\\Below.SchDoc\n";
        fs::write(folder.join("All.PrjPcb"), list).unwrap();
        let done = import(&folder.join("Sheets/Below.SchDoc"), Goal::Beside(None)).unwrap();
        let done = done.unwrap();
        assert_eq!(done.project, folder.join("Sheets/All/All.kicad_pro"));
        let design = Design::load(&done.folder.join("All.kicad_sch")).unwrap();
        assert_eq!((design.sheets.len(), design.parts[0].reference.as_str()), (2, "R1C"));
        let notes = fs::read_to_string(done.folder.join(NOTES)).unwrap();
        assert!(notes.contains("Below.SchDoc belongs to the project All"), "{notes}");
        assert!(notes.contains("R1C and others like it"), "{notes}");
        let project = fs::read_to_string(&done.project).unwrap();
        assert!(project.contains("The designator is meant to end in a letter"), "{project}");
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Every design of a file becomes a project, the others in folders of the first one.
    #[test]
    fn several_designs_in_a_file() {
        let board = |title: &str, holes: &str| {
            format!(r#"{{"head": {{"docType": "3"}}, "title": "{title}", "shape": [{holes}]}}"#)
        };
        let hole = |x: i32| format!(r#""HOLE~{x}~10~3~h{x}~0""#);
        let few = board("Few", &hole(5));
        let many = board("Many", &[hole(10), hole(50)].join(", "));
        let folder = std::env::temp_dir().join(format!("ecad-several-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("Both.json");
        fs::write(&file, format!("[{few}, {many}]")).unwrap();
        assert!(is_design(&file));
        let done = import(&file, Goal::Beside(None)).unwrap().unwrap();
        assert_eq!(done.source, "EasyEDA");
        let holes = |file: &str| {
            let text = fs::read_to_string(done.folder.join(file)).unwrap();
            text.matches("(footprint ").count()
        };
        assert_eq!((holes("Both.kicad_pcb"), holes("Many/Many.kicad_pcb")), (1, 2));
        let notes = fs::read_to_string(done.folder.join(NOTES)).unwrap();
        assert!(notes.contains("in folders of this one: Many"), "{notes}");
        assert!(done.folder.join("Many").join(NOTES).exists());
        assert!(done.folder.join("Many/Many.kicad_pro").exists());

        fs::write(&file, r#"{"shape": 5, "docType": "3"}"#).unwrap();
        assert!(!is_design(&file) && import(&file, Goal::Beside(None)).unwrap().is_none());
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
