//! Electrical figures: what a chip needs, gives and stands, from the tables of its data sheet.

use crate::outline::{Limit, limit};
use crate::page::{Page, Word};
use crate::table::{self, Table, text_of};

/// What a figure is measured in, after it is brought to the plain unit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Volt,
    Ampere,
    Ohm,
    Second,
    Hertz,
    Celsius,
    /// Kelvin for each watt.
    Thermal,
    Watt,
    Farad,
    Coulomb,
    /// Volts for each second.
    Slew,
    Siemens,
    Gain,
    Decibel,
    /// A part of one, so 0.02 for 2 %.
    Part,
}

/// Which kind of table a figure stands in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Above this the chip may break.
    Absolute,
    /// Where it is meant to work.
    Recommended,
    Measured,
}

/// One row of a table.
#[derive(Clone, PartialEq, Debug)]
pub struct Figure {
    pub kind: Kind,
    /// The heading above the row, inside of the table.
    pub group: String,
    pub name: String,
    pub symbol: String,
    pub conditions: String,
    pub min: Option<f64>,
    pub typical: Option<f64>,
    pub max: Option<f64>,
    pub unit: Unit,
    pub page: usize,
}

/// The unit in a cell, and how many of the plain ones it is.
pub fn unit(text: &str) -> Option<(Unit, f64)> {
    let t: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            'μ' | 'µ' => 'u',
            '\u{2126}' => 'Ω',
            '˚' | 'º' => '°',
            c => c,
        })
        .collect();
    let t = t.trim_matches(['(', ')', '[', ']', '.', ',']);
    Some(match t {
        "%" => (Unit::Part, 0.01),
        "ppm" => (Unit::Part, 1e-6),
        "dB" => (Unit::Decibel, 1.0),
        "V/V" => (Unit::Gain, 1.0),
        "V/mV" => (Unit::Gain, 1e3),
        "°C" | "ºC" => (Unit::Celsius, 1.0),
        "°C/W" | "K/W" => (Unit::Thermal, 1.0),
        "V/us" | "V/uS" => (Unit::Slew, 1e6),
        "V/ms" | "mV/us" => (Unit::Slew, 1e3),
        "V/ns" => (Unit::Slew, 1e9),
        "V/s" => (Unit::Slew, 1.0),
        "mA/V" | "mS" | "mmho" => (Unit::Siemens, 1e-3),
        "uA/V" | "uS" => (Unit::Siemens, 1e-6),
        "usec" | "uSec" => (Unit::Second, 1e-6),
        "msec" | "mSec" => (Unit::Second, 1e-3),
        "nsec" | "nSec" => (Unit::Second, 1e-9),
        "sec" => (Unit::Second, 1.0),
        _ => {
            let ends = [
                ("Hz", Unit::Hertz),
                ("Ω", Unit::Ohm),
                ("Ohm", Unit::Ohm),
                ("ohm", Unit::Ohm),
                ("ohms", Unit::Ohm),
                ("VDC", Unit::Volt),
                ("V", Unit::Volt),
                ("A", Unit::Ampere),
                ("s", Unit::Second),
                ("W", Unit::Watt),
                ("F", Unit::Farad),
                ("C", Unit::Coulomb),
            ];
            let (front, unit) = ends.iter().find_map(|(e, u)| Some((t.strip_suffix(e)?, *u)))?;
            let times = match front {
                "" => 1.0,
                "p" => 1e-12,
                "n" => 1e-9,
                "u" => 1e-6,
                "m" => 1e-3,
                "k" | "K" => 1e3,
                "M" => 1e6,
                "G" => 1e9,
                _ => return None,
            };
            // Nobody gives coulombs or farads without a small letter in front.
            if front.is_empty() && matches!(unit, Unit::Coulomb | Unit::Farad) {
                return None;
            }
            (unit, times)
        }
    })
}

/// What stands in a cell for a value.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Value {
    Nothing,
    Number(f64),
    /// As much on both sides of nothing.
    Both(f64),
    /// Something that is no plain number, such as `VIN - 0.3`.
    Other,
}

