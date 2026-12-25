//! Names of pins for boards whose files have none: from the schematic, and for the rest from the
//! symbol in the built-in library that is called like the part.

use ecad_board::{Board, Footprint};
use ecad_library::pack::built_in;
use ecad_library::{Libraries, Places};
use ecad_roles::Pins;
use ecad_schematic::{Design, PinKind, read_lib_symbol, stacked_numbers};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// The number, name and kind of each pin of a symbol.
type Symbol = Vec<(String, String, PinKind)>;

/// All that can be found out about pins that the board says nothing about.
pub fn pins(board: &Board, design: Option<&Design>) -> Pins {
    let mut out = design.map_or_else(Pins::default, |d| Pins::of(board, d));
    let mut known: HashMap<String, Option<Symbol>> = HashMap::new();
    for (i, f) in board.footprints.iter().enumerate() {
        if out.has(i) || !Pins::are_missing(board, f) || f.pads.len() < 3 {
            continue;
        }
        let numbers: HashSet<&str> =
            f.pads.iter().map(|p| p.number.as_str()).filter(|n| !n.is_empty()).collect();
        let key = format!("{} {}", f.value(), numbers.len());
        let found = known.entry(key).or_insert_with(|| look_up(f, &numbers));
        for (number, name, kind) in found.iter().flatten() {
            out.add(i, number.clone(), name.clone(), *kind);
        }
    }
    out
}

/// The symbols of the program by their names in capitals, without the `x` that stands for any
/// letter at their end.
fn names() -> &'static HashMap<String, Vec<(&'static str, &'static str)>> {
    static NAMES: OnceLock<HashMap<String, Vec<(&'static str, &'static str)>>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut out: HashMap<String, Vec<(&str, &str)>> = HashMap::new();
        for library in &built_in().symbols {
            for part in &library.parts {
                let name = part.name.trim_end_matches('x').to_uppercase();
                out.entry(name).or_default().push((&library.name, &part.name));
            }
        }
        out
    })
}

/// Whether a word is what a name stands for in which each `x` can be any letter or digit, as in
/// `TPS7A20xxxDQN`.
fn stands_for(name: &str, word: &str) -> bool {
    name.len() == word.len()
        && name.bytes().zip(word.bytes()).all(|(n, w)| match n {
            b'x' => w.is_ascii_alphanumeric(),
            _ => n.eq_ignore_ascii_case(&w),
        })
}

/// The symbols of the program with an `x` for any letter inside of their names.
fn patterns() -> &'static [(&'static str, &'static str)] {
    static PATTERNS: OnceLock<Vec<(&'static str, &'static str)>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let mut out = Vec::new();
        for library in &built_in().symbols {
            let is_one = |name: &&str| {
                let fixed = name.bytes().take_while(|&b| b != b'x').count();
                fixed >= 5 && name.trim_end_matches('x').contains('x')
            };
            let names = library.parts.iter().map(|part| &*part.name).filter(is_one);
            out.extend(names.map(|name| (&*library.name, name)));
        }
        out
    })
}

/// The pins of the symbol with the longest name that a word of the part's value starts with. Its
/// pins have to have the numbers that the footprint has.
fn look_up(f: &Footprint, numbers: &HashSet<&str>) -> Option<Symbol> {
    let libraries = || {
        static ALL: OnceLock<Libraries> = OnceLock::new();
        ALL.get_or_init(|| Libraries::with(&Places { built_in: true, ..Places::default() }))
    };
    let value = f.value().to_uppercase();
    for word in value.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',')) {
        // Short beginnings mean anything.
        let least = 5.max(word.len() * 6 / 10);
        for end in (least..=word.len()).rev().filter(|&n| word.is_char_boundary(n)) {
            let like = patterns().iter().filter(|p| stands_for(p.1, &word[..end]));
            for (library, name) in names().get(&word[..end]).into_iter().flatten().chain(like) {
                let Ok(symbol) = libraries().symbol(&format!("{library}:{name}")) else { continue };
                let Some((symbol, _)) = read_lib_symbol(&symbol.doc) else { continue };
                let pins: Symbol = symbol
                    .pins
                    .iter()
                    .flat_map(|p| {
                        let own = |number| (number, p.name.clone(), p.kind);
                        stacked_numbers(&p.number).into_iter().map(own)
                    })
                    .collect();
                let fits = numbers.iter().filter(|n| pins.iter().any(|p| p.0 == **n)).count();
                // A pad below can have a number of its own that the symbol lacks.
                let own: HashSet<&str> = pins.iter().map(|p| &*p.0).collect();
                if fits + 1 >= numbers.len().max(own.len()) && fits >= 2 {
                    return Some(pins);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins_of(value: &str, count: usize) -> Option<Vec<String>> {
        let pads: String = (1..=count)
            .map(|n| format!("(pad \"{n}\" smd rect (at {n} 0) (size 0.5 0.5) (layers \"F.Cu\"))"))
            .collect();
        let text = format!(
            r#"(kicad_pcb (version 20260206) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
            (footprint "A" (layer "F.Cu") (at 0 0) (property "Value" "{value}" (at 0 0) (layer "F.Fab")) {pads}))"#
        );
        let board = Board::parse(text).unwrap();
        let f = &board.footprints[0];
        let numbers: HashSet<&str> = f.pads.iter().map(|p| p.number.as_str()).collect();
        let mut pins = look_up(f, &numbers)?;
        pins.sort_by(|a, b| a.0.cmp(&b.0));
        Some(pins.into_iter().map(|p| p.1).collect())
    }

    #[test]
    fn finds_symbols_by_order_numbers() {
        assert_eq!(pins_of("AO3401A", 3).unwrap(), ["G", "S", "D"]);
        assert_eq!(pins_of("AP2112K-1.8TRG1", 5).unwrap(), ["VIN", "GND", "EN", "NC", "VOUT"]);
        assert!(pins_of("AP63203WU-7", 6).unwrap().contains(&"SW".to_owned()));
        assert!(pins_of("STM32G431CBU6", 49).unwrap().contains(&"VDDA".to_owned()));
        let regulator = ["OUT", "GND", "EN", "IN", "Pad"];
        assert_eq!(pins_of("TPS7A2030PDQNR", 5).unwrap(), regulator);
        assert_eq!(pins_of("LM358", 3), None);
        assert_eq!(pins_of("USB_C", 12), None);
    }
}
