//! Reads the sizes of packages out of the tables beside their drawings, where each size has a
//! letter that most makers use alike (JEDEC): `D` and `E` for the body, `b` for a lead.

use crate::page::Page;
use crate::table::{Table, text_of};
use ecad_package::{Form, Size};
use std::collections::BTreeMap;

/// A package with its sizes in millimetres.
#[derive(Clone, PartialEq, Debug)]
pub struct Outline {
    /// `TSSOP`, or empty.
    pub family: String,
    /// What the maker calls the drawing, such as `M8.15`, and what it is.
    pub title: String,
    /// The maker's code of the package, such as `PLQP0064KB-C`, or empty.
    pub code: String,
    pub pins: u32,
    pub form: Form,
    /// By the letters of the drawing.
    pub letters: BTreeMap<String, Size>,
    /// By the keys that [`Form::fields`] asks for.
    pub sizes: BTreeMap<&'static str, Vec<Size>>,
    /// What does not fit together. Empty if all is well.
    pub doubts: Vec<String>,
    /// Counted from 1.
    pub page: usize,
}

impl Outline {
    /// Whether it should have a metal area below, but no size of it was found.
    pub fn lacks_metal(&self) -> bool {
        matches!(self.form, Form::NoLeadTwo | Form::NoLeadFour) && !self.sizes.contains_key("pad")
    }

    /// An answer for the form, such as `3.8..3.9..4 x 4.8..5`.
    pub fn answer(&self, key: &str) -> String {
        if key == "pins" {
            let four = matches!(self.form, Form::FourSides | Form::NoLeadFour);
            return match (four, self.sizes.get("body").map(Vec::as_slice), self.sizes.get("pitch"))
            {
                (true, Some([across, down]), Some(p)) => {
                    let (left, top) = in_rows(self.pins, across, down, p[0].nominal);
                    if left == top { self.pins.to_string() } else { format!("{left} x {top}") }
                }
                _ => self.pins.to_string(),
            };
        }
        if matches!(key, "without" | "joined" | "turned") {
            let all = self.sizes.get(key).into_iter().flatten();
            return all.map(|s| format!("{}", s.nominal)).collect::<Vec<_>>().join(" ");
        }
        let write = |s: &Size| format!("{:.4}..{:.4}..{:.4}", s.min, s.nominal, s.max);
        let all: Vec<String> = self
            .sizes
            .get(key)
            .into_iter()
            .flatten()
            .map(|s| if s.min == s.max { format!("{:.4}", s.nominal) } else { write(s) })
            .collect();
        all.join(" x ")
    }
}

/// How many of the pins are at the left and at the top of a part with four sides. A longer side
/// has as many more as fit into what it is longer.
fn in_rows(pins: u32, across: &Size, down: &Size, pitch: f64) -> (u32, u32) {
    let more = ((down.nominal - across.nominal) / pitch).round();
    let left = ((f64::from(pins) / 2.0 + more) / 2.0).round() as u32;
    let left = left.min(pins / 2);
    (left, pins / 2 - left)
}

