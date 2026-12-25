//! The symbols there are to choose from: those of the libraries, and those the design has.

use crate::document::{Document, Target, only};
use ecad_geom::{Pt, Rect, pt};
use ecad_library::{Libraries, Library, Symbol, SymbolInfo, SymbolLibrary};
use ecad_render::Paint;
use ecad_scene::{Scene, Source};
use ecad_schematic::{Design, Page, Power, unescape};
use ecad_sexpr::{Doc, NodeId};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Results that are listed.
const MOST: usize = 80;
/// Units that are pictured.
const PICTURED: u32 = 12;

/// Offered before anything is typed.
const COMMON: [&str; 16] = [
    "Device:R",
    "Device:C",
    "Device:C_Polarized",
    "Device:L",
    "Device:D",
    "Device:LED",
    "Device:Q_NPN_BCE",
    "Device:Q_PNP_BCE",
    "Device:Q_NMOS_GSD",
    "Device:Q_PMOS_GSD",
    "Device:Crystal",
    "Switch:SW_Push",
    "Connector_Generic:Conn_01x02",
    "Connector_Generic:Conn_01x03",
    "Connector_Generic:Conn_01x04",
    "Connector_Generic:Conn_01x06",
];
const COMMON_POWER: [&str; 9] = [
    "power:GND",
    "power:+3V3",
    "power:+5V",
    "power:+12V",
    "power:VCC",
    "power:VDD",
    "power:GNDA",
    "power:+BATT",
    "power:PWR_FLAG",
];

/// An empty page.
pub(crate) const BLANK: &str = r#"(kicad_sch
	(version 20231120)
	(generator "ecad")
	(generator_version "8.0")
	(uuid "UUID")
	(paper "A4")
	(lib_symbols)
	(sheet_instances
		(path "/"
			(page "1")
		)
	)
)"#;

/// All symbols of the libraries. Reading them takes a moment, so this is kept.
#[derive(Default)]
pub(crate) struct Shelf {
    libraries: Vec<Library>,
    pub symbols: Vec<Known>,
    /// Libraries that could not be read, and why.
    pub failed: Vec<String>,
    /// The library that a symbol was taken from last.
    open: Mutex<Option<(usize, Arc<SymbolLibrary>)>>,
}

#[derive(Clone, Debug)]
enum Origin {
    /// The library, and the name of the symbol as the library has it.
    Library(usize, String),
    /// A page of the design, and the symbol there.
    Page(usize, NodeId),
}

/// A symbol that can be chosen.
#[derive(Clone, Debug)]
pub(crate) struct Known {
    origin: Origin,
    /// `Library:Name`, as files write it.
    pub id: String,
    pub info: SymbolInfo,
    /// How many times the design has it.
    pub used: usize,
    /// What a search looks at, in lower case.
    name: String,
    library: String,
    keywords: String,
    description: String,
}

/// Something found, with the value that was asked for.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Hit {
    pub at: Place,
    pub value: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Place {
    /// Among those that the design has.
    Used(usize),
    Shelf(usize),
}

/// A symbol taken out, with what is needed to show and to place it.
pub(crate) struct Sample {
    pub symbol: Symbol,
    pub info: SymbolInfo,
    pub scene: Scene,
    pub paints: Vec<Paint>,
    pub bounds: Rect,
    /// For each unit, where its pins are from its origin.
    pub pins: Vec<Vec<Pt>>,
}

impl Known {
    fn new(origin: Origin, id: String, info: SymbolInfo, used: usize) -> Known {
        let library = id.split_once(':').map_or("", |(l, _)| l).to_lowercase();
        Known {
            origin,
            used,
            name: info.name.to_lowercase(),
            library,
            keywords: format!("{} {}", info.keywords, info.footprint).to_lowercase(),
            description: info.description.to_lowercase(),
            id,
            info,
        }
    }

    /// How well it fits all words, or `None` if one of them does not.
    fn score(&self, words: &[String]) -> Option<i32> {
        let mut sum = 0;
        for w in words {
            sum += self.fits(w)?;
        }
        Some(sum + self.weight())
    }

