//! EasyEDA Pro: its own files, not those of EasyEDA Standard.

mod archive;
mod board;
mod library;
mod look;
mod row;
mod shape;
mod sheet;
mod symbols;
#[cfg(test)]
mod tests;

use crate::board::Converted;
use archive::{Archive, Document, Sheets};
use board::Drawn;
use ecad_import::board::Footprint;
use ecad_import::{Board, Import, Level, PageNames, Place, Report, Schematic, Severity, join};
pub use library::import_library;
use std::cmp::Reverse;
use std::collections::HashMap;

const PROGRAM: &str = "EasyEDA Pro";

/// A schematic and its board, or one of them.
#[derive(Clone, Copy)]
struct Design<'a> {
    title: &'a str,
    sheets: Option<&'a Sheets>,
    board: Option<&'a Document>,
}

/// The designs in a file, the one with the most parts first. A schematic can have several boards.
fn designs(file: &Archive) -> Vec<Design<'_>> {
    let parts = |d: &Document| d.all("COMPONENT").count();
    let only = file.boards.len() == 1 && file.schematics.len() == 1;
    let mut out: Vec<Design> = Vec::new();
    let mut used: Vec<&str> = Vec::new();
    for board in &file.boards {
        let pair = file.pairs.iter().find(|p| p.board == board.id);
        let sheets = file.schematics.iter().find(|s| match pair {
            Some(p) if !p.schematic.is_empty() => s.id == p.schematic,
            _ => only,
        });
        used.extend(sheets.map(|s| s.id.as_str()));
        // Boards are often called "PCB1", and the pair has the better name.
        let title = pair.map(|p| p.title.as_str()).filter(|t| !t.is_empty());
        let count = file.pairs.iter().filter(|p| Some(p.title.as_str()) == title).count();
        let title = title.filter(|_| count == 1).unwrap_or(&board.title);
        out.push(Design { title, sheets, board: Some(board) });
    }
    for s in file.schematics.iter().filter(|s| !used.contains(&s.id.as_str())) {
        out.push(Design { title: &s.title, sheets: Some(s), board: None });
    }
    out.sort_by_key(|d| {
        let on_sheets = d.sheets.map_or(0, |s| s.sheets.iter().map(parts).sum());
        (d.board.is_none(), Reverse(d.board.map_or(on_sheets, parts)))
    });
    out
}

/// Whether a zip was written by EasyEDA Pro, and is not a zip of its files with others.
pub fn is_archive(data: &[u8]) -> bool {
    archive::is_whole(data)
}

/// Whether a file holds a design, and not only parts of a library.
pub fn has_design(data: &[u8]) -> bool {
    Archive::read("", data).is_some_and(|f| library::has_design(&f))
}

/// Reads a project, or a single drawing. `None` if the file is not one of EasyEDA Pro.
pub fn import(name: &str, data: &[u8]) -> Option<Import> {
    let file = Archive::read(name, data)?;
    let all = designs(&file);
    let (first, others) = all.split_first()?;
    let mut out = read_design(name, &file, first);
    for b in &file.broken {
        out.report.item(Level::Lost, "Files that could not be read", b.as_str());
    }
    let mut names = PageNames::default();
    names.take(name);
    for d in others {
        let title = names.take(if d.title.is_empty() { "Design" } else { d.title });
        out.more.push(read_design(&title, &file, d));
    }
    Some(out)
}

fn read_design(name: &str, file: &Archive, d: &Design) -> Import {
    let mut out = Import { name: name.to_owned(), source: PROGRAM.to_owned(), ..Import::default() };
    let mut drawn = board::convert(file, d.board, d.sheets);
    let own = &mut drawn.board.board;
    for f in own.footprints.iter_mut().chain(&mut own.templates) {
        f.library.clone_from(&out.name);
    }
    // Only pads and holes without a part can share a name and differ.
    own.name_variants();
    if let Some(sheets) = d.sheets {
        add_schematic(&mut out, file, sheets, &mut drawn, d.board.is_some());
    }
    let Drawn { board: c, .. } = drawn;
    if d.board.is_some() {
        add_board(&mut out, c);
    } else if !c.board.templates.is_empty() {
        // The parts of the schematic need them once there is a board.
        out.footprints = Some(c.board);
        out.models = c.models.into_files();
        out.report.append(c.report);
    }
    out
}

