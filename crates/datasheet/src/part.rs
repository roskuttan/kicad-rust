//! Puts together what the table of pins and the drawing of the part say, pin by pin, and keeps
//! where they differ. A pin is only sure when both say the same.

use crate::pinout::{Pinout, plain};
use crate::pins::{PinList, RawPin, Told};
use ecad_package::{Inside, Kind, Pin};

/// How far a pin can be trusted.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Sure {
    /// The table and the drawing say the same.
    Both,
    OnlyTable,
    OnlyDrawing,
    /// The drawing has its number, and a table without numbers has its name. Or another drawing shows
    /// the same.
    Named,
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
    /// The name of the pin that the metal area below has to be connected to.
    pub metal: Option<String>,
    /// The transistor or diode it is, for a symbol that shows it.
    pub inside: Option<Inside>,
}

impl Part {
    /// Whether the table and the drawing agree on each pin. Drawings often leave out the metal
    /// area below the part.
    pub fn is_sure(&self) -> bool {
        self.pins.iter().all(|(p, s)| {
            matches!(s, Sure::Both | Sure::Named) || p.number == "EP" && *s == Sure::OnlyTable
        })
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
        // `3-State Output: Enable Input`
        _ if has(&["ENABLE INPUT", "OUTPUT ENABLE", "OUTPUT: ENABLE"]) => Kind::Input,
        _ if has(&["INPUT/OUTPUT", "BIDIRECTIONAL", "BI-DIRECTIONAL", "I/O"]) => Kind::Both,
        _ if has(&["OPEN DRAIN", "OPEN-DRAIN", "OPEN COLLECTOR"]) => Kind::OpenCollector,
        _ if has(&["GROUND"]) && is_short => Kind::PowerIn,
        _ if has(&["SUPPLY"]) && is_short && out.is_none() => Kind::PowerIn,
        (Some(i), Some(o)) if i < o => Kind::Input,
        (Some(_), None) => Kind::Input,
        (_, Some(_)) if has(&["3-STATE", "TRI-STATE", "THREE-STATE"]) => Kind::TriState,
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

/// `~{CS}`, `/CS` and `CS#` without what says that they are active when low.
fn bare(name: &str) -> &str {
    let inside = name.strip_prefix("~{").and_then(|t| t.strip_suffix('}'));
    inside.unwrap_or(name).trim_start_matches('/').trim_end_matches('#')
}

/// Whether two names are the same pin. Tables and drawings both leave out some of many uses.
fn is_same(row: &RawPin, drawn: &str) -> bool {
    let (name, whole) = (drawn, plain(drawn));
    // One row for `VDDVx`, or for `GPx`.
    let any = bare(&row.name).strip_suffix('x').filter(|s| !s.is_empty() && !s.contains('/'));
    if let Some(rest) = any.and_then(|s| bare(drawn).strip_prefix(s))
        && (1..=3).contains(&rest.len())
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    let (first, others) = split(drawn);
    let mut drawn: Vec<String> =
        std::iter::once(&first).chain(&others).map(|n| plain(n)).chain([whole.clone()]).collect();
    // `PN6` of `PN6/MD/FINED`, but not the ends of `KI/O6`.
    let pieces = clean(name).split('/').map(plain).filter(|p| p.len() > 2).collect::<Vec<_>>();
    drawn.extend(pieces);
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

/// Whether the row and the drawing of one number mean the same pin, written in another way. Here
/// the number says already which pin it is.
fn is_like(row: &str, drawn: &str) -> bool {
    let bus = |n: &str| -> Option<(String, u32)> {
        let n = plain(n);
        let stem = n.trim_end_matches(|c: char| c.is_ascii_digit());
        Some((stem.to_owned(), n[stem.len()..].parse().ok()?))
    };
    // `DB6-DB1` for each of them.
    let is_within = || {
        let (from, to) = row.split_once('-')?;
        let (from, to, one) = (bus(from)?, bus(to)?, bus(drawn)?);
        let range = from.1.min(to.1)..=from.1.max(to.1);
        Some(from.0 == to.0 && one.0 == from.0 && range.contains(&one.1))
    };
    // `NC/FB` where only some have the second one, but not `R/W`.
    let has = |long: &str, short: &str| {
        let pieces: Vec<String> = long.split('/').map(plain).collect();
        pieces.len() == 2 && pieces.contains(&plain(short))
    };
    let same = |n: &str| match plain(n).replace('0', "O").as_str() {
        "STDBY" => "STBY".to_owned(),
        "VOUT" => "OUT".to_owned(),
        n => n.strip_prefix("DB").map_or_else(|| n.to_owned(), |rest| format!("D{rest}")),
    };
    let is_one = !plain(drawn).is_empty() && same(row) == same(drawn);
    is_one || is_within().unwrap_or(false) || has(row, drawn) || has(drawn, row)
}

/// Whether a row stands for several pins that only the drawing numbers.
fn is_one_of(row: &RawPin, drawn: &str, rows: &[RawPin]) -> bool {
    let name = clean(&row.name);
    let base = clean(drawn).replace('}', "");
    let base = base.trim_end_matches(|c: char| c.is_ascii_digit());
    base.len() < clean(drawn).replace('}', "").len()
        && !base.is_empty()
        && base == name.replace('}', "")
        && rows.iter().filter(|r| r.name == row.name).count() > 1
}

/// The table of pins that belongs to a drawing: how many of its pins have the same name.
fn fit<'a>(drawn: &Pinout, lists: &'a [PinList], used: &[&PinList]) -> Option<&'a PinList> {
    let score = |l: &&PinList| {
        drawn
            .pins
            .iter()
            .filter(|(n, name)| l.pins.iter().any(|p| p.number == *n && is_same(p, name)))
            .count()
    };
    // Packages can be alike. Then each drawing has a table of its own.
    let is_free = |l: &&PinList| !used.iter().any(|u| std::ptr::eq(*u, *l));
    let best = lists.iter().rev().max_by_key(|l| (score(l), is_free(l)))?;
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

/// A pin that has its number from the drawing alone.
fn by_name(told: &[Told], number: &str, drawn: &str) -> (Pin, Sure) {
    let row = |t: &Told, name: &str| RawPin {
        number: number.to_owned(),
        name: name.to_owned(),
        others: Vec::new(),
        kind: t.kind.clone(),
        about: t.about.clone(),
    };
    let mine = plain(drawn);
    let all = || told.iter().flat_map(|t| t.names.iter().map(move |n| (t, n)));
    let found = all().find(|(_, n)| plain(n) == mine && !mine.is_empty());
    let found = found.or_else(|| {
        all().find(|(t, n)| (plain(n).len() > 1 || n.ends_with('x')) && is_same(&row(t, n), drawn))
    });
    match found {
        // The drawing tells `INA+` from `INA-`, which look alike without their signs.
        Some((t, _)) => (from_row(number, &row(t, &clean(drawn))), Sure::Named),
        None if Pin::new(number, drawn).kind == Kind::NoConnect => {
            (Pin::new(number, &clean(drawn)), Sure::Named)
        }
        None => (Pin::new(number, &clean(drawn)), Sure::OnlyDrawing),
    }
}

/// The parts of a data sheet, one for each package.
pub fn parts(lists: &[PinList], told: &[Told], drawings: &[Pinout]) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut used: Vec<&PinList> = Vec::new();
    for d in drawings {
        let list = fit(d, lists, &used);
        let rows: &[RawPin] = list.map_or(&[], |l| &l.pins);
        let mut pins: Vec<(Pin, Sure)> = Vec::new();
        for (number, drawn) in &d.pins {
            let row = rows.iter().find(|p| p.number == *number);
            pins.push(match row {
                Some(row) if drawn.is_empty() => (from_row(number, row), Sure::OnlyTable),
                Some(row) if is_same(row, drawn) => {
                    let mut pin = from_row(number, row);
                    // Lines above names are easier lost than made up.
                    let has_line = plain(drawn) == plain(&row.name) && !row.name.contains("~{");
                    if pin.name.ends_with('x') || has_line && drawn.contains("~{") {
                        pin.name = clean(drawn);
                    }
                    (pin, Sure::Both)
                }
                Some(row) if is_like(&row.name, drawn) => {
                    let mut pin = from_row(number, row);
                    if row.name.contains('-') || plain(drawn).len() > plain(&row.name).len() {
                        pin.name = clean(drawn);
                    }
                    // Only some of the versions leave it open, or it goes both ways.
                    let is_one = !matches!(pin.kind, Kind::PowerIn | Kind::PowerOut);
                    if is_one && pin.name == clean(drawn) && drawn.contains('/') {
                        pin.kind = Kind::Passive;
                    }
                    (pin, Sure::Both)
                }
                // One row `Y` for all of Y0 to Y9.
                Some(row) if is_one_of(row, drawn, rows) => {
                    let mut pin = from_row(number, row);
                    pin.name = clean(drawn);
                    (pin, Sure::Both)
                }
                Some(row) => {
                    // A drawing can't mix up numbers as easily as a list such as `15-20, 1, 2`.
                    let named = rows.iter().find(|r| is_same(r, drawn));
                    let pin = named.map(|r| from_row(number, r));
                    let pin = pin.unwrap_or_else(|| Pin::new(number, &clean(drawn)));
                    (pin, Sure::Differ(row.name.clone()))
                }
                None => by_name(told, number, drawn),
            });
        }
        if let Some(l) = list {
            let metal = l.pins.iter().find(|p| p.number == "EP");
            pins.extend(metal.map(|m| (from_row("EP", m), Sure::OnlyTable)));
            if !used.iter().any(|u| std::ptr::eq(*u, l)) {
                used.push(l);
            }
        }
        if !pins.iter().any(|p| p.0.number == "EP")
            && let Some(t) = told.iter().find(|t| t.names.iter().any(|n| crate::pins::is_metal(n)))
        {
            let mut pin = Pin::with_kind("EP", "EP", Some(Kind::Passive));
            pin.description.clone_from(&t.about);
            pins.push((pin, Sure::OnlyTable));
        }
        let mut package = package_of(&d.title);
        if package.is_empty()
            && let Some(l) = list
        {
            package = package_of(&l.heading);
        }
        let title = d.title.clone();
        // A grid of balls has none at the sides.
        let sides = (d.sides != [0; 4]).then_some(d.sides);
        let part =
            Part { package, title, pins, sides, pages: vec![d.page], metal: None, inside: None };
        // The same part is often drawn again.
        let products = |p: &Part| crate::make::names_in(&p.title);
        let is_again = |p: &&mut Part| {
            p.sides == part.sides
                && names_of(p) == names_of(&part)
                && products(p) == products(&part)
        };
        match out.iter_mut().find(is_again) {
            // For another package with the same pins.
            Some(p) if p.package != part.package => {
                if !p.package.is_empty() && !part.package.is_empty() {
                    p.package = format!("{}/{}", p.package, part.package);
                }
            }
            Some(_) => {}
            None => out.push(part),
        }
    }
    for l in lists
        .iter()
        .filter(|l| (l.is_whole() || l.is_grid()) && !used.iter().any(|u| std::ptr::eq(*u, *l)))
    {
        let mut pins: Vec<(Pin, Sure)> =
            l.pins.iter().map(|p| (from_row(&p.number, p), Sure::OnlyTable)).collect();
        pins.sort_by_key(|p| p.0.number.parse::<u32>().unwrap_or(u32::MAX));
        let package = package_of(&l.heading);
        let title = l.heading.clone();
        // Newer sheets have the pins once more at their end.
        let has_all = |p: &Part| {
            let same = |a: &Pin, b: &Pin| a.number == b.number && plain(&a.name) == plain(&b.name);
            p.sides.is_some()
                && p.pins
                    .iter()
                    .filter(|a| a.0.number != "EP")
                    .all(|a| pins.iter().any(|b| same(&a.0, &b.0)))
                && pins.iter().filter(|p| p.0.number != "EP").count()
                    == p.pins.iter().filter(|p| p.0.number != "EP").count()
        };
        if out.iter().any(has_all) {
            continue;
        }
        out.push(Part {
            package,
            title,
            pins,
            sides: None,
            pages: l.pages.clone(),
            metal: None,
            inside: None,
        });
    }
    out
}

fn names_of(p: &Part) -> Vec<String> {
    p.pins.iter().map(|(p, _)| plain(&p.name)).collect()
}

/// Reads all parts of a data sheet.
pub fn read(pages: &[crate::Page]) -> Vec<Part> {
    // Sheets of transistors and diodes have pictures that look like drawings of pins.
    let plain = crate::legend::read(pages);
    if !plain.is_empty() {
        return plain;
    }
    let (lists, mut told) = crate::pins::read(pages);
    told.extend(crate::pins::identified(pages));
    let mut drawings: Vec<Pinout> =
        pages.iter().enumerate().flat_map(|(i, p)| crate::pinout::all(p, i + 1)).collect();
    for (_, name) in drawings.iter_mut().flat_map(|d| &mut d.pins) {
        // Small letters leave room: `1 A 1`.
        let pieces: Vec<&str> = name.split(' ').collect();
        if pieces.len() > 1 && name.len() < 8 && pieces.iter().all(|p| p.len() < 3) {
            *name = pieces.concat();
        }
    }
    let mut out = parts(&lists, &told, &drawings);
    let truth = crate::truth::read(pages);
    out.iter_mut().for_each(|p| confirm(p, &truth, pages, &drawings));
    out.iter_mut().for_each(ports);
    for (pin, _) in out.iter_mut().flat_map(|p| &mut p.pins) {
        pin.name = tidy(&pin.name);
        for name in &mut pin.alternates {
            *name = tidy(name);
        }
        if let Some(name) = without_words(&pin.name) {
            pin.name = name.to_owned();
        }
    }
    out.iter_mut().for_each(kinds);
    let text = metal_text(pages);
    for part in &mut out {
        connect_metal(part, &text);
    }
    out
}

/// `Strobe 1G` and `Select Input A` are the pins 1G and A.
fn without_words(name: &str) -> Option<&str> {
    let (words, last) = name.rsplit_once(' ')?;
    let is_word = |w: &str| w.len() > 3 && w.chars().all(|c| c.is_ascii_alphabetic());
    let is_name = last.len() < 7
        && last.chars().any(|c| c.is_ascii_uppercase())
        && !last.chars().any(|c| c.is_ascii_lowercase());
    (words.split(' ').all(is_word) && is_name).then_some(last)
}

/// The name as it is written elsewhere: cells of tables break names anywhere, and a line over a
/// name has many forms.
fn tidy(name: &str) -> String {
    let mut name = name.trim().to_owned();
    // A line drawn with letters.
    if let Some((line, rest)) = name.split_once(' ')
        && line.len() > 2
        && line.bytes().all(|b| b == b'_')
    {
        name = format!("~{{{rest}}}");
    }
    name = name.replace("~{/", "/~{").replace(" /", "/").replace("/ ", "/");
    // `VCC_DCD C`
    let is_code = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || "_/".contains(c);
    if name.contains('_') && name.chars().all(|c| c == ' ' || is_code(c)) {
        name.retain(|c| c != ' ');
    }
    // `COM7/S EG3`, but not `E/A OUT`.
    if let Some((first, rest)) = name.split_once('/')
        && first.len() > 2
        && rest.chars().nth(1) == Some(' ')
    {
        name = format!("{first}/{}", rest.replacen(' ', "", 1));
    }
    // `/CS` and `R-/W`
    if name.matches('/').count() == 1
        && let Some((first, rest)) = name.split_once('/')
        && (first.is_empty() || first.ends_with('-'))
        && rest.starts_with(|c: char| c.is_alphabetic())
        && rest.chars().all(char::is_alphanumeric)
    {
        name = format!("{first}~{{{rest}}}");
    }
    // The line ends a little early: `~{RESE}T`.
    if let Some(at) = name.find('}')
        && let Some(from) = name.find("~{")
        && at > from + 4
        && name[at + 1..].starts_with(|c: char| c.is_ascii_uppercase())
        && !name[at + 2..].starts_with(|c: char| c.is_alphanumeric())
    {
        name.remove(at);
        name.insert(at + 1, '}');
    }
    name
}

/// What the name or the words about a pin say wrongly for a schematic.
fn kinds(part: &mut Part) {
    let names: Vec<String> = part.pins.iter().map(|p| plain(&p.0.name)).collect();
    let count = |start: &str, is_whole: bool| {
        names.iter().filter(|n| if is_whole { *n == start } else { n.starts_with(start) }).count()
    };
    let is_numbered = |n: &str, start: &str| {
        n.strip_prefix(start)
            .is_some_and(|r| r.len() < 3 && r.bytes().all(|b| b.is_ascii_alphanumeric()))
    };
    // `NC` beside `COM` is the contact of a switch that is closed at rest, not an unused pin.
    let is_switch = count("COM", false) > 0 && (count("NO", false) > 0 || count("NC", false) > 0);
    let is_single = count("COM", true) == 1 && count("NO", true) == 1 && count("NC", true) == 1;
    let is_amplifier = names.iter().any(|n| n.starts_with("INP") || n.starts_with("PIN"));
    let is_transceiver = ["DE", "RE", "A", "B"].iter().all(|n| names.iter().any(|m| m == n));
    for ((pin, _), name) in part.pins.iter_mut().zip(&names) {
        // The line goes over the first of two names.
        if let Some((one, other)) = pin.name.strip_prefix("~{").and_then(|n| n.split_once("/}")) {
            pin.name = format!("~{{{one}}}/{other}");
        }
        if !pin.is_kind_given && pin.kind == Kind::Passive {
            let is_supply = ["PVS", "NVS", "VSP", "VSN"].contains(&name.as_str());
            let is_input = ["PIN", "NIN", "INP", "INN"].iter().any(|s| is_numbered(name, s));
            let kind = match name.as_str() {
                _ if is_amplifier && is_supply => Some(Kind::PowerIn),
                _ if is_amplifier && is_input => Some(Kind::Input),
                _ if is_amplifier && is_numbered(name, "OUT") => Some(Kind::Output),
                "D" if is_transceiver => Some(Kind::Input),
                "R" if is_transceiver => Some(Kind::Output),
                _ => None,
            };
            if let Some(kind) = kind {
                let made = Pin::with_kind(&pin.number, &pin.name, Some(kind));
                *pin = Pin { description: pin.description.clone(), ..made };
            }
        }
        // Some sheets say `O` for each pin that is no input of a signal.
        if pin.is_kind_given && pin.kind == Kind::Output {
            let about = pin.description.to_lowercase();
            let is_usual = Pin::new(&pin.number, &pin.name).kind == Kind::PowerIn;
            let is_input = ["EN", "FB", "VFB", "INP", "INN"].contains(&name.as_str());
            let right = if is_usual && !about.contains("output") {
                Some(Kind::PowerIn)
            } else if is_input && ["enable", "feedback", "input"].iter().any(|w| about.contains(w))
            {
                Some(Kind::Input)
            } else if ["SET", "CT", "SS", "NR", "CATHODE", "ANODE"].contains(&name.as_str())
                || about.contains("must connect")
            {
                Some(Kind::Passive)
            } else {
                None
            };
            if let Some(kind) = right {
                let made = Pin::with_kind(&pin.number, &pin.name, Some(kind));
                *pin = Pin { description: pin.description.clone(), ..made };
            }
        }
        let is_contact = is_switch
            && !pin.name.contains('.')
            && ["COM", "NO", "NC"]
                .iter()
                .any(|s| is_numbered(name, s) && (name != "NC" || is_single));
        // The end of a coil is driven by the part, or by transistors beside it.
        let is_coil = ["PHASE", "LX", "SW"].iter().any(|s| is_numbered(name, s))
            && matches!(pin.kind, Kind::Input | Kind::Output | Kind::PowerIn);
        // The capacitor above a coil is fed by the part itself.
        let is_boot = ["BST", "VBST", "BOOT", "CBOOT"].iter().any(|s| is_numbered(name, s));
        // `800mV` is tied to ground or left open to choose a voltage.
        let is_step = name.strip_suffix('V').is_some_and(|n| {
            let n = n.strip_suffix(['m', 'M']).unwrap_or(n);
            n.starts_with(|c: char| c.is_ascii_digit()) && n.parse::<f64>().is_ok()
        });
        // `SNS` measures the voltage at the load.
        if ["SNS", "VSNS", "SENSE"].contains(&name.as_str()) && pin.kind == Kind::Output {
            pin.kind = Kind::Input;
            pin.side = None;
        }
        let first = pin.description.trim_start().to_lowercase();
        let is_channel = ["source", "drain"].iter().any(|w| first.starts_with(w))
            && !matches!(pin.kind, Kind::PowerIn | Kind::PowerOut);
        let is_supply = ["VO", "OUT", "LDO"].iter().any(|s| name.starts_with(s))
            && ["regulat", "output voltage", "power output", "ldo output"]
                .iter()
                .any(|w| first.contains(w));
        if is_supply && pin.kind == Kind::Output {
            pin.kind = Kind::PowerOut;
        }
        // `C4` of a guess can be anything.
        let letters = name.chars().filter(|c| c.is_alphabetic()).count();
        let is_guess = !pin.is_kind_given
            && letters < 2
            && name
                .starts_with(|c: char| c.is_alphabetic() && !"qy".contains(c.to_ascii_lowercase()))
            && matches!(pin.kind, Kind::Input | Kind::Output | Kind::TriState);
        if is_contact || is_coil || is_channel || is_guess || is_boot || is_step {
            pin.kind = Kind::Passive;
            pin.side = None;
        }
    }
}

/// The ports of controllers, `P05` and `PA3`, go both ways where the sheet says nothing else.
fn ports(part: &mut Part) {
    let is_port = |name: &str| {
        let Some(rest) = name.split('/').next().and_then(|n| n.strip_prefix('P')) else {
            return false;
        };
        let digits = rest.trim_start_matches(|c: char| c.is_ascii_uppercase());
        (2..5).contains(&rest.len())
            && rest.len() - digits.len() < 2
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit() || b == b'_')
    };
    if part.pins.iter().filter(|p| is_port(&p.0.name)).count() < 10 {
        return;
    }
    // `D10 / P1_2` has the port last.
    for (pin, _) in &mut part.pins {
        let mut all: Vec<String> = pin.name.split('/').map(|n| n.trim().to_owned()).collect();
        if let Some(at) = all.iter().position(|n| is_port(n)).filter(|_| all.len() > 1) {
            pin.name = all.remove(at);
            all.retain(|n| !n.is_empty());
            pin.alternates.splice(0..0, all);
        }
        // One line can go over several names.
        let one = |n: &String| match n.strip_prefix("~{").and_then(|t| t.strip_suffix('}')) {
            Some(t) if t.contains([' ', '/']) => {
                t.split([' ', '/']).filter(|t| !t.is_empty()).map(|t| format!("~{{{t}}}")).collect()
            }
            _ => vec![n.clone()],
        };
        pin.alternates = pin.alternates.iter().flat_map(one).collect();
    }
    // What was read can be the kind of one of its uses: `Timer output`. The usual kind of `P40` in
    // other libraries is that of other parts.
    let is_open = |p: &Pin| p.kind == Kind::Passive || !p.is_kind_given || !p.alternates.is_empty();
    for (pin, _) in part.pins.iter_mut().filter(|p| is_open(&p.0)) {
        if is_port(&pin.name) {
            pin.kind = Kind::Both;
            pin.side = None;
        }
    }
}

