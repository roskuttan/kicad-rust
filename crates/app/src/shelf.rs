//! The symbols and footprints there are to choose from: those of the libraries, and those the
//! design has.

use crate::document::{Document, Target, only};
use crate::update::BLANK as BLANK_BOARD;
use ecad_board::Board;
use ecad_geom::{Pt, Rect, pt};
use ecad_library::{Libraries, Library, Symbol, SymbolInfo, SymbolLibrary};
use ecad_render::Paint;
use ecad_scene::{Scene, Source};
use ecad_schematic::{Design, Page, Power, unescape};
use ecad_sexpr::{Doc, NodeId};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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

/// All symbols of the libraries, or all footprints. Reading them takes a moment, so this is kept.
#[derive(Default)]
pub(crate) struct Shelf {
    libraries: Vec<Library>,
    pub all: Vec<Known>,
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
    /// A footprint in this file.
    File(PathBuf),
    /// Something that no library has.
    Nowhere,
}

/// A symbol or footprint that can be chosen.
#[derive(Clone, Debug)]
pub(crate) struct Known {
    origin: Origin,
    /// `Library:Name`, as files write it.
    pub id: String,
    pub info: SymbolInfo,
    /// How many times the design has it.
    pub used: usize,
    /// What a search looks at, in lower case.
    /// What people mean most of the time comes first.
    usual: i32,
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

/// A symbol or footprint taken out, with what is needed to show and to place it.
pub(crate) struct Sample {
    /// `None` for a footprint.
    pub symbol: Option<Symbol>,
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
        let has = |sizes: &str| info.name.contains(sizes);
        let usual = match library.as_str() {
            "device" => 260,
            "power" | "connector_generic" | "switch" => 60,
            // The sizes that are soldered most.
            _ if has("_0603_") => 60,
            _ if has("_0805_") => 55,
            _ if has("_0402_") => 50,
            _ if has("_1206_") => 45,
            _ => 0,
        };
        Known {
            origin,
            used,
            usual,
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

    fn weight(&self) -> i32 {
        let used = if self.used > 0 { 300 } else { 0 };
        self.usual + used - (self.name.len() as i32).min(60)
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
                Ok(symbols) => shelf.all.extend(symbols),
                Err(e) => shelf.failed.push(e),
            }
        }
        shelf
    }

    /// Reads what there is to know about all footprints that a project in this folder can use.
    pub fn read_footprints(folder: &Path) -> Shelf {
        let all = Libraries::for_project(folder);
        let libraries: Vec<Library> =
            all.footprints.into_iter().filter(|l| !l.disabled && !l.hidden).collect();
        let list = |l: &Library| match l.footprint_names() {
            Ok(names) => Ok((l.name.clone(), l.path.clone().unwrap_or_default(), names)),
            Err(e) => Err(e.to_string()),
        };
        let mut shelf = Shelf { failed: all.warnings, ..Shelf::default() };
        let mut files = Vec::new();
        for outcome in libraries.par_iter().map(list).collect::<Vec<_>>() {
            match outcome {
                Ok((library, folder, names)) => files.extend(names.into_iter().map(|name| {
                    let path = folder.join(format!("{name}.kicad_mod"));
                    (format!("{library}:{name}"), name, path)
                })),
                Err(e) => shelf.failed.push(e),
            }
        }
        let known = |(id, name, path): (String, String, PathBuf)| {
            let mut info = std::fs::read_to_string(&path).map(|t| skim(&t)).unwrap_or_default();
            info.name = name;
            Known::new(Origin::File(path), id, info, 0)
        };
        shelf.all = files.into_par_iter().map(known).collect();
        shelf
    }

    /// Footprints by their names, with how often the design has them.
    pub fn named(&self, counts: &[(String, usize)]) -> Vec<Known> {
        let known: HashMap<&str, &Known> = self.all.iter().map(|k| (k.id.as_str(), k)).collect();
        let named = |(id, used): &(String, usize)| match known.get(id.as_str()) {
            Some(known) => Known { used: *used, ..(*known).clone() },
            None => {
                let name = id.split_once(':').map_or(id.as_str(), |(_, n)| n).to_owned();
                let info = SymbolInfo { name, ..SymbolInfo::default() };
                Known::new(Origin::Nowhere, id.clone(), info, *used)
            }
        };
        counts.iter().map(named).collect()
    }

