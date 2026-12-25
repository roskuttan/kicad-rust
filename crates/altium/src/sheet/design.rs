//! All sheets of a design together.

use super::file::{SheetFile, kind};
use super::global;
use super::harness::Harnesses;
use super::page::{GRID, Job, Scope, frame_look, make, parameters, port_name, stem};
use super::repeat::Repeat;
use super::symbol::Symbols;
use crate::names;
use ecad_geom::pt;
use ecad_import::schematic::{Label, LabelKind, Page, Pen, Power, Schematic, Way, Wire};
use ecad_import::{Level, Report};
use ecad_project::bus;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// A sheet by the name of its file, without the ending.
#[derive(Clone, Debug, Default)]
pub struct Named {
    pub name: String,
    pub file: SheetFile,
}

/// How nets of different sheets find each other, by the numbers in project files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Whatever the sheets look like.
    #[default]
    Automatic,
    /// Ports of the same name connect wherever they are.
    Flat,
    /// Ports connect to the entries of their sheet.
    Hierarchical,
    /// Ports and net labels of the same name connect wherever they are.
    Global,
    /// Hierarchical, for power ports too.
    Strict,
}

impl Mode {
    pub fn of(number: Option<i64>) -> Mode {
        match number {
            Some(1) => Mode::Flat,
            Some(2) => Mode::Hierarchical,
            Some(3) => Mode::Global,
            Some(4) => Mode::Strict,
            _ => Mode::Automatic,
        }
    }

    /// What it comes to for these sheets.
    fn settled(self, sheets: &[Named]) -> Mode {
        let any = |kind| sheets.iter().any(|s| s.file.of_kind(kind).next().is_some());
        match self {
            Mode::Automatic if any(kind::SHEET_ENTRY) => Mode::Hierarchical,
            Mode::Automatic if any(kind::PORT) => Mode::Flat,
            Mode::Automatic => Mode::Global,
            mode => mode,
        }
    }
}

/// A schematic, and what it does not say itself.
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    pub schematic: Schematic,
    /// For each part of each page: the library of its footprint.
    pub libraries: Vec<Vec<String>>,
    /// Values that texts name.
    pub variables: BTreeMap<String, String>,
    /// Pages that only hold the boxes of a repeated circuit.
    pub groups: HashSet<usize>,
}

/// Puts the sheets together. `values` are those of the project, by their names in upper case.
pub fn draw(
    sheets: &[Named],
    mode: Mode,
    values: &BTreeMap<String, String>,
    mut types: Harnesses,
    report: &mut Report,
) -> Drawn {
    let links = Links::find(sheets, report);
    let mode = mode.settled(sheets);
    let own: Vec<HashMap<String, String>> = sheets.iter().map(|s| parameters(&s.file)).collect();
    let common = common(&own, values);
    let unknown: RefCell<BTreeSet<String>> = RefCell::default();

    let mut out = Drawn::default();
    let mut symbols = Symbols::default();
    let repeated = repeated_ports(sheets, &links.tops);
    for (i, sheet) in sheets.iter().enumerate() {
        let is_top = links.tops.contains(&i);
        let ports = match mode {
            Mode::Hierarchical | Mode::Strict if !is_top => LabelKind::Hierarchical,
            // Nothing is above them that they could connect to.
            Mode::Hierarchical | Mode::Strict if repeated.contains(&i) => LabelKind::Local,
            _ => LabelKind::Global,
        };
        let power = if mode == Mode::Strict { Power::Local } else { Power::Global };
        let words = |name: &str| value(name, &own[i], &common, &unknown, 0);
        let job = Job {
            name: &sheet.name,
            file: &sheet.file,
            scope: Scope { ports, power },
            words: &words,
        };
        let mut made = make(&job, &mut symbols, &mut types, report);
        let mut at = 0;
        made.page.sheets.retain_mut(|s| {
            at += 1;
            links.boxes[i][at - 1].map(|page| s.page = page).is_some()
        });
        if matches!(mode, Mode::Flat | Mode::Global) {
            entries_to_labels(&mut made.page);
        }
        out.schematic.pages.push(made.page);
        out.libraries.push(made.libraries);
    }
    if mode == Mode::Global {
        global::spread(&mut out.schematic.pages, &symbols.all);
    }
    for (i, name) in links.missing.iter().enumerate() {
        let page = stand_in(name, sheets.len() + i, &out.schematic.pages);
        out.schematic.pages.push(page);
        out.libraries.push(Vec::new());
    }
    // Boxes for several circuits.
    for i in 0..sheets.len() {
        for b in 0..out.schematic.pages[i].sheets.len() {
            let index = out.schematic.pages.len();
            let sheet = &mut out.schematic.pages[i].sheets[b];
            let Some(repeat) = Repeat::of(&sheet.name.value) else { continue };
            let page = repeat.spread(sheet, index, format!("{} {}", sheets[i].name, repeat.name));
            out.schematic.pages.push(page);
            out.groups.insert(index);
        }
    }
    // All pages have the same frame, so the first decides.
    if let Some(first) = links.tops.first() {
        out.schematic.frame = Some(ecad_import::frame(frame_look(&sheets[*first].file)));
    }
    out.schematic.tops = links.tops;
    out.schematic.symbols = symbols.all;
    out.schematic.aliases = types.0.into_iter().filter(|(_, all)| !all.is_empty()).collect();
    number_power(&mut out.schematic);

    out.variables = common;
    for name in unknown.into_inner() {
        let text = "Texts name values the design does not have. They stay empty until they are set in the project's text variables";
        report.item(Level::Changed, text, name.as_str());
        out.variables.insert(name.to_uppercase(), String::new());
    }
    out
}

