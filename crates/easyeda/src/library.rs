//! Libraries: symbols and footprints that were saved by themselves, and the parts of designs. People
//! can only save their own parts one by one, or as a design that has all of them.

use crate::document::{Document, File, Kind};
use crate::sheet::symbols;
use crate::{PROGRAM, board, designs, read_design};
use ecad_import::{Level, Library, Report};
use std::collections::HashMap;

/// Reads a library. `None` if the file has no parts.
pub fn import_library(data: &[u8]) -> Option<Library> {
    if let Some(out) = crate::pro::import_library(data) {
        return Some(out);
    }
    let file = File::read(data)?;
    let mut out = Library { source: PROGRAM.to_owned(), ..Library::default() };
    for b in &file.broken {
        out.report.item(Level::Lost, "Files that could not be read", b.as_str());
    }
    let mut names: HashMap<String, String> = HashMap::new();
    for d in file.all(Kind::Footprint) {
        let mut c = board::convert_footprint(d);
        c.board.repair_courtyards();
        let package = c.board.footprints.first().map(|f| f.key.clone()).unwrap_or_default();
        let name = out.add_footprints(c.board, c.models).pop();
        out.report.append(c.report);
        if let Some(name) = name {
            names.entry(package).or_insert(name);
        }
    }
    let docs: Vec<&Document> = file.all(Kind::Symbol).collect();
    let mut report = Report::default();
    out.symbols = symbols(&docs, &|package| names.get(package).cloned(), &mut report);
    out.report.append(report);
    for d in designs(&file) {
        // Notes on the design itself say nothing about its parts.
        let library = read_design("Parts", &d).into_library();
        out.add(library);
    }
    let has_parts = !out.symbols.is_empty() || !out.board.footprints.is_empty();
    has_parts.then_some(out)
}