/// Adds a schematic, and ties the board to it.
fn add_schematic(
    out: &mut Import,
    file: &Archive,
    sheets: &Sheets,
    drawn: &mut Drawn,
    has_board: bool,
) {
    let board = &mut drawn.board.board;
    // The board can have another footprint than the sheet says.
    let mut on_board: HashMap<String, String> = HashMap::new();
    for f in board.footprints.iter().filter(|f| !f.board_only) {
        on_board.insert(f.reference().to_owned(), format!("{}:{}", f.library, f.name));
    }
    let link = |reference: &str, footprint: &str| {
        let own = (reference.to_owned(), footprint.to_owned());
        let by_sheet = drawn.links.get(&own).map(|n| format!("{}:{n}", out.name));
        on_board.get(reference).cloned().or(by_sheet)
    };
    let mut report = Report::default();
    let (schematic, ids) = sheet::draw(file, sheets, &link, &mut report);
    out.schematic = Some(schematic);
    let schematic = out.schematic.as_ref().expect("it was just set");
    match out.circuit() {
        _ if !has_board => {}
        Ok(circuit) => {
            let places = places(schematic, &ids, board, &drawn.ids);
            let old = board.nets.clone();
            let joined = join(&circuit, schematic, board, &places, &mut report);
            for name in drawn.board.rules.classes.iter_mut().flat_map(|c| &mut c.nets) {
                if let Some(i) = old.iter().position(|n| n == name) {
                    name.clone_from(&board.nets[joined.nets[i]]);
                }
            }
        }
        Err(e) => {
            let text = "The board and the schematic could not be compared";
            report.item(Level::Lost, text, e);
        }
    }
    let text = "Parts of EasyEDA often call all their pins inputs, and do not tell those that give power, so the checks for inputs without a source are off";
    report.add(Level::Info, text);
    for kind in ["power_pin_not_driven", "pin_not_driven"] {
        out.schematic_severities.push((kind.to_owned(), Severity::Ignore));
    }
    out.report.append(report);
}

/// The symbol of each part of a board: that with the same designator, or else that with the same
/// id. `own` has the ids of the parts on the board.
fn places(
    s: &Schematic,
    ids: &sheet::Ids,
    board: &Board,
    own: &HashMap<String, String>,
) -> Vec<Option<Place>> {
    let mut by_id: HashMap<&str, (Place, &str)> = HashMap::new();
    let mut by_name: HashMap<&str, Place> = HashMap::new();
    for (i, u) in s.uses().iter().enumerate() {
        for (id, (page, at)) in ids.iter().filter(|(_, (page, _))| *page == u.page) {
            let reference = s.pages[*page].parts[*at].field("Reference");
            by_name.entry(reference).or_insert((i, *at));
            if !id.is_empty() {
                by_id.entry(id).or_insert(((i, *at), reference));
            }
        }
    }
    let place = |f: &Footprint| {
        let same = own.get(&f.key).and_then(|id| by_id.get(id.as_str()));
        let exact = same.filter(|(_, reference)| *reference == f.reference()).map(|(p, _)| *p);
        exact.or_else(|| by_name.get(f.reference()).copied()).or(same.map(|(p, _)| *p))
    };
    board.footprints.iter().map(|f| (!f.board_only).then(|| place(f)).flatten()).collect()
}

fn add_board(out: &mut Import, mut c: Converted) {
    c.board.repair_edge().tell(&mut c.report);
    c.board.allow_mask_bridges();
    c.board.center_on_page();
    let text = "EasyEDA does not check the silkscreen. These checks are off, and can be turned on in the board setup";
    c.report.add(Level::Info, text);
    for kind in ["silk_over_copper", "silk_overlap", "silk_edge_clearance"] {
        out.severities.push((kind.to_owned(), Severity::Ignore));
    }
    out.rules = c.rules;
    out.models = c.models.into_files();
    out.board = Some(c.board);
    out.report.append(c.report);
}