    /// What people mean most of the time comes first.
    fn weight(&self) -> i32 {
        let usual = match self.library.as_str() {
            "device" => 260,
            "power" | "connector_generic" | "switch" => 60,
            _ => 0,
        };
        let used = if self.used > 0 { 300 } else { 0 };
        usual + used - (self.name.len() as i32).min(60)
    }

    fn fits(&self, w: &str) -> Option<i32> {
        let in_name = self.name.match_indices(w).map(|(at, _)| {
            let before = self.name[..at].chars().next_back();
            match (at, self.name.len() - w.len()) {
                (0, 0) => 1000,
                (0, _) => 700,
                _ if before.is_none_or(|c| !c.is_alphanumeric()) => 480,
                _ => 330,
            }
        });
        let in_name = in_name.max();
        if in_name.is_some_and(|s| s > 480) {
            return in_name;
        }
        let word = |text: &str, whole: i32, start: i32| {
            let words = text.split(|c: char| !c.is_alphanumeric() && c != '.' && c != '+');
            words.filter(|t| t.starts_with(w)).map(|t| if t == w { whole } else { start }).max()
        };
        in_name
            .max(word(&self.keywords, 460, 240))
            .max(word(&self.library, 200, 160))
            .max(word(&self.description, 220, 140))
            .max(self.description.contains(w).then_some(40))
    }
}

/// `4k7`, `100nF` or `10uH`: which kind of part has such a value.
fn kind_of_value(word: &str) -> Option<&'static str> {
    let number = word.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    if number == 0 || word.starts_with('.') {
        return None;
    }
    let rest = &word[number..];
    let unit = rest.trim_end_matches(|c: char| c.is_ascii_digit());
    let after = rest.len() - unit.len();
    // `4k7` has one or two digits behind its letter. More is the name of a part, as `2n3904`.
    let bare = matches!(unit, "k" | "K" | "M" | "R" | "r" | "Ω" | "p" | "n" | "u" | "µ" | "m");
    if after > 2 || (after > 0 && !bare) {
        return None;
    }
    match unit {
        "k" | "K" | "M" | "R" | "r" | "Ω" | "kΩ" | "MΩ" | "ohm" | "Ohm" | "kohm" | "kOhm" => {
            Some("R")
        }
        "p" | "n" | "u" | "µ" => Some("C"),
        _ => match unit.trim_start_matches(['p', 'n', 'u', 'µ', 'm']) {
            "F" | "f" if unit.chars().count() == 2 => Some("C"),
            "H" | "h" if unit.chars().count() == 2 => Some("L"),
            "Hz" | "kHz" | "MHz" | "hz" | "khz" | "mhz" if after == 0 => Some("Y"),
            _ => None,
        },
    }
}

impl Shelf {
    /// Reads all libraries that a project in this folder can use.
    pub fn read(folder: &Path) -> Shelf {
        let all = Libraries::for_project(folder);
        let libraries: Vec<Library> =
            all.symbols.into_iter().filter(|l| !l.disabled && !l.hidden).collect();
        let read = |(i, l): (usize, &Library)| -> Result<Vec<Known>, String> {
            let library = l.read_symbols().map_err(|e| e.to_string())?;
            let known = |name: &str| {
                let info = library.info(name).ok()?;
                let origin = Origin::Library(i, name.to_owned());
                Some(Known::new(origin, format!("{}:{name}", l.name), info, 0))
            };
            Ok(library.names().filter_map(known).collect())
        };
        let read: Vec<_> = libraries.par_iter().enumerate().map(read).collect();
        let mut shelf = Shelf { libraries, failed: all.warnings, ..Shelf::default() };
        for outcome in read {
            match outcome {
                Ok(symbols) => shelf.symbols.extend(symbols),
                Err(e) => shelf.failed.push(e),
            }
        }
        shelf
    }

