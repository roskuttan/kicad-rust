//! Names of pins for boards whose files have none, as those that scripts and other programs write.

use ecad_board::{Board, Footprint};
use ecad_schematic::{Design, PinKind, stacked_numbers};
use std::collections::HashMap;

/// By the place of the footprint in the board, then by the number of the pad.
#[derive(Clone, Debug, Default)]
pub struct Pins(HashMap<usize, HashMap<String, (String, PinKind)>>);

impl Pins {
    /// Whether a part has several pads, and nothing says what they are for.
    pub fn are_missing(board: &Board, footprint: &Footprint) -> bool {
        let mut numbers: Vec<&str> = footprint.pads.iter().map(|p| p.number.as_str()).collect();
        numbers.sort_unstable();
        numbers.dedup();
        let is_named = |p: &ecad_board::Pad| {
            let name = board.doc.find(p.node, "pinfunction").and_then(|n| board.doc.arg(n, 0));
            name.is_some_and(|a| !board.doc.text(a).is_empty())
                || board.doc.find(p.node, "pintype").is_some()
        };
        numbers.iter().filter(|n| !n.is_empty()).count() >= 2 && !footprint.pads.iter().any(is_named)
    }

    /// What the schematic says about the parts that the board says nothing about.
    pub fn of(board: &Board, design: &Design) -> Pins {
        let mut out = Pins::default();
        let missing: HashMap<&str, usize> = (board.footprints.iter().enumerate())
            .filter(|(_, f)| Pins::are_missing(board, f))
            .map(|(i, f)| (f.reference(), i))
            .collect();
        for part in &design.parts {
            let Some(&footprint) = missing.get(&*part.reference) else { continue };
            for p in design.pins(part) {
                for number in stacked_numbers(&p.pin.number) {
                    out.add(footprint, design.pad(part, &number), p.name.to_owned(), p.kind);
                }
            }
        }
        out
    }

    pub fn add(&mut self, footprint: usize, number: String, name: String, kind: PinKind) {
        // Symbols write a pin without a name like this.
        let name = if name == "~" { String::new() } else { name };
        self.0.entry(footprint).or_default().insert(number, (name, kind));
    }

    /// Whether anything is known about a part.
    pub fn has(&self, footprint: usize) -> bool {
        self.0.contains_key(&footprint)
    }

    pub(crate) fn get(&self, footprint: usize, number: &str) -> Option<&(String, PinKind)> {
        self.0.get(&footprint)?.get(number)
    }
}
