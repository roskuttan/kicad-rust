//! Reads designs and libraries of EasyEDA.

mod board;
mod document;
mod library;
mod path;
mod pro;
mod record;
mod sheet;
#[cfg(test)]
mod tests;

use board::Converted;
use document::{Document, File, Kind};
use ecad_import::schematic::Power;
use ecad_import::{Board, Import, Level, PageNames, Place, Schematic, Severity, join};
pub use library::import_library;
pub use pro::is_archive;
use sheet::Setting;
use std::collections::{HashMap, HashSet};

const PROGRAM: &str = "EasyEDA";

/// A design: a schematic, a board, or a whole project as an archive. `None` if the file is not one
/// of EasyEDA.
pub fn import(name: &str, data: &[u8]) -> Option<Import> {
    if let Some(out) = pro::import(name, data) {
        return Some(out);
    }
    let file = File::read(data)?;
    let all = designs(&file);
    let (first, others) = all.split_first()?;
    let mut out = read_design(name, first);
    for b in &file.broken {
        out.report.item(Level::Lost, "Files that could not be read", b.as_str());
    }
    let mut names = PageNames::default();
    names.take(name);
    for d in others {
        let title = d.board.or(d.sheets.first().copied()).map_or("", |d| d.title.as_str());
        let title = names.take(if title.is_empty() { "Design" } else { title });
        out.more.push(read_design(&title, d));
    }
    Some(out)
}

/// Whether a file holds a design, and not only parts of a library.
pub fn has_design(data: &[u8]) -> bool {
    let has = |f: File| f.documents.iter().any(|d| matches!(d.kind, Kind::Board | Kind::Sheet));
    pro::has_design(data) || File::read(data).is_some_and(has)
}

/// A design whose schematic and board are in two files, which is how EasyEDA exports them. `None`
/// if they are not of one design, by the names of their parts.
pub fn import_pair(name: &str, data: &[u8], other: &[u8]) -> Option<Import> {
    let file = pair(data, other)?;
    Some(read_design(name, designs(&file).first()?))
}

/// Whether two files are schematic and board of one design.
pub fn is_pair(data: &[u8], other: &[u8]) -> bool {
    pair(data, other).is_some()
}

fn pair(data: &[u8], other: &[u8]) -> Option<File> {
    let (mut file, other) = (File::read(data)?, File::read(other)?);
    let last = file.documents.iter().map(|d| d.group).max().unwrap_or(0);
    file.documents.extend(other.documents.into_iter().map(|mut d| {
        d.group += last + 1;
        d
    }));
    let boards: Vec<HashSet<String>> = file.all(Kind::Board).map(Document::designators).collect();
    let [board] = &boards[..] else { return None };
    let sheets: HashSet<usize> = file.all(Kind::Sheet).map(|d| d.group).collect();
    let drawn: HashSet<String> = file.all(Kind::Sheet).flat_map(Document::designators).collect();
    let shared = board.intersection(&drawn).count();
    (sheets.len() == 1 && shared > 0 && shared * 2 >= board.len()).then_some(file)
}

/// A schematic and its board, or one of them.
#[derive(Clone, Debug, Default)]
struct Design<'a> {
    sheets: Vec<&'a Document>,
    board: Option<&'a Document>,
}

/// The designs in a file, the one with the most parts first. A schematic can have several boards.
fn designs(file: &File) -> Vec<Design<'_>> {
    let mut schematics: Vec<(Vec<&Document>, HashSet<String>)> = Vec::new();
    let mut group = None;
    for d in file.all(Kind::Sheet) {
        if group != Some(d.group) {
            schematics.push(Default::default());
            group = Some(d.group);
        }
        let last = schematics.last_mut().expect("it was just added");
        last.0.push(d);
        last.1.extend(d.designators());
    }
    let mut used = HashSet::new();
    let boards: Vec<&Document> = file.all(Kind::Board).collect();
    let only = boards.len() == 1 && schematics.len() == 1;
    let mut out: Vec<(usize, Design)> = Vec::new();
    for board in boards {
        let own = board.designators();
        let shared = schematics.iter().map(|(_, s)| own.intersection(s).count());
        let best = shared.enumerate().max_by_key(|(i, n)| (*n, std::cmp::Reverse(*i)));
        let best = best.filter(|(_, n)| only || (*n > 0 && *n * 2 >= own.len()));
        used.extend(best.map(|(i, _)| i));
        let sheets = best.map_or(Vec::new(), |(i, _)| schematics[i].0.clone());
        out.push((own.len(), Design { sheets, board: Some(board) }));
    }
    for (i, (sheets, own)) in schematics.into_iter().enumerate() {
        if !used.contains(&i) {
            out.push((own.len(), Design { sheets, board: None }));
        }
    }
    out.sort_by_key(|(parts, d)| (d.board.is_none(), std::cmp::Reverse(*parts)));
    out.into_iter().map(|(_, d)| d).collect()
}

fn read_design(name: &str, d: &Design) -> Import {
    let mut out = Import { name: name.to_owned(), source: PROGRAM.to_owned(), ..Import::default() };
    let sheets = &d.sheets;
    let mut board = d.board.map(board::convert);
    if let Some(c) = &mut board {
        c.board.footprints.iter_mut().for_each(|f| f.library.clone_from(&out.name));
        c.board.name_variants();
    }
    if !sheets.is_empty() {
        add_schematic(&mut out, sheets, board.as_mut());
    }
    if let Some(c) = board {
        add_board(&mut out, c);
    }
    out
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