/// Reads `+6.5`, `-40`, `±5`, `1,000`, `2.0 V`. A unit may only follow if it is the one given.
pub fn value(text: &str, of: Option<(Unit, f64)>) -> Value {
    let t = text.trim();
    // `[1]`, `(Note 7)` point to notes.
    let mut plain = String::new();
    let mut depth = 0;
    for c in t.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    let t = plain.trim();
    if t.is_empty() || t.chars().all(|c| "-–—−".contains(c)) {
        return Value::Nothing;
    }
    let t = t.replace(['−', '–', '—'], "-");
    let (both, t) = match t.strip_prefix('±').or_else(|| t.strip_prefix("+/-")) {
        Some(rest) => (true, rest.trim().to_owned()),
        None => (false, t),
    };
    let t = t.strip_prefix('+').unwrap_or(&t).trim().to_owned();
    // The sign can stand apart from the number.
    let t = t.strip_prefix("- ").map_or(t.clone(), |r| format!("-{r}"));
    let end = t
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_digit() || ".,".contains(*c) || *i == 0 && *c == '-'))
        .map_or(t.len(), |(i, _)| i);
    let (number, rest) = t.split_at(end);
    let is_thousands = number.split(',').skip(1).all(|p| p.len() == 3);
    let Ok(n) = number.replace(',', "").parse::<f64>() else { return Value::Other };
    let mut n = n;
    if !is_thousands {
        return Value::Other;
    }
    if !rest.trim().is_empty() {
        match (unit(rest), of) {
            (Some((a, times)), Some((b, own))) if a == b => n *= times / own,
            _ => return Value::Other,
        }
    }
    if both { Value::Both(n) } else { Value::Number(n) }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Column {
    Name,
    Symbol,
    Conditions,
    Limit(Limit),
    /// One value that is a limit of an absolute kind, `-0.3 to 7`.
    Value,
    Unit,
    Other,
}

fn column(text: &str) -> Column {
    let mut plain = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if depth <= 0 => plain.push(c),
            _ => {}
        }
    }
    let t = plain.trim().trim_end_matches([':', '.']).to_uppercase();
    let words: Vec<&str> =
        t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let first = words.first().copied().unwrap_or_default();
    match first {
        "PARAMETER" | "PARAMETERS" | "DESCRIPTION" | "CHARACTERISTIC" | "CHARACTERISTICS"
        | "ITEM" | "ITEMS" | "RATING" | "RATINGS" => Column::Name,
        "SYMBOL" | "SYMBOLS" | "SYM" => Column::Symbol,
        "CONDITION" | "CONDITIONS" | "TEST" | "COMMENT" | "COMMENTS" | "NOTES" | "REMARKS" => {
            Column::Conditions
        }
        "UNIT" | "UNITS" => Column::Unit,
        "VALUE" | "VALUES" | "LIMITS" => Column::Value,
        _ => limit(words[..words.len().min(1)].join(" ").as_str())
            .map_or(Column::Other, Column::Limit),
    }
}

/// What the heading of a table says about it: the lines above it, from the nearest up.
fn above(page: &Page, t: &Table) -> Option<Kind> {
    let near = |w: &&Word| {
        w.turns == 0 && w.base < t.area.y0 + 4.0 && w.from < t.area.x1 && w.to > t.area.x0
    };
    let mut words: Vec<&Word> = page.words.iter().filter(near).collect();
    words.sort_by(|a, b| b.base.total_cmp(&a.base).then(a.from.total_cmp(&b.from)));
    let mut lines: Vec<(f64, String)> = Vec::new();
    for w in words {
        match lines.last_mut() {
            Some((y, text)) if (*y - w.base).abs() < 2.0 => {
                text.push(' ');
                text.push_str(&w.text);
            }
            _ => lines.push((w.base, w.text.clone())),
        }
    }
    lines.iter().take(12).find_map(|(_, l)| kind_of(l))
}

fn kind_of(line: &str) -> Option<Kind> {
    let t = line.to_uppercase();
    if t.contains("....") || t.contains(". . .") {
        return None;
    }
    if t.contains("ABSOLUTE MAX") || t.contains("MAXIMUM RATINGS") {
        return Some(Kind::Absolute);
    }
    if t.contains("RECOMMENDED") && t.contains("OPERATING") || t.contains("OPERATING CONDITIONS") {
        return Some(Kind::Recommended);
    }
    let is_measured =
        ["ELECTRICAL", "CHARACTERISTICS", "SPECIFICATIONS"].iter().any(|w| t.contains(w));
    is_measured.then_some(Kind::Measured)
}