/// Logic parts often have no list of pins. The table of functions names them once more, and the
/// supply has to be on another page too.
fn confirm(part: &mut Part, truth: &[Told], pages: &[crate::Page], drawings: &[Pinout]) {
    let is_elsewhere = |name: &str| {
        let others = pages.iter().enumerate().filter(|(i, _)| !part.pages.contains(&(i + 1)));
        others.flat_map(|(_, p)| &p.words).any(|w| w.text.eq_ignore_ascii_case(name))
    };
    // Another drawing of the part, for another package, a part with the same pins, or in a circuit.
    let mine: Vec<(String, String)> =
        part.pins.iter().map(|(p, _)| (p.number.clone(), plain(&p.name))).collect();
    let same = |d: &&Pinout| -> usize {
        let is_mine = |(n, name): &&(String, String)| {
            !name.is_empty() && mine.iter().any(|(m, own)| m == n && *own == plain(name))
        };
        d.pins.iter().filter(is_mine).count()
    };
    let count = mine.iter().filter(|p| p.0 != "EP").count();
    let alike: Vec<&Pinout> =
        drawings.iter().filter(|d| d.pins.len() == count && same(d) * 2 > count).collect();
    let is_again = |number: &str, name: &str| {
        let mut at: Vec<(usize, kurbo::Point)> = Vec::new();
        for d in &alike {
            let has = d.pins.iter().any(|(n, m)| n == number && plain(m) == plain(name));
            let is_new = !at.iter().any(|(p, a)| *p == d.page && (*a - d.at).hypot() < 20.0);
            if has && is_new {
                at.push((d.page, d.at));
            }
        }
        !name.is_empty() && at.len() > 1
    };
    // Logic parts have their supply at the last pin and the ground at the last of the first side.
    let is_two = part.sides.is_some_and(|s| s[1] == 0);
    let is_usual = |number: &str, name: &str| {
        let name = name.to_uppercase();
        is_two
            && (number == count.to_string() && ["VCC", "VDD"].contains(&name.as_str())
                || number == (count / 2).to_string() && ["GND", "VSS"].contains(&name.as_str()))
    };
    for (pin, sure) in part.pins.iter_mut().filter(|p| p.1 == Sure::OnlyDrawing) {
        if let Some(t) = crate::truth::find(truth, &pin.name) {
            *sure = Sure::Named;
            let known = Kind::read(&t.kind).or_else(|| told(&t.about));
            if pin.description.is_empty() {
                pin.description.clone_from(&t.about);
            }
            // The name alone is only a guess: `A2` can be an address or an output.
            if known.is_some() && !matches!(pin.kind, Kind::PowerIn | Kind::NoConnect) {
                let about = std::mem::take(&mut pin.description);
                *pin = Pin::with_kind(&pin.number, &pin.name, known);
                pin.description = about;
            }
        } else if pin.kind == Kind::PowerIn
            && (is_elsewhere(&pin.name) || is_usual(&pin.number, &pin.name))
        {
            *sure = Sure::Named;
        } else if is_again(&pin.number, &pin.name) {
            *sure = Sure::Named;
        }
    }
}

