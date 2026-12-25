//! Reads designs and libraries of EasyEDA.

mod board;
mod document;
mod path;
mod record;

use board::Converted;
use document::{File, Kind};
use ecad_import::{Import, Level, Severity};

const PROGRAM: &str = "EasyEDA";

/// A design: a schematic, a board, or a whole project as an archive. `None` if the file is not one
/// of EasyEDA.
pub fn import(name: &str, data: &[u8]) -> Option<Import> {
    let file = File::read(data)?;
    let mut out = Import { name: name.to_owned(), source: PROGRAM.to_owned(), ..Import::default() };
    for b in &file.broken {
        out.report.item(Level::Lost, "Files that could not be read", b.as_str());
    }
    let board = file.all(Kind::Board).next()?;
    add_board(&mut out, board::convert(board));
    Some(out)
}

fn add_board(out: &mut Import, mut c: Converted) {
    c.board.repair_edge().tell(&mut c.report);
    c.board.allow_mask_bridges();
    c.board.center_on_page();
    c.board.footprints.iter_mut().for_each(|f| f.library.clone_from(&out.name));
    c.board.name_variants();
    let text = "EasyEDA does not check the silkscreen, nor how near holes and copper are to each other and to the board's edge. These checks are off, and can be turned on in the board setup";
    c.report.add(Level::Info, text);
    for kind in ["silk_over_copper", "silk_overlap", "silk_edge_clearance"] {
        out.severities.push((kind.to_owned(), Severity::Ignore));
    }
    out.rules = c.rules;
    out.models = c.models.into_files();
    out.board = Some(c.board);
    out.report.append(c.report);
}
