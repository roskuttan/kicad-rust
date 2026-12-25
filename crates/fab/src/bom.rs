//! The list of parts to buy.

use crate::place::{one_line, unescape};
use crate::sorting::by_number;
use crate::{File, Job};
use ecad_board::Footprint;
use std::collections::BTreeSet;

/// Fields that have a column of their own, or none.
const KNOWN: [&str; 6] =
    ["Reference", "Value", "Footprint", "Datasheet", "Description", "Sim.Enable"];

/// One line of the list: parts that are the same.
struct Line<'a> {
    references: Vec<String>,
    value: String,
    package: &'a str,
    /// The value of each extra field.
    more: Vec<String>,
}

/// Whether somebody has to buy this part.
fn is_bought(f: &Footprint) -> bool {
    !["exclude_from_bom", "virtual", "dnp"].iter().any(|a| f.has_attribute(a))
}

/// The parts of the board, those that are the same together. Has the columns of KiCad's list,
/// and one for each other field that a part has, such as the order number at a shop.
pub fn parts_list(job: &Job) -> File {
    let bought = || job.board.footprints.iter().filter(|f| is_bought(f));
    let fields = bought().flat_map(|f| &f.texts).filter(|t| !t.text.trim().is_empty());
    let names = fields.filter_map(|t| t.field.as_deref());
    let extra: BTreeSet<&str> = names
        .filter(|n| !KNOWN.contains(n) && !n.starts_with("Sim.") && !n.starts_with("ki_"))
        .collect();

    let mut lines: Vec<Line> = Vec::new();
    for f in bought() {
        let reference = one_line(&ecad_scene::shown(f.reference(), job.board, Some(f), ""));
        let clean = |s: &str| one_line(&unescape(s)).trim().to_owned();
        let value = clean(f.value());
        let package = f.lib_id.split_once(':').map_or(&*f.lib_id, |(_, name)| name);
        let more: Vec<_> = extra.iter().map(|n| clean(f.field(n).unwrap_or(""))).collect();
        let same = |l: &&mut Line| (&l.value, l.package, &l.more) == (&value, package, &more);
        match lines.iter_mut().find(same) {
            Some(l) => l.references.push(reference),
            None => lines.push(Line { references: vec![reference], value, package, more }),
        }
    }
    for l in &mut lines {
        l.references.sort_by(|a, b| by_number(a, b));
    }
    lines.sort_by(|a, b| by_number(&a.references[0], &b.references[0]));

    let mut text = String::new();
    let mut row = |cells: &mut dyn Iterator<Item = &str>| {
        let cells = cells.map(|c| format!("\"{}\"", c.replace('"', "\"\"")));
        text.push_str(&cells.collect::<Vec<_>>().join(","));
        text.push('\n');
    };
    row(&mut ["Refs", "Value", "Footprint", "Qty"].into_iter().chain(extra.iter().copied()));
    for l in &lines {
        let (references, count) = (l.references.join(","), l.references.len().to_string());
        let own = [&*references, &l.value, l.package, &count];
        row(&mut own.into_iter().chain(l.more.iter().map(String::as_str)));
    }
    File { name: format!("{}-parts.csv", job.name), text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Stamp;
    use ecad_board::Board;

    #[test]
    fn puts_parts_that_are_the_same_together() {
        let part = |id: usize, name: &str, value: &str, more: &str| {
            format!(
                "(footprint \"R:R_0603\" (layer \"F.Cu\") (uuid \"{id}\") (at 0 0)
                 (property \"Reference\" \"{name}\" (at 0 0 0) (layer \"F.SilkS\"))
                 (property \"Value\" \"{value}\" (at 0 0 0) (layer \"F.Fab\")) {more})"
            )
        };
        let shop = |n: &str| format!("(property \"Shop\" \"{n}\" (at 0 0 0) (layer \"F.Fab\"))");
        let parts = [
            part(1, "R10", "10k{slash}1%", &shop("C1")),
            part(2, "R9", "10k{slash}1%", &shop("C1")),
            part(3, "R1", "10k{slash}1%", &shop("C2")),
            part(4, "R2", "1\\\"", ""),
            part(5, "R3", "1k", "(attr smd dnp)"),
            part(6, "H1", "Hole", "(attr exclude_from_bom)"),
        ];
        let board = format!(
            "(kicad_pcb (version 20241229) (generator \"test\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)) {})",
            parts.concat()
        );
        let board = Board::parse(&board).unwrap();
        let file = parts_list(&Job { board: &board, name: "a", stamp: &Stamp::at(0) });
        assert_eq!(file.name, "a-parts.csv");
        let expected = "\"Refs\",\"Value\",\"Footprint\",\"Qty\",\"Shop\"\n\
                        \"R1\",\"10k/1%\",\"R_0603\",\"1\",\"C2\"\n\
                        \"R2\",\"1\"\"\",\"R_0603\",\"1\",\"\"\n\
                        \"R9,R10\",\"10k/1%\",\"R_0603\",\"2\",\"C1\"\n";
        assert_eq!(file.text, expected);
    }
}