    /// Takes something out and pictures it.
    pub fn sample(&self, known: &Known) -> Result<Sample, String> {
        match &known.origin {
            Origin::File(path) => Sample::footprint(path, known),
            _ => Sample::symbol(self.symbol(known, None)?, known.info.clone()),
        }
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
            Origin::File(_) | Origin::Nowhere => Err("no library has it".to_owned()),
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

    /// The footprints that fit a part and what was typed, the best first.
    pub fn find_footprints(&self, used: &[Known], query: &str, fit: &Fit) -> Vec<Hit> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let known: HashMap<&str, usize> =
            used.iter().enumerate().map(|(i, k)| (k.id.as_str(), i)).collect();
        let judge = |k: &Known| -> Option<i32> {
            let bonus = fit.bonus(k);
            // Without words, only what is made for the part.
            let shown = !words.is_empty() || bonus >= FITS || k.used > 0;
            Some(k.score(&words).filter(|_| shown)? + bonus)
        };
        let own = used.iter().enumerate();
        let mut all: Vec<(i32, Place)> =
            own.filter_map(|(i, k)| Some((judge(k)?, Place::Used(i)))).collect();
        let new = |(i, k): (usize, &Known)| {
            let score = judge(k).filter(|_| !known.contains_key(k.id.as_str()))?;
            Some((score, Place::Shelf(i)))
        };
        let found: Vec<_> = self.all.par_iter().enumerate().filter_map(new).collect();
        all.extend(found);
        let name = |at: &Place| &self.known(used, *at).name;
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| name(&a.1).cmp(name(&b.1))));
        all.truncate(MOST);
        all.into_iter().map(|(_, at)| Hit { at, value: None }).collect()
    }

    /// What fits, the best first. `used` are the symbols that the design has.
    pub fn find(&self, used: &[Known], query: &str, power: bool) -> Vec<Hit> {
        let right = |k: &Known| !power || k.info.is_power;
        let words: Vec<&str> = query.split_whitespace().collect();
        let known: HashMap<&str, usize> =
            used.iter().enumerate().map(|(i, k)| (k.id.as_str(), i)).collect();
        let place = |i: usize| match known.get(self.all[i].id.as_str()) {
            Some(&u) => Place::Used(u),
            None => Place::Shelf(i),
        };
        if words.is_empty() {
            let hit = |at| Hit { at, value: None };
            let mut hits: Vec<Hit> = Vec::new();
            hits.extend((0..used.len()).filter(|&i| right(&used[i])).map(|i| hit(Place::Used(i))));
            let common = if power { &COMMON_POWER[..] } else { &COMMON };
            for id in common.iter().filter(|id| !known.contains_key(**id)) {
                let found = self.all.iter().position(|k| k.id == **id);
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
            .all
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
            Place::Shelf(i) => &self.all[i],
        }
    }
}

/// What a footprint is wanted for.
#[derive(Default)]
pub(crate) struct Fit {
    /// Names with `*` and `?`, as the symbol gives them.
    filters: Vec<String>,
    pins: usize,
    /// What parts with the same symbol have.
    alike: HashSet<String>,
}

/// From here on a footprint is made for a part.
const FITS: i32 = 200;

impl Fit {
    /// For all of these symbols on a page.
    pub fn new(design: &Design, page: usize, symbols: &[NodeId]) -> Fit {
        let p = &design.pages[page].1;
        let mut fit = Fit::default();
        for s in p.symbols.iter().filter(|s| symbols.contains(&s.node)) {
            if let Some(lib) = p.lib(s) {
                fit.filters = lib.filters.iter().map(|f| f.to_lowercase()).collect();
                fit.pins = lib.pins.iter().map(|p| &p.number).collect::<HashSet<_>>().len();
            }
            fit.alike.extend(footprints(design, Some(&s.lib_id)).into_iter().map(|(id, _)| id));
        }
        fit
    }

    fn bonus(&self, k: &Known) -> i32 {
        let named = |f: &String| match f.contains(':') {
            true => matches(f, &k.id.to_lowercase()),
            false => matches(f, &k.name),
        };
        let mut bonus = 0;
        if self.filters.iter().any(named) {
            bonus += 400;
        }
        if self.pins > 0 && k.info.pins == self.pins {
            bonus += if self.filters.is_empty() { FITS } else { 100 };
        }
        if self.alike.contains(&k.id) {
            bonus += 500;
        }
        bonus
    }
}

