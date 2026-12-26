//! From a data sheet to parts that can be placed: symbol, footprint and body.

use crate::book;
use crate::outline::{self, Outline};
use crate::page::Page;
use crate::part::{self, Part, Sure};
use crate::standard;
use ecad_package::{Density, Form, Kind, Made, MadeSymbol, Pin, Symbol, match_pads};

/// A part that was made from a data sheet.
#[derive(Clone, PartialEq, Debug)]
pub struct Ready {
    /// Such as `HIP2100`.
    pub name: String,
    /// Such as `SOIC-8`.
    pub package: String,
    pub symbol: MadeSymbol,
    pub pins: Vec<Pin>,
    /// `None` if the sizes of its package were not found.
    pub footprint: Option<Made>,
    /// What a person has to look at. Empty if everything was read twice and agrees.
    pub open: Vec<String>,
    /// Pages with the pins and the sizes, counted from 1.
    pub pages: Vec<usize>,
}

/// Whether it looks like the name of a part: `ISL6622A`, `74HC595`, not `10-LEAD` or `2012`.
fn is_name(word: &str) -> bool {
    let digits = word.bytes().filter(u8::is_ascii_digit).count();
    let letters = word.bytes().filter(u8::is_ascii_alphabetic).count();
    let is_plain =
        word.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b"-/".contains(&b));
    (4..=20).contains(&word.len())
        && digits >= 2
        && (letters >= 2
            || letters == 1 && digits >= 3 && word.starts_with(|c: char| c.is_ascii_alphabetic()))
        && is_plain
        && !["-BIT", "-PIN", "-PORT", "-CHANNEL", "MHZ", "KHZ"].iter().any(|s| word.ends_with(s))
        && outline::family(word).is_none()
        && !["JESD", "FN", "REV", "MIL-", "RS-", "IEC", "ISO", "MO-", "TB3", "R01", "R10", "REJ"]
            .iter()
            .any(|s| word.starts_with(s))
}

fn names_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in text.split(|c: char| c.is_whitespace() || ",;()[]™®".contains(c)) {
        let w = w.trim_matches(['-', '/', '.', ':']);
        if is_name(w) && !out.iter().any(|o| o == w) {
            out.push(w.to_owned());
        }
    }
    out
}

/// The parts that the data sheet is about: from the top of its first page, or else what stands at
/// the top of most pages.
pub fn names(pages: &[Page]) -> Vec<String> {
    let all = names_of_title(pages);
    if !all.is_empty() {
        return all;
    }
    let mut seen: Vec<(String, usize)> = Vec::new();
    for page in pages {
        let top: Vec<&str> = page
            .words
            .iter()
            .filter(|w| w.turns == 0 && w.base < page.size.1 * 0.12)
            .map(|w| w.text.as_str())
            .collect();
        for name in names_in(&top.join(" ")) {
            match seen.iter_mut().find(|s| s.0 == name) {
                Some(s) => s.1 += 1,
                None => seen.push((name, 1)),
            }
        }
    }
    seen.retain(|s| s.1 * 2 >= pages.len());
    seen.into_iter().map(|s| s.0).collect()
}

fn names_of_title(pages: &[Page]) -> Vec<String> {
    let Some(page) = pages.first() else { return Vec::new() };
    let mut top: Vec<_> = page
        .words
        .iter()
        .filter(|w| w.turns == 0 && w.base < page.size.1 * 0.25 && w.size > 9.0)
        .collect();
    top.sort_by(|a, b| {
        b.size.total_cmp(&a.size).then(a.base.total_cmp(&b.base)).then(a.from.total_cmp(&b.from))
    });
    let Some(first) = top.iter().find(|w| !names_in(&w.text).is_empty()) else { return Vec::new() };
    let text: Vec<&str> =
        top.iter().filter(|w| (w.size - first.size).abs() < 0.5).map(|w| w.text.as_str()).collect();
    names_in(&text.join(" "))
}

/// Whether two names of packages can mean the same.
fn is_family(one: &str, other: &str) -> bool {
    const SAME: [&[&str]; 7] = [
        &["SOIC", "SOP", "HSOP"],
        &["QSOP", "SSOP"],
        &["MSOP", "VSSOP", "HVSSOP"],
        &["DFN", "TDFN", "WDFN", "UDFN", "ODFN", "WSON", "USON", "VSON"],
        &["QFN", "TQFN", "WQFN", "VQFN", "UQFN"],
        &["PDIP", "DIP", "CERDIP"],
        &["BGA", "LGA", "CSP"],
    ];
    let is_flat = |f: &str| f.contains("QFP");
    one == other
        || (is_flat(one) && is_flat(other))
        || SAME.iter().any(|s| s.contains(&one) && s.contains(&other))
}

