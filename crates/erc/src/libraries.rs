//! Symbols that are not in their library, or not as the library has them now.

use crate::parts::footprint;
use crate::report::Report;
use crate::{Kind, SymbolRules};
use ecad_geom::{Geometry, Pt};
use ecad_library::{Libraries, Library, LibraryError, SymbolLibrary};
use ecad_schematic::*;
use ecad_sexpr::{Doc, NodeId};
use rayon::prelude::*;
use std::collections::{BTreeSet, HashMap, HashSet};

/// A library as far as the checks could read it.
enum Shelf<'l> {
    Unknown,
    NotThere(&'l Library),
    /// Something of another program that cannot be read here. That is no fault of the design.
    Foreign,
    Read(SymbolLibrary),
    /// Read one by one, as a pack may be large and somewhere else.
    Pack(&'l Library),
}

pub fn check(r: &mut Report, libraries: &Libraries) {
    symbols(r, libraries);
    // KiCad has no answer where there are no footprint libraries at all, and neither have we.
    if r.wants(Kind::FootprintLinkIssues) && !libraries.footprints.is_empty() {
        footprints(r, libraries);
    }
}

fn footprints(r: &mut Report, libraries: &Libraries) {
    let design = r.design();
    let ids: Vec<String> = (0..design.parts.len()).map(|i| footprint(design, i)).collect();
    let mut known: HashMap<&str, Result<HashSet<String>, LibraryError>> = HashMap::new();
    for (i, id) in ids.iter().enumerate().filter(|(_, id)| !id.is_empty()) {
        let message = match id.split_once(':') {
            Some((library, name)) if !library.is_empty() && !name.is_empty() => {
                let names = known.entry(library).or_insert_with(|| names_in(libraries, library));
                match names {
                    Ok(names) if names.contains(name) => continue,
                    Err(LibraryError::Unsupported { .. }) => continue,
                    Err(LibraryError::UnknownLibrary(_)) => format!(
                        "The current configuration does not include the footprint library '{library}'"
                    ),
                    Err(LibraryError::Disabled(_)) => format!(
                        "The footprint library '{library}' is not enabled in the current configuration"
                    ),
                    _ => format!("Footprint '{name}' not found in library '{library}'"),
                }
            }
            _ => format!("'{id}' is not a valid footprint identifier"),
        };
        let part = &design.parts[i];
        let at = design.symbol(part).at;
        r.say(Kind::FootprintLinkIssues, message, part.sheet, at, vec![r.part(i)]);
    }
}

fn names_in(libraries: &Libraries, name: &str) -> Result<HashSet<String>, LibraryError> {
    let library = libraries.footprints.iter().find(|l| l.name == name);
    let library = library.ok_or_else(|| LibraryError::UnknownLibrary(name.to_owned()))?;
    if library.disabled {
        return Err(LibraryError::Disabled(name.to_owned()));
    }
    Ok(library.footprint_names()?.into_iter().collect())
}

fn symbols(r: &mut Report, libraries: &Libraries) {
    if !r.wants(Kind::LibSymbolIssues) && !r.wants(Kind::LibSymbolMismatch) {
        return;
    }
    let design = r.design();
    let mut used = BTreeSet::new();
    let mut names = BTreeSet::new();
    for part in &design.parts {
        let symbol = placed(design, part);
        let Some(lib) = symbol.lib else { continue };
        let id = symbol.lib_id.split_once(':').unwrap_or(("", &symbol.lib_id));
        names.insert(id.0);
        used.insert((id, design.sheets[part.sheet].page, lib));
    }
    let names: Vec<&str> = names.into_iter().collect();
    let shelves: HashMap<&str, Shelf> =
        names.into_par_iter().map(|name| (name, open(libraries, name))).collect();
    let used: Vec<_> = used.into_iter().collect();
    // Many parts are the same symbol, so the answer is per symbol of a page.
    let answers: HashMap<_, _> = used
        .into_par_iter()
        .filter_map(|key| {
            let ((library, name), page, lib) = key;
            let page = &design.pages[page].1;
            Some((key, judge(r, &shelves[library], library, name, page, &page.library[lib])?))
        })
        .collect();
    for (i, part) in design.parts.iter().enumerate() {
        let symbol = placed(design, part);
        let Some(lib) = symbol.lib else { continue };
        let id = symbol.lib_id.split_once(':').unwrap_or(("", &symbol.lib_id));
        if let Some((kind, message)) = answers.get(&(id, design.sheets[part.sheet].page, lib)) {
            r.say(*kind, message.as_str(), part.sheet, symbol.at, vec![r.part(i)]);
        }
    }
}

/// The symbol as it is without a variant. Those of variants have checks of their own.
fn placed<'d>(design: &'d Design, part: &Part) -> &'d Symbol {
    &design.pages[design.sheets[part.sheet].page].1.symbols[part.symbol]
}

