//! EasyEDA Pro: its own files, not those of EasyEDA Standard.

mod archive;
mod look;
mod row;
mod sheet;
mod symbols;

use archive::{Archive, Document, Sheets};
use ecad_import::{Import, Level, PageNames, Severity};
use std::cmp::Reverse;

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
    if let Some(sheets) = d.sheets {
        let (schematic, _) = sheet::draw(file, sheets, &|_, _| None, &mut out.report);
        out.schematic = Some(schematic);
        let text = "Parts of EasyEDA often call all their pins inputs, and do not tell those that give power, so the checks for inputs without a source are off";
        out.report.add(Level::Info, text);
        for kind in ["power_pin_not_driven", "pin_not_driven"] {
            out.schematic_severities.push((kind.to_owned(), Severity::Ignore));
        }
    }
    out
}
