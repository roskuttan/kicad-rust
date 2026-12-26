//! `Footprint Design Information` at the end of newer Renesas sheets: each size in a row of its own,
//! `Minimum Lead Width | Bmin | 0.15`, made for people who draw footprints.

use crate::outline::{Outline, family, meaning, number, size};
use crate::page::Page;
use crate::table::{Table, text_of};
use ecad_package::{Form, Size};
use std::collections::BTreeMap;

/// The kind, the maker's code and the number of pins, from the table above the sizes.
struct Head {
    name: String,
    code: String,
    pins: u32,
}

fn head(t: &Table, page: &Page) -> Option<Head> {
    let text = |r: usize, c: usize| t.rows.get(r)?.get(c).map(|c| text_of(c));
    let at =
        (0..t.rows.len()).find(|&r| text(r, 0).is_some_and(|t| t.starts_with("IPC Footprint")))?;
    let (ipc, code) = (text(at + 1, 0)?, text(at + 1, 1)?);
    let pins = text(at + 1, 2)?.trim().parse().ok()?;
    // `A.4.1 32-TQFN` above it says more than `QFN`.
    let lines = crate::outline::lines(page);
    let above = lines.iter().rev().find(|(y, _)| *y < t.area.y0 + 2.0);
    let above = above.filter(|(_, t)| t.starts_with("A.") && family(t).is_some());
    let name = above.map_or(ipc, |(_, t)| t.clone());
    Some(Head { name, code: code.split('/').next()?.trim().to_owned(), pins })
}

/// The values by their short names, such as `Dmin`.
fn values(t: &Table) -> Option<BTreeMap<String, f64>> {
    let is = |c: usize, w: &str| t.rows.iter().take(2).any(|r| text_of(&r[c]).starts_with(w));
    let wide = t.columns.len() - 1;
    let named = (0..wide).find(|&c| is(c, "Dimension"))?;
    let given = (named + 1..wide).find(|&c| is(c, "Value"))?;
    let all = t
        .rows
        .iter()
        .filter_map(|r| Some((text_of(&r[named]).replace(' ', ""), number(&text_of(&r[given]))?)));
    Some(all.collect())
}

/// `Dmin` and `Dmax` as the limits of `D`.
fn letters(all: &BTreeMap<String, f64>) -> BTreeMap<String, Size> {
    let mut limits: BTreeMap<&str, [Option<f64>; 3]> = BTreeMap::new();
    for (name, value) in all {
        let ends = [("min", 0), ("nom", 1), ("max", 2)];
        let (stem, at) = ends
            .iter()
            .find_map(|(e, i)| Some((name.strip_suffix(e)?, *i)))
            .unwrap_or((name.as_str(), 1));
        let stem = match stem {
            "B" => "b",
            "Pitch" | "PitchD" => "e",
            other => other,
        };
        limits.entry(stem).or_default()[at] = Some(*value);
    }
    let made =
        limits.iter().filter_map(|(n, [a, b, c])| Some(((*n).to_owned(), size(n, *a, *b, *c)?)));
    made.collect()
}

pub fn read(pages: &[Page]) -> Vec<Outline> {
    let mut out: Vec<Outline> = Vec::new();
    let mut known: Option<Head> = None;
    for (i, page) in pages.iter().enumerate() {
        if known.is_none() && !page.words.iter().any(|w| w.text.contains("Footprint")) {
            continue;
        }
        let mut tables = crate::table::ruled(page, i + 1);
        tables.sort_by(|a, b| a.area.y0.total_cmp(&b.area.y0));
        for t in &tables {
            if let Some(h) = head(t, page) {
                known = Some(h);
            }
            let Some(values) = values(t).filter(|v| v.contains_key("Dmin")) else { continue };
            let Some(Head { name, code, pins }) = known.take() else { continue };
            let Some((family, form)) = family(&name) else { continue };
            let all = letters(&values);
            // Pitches that differ, or sides of a QFN with other numbers than fit, are told below.
            let Some((sizes, mut doubts)) = meaning(family, form, pins, &all) else { continue };
            let count = |n: &str| values.get(n).copied();
            if let (Some(d), Some(e)) = (count("PinCountD"), count("PinCountE"))
                && matches!(form, Form::FourSides | Form::NoLeadFour)
                && (2.0 * (d + e) - f64::from(pins)).abs() > 0.1
            {
                doubts.push(format!("{d} and {e} pins at the sides are not {pins}"));
            }
            if let (Some(d), Some(e)) = (count("PitchD"), count("PitchE"))
                && (d - e).abs() > 0.01
            {
                doubts.push(format!("the pitch is {d} at one side and {e} at the other"));
            }
            out.push(Outline {
                family: family.to_owned(),
                title: name,
                code,
                pins,
                form,
                letters: all,
                sizes,
                doubts,
                page: i + 1,
            });
        }
    }
    out
}
