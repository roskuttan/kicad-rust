//! The connections of transistors and diodes. Their sheets have no table of pins, only a few lines
//! beside a picture of the part: `1. Gate`, `2, 4 Drain`, `5, 6, 7, 8 Source`.

use crate::page::{Page, Word};
use crate::part::{Part, Sure};
use ecad_package::{Inside, Pin};
use std::collections::BTreeMap;

/// The name of a line that tells of something else.
const OTHER: &str = "?";

/// Numbers and the connection that stands behind them.
#[derive(Clone, PartialEq, Debug)]
struct Entry {
    numbers: Vec<u32>,
    /// Short: `G`, `D1`, `T2`. Empty for a metal area without a name.
    name: String,
    at: (f64, f64),
    size: f64,
}

/// Words of a line that are numbers of pins: `1`, `2.`, `3,`, `1,2,3`, `(4)`.
fn numbers(text: &str) -> Option<Vec<u32>> {
    let text = text.trim_matches(|c: char| "()[]<>:;.,".contains(c));
    // Numbers in circles. The font of old Mitsubishi sheets has them at the keys q, w, e, r.
    let mut letters = text.chars();
    if let (Some(c), None) = (letters.next(), letters.next()) {
        let ring = "①②③④⑤⑥⑦⑧".chars().position(|r| r == c);
        if let Some(i) = ring.or_else(|| "qwertyui".chars().position(|k| k == c)) {
            return Some(vec![i as u32 + 1]);
        }
    }
    let all: Option<Vec<u32>> = text.split(',').map(|n| n.trim().parse().ok()).collect();
    all.filter(|a| !a.is_empty() && a.iter().all(|n| (1..=16).contains(n)))
}

/// The short name of a connection, with the number of its transistor if it has one.
fn short(word: &str) -> Option<String> {
    let word = word.trim_matches(|c: char| "()[]<>:;.,".contains(c)).to_lowercase();
    let start = word.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = &word[start.len()..];
    let name = match start {
        "gate" => "G",
        // A slip of the pen in some sheets.
        "drain" | "darin" => "D",
        "source" => "S",
        "base" => "B",
        "emitter" => "E",
        "collector" => "C",
        "anode" => "A",
        "cathode" | "kathode" => "K",
        "t" | "mt" if !number.is_empty() => "T",
        _ => return None,
    };
    (number.len() < 2).then(|| format!("{name}{number}"))
}

/// All lines of a page of the kind `1. Gate`.
fn entries(page: &Page) -> Vec<Entry> {
    let mut words: Vec<Word> = Vec::new();
    for w in page.words.iter().filter(|w| w.turns == 0) {
        // `1.Gate` is one word.
        let digits = w.text.find(|c: char| !"0123456789., ".contains(c)).unwrap_or(0);
        let is_two = digits > 0 && w.text.is_char_boundary(digits);
        let (a, b) = w.text.split_at(if is_two { digits } else { 0 });
        if is_two
            && numbers(a).is_some()
            && short(b.split(['(', ' ']).next().unwrap_or("")).is_some()
            || is_two && b.to_lowercase().starts_with("fin")
        {
            let part = digits as f64 / w.text.chars().count() as f64;
            let middle = w.from + part * (w.to - w.from);
            words.push(Word { text: a.to_owned(), to: middle, ..w.clone() });
            words.push(Word { text: b.to_owned(), from: middle, ..w.clone() });
        } else {
            words.push(w.clone());
        }
    }
    words.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut lines: Vec<Vec<Word>> = Vec::new();
    for w in words {
        match lines.last_mut() {
            Some(l) if w.base - l[0].base < 0.3 * w.size => l.push(w),
            _ => lines.push(vec![w]),
        }
    }
    lines.iter_mut().for_each(|l| l.sort_by(|a, b| a.from.total_cmp(&b.from)));
    let words = lines.concat();
    let mut out = Vec::new();
    let mut open: Vec<u32> = Vec::new();
    let mut last: Option<&Word> = None;
    let mut i = 0;
    while let Some(w) = words.get(i) {
        let is_near = |a: &Word, b: &Word, most: f64| {
            (a.base - b.base).abs() < 0.3 * a.size.max(b.size)
                && (-0.5..most).contains(&((b.from - a.to) / a.size.max(1.0)))
        };
        i += 1;
        if let Some(n) = numbers(&w.text) {
            if !last.is_some_and(|l| is_near(l, w, 1.5)) {
                open.clear();
            }
            open.extend(n);
            last = Some(w);
            continue;
        }
        let before = std::mem::take(&mut open);
        let is_after = last.take().is_some_and(|l| is_near(l, w, 6.0));
        if before.is_empty() || !is_after {
            continue;
        }
        // The rest of the phrase: `Fin (Drain)`, `Gate1 (G1)`, `T1 Terminal`, `Gate 2`.
        let mut rest: Vec<&str> = Vec::new();
        let mut end = w;
        while let Some(next) = words.get(i).filter(|n| is_near(end, n, 0.6)) {
            rest.push(&next.text);
            (end, i) = (next, i + 1);
        }
        let text = [&[w.text.as_str()][..], &rest].concat().join(" ");
        let name = named(&text).unwrap_or_else(|| OTHER.to_owned());
        let at = (w.from, w.base);
        out.push(Entry { numbers: before, name, at, size: w.size });
    }
    out
}