fn open<'l>(libraries: &'l Libraries, name: &str) -> Shelf<'l> {
    let Some(library) = libraries.symbols.iter().find(|l| l.name == name && !l.disabled) else {
        return Shelf::Unknown;
    };
    if library.pack.is_some() {
        return Shelf::Pack(library);
    }
    match library.read_symbols() {
        Ok(symbols) => Shelf::Read(symbols),
        Err(LibraryError::Unsupported { .. }) => Shelf::Foreign,
        Err(_) => Shelf::NotThere(library),
    }
}

fn judge(
    r: &Report,
    shelf: &Shelf,
    library: &str,
    name: &str,
    page: &Page,
    own: &LibSymbol,
) -> Option<(Kind, String)> {
    let (library, shown) = (unescape(library), unescape(name));
    let issue = |message| Some((Kind::LibSymbolIssues, message));
    let symbols = match shelf {
        Shelf::Foreign => return None,
        Shelf::Unknown => {
            return issue(format!(
                "The current configuration does not include the symbol library '{library}'"
            ));
        }
        Shelf::NotThere(l) => {
            let path = l.path.as_ref().map_or(l.uri.clone(), |p| p.display().to_string());
            return issue(format!("The symbol library '{library}' was not found at '{path}'"));
        }
        Shelf::Read(symbols) => symbols.symbol(name),
        Shelf::Pack(library) => library.symbol(name),
    };
    let symbol = match symbols {
        Ok(symbol) => symbol,
        // Without a network, nobody knows whether the design has a fault.
        Err(LibraryError::File(..)) => return None,
        Err(_) => {
            return issue(format!("Symbol '{shown}' not found in symbol library '{library}'"));
        }
    };
    if !r.wants(Kind::LibSymbolMismatch) || (!own.same_number_joined && has_number_twice(own)) {
        return None;
    }
    let (theirs, fields) = read_lib_symbol(&symbol.doc)?;
    let theirs = Side { doc: &symbol.doc, symbol: &theirs, fields };
    let own = Side { doc: &page.doc, symbol: own, fields: page.lib_fields(own) };
    let same = is_same(&theirs, &own, &r.settings.symbols);
    (!same).then(|| {
        let message = format!("Symbol '{shown}' doesn't match copy in library '{library}'");
        (Kind::LibSymbolMismatch, message)
    })
}

/// Such symbols have a finding of their own, or are meant to be this way.
fn has_number_twice(symbol: &LibSymbol) -> bool {
    let numbers = |(i, p): (usize, &LibPin)| {
        let (body, unit) = (p.body, p.unit);
        stacked_numbers(&p.number).into_iter().map(move |n| (n, body, unit, i))
    };
    let mut all: Vec<_> = symbol.pins.iter().enumerate().flat_map(numbers).collect();
    all.sort();
    all.windows(2).any(|w| {
        let ((a, body_a, _, i), (b, body_b, _, k)) = (&w[0], &w[1]);
        a == b && i != k && (*body_a == 0 || *body_b == 0 || body_a == body_b)
    })
}

struct Side<'a> {
    doc: &'a Doc,
    symbol: &'a LibSymbol,
    fields: Vec<Field>,
}

