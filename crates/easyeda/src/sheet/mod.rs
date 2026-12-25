//! Schematics.

mod known;
mod look;
mod page;
mod part;

use crate::document::Document;
use crate::record::{Group, Record};
use ecad_import::schematic::{Label, LabelKind, Power, Schematic};
use ecad_import::{Level, PageNames, Report, labels};
use known::{Library, Placed};
use page::{Maker, Port};
use part::{Drawn, Flag};
use std::collections::{BTreeMap, HashMap, HashSet};

/// What sheets depend on besides themselves.
pub struct Setting<'a> {
    /// The link to the footprint of a part, by its designator and the name of its package.
    pub footprint: &'a dyn Fn(&str, &str) -> Option<String>,
    /// Whether there is a part of this name on the board.
    pub on_board: &'a dyn Fn(&str) -> bool,
}

/// A part as it goes on a page.
struct Used {
    /// Its number among the parts of its sheet.
    index: usize,
    /// The designator without the unit.
    reference: String,
    placed: Placed,
}

/// What is on a sheet besides its wires and texts.
#[derive(Default)]
struct Sheet<'a> {
    parts: Vec<Drawn>,
    power: Vec<Drawn>,
    ports: Vec<Port>,
    frame: Option<Group<'a>>,
    probes: usize,
}