/// An empty page in place of one that is not there, with the names its boxes ask for.
fn stand_in(name: &str, index: usize, pages: &[Page]) -> Page {
    let mut page = Page { name: name.to_owned(), size: pages[0].size, ..Page::default() };
    let boxes = pages.iter().flat_map(|p| &p.sheets).filter(|s| s.page == index);
    for p in boxes.flat_map(|s| &s.pins) {
        if page.labels.iter().any(|l| l.name == p.name) {
            continue;
        }
        let n = page.labels.len() as i32;
        let at = pt((20 + 40 * (n / 60)) * GRID, (10 + n % 60) * GRID);
        page.labels.push(Label {
            kind: LabelKind::Hierarchical,
            name: p.name.clone(),
            at,
            way: Way::Right,
            direction: p.direction,
            style: p.style.clone(),
        });
        let from = at + Way::Left.point(2 * GRID);
        page.wires.push(Wire { from, to: at, bus: bus::is_bus(&p.name), pen: Pen::default() });
        page.no_connects.push(from);
    }
    page
}

/// Which page each box stands for.
struct Links {
    /// `None` for boxes that lead back to a page above.
    boxes: Vec<Vec<Option<usize>>>,
    tops: Vec<usize>,
    /// Pages that are not there. They get numbers after all others.
    missing: Vec<String>,
}

impl Links {
    fn find(sheets: &[Named], report: &mut Report) -> Links {
        let mut by_name: HashMap<String, usize> = HashMap::new();
        for (i, s) in sheets.iter().enumerate() {
            by_name.entry(s.name.to_lowercase()).or_insert(i);
        }
        let mut missing: Vec<String> = Vec::new();
        let mut boxes: Vec<Vec<Option<usize>>> = Vec::new();
        for s in sheets {
            let mut here = Vec::new();
            for files in sub_sheets(&s.file) {
                let mut files = files.iter();
                let Some(first) = files.next() else {
                    missing.push(format!("{} sub-sheet", s.name));
                    here.push(Some(sheets.len() + missing.len() - 1));
                    continue;
                };
                if files.next().is_some() {
                    let text = "Boxes that stand for several sheets: only the first is below its box, the others stand alone";
                    report.item(Level::Lost, text, format!("{first} on {}", s.name));
                }
                let name = stem(names::file_of(first)).to_owned();
                let next = sheets.len() + missing.len();
                let page = *by_name.entry(name.to_lowercase()).or_insert_with(|| {
                    let text = "Sheets that are not there. Their boxes lead to empty pages";
                    report.item(Level::Lost, text, first.as_str());
                    missing.push(name);
                    next
                });
                here.push(Some(page));
            }
            boxes.push(here);
        }
        boxes.resize(sheets.len() + missing.len(), Vec::new());

        let below: HashSet<usize> = boxes
            .iter()
            .enumerate()
            .flat_map(|(i, all)| all.iter().flatten().copied().filter(move |b| *b != i))
            .collect();
        let mut tops: Vec<usize> = (0..sheets.len()).filter(|i| !below.contains(i)).collect();
        // Sheets that only lead to each other: one has to be the first.
        let mut seen = vec![false; boxes.len()];
        tops.iter().for_each(|t| reach(*t, &boxes, &mut seen));
        for i in 0..sheets.len() {
            if !seen[i] {
                tops.push(i);
                reach(i, &boxes, &mut seen);
            }
        }
        for t in &tops {
            let mut above = Vec::new();
            unwind(*t, &mut boxes, &mut above, &mut |from, to| {
                let name = |i: usize| sheets.get(i).map_or("?", |s| s.name.as_str());
                let text = "Boxes that lead back to a sheet above them are left out";
                report.item(Level::Changed, text, format!("{} on {}", name(to), name(from)));
            });
        }
        Links { boxes, tops, missing }
    }
}