    /// Takes a symbol out.
    pub fn symbol(&self, known: &Known, design: Option<&Design>) -> Result<Symbol, String> {
        match &known.origin {
            Origin::Library(i, name) => {
                let open = self.open.lock().ok().and_then(|o| o.clone());
                let library = match open.filter(|(at, _)| at == i) {
                    Some((_, library)) => library,
                    None => {
                        let read = self.libraries[*i].read_symbols().map_err(|e| e.to_string())?;
                        let read = Arc::new(read);
                        if let Ok(mut open) = self.open.lock() {
                            *open = Some((*i, read.clone()));
                        }
                        read
                    }
                };
                library.symbol(name).map_err(|e| e.to_string())
            }
            Origin::Page(page, node) => {
                let gone = || "it is no longer on its page".to_owned();
                let (path, page) = design.and_then(|d| d.pages.get(*page)).ok_or_else(gone)?;
                if !page.library.iter().any(|l| l.node == *node) {
                    return Err(gone());
                }
                let head = format!("(kicad_symbol_lib (version {}))", page.version);
                let mut doc = Doc::parse(head).map_err(|e| e.to_string())?;
                let copy = doc.import(&page.doc, *node);
                doc.append(doc.root(), copy);
                Ok(Symbol { id: known.id.clone(), path: path.clone(), doc })
            }
        }
    }

    /// What fits, the best first. `used` are the symbols that the design has.
    pub fn find(&self, used: &[Known], query: &str, power: bool) -> Vec<Hit> {
        let right = |k: &Known| !power || k.info.is_power;
        let words: Vec<&str> = query.split_whitespace().collect();
        let known: HashMap<&str, usize> =
            used.iter().enumerate().map(|(i, k)| (k.id.as_str(), i)).collect();
        let place = |i: usize| match known.get(self.symbols[i].id.as_str()) {
            Some(&u) => Place::Used(u),
            None => Place::Shelf(i),
        };
        if words.is_empty() {
            let hit = |at| Hit { at, value: None };
            let mut hits: Vec<Hit> = Vec::new();
            hits.extend((0..used.len()).filter(|&i| right(&used[i])).map(|i| hit(Place::Used(i))));
            let common = if power { &COMMON_POWER[..] } else { &COMMON };
            for id in common.iter().filter(|id| !known.contains_key(**id)) {
                let found = self.symbols.iter().position(|k| k.id == **id);
                hits.extend(found.map(|i| hit(Place::Shelf(i))));
            }
            return hits;
        }
        let lower: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let value = words.iter().position(|w| kind_of_value(w).is_some()).filter(|_| !power);
        let kind = value.and_then(|i| kind_of_value(words[i]));
        let others: Vec<String> = lower
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != value)
            .map(|(_, w)| w.clone())
            .collect();
        let judge = |k: &Known| -> Option<(i32, bool)> {
            if !right(k) {
                return None;
            }
            let plain = k.score(&lower).map(|s| (s, false));
            let of_kind = kind.filter(|kind| k.info.reference == *kind && k.info.pins == 2);
            let valued = of_kind.and_then(|kind| {
                // Without more words, the plainest part of the kind.
                let plainest = k.info.name == kind || (kind == "Y" && k.info.name == "Crystal");
                let bonus = if plainest { 600 } else { 100 };
                Some((k.score(&others)? + bonus, true))
            });
            valued.max(plain)
        };
        let mut all: Vec<(i32, bool, Place)> = Vec::new();
        for (i, k) in used.iter().enumerate() {
            all.extend(judge(k).map(|(s, v)| (s, v, Place::Used(i))));
        }
        let found: Vec<_> = self
            .symbols
            .par_iter()
            .enumerate()
            .filter_map(|(i, k)| judge(k).map(|(s, v)| (s, v, place(i))))
            .filter(|(_, _, at)| matches!(at, Place::Shelf(_)))
            .collect();
        all.extend(found);
        let name = |at: &Place| &self.known(used, *at).name;
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| name(&a.2).cmp(name(&b.2))));
        all.truncate(MOST);
        let value = value.map(|i| words[i].to_owned());
        let hit = |(_, valued, at)| Hit { at, value: value.clone().filter(|_| valued) };
        all.into_iter().map(hit).collect()
    }

    pub fn known<'a>(&'a self, used: &'a [Known], at: Place) -> &'a Known {
        match at {
            Place::Used(i) => &used[i],
            Place::Shelf(i) => &self.symbols[i],
        }
    }
}