/// The number in `5.00 BSC`, `0.20 REF`, `-`.
pub fn number(text: &str) -> Option<f64> {
    let first = text.split_whitespace().next()?;
    let first = ["BSC", "REF"].iter().find_map(|e| Some(first.split_once(e)?.0)).unwrap_or(first);
    let t = first.trim_matches(|c: char| "()*".contains(c));
    let is_plain = t.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    if t.is_empty() || !is_plain {
        return None;
    }
    t.parse().ok()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Limit {
    Min,
    Nominal,
    Max,
}

pub fn limit(text: &str) -> Option<Limit> {
    let t: String = text.to_uppercase().chars().filter(|c| c.is_alphabetic()).collect();
    Some(match t.as_str() {
        "MIN" | "MINIMUM" => Limit::Min,
        "NOM" | "NOMINAL" | "MOD" | "TYP" | "TYPICAL" => Limit::Nominal,
        "MAX" | "MAXIMUM" => Limit::Max,
        _ => return None,
    })
}

/// How long the unit in a heading is.
fn unit(text: &str) -> Option<f64> {
    let t = text.to_uppercase();
    let has = |w: &str| t.split(|c: char| !c.is_alphabetic()).any(|x| x == w);
    if has("MILLIMETERS") || has("MILLIMETER") || has("MILLIMETRES") || has("MM") {
        return Some(1.0);
    }
    if has("INCHES") || has("INCH") {
        return Some(25.4);
    }
    (has("MIL") || has("MILS")).then_some(0.0254)
}

/// A size from what is given of its limits. `A1` is the gap below, which can be nothing.
pub fn size(name: &str, min: Option<f64>, nominal: Option<f64>, max: Option<f64>) -> Option<Size> {
    let round = |v: Option<f64>| v.map(|v| (v * 1e4).round() / 1e4);
    let size = match (round(min), round(nominal), round(max)) {
        (Some(a), Some(n), Some(b)) => Size::new(a, n, b),
        (Some(a), None, Some(b)) => Size::between(a, b),
        (None, Some(n), Some(b)) => Size::new((2.0 * n - b).max(0.0), n, b),
        (Some(a), Some(n), None) => Size::new(a, n, 2.0 * n - a),
        (None, None, Some(v)) if name == "A1" => Size::between(0.0, v),
        (None, None, Some(v)) | (None, Some(v), None) | (Some(v), None, None) => Size::exact(v),
        (None, None, None) => return None,
    };
    size.is_real().then_some(size)
}

/// The sizes by their letters, if this is a table of sizes.
pub(crate) fn letters(t: &Table) -> Option<BTreeMap<String, Size>> {
    let mut cells: Vec<Vec<String>> =
        t.rows.iter().map(|r| r.iter().map(|c| text_of(c)).collect()).collect();
    // A letter and its first value can stand in one cell: `SYMBOL MIN` above `A1 0.10`.
    let is_joined = cells.iter().any(|r| {
        r[0].rsplit_once(' ').is_some_and(|(a, b)| !a.contains(' ') && limit(b).is_some())
            && r.iter().skip(1).any(|t| limit(t) == Some(Limit::Max))
    });
    if is_joined {
        for row in &mut cells {
            let first = row.remove(0);
            let (name, value) = first.split_once(' ').unwrap_or((&first, ""));
            row.splice(0..0, [name.to_owned(), value.to_owned()]);
        }
    }
    let wide = t.columns.len() - 1 + usize::from(is_joined);
    let text = |r: usize, c: usize| cells[r][c].clone();
    let head = (0..t.rows.len()).find(|&r| {
        let all: Vec<Limit> = (0..wide).filter_map(|c| limit(&text(r, c))).collect();
        all.contains(&Limit::Max) && (all.contains(&Limit::Min) || all.contains(&Limit::Nominal))
    })?;
    // Blocks of columns, one for each unit.
    let mut blocks: Vec<(f64, Vec<(usize, Limit)>)> = Vec::new();
    for c in 0..wide {
        let Some(l) = limit(&text(head, c)) else { continue };
        let above = (0..head).rev().find_map(|r| unit(&text(r, c)));
        let is_new = blocks.last().is_none_or(|(u, all)| {
            all.iter().any(|(_, m)| *m == l) || above.is_some_and(|a| a != *u)
        });
        if is_new {
            blocks.push((above.unwrap_or(1.0), Vec::new()));
        }
        blocks.last_mut()?.1.push((c, l));
    }
    let (unit, block) = blocks.iter().find(|b| b.0 == 1.0).or_else(|| blocks.first())?;
    let first = blocks.iter().flat_map(|b| &b.1).map(|(c, _)| *c).min()?;
    let mut out = BTreeMap::new();
    for r in head + 1..t.rows.len() {
        let Some(name) = (0..first).map(|c| text(r, c)).find(|t| !t.is_empty()) else { continue };
        if name.len() > 4 {
            continue;
        }
        // All limits can stand in one wide cell: `5.90 6.00 6.10`.
        let wide = text(r, block[0].0);
        let values: Vec<f64> = wide.split(' ').filter_map(number).collect();
        let is_wide = values.len() > 1
            && values.len() == wide.split(' ').count()
            && block.iter().all(|(c, _)| text(r, *c) == wide);
        if is_wide && values.len() != block.len() {
            continue;
        }
        let find = |limit: Limit| {
            let at = block.iter().position(|(_, l)| *l == limit)?;
            let value = if is_wide { values[at] } else { number(&text(r, block[at].0))? };
            Some(value * unit)
        };
        // Old and new value in one cell, one of them crossed out: `8.108.26`.
        if block.iter().any(|(c, _)| text(r, *c).split(' ').any(|w| w.matches('.').count() > 1)) {
            continue;
        }
        let (min, nominal, max) = (find(Limit::Min), find(Limit::Nominal), find(Limit::Max));
        if let Some(size) = size(&name, min, nominal, max) {
            out.entry(name).or_insert(size);
        }
    }
    (out.len() >= 4).then_some(out)
}

/// Names of families, longer ones first, and words that mean them.
const FAMILIES: [(&str, Form); 58] = [
    ("WPAK", Form::Joined),
    ("TDSON", Form::Joined),
    ("POWERPAK", Form::Joined),
    ("TO-220F", Form::Upright),
    ("TO-220", Form::Upright),
    ("TO-247", Form::Upright),
    ("TO-251", Form::Upright),
    ("TO-262", Form::Upright),
    ("TO-3P", Form::Upright),
    ("TO-252", Form::Tab),
    ("TO-263", Form::Tab),
    ("SOT-223", Form::Tab),
    ("SOT-89", Form::Tab),
    ("SC-59", Form::TwoSides),
    ("SOD-323", Form::TwoSides),
    ("TVSOP", Form::TwoSides),
    ("BGA", Form::Balls),
    ("LGA", Form::Balls),
    ("CSP", Form::Balls),
    ("HTSSOP", Form::TwoSides),
    ("HVSSOP", Form::TwoSides),
    ("TSSOP", Form::TwoSides),
    ("VSSOP", Form::TwoSides),
    ("MSOP", Form::TwoSides),
    ("QSOP", Form::TwoSides),
    ("SSOP", Form::TwoSides),
    ("TSOP", Form::TwoSides),
    ("HTQFP", Form::FourSides),
    ("TQFP", Form::FourSides),
    ("LQFP", Form::FourSides),
    ("MQFP", Form::FourSides),
    ("PQFP", Form::FourSides),
    ("QFP", Form::FourSides),
    ("WQFN", Form::NoLeadFour),
    ("VQFN", Form::NoLeadFour),
    ("TQFN", Form::NoLeadFour),
    ("UQFN", Form::NoLeadFour),
    ("QFN", Form::NoLeadFour),
    ("WDFN", Form::NoLeadTwo),
    ("UDFN", Form::NoLeadTwo),
    ("TDFN", Form::NoLeadTwo),
    ("ODFN", Form::NoLeadTwo),
    ("DFN", Form::NoLeadTwo),
    ("WSON", Form::NoLeadTwo),
    ("USON", Form::NoLeadTwo),
    ("VSON", Form::NoLeadTwo),
    ("SOIC", Form::TwoSides),
    ("HSOP", Form::TwoSides),
    ("SOP", Form::TwoSides),
    ("SOT-143", Form::TwoSides),
    ("SOT143", Form::TwoSides),
    ("SOT-23", Form::TwoSides),
    ("SOT23", Form::TwoSides),
    ("SC-70", Form::TwoSides),
    ("SC70", Form::TwoSides),
    ("PDIP", Form::Through),
    ("CERDIP", Form::Through),
    ("DIP", Form::Through),
];
const LONG: [(&str, &str, Form); 14] = [
    ("SOT89", "SOT-89", Form::Tab),
    ("SOT223", "SOT-223", Form::Tab),
    ("SOT353", "SC-70", Form::TwoSides),
    ("SOT363", "SC-70", Form::TwoSides),
    ("SMALL OUTLINE TRANSISTOR", "SOT-23", Form::TwoSides),
    ("QUAD FLAT NO", "QFN", Form::NoLeadFour),
    ("DUAL FLAT NO", "DFN", Form::NoLeadTwo),
    ("THIN SHRINK SMALL OUTLINE", "TSSOP", Form::TwoSides),
    ("MINI SMALL OUTLINE", "MSOP", Form::TwoSides),
    ("SHRINK SMALL OUTLINE", "SSOP", Form::TwoSides),
    ("QUAD FLATPACK", "QFP", Form::FourSides),
    ("QUAD FLAT PACK", "QFP", Form::FourSides),
    ("DUAL-IN-LINE", "DIP", Form::Through),
    ("SMALL OUTLINE", "SOIC", Form::TwoSides),
];

/// The family in a text, its form, and where it was found.
pub fn family(text: &str) -> Option<(&'static str, Form)> {
    // `dip` in small letters is what solder does.
    let short = FAMILIES.iter().find(|(n, _)| text.contains(n)).map(|(n, f)| (*n, *f));
    let text = text.to_uppercase();
    short.or_else(|| LONG.iter().find(|(n, ..)| text.contains(n)).map(|(_, n, f)| (*n, *f)))
}

/// The number in `8 LEAD`, `20-PIN`, `TSSOP20`, `(6 LD`.
fn count(text: &str) -> Option<u32> {
    let text = text.to_uppercase().replace('-', " ");
    let words: Vec<&str> =
        text.split_whitespace().map(|w| w.trim_matches(['(', ')', ','])).collect();
    let before = words.windows(2).find_map(|w| {
        let is_pin = ["LEAD", "LEADS", "LD", "PIN", "PINS", "PAD", "PADS"].contains(&w[1]);
        w[0].parse().ok().filter(|_| is_pin)
    });
    before.or_else(|| {
        words.iter().find_map(|w| {
            let stem = w.trim_end_matches(|c: char| c.is_ascii_digit());
            let known = FAMILIES.iter().any(|(n, _)| *n == stem) && stem.len() < w.len();
            w[stem.len()..].parse().ok().filter(|n| known && *n > 2)
        })
    })
}

/// The lines of a page as text, from the top.
pub fn lines(page: &Page) -> Vec<(f64, String)> {
    let mut words: Vec<_> = page.words.iter().filter(|w| w.turns == 0).collect();
    words.sort_by(|a, b| a.base.total_cmp(&b.base).then(a.from.total_cmp(&b.from)));
    let mut out: Vec<(f64, f64, String)> = Vec::new();
    for w in words {
        let line = out.iter_mut().rev().take(8).find(|(y, to, _)| {
            (y.max(w.base) - y.min(w.base)) < 2.0 && (-1.0..1.2 * w.size).contains(&(w.from - to))
        });
        match line {
            Some((_, to, text)) => {
                *to = w.to;
                text.push(' ');
                text.push_str(&w.text);
            }
            None => out.push((w.base, w.to, w.text.clone())),
        }
    }
    out.into_iter().map(|(y, _, t)| (y, t)).collect()
}

/// How far the body and the leads of well known packages go across, in millimetres.
const KNOWN: [(&[&str], f64, f64); 15] = [
    (&["SSOP"], 6.1, 8.1),
    (&["SSOP"], 4.4, 6.4),
    (&["TSSOP", "SSOP"], 1.25, 2.1),
    (&["TSSOP", "SSOP"], 1.6, 2.8),
    (&["SOIC", "SOP"], 3.9, 6.0),
    (&["SOIC", "SOP"], 7.5, 10.3),
    (&["SOIC", "SOP"], 5.3, 7.8),
    (&["TSSOP", "HTSSOP", "SOP"], 4.4, 6.4),
    (&["TSSOP", "HTSSOP"], 6.1, 8.1),
    (&["MSOP", "VSSOP", "HVSSOP"], 3.0, 4.9),
    (&["QSOP", "SSOP"], 3.9, 6.0),
    (&["SSOP"], 5.3, 7.8),
    (&["SSOP"], 7.5, 10.3),
    (&["SOT-23", "SOT23"], 1.6, 2.8),
    (&["SC-70", "SC70"], 1.25, 2.1),
];

/// Finds what the letters mean, and what does not fit.
pub fn meaning(
    family: &str,
    form: Form,
    pins: u32,
    all: &BTreeMap<String, Size>,
) -> Option<(BTreeMap<&'static str, Vec<Size>>, Vec<String>)> {
    let get = |names: &[&str]| names.iter().find_map(|n| all.get(*n)).copied();
    let mut doubts = Vec::new();
    let mut out: BTreeMap<&'static str, Vec<Size>> = BTreeMap::new();
    let pitch = get(&["e", "[e]", "P"])?;
    let width = get(&["b", "bp", "B"])?;
    if pitch.max - pitch.min > 0.2 * pitch.nominal {
        doubts.push("the pitch has wide limits".to_owned());
    }
    out.insert("pitch", vec![Size::exact(pitch.nominal)]);
    let square = Size::exact(1.0);
    let in_row = if matches!(form, Form::FourSides | Form::NoLeadFour) {
        // The first pin is on a longer side, whichever letter that has.
        let names: [&[&str]; 2] =
            if form == Form::FourSides { [&["E1"], &["D1"]] } else { [&["E"], &["D"]] };
        let [across, down] = names.map(|n| get(n).unwrap_or(square));
        let (across, down) =
            if across.nominal > down.nominal { (down, across) } else { (across, down) };
        in_rows(pins, &across, &down, pitch.nominal).0
    } else {
        pins.div_ceil(2)
    };
    let row = f64::from(in_row.max(1) - 1) * pitch.nominal;
    let mut along = get(&["D"])?;
    if let Some(a) = get(&["A"]) {
        // A height is often given as the most it can be.
        out.insert("height", vec![if a.min == 0.0 { Size::exact(a.max) } else { a }]);
    }
    if let Some(gap) = get(&["A1"]) {
        out.insert("gap", vec![gap]);
    }
    if form == Form::Balls {
        let (across, down) = (get(&["D"])?, get(&["E"])?);
        out.insert("body", vec![across, down]);
        out.insert("ball", vec![width]);
        // From an edge to the first ball.
        for (body, edge) in [(across, get(&["ZD", "SD"])), (down, get(&["ZE", "SE"]))] {
            let Some(edge) = edge else { continue };
            let steps = (body.nominal - 2.0 * edge.nominal) / pitch.nominal;
            if (steps - steps.round()).abs() > 0.15 {
                doubts.push(format!("no whole number of balls fits along {}", body.nominal));
            }
        }
        return Some((out, doubts));
    }
    let length = get(&["Lp", "L"])?;
    // `D1` is the metal area where no `D2` is there, but on some parts it is the top of the body.
    let inner = |inner: &str, body: &str| {
        get(&[inner]).filter(|i| get(&[body]).is_some_and(|b| i.nominal < 0.9 * b.nominal))
    };
    let middle = get(&["D2", "D1P"])
        .zip(get(&["E2", "E1P"]))
        .or_else(|| inner("D1", "D").zip(inner("E1", "E")));
    match form {
        Form::TwoSides | Form::FourSides => {
            let (mut body, mut span, mut along_span);
            if form == Form::FourSides {
                body = get(&["E1"])?;
                span = get(&["E", "HE"])?;
                along_span = get(&["HD"]).or(Some(along));
                along = get(&["D1"])?;
                if let Some(s) = &mut along_span
                    && body.nominal > along.nominal
                {
                    std::mem::swap(&mut body, &mut along);
                    std::mem::swap(&mut span, s);
                }
            } else {
                // `E` is the body where another letter is there for the leads.
                let wide =
                    get(&["H", "HE", "HE "]).filter(|h| get(&["E"]).is_some_and(|e| h.min > e.max));
                (body, span) = match wide {
                    Some(h) => (get(&["E"])?, h),
                    None => (get(&["E1"])?, get(&["E"])?),
                };
                along_span = None;
            }
            if span.nominal <= body.nominal {
                doubts.push(format!(
                    "leads end at {} but the body is {}",
                    span.nominal, body.nominal
                ));
            }
            if span.nominal - body.nominal < 2.0 * length.min {
                doubts.push("the leads are longer than there is room beside the body".to_owned());
            }
            if form == Form::TwoSides {
                let known: Vec<_> =
                    KNOWN.iter().filter(|(names, ..)| names.contains(&family)).collect();
                let is_known = known.iter().any(|(_, b, s)| {
                    (body.min - 0.25..body.max + 0.25).contains(b)
                        && (span.min - 0.3..span.max + 0.3).contains(s)
                });
                if !known.is_empty() && !is_known {
                    doubts.push(format!("no usual {family} is {} wide", body.nominal));
                }
            }
            out.insert("body", vec![body, along]);
            out.insert("span", along_span.map_or(vec![span], |a| vec![span, a]));
            out.insert("lead", vec![length]);
            if let Some(c) = get(&["c", "C"]) {
                out.insert("thick", vec![c]);
            }
            if let Some((d, e)) = middle.filter(|_| all.contains_key("D2")) {
                out.insert("pad", vec![e, d]);
            }
        }
        Form::NoLeadTwo | Form::NoLeadFour => {
            let mut across = get(&["E"])?;
            let mut pad = middle.map(|(d, e)| vec![e, d]);
            if form == Form::NoLeadTwo && row + width.nominal > along.max {
                // Some count D across.
                std::mem::swap(&mut across, &mut along);
                pad = middle.map(|(d, e)| vec![d, e]);
            }
            let touches = |p: &[Size], across: Size| {
                p[0].nominal + 2.0 * length.nominal + 0.2 > across.nominal
            };
            // A square body does not tell which way the letters go, but the metal area does.
            if form == Form::NoLeadTwo
                && let Some(p) = &mut pad
                && touches(p, across)
                && p[1].nominal + 2.0 * length.nominal + 0.2 <= along.nominal
                && row + width.nominal <= across.max
            {
                std::mem::swap(&mut across, &mut along);
                p.swap(0, 1);
            }
            if let Some(p) = &pad {
                if touches(p, across) {
                    doubts.push("the metal area touches the contacts".to_owned());
                }
            } else {
                doubts.push("no size of a metal area below".to_owned());
            }
            out.insert("body", vec![across, along]);
            out.insert("lead", vec![length]);
            pad.and_then(|p| out.insert("pad", p));
        }
        Form::Through => {
            let body = get(&["E1", "E"])?;
            let thick = get(&["C", "c"])?;
            out.insert("body", vec![body, along]);
            out.insert("between", vec![get(&["eA", "e1", "E"])?]);
            out.insert("lead", vec![Size::exact(width.max.hypot(thick.max))]);
        }
        _ => return None,
    }
    if form != Form::Through {
        out.insert("width", vec![width]);
        let share = width.nominal / pitch.nominal;
        if !(0.2..0.75).contains(&share) {
            doubts.push(format!("a lead of {} at a pitch of {}", width.nominal, pitch.nominal));
        }
    }
    if row + width.nominal > along.max + 0.05 {
        doubts.push(format!("{in_row} pins don't fit along {}", along.nominal));
    }
    // An end is seldom longer than two steps.
    if along.nominal - row > 4.5 * pitch.nominal + 1.0 {
        doubts.push(format!("{in_row} pins need much less than {}", along.nominal));
    }
    if let Some(h) = out.get("height")
        && !(0.3..if form == Form::Through { 7.0 } else { 6.0 }).contains(&h[0].max)
    {
        doubts.push(format!("a height of {}", h[0].max));
    }
    Some((out, doubts))
}

/// The packages on these pages.
pub fn read(pages: &[Page]) -> Vec<Outline> {
    let mut out: Vec<Outline> = crate::ecad::read(pages);
    let made_for_us: Vec<(u32, usize)> = out.iter().map(|o| (o.pins, o.page)).collect();
    for (i, page) in pages.iter().enumerate() {
        if made_for_us.iter().any(|m| m.1 == i + 1) {
            continue;
        }
        if crate::sgmicro::is_mine(page) {
            out.extend(crate::sgmicro::read(page, i + 1));
            continue;
        }
        let coded = crate::jeita::read(page, i + 1);
        if !coded.is_empty() {
            out.extend(coded);
            continue;
        }
        let mut tables = crate::table::ruled(page, i + 1);
        tables.retain(|t| letters(t).is_some());
        if tables.is_empty() {
            tables = crate::table::loose(page, i + 1);
            tables.retain(|t| letters(t).is_some());
        }
        let mut all: BTreeMap<String, Size> = BTreeMap::new();
        for t in &tables {
            for (name, size) in letters(t).into_iter().flatten() {
                all.entry(name).or_insert(size);
            }
        }
        let lines = lines(page);
        // Notes and tables of orders name packages too, so the first one counts.
        let named = lines.iter().find_map(|(_, t)| Some((family(t)?, t.clone())));
        let Some(((family, form), title)) = named else { continue };
        let pins = all.get("N").map(|n| n.nominal as u32);
        let Some(pins) = pins.or_else(|| lines.iter().find_map(|(_, t)| count(t))) else {
            continue;
        };
        let is_drawing = lines.iter().any(|(_, t)| t.to_uppercase().contains("VIEW"));
        let found = if all.is_empty() {
            if is_drawing { crate::labels::read(page, family, form, pins) } else { None }
        } else {
            meaning(family, form, pins, &all)
        };
        if let Some((sizes, doubts)) = found {
            let family = family.to_owned();
            out.push(Outline {
                family,
                title,
                code: String::new(),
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