fn reach(page: usize, boxes: &[Vec<Option<usize>>], seen: &mut [bool]) {
    if !std::mem::replace(&mut seen[page], true) {
        boxes[page].iter().flatten().for_each(|b| reach(*b, boxes, seen));
    }
}

/// Takes out what would make a page a part of itself.
fn unwind(
    page: usize,
    boxes: &mut [Vec<Option<usize>>],
    above: &mut Vec<usize>,
    found: &mut dyn FnMut(usize, usize),
) {
    // Deeper than any design, but not than the memory for this.
    if above.len() > 200 {
        return;
    }
    above.push(page);
    for i in 0..boxes[page].len() {
        if let Some(to) = boxes[page][i] {
            if above.contains(&to) {
                boxes[page][i] = None;
                found(page, to);
            } else {
                unwind(to, boxes, above, found);
            }
        }
    }
    above.pop();
}

/// The files of each box on a sheet.
pub fn sub_sheets(file: &SheetFile) -> Vec<Vec<String>> {
    let files = |i| {
        let r = file.parts(i).find(|(_, r)| r.kind == kind::SHEET_FILE);
        let text = r.map_or("", |(_, r)| r.props.text("TEXT"));
        text.split(';').map(|f| f.trim().to_owned()).filter(|f| !f.is_empty()).collect()
    };
    file.of_kind(kind::SHEET_SYMBOL).map(|(i, _)| files(i)).collect()
}

/// Top sheets with ports that another top sheet has too. They are not connected in a hierarchy.
fn repeated_ports(sheets: &[Named], tops: &[usize]) -> HashSet<usize> {
    let mut users: HashMap<String, HashSet<usize>> = HashMap::new();
    for t in tops {
        for (_, r) in sheets[*t].file.of_kind(kind::PORT) {
            users.entry(port_name(&r.props)).or_default().insert(*t);
        }
    }
    users.into_values().filter(|u| u.len() > 1).flatten().collect()
}

/// Where ports connect by their names alone, so do the entries.
fn entries_to_labels(page: &mut Page) {
    let used = |w: &Wire, at| w.has(at);
    for s in &mut page.sheets {
        for p in std::mem::take(&mut s.pins) {
            if page.wires.iter().any(|w| used(w, p.at)) {
                page.labels.push(Label {
                    kind: LabelKind::Global,
                    name: p.name,
                    at: p.at,
                    way: p.side.back(),
                    direction: p.direction,
                    style: p.style,
                });
            }
        }
    }
}

/// Values Altium has by itself, or that KiCad keeps with each page.
const KNOWN: [(&str, &str); 12] = [
    ("SHEETNUMBER", "#"),
    ("SHEETTOTAL", "##"),
    ("TITLE", "TITLE"),
    ("REVISION", "REVISION"),
    ("DATE", "ISSUE_DATE"),
    ("CURRENTDATE", "CURRENT_DATE"),
    ("CURRENTTIME", "CURRENT_TIME_LOCALE"),
    ("COMPANYNAME", "COMPANY"),
    ("DOCUMENTNAME", "FILENAME"),
    ("DOCUMENTFULLPATHANDNAME", "FILEPATH"),
    ("PROJECTNAME", "PROJECTNAME"),
    ("VARIANTNAME", "VARIANTNAME"),
];

fn is_known(name: &str) -> bool {
    KNOWN.iter().any(|(n, _)| *n == name)
}