/// Whether a name fits a pattern with `*` and `?`.
fn matches(pattern: &str, name: &str) -> bool {
    let mut p = pattern.chars();
    match p.next() {
        None => name.is_empty(),
        Some('*') => {
            let rest = p.as_str();
            let ends = name.char_indices().map(|(i, _)| i).chain([name.len()]);
            rest.is_empty() || ends.into_iter().any(|i| matches(rest, &name[i..]))
        }
        Some(c) => {
            let mut n = name.chars();
            n.next().is_some_and(|d| c == '?' || c == d) && matches(p.as_str(), n.as_str())
        }
    }
}

/// Finds the description, the keywords and the pads in the text of a footprint's file. This is
/// many times faster than to read all of it properly.
fn skim(text: &str) -> SymbolInfo {
    let after = |head: &str| -> String {
        let Some(at) = text.find(head) else { return String::new() };
        let rest = &text[at + head.len()..];
        let mut out = String::new();
        let mut letters = rest.chars();
        while let Some(c) = letters.next() {
            match c {
                '"' => break,
                '\\' => out.extend(letters.next()),
                c => out.push(c),
            }
        }
        out
    };
    let pads: HashSet<&str> = text
        .match_indices("(pad ")
        .filter_map(|(at, head)| text[at + head.len()..].split_whitespace().next())
        .filter(|n| *n != "\"\"")
        .collect();
    SymbolInfo {
        description: after("(descr \""),
        keywords: after("(tags \""),
        pins: pads.len(),
        units: 1,
        ..SymbolInfo::default()
    }
}

/// The footprints that parts have, those that are used most first. All of them, or only those
/// of parts with this symbol.
pub(crate) fn footprints(design: &Design, of: Option<&str>) -> Vec<(String, usize)> {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for part in &design.parts {
        let symbol = design.symbol(part);
        let footprint = symbol.field("Footprint").unwrap_or("").trim();
        if of.is_none_or(|id| symbol.lib_id == id) && footprint.contains(':') {
            *count.entry(footprint).or_default() += 1;
        }
    }
    let mut all: Vec<_> = count.into_iter().map(|(id, n)| (id.to_owned(), n)).collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    all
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
                footprint: footprints(design, Some(id))
                    .into_iter()
                    .next()
                    .map_or(String::new(), |f| f.0),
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
    fn footprint(path: &Path, known: &Known) -> Result<Sample, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let source = Doc::parse(text).map_err(|e| e.to_string())?;
        let mut board = Board::parse(BLANK_BOARD).map_err(|e| e.to_string())?;
        let added = board.edit("", |e| e.add_footprint(&source, &known.id));
        added.map_err(|e| e.to_string())?;
        let doc = Document::new("sample.kicad_pcb".into(), board);
        let bounds = doc.bounds_of(&[Target::Part(0)]);
        let paints = doc.paints(false);
        let info = known.info.clone();
        Ok(Sample { symbol: None, info, scene: doc.scene, paints, bounds, pins: Vec::new() })
    }

    /// Puts all units of a symbol next to each other on a page of their own.
    pub fn symbol(symbol: Symbol, info: SymbolInfo) -> Result<Sample, String> {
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
        Ok(Sample { symbol: Some(symbol), info, scene, paints, bounds, pins })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_fit_names() {
        for (pattern, name, fits) in [
            ("r_*", "r_0603_1608metric", true),
            ("r_*", "c_0603", false),
            ("dip*w7.62mm*", "dip-8_w7.62mm_socket", true),
            ("sot?23*", "sot-23-5", true),
            ("sot?23", "sot-23-5", false),
            ("*", "", true),
        ] {
            assert_eq!(matches(pattern, name), fits, "{pattern} {name}");
        }
    }

    #[test]
    fn the_text_of_a_footprint_tells_what_it_is() {
        let text = r#"(footprint "A" (descr "3.5\" floppy") (tags "disk old")
            (pad "1" smd rect) (pad "1" smd rect) (pad 2 smd rect) (pad "" np_thru_hole circle))"#;
        let info = skim(text);
        assert_eq!(info.description, "3.5\" floppy");
        assert_eq!((info.keywords.as_str(), info.pins), ("disk old", 2));
    }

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
