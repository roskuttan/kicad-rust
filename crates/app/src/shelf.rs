//! The symbols and footprints there are to choose from: those of the libraries, and those the
//! design has.

use crate::document::{Document, Target, only};
use crate::update::BLANK as BLANK_BOARD;
use ecad_board::Board;
use ecad_geom::{Pt, Rect, pt};
use ecad_library::passive::Passive;
use ecad_library::search::{Query, Searchable};
use ecad_library::{
    Libraries, Library, OWN_LIBRARY, Places, Scope, Symbol, SymbolInfo, SymbolLibrary,
};
use ecad_render::Paint;
use ecad_scene::{Scene, Source};
use ecad_schematic::{BLANK, Design, Page, Pairing, Power, unescape};
use ecad_sexpr::{Doc, NodeId};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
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

/// All symbols of the libraries, or all footprints. Reading them takes a moment, so this is kept.
#[derive(Default)]
pub(crate) struct Shelf {
    libraries: Vec<Library>,
    /// The tables that footprints are taken from.
    tables: Libraries,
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
    /// A footprint of a library.
    Footprint,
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
    /// What a search looks at.
    text: Searchable,
}

/// Something found, with the value that was asked for.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Hit {
    pub at: Place,
    pub value: Option<String>,
    /// What more was said about a part with a value, such as its size.
    pub passive: Option<Arc<Passive>>,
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
    /// How its pins go with the pads of its footprint, if it has one that could be read.
    pub fit: Option<Pairing>,
}

impl Known {
    fn new(origin: Origin, id: String, info: SymbolInfo, used: usize) -> Known {
        Known { origin, used, text: Searchable::new(&id, &info), id, info }
    }

    /// How well it fits all words, or `None` if one of them does not.
    fn score(&self, words: &Query) -> Option<i32> {
        Some(words.score(&self.text)? + if self.used > 0 { 300 } else { 0 })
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

/// Whether a library in the program is KiCad's, and not one of our own.
fn is_kicads(library: &str) -> bool {
    let pack = ecad_library::pack::of_kicad();
    pack.symbols.iter().chain(&pack.footprints).any(|l| l.name == library)
}

/// `R`, `R_US` and `C_Small`, but not `R_Photo`.
fn is_plain(kind: &str, name: &str) -> bool {
    let rest = name.strip_prefix(kind);
    rest.is_some_and(|r| ["", "_US", "_Small", "_Small_US", "_45deg"].contains(&r))
}

/// The libraries of a project in this folder. The user's own parts and packs may be elsewhere than
/// usual.
pub fn libraries(folder: &Path, own: Option<&Path>) -> Libraries {
    let mut places = Places::of_user(folder);
    if let Some(own) = own {
        places.own = own.to_owned();
    }
    Libraries::with(&places)
}

impl Shelf {
    /// Reads all that these libraries have.
    pub fn read(mut all: Libraries) -> Shelf {
        let libraries: Vec<Library> = std::mem::take(&mut all.symbols)
            .into_iter()
            .filter(|l| !l.disabled && !l.hidden)
            .collect();
        let read = |(i, l): (usize, &Library)| -> Result<Vec<Known>, String> {
            let known = |(name, info): (String, SymbolInfo)| {
                let id = format!("{}:{name}", l.name);
                Known::new(Origin::Library(i, name), id, info, 0)
            };
            Ok(l.symbol_infos().map_err(|e| e.to_string())?.into_iter().map(known).collect())
        };
        let read: Vec<_> = libraries.par_iter().enumerate().map(read).collect();
        let failed = std::mem::take(&mut all.warnings);
        let mut shelf = Shelf { libraries, failed, tables: all, ..Shelf::default() };
        for outcome in read {
            match outcome {
                Ok(symbols) => shelf.all.extend(symbols),
                Err(e) => shelf.failed.push(e),
            }
        }
        shelf
    }

    /// Reads what there is to know about all footprints of these libraries.
    pub fn read_footprints(all: Libraries) -> Shelf {
        let shown = |l: &&Library| !l.disabled && !l.hidden;
        let libraries: Vec<&Library> = all.footprints.iter().filter(shown).collect();
        let read = |l: &&Library| -> Result<Vec<Known>, String> {
            let known = |(name, info): (String, SymbolInfo)| {
                Known::new(Origin::Footprint, format!("{}:{name}", l.name), info, 0)
            };
            Ok(l.footprint_infos().map_err(|e| e.to_string())?.into_iter().map(known).collect())
        };
        let mut shelf = Shelf { failed: all.warnings.clone(), ..Shelf::default() };
        for outcome in libraries.par_iter().map(read).collect::<Vec<_>>() {
            match outcome {
                Ok(footprints) => shelf.all.extend(footprints),
                Err(e) => shelf.failed.push(e),
            }
        }
        shelf.tables = all;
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
            Origin::Footprint => Sample::footprint(&self.tables, known),
            _ => Sample::symbol(self.symbol(known, None)?, known.info.clone()),
        }
    }

    /// Whether the pins of a symbol have pads in this footprint.
    pub fn fit(&self, symbol: &Symbol, footprint: &str) -> Option<Pairing> {
        let footprint = self.tables.footprint(footprint).ok()?;
        Some(Pairing::new(&symbol.doc, &footprint.doc))
    }

    /// Whether it is in a pack outside, so that it may have to be loaded first.
    pub fn is_elsewhere(&self, known: &Known) -> bool {
        match known.origin {
            Origin::Library(i, _) => {
                self.libraries.get(i).is_some_and(|l| l.scope == Scope::Outside)
            }
            Origin::Footprint => {
                let library = known.id.split_once(':').map_or("", |(l, _)| l);
                let is_it = |l: &&Library| l.name == library;
                self.tables.footprints.iter().find(is_it).is_some_and(|l| l.scope == Scope::Outside)
            }
            _ => false,
        }
    }

    /// Whose library it is from, in words.
    pub fn source(&self, known: &Known) -> Option<&'static str> {
        let library = known.id.split_once(':')?.0;
        let from = match known.origin {
            Origin::Library(i, _) => self.libraries.get(i)?,
            Origin::Footprint => self.tables.footprints.iter().find(|l| l.name == library)?,
            _ => return None,
        };
        Some(match from.scope {
            Scope::Project => "This project",
            Scope::User if from.name == OWN_LIBRARY => "Added by you",
            Scope::User => "Your libraries",
            Scope::BuiltIn if !is_kicads(&from.name) => "Made from its datasheet, built in",
            Scope::BuiltIn => "KiCad's library, built in",
            Scope::Outside => "From a pack that you added",
        })
    }

