//! Puts together what the table of pins and the drawing of the part say, pin by pin, and keeps
//! where they differ. A pin is only sure when both say the same.

use crate::pinout::{Pinout, plain};
use crate::pins::{PinList, RawPin};
use ecad_package::{Kind, Pin};

/// How far a pin can be trusted.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Sure {
    /// The table and the drawing say the same.
    Both,
    OnlyTable,
    OnlyDrawing,
    /// They differ. The drawing was taken; this is what the table says.
    Differ(String),
}

/// A part in one of its packages.
#[derive(Clone, PartialEq, Debug)]
pub struct Part {
    /// As the data sheet writes it: `28 LD PDIP, SOIC`.
    pub package: String,
    /// What stands at the drawing or over the table. It can name the part.
    pub title: String,
    pub pins: Vec<(Pin, Sure)>,
    /// Pins at the left, the bottom, the right and the top, where there is a drawing.
    pub sides: Option<[usize; 4]>,
    /// Counted from 1.
    pub pages: Vec<usize>,
}

impl Part {
    /// Whether the table and the drawing agree on each pin. Drawings often leave out the metal
    /// area below the part.
    pub fn is_sure(&self) -> bool {
        self.pins.iter().all(|(p, s)| *s == Sure::Both || p.number == "EP" && *s == Sure::OnlyTable)
    }
}

/// Short names of packages. Longer ones hold one of them: `HTSSOP`, `CERDIP`, `WQFN`.
const PACKAGES: [&str; 22] = [
    "SOIC", "SOP", "SOT", "SC-70", "SC70", "SC-88", "QFN", "DFN", "SON", "QFP", "DIP", "BGA",
    "CSP", "PLCC", "SOJ", "SO-8", "SDIP", "LGA", "LCC", "FLATPACK", "TO-", "MLP",
];

/// The words of a title that name a package.
pub fn package_of(title: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().collect();
    let is_package = |w: &str| {
        let w = w.to_uppercase();
        PACKAGES.iter().any(|p| w.contains(p))
    };
    let Some(first) = words.iter().position(|w| is_package(w)) else { return String::new() };
    let last = words.iter().rposition(|w| is_package(w)).unwrap_or(first).min(first + 4);
    // `28 LD`, `10 LD 3x3` stand before it.
    let mut from = first;
    for back in 1..=3 {
        let Some(at) = first.checked_sub(back) else { break };
        let w = words[at].trim_matches(['(', '[', '-']).to_uppercase();
        if w.chars().next().is_some_and(|c| c.is_ascii_digit())
            || ["LD", "LEAD", "PIN", "PINS", "BALL", "PLASTIC"].contains(&w.as_str())
        {
            from = at;
        } else {
            break;
        }
    }
    let to = last.max(first);
    words[from..=to].join(" ").trim_matches(['(', ')', '[', ']', ',']).to_owned()
}

/// What a pin does, from the first sentence about it.
fn told(about: &str) -> Option<Kind> {
    let first = about.split(". ").next().unwrap_or_default().to_uppercase();
    let has = |all: &[&str]| all.iter().any(|w| first.contains(w));
    let is_short = first.len() < 60;
    let (into, out) = (first.find("INPUT"), first.find("OUTPUT"));
    Some(match (into, out) {
        _ if has(&["NO CONNECT", "NOT CONNECTED"]) => Kind::NoConnect,
        _ if has(&["INPUT/OUTPUT", "BIDIRECTIONAL", "BI-DIRECTIONAL", "I/O"]) => Kind::Both,
        _ if has(&["OPEN DRAIN", "OPEN-DRAIN", "OPEN COLLECTOR"]) => Kind::OpenCollector,
        _ if has(&["GROUND"]) && is_short => Kind::PowerIn,
        _ if has(&["SUPPLY"]) && is_short && out.is_none() => Kind::PowerIn,
        (Some(i), Some(o)) if i < o => Kind::Input,
        (Some(_), None) => Kind::Input,
        (_, Some(_)) => Kind::Output,
        _ => return None,
    })
}

/// Without remarks such as `(MSB)`.
fn clean(name: &str) -> String {
    let mut name = name.to_owned();
    for note in ["(MSB)", "(LSB)", "(Note)", "(NOTE)", "*"] {
        name = name.replace(note, "");
    }
    name.trim().to_owned()
}

/// The names in `P010/VREFH0`, but not those in `R/~{W}` or `KI/O6`.
fn split(name: &str) -> (String, Vec<String>) {
    let name = clean(name);
    let all: Vec<&str> = name.split('/').map(str::trim).collect();
    if all.len() > 1 && all.iter().all(|a| plain(a).len() > 2) {
        return (all[0].to_owned(), all[1..].iter().map(|s| (*s).to_owned()).collect());
    }
    (name, Vec::new())
}

