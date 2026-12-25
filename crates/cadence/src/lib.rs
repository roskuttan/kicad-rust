//! Reads designs of Cadence's programs: Allegro and OrCAD.

pub mod allegro;

use allegro::file::File;
use ecad_import::board::Islands;
use ecad_import::{Import, Level, Severity};

pub const PROGRAM: &str = "Allegro";

/// Whether a file that begins like this is one that we know, even if it is too old to be read.
pub fn is_one(head: &[u8]) -> bool {
    allegro::is_one(head) || allegro::is_too_old(head)
}

/// A board. `None` if the file is something else.
pub fn import(name: &str, data: &[u8]) -> Option<Import> {
    let mut out = Import { name: name.to_owned(), source: PROGRAM.to_owned(), ..Import::default() };
    if allegro::is_too_old(data) {
        let text = "This file is from a version before 16, which cannot be read. Allegro and its free viewer from 16 on can save it anew";
        out.report.add(Level::Lost, text);
        return Some(out);
    }
    let file = File::read(data)?;
    let mut c = allegro::convert(&file);
    if file.gaps.0 > 0 {
        let text = "Places in the file that could not be read, so something can be missing";
        c.report.item(Level::Lost, text, format!("{} of them, {} bytes", file.gaps.0, file.gaps.1));
    }
    if !file.head.known {
        let text = "This file is from a version of the program that is newer than all we know. Please compare it with the original";
        c.report.add(Level::Lost, text);
    }
    for name in c.board.repair_courtyards() {
        let text = "Lines in courtyards that enclose nothing moved to the fabrication layer";
        c.report.item(Level::Info, text, name);
    }
    c.board.repair_edge().tell(&mut c.report);
    c.board.name_parts(&mut c.report);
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