/// The packages that a title such as `28 LD PDIP, SOIC` names.
fn families(package: &str) -> Vec<(&'static str, Form)> {
    let mut out: Vec<(&'static str, Form)> = Vec::new();
    for word in package.split([',', ' ', '/', '(', ')']) {
        if let Some(f) = outline::family(word)
            && !out.contains(&f)
        {
            out.push(f);
        }
    }
    out
}

/// Columns and rows of a grid of balls, and the places without one.
fn grid(pins: &[Pin]) -> (String, String) {
    let place = |number: &str| -> Option<(u32, u32)> {
        let at = number.find(|c: char| c.is_ascii_digit())?;
        let row = (0..60).find(|r| ecad_package::row_name(*r) == number[..at])?;
        Some((row, number[at..].parse().ok()?))
    };
    let all: Vec<(u32, u32)> = pins.iter().filter_map(|p| place(&p.number)).collect();
    let rows = all.iter().map(|p| p.0 + 1).max().unwrap_or(0);
    let columns = all.iter().map(|p| p.1).max().unwrap_or(0);
    let every = (0..rows).flat_map(|r| (1..=columns).map(move |c| (r, c)));
    let empty: Vec<String> = every
        .filter(|p| !all.contains(p))
        .map(|(r, c)| format!("{}{c}", ecad_package::row_name(r)))
        .collect();
    (format!("{columns} x {rows}"), empty.join(" "))
}

fn doubts(part: &Part) -> Vec<String> {
    let mut out = Vec::new();
    let mut only = |sure: Sure, what: &str| {
        let count = part.pins.iter().filter(|(p, s)| *s == sure && p.number != "EP").count();
        if count > 0 {
            out.push(format!("{count} of {} pins were only found in {what}", part.pins.len()));
        }
    };
    only(Sure::OnlyDrawing, "the drawing of the pins");
    only(Sure::OnlyTable, "the table of pins");
    for (pin, sure) in &part.pins {
        if let Sure::Differ(other) = sure {
            out.push(format!(
                "pin {} is {} in the drawing and {other} in the table",
                pin.number, pin.name
            ));
        }
    }
    let unnamed: Vec<&str> = part
        .pins
        .iter()
        .filter(|(p, _)| p.name.is_empty())
        .map(|(p, _)| p.number.as_str())
        .collect();
    if !unnamed.is_empty() {
        out.push(format!("no name for {}", unnamed.join(", ")));
    }
    out
}

fn ready(
    name: &str,
    symbol: &str,
    part: &Part,
    sizes: Option<&Outline>,
    density: Density,
) -> Option<Ready> {
    let mut pins: Vec<Pin> = part.pins.iter().map(|(p, _)| p.clone()).collect();
    let mut open = doubts(part);
    let count = pins.iter().filter(|p| p.number != "EP").count();
    let mut package = match families(&part.package)[..] {
        [(family, _), ..] => format!("{family}-{count}"),
        [] => String::new(),
    };
    let mut footprint = None;
    let mut pages = part.pages.clone();
    if let Some(o) = sizes {
        package = format!("{}-{}", o.family, o.pins);
        pages.extend((o.page > 0).then_some(o.page));
        open.extend(o.doubts.iter().map(|d| format!("{package}: {d}")));
        let answers: Vec<(&str, String)> =
            o.form.fields().iter().map(|f| (f.key, o.answer(f.key))).collect();
        // Which places of a grid have a ball follows from the pins.
        let (grid, without) = grid(&pins);
        let get = |key: &str| match (o.form, key) {
            (Form::Balls, "pins") => grid.as_str(),
            (Form::Balls, "without") => without.as_str(),
            _ => answers.iter().find(|a| a.0 == key).map_or("", |a| a.1.as_str()),
        };
        match ecad_casing::footprint(o.form, &o.family, density, get) {
            Ok(made) => {
                if o.sizes.contains_key("pad") && !pins.iter().any(|p| p.number == "EP") {
                    let same = part.metal.as_ref().and_then(|m| pins.iter().find(|p| p.name == *m));
                    let kind = same.map_or(Kind::Passive, |p| p.kind);
                    let name = part.metal.as_deref().unwrap_or("EP");
                    pins.push(Pin::with_kind("EP", name, Some(kind)));
                    if part.metal.is_none() {
                        open.push("what the metal area below connects to was not found".to_owned());
                    }
                }
                if !o.sizes.contains_key("pad") {
                    pins.retain(|p| p.number != "EP");
                }
                let lone = match_pads(&mut pins, &made);
                if !lone.pads.is_empty() || !lone.pins.is_empty() {
                    let (a, b) = (lone.pads.join(", "), lone.pins.join(", "));
                    open.push(format!("pads without a pin: {a}; pins without a pad: {b}"));
                }
                footprint = Some(made);
            }
            Err(e) => open.push(format!("{package}: {}", e.why)),
        }
    } else {
        open.push("the sizes of its package were not found".to_owned());
    }
    // A symbol names one footprint, so each package has its own.
    let symbol = Symbol {
        name: symbol.to_owned(),
        pins,
        footprint: footprint.as_ref().map(|f| f.name.clone()).unwrap_or_default(),
        ..Symbol::default()
    };
    let pins = symbol.pins.clone();
    let symbol = symbol.make().ok()?;
    Some(Ready { name: name.to_owned(), package, symbol, pins, footprint, open, pages })
}

/// All parts in a data sheet, in each of their packages.
pub fn parts(pages: &[Page], density: Density) -> Vec<Ready> {
    let names = names(pages);
    let mut sizes = outline::read(pages);
    for o in &mut sizes {
        book::check(o);
    }
    // A drawing can be a picture, but its code is known from other sheets.
    let mut codes: Vec<&str> =
        pages.iter().flat_map(|p| &p.words).map(|w| w.text.trim_matches(['(', ')', ','])).collect();
    codes.sort_unstable();
    codes.dedup();
    let is_new = |c: &&str| !sizes.iter().any(|o| o.code == *c && !o.lacks_metal());
    let more: Vec<Outline> = codes.into_iter().filter(is_new).filter_map(book::find).collect();
    sizes.retain(|o| !more.iter().any(|m| m.code == o.code));
    sizes.extend(more);
    let mut out: Vec<Ready> = Vec::new();
    for part in part::read(pages) {
        let mut mine: Vec<String> = names_in(&part.title);
        // `ISL6622ACBZ` in a title is one of the parts in the heading, `VDD33` is none.
        mine.retain(|m| names.iter().any(|n| m.starts_with(&n[..n.len().min(4)])));
        let is_named = !mine.is_empty();
        if mine.is_empty() {
            mine.clone_from(&names);
        }
        let count = part.pins.iter().filter(|(p, _)| p.number != "EP").count();
        let families = families(&part.package);
        let fits = |o: &&Outline| {
            o.pins as usize == count
                && (families.is_empty() || families.iter().any(|f| is_family(f.0, &o.family)))
                && part.sides.is_none_or(|s| {
                    let four = matches!(o.form, Form::FourSides | Form::NoLeadFour);
                    let rows = o.answer("pins");
                    let first = rows.split_once(" x ").and_then(|r| r.0.parse().ok());
                    four == (s[1] > 0) && first.is_none_or(|n: usize| n == s[0])
                })
        };
        let mut fitting: Vec<&Outline> = sizes.iter().filter(fits).collect();
        let usual: Vec<Outline> = families
            .iter()
            .filter(|f| !fitting.iter().any(|o| is_family(f.0, &o.family)))
            .filter_map(|f| standard::find(f.0, count as u32))
            .collect();
        fitting.extend(&usual);
        for name in &mine {
            let mut add = |o: Option<&Outline>| {
                let is_taken = |s: &str| out.iter().any(|q: &Ready| q.symbol.name == s);
                let mut symbol = name.clone();
                if let Some(o) = o.filter(|_| is_taken(&symbol)) {
                    symbol = format!("{name}_{}-{}", o.family, o.pins);
                    if is_taken(&symbol) {
                        // An SO of 14 pins comes in two widths.
                        let wide = o.sizes["body"][0].nominal;
                        symbol = format!("{symbol}_{}mm", (wide * 100.0).round() / 100.0);
                    }
                }
                let Some(mut r) = ready(name, &symbol, &part, o, density) else { return };
                if !is_named && names.len() > 1 {
                    r.open.push(format!(
                        "the drawing does not say which of {} it is",
                        names.join(", ")
                    ));
                }
                let is_known = |q: &Ready| {
                    let foot = |r: &Ready| r.footprint.as_ref().map(|f| f.name.clone());
                    (&q.name, &q.package, &q.pins, foot(q))
                        == (&r.name, &r.package, &r.pins, foot(&r))
                };
                if !out.iter().any(is_known) {
                    out.push(r);
                }
            };
            if fitting.is_empty() {
                add(None);
            }
            fitting.iter().for_each(|o| add(Some(o)));
        }
    }
    out
}

impl Ready {
    /// The files of the part, by their names.
    pub fn files(&self) -> Vec<(String, &str)> {
        let mut all = vec![(format!("{}.kicad_sym", self.symbol.name), self.symbol.text.as_str())];
        if let Some(f) = &self.footprint {
            all.push((format!("{}.kicad_mod", f.name), f.text.as_str()));
        }
        all
    }
}