/// `D` for `Fin (Drain)`, `G1` for `Gate 1` and `Gate1 (G1)`. `None` for `Gate charge`.
fn named(text: &str) -> Option<String> {
    let spaced = text.replace(|c: char| !c.is_alphanumeric() && c != '-', " ");
    let mut words = spaced.split_whitespace().peekable();
    let first = words.next()?;
    let is_metal = ["fin", "tab", "case", "flange"].contains(&&*first.to_lowercase());
    let mut name =
        if is_metal { words.next().map_or(Some(String::new()), short)? } else { short(first)? };
    for word in words {
        let lower = word.to_lowercase();
        let is_number = lower.len() == 1 && "123456".contains(&lower);
        if is_number && name.len() == 1 {
            name += &lower;
        } else if !(["terminal", "electrode", "fin", "tab", "flange", "common"].contains(&&*lower)
            || lower.eq_ignore_ascii_case(&name)
            || short(word).is_some_and(|s| s == name))
        {
            return None;
        }
    }
    Some(name)
}

/// Lines that belong to one picture: they start at one height below each other, or their numbers
/// go on from 1 without one that is there twice.
fn legends(page: &Page) -> Vec<BTreeMap<u32, String>> {
    let all = entries(page);
    let mut groups: Vec<Vec<&Entry>> = Vec::new();
    for e in &all {
        let is_near = |g: &&mut Vec<&Entry>| {
            let l = g[g.len() - 1];
            (l.at.0 - e.at.0).abs() < 0.4 * e.size
                && (0.0..5.0 * e.size).contains(&(e.at.1 - l.at.1))
        };
        match groups.iter_mut().find(is_near) {
            Some(g) => g.push(e),
            None => groups.push(vec![e]),
        }
    }
    // `1. Anode`, `2. Cathode`, `3. GND`: a part with more inside.
    let has_more = groups.iter().any(|g| {
        g.windows(2).any(|w| {
            let next = w[0].numbers.last().map(|n| n + 1);
            next.is_some_and(|n| w[1].numbers.contains(&n))
                && (w[0].name == OTHER) != (w[1].name == OTHER)
        })
    });
    if has_more {
        return Vec::new();
    }
    let own: Vec<&Entry> = all.iter().filter(|e| e.name != OTHER).collect();
    let mut out: Vec<BTreeMap<u32, String>> = Vec::new();
    for group in groups.iter().map(|g| &g[..]).chain([&own[..]]) {
        let Some(found) = whole(group) else { continue };
        if !out.contains(&found) {
            out.push(found);
        }
    }
    out
}

/// All pins from 1 on with their names, if none is missing and none has two.
fn whole(group: &[&Entry]) -> Option<BTreeMap<u32, String>> {
    if group.iter().any(|e| e.name == OTHER) {
        return None;
    }
    let mut pins: BTreeMap<u32, String> = BTreeMap::new();
    for e in group {
        for n in &e.numbers {
            let old = pins.entry(*n).or_insert_with(|| e.name.clone());
            if old.is_empty() {
                old.clone_from(&e.name);
            }
            if !e.name.is_empty() && *old != e.name {
                return None;
            }
        }
    }
    let count = pins.len();
    (count > 1 && pins.keys().copied().eq(1..=count as u32) && pins.values().all(|n| !n.is_empty()))
        .then_some(pins)
}

