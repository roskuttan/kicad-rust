//! Packages by the maker's code. The same code always means the same package, so what many data
//! sheets say about one can be compared, and used where a sheet has only a picture of it.

use crate::jeita::{Code, own_code};
use crate::outline::{Outline, family};
use ecad_package::Size;
use std::collections::BTreeMap;

/// Written by the example `book`.
const BOOK: &str = include_str!("book.txt");

/// Read by eye, because the letters in these drawings are only lines. Where it says 2, the standard
/// JEDEC MS-026 has the same sizes. The others wait for the maker's list to confirm them.
const SEEN: &str = include_str!("seen.txt");

const KEYS: [&str; 18] = [
    "body", "span", "between", "pitch", "width", "lead", "thick", "gap", "height", "pad", "ball",
    "out", "tab", "behind", "without", "joined", "first", "turned",
];

/// A line: the code, how many sheets say the same, the pins, and the sizes.
pub fn write(o: &Outline, sheets: usize) -> String {
    let mut out = format!("{} {sheets}", o.code);
    for (key, all) in &o.sizes {
        let one = |s: &Size| {
            if s.min == s.max {
                format!("{}", s.nominal)
            } else {
                format!("{}~{}~{}", round(s.min), round(s.nominal), round(s.max))
            }
        };
        out += &format!(" {key}={}", all.iter().map(one).collect::<Vec<_>>().join("x"));
    }
    out
}

fn round(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

fn size(text: &str) -> Option<Size> {
    let all: Vec<f64> = text.split('~').map(str::parse).collect::<Result<_, _>>().ok()?;
    match all[..] {
        [v] => Some(Size::exact(v)),
        [min, nominal, max] => Some(Size::new(min, nominal, max)),
        _ => None,
    }
}

/// Reads `body=4x4 pitch=0.5`.
pub(crate) fn sizes_of<'a>(
    words: impl Iterator<Item = &'a str>,
) -> Option<BTreeMap<&'static str, Vec<Size>>> {
    words
        .map(|w| {
            let (key, all) = w.split_once('=')?;
            let key = KEYS.iter().find(|k| **k == key)?;
            Some((*key, all.split('x').map(size).collect::<Option<Vec<_>>>()?))
        })
        .collect()
}

fn read(line: &str) -> Option<Outline> {
    let mut words = line.split_whitespace();
    let code = words.next()?;
    let sheets: usize = words.next()?.parse().ok()?;
    let mut kind = own_code(code);
    let mut rest = Vec::new();
    for w in words {
        // Other codes don't say what kind they are.
        if let Some(all) = w.strip_prefix("kind=") {
            let (family, form) = family(all)?;
            let pins = code.trim_start_matches(char::is_alphabetic).split('.').next()?;
            let pins = pins.parse().ok()?;
            kind = Some(Code { family, form, pins, body: None, pitch: None });
        } else {
            rest.push(w);
        }
    }
    let (kind, sizes) = (kind?, sizes_of(rest.into_iter())?);
    let doubts = if sheets > 1 {
        Vec::new()
    } else {
        vec![format!("the sizes of {code} are from one other data sheet")]
    };
    Some(Outline {
        family: kind.family.to_owned(),
        title: code.to_owned(),
        code: code.to_owned(),
        pins: kind.pins,
        form: kind.form,
        letters: BTreeMap::new(),
        sizes,
        doubts,
        page: 0,
    })
}

/// Codes that the maker used before, and the new ones, as the drawings of packages name both.
const FORMER: &str = include_str!("former.txt");

/// The package with this code, if a data sheet told its sizes before. `V` at the end of an old code
/// only means that it has no lead.
pub fn find(code: &str) -> Option<Outline> {
    let bare = |c: &'static str| c.trim_end_matches('V');
    let old = FORMER.lines().filter_map(|l| l.split_once(' '));
    let new = old.clone().find(|o| o.0 == code);
    let new = new.or_else(|| old.clone().find(|o| code.contains('-') && bare(o.0) == code));
    let code = new.map_or(code, |n| n.1);
    BOOK.lines().chain(SEEN.lines()).find(|l| l.split(' ').next() == Some(code)).and_then(read)
}

/// Compares a package with what other sheets say about the same code.
pub fn check(o: &mut Outline) {
    let Some(known) = find(&o.code) else { return };
    let near = |a: &Size, b: &Size| {
        [a.min - b.min, a.nominal - b.nominal, a.max - b.max].iter().all(|d| d.abs() < 0.02)
    };
    for (key, all) in &known.sizes {
        let Some(mine) = o.sizes.get(key) else { continue };
        if !mine.iter().zip(all).all(|(a, b)| near(a, b)) {
            let (a, b) = (o.answer(key), known.answer(key));
            o.doubts.push(format!("{key} is {a}, but {b} in other data sheets of {}", o.code));
        }
    }
}