/// What the sheet says about where the metal area below the part goes.
fn metal_text(pages: &[crate::Page]) -> Vec<String> {
    let mut out = Vec::new();
    for page in pages {
        let lines = crate::outline::lines(page);
        for (i, (_, line)) in lines.iter().enumerate() {
            let low = line.to_lowercase();
            let is_metal =
                ["exposed", "thermal pad", "metal pad", "die pad", "epad", "heat sink"].iter();
            if is_metal.clone().any(|w| low.contains(w)) {
                // A sentence goes on in the next lines.
                let more = lines[i..].iter().take(3).map(|l| l.1.as_str());
                out.push(more.collect::<Vec<_>>().join(" "));
            }
        }
    }
    out
}

/// Gives the metal area the name of the pin that it has to be connected to.
fn connect_metal(part: &mut Part, text: &[String]) {
    for (pin, _) in part.pins.iter_mut().filter(|p| p.0.number == "EP") {
        if !pin.name.contains(char::is_alphanumeric) {
            pin.name = "EP".to_owned();
        }
    }
    let names: Vec<String> = part.pins.iter().map(|p| p.0.name.clone()).collect();
    let find = |t: &String| {
        let words: Vec<&str> = t.split_whitespace().collect();
        let at = words.iter().position(|w| {
            let w = w.to_lowercase();
            ["connect", "tie", "solder", "short"].iter().any(|v| w.starts_with(v))
        })?;
        let to = at + words[at..].iter().take(12).position(|w| *w == "to")?;
        let near =
            words[to + 1..].iter().take(6).map(|w| w.trim_matches(['.', ',', '(', ')', ';']));
        // `Ground` is the only pin that is one, where none has the name `GND`.
        let mut ground = names.iter().filter(|n| {
            let n = n.to_uppercase();
            n.ends_with("GND") || n.ends_with("VSS") || n == "V-"
        });
        let only = ground.next().filter(|a| ground.all(|b| b == *a));
        let ground = only.map_or("GND", |n| n.as_str());
        let mut near = near.map(|w| if w.eq_ignore_ascii_case("ground") { ground } else { w });
        near.find_map(|w| {
            // `SGND` can be one of the names in `PGND/SGND`.
            let is_it = |n: &&String| !w.is_empty() && plain(n) == plain(w);
            let has_it = |n: &&String| w.len() > 2 && n.split('/').any(|n| plain(n) == plain(w));
            names.iter().find(is_it).or_else(|| names.iter().find(has_it)).cloned()
        })
    };
    let is_loose = |t: &String| {
        let low = t.to_lowercase();
        let from = ["pad", "slug", "paddle"].iter().filter_map(|w| low.find(w)).min();
        from.is_some_and(|at| {
            let near: String = low[at..].chars().take(100).collect();
            ["not electrically connected", "not internally connected"]
                .iter()
                .any(|w| near.contains(w))
        })
    };
    if text.iter().any(is_loose) {
        // Nothing inside: it only has to be soldered.
        part.metal = Some("EP".to_owned());
        return;
    }
    let Some(name) = text.iter().find_map(find) else { return };
    let same = part.pins.iter().find(|p| p.0.name == name && p.0.number != "EP");
    let kind = same.map(|p| p.0.kind);
    part.metal = Some(name.clone());
    if let Some((pin, _)) = part.pins.iter_mut().find(|p| p.0.number == "EP") {
        let about = std::mem::take(&mut pin.description);
        *pin = Pin::with_kind("EP", &name, kind);
        pin.description = about;
    }
}
