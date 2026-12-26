//! Packages of transistors and diodes. Their drawings have the sizes beside lines and no table, so
//! they were read by eye once, and the program looks whether the sheet says the same.

use crate::book::sizes_of;
use crate::outline::{Outline, family};
use crate::page::Page;
use std::collections::BTreeMap;

/// The codes of a drawing, the family, the leads and the sizes. `jedec` names what the drawing
/// lacks and is from the standard instead. A line that is named like its family is the standard.
const POWER: &str = include_str!("power.txt");

struct Line {
    codes: &'static str,
    family: &'static str,
    pins: u32,
    rest: &'static str,
}

fn all() -> impl Iterator<Item = Line> {
    POWER.lines().filter_map(|l| {
        let mut parts = l.splitn(4, ' ');
        let (codes, family) = (parts.next()?, parts.next()?);
        Some(Line { codes, family, pins: parts.next()?.parse().ok()?, rest: parts.next()? })
    })
}

/// What the drawing lacks.
fn lacks(l: &Line) -> Option<&'static str> {
    l.rest.split(' ').find_map(|w| w.strip_prefix("jedec="))
}

fn outline(l: &Line, code: &str) -> Option<Outline> {
    let (_, form) = family(l.family)?;
    let sizes = |l: &Line| sizes_of(l.rest.split(' ').filter(|w| !w.starts_with("jedec=")));
    let mut own = sizes(l)?;
    if let Some(key) = lacks(l) {
        let usual = all().find(|u| u.codes == l.family && u.pins == l.pins)?;
        own.insert(key, sizes(&usual)?.remove(key)?);
    }
    Some(Outline {
        family: l.family.to_owned(),
        title: code.to_owned(),
        code: code.to_owned(),
        pins: l.pins,
        form,
        letters: BTreeMap::new(),
        sizes: own,
        doubts: Vec::new(),
        page: 0,
    })
}

/// The package that stands under this code in a sheet.
pub fn find(code: &str, pages: &[Page]) -> Option<Outline> {
    let l = all().find(|l| l.codes != l.family && l.codes.split(',').any(|c| c == code))?;
    let mut out = outline(&l, code)?;
    if let Some(key) = lacks(&l) {
        let what = if key == "tab" { "the length of the tab" } else { "the length of the leads" };
        out.doubts.push(format!("{what} is not in the drawing, so that of JEDEC was taken"));
    }
    prove(&mut out, lacks(&l), pages);
    Some(out)
}

/// The package of a family with so many leads, by the standard.
pub fn usual(family: &str, pins: u32) -> Option<Outline> {
    let l = all().find(|l| l.codes == l.family && l.family == family && l.pins == pins)?;
    let mut out = outline(&l, family)?;
    let why = format!("the sheet has no sizes, so those of the standard JEDEC {family} were taken");
    out.doubts.push(why);
    Some(out)
}

/// The numbers in `6.5±0.2`, `(5.1)`, `3-1.00`, `10.4Max`.
fn numbers(text: &str) -> impl Iterator<Item = f64> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.').filter_map(|n| n.parse().ok())
}

/// Looks for the sizes on the page with the drawing. What is there too was read twice.
fn prove(o: &mut Outline, lacks: Option<&str>, pages: &[Page]) {
    let is_code = |t: &str| t.trim_matches(['(', ')', ',']) == o.code;
    let values = |p: &Page| -> Vec<f64> { p.words.iter().flat_map(|w| numbers(&w.text)).collect() };
    let wanted: Vec<(&str, [f64; 3])> = ["body", "pitch", "span", "out", "width", "tab", "pad"]
        .iter()
        .filter(|k| lacks != Some(**k))
        .filter_map(|k| Some((*k, o.sizes.get(k)?)))
        .flat_map(|(k, all)| all.iter().map(move |s| (k, [s.min, s.nominal, s.max])))
        .collect();
    let mut best: Option<(usize, usize, Vec<&str>)> = None;
    for (i, page) in pages.iter().enumerate() {
        if !page.words.iter().any(|w| is_code(&w.text)) {
            continue;
        }
        let there = values(page);
        let is_there = |v: f64| there.iter().any(|t| (t - v).abs() < 0.006);
        let out = o.sizes.get("out").map_or(0.0, |s| s[0].nominal);
        // The tab is often drawn without what stands out of the body.
        let is_there = |v: f64| is_there(v) || out > 0.0 && is_there(v - out);
        // Either the middle or both ends stand there.
        let lone: Vec<&str> = wanted
            .iter()
            .filter(|(_, [a, n, b])| !is_there(*n) && !(is_there(*a) && is_there(*b)))
            .map(|(k, _)| *k)
            .collect();
        if best.as_ref().is_none_or(|b| lone.len() < b.1) {
            best = Some((i + 1, lone.len(), lone));
        }
    }
    let Some((page, count, lone)) = best else { return };
    o.page = page;
    let read = wanted.len() - count;
    // The whole length is often left out, because its parts stand there.
    let is_sum = lone.iter().all(|k| *k == "span");
    if read * 2 < wanted.len() {
        o.doubts.push(format!("the drawing of {} is a picture, read by eye only", o.code));
    } else if !is_sum {
        o.doubts.push(format!("{} not found in the sheet for {}", lone.join(", "), o.code));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Word;
    use ecad_package::{Density, Form};

    fn page(text: &[&str]) -> Page {
        let word = |t: &&str| Word {
            text: (*t).to_owned(),
            from: 0.0,
            to: 10.0,
            base: 10.0,
            size: 10.0,
            turns: 0,
            has_bar: false,
        };
        Page { words: text.iter().map(word).collect(), ..Page::default() }
    }

    #[test]
    fn every_line_makes_a_footprint() {
        for l in all() {
            let code = l.codes.split(',').next().unwrap();
            let o = outline(&l, code).unwrap_or_else(|| panic!("{code}"));
            let made = o.form.footprint(&o.family, Density::default(), |_| "");
            assert!(made.is_err(), "without answers there is none");
            let answers: Vec<(&str, String)> =
                o.form.fields().iter().map(|f| (f.key, o.answer(f.key))).collect();
            let get = |k: &str| answers.iter().find(|a| a.0 == k).map_or("", |a| a.1.as_str());
            let made = o.form.footprint(&o.family, Density::default(), get);
            let made = made.unwrap_or_else(|e| panic!("{code}: {}", e.why));
            let is_split = l.family == "SOT-223" || o.form == Form::Joined;
            let count = l.pins + u32::from(is_split);
            assert_eq!(made.pads.len() as u32, count, "{code}");
        }
    }

    #[test]
    fn the_sheet_has_to_say_the_same() {
        let all = ["(MP-25ZP)", "10.0±0.3", "7.88", "8.0", "1.35±0.3", "9.15±0.3", "15.25±0.5"];
        let more = ["0.75±0.2", "2.54"];
        let o = find("MP-25ZP", &[page(&[&all[..], &more].concat())]).unwrap();
        assert_eq!((o.doubts.len(), o.page), (0, 1), "{:?}", o.doubts);
        let o = find("MP-25ZP", &[page(&[&all[..], &["2.54"]].concat())]).unwrap();
        assert_eq!(o.doubts, ["width not found in the sheet for MP-25ZP"]);
        let o = find("MP-25ZP", &[page(&["(MP-25ZP)"])]).unwrap();
        assert!(o.doubts[0].contains("read by eye only"));
        assert!(find("TO-252", &[]).is_none());
        assert!(usual("TO-252", 3).is_some());
    }
}