impl Side<'_> {
    fn child(&self, head: &str) -> Option<NodeId> {
        self.doc.find(self.symbol.node, head)
    }

    fn says(&self, head: &str, usual: bool) -> bool {
        let value = self.child(head).and_then(|n| self.doc.arg(n, 0));
        value.map_or(usual, |a| self.doc.raw(a) == "yes")
    }

    /// The usual second style, `demorgan`, has no name.
    fn body_names(&self) -> Vec<String> {
        let is_name = |a: &NodeId| self.doc.raw(*a) != "demorgan";
        self.child("body_styles").map_or(Vec::new(), |n| {
            self.doc.args(n).filter(is_name).map(|a| self.doc.text(a).into_owned()).collect()
        })
    }

    /// Fields that every symbol has. They are empty when the file does not have them.
    fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| plain_name(&f.name) == name)
    }

    fn field_text(&self, name: &str) -> &str {
        self.field(name).map_or("", |f| &f.value)
    }

    fn is_locked(&self) -> bool {
        self.field("ki_locked").is_some()
    }
}

const ALWAYS: [&str; 5] = ["Reference", "Value", "Footprint", "Datasheet", "Description"];
/// These are kept as fields in files, but are none.
const HIDDEN: [&str; 3] = ["ki_keywords", "ki_fp_filters", "ki_locked"];

fn plain_name(name: &str) -> &str {
    if name == "ki_description" { "Description" } else { name }
}

fn is_same(theirs: &Side, own: &Side, rules: &SymbolRules) -> bool {
    let (a, b) = (theirs.symbol, own.symbol);
    let maps = |s: &LibSymbol| -> Vec<_> {
        s.pin_maps.iter().map(|m| (m.name.clone(), m.entries.clone())).collect()
    };
    let unit_names = |s: &LibSymbol| s.unit_names.iter().cloned().collect::<BTreeSet<_>>();
    let flag = |wanted: bool, head| !wanted || theirs.says(head, true) == own.says(head, true);
    a.power == b.power
        && a.units == b.units
        && a.filters == b.filters
        && maps(a) == maps(b)
        && a.footprints == b.footprints
        && a.keywords == b.keywords
        && a.name_offset == b.name_offset
        && theirs.is_locked() == own.is_locked()
        && unit_names(a) == unit_names(b)
        && theirs.body_names() == own.body_names()
        && (!rules.pin_visibility
            || (a.names_hidden, a.numbers_hidden) == (b.names_hidden, b.numbers_hidden))
        && flag(rules.bom_flag, "in_bom")
        && flag(rules.board_flag, "on_board")
        && flag(rules.position_file_flag, "in_pos_files")
        && (!rules.dnp_flag || theirs.says("dnp", false) == own.says("dnp", false))
        && same_figures(a, b)
        && same_pins(a, b, rules)
        && same_fields(theirs, own, rules)
}

/// What there is to compare about a figure, in the order in which KiCad sorts them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Outline {
    unit: u32,
    body: u32,
    private: bool,
    kind: u8,
    closed: bool,
    points: Vec<(i32, i32)>,
    sizes: Vec<i32>,
    width: i32,
    style: i32,
    fill: u8,
}

/// Rounding in old files may have moved a point this far.
const NEAR: i32 = 200;

impl Outline {
    fn of(d: &Drawing) -> Option<Outline> {
        let DrawingKind::Figure(f) = &d.kind else { return None };
        let mut sizes = Vec::new();
        let (kind, points): (u8, Vec<Pt>) = match &f.geometry {
            Geometry::Line(a, b) => (0, vec![*a, *b]),
            Geometry::Rect { a, b, radius, .. } => {
                sizes.push(*radius);
                (1, vec![*a, *b])
            }
            Geometry::Circle { center, radius } => {
                sizes.push(*radius);
                (2, vec![*center])
            }
            Geometry::Arc(arc) => (3, vec![arc.start, arc.mid, arc.end]),
            Geometry::Polygon(chain) => (4, chain.points().to_vec()),
            Geometry::Bezier(points) => (5, points.to_vec()),
            Geometry::Ellipse { center, major, minor, rotation, arc } => {
                let tenths = |a: ecad_geom::Angle| (a.0 * 10.0).round() as i32 * 100;
                sizes.extend([*major, *minor, tenths(*rotation)]);
                sizes.extend(arc.iter().flat_map(|(a, b)| [tenths(*a), tenths(*b)]));
                (6, vec![*center])
            }
        };
        let fill = match f.fill {
            Paint::None => 0,
            Paint::Outline => 1,
            Paint::Body => 2,
            Paint::Color(_) => 3,
            Paint::Hatch(fill, _) => 4 + fill as u8,
        };
        Some(Outline {
            unit: d.unit,
            body: d.body,
            private: d.private,
            kind,
            closed: f.closed,
            points: points.into_iter().map(|p| (p.x, p.y)).collect(),
            sizes,
            width: f.pen.width.unwrap_or(0),
            style: f.pen.style.map_or(-1, |s| s as i32),
            fill,
        })
    }