impl<'a> Sheet<'a> {
    fn read(doc: &'a Document) -> Sheet<'a> {
        let mut out = Sheet::default();
        for line in &doc.shapes {
            match Record::new(line).kind() {
                "LIB" => {
                    let group = Group::new(line);
                    if part::is_frame(&group) {
                        out.frame = Some(group);
                    } else {
                        out.parts.push(part::part(&group, doc.origin));
                    }
                }
                "F" => match part::flag(line, doc.origin) {
                    Flag::Power(p) if p.name.is_empty() => {}
                    Flag::Power(p) => out.power.push(p),
                    Flag::Port { name, .. } if name.is_empty() => {}
                    Flag::Port { name, at, way, style } => {
                        out.ports.push(Port { name, at, way, style });
                    }
                    Flag::Probe => out.probes += 1,
                },
                _ => {}
            }
        }
        out
    }
}

/// The part and the number of the unit, if the designator is like `U1.2`.
fn unit(reference: &str) -> Option<(&str, u32)> {
    let (part, unit) = reference.rsplit_once('.')?;
    let letters = part.trim_end_matches(|c: char| c.is_ascii_digit());
    let named = letters.len() < part.len() && letters.chars().any(char::is_alphabetic);
    let unit = unit.parse().ok().filter(|u| (1..=256).contains(u))?;
    (named && !part.contains('.')).then_some((part, unit))
}

/// One unit of a part: the number of the unit, that of the sheet, and that of the part on it.
type Unit = (u32, usize, usize);

/// The parts of all sheets with their units.
fn group(sheets: &[Sheet], setting: &Setting) -> Vec<(String, Vec<Unit>)> {
    let all = || {
        sheets.iter().enumerate().flat_map(|(s, sheet)| {
            sheet.parts.iter().enumerate().map(move |(i, p)| (s, i, p.reference.text.text.trim()))
        })
    };
    let whole: HashSet<&str> = all().map(|(_, _, r)| r).collect();
    let mut out: Vec<(String, Vec<Unit>)> = Vec::new();
    let mut last: HashMap<String, usize> = HashMap::new();
    for (s, i, reference) in all() {
        let unit = unit(reference)
            .filter(|(part, _)| !whole.contains(part) && !(setting.on_board)(reference));
        let Some((part, unit)) = unit else {
            out.push((reference.to_owned(), vec![(1, s, i)]));
            continue;
        };
        // The same unit again belongs to another part that has the same designator by mistake.
        let known = last.get(part).filter(|k| out[**k].1.iter().all(|u| u.0 != unit));
        if let Some(known) = known {
            out[*known].1.push((unit, s, i));
        } else {
            last.insert(part.to_owned(), out.len());
            out.push((part.to_owned(), vec![(unit, s, i)]));
        }
    }
    out
}

/// Draws all sheets of a schematic.
pub fn draw(docs: &[&Document], setting: &Setting) -> (Schematic, Report) {
    let mut report = Report::default();
    let sheets: Vec<Sheet> = docs.iter().map(|d| Sheet::read(d)).collect();
    let mut library = Library::default();
    let mut used: Vec<Vec<Used>> = sheets.iter().map(|_| Vec::new()).collect();
    for (reference, units) in group(&sheets, setting) {
        let drawn: Vec<(u32, &Drawn)> =
            units.iter().map(|(u, s, i)| (*u, &sheets[*s].parts[*i])).collect();
        let most = units.iter().map(|u| u.0).max().unwrap_or(1);
        let missing: Vec<String> = (1..=most)
            .filter(|u| units.iter().all(|k| k.0 != *u))
            .map(|u| format!("{reference}.{u}"))
            .collect();
        for unit in missing {
            report.item(
                Level::Info,
                "Units of parts that are on no sheet, in the original too",
                unit,
            );
        }
        for ((_, s, i), placed) in units.iter().zip(library.place(&drawn, false)) {
            used[*s].push(Used { index: *i, reference: reference.clone(), placed });
        }
    }
    let power: Vec<Vec<Placed>> = sheets
        .iter()
        .map(|s| s.power.iter().flat_map(|p| library.place(&[(1, p)], true)).collect())
        .collect();
    let (symbols, numbers) = library.finish();
    let place = |p: &Placed| Placed { symbol: numbers[p.symbol], ..*p };

    let usual = usual_color(docs);
    let mut names = PageNames::default();
    let mut pages = Vec::new();
    for (i, (doc, sheet)) in docs.iter().zip(&sheets).enumerate() {
        let title =
            if doc.title.is_empty() { format!("Sheet {}", i + 1) } else { doc.title.clone() };
        let mut maker = Maker::new(doc, &title, &symbols.all, &usual, &mut report);
        used[i].sort_by_key(|u| u.index);
        for u in &used[i] {
            maker.part(&sheet.parts[u.index], &u.reference, place(&u.placed), setting);
        }
        for (d, p) in sheet.power.iter().zip(&power[i]) {
            maker.power(d, place(p));
        }
        maker.draw(&sheet.ports);
        let mut page = maker.finish(sheet.frame.as_ref());
        page.name = names.take(&title);
        page.number = (i + 1).to_string();
        pages.push(page);
        if sheet.probes > 0 {
            report.item(Level::Info, "Voltage probes of the simulation are left out", title);
        }
    }

    // Names count for all sheets. KiCad wants to see which ones do so.
    let mut users: BTreeMap<String, HashSet<usize>> = BTreeMap::new();
    let everywhere = usize::MAX;
    for (i, page) in pages.iter().enumerate() {
        for Label { kind, name, .. } in &page.labels {
            let of = users.entry(name.clone()).or_default();
            of.insert(i);
            if *kind == LabelKind::Global {
                of.insert(everywhere);
            }
        }
        for p in page.parts.iter().filter(|p| symbols.all[p.symbol].power != Power::No) {
            users.entry(p.field("Value").to_owned()).or_default().insert(everywhere);
        }
    }
    let shared: HashSet<String> =
        users.into_iter().filter(|(_, u)| u.len() > 1).map(|(n, _)| n).collect();
    for page in &mut pages {
        labels::move_to_ends(page, &symbols.all);
        labels::raise(page, &symbols.all, &shared, LabelKind::Global);
    }

    let mut schematic = Schematic {
        tops: (0..pages.len()).collect(),
        pages,
        symbols: symbols.all,
        ..Schematic::default()
    };
    schematic.number_power();
    (schematic, report)
}

/// The color most wires have. It is that of the person's theme, not one with a meaning.
fn usual_color(docs: &[&Document]) -> String {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for line in docs.iter().flat_map(|d| &d.shapes).filter(|l| l.starts_with("W~")) {
        *count.entry(Record::new(line).text(2).to_owned()).or_default() += 1;
    }
    count.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c).unwrap_or_default()
}