    /// Takes a symbol out.
    pub fn symbol(&self, known: &Known, design: Option<&Design>) -> Result<Symbol, String> {
        match &known.origin {
            Origin::Library(i, name) => {
                let from = &self.libraries[*i];
                // Of these, a single symbol is quickly read.
                if from.pack.is_some() || from.path.as_ref().is_some_and(|p| p.is_dir()) {
                    return from.symbol(name).map_err(|e| e.to_string());
                }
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
            Origin::Footprint | Origin::Nowhere => Err("no library has it".to_owned()),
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

    pub fn has(&self, id: &str) -> bool {
        self.all.iter().any(|k| k.id == id)
    }

    /// The footprints that fit a part and what was typed, the best first.
    pub fn find_footprints(&self, used: &[Known], query: &str, fit: &Fit) -> Vec<Hit> {
        let words = Query::new(query);
        let hits = self.fitting(used, &words, fit);
        if hits.is_empty() { self.fitting(used, &words.loose(), fit) } else { hits }
    }

    fn fitting(&self, used: &[Known], words: &Query, fit: &Fit) -> Vec<Hit> {
        let known: HashMap<&str, usize> =
            used.iter().enumerate().map(|(i, k)| (k.id.as_str(), i)).collect();
        let judge = |k: &Known| -> Option<i32> {
            let bonus = fit.bonus(k);
            // Without words, only what is made for the part.
            let shown = !words.is_empty() || bonus >= FITS || k.used > 0;
            Some(k.score(words).filter(|_| shown)? + bonus)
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
        let name = |at: &Place| &self.known(used, *at).text.name;
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| name(&a.1).cmp(name(&b.1))));
        all.truncate(MOST);
        all.into_iter().map(|(_, at)| Hit { at, value: None, passive: None }).collect()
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
            let hit = |at| Hit { at, value: None, passive: None };
            let mut hits: Vec<Hit> = Vec::new();
            hits.extend((0..used.len()).filter(|&i| right(&used[i])).map(|i| hit(Place::Used(i))));
            let common = if power { &COMMON_POWER[..] } else { &COMMON };
            for id in common.iter().filter(|id| !known.contains_key(**id)) {
                let found = self.all.iter().position(|k| k.id == **id);
                hits.extend(found.map(|i| hit(Place::Shelf(i))));
            }
            return hits;
        }
        let value = words.iter().position(|w| kind_of_value(w).is_some()).filter(|_| !power);
        let kind = value.and_then(|i| kind_of_value(words[i]));
        let others: Vec<&str> =
            words.iter().enumerate().filter(|(i, _)| Some(*i) != value).map(|(_, w)| *w).collect();
        // `0603` and `1%` say what the part is like, not what it is called.
        let passive = value.zip(kind).and_then(|(i, kind)| Passive::read(kind, words[i], &others));
        let (passive, others) = match passive {
            Some((passive, others)) => (Some(Arc::new(passive)), others),
            None => (None, others),
        };
        let (whole, others) = (Query::new(query), Query::new(&others.join(" ")));
        let search = |whole: &Query, others: &Query| {
            let judge = |k: &Known| -> Option<(i32, bool)> {
                if !right(k) {
                    return None;
                }
                let plain = k.score(whole).map(|s| (s, false));
                let of_kind = kind.filter(|kind| k.info.reference == *kind && k.info.pins == 2);
                // A size says that it is a chip, which a heater or a trimmer is not.
                let is_sized = passive.as_ref().is_some_and(|p| !p.summary().is_empty());
                let of_kind = of_kind.filter(|kind| !is_sized || is_plain(kind, &k.info.name));
                let valued = of_kind.and_then(|kind| {
                    // Without more words, the plainest part of the kind.
                    let plainest = k.info.name == kind || (kind == "Y" && k.info.name == "Crystal");
                    let bonus = if plainest { 600 } else { 100 };
                    Some((k.score(others)? + bonus, true))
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
            let name = |at: &Place| &self.known(used, *at).text.name;
            all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| name(&a.2).cmp(name(&b.2))));
            all.truncate(MOST);
            all
        };
        let mut all = search(&whole, &others);
        if all.is_empty() {
            all = search(&whole.loose(), &others.loose());
        }
        let value = value.map(|i| words[i].to_owned());
        let hit = |(_, valued, at)| Hit {
            at,
            value: value.clone().filter(|_| valued),
            passive: passive.clone().filter(|_| valued),
        };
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
    pub filters: Vec<String>,
    pub pins: usize,
    /// What parts with the same symbol have.
    alike: HashSet<String>,
}

/// Sizes that people take when nothing else is asked for.
const USUAL: [&str; 9] = [
    "r_0805_2012metric",
    "c_0805_2012metric",
    "l_0805_2012metric",
    "led_0805_2012metric",
    "cp_radial_d5.0mm_p2.50mm",
    "d_sod-123",
    "pinheader_1x??_p2.54mm_vertical",
    "pinheader_2x??_p2.54mm_vertical",
    "crystal_hc49-4h_vertical",
];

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
            false => matches(f, &k.text.name),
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
        // Of many that fit, first those that are sold everywhere and that a hand can solder.
        if USUAL.iter().any(|u| matches(u, &k.text.name)) {
            bonus += 60;
        }
        bonus
    }

    /// Whether a footprint can be taken without asking.
    pub fn is_sure(&self, k: &Known) -> bool {
        self.alike.contains(&k.id) || self.bonus(k) >= 500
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
    all.sort_by(|a, b| b.used.cmp(&a.used).then_with(|| a.text.name.cmp(&b.text.name)));
    all
}

impl Sample {
    fn footprint(tables: &Libraries, known: &Known) -> Result<Sample, String> {
        let source = tables.footprint(&known.id).map_err(|e| e.to_string())?.doc;
        let mut board = Board::parse(BLANK_BOARD).map_err(|e| e.to_string())?;
        let added = board.edit("", |e| e.add_footprint(&source, &known.id));
        added.map_err(|e| e.to_string())?;
        let doc = Document::new("sample.kicad_pcb".into(), board);
        let bounds = doc.bounds_of(&[Target::Part(0)]);
        let paints = doc.paints(false);
        let info = known.info.clone();
        Ok(Sample {
            symbol: None,
            info,
            scene: doc.scene,
            paints,
            bounds,
            pins: Vec::new(),
            fit: None,
        })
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
        Ok(Sample { symbol: Some(symbol), info, scene, paints, bounds, pins, fit: None })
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