    fn is_like(&self, o: &Outline) -> bool {
        let near = |a: i32, b: i32| (a - b).abs() <= NEAR;
        let same = |a: &Outline| (a.private, a.kind, a.closed, a.style, a.fill);
        same(self) == same(o)
            && near(self.width, o.width)
            && self.points.len() == o.points.len()
            && self.points.iter().zip(&o.points).all(|(a, b)| near(a.0, b.0) && near(a.1, b.1))
            && self.sizes.len() == o.sizes.len()
            && self.sizes.iter().zip(&o.sizes).all(|(a, b)| near(*a, *b))
    }
}

fn same_figures(a: &LibSymbol, b: &LibSymbol) -> bool {
    let all = |s: &LibSymbol| s.drawings.iter().filter_map(Outline::of).collect::<BTreeSet<_>>();
    let (a, b) = (all(a), all(b));
    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.is_like(b))
}

fn same_pins(a: &LibSymbol, b: &LibSymbol, rules: &SymbolRules) -> bool {
    let fits = |a: u32, b: u32| a == 0 || b == 0 || a == b;
    let mut free: HashMap<&str, Vec<&LibPin>> = HashMap::new();
    b.pins.iter().for_each(|p| free.entry(&p.number).or_default().push(p));
    // Pins can share a number, so each takes one, and one that is the same if there is any.
    a.pins.len() == b.pins.len()
        && a.pins.iter().all(|p| {
            let Some(list) = free.get_mut(p.number.as_str()) else { return false };
            let is_it = |o: &&LibPin| {
                fits(p.unit, o.unit) && fits(p.body, o.body) && is_same_pin(p, o, rules)
            };
            let found = list.iter().position(is_it);
            found.map(|i| list.remove(i)).is_some()
        })
}

fn is_same_pin(a: &LibPin, b: &LibPin, rules: &SymbolRules) -> bool {
    let alternates = |p: &LibPin| {
        let mut all = p.alternates.clone();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    };
    (a.at, a.length, a.angle, a.shape, a.kind) == (b.at, b.length, b.angle, b.shape, b.kind)
        && (a.name_size, a.number_size) == (b.name_size, b.number_size)
        && (!rules.pin_visibility || a.hidden == b.hidden)
        && (!rules.alternate_pins || alternates(a) == alternates(b))
}

fn same_fields(theirs: &Side, own: &Side, rules: &SymbolRules) -> bool {
    for name in ALWAYS {
        let same_text = theirs.field_text(name) == own.field_text(name);
        if rules.field_texts && name != "Reference" && !same_text {
            return false;
        }
        if let (Some(a), Some(b)) = (theirs.field(name), own.field(name))
            && !looks_same(a, b, rules)
        {
            return false;
        }
    }
    let more = |side: &Side| -> Vec<Field> {
        let is_more = |f: &&Field| {
            let name = plain_name(&f.name);
            !ALWAYS.contains(&name) && !HIDDEN.contains(&name)
        };
        side.fields.iter().filter(is_more).cloned().collect()
    };
    let (more_there, more_here) = (more(theirs), more(own));
    let has = |list: &[Field], f: &Field| list.iter().any(|o| o.name == f.name);
    let same = more_there.iter().all(|a| match more_here.iter().find(|b| b.name == a.name) {
        Some(b) => (!rules.field_texts || a.value == b.value) && looks_same(a, b, rules),
        None => !rules.extra_fields,
    });
    same && (!rules.missing_fields || more_here.iter().all(|f| has(&more_there, f)))
}

fn looks_same(a: &Field, b: &Field, rules: &SymbolRules) -> bool {
    let style = |f: &Field| TextStyle { hidden: false, ..f.style.clone() };
    a.private == b.private
        && (!rules.field_visibility
            || (a.style.hidden, a.show_name) == (b.style.hidden, b.show_name))
        && (!rules.field_styles || style(a) == style(b))
        && (!rules.field_positions || a.at == b.at)
}
