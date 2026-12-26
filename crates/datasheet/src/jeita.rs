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
    pub body: Option<[f64; 2]>,
    pub pitch: Option<f64>,
}

/// Reads `P-HWQFN048-7x7-0.50`.
pub fn code(text: &str) -> Option<Code> {
    let mut parts = text.strip_prefix("P-")?.split('-');
    let kind = parts.next()?;
    let stem = kind.trim_end_matches(|c: char| c.is_ascii_digit());
    let (family, form) = outline::family(stem)?;
    let body = parts
        .next()?
        .split_once(['x', 'X', '×'])
        .and_then(|(a, b)| Some([a.parse().ok()?, b.parse().ok()?]));
    let pins = kind[stem.len()..].parse().ok()?;
    Some(Code { family, form, pins, body, pitch: parts.next()?.parse().ok() })
}

/// Reads the maker's own `PLQP0064KB-C`. The same code always means the same package.
pub fn own_code(text: &str) -> Option<Code> {
    let is_like = text.is_ascii()
        && text.len() == 12
        && text.starts_with('P')
        && text[4..8].bytes().all(|b| b.is_ascii_digit())
        && text[8..10].bytes().all(|b| b.is_ascii_uppercase())
        && text.as_bytes()[10] == b'-';
    if !is_like {
        return None;
    }
    let (family, form) = match &text[2..4] {
        "QP" => ("QFP", Form::FourSides),
        "QN" => ("QFN", Form::NoLeadFour),
        "SN" => ("DFN", Form::NoLeadTwo),
        "BG" => ("BGA", Form::Balls),
        "LG" => ("LGA", Form::Balls),
        "DP" => ("DIP", Form::Through),
        "SP" => match text.as_bytes()[1] {
            b'T' => ("TSSOP", Form::TwoSides),
            b'L' => ("SSOP", Form::TwoSides),
            _ => ("SOP", Form::TwoSides),
        },
        _ => return None,
    };
    Some(Code { family, form, pins: text[4..8].parse().ok()?, body: None, pitch: None })
}

/// The pitch that the maker's own code gives with the letter after the number of pins. So it is in
/// all 795 codes of 400 of its sheets that have the whole code beside them.
pub fn own_pitch(text: &str) -> Option<f64> {
    own_code(text)?;
    Some(match text.as_bytes()[8] {
        b'A' => 2.54,
        b'B' => 1.778,
        b'G' => 0.8,
        b'J' => 0.65,
        b'K' => 0.5,
        b'L' => 0.4,
        _ => return None,
    })
}

