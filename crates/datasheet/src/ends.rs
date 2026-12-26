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
    pub code: Option<String>,
    /// `L-Type`, where one package comes with two orders of pins.
    pub variant: Option<String>,
    pub is_sold: bool,
}

impl Order {
    /// Whether it comes in this package.
    pub fn is_in(&self, package: &Outline) -> bool {
        self.code.as_ref() == Some(&package.code)
    }
}

/// The part of an order number behind the last `-`, without the reel: `S5T` of `S5TR` and `S5TR-S`.
fn end_of(word: &str) -> Option<&str> {
    let end = word.strip_suffix("-S").unwrap_or(word).strip_suffix('R')?;
    let is_plain = end.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    ((1..=4).contains(&end.len()) && is_plain).then_some(end)
}

/// Splits `TPA5581-S5TR` and `TPA5581-S5TR-S` into the product and the end without the reel. The
/// first products have no end.
fn split(word: &str) -> Option<(&str, &str)> {
    let whole = word.strip_suffix("-S").unwrap_or(word);
    let (product, end) = match whole.rsplit_once('-') {
        Some((product, end)) => (product, end_of(end)?),
        None => (word, ""),
    };
    let is_product = product.len() > 3
        && product.contains(|c: char| c.is_ascii_uppercase())
        && product.contains(|c: char| c.is_ascii_digit())
        && product
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b".-".contains(&b));
    is_product.then_some((product, end))
}

/// `DFN2×2-8`, `DFN2X2-8` and `DFN2x2-8L` are one name, `SOT-23-5` and `SOT23-5` too.
fn label(word: &str) -> String {
    let word = word.trim_matches(['(', ')', ',']).to_uppercase().replace('×', "X");
    let word = word.strip_suffix('L').unwrap_or(&word);
    let family = word.find(|c: char| !c.is_ascii_uppercase()).unwrap_or(word.len());
    match word[family..].strip_prefix('-') {
        Some(rest) if rest.starts_with(|c: char| c.is_ascii_digit()) => {
            format!("{}{rest}", &word[..family])
        }
        _ => word.to_owned(),
    }
}

/// What the words of a row can mean as a package: each of them, and `5-Pin SOT23` as `SOT23-5`.
fn labels_of(row: &[&Word]) -> Vec<String> {
    let mut out: Vec<String> = row.iter().map(|w| label(&w.text)).collect();
    for two in row.windows(2) {
        if let Some(pins) = two[0].text.to_uppercase().strip_suffix("-PIN") {
            let family = label(&two[1].text);
            out.extend([format!("{family}{pins}"), format!("{family}-{pins}")]);
        }
    }
    out
}

impl Line {
    fn is_named(&self, labels: &[String]) -> bool {
        self.labels.split(',').any(|n| labels.contains(&label(n)))
    }

    /// `DF4` of `DF4-A`.
    fn stem(&self) -> &'static str {
        self.code.split_once('-').map_or(self.code, |c| c.0)
    }
}

/// The code of the package that an order number and the name of the package beside it mean. A code
/// such as `DF4` had several versions, `DF4-A` and `DF4-D`: with another metal area below.
fn code_of(product: &str, end: &str, row: &[&Word], there: &[String]) -> Option<&'static str> {
    let labels = labels_of(row);
    // The products whose sheet was looked at. `TPL910Q` is another one than `TPL910`.
    let own = PEAK.lines().filter_map(|l| l.strip_prefix('=')).filter_map(|l| {
        let (names, code) = l.split_once(' ')?;
        let long = names.split(',').filter(|n| product.starts_with(n)).map(str::len).max()?;
        let line = all().find(|l| l.code == code)?;
        (line.is_named(&labels) || line.stem() == end).then_some((long, line.code))
    });
    if let Some((_, code)) = own.max_by_key(|o| o.0) {
        return Some(code);
    }
    let by_code: Vec<Line> = all().filter(|l| l.stem() == end).collect();
    let by_label = || all().filter(|l| l.is_named(&labels)).collect::<Vec<_>>();
    let fitting = if by_code.is_empty() { by_label() } else { by_code };
    // `ESOP8-F` stands above the drawing in some sheets.
    let is_drawn = |l: &&Line| {
        let version = l.code.rsplit_once('-').map_or("", |c| c.1);
        l.labels.split(',').any(|n| there.contains(&format!("{}-{version}", label(n))))
    };
    match &fitting[..] {
        [one] => Some(one.code),
        some => {
            let mut drawn = some.iter().filter(is_drawn);
            drawn.next().filter(|_| drawn.next().is_none()).map(|l| l.code)
        }
    }
}

/// The order numbers in the sheet of a maker whose codes are known.
pub fn orders(pages: &[Page]) -> Vec<Order> {
    let is_peak = |w: &Word| w.text.to_lowercase().contains("3peak");
    let words = || pages.iter().flat_map(|p| &p.words);
    if pages.iter().any(crate::sgmicro::is_mine) {
        return crate::sgmicro::orders(pages);
    }
    if !words().any(is_peak) {
        return Vec::new();
    }
    let there: Vec<String> = words().map(|w| label(&w.text)).filter(|w| w.contains('-')).collect();
    let mut out: Vec<Order> = Vec::new();
    for page in pages {
        // The table has `Order Number` at its top left.
        let tops: Vec<&Word> = page.words.iter().filter(|w| w.text == "Order").collect();
        for word in page.words.iter().filter(|w| w.turns == 0) {
            // `TPM27523-` with `EV1R` in the line below it.
            let rest = word.text.ends_with('-').then(|| {
                let is_below = |w: &&Word| {
                    let down = w.base - word.base;
                    w.turns == 0
                        && down > 0.5 * word.size
                        && down < 3.5 * word.size
                        && (w.from - word.from).abs() < 2.0 * word.size
                        && end_of(&w.text).is_some()
                };
                page.words.iter().filter(is_below).min_by(|a, b| a.base.total_cmp(&b.base))
            });
            let rest = rest.flatten();
            let order = format!("{}{}", word.text, rest.map_or("", |w| &w.text));
            let Some((product, end)) = split(&order) else { continue };
            let low = word.base - 0.6 * word.size;
            let high = rest.map_or(word.base, |w| w.base) + 0.6 * word.size;
            let is_beside =
                |w: &&Word| w.turns == 0 && w.base > low && w.base < high && w.from >= word.from;
            let mut row: Vec<&Word> = page.words.iter().filter(is_beside).collect();
            row.sort_by(|a, b| a.from.total_cmp(&b.from));
            // The history of the sheet names order numbers too, also those that are no more.
            let is_reel =
                |w: &&Word| ["Reel", "Tube", "Tray"].contains(&w.text.trim_end_matches(','));
            let is_below_top = tops
                .iter()
                .any(|t| t.base < word.base && t.from < word.to && t.to > word.from - 3.0 * t.size);
            let labels = labels_of(&row);
            let has_package = all().any(|l| l.is_named(&labels) || l.stem() == end);
            let is_whole = !end.is_empty() && row.iter().any(is_reel);
            if !is_whole && !(is_below_top && has_package) {
                continue;
            }
            // `(1) For future products`.
            let is_sold = row.get(1).is_none_or(|w| w.text != "(1)");
            let code = code_of(product, end, &row, &there).map(str::to_owned);
            match out.iter_mut().find(|o| o.order == order) {
                Some(o) => o.code = o.code.take().or(code),
                None => {
                    let (order, product) = (order.clone(), product.to_owned());
                    out.push(Order { order, product, code, variant: None, is_sold });
                }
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