/// Whether two names are the same pin. Tables and drawings both leave out some of many uses.
fn is_same(row: &RawPin, drawn: &str) -> bool {
    let whole = plain(drawn);
    let (first, others) = split(drawn);
    let drawn: Vec<String> =
        std::iter::once(&first).chain(&others).map(|n| plain(n)).chain([whole.clone()]).collect();
    let mut row_names: Vec<String> = Vec::new();
    for n in std::iter::once(&row.name).chain(&row.others) {
        let (first, others) = split(n);
        row_names.push(plain(n));
        row_names.push(plain(&first));
        row_names.extend(others.iter().map(|n| plain(n)));
    }
    // An I/O port is often the kind column of a table of a processor.
    let kind = plain(&row.kind);
    row_names.push(kind);
    row_names.iter().any(|r| !r.is_empty() && drawn.contains(r))
        || row_names.iter().any(|r| {
            r.len() > 3 && (whole.starts_with(r) || r.starts_with(&whole) && whole.len() > 3)
        })
}

/// The table of pins that belongs to a drawing: how many of its pins have the same name.
fn fit<'a>(drawn: &Pinout, lists: &'a [PinList]) -> Option<&'a PinList> {
    let score = |l: &&PinList| {
        drawn
            .pins
            .iter()
            .filter(|(n, name)| {
                l.pins.iter().any(|p| p.number == n.to_string() && is_same(p, name))
            })
            .count()
    };
    let best = lists.iter().max_by_key(score)?;
    (score(&best) * 5 > drawn.pins.len() * 2).then_some(best)
}

fn from_row(number: &str, row: &RawPin) -> Pin {
    let known = Kind::read(&row.kind);
    let mut pin = Pin::with_kind(number, &clean(&row.name), known);
    if known.is_none()
        && pin.kind == Kind::Passive
        && let Some(kind) = told(&row.about)
    {
        pin = Pin::with_kind(number, &clean(&row.name), Some(kind));
    }
    pin.alternates.extend(row.others.iter().map(|o| clean(o)));
    pin.description.clone_from(&row.about);
    pin
}

/// The parts of a data sheet, one for each package.
pub fn parts(lists: &[PinList], drawings: &[Pinout]) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut used: Vec<&PinList> = Vec::new();
    for d in drawings {
        let list = fit(d, lists);
        let rows: &[RawPin] = list.map_or(&[], |l| &l.pins);
        let mut pins: Vec<(Pin, Sure)> = Vec::new();
        for (number, drawn) in &d.pins {
            let number = number.to_string();
            let row = rows.iter().find(|p| p.number == number);
            pins.push(match row {
                Some(row) if drawn.is_empty() => (from_row(&number, row), Sure::OnlyTable),
                Some(row) if is_same(row, drawn) => (from_row(&number, row), Sure::Both),
                Some(row) => {
                    // A drawing can't mix up numbers as easily as a list such as `15-20, 1, 2`.
                    let named = rows.iter().find(|r| is_same(r, drawn));
                    let pin = named.map(|r| from_row(&number, r));
                    let pin = pin.unwrap_or_else(|| Pin::new(&number, &clean(drawn)));
                    (pin, Sure::Differ(row.name.clone()))
                }
                None => (Pin::new(&number, &clean(drawn)), Sure::OnlyDrawing),
            });
        }
        if let Some(l) = list {
            let metal = l.pins.iter().find(|p| p.number == "EP");
            pins.extend(metal.map(|m| (from_row("EP", m), Sure::OnlyTable)));
            if !used.iter().any(|u| std::ptr::eq(*u, l)) {
                used.push(l);
            }
        }
        let package = package_of(&d.title);
        let title = d.title.clone();
        let part = Part { package, title, pins, sides: Some(d.sides), pages: vec![d.page] };
        // The same part is often drawn again.
        if !out.iter().any(|p| p.sides == part.sides && names_of(p) == names_of(&part)) {
            out.push(part);
        }
    }
    for l in lists.iter().filter(|l| l.is_whole() && !used.iter().any(|u| std::ptr::eq(*u, *l))) {
        let mut pins: Vec<(Pin, Sure)> =
            l.pins.iter().map(|p| (from_row(&p.number, p), Sure::OnlyTable)).collect();
        pins.sort_by_key(|p| p.0.number.parse::<u32>().unwrap_or(u32::MAX));
        let package = package_of(&l.heading);
        let title = l.heading.clone();
        out.push(Part { package, title, pins, sides: None, pages: l.pages.clone() });
    }
    out
}

fn names_of(p: &Part) -> Vec<String> {
    p.pins.iter().map(|(p, _)| plain(&p.name)).collect()
}

/// Reads all parts of a data sheet.
pub fn read(pages: &[crate::Page]) -> Vec<Part> {
    let lists = crate::pins::read(pages);
    let drawings: Vec<Pinout> =
        pages.iter().enumerate().flat_map(|(i, p)| crate::pinout::read(p, i + 1)).collect();
    parts(&lists, &drawings)
}
