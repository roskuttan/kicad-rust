//! Makes libraries from many data sheets: `library FOLDER LIST.tsv KINDS.tsv FILE.pdf...`. The list
//! is what the maker sells, see `sold.rs`. The other one has the kind of each product of SG Micro
//! and `sold`, `old` or `gone`, as its site shows them: `SGM2036`, `Linear Regulators`, `sold`.
//! Only parts without an open question get in: everything was read
//! twice and agrees, or another sheet or KiCad's symbol of the same name has the same pins.
//! The other parts are in `FOLDER/left-out.txt`, with the reasons.

use ecad_datasheet::make::{ORDERS, Ready, parts_sold};
use ecad_datasheet::pinout::plain;
use ecad_datasheet::sold::{self, Sold};
use ecad_datasheet::{Page, Word};
use ecad_library::pack::of_kicad;
use ecad_package::{Density, Symbol};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

type Pins = Vec<(String, String)>;

#[derive(Clone, Copy, PartialEq)]
enum Maker {
    Renesas,
    Peak,
    SgMicro,
}

impl Maker {
    fn of(sheet: &str, pages: &[Page]) -> Maker {
        match pages.first() {
            Some(p) if ecad_datasheet::sgmicro::is_mine(p) => Maker::SgMicro,
            _ if sheet.starts_with(PEAK) => Maker::Peak,
            _ => Maker::Renesas,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Maker::Renesas => "Renesas",
            Maker::Peak => "3PEAK",
            Maker::SgMicro => "SGMicro",
        }
    }

    /// Where the sheet is.
    fn address(self, sheet: &str) -> String {
        match self {
            Maker::Renesas => format!("https://www.renesas.com/document/dst/{sheet}"),
            Maker::Peak => format!("https://static.3peak.com/res/doc/ds/{sheet}.pdf"),
            Maker::SgMicro => format!("https://www.sg-micro.com/product/{sheet}"),
        }
    }
}

struct Found {
    maker: Maker,
    sheet: String,
    part: Ready,
    title: String,
    group: String,
}

/// The kind of a part of 3PEAK, by the letters its name begins with.
fn group_of(sheet: &str) -> &'static str {
    let name = sheet.trim_start_matches(PEAK);
    let is = |all: &[&str]| all.iter().any(|a| name.starts_with(a));
    if is(&["TPC", "TPAFE", "3PA", "3PD"]) {
        "Data Converters"
    } else if is(&["TP8485", "TPT"]) {
        "Interface"
    } else if is(&["TPW"]) {
        "Switches & Multiplexers"
    } else if is(&["TPM"]) {
        "Drivers"
    } else if is(&["TPA", "TPH", "TP1", "TP2", "TP5", "TP6", "TP0", "LM"]) {
        "Amplifiers"
    } else {
        "Power Management"
    }
}

/// What the part is, from the large letters at the top of the first page.
fn title_of(pages: &[Page], names: &[String]) -> String {
    let Some(page) = pages.first() else { return String::new() };
    let mut words: Vec<_> =
        page.words.iter().filter(|w| w.turns == 0 && w.base < 128.0 && w.size >= 12.0).collect();
    words.sort_by(|a, b| {
        let line = |w: &Word| (w.base / 6.0).round();
        line(a).total_cmp(&line(b)).then(a.from.total_cmp(&b.from))
    });
    let is_name = |w: &str| w == "Series" || names.iter().any(|n| w.contains(&n[..n.len().min(5)]));
    let is_heading = |w: &&&str| !["Features", "Description", "Applications"].contains(*w);
    let all: Vec<&str> = words.iter().map(|w| w.text.as_str()).filter(|w| !is_name(w)).collect();
    let all: Vec<&str> = all.iter().take_while(|w| is_heading(w)).copied().collect();
    all.join(" ").replace(" / ", " ").trim_matches(['/', ' ']).to_owned()
}

/// How the files of 3PEAK begin.
const PEAK: &str = "Datasheet_";

/// A name to compare. Without its line, `~{Q}` would be the same as `Q`.
fn with_line(name: &str) -> String {
    let is_low = name.contains("~{") || name.starts_with('/') || name.ends_with('#');
    let line = if is_low { "!" } else { "" };
    format!("{line}{}", plain(name))
}

/// Numbers and names, so that two parts can be compared.
fn pins(part: &Ready) -> Pins {
    let mut all: Pins = part
        .pins
        .iter()
        .filter(|p| p.number != "EP")
        .map(|p| (p.number.clone(), with_line(&p.name)))
        .collect();
    all.sort();
    all
}

/// Whether all that is open is that the pins were read in only one place.
fn is_read_once(part: &Ready) -> bool {
    part.open.len() == 1 && part.open[0].contains("only found in")
}

