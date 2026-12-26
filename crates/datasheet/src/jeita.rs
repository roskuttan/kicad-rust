//! Drawings of packages the way Japanese makers print them: a code such as
//! `P-SOP14-3.95x8.65-1.27` above, and a column of letters with their sizes at the right.
//! Several of them share a page. The code repeats the main sizes, so it checks the letters.

use crate::outline::{self, Limit, Outline};
use crate::page::{Page, Word};
use ecad_package::{Form, Size};
use std::collections::BTreeMap;

/// What a code says about its package.
#[derive(Clone, PartialEq, Debug)]
pub struct Code {
    pub family: &'static str,
    pub form: Form,
    pub pins: u32,
    /// Across and along, in millimetres.
    pub body: [f64; 2],
    pub pitch: f64,
}

/// Reads `P-HWQFN048-7x7-0.50`.
pub fn code(text: &str) -> Option<Code> {
    let mut parts = text.strip_prefix("P-")?.split('-');
    let kind = parts.next()?;
    let stem = kind.trim_end_matches(|c: char| c.is_ascii_digit());
    let (family, form) = outline::family(stem)?;
    let (a, b) = parts.next()?.split_once('x')?;
    Some(Code {
        family,
        form,
        pins: kind[stem.len()..].parse().ok()?,
        body: [a.parse().ok()?, b.parse().ok()?],
        pitch: parts.next()?.parse().ok()?,
    })
}

/// The letters and their sizes below a heading `Reference Symbol`.
fn letters(words: &[&Word], head: &Word) -> BTreeMap<String, Size> {
    let near = |w: &&&Word| {
        (head.from..head.from + 110.0).contains(&w.from)
            && (-4.0..16.0).contains(&(w.base - head.base))
    };
    let mut columns: Vec<(f64, Limit)> = Vec::new();
    for w in words.iter().filter(near) {
        if let Some(l) = outline::limit(&w.text) {
            columns.push(((w.from + w.to) / 2.0, l));
        }
    }
    let mut out = BTreeMap::new();
    let Some(first) = columns.iter().map(|c| c.0).min_by(f64::total_cmp) else { return out };
    let is_name =
        |w: &&&Word| w.base > head.base + 8.0 && w.from > head.from - 4.0 && w.to < first - 6.0;
    // The small letter behind stands a little lower.
    let names: Vec<&Word> = words.iter().filter(is_name).copied().collect();
    let mut last = head.base + 8.0;
    for big in names.iter().filter(|w| {
        !names.iter().any(|o| {
            o.to <= w.from + 0.5 && w.from - o.to < 3.0 && (0.0..3.0).contains(&(w.base - o.base))
        })
    }) {
        if big.base - last > 30.0 {
            break;
        }
        last = big.base;
        let mut name = big.text.clone();
        for small in &names {
            if (-0.5..3.0).contains(&(small.from - big.to))
                && (0.0..3.0).contains(&(small.base - big.base))
            {
                name.push_str(&small.text);
            }
        }
        let find = |limit: Limit| {
            let (at, _) = columns.iter().find(|c| c.1 == limit)?;
            let w = words.iter().find(|w| {
                (w.base - big.base).abs() < 2.0 && w.from - 1.0 < *at && *at < w.to + 1.0
            })?;
            outline::number(&w.text)
        };
        if let Some(size) =
            outline::size(&name, find(Limit::Min), find(Limit::Nominal), find(Limit::Max))
        {
            out.entry(name).or_insert(size);
        }
    }
    // Here `E` is always the body, and `HE` goes from tip to tip.
    if let (Some(d), Some(e)) = (out.get("HD").copied(), out.get("HE").copied()) {
        let body = (out.get("D").copied(), out.get("E").copied());
        if let (Some(d1), Some(e1)) = body {
            out.extend([("D1", d1), ("E1", e1), ("D", d), ("E", e)].map(|(k, s)| (k.into(), s)));
        }
    }
    out
}

/// All packages on a page that are drawn like this.
pub fn read(page: &Page, number: usize) -> Vec<Outline> {
    let words: Vec<&Word> = page.words.iter().filter(|w| w.turns == 0).collect();
    let mut out = Vec::new();
    let mut heads: Vec<&&Word> = words.iter().filter(|w| w.text == "Reference").collect();
    heads.sort_by(|a, b| a.base.total_cmp(&b.base));
    for head in heads {
        let above = words.iter().filter(|w| w.base < head.base);
        let Some((title, code)) = above
            .filter_map(|w| Some((w, code(&w.text)?)))
            .max_by(|a, b| a.0.base.total_cmp(&b.0.base))
        else {
            continue;
        };
        let letters = letters(&words, head);
        let Some((sizes, mut doubts)) =
            outline::meaning(code.family, code.form, code.pins, &letters)
        else {
            continue;
        };
        let is_near = |s: &Size, v: f64| s.min - 0.1 <= v && v <= s.max + 0.1;
        let body = &sizes["body"];
        let [a, b] = code.body;
        let fits = (is_near(&body[0], a) && is_near(&body[1], b))
            || (is_near(&body[0], b) && is_near(&body[1], a));
        if !fits || !is_near(&sizes["pitch"][0], code.pitch) {
            doubts.push(format!("the sizes are not those in its code {}", title.text));
        }
        out.push(Outline {
            family: code.family.to_owned(),
            title: title.text.clone(),
            pins: code.pins,
            form: code.form,
            letters,
            sizes,
            doubts,
            page: number,
        });
    }
    out
}
