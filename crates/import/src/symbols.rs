//! The symbols of a design, each of them once.

use crate::schematic::{Pin, Power, Schematic, Symbol, SymbolThing, TextStyle};
use ecad_geom::pt;
use std::collections::HashMap;

/// All symbols of a design.
#[derive(Clone, Debug, Default)]
pub struct Symbols {
    pub all: Vec<Symbol>,
    by_name: HashMap<String, Vec<usize>>,
}

impl Symbols {
    /// The number of a symbol that looks like this one. Those with the same name that look
    /// different get names of their own.
    pub fn add(&mut self, mut symbol: Symbol) -> usize {
        let same = self.by_name.entry(symbol.name.to_lowercase()).or_default();
        let alike = |other: &Symbol| {
            (&other.items, other.units, &other.styles, other.power)
                == (&symbol.items, symbol.units, &symbol.styles, symbol.power)
                && (other.names_hidden, other.numbers_hidden, &other.unit_names)
                    == (symbol.names_hidden, symbol.numbers_hidden, &symbol.unit_names)
        };
        if let Some(i) = same.iter().find(|i| alike(&self.all[**i])) {
            return *i;
        }
        let index = self.all.len();
        same.push(index);
        if same.len() > 1 {
            symbol.name = format!("{}_v{}", symbol.name, same.len());
        }
        self.all.push(symbol);
        index
    }
}

impl Pin {
    /// Whether the numbers of all pads fit along the pin. KiCad writes those that do not below
    /// each other, over the pins next to it.
    pub fn has_room_for(&self, number: &str) -> bool {
        let size = self.number_size;
        ecad_text::advance(number, pt(size, size)) + size / 4 <= self.length.max(1_270_000)
    }
}

impl Symbol {
    /// Hides the names of all pins, or their numbers, with one switch if no pin shows its own.
    /// That is easier to work with than one switch for each pin.
    pub fn hide_together(&mut self) {
        let pins = self.items.iter_mut().filter_map(|i| match &mut i.thing {
            SymbolThing::Pin(p) => Some(p),
            _ => None,
        });
        let mut pins: Vec<_> = pins.collect();
        let usual = TextStyle::default().size.x;
        if !pins.is_empty() && pins.iter().all(|p| p.name_size == 0) {
            self.names_hidden = true;
            pins.iter_mut().for_each(|p| p.name_size = usual);
        }
        if !pins.is_empty() && pins.iter().all(|p| p.number_size == 0) {
            self.numbers_hidden = true;
            pins.iter_mut().for_each(|p| p.number_size = usual);
        }
    }
}

impl Schematic {
    /// KiCad gives each power symbol a number.
    pub fn number_power(&mut self) {
        let mut n = 0;
        for page in &mut self.pages {
            for p in &mut page.parts {
                if self.symbols[p.symbol].power != Power::No {
                    n += 1;
                    p.set("Reference", format!("#PWR{n:03}"));
                }
            }
        }
    }
}
