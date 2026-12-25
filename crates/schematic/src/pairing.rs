//! Whether a symbol and a footprint go together.

use crate::natural_order;
use crate::stacked_numbers;
use ecad_sexpr::{Doc, NodeId};
use std::collections::BTreeSet;

/// What does not match between the pins of a symbol and the pads of a footprint.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Pairing {
    /// How many pins have a pad.
    pub joined: usize,
    /// Numbers of pins that no pad has. They would be left without a connection on the board.
    pub pins: Vec<String>,
    /// Numbers of pads that no pin has.
    pub pads: Vec<String>,
}

impl Pairing {
    /// For a symbol library with one symbol, and the file of a footprint.
    pub fn new(symbol: &Doc, footprint: &Doc) -> Pairing {
        let mut pins = BTreeSet::new();
        for s in symbol.find_all(symbol.root(), "symbol") {
            for unit in symbol.find_all(s, "symbol") {
                // Only of the normal drawing: `NAME_1_2` is another one of the same unit.
                let name = symbol.arg(unit, 0).map(|n| symbol.text(n).into_owned());
                let style = name.as_deref().and_then(|n| n.rsplit('_').next());
                if style.is_some_and(|s| s.parse::<u32>().is_ok_and(|s| s > 1)) {
                    continue;
                }
                for pin in symbol.find_all(unit, "pin") {
                    if symbol.arg(pin, 0).is_some_and(|k| symbol.raw(k) == "no_connect") {
                        continue;
                    }
                    let number = symbol.find(pin, "number").and_then(|n| symbol.arg(n, 0));
                    let number = number.map(|n| symbol.text(n).into_owned()).unwrap_or_default();
                    pins.extend(stacked_numbers(&number));
                }
            }
        }
        let number = |p: NodeId| Some(footprint.text(footprint.arg(p, 0)?).into_owned());
        let pads: BTreeSet<String> = footprint
            .find_all(footprint.root(), "pad")
            .filter_map(number)
            .filter(|n| !n.is_empty())
            .collect();
        let only = |a: &BTreeSet<String>, b: &BTreeSet<String>| {
            let mut out: Vec<String> = a.difference(b).cloned().collect();
            out.sort_by(|a, b| natural_order(a, b));
            out
        };
        Pairing {
            joined: pins.intersection(&pads).count(),
            pins: only(&pins, &pads),
            pads: only(&pads, &pins),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_without_a_pad_are_found() {
        let pin = |kind: &str, number: &str| {
            format!("(pin {kind} line (at 0 0 0) (length 1) (name \"\") (number \"{number}\"))")
        };
        let symbol = format!(
            "(kicad_symbol_lib (symbol \"A\" (symbol \"A_0_1\" {}) (symbol \"A_1_1\" {}{}{}) \
             (symbol \"A_1_2\" {})))",
            pin("power_in", "9"),
            pin("input", "[1-3]"),
            pin("output", "10"),
            pin("no_connect", "4"),
            pin("input", "77"),
        );
        let pads = ["1", "2", "3", "3", "4", ""].map(|n| format!("(pad \"{n}\" smd rect)"));
        let footprint = format!("(footprint \"B\" {})", pads.concat());
        let read = |text: String| Doc::parse(text).unwrap();
        let fit = Pairing::new(&read(symbol), &read(footprint));
        assert_eq!(fit.joined, 3);
        assert_eq!(fit.pins, ["9", "10"]);
        assert_eq!(fit.pads, ["4"]);
    }
}