/// Number and name of each pin in the text of a symbol.
fn pins_of(text: &str) -> HashMap<String, String> {
    let word = |t: &str, key: &str| -> Option<String> {
        let at = t.find(key)? + key.len();
        Some(t[at..].split('"').next()?.to_owned())
    };
    let all = text.split("(pin ").skip(1);
    all.filter_map(|p| Some((word(p, "(number \"")?, with_line(&word(p, "(name \"")?)))).collect()
}

/// Whether KiCad has a symbol for this part with the same pins.
fn is_in_kicad(part: &Ready, by_name: &HashMap<String, Vec<(usize, usize)>>) -> bool {
    let name = part.name.to_uppercase();
    let pack = of_kicad();
    let mine = pins(part);
    by_name.get(&name).into_iter().flatten().any(|&(l, p)| {
        let Ok(text) = pack.text(&pack.symbols[l].parts[p]) else { return false };
        let theirs = pins_of(&text);
        theirs.len() >= mine.len()
            && mine.iter().all(|(n, name)| theirs.get(n).is_some_and(|t| t == name))
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut next = || args.next().ok_or("FOLDER LIST.tsv FILE.pdf...");
    let (folder, list) = (next()?, sold::read(&std::fs::read_to_string(next()?)?));
    let kinds = std::fs::read_to_string(next()?)?;
    let kinds: HashMap<&str, Vec<&str>> = kinds
        .lines()
        .filter_map(|l| Some((l.split('\t').next()?, l.split('\t').collect())))
        .collect();
    let files: Vec<String> = args.collect();
    let mut by_sheet: HashMap<&str, Vec<Sold>> = HashMap::new();
    for s in &list {
        by_sheet.entry(&s.sheet).or_default().push(s.clone());
    }
    let at = AtomicUsize::new(0);
    let read = || {
        let mut out: Vec<Found> = Vec::new();
        while let Some(f) = files.get(at.fetch_add(1, Ordering::Relaxed)) {
            let sheet = f.rsplit('/').next().unwrap_or(f).trim_end_matches(".pdf").to_owned();
            let Some(pages) = std::fs::read(f).ok().and_then(|d| ecad_datasheet::read(d).ok())
            else {
                continue;
            };
            let sold = by_sheet.get(sheet.as_str()).map_or(&[][..], Vec::as_slice);
            let maker = Maker::of(&sheet, &pages);
            for mut part in parts_sold(&pages, Density::default(), sold) {
                let one = sold.iter().find(|s| s.is_of(&part.name)).or(sold.first());
                let (mut title, mut group) =
                    one.map(|s| (s.title.clone(), s.group.clone())).unwrap_or_default();
                if maker != Maker::Renesas {
                    title = title_of(&pages, &ecad_datasheet::make::names(&pages));
                }
                match (maker, kinds.get(sheet.as_str()).map(Vec::as_slice)) {
                    (Maker::Peak, _) => group = group_of(&sheet).to_owned(),
                    (Maker::SgMicro, Some([_, kind, state])) => {
                        group = (*kind).to_owned();
                        part.is_listed = true;
                        part.is_sold = *state != "gone";
                    }
                    _ => {}
                }
                out.push(Found { maker, sheet: sheet.clone(), part, title, group });
            }
        }
        out
    };
    let mut all: Vec<Found> = std::thread::scope(|s| {
        let work: Vec<_> = (0..4).map(|_| s.spawn(read)).collect();
        work.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    all.sort_by(|a, b| (&a.part.symbol.name, &a.sheet).cmp(&(&b.part.symbol.name, &b.sheet)));

    // Two sheets that have the same pins were both read right. A newer edition of one sheet is no
    // second sheet, so it has to be about another part.
    let mut sheets: HashMap<Pins, Vec<(&str, &str)>> = HashMap::new();
    for f in &all {
        sheets.entry(pins(&f.part)).or_default().push((&f.part.name, &f.sheet));
    }
    let is_elsewhere = |f: &Found| {
        sheets[&pins(&f.part)].iter().any(|(name, sheet)| *name != f.part.name && *sheet != f.sheet)
    };
    let mut by_name: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for (l, library) in of_kicad().symbols.iter().enumerate() {
        for (p, part) in library.parts.iter().enumerate() {
            by_name.entry(part.name.to_uppercase()).or_default().push((l, p));
        }
    }
    let (mut twice, mut others, mut kicad, mut sold_now) = (0, 0, 0, 0);
    let mut left = String::new();
    let mut libraries: BTreeMap<String, usize> = BTreeMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    let root = Path::new(&folder);
    if root.join("symbols").exists() {
        return Err(format!("{folder} has libraries already: give a new folder").into());
    }
    let packages = root.join("footprints/Sheet_Packages.pretty");
    std::fs::create_dir_all(&packages)?;
    // Two packages can differ only in what their names don't say, such as the leads.
    let mut written: HashMap<String, Vec<String>> = HashMap::new();
    for f in &all {
        let p = &f.part;
        // One of two pin orders: that goes into the description.
        let note = p.open.iter().find_map(|o| o.strip_prefix(ORDERS));
        let note = note.map_or(String::new(), |n| format!(". One of the pin orders:{n}"));
        let is_good = if p.open.iter().all(|o| o.starts_with(ORDERS)) {
            twice += 1;
            true
        } else if is_read_once(p) && p.pins.len() > 3 && is_elsewhere(f) {
            others += 1;
            true
        } else if is_read_once(p) && is_in_kicad(p, &by_name) {
            kicad += 1;
            true
        } else {
            false
        };
        let Some(footprint) = p.footprint.as_ref().filter(|_| is_good) else {
            left +=
                &format!("{}\t{}\t{}\t{}\n", f.sheet, p.symbol.name, p.package, p.open.join("; "));
            continue;
        };
        let first = f.group.split(" /").next().unwrap_or_default();
        let group: String =
            first.replace(['&', ','], " ").split_whitespace().collect::<Vec<_>>().join("_");
        let maker = f.maker.name();
        let library = format!("{maker}_{}", if group.is_empty() { "Other" } else { &group });
        let name = p.symbol.name.replace('/', "-");
        if !taken.insert(name.clone()) {
            continue;
        }
        sold_now += usize::from(p.is_sold);
        let same = written.entry(footprint.name.clone()).or_default();
        let at = same.iter().position(|t| *t == footprint.text).unwrap_or_else(|| {
            same.push(footprint.text.clone());
            same.len() - 1
        });
        let (mut package, mut text) = (footprint.name.clone(), footprint.text.clone());
        if at > 0 {
            package = format!("{package}_{}", at + 1);
            text = text.replace(&format!("\"{}\"", footprint.name), &format!("\"{package}\""));
        }
        let old = if p.is_listed && !p.is_sold { " (no longer made)" } else { "" };
        let made = Symbol {
            name: name.clone(),
            pins: p.pins.clone(),
            reference: String::new(),
            description: format!("{}{old}{note}", f.title)
                .trim_start_matches(". ")
                .trim()
                .to_owned(),
            keywords: [f.group.replace(" / ", " "), p.orders.join(" ")].join(" "),
            footprint: format!("Sheet_Packages:{package}"),
            datasheet: f.maker.address(&f.sheet),
            // These are in `facts.txt`.
            figures: String::new(),
            inside: p.inside,
        }
        .make()
        .map_err(|e| format!("{name}: {}", e.0))?;
        let to = root.join(format!("symbols/{library}.kicad_symdir"));
        std::fs::create_dir_all(&to)?;
        std::fs::write(to.join(format!("{name}.kicad_sym")), &made.text)?;
        std::fs::write(packages.join(format!("{package}.kicad_mod")), &text)?;
        *libraries.entry(library).or_default() += 1;
    }
    let table = |kind: &str, of: &str, names: &mut dyn Iterator<Item = (String, String)>| {
        let lines: String = names
            .map(|(n, about)| {
                format!("  (lib (name \"{n}\")(type \"KiCad\")(uri \"${{KIPRJMOD}}/{n}.{of}\")(options \"\")(descr \"{about}\"))\n")
            })
            .collect();
        format!("({kind}\n  (version 7)\n{lines})\n")
    };
    let about = |n: &String| {
        let (maker, what) = n.split_once('_').unwrap_or((n, ""));
        (n.clone(), format!("{maker}, {}: read from the data sheets", what.replace('_', " ")))
    };
    let symbols = table("sym_lib_table", "kicad_symdir", &mut libraries.keys().map(about));
    std::fs::write(root.join("symbols/sym-lib-table"), symbols)?;
    let one = ("Sheet_Packages".to_owned(), "Packages, by the sizes in data sheets".to_owned());
    let footprints = table("fp_lib_table", "pretty", &mut std::iter::once(one));
    std::fs::write(root.join("footprints/fp-lib-table"), footprints)?;
    std::fs::write(root.join("left-out.txt"), left)?;
    println!("{} parts read from {} sheets", all.len(), files.len());
    println!("{twice} without a question, {others} by another sheet, {kicad} by KiCad's symbol");
    println!("{} in the libraries, {sold_now} of them still sold: {libraries:?}", taken.len());
    Ok(())
}