/// Values that are the same on all sheets that have them, so the project can have them.
fn common(
    own: &[HashMap<String, String>],
    values: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut all: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (name, text) in own.iter().flatten().filter(|(n, t)| !t.is_empty() && !is_known(n)) {
        let entry = all.entry(name.clone()).or_insert_with(|| Some(text.clone()));
        if entry.as_ref().is_some_and(|t| t != text) {
            *entry = None;
        }
    }
    let mut out: BTreeMap<String, String> =
        values.iter().filter(|(n, _)| !is_known(n)).map(|(n, t)| (n.clone(), t.clone())).collect();
    for (name, text) in all {
        // Texts that name others are put in where they are used.
        if let Some(text) = text.filter(|t| !name.is_empty() && !t.starts_with('=')) {
            out.entry(name).or_insert_with(|| names::plain(&text));
        }
    }
    out
}

/// What a name in a text stands for on a sheet with values of its `own`.
fn value(
    name: &str,
    own: &HashMap<String, String>,
    common: &BTreeMap<String, String>,
    unknown: &RefCell<BTreeSet<String>>,
    depth: u32,
) -> String {
    let upper = name.to_uppercase();
    if let Some((_, ours)) = KNOWN.iter().find(|(n, _)| *n == upper) {
        return format!("${{{ours}}}");
    }
    let here = own.get(&upper).filter(|t| !t.is_empty());
    if let Some(text) = here
        && depth < 5
        && common.get(&upper) != Some(&names::plain(text))
    {
        let deeper = |name: &str| value(name, own, common, unknown, depth + 1);
        return names::expression(text, deeper).unwrap_or_else(|| names::plain(text));
    }
    if common.contains_key(&upper) {
        return format!("${{{upper}}}");
    }
    if own.contains_key(&upper) {
        return String::new();
    }
    unknown.borrow_mut().insert(name.to_owned());
    format!("${{{upper}}}")
}

/// KiCad gives each power symbol a number.
fn number_power(s: &mut Schematic) {
    let mut n = 0;
    for page in &mut s.pages {
        for p in &mut page.parts {
            if s.symbols[p.symbol].power != Power::No {
                n += 1;
                p.set("Reference", format!("#PWR{n:03}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(name: &str, records: &[&str]) -> Named {
        let mut text =
            "|HEADER=Protel for Windows - Schematic Capture Ascii File Version 5.0\n|RECORD=31\n"
                .to_owned();
        text += &records.join("\n");
        Named { name: name.to_owned(), file: SheetFile::read(text.as_bytes()).unwrap() }
    }

    #[test]
    fn sheets_that_lead_back() {
        let to = |file: &str| {
            ["|RECORD=15|OWNERINDEX=-1".to_owned(), format!("|RECORD=33|OWNERINDEX=1|TEXT={file}")]
        };
        let (a, b) = (to("b.SchDoc"), to("A"));
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let b: Vec<&str> = b.iter().map(String::as_str).collect();
        let mut report = Report::default();
        let links = Links::find(&[sheet("a", &a), sheet("b", &b)], &mut report);
        assert_eq!(links.tops, [0]);
        assert_eq!(links.boxes, [vec![Some(1)], vec![None]]);
        let links = Links::find(&[sheet("a", &a)], &mut report);
        assert_eq!((links.missing, links.boxes[0][0]), (vec!["b".to_owned()], Some(1)));
        assert_eq!(report.notes.len(), 2);
    }

    #[test]
    fn values_of_sheets() {
        let mut report = Report::default();
        let text = "|RECORD=4|OWNERINDEX=-1|LOCATION.X=10|LOCATION.Y=10|TEXT==Author+' '+Nobody";
        let of = |name: &str, author: &str| {
            let own = format!("|RECORD=41|OWNERINDEX=-1|NAME=Author|TEXT={author}");
            sheet(name, &[text, &own])
        };
        let none = BTreeMap::new();
        let mut words = |sheets: &[Named]| {
            let d = draw(sheets, Mode::Automatic, &none, Harnesses::default(), &mut report);
            let texts = d.schematic.pages.iter().map(|p| p.texts[0].text.clone());
            (texts.collect::<Vec<_>>(), d.variables.into_iter().collect::<Vec<_>>())
        };
        let (texts, variables) = words(&[of("a", "Ann"), of("b", "Bob")]);
        assert_eq!(texts, ["Ann ${NOBODY}", "Bob ${NOBODY}"]);
        assert_eq!(variables, [("NOBODY".to_owned(), String::new())]);
        let (texts, variables) = words(&[of("a", "Ann"), of("b", "Ann")]);
        assert_eq!(texts[0], "${AUTHOR} ${NOBODY}");
        assert_eq!(variables[0], ("AUTHOR".to_owned(), "Ann".to_owned()));
    }
}