/// The rows of a table with figures. Nothing if it has several values of a kind for each row, as
/// it is not known then for which chip each one is.
fn rows(page: &Page, t: &Table) -> Vec<Figure> {
    let cells: Vec<Vec<String>> =
        t.rows.iter().map(|r| r.iter().map(|c| text_of(c)).collect()).collect();
    let mut out = Vec::new();
    let mut heads: Vec<Column> = Vec::new();
    let mut group = String::new();
    let mut kind = above(page, t);
    for r in &cells {
        let all: Vec<Column> = r.iter().map(|c| column(c)).collect();
        let is_head = all.contains(&Column::Unit)
            && all.iter().any(|c| matches!(c, Column::Limit(_) | Column::Value));
        if is_head {
            heads = all;
            continue;
        }
        // A heading over the whole width.
        if r.len() > 2 && r.iter().all(|c| *c == r[0]) {
            if let Some(k) = kind_of(&r[0]) {
                kind = Some(k);
            }
            group = r[0].clone();
            continue;
        }
        if heads.is_empty() {
            continue;
        }
        let only = |what: Column| {
            let at: Vec<usize> = (0..heads.len()).filter(|i| heads[*i] == what).collect();
            // A cell over several columns is in each of them.
            let first = *at.first()?;
            let is_one =
                at.iter().all(|i| r[*i] == r[first]) && at.windows(2).all(|w| w[1] == w[0] + 1);
            is_one.then(|| r[first].clone())
        };
        let has = |what: Column| heads.contains(&what);
        let Some((unit, times)) = only(Column::Unit).and_then(|u| self::unit(&u)) else { continue };
        let of = Some((unit, times));
        let mut all = [Value::Nothing; 3];
        let mut is_sure = true;
        let limits = [Limit::Min, Limit::Nominal, Limit::Max];
        for (i, l) in limits.into_iter().enumerate() {
            if has(Column::Limit(l)) {
                match only(Column::Limit(l)) {
                    Some(text) => all[i] = value(&text, of),
                    None => is_sure = false,
                }
            }
        }
        // `-0.3 to 7` in one cell, or one value over all columns.
        let texts: Vec<String> = limits.iter().filter_map(|l| only(Column::Limit(*l))).collect();
        let is_wide = texts.len() > 1 && texts.iter().all(|t| *t == texts[0] && !t.is_empty());
        let single = if is_wide { Some(texts[0].clone()) } else { only(Column::Value) };
        if let Some(text) = single {
            all = match range(&text, of) {
                Some((a, b)) => [Value::Number(a), Value::Nothing, Value::Number(b)],
                None if kind == Some(Kind::Measured) => {
                    [Value::Nothing, value(&text, of), Value::Nothing]
                }
                None => [Value::Nothing, Value::Nothing, value(&text, of)],
            };
        }
        if !is_sure {
            continue;
        }
        let plain = |v: Value| match v {
            Value::Number(n) => Some(n * times),
            _ => None,
        };
        let [mut min, typical, mut max] = all.map(plain);
        if let Value::Both(n) = all[2] {
            (min, max) = (Some(-n * times), Some(n * times));
        }
        if min.is_none() && typical.is_none() && max.is_none() {
            continue;
        }
        let text = |what| {
            let at = (0..heads.len()).filter(|i| heads[*i] == what);
            let mut all: Vec<&str> = at.map(|i| r[i].as_str()).collect();
            all.dedup();
            all.join(" ")
        };
        let mut name = text(Column::Name);
        if name.is_empty() {
            // The first column without a heading of its own.
            name = r.first().filter(|_| heads[0] == Column::Other).cloned().unwrap_or_default();
        }
        out.push(Figure {
            kind: kind.unwrap_or(Kind::Measured),
            group: group.clone(),
            name,
            symbol: text(Column::Symbol),
            conditions: text(Column::Conditions),
            min,
            typical,
            max,
            unit,
            page: t.page,
        });
    }
    out
}

/// `-0.3 to 7`, `-0.3V to +6.5V`, in the unit given.
fn range(text: &str, of: Option<(Unit, f64)>) -> Option<(f64, f64)> {
    let t = text.replace("~", " to ").replace("TO", "to");
    let (a, b) = t.split_once("to")?;
    match (value(a, of), value(b, of)) {
        (Value::Number(a), Value::Number(b)) if a <= b => Some((a, b)),
        _ => None,
    }
}

/// All figures in the tables of a data sheet.
pub fn figures(pages: &[Page]) -> Vec<Figure> {
    let mut out = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        for t in table::ruled(page, i + 1) {
            out.extend(rows(page, &t));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_become_plain_ones() {
        assert_eq!(unit("μA"), Some((Unit::Ampere, 1e-6)));
        assert_eq!(unit("kΩ"), Some((Unit::Ohm, 1e3)));
        assert_eq!(unit("V/μs"), Some((Unit::Slew, 1e6)));
        assert_eq!(unit("° C"), Some((Unit::Celsius, 1.0)));
        assert_eq!(unit("%VOUT"), None);
        assert_eq!(unit("SS cycle"), None);
    }

    #[test]
    fn only_plain_numbers_are_values() {
        let volt = Some((Unit::Volt, 1.0));
        assert_eq!(value("+6.5", volt), Value::Number(6.5));
        assert_eq!(value("−40", None), Value::Number(-40.0));
        assert_eq!(value("1,000 [2]", None), Value::Number(1000.0));
        assert_eq!(value("800mV", volt), Value::Number(0.8));
        assert_eq!(value("±15", volt), Value::Both(15.0));
        assert_eq!(value("VIN - 0.3", volt), Value::Other);
        assert_eq!(value("-", volt), Value::Nothing);
        assert_eq!(value("1.4 1.6", volt), Value::Other);
        assert_eq!(range("-0.3V to +6.5V", volt), Some((-0.3, 6.5)));
    }
}