/// The letters and their sizes below a heading `Min Nom Max`, of which this is the last word.
fn letters(words: &[&Word], head: &Word) -> BTreeMap<String, Size> {
    let near = |w: &&&Word| {
        (head.from - 100.0..head.to).contains(&w.from) && (w.base - head.base).abs() < 2.0
    };
    let mut columns: Vec<(f64, Limit)> = Vec::new();
    for w in words.iter().filter(near) {
        if let Some(l) = outline::limit(&w.text) {
            columns.push(((w.from + w.to) / 2.0, l));
        }
    }
    let mut out = BTreeMap::new();
    let Some(first) = columns.iter().map(|c| c.0).min_by(f64::total_cmp) else { return out };
    if columns.len() < 2 {
        return out;
    }
    let is_name =
        |w: &&&Word| w.base > head.base + 4.0 && w.from > first - 60.0 && w.to < first - 5.0;
    let mut names: Vec<&Word> = words.iter().filter(is_name).copied().collect();
    names.sort_by(|a, b| a.base.total_cmp(&b.base));
    // The small letter behind stands a little lower.
    let is_small = |w: &Word| {
        names.iter().any(|o| {
            o.to <= w.from + 1.2
                && w.from - o.to < 3.0
                && (0.0..3.0).contains(&(w.base - o.base))
                && w.size <= o.size
        })
    };
    let mut last = head.base + 4.0;
    for big in names.iter().filter(|w| !is_small(w)) {
        if big.base - last > 32.0 {
            break;
        }
        last = big.base;
        let mut name = big.text.clone();
        for small in &names {
            if (-1.2..3.0).contains(&(small.from - big.to))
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
        let mut limits = [find(Limit::Min), find(Limit::Nominal), find(Limit::Max)];
        if limits == [None; 3] {
            // `5.00 BSC` over all columns.
            let beside = |w: &&&Word| {
                (w.base - big.base).abs() < 2.0 && (first - 10.0..head.to).contains(&w.from)
            };
            limits[1] = words.iter().filter(beside).find_map(|w| outline::number(&w.text));
        }
        if let Some(size) = outline::size(&name, limits[0], limits[1], limits[2]) {
            out.entry(name).or_insert(size);
        }
    }
    usual(out)
}

/// Here `E` is always the body, and `HE` goes from tip to tip.
fn usual(mut out: BTreeMap<String, Size>) -> BTreeMap<String, Size> {
    if let (Some(d), Some(e)) = (out.get("HD").copied(), out.get("HE").copied())
        && let (Some(d1), Some(e1)) = (out.get("D").copied(), out.get("E").copied())
    {
        out.extend([("D1", d1), ("E1", e1), ("D", d), ("E", e)].map(|(k, s)| (k.into(), s)));
    }
    out
}

/// Reads `10.00±0.10`, `1.60 MAX.` or `0.24` with `+0.08` and `-0.07` behind it.
fn written(name: &str, words: &[&&Word]) -> Option<Size> {
    let mut words = words.to_vec();
    words.sort_by(|a, b| a.from.total_cmp(&b.from));
    // Signs often stand without a space before them.
    let mut text = String::new();
    for c in words.iter().flat_map(|w| w.text.chars().chain([' '])) {
        if "+-±\u{2212}\u{2013}".contains(c) {
            text.push(' ');
        }
        text.push(c);
    }
    let parts: Vec<&str> = text.split_whitespace().collect();
    let value: f64 =
        parts.iter().find(|t| t.starts_with(|c: char| c.is_ascii_digit()))?.parse().ok()?;
    let more = |signs: &[char]| parts.iter().find_map(|t| t.strip_prefix(signs)?.parse().ok());
    let around: Option<f64> = more(&['±']);
    let up = more(&['+']).or(around);
    let low = more(&['-', '\u{2212}', '\u{2013}']).or(around);
    if let (Some(up), Some(low)) = (up, low) {
        return outline::size(name, Some(value - low), Some(value), Some(value + up));
    }
    match parts.iter().find_map(|t| outline::limit(t)) {
        Some(Limit::Max) => outline::size(name, None, None, Some(value)),
        Some(Limit::Min) => outline::size(name, Some(value), None, None),
        _ => outline::size(name, None, Some(value), None),
    }
}

/// The letters and their sizes below a heading `ITEM DIMENSIONS`, of which this is the last word.
fn items(words: &[&Word], head: &Word) -> BTreeMap<String, Size> {
    let mut out = BTreeMap::new();
    let item = words.iter().find(|w| {
        w.text == "ITEM"
            && (w.base - head.base).abs() < 2.0
            && (0.0..60.0).contains(&(head.from - w.to))
    });
    let Some(item) = item else { return out };
    let is_name =
        |w: &&&Word| w.base > head.base + 4.0 && w.from > item.from - 6.0 && w.to < item.to + 6.0;
    let mut names: Vec<&&Word> = words.iter().filter(is_name).collect();
    names.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut last = head.base;
    for name in names {
        if name.base - last > 34.0 {
            break;
        }
        last = name.base;
        let values: Vec<&&Word> = words
            .iter()
            .filter(|w| {
                (w.base - name.base).abs() < 0.62 * w.size
                    && w.from > item.to
                    && w.from < head.to + 12.0
            })
            .collect();
        if let Some(size) = written(&name.text, &values) {
            out.entry(name.text.clone()).or_insert(size);
        }
    }
    out
}

/// Older drawings have letters of their own, that this turns into the usual ones. The sizes have
/// to fit together the way these letters say, or else they mean something different.
fn old_letters(form: Form, all: &BTreeMap<String, Size>) -> Option<BTreeMap<String, Size>> {
    let get = |name: &str| all.get(name).copied();
    let near = |a: f64, b: f64| (a - b).abs() < 0.16;
    let pairs = match form {
        Form::TwoSides => {
            let (tips, body, beside) = (get("H")?, get("I")?, get("J")?);
            if !near(tips.nominal, body.nominal + 2.0 * beside.nominal) {
                return None;
            }
            let foot = get("U").or(get("L"))?;
            [
                ("D", get("A")),
                ("E1", Some(body)),
                ("E", Some(tips)),
                ("e", get("C")),
                ("b", get("D")),
                ("L", Some(foot)),
                ("c", get("K")),
                ("A", get("F")),
                ("A1", get("E")),
            ]
        }
        Form::FourSides => {
            let (tips, body, beside) = (get("A")?, get("B")?, get("K")?);
            if !near(tips.nominal, body.nominal + 2.0 * beside.nominal) {
                return None;
            }
            [
                ("HD", Some(tips)),
                ("D", Some(body)),
                ("E", get("C")),
                ("HE", get("D")),
                ("e", get("J")),
                ("b", get("H")),
                ("L", get("L")),
                ("A", get("S")),
                ("A1", get("Q")),
            ]
        }
        _ => return None,
    };
    Some(pairs.into_iter().filter_map(|(k, v)| Some((k.to_owned(), v?))).collect())
}

/// All packages on a page that are drawn like this.
pub fn read(page: &Page, number: usize) -> Vec<Outline> {
    let words: Vec<&Word> = page.words.iter().filter(|w| w.turns == 0).collect();
    let mut out = Vec::new();
    let is_items = |w: &Word| ["DIMENSIONS", "MILLIMETERS"].contains(&w.text.as_str());
    let is_head = |w: &Word| is_items(w) || outline::limit(&w.text) == Some(Limit::Max);
    let mut heads: Vec<&&Word> = words.iter().filter(|w| is_head(w)).collect();
    heads.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut from = f64::NEG_INFINITY;
    for head in heads {
        // The lowest code above belongs to it. Each has only one table.
        let lowest = |find: fn(&str) -> Option<Code>| {
            let above = words.iter().filter(|w| w.base < head.base && w.base > from);
            above
                .filter_map(|w| Some((*w, find(&w.text)?)))
                .max_by(|a, b| a.0.base.total_cmp(&b.0.base))
        };
        let own = lowest(own_code);
        let Some((title, code)) = lowest(code).or_else(|| own.clone()) else { continue };
        let mut letters = if is_items(head) { items(&words, head) } else { letters(&words, head) };
        if head.text == "MILLIMETERS"
            && let Some(l) = old_letters(code.form, &letters)
        {
            letters = l;
        }
        let letters = if is_items(head) { usual(letters) } else { letters };
        // One lead is wider and stands elsewhere, as in SOT-143. These tables do not say which.
        if code.form == Form::TwoSides && letters.contains_key("e2") && letters.contains_key("b1") {
            continue;
        }
        let Some((sizes, mut doubts)) =
            outline::meaning(code.family, code.form, code.pins, &letters)
        else {
            continue;
        };
        from = head.base;
        let is_near = |s: &Size, v: f64| s.min - 0.1 <= v && v <= s.max + 0.1;
        let body = &sizes["body"];
        let fits = code.body.is_none_or(|[a, b]| {
            (is_near(&body[0], a) && is_near(&body[1], b))
                || (is_near(&body[0], b) && is_near(&body[1], a))
        });
        // Some makers let the pitch vary by as much as the leads do. The code has the real one.
        if code.pitch.is_some_and(|p| (sizes["pitch"][0].nominal - p).abs() < 0.001) {
            doubts.retain(|d| !d.contains("the pitch has"));
        }
        if !fits || code.pitch.is_some_and(|p| !is_near(&sizes["pitch"][0], p)) {
            doubts.push(format!("the sizes are not those in its code {}", title.text));
        }
        let own = own.filter(|(w, c)| (w.base - title.base).abs() < 20.0 && c.pins == code.pins);
        out.push(Outline {
            family: code.family.to_owned(),
            title: title.text.clone(),
            code: own.map(|(w, _)| w.text.clone()).unwrap_or_default(),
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
