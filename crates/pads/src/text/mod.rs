//! Reads the text files that PADS Layout exports (`.asc`), also those other programs write.

mod lines;
mod misc;
mod parts;
mod routes;
mod shapes;
#[cfg(test)]
mod tests;

use crate::design::{Design, Unit};
use ecad_geom::Vec2;
use lines::{Lines, Words, number, section};
use std::collections::HashMap;

/// A unit of BASIC: 1/38100 mil.
const BASIC: f64 = 2.0 / 3.0;

struct Reader {
    lines: Lines,
    design: Design,
    /// Lengths are in the program's own small unit everywhere.
    basic: bool,
    /// Pieces of lines say their style, which older versions do not.
    styles: bool,
    /// Texts say their font, which older versions do not.
    fonts: bool,
    /// How many groups of pieces there were.
    tags: u32,
    nets: HashMap<String, usize>,
}

/// The unit a word stands for, and its length in nanometres.
fn unit(word: &str) -> Option<(Unit, f64)> {
    Some(match word {
        "BASIC" => (Unit::Mil, BASIC),
        "MILS" | "MIL" => (Unit::Mil, 25_400.0),
        "METRIC" | "MM" => (Unit::Mm, 1_000_000.0),
        "INCHES" | "INCH" => (Unit::Inch, 25_400_000.0),
        _ => return None,
    })
}

/// Whether a file that begins like this is a board as text.
pub fn is_board(head: &[u8]) -> bool {
    let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    let start = head.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(0);
    head[start..].starts_with(b"!PADS-POWERPCB") || head[start..].starts_with(b"!PADS-LAYOUT")
}

pub fn read(data: &[u8]) -> Option<Design> {
    if !is_board(data) {
        return None;
    }
    let mut lines = Lines::new(data);
    let head = lines.any()?;
    let head = head.trim_start_matches('\u{feff}').trim_start_matches('!');
    let head = head.split('!').next().unwrap_or_default().to_uppercase();
    let words: Vec<&str> = head.split('-').collect();
    let is_version =
        |w: &&&str| w.starts_with('V') && w[1..].starts_with(|c: char| c.is_ascii_digit());
    let version = words.iter().find(is_version).map_or("", |w| *w);
    let (unit, step) = words.iter().find_map(|w| unit(w)).unwrap_or((Unit::Mil, BASIC));
    lines.unit = step;
    let number: f64 = version[version.len().min(1)..].parse().unwrap_or(9.5);
    // Versions went 5.0, 2005, 2007 and then 9.0.
    let styles = (9.2..100.0).contains(&number);
    let styles = lines.remarks_have(" PIECETYPE CORNERS WIDTHHGHT", "LINESTYLE").unwrap_or(styles);
    let mut r = Reader {
        basic: words.contains(&"BASIC"),
        lines,
        design: Design { version: version.to_owned(), unit, step, copper: 2, ..Design::default() },
        styles,
        fonts: number >= 9.0,
        tags: 0,
        nets: HashMap::new(),
    };
    while let Some(line) = r.lines.any() {
        match section(&line) {
            Some("PCB") => r.settings(),
            Some("TEXT") => {
                while r.at_text() {
                    let text = r.text(Vec2::default());
                    r.design.texts.extend(text);
                }
            }
            Some("LINES") => r.items(),
            Some("VIA") => r.vias(),
            Some("PARTDECAL") => r.decals(),
            Some("PARTTYPE" | "PARTT") => r.types(),
            Some("PART") => r.parts(),
            Some("NET" | "CONNECTION") => r.net_list(),
            Some("ROUTE") => r.routes(),
            Some("POUR") => r.pours(),
            Some("TESTPOINT") => r.tests(),
            Some("JUMPER") => r.jumpers(),
            Some("CLUSTER") => r.clusters(),
            Some("MISC") => r.misc(),
            Some("END") => break,
            // Copies of circuits, whose parts and tracks are in the other sections.
            _ => {}
        }
    }
    Some(r.design)
}

impl Reader {
    fn skip(&mut self, what: &str) {
        *self.design.skipped.entry(what.to_owned()).or_default() += 1;
    }

    fn settings(&mut self) {
        while let Some(line) = self.lines.next() {
            let mut w = Words::new(&line);
            let key = w.word();
            let first = w.number();
            let unit = self.lines.unit;
            let d = &mut self.design;
            match (key, first) {
                ("UNITS", Some(n)) => {
                    d.unit = match n as i32 {
                        1 => Unit::Mm,
                        2 => Unit::Inch,
                        _ => Unit::Mil,
                    }
                }
                ("MAXIMUMLAYER" | "MAXLAYER", Some(n)) => d.copper = (n as i32).clamp(1, 64),
                ("THERLINEWID", Some(n)) => d.spokes.0 = n * unit,
                ("THERSMDWID", Some(n)) => d.spokes.1 = n * unit,
                ("DRLOVERSIZE", Some(n)) => d.drill_oversize = n * unit,
                ("HATCHGRID", Some(n)) => d.hatch_grid = n * unit,
                ("JOBNAME", _) => {
                    let name = line["JOBNAME".len()..].trim();
                    name.clone_into(&mut d.job);
                }
                _ => {}
            }
        }
    }

    fn items(&mut self) {
        while let Some(line) = self.lines.next() {
            let mut w = Words::new(&line);
            let name = w.word().to_owned();
            let kind = w.word();
            if kind.is_empty() || number(kind).is_some() {
                continue;
            }
            match self.item(&name, kind, &mut w) {
                Some(item) => self.design.items.push(item),
                None => self.skip("drawings"),
            }
        }
    }

    fn clusters(&mut self) {
        while let Some(line) = self.lines.next() {
            let words: Vec<&str> = line.split_whitespace().collect();
            if let [name, _, _, _, id, ..] = words.as_slice()
                && let Some(id) = number(id)
            {
                self.design.clusters.push(((*name).to_owned(), id as i64));
            }
        }
    }
}