/// Orders of the connections that whole families of packages share. What is read twice as it is
/// usual is right; another order is possible, but one has to look.
const USUAL: &[&[&str]] = &[
    // TO-220, TO-247, TO-252, TO-263, SOT-223, SOT-89: the middle lead is joined to the metal.
    &["G", "D", "S"],
    &["G", "D", "S", "D"],
    &["G", "C", "E"],
    &["G", "C", "E", "C"],
    &["B", "C", "E"],
    &["B", "C", "E", "C"],
    &["E", "C", "B"],
    &["E", "C", "B", "C"],
    &["K", "A", "G"],
    &["K", "A", "G", "A"],
    &["T1", "T2", "G"],
    &["T1", "T2", "G", "T2"],
    &["A", "K", "A"],
    &["A", "K", "A", "K"],
    // SOT-23 and smaller.
    &["G", "S", "D"],
    &["B", "E", "C"],
    // Two leads: the bar is at the first. Pairs of diodes in SOT-23.
    &["K", "A"],
    &["A1", "A2", "K"],
    &["K1", "K2", "A"],
    // SO-8 and the flat packages of its size.
    &["S", "S", "S", "G", "D", "D", "D", "D"],
    &["S1", "G1", "S2", "G2", "D2", "D2", "D1", "D1"],
    // TSSOP-8, and TO-263 with seven leads.
    &["D", "S", "S", "G", "D", "S", "S", "D"],
    &["G", "S", "S", "D", "S", "S", "S", "D"],
    &["G", "D", "S", "S", "S", "S", "S", "D"],
    // SC-88 and SOT-363.
    &["S1", "G1", "D2", "S2", "G2", "D1"],
    &["E1", "B1", "C2", "E2", "B2", "C1"],
];

/// What the head of the sheet says it is.
struct Head {
    /// What its lines tell of, the most telling first. A MOSFET has a diode inside too.
    inside: Vec<Inside>,
    /// It is a transistor or a diode of some kind.
    is_lone: bool,
    /// `Single diode`: two leads of one name are joined inside.
    is_single: bool,
}

fn head(pages: &[Page]) -> Head {
    let mut out = Head { inside: Vec::new(), is_lone: false, is_single: false };
    let mut is_light = false;
    // Before the first page there can be news about the maker.
    for page in pages.iter().filter(|p| p.words.len() > 5).take(8) {
        let phrases = crate::pinout::phrases(page, &[]);
        let top = page.size.1 * 0.45;
        // Large letters say it best, and what stands higher.
        let mut lines: Vec<&Word> =
            phrases.iter().filter(|w| w.turns == 0 && w.base < top && w.text.len() < 90).collect();
        lines.sort_by(|a, b| b.size.total_cmp(&a.size).then(a.base.total_cmp(&b.base)));
        for line in lines {
            let text = line.text.to_lowercase();
            let is = |w: &&str| text.contains(w);
            out.is_single |= text.contains("single diode");
            out.is_lone |=
                ["transistor", "mosfet", "mos fet", "diode", "thyristor", "triac", "igbt"]
                    .iter()
                    .any(is);
            is_light |= ["photocoupler", "optocoupler", "photo coupler"].iter().any(is);
            out.inside.extend(Inside::of_words(&line.text));
        }
        // Some leave more room between the words.
        let wide = crate::outline::lines(page);
        let wide = wide.iter().filter(|(y, t)| *y < top && t.len() < 90);
        out.inside.extend(wide.filter_map(|(_, t)| Inside::of_words(t)));
        if !out.inside.is_empty() {
            break;
        }
    }
    // `SJ MOS FET` says nothing of its channel, but the sign of its voltage does.
    out.inside.extend(pages.iter().find_map(channel));
    if is_light {
        out.inside.clear();
    }
    out
}

/// A drain is above the source in an N-channel MOSFET, and below it in the other kind.
fn channel(page: &Page) -> Option<Inside> {
    for name in page.words.iter().filter(|w| w.text == "VDSS" || w.text == "VDS") {
        let mut line: Vec<&Word> = page
            .words
            .iter()
            .filter(|w| {
                w.turns == 0 && (w.base - name.base).abs() < 0.4 * w.size && w.from > name.to
            })
            .collect();
        line.sort_by(|a, b| a.from.total_cmp(&b.from));
        let is_volts = |w: &&Word| w.text == "V";
        let (Some(first), true) = (line.first(), line.iter().any(|w| is_volts(&w))) else {
            continue;
        };
        let text = first.text.replace(['\u{2212}', '\u{2013}'], "-");
        if let Ok(volts) = text.parse::<f64>().map(|v| v as i64)
            && volts != 0
        {
            return Some(Inside::Mosfet { is_p: volts < 0 });
        }
    }
    None
}

