//! Reads designs and libraries of EasyEDA.

mod board;
mod document;
mod path;
mod record;
mod sheet;

use board::Converted;
use document::{Document, File, Kind};
use ecad_import::schematic::Power;
use ecad_import::{Board, Import, Level, Place, Schematic, Severity, join};
use sheet::Setting;
use std::collections::HashMap;

const PROGRAM: &str = "EasyEDA";

/// A design: a schematic, a board, or a whole project as an archive. `None` if the file is not one
/// of EasyEDA.
pub fn import(name: &str, data: &[u8]) -> Option<Import> {
    let file = File::read(data)?;
    let mut out = Import { name: name.to_owned(), source: PROGRAM.to_owned(), ..Import::default() };
    for b in &file.broken {
        out.report.item(Level::Lost, "Files that could not be read", b.as_str());
    }
    let board = file.all(Kind::Board).next();
    let sheets: Vec<&Document> = file.all(Kind::Sheet).collect();
    if board.is_none() && sheets.is_empty() {
        return None;
    }
    let mut board = board.map(board::convert);
    if let Some(c) = &mut board {
        c.board.footprints.iter_mut().for_each(|f| f.library.clone_from(&out.name));
        c.board.name_variants();
    }
    if !sheets.is_empty() {
        add_schematic(&mut out, &sheets, board.as_mut());
    }
    if let Some(c) = board {
        add_board(&mut out, c);
    }
    Some(out)
}

/// Adds a schematic, and ties the board to it.
fn add_schematic(out: &mut Import, sheets: &[&Document], board: Option<&mut Converted>) {
    let mut links: HashMap<String, String> = HashMap::new();
    for f in board.iter().flat_map(|c| &c.board.footprints).filter(|f| !f.board_only) {
        links.insert(f.reference().to_owned(), format!("{}:{}", f.library, f.name));
    }
    let setting = Setting {
        footprint: &|reference, _| links.get(reference).cloned(),
        on_board: &|reference| links.contains_key(reference),
    };
    let (schematic, mut report) = sheet::draw(sheets, &setting);
    out.schematic = Some(schematic);
    let schematic = out.schematic.as_ref().expect("it was just set");
    match (board, out.circuit()) {
        (Some(c), Ok(circuit)) => {
            let places = places(schematic, &c.board);
            let old = c.board.nets.clone();
            let joined = join(&circuit, schematic, &mut c.board, &places, &mut report);
            for name in c.rules.classes.iter_mut().flat_map(|c| &mut c.nets) {
                if let Some(i) = old.iter().position(|n| n == name) {
                    name.clone_from(&c.board.nets[joined.nets[i]]);
                }
            }
        }
        (Some(_), Err(e)) => {
            let text = "The board and the schematic could not be compared";
            report.item(Level::Lost, text, e);
        }
        (None, _) => {
            let text = "The footprints of the parts are not in the file, only their names. Each part has the name in its field \"Package\"";
            report.add(Level::Changed, text);
        }
    }
    let text = "EasyEDA does not tell pins that give power from those that take it, so the check for power inputs without a supply is off";
    report.add(Level::Info, text);
    out.schematic_severities.push(("power_pin_not_driven".to_owned(), Severity::Ignore));
    out.report.append(report);
}

/// The symbol of each part of a board.
fn places(s: &Schematic, board: &Board) -> Vec<Option<Place>> {
    let mut known: HashMap<&str, Place> = HashMap::new();
    for (i, u) in s.uses().iter().enumerate() {
        for (at, p) in s.pages[u.page].parts.iter().enumerate() {
            if s.symbols[p.symbol].power == Power::No {
                known.entry(p.field("Reference")).or_insert((i, at));
            }
        }
    }
    board.footprints.iter().map(|f| known.get(f.reference()).copied()).collect()
}

fn add_board(out: &mut Import, mut c: Converted) {
    c.board.repair_edge().tell(&mut c.report);
    c.board.allow_mask_bridges();
    c.board.center_on_page();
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
