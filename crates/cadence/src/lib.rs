//! Reads designs of Cadence's programs: Allegro and OrCAD.

pub mod allegro;
pub mod capture;
mod pair;

use allegro::file::{File, Role};
use capture::Design;
use ecad_import::board::Islands;
use ecad_import::{Compound, Import, Level, Library, Report, Severity};
pub use pair::Names;

pub const PROGRAM: &str = "Allegro";

const TOO_OLD: &str = "This file is from a version before 16, which cannot be read. Allegro and its free viewer from 16 on can save it anew";

/// Whether a file that begins like this is one that we know, even if it is too old to be read.
pub fn is_one(head: &[u8]) -> bool {
    allegro::is_one(head) || allegro::is_too_old(head)
}

/// What the user has to know if a file could not be read completely.
fn say_state(file: &File, report: &mut Report) {
    if file.gaps.0 > 0 {
        let text = "Places in the file that could not be read, so something can be missing";
        report.item(Level::Lost, text, format!("{} of them, {} bytes", file.gaps.0, file.gaps.1));
    }
    if !file.head.known {
        let text = "This file is from a version of the program that is newer than all we know. Please compare it with the original";
        report.add(Level::Lost, text);
    }
}

/// A library of Capture, or a footprint of Allegro, which is a file of its own and is called like
/// that file. `None` if the file is something else.
pub fn import_library(name: &str, data: &[u8]) -> Option<Library> {
    if let Some(design) = open(data) {
        return Some(capture::import_library(&design));
    }
    let mut out = Library { source: PROGRAM.to_owned(), ..Library::default() };
    if allegro::is_too_old(data) {
        out.report.add(Level::Lost, TOO_OLD);
        return Some(out);
    }
    let file = File::read(data).filter(|f| f.head.role == Role::Footprint)?;
    let name = name.rsplit_once('.').map_or(name, |n| n.0);
    let mut c = allegro::footprint(&file, &ecad_import::file_name(name));
    say_state(&file, &mut c.report);
    c.board.repair_courtyards();
    c.board.allow_mask_bridges();
    out.report.append(c.report);
    out.add_footprints(c.board, c.models);
    Some(out)
}

/// A board or a schematic. `None` if the file is something else. `files` finds others by the
/// paths in this one, as a program on Windows writes them.
pub fn import(name: &str, data: &[u8], files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<Import> {
    match open(data) {
        Some(design) => capture::import(name, design, files),
        None => board(name, data),
    }
}

/// Asks for all files that belong to a schematic of Capture. Whether it is one.
pub fn visit(name: &str, data: &[u8], files: &dyn Fn(&str) -> Option<Vec<u8>>) -> bool {
    let design = open(data).filter(|d| d.settings.design);
    design.map(|d| capture::visit(name, d, files)).is_some()
}

/// A schematic of Capture with its board, whichever of the two is the first.
pub fn import_pair(
    name: &str,
    one: &[u8],
    other: &[u8],
    files: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Option<Import> {
    let (design, data) = match open(one) {
        Some(design) => (design, other),
        None => (open(other)?, one),
    };
    let mut out = capture::import(name, design, files)?;
    pair::add(&mut out, board(name, data)?);
    Some(out)
}

/// A design or library of Capture.
fn open(data: &[u8]) -> Option<Design> {
    let file = Compound::read(data).filter(|f| Design::is_one(f))?;
    Design::read(&file)
}

fn board(name: &str, data: &[u8]) -> Option<Import> {
    let mut out = Import { name: name.to_owned(), source: PROGRAM.to_owned(), ..Import::default() };
    if allegro::is_too_old(data) {
        out.report.add(Level::Lost, TOO_OLD);
        return Some(out);
    }
    let file = File::read(data).filter(|f| f.head.role != Role::Footprint)?;
    let mut c = allegro::convert(&file);
    say_state(&file, &mut c.report);
    for name in c.board.repair_courtyards() {
        let text = "Lines in courtyards that enclose nothing moved to the fabrication layer";
        c.report.item(Level::Info, text, name);
    }
    c.board.repair_edge().tell(&mut c.report);
    c.board.name_parts(&mut c.report);
    c.board.footprints.iter_mut().for_each(|f| f.library.clone_from(&out.name));
    c.board.name_variants();
    c.board.allow_mask_bridges();
    c.board.center_on_page();
    let text = "Allegro does not measure silkscreen against pads, other silkscreen and the board edge, so those checks of KiCad are off";
    c.report.add(Level::Info, text);
    for kind in ["silk_over_copper", "silk_overlap", "silk_edge_clearance"] {
        out.severities.push((kind.to_owned(), Severity::Ignore));
    }
    if c.board.zones.iter().any(|z| z.islands == Islands::Keep) {
        // Copper without a connection is wanted there.
        out.severities.push(("isolated_copper".to_owned(), Severity::Ignore));
    }
    out.board = Some(c.board);
    out.models = c.models.into_files();
    out.rules = c.rules;
    out.rules.minimum.allow_present(out.board.as_ref().expect("it was just made"));
    out.report.append(c.report);
    Some(out)
}