/// The symbols that a design has, those it has most of first.
pub(crate) fn used(design: &Design) -> Vec<Known> {
    let mut count: HashMap<&str, (usize, usize, NodeId)> = HashMap::new();
    for part in &design.parts {
        let page = design.sheets[part.sheet].page;
        let symbol = design.symbol(part);
        let Some(lib) = symbol.lib else { continue };
        let node = design.pages[page].1.library[lib].node;
        count.entry(&symbol.lib_id).or_insert((0, page, node)).0 += 1;
    }
    let mut all: Vec<Known> = count
        .into_iter()
        .filter_map(|(id, (used, page, node))| {
            let p = &design.pages[page].1;
            let l = p.library.iter().find(|l| l.node == node)?;
            let name = id.split_once(':').map_or(id, |(_, name)| name);
            let info = SymbolInfo {
                name: unescape(name),
                description: l.description.clone(),
                keywords: l.keywords.clone(),
                reference: l.reference.clone(),
                footprint: String::new(),
                datasheet: String::new(),
                footprint_filters: l.filters.clone(),
                is_power: l.power != Power::No,
                units: l.units.max(1),
                pins: l.pins.iter().filter(|p| p.body < 2).count(),
                based_on: None,
            };
            Some(Known::new(Origin::Page(page, node), id.to_owned(), info, used))
        })
        .collect();
    all.sort_by(|a, b| b.used.cmp(&a.used).then_with(|| a.name.cmp(&b.name)));
    all
}

impl Sample {
    /// Puts all units of a symbol next to each other on a page of their own.
    pub fn new(symbol: Symbol, info: SymbolInfo) -> Result<Sample, String> {
        let page = Page::parse(BLANK).map_err(|e| e.to_string())?;
        let mut design = Design::new("sample.kicad_sch".as_ref(), page);
        let shown = info.units.clamp(1, PICTURED);
        let nodes = design.edit(0, "", |e| {
            (1..=shown)
                .map(|unit| e.add_symbol(&symbol.doc, &symbol.id, pt(0, 0), unit))
                .collect::<Result<Vec<_>, _>>()
        });
        let nodes = nodes.map_err(|e| e.to_string())?;
        let points = design.pages[0].1.connection_points();
        let mut pins: Vec<Vec<Pt>> =
            nodes.iter().map(|n| points.get(n).cloned().unwrap_or_default()).collect();
        pins.resize(info.units.max(1) as usize, Vec::new());
        let mut doc = Document::schematic("sample.kicad_sch".into(), design);
        // In rows of a width that makes the whole about square.
        let boxes: Vec<Rect> = (0..shown).map(|i| doc.bounds_of(&[Target::Part(i)])).collect();
        let row = (shown as f64).sqrt().ceil() as usize;
        let gap = 5_080_000;
        let (mut y, mut moves) = (0, Vec::new());
        for line in boxes.chunks(row) {
            let mut x = 0;
            for b in line {
                moves.push(pt(x - b.min.x, y - b.min.y));
                x += b.max.x - b.min.x + gap;
            }
            y += line.iter().map(|b| b.max.y - b.min.y).max().unwrap_or(0) + gap;
        }
        let moved = doc.change_page("", |e| {
            for (node, by) in nodes.iter().zip(moves) {
                e.translate(&[*node], by)?;
            }
            Ok(None)
        });
        moved.map_err(|e| e.to_string())?;
        let all: Vec<Target> = (0..shown).map(Target::Part).collect();
        let bounds = doc.bounds_of(&all);
        let is_symbol = |s: Source| matches!(s, Source::Node(_) | Source::Pin { .. });
        let items = (0u32..).zip(&doc.scene.items).filter(|(_, i)| is_symbol(i.source));
        let items: Vec<u32> = items.map(|(i, _)| i).collect();
        let scene = only(&doc.scene, &items);
        let paints = doc.paints(false);
        Ok(Sample { symbol, info, scene, paints, bounds, pins })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_tell_what_they_are_of() {
        for (word, kind) in [
            ("10k", Some("R")),
            ("4k7", Some("R")),
            ("0R", Some("R")),
            ("4.7kΩ", Some("R")),
            ("100nF", Some("C")),
            ("4u7", Some("C")),
            ("22p", Some("C")),
            ("10uH", Some("L")),
            ("8MHz", Some("Y")),
            ("2n3904", None),
            ("1n4148", None),
            ("100", None),
            ("74hc00", None),
            ("lm358", None),
            ("k", None),
        ] {
            assert_eq!(kind_of_value(word), kind, "{word}");
        }
    }
}
