//! Packages by the end of the order number. 3PEAK draws the sizes of its packages as pictures, but
//! `TPA5581-S5TR` always comes in the package `S5T`, whatever the sheet.

use crate::book::sizes_of;
use crate::outline::{Outline, family};
use crate::page::{Page, Word};
use std::collections::BTreeMap;

/// The codes of a package, its family, the leads, what order tables call it, and the sizes. All
/// were read by eye in millimetres and in inches, and the two agree. After them come the products
/// that have another package than others under the same name.
const PEAK: &str = include_str!("3peak.txt");

struct Line {
    code: &'static str,
    family: &'static str,
    pins: u32,
    labels: &'static str,
    sizes: &'static str,
}

fn all() -> impl Iterator<Item = Line> {
    PEAK.lines().filter(|l| !l.starts_with('=')).filter_map(|l| {
        let mut parts = l.splitn(5, ' ');
        let (code, family) = (parts.next()?, parts.next()?);
        let pins = parts.next()?.parse().ok()?;
        Some(Line { code, family, pins, labels: parts.next()?, sizes: parts.next()? })
    })
}

/// A line of the table of order numbers.
#[derive(Clone, PartialEq, Debug)]
pub struct Order {
    /// What one orders, such as `TPA5581-S5TR`.
    pub order: String,
    /// The part of it that names the product, `TPA5581`.
    pub product: String,
    /// The code of its package, where it is known.
    pub code: Option<&'static str>,
    pub is_sold: bool,
}

/// Splits `TPA5581-S5TR` and `TPA5581-S5TR-S` into the product and the end without the reel.
fn split(word: &str) -> Option<(&str, &str)> {
    let whole = word.strip_suffix("-S").unwrap_or(word);
    let (product, end) = whole.rsplit_once('-')?;
    let end = end.strip_suffix('R')?;
    let is_plain = |t: &str| t.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let is_product = product.len() > 3
        && product.starts_with(|c: char| c.is_ascii_uppercase())
        && product.contains(|c: char| c.is_ascii_digit())
        && product.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b));
    (is_product && (1..=3).contains(&end.len()) && is_plain(end)).then_some((product, end))
}

/// `DFN2×2-8`, `DFN2X2-8` and `DFN2x2-8` are one name.
fn label(word: &str) -> String {
    word.trim_matches(['(', ')', ',']).to_uppercase().replace('×', "X")
}

/// The code of the package that an order number and the name of the package beside it mean.
fn code_of(product: &str, end: &str, row: &[&Word]) -> Option<&'static str> {
    let labels: Vec<String> = row.iter().map(|w| label(&w.text)).collect();
    let is_here = |l: &Line| l.labels.split(',').any(|n| labels.iter().any(|w| w == n));
    let own = PEAK.lines().filter_map(|l| l.strip_prefix('=')).filter_map(|l| {
        let mut parts = l.split(' ');
        let (names, code) = (parts.next()?, parts.next()?);
        names.split(',').any(|n| product.starts_with(n)).then_some(code)
    });
    let own: Vec<&str> = own.collect();
    // The end is the code itself, or only a letter from the time before the codes.
    let by_name = || all().find(|l| is_here(l) && own.contains(&l.code));
    let by_code = || all().find(|l| l.code == end);
    let by_label = || all().find(|l| is_here(l));
    by_name().or_else(by_code).or_else(by_label).map(|l| l.code)
}

/// The order numbers in the sheet of a maker whose codes are known.
pub fn orders(pages: &[Page]) -> Vec<Order> {
    let is_peak = |w: &Word| w.text.to_lowercase().contains("3peak");
    if !pages.iter().flat_map(|p| &p.words).any(is_peak) {
        return Vec::new();
    }
    let mut out: Vec<Order> = Vec::new();
    for page in pages {
        for word in page.words.iter().filter(|w| w.turns == 0) {
            let Some((product, end)) = split(&word.text) else { continue };
            let is_beside = |w: &&Word| {
                w.turns == 0 && (w.base - word.base).abs() < 0.6 * word.size && w.from >= word.from
            };
            let mut row: Vec<&Word> = page.words.iter().filter(is_beside).collect();
            row.sort_by(|a, b| a.from.total_cmp(&b.from));
            // The history of the sheet names order numbers too, also those that are no more.
            if !row.iter().any(|w| ["Reel", "Tube", "Tray"].contains(&w.text.trim_end_matches(','))) {
                continue;
            }
            // `(1) For future products`.
            let is_sold = row.get(1).is_none_or(|w| w.text != "(1)");
            let code = code_of(product, end, &row);
            if !out.iter().any(|o| o.order == word.text) {
                let (order, product) = (word.text.clone(), product.to_owned());
                out.push(Order { order, product, code, is_sold });
            }
        }
    }
    out
}

/// The package with this code.
pub fn find(code: &str) -> Option<Outline> {
    let l = all().find(|l| l.code == code)?;
    let (_, form) = family(l.family)?;
    Some(Outline {
        family: l.family.to_owned(),
        title: code.to_owned(),
        code: code.to_owned(),
        pins: l.pins,
        form,
        letters: BTreeMap::new(),
        sizes: sizes_of(l.sizes.split(' '))?,
        doubts: Vec::new(),
        page: 0,
    })
}