/// The lines of this kind on a page, to look into a sheet.
pub fn show(page: &Page) -> Vec<String> {
    entries(page).iter().map(|e| format!("{:?} {} at {:?}", e.numbers, e.name, e.at)).collect()
}

/// The parts that a sheet tells of in this way.
pub(crate) fn read(pages: &[Page]) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let head = head(pages);
    if !head.is_lone && head.inside.is_empty() {
        return out;
    }
    for (i, page) in pages.iter().enumerate() {
        for mut pins in legends(page) {
            let is_diode = pins.values().all(|n| n == "A" || n == "K");
            if is_diode && pins.len() == 3 && !head.is_single {
                // Two diodes that share a lead.
                for name in ["A", "K"] {
                    let mut own: Vec<_> = pins.values_mut().filter(|n| *n == name).collect();
                    if own.len() == 2 {
                        own.iter_mut().zip(1..).for_each(|(n, i)| n.push_str(&format!("{i}")));
                    }
                }
            }
            let names: Vec<&str> = pins.values().map(String::as_str).collect();
            let sure = if USUAL.contains(&&names[..]) { Sure::Named } else { Sure::OnlyDrawing };
            let pins: Vec<(Pin, Sure)> = pins
                .iter()
                .map(|(n, name)| (Pin::with_kind(&n.to_string(), name, None), sure.clone()))
                .collect();
            let own: Vec<Pin> = pins.iter().map(|p| p.0.clone()).collect();
            if let Some(same) = out.iter_mut().find(|p| p.pins == pins) {
                same.pages.push(i + 1);
                continue;
            }
            out.push(Part {
                package: String::new(),
                title: String::new(),
                pins,
                sides: None,
                pages: vec![i + 1],
                metal: None,
                inside: head.inside.iter().copied().find(|s| s.fits(&own)),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(lines: &[(f64, f64, &str)]) -> Page {
        let words = lines.iter().flat_map(|(x, y, text)| {
            let mut at = *x;
            text.split_whitespace()
                .map(|t| {
                    let to = at + 5.0 * t.chars().count() as f64;
                    let word = Word {
                        text: t.to_owned(),
                        from: at,
                        to,
                        base: *y,
                        size: 10.0,
                        turns: 0,
                        has_bar: false,
                    };
                    at = to + 3.0;
                    word
                })
                .collect::<Vec<_>>()
        });
        Page { size: (600.0, 800.0), words: words.collect(), ..Page::default() }
    }

    fn names(lines: &[(f64, f64, &str)]) -> Vec<String> {
        let all = legends(&page(lines));
        all.iter().map(|l| l.values().cloned().collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn lines_beside_the_picture() {
        let one = [(300.0, 100.0, "1.Gate"), (300.0, 112.0, "2.Drain"), (300.0, 124.0, "3.Source")];
        assert_eq!(names(&one), ["G D S"]);
        let fin = [&one[..], &[(300.0, 136.0, "4.Fin (Drain)")]].concat();
        assert_eq!(names(&fin), ["G D S D"]);
        let many = [
            (300.0, 100.0, "1, 2, 3"),
            (350.0, 100.0, "Source"),
            (300.0, 112.0, "4"),
            (350.0, 112.0, "Gate"),
            (300.0, 124.0, "5, 6, 7, 8"),
            (350.0, 124.0, "Darin"),
        ];
        assert_eq!(names(&many), ["S S S G D D D D"]);
        let triac = [
            (300.0, 100.0, "1. T1 Terminal"),
            (300.0, 112.0, "2. T2 Terminal"),
            (300.0, 124.0, "3. Gate Terminal"),
        ];
        assert_eq!(names(&triac), ["T1 T2 G"]);
    }

    #[test]
    fn other_text_is_left_alone() {
        assert!(
            names(&[(50.0, 50.0, "TEST CIRCUIT 3 GATE CHARGE"), (50.0, 90.0, "2 Drain")])
                .is_empty()
        );
        // One is missing, or one is there twice.
        assert!(names(&[(50.0, 50.0, "1. Gate"), (50.0, 62.0, "3. Source")]).is_empty());
        assert!(
            names(&[(50.0, 50.0, "1. Gate"), (200.0, 50.0, "1. Drain"), (50.0, 62.0, "2. Source")])
                .iter()
                .all(|n| n == "G S")
        );
    }
}
