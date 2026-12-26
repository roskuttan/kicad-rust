//! The sheets of SG Micro. Each package has a page of its own: `PACKAGE OUTLINE DIMENSIONS`, below
//! it a name such as `TDFN-2×2-6L`, a drawing, a table of letters and the maker's number of the
//! drawing, `TX00055.001`. The table of order numbers names the packages in the same way, so it is
//! known which product comes in which. The name repeats the size of the body, which is a check.

use crate::ends::Order;
use crate::outline::{self, Outline, family};
use crate::page::{Page, Word};
use crate::table::{self, text_of};
use ecad_package::{Form, Size};
use std::collections::BTreeMap;

pub fn is_mine(page: &Page) -> bool {
    page.words.iter().any(|w| w.text.contains("sg-micro.com"))
}

/// `SGMicro JULY 2019 REV. A.1`, from the foot of the first page.
pub fn sheet(pages: &[Page]) -> String {
    let lines = pages.first().map(outline::lines).unwrap_or_default();
    let is_foot = |t: &str| {
        let year = t.split(|c: char| !c.is_ascii_digit()).any(|w| w.len() == 4 && w.starts_with("20"));
        year && t.starts_with(|c: char| c.is_ascii_uppercase()) && t.len() < 40
    };
    let foot = lines.iter().rev().take(6).find(|l| is_foot(&l.1));
    let words = foot.map(|l| l.1.replace(['–', '-'], " "));
    let words = words.iter().flat_map(|t| t.split_whitespace());
    std::iter::once("SGMicro").chain(words).collect::<Vec<_>>().join(" ")
}

/// What the name of a package says.
#[derive(Clone, PartialEq, Debug)]
pub struct Named {
    pub family: &'static str,
    pub form: Form,
    pub pins: u32,
    /// Along the first and the second letter of the size, in millimetres.
    pub body: Option<[f64; 2]>,
}

/// Reads `TDFN-2×3-8AL`, `SOT-23-5`, `SOT-23`, `SOIC-8 (Exposed Pad)`, `WLCSP-0.8×1.2-6B-A`.
pub fn named(text: &str) -> Option<Named> {
    let (family, form) = family(text)?;
    let first = text.split(' ').next()?;
    let mut body = None;
    let mut pins = None;
    for part in first.split('-').skip(1) {
        if let Some((a, b)) = part.split_once(['×', 'x', 'X']) {
            body = Some([a.parse().ok()?, b.parse().ok()?]);
            continue;
        }
        let digits = part.trim_end_matches(|c: char| c.is_ascii_uppercase());
        pins = digits.parse().ok().or(pins);
    }
    // `SOT-23` alone has three.
    let is_kind = |n: &u32| ["SOT", "TSOT", "SOD"].iter().any(|s| first == format!("{s}-{n}"));
    let pins = pins.filter(|n| !is_kind(n)).unwrap_or(3);
    Some(Named { family, form, pins, body })
}

/// One way to write a name: `UTDFN-1×1-4L` for `UTDFN-1x1-4L`.
pub fn plain(name: &str) -> String {
    name.trim().replace(['x', 'X', '*'], "×").replace("×TDFN", "XTDFN").replace(' ', "")
}

/// `L-Type` in `SOT-23-5 (L-Type)`, and `B` in `SOT23-5 (B)`: the same package with other pins.
pub fn variant(text: &str) -> Option<&str> {
    let is_kind = |before: &str| {
        let word = before.split_whitespace().next_back().unwrap_or_default();
        family(word).is_some() && word.ends_with(|c: char| c.is_ascii_digit())
    };
    text.split('(').zip(text.split('(').skip(1)).find_map(|(before, t)| {
        let t = t.split(')').next()?.trim();
        let is_letter = matches!(t.as_bytes(), [b'A'..=b'Z']) && is_kind(before);
        (is_letter || t.len() < 8 && t.ends_with("-Type")).then_some(t)
    })
}

/// The name below the heading, and how far down it is.
fn title(page: &Page) -> Option<(String, f64)> {
    let lines = outline::lines(page);
    let is_head = |t: &str| t.to_uppercase().starts_with("PACKAGE OUTLINE DIMENSIONS");
    let at = lines.iter().find(|l| is_head(&l.1))?.0;
    let below = lines.iter().filter(|l| l.0 > at + 4.0 && l.0 < at + 40.0);
    let (down, text) = below.min_by(|a, b| a.0.total_cmp(&b.0))?;
    named(text).map(|_| (text.clone(), *down))
}

/// `TX00055.001`
fn drawing(page: &Page) -> Option<&Word> {
    page.words.iter().find(|w| {
        w.text.len() == 11
            && w.text.starts_with("TX")
            && w.text[2..].bytes().all(|b| b.is_ascii_digit() || b == b'.')
    })
}

/// The package on this page.
pub fn read(page: &Page, number: usize) -> Option<Outline> {
    let (title, _) = title(page)?;
    let name = named(&title)?;
    let mut tables = table::ruled(page, number);
    tables.extend(table::loose(page, number));
    let found = tables.iter().find_map(|t| Some((t.area, outline::letters(t)?)));
    let (sizes, mut doubts, letters) = match found {
        Some((area, l)) => {
            let copper: Vec<f64> = page
                .words
                .iter()
                .filter(|w| !area.contains(w.middle()))
                .filter_map(|w| outline::number(w.text.trim_end_matches('°')))
                .collect();
            let (sizes, mut doubts) = meaning(&name, &copper, &l)?;
            doubts.extend(differs(name.form, &sizes, &copper));
            (sizes, doubts, l)
        }
        None => {
            let (sizes, doubts) = crate::labels::read(page, name.family, name.form, name.pins)?;
            (sizes, doubts, BTreeMap::new())
        }
    };
    if let (Some(named), Some(read)) = (name.body, sizes.get("body")) {
        let fits = |a: f64, s: &Size| s.min - 0.051 <= a && a <= s.max + 0.051;
        let same = |[a, b]: [f64; 2]| fits(a, &read[0]) && fits(b, &read[1]);
        if !same(named) && !same([named[1], named[0]]) {
            doubts.push(format!("the body is not that in the name {title}"));
        }
    }
    let _ = drawing(page);
    Some(Outline {
        family: name.family.to_owned(),
        code: plain(title.split(" (").next().unwrap_or(&title)),
        title,
        pins: name.pins,
        form: name.form,
        letters,
        sizes,
        doubts,
        page: number,
    })
}

type Sizes = BTreeMap<&'static str, Vec<Size>>;

/// What is not alike in the table and in the drawing of the copper that SG Micro recommends.
fn differs(form: Form, sizes: &Sizes, copper: &[f64]) -> Option<String> {
    if copper.len() < 3 {
        return None;
    }
    let of = |k: &str, i: usize| sizes.get(k).and_then(|s| s.get(i)).map(|s| s.nominal);
    let has = |from: f64, to: f64| copper.iter().any(|n| (from..=to).contains(n));
    let pitch = of("pitch", 0)?;
    if !has(pitch - 0.026, pitch + 0.026) {
        return Some(format!("the pitch {pitch} is not in the drawing of the copper"));
    }
    let (tips, lead) = match form {
        Form::TwoSides | Form::FourSides => (of("span", 0)?, of("lead", 0)?),
        Form::NoLeadTwo | Form::NoLeadFour => (of("body", 0)?, of("lead", 0)?),
        _ => return None,
    };
    // From end to end of the pads, from middle to middle, or from pad to pad.
    let is_wide = has(tips - 0.05, tips + 1.2)
        || has(tips - lead - 0.2, tips - lead + 0.7)
        || has(tips - 2.0 * lead - 0.8, tips - 2.0 * lead + 0.1);
    (!is_wide).then(|| format!("no copper is drawn for leads that go over {tips}"))
}

fn meaning(
    name: &Named,
    copper: &[f64],
    letters: &BTreeMap<String, Size>,
) -> Option<(Sizes, Vec<String>)> {
    let mut l = letters.clone();
    // `E` is the body and `E1` goes over the leads, the other way round than in the standards.
    if name.form == Form::TwoSides
        && let (Some(e), Some(e1)) = (l.get("E").copied(), l.get("E1").copied())
        && e1.nominal > e.nominal
    {
        l.insert("E".to_owned(), e1);
        l.insert("E1".to_owned(), e);
    }
    // The metal area below a part with leads is `D1` × `E2`.
    if matches!(name.form, Form::TwoSides)
        && l.contains_key("E2")
        && !l.contains_key("D2")
        && let Some(d) = l.get("D1").copied()
    {
        l.insert("D2".to_owned(), d);
    }
    // `L` is the whole lead there, and `L1` its foot.
    if name.form == Form::TwoSides
        && let (Some(whole), Some(foot)) = (l.get("L").copied(), l.get("L1").copied())
        && foot.nominal < whole.nominal
    {
        l.insert("L".to_owned(), foot);
    }
    if name.form == Form::Balls
        && let Some(d) = l.get("d").copied()
    {
        l.insert("b".to_owned(), d);
    }
    if name.family == "SOT-89" {
        return sot89(&l);
    }
    let (mut sizes, mut doubts) = outline::meaning(name.family, name.form, name.pins, &l)?;
    // `D1` and `E1` are the metal area also where it is as long as the body. Four contacts of a
    // part of 1 × 1 mm leave room only for metal that is turned.
    let is_turned = name.form == Form::NoLeadTwo
        && name.pins == 4
        && sizes.contains_key("pad")
        && copper.contains(&45.0);
    if is_turned {
        sizes.insert("turned", vec![Size::exact(1.0)]);
        doubts.retain(|d| !d.contains("touches"));
    }
    // The drawing of the copper for it says the pitch once more.
    let pitch = sizes.get("pitch").map_or(0.0, |p| p[0].nominal);
    if copper.iter().any(|n| (n - pitch).abs() < 0.026) {
        doubts.retain(|d| !d.contains("the pitch has wide limits"));
    }
    // It has none, or else its letters would be there.
    doubts.retain(|d| !d.contains("no size of a metal area"));
    Some((sizes, doubts))
}

/// The metal below is as in JEDEC TO-243, the rest is in the table.
fn sot89(l: &BTreeMap<String, Size>) -> Option<(Sizes, Vec<String>)> {
    let get = |k: &str| l.get(k).copied();
    let (body, span, lead) = (get("E")?, get("E1")?, get("L")?);
    let out = span.nominal - body.nominal - lead.nominal;
    let sizes = [
        ("body", vec![body, get("D")?]),
        ("span", vec![span]),
        ("out", vec![Size::exact((out * 1e3).round() / 1e3)]),
        ("tab", vec![Size::new(2.7, 2.9, 3.1), Size::new(1.6, 1.75, 1.9)]),
        ("lead", vec![lead]),
        ("width", vec![get("b")?]),
        ("pitch", vec![Size::exact(get("e")?.nominal)]),
        ("height", vec![get("A")?]),
        ("thick", vec![get("c")?]),
        ("joined", vec![Size::exact(2.0)]),
    ];
    let doubts = if (0.2..1.0).contains(&out) { vec![] } else { vec!["the tab is odd".into()] };
    Some((sizes.into_iter().collect(), doubts))
}

/// The order numbers, with the name of the package of each.
pub fn orders(pages: &[Page]) -> Vec<Order> {
    let mut out: Vec<Order> = Vec::new();
    for (i, page) in pages.iter().enumerate().filter(|(_, p)| is_mine(p)) {
        for t in table::ruled(page, i + 1) {
            let text = |r: usize, c: usize| text_of(&t.rows[r][c]);
            let wide = t.columns.len() - 1;
            let find = |a: &str, b: &str| {
                (0..t.rows.len().min(3)).find_map(|r| {
                    (0..wide).find(|c| {
                        let head = text(r, *c).to_uppercase();
                        head.contains(a) && head.contains(b)
                    })
                })
            };
            let (Some(model), Some(kind), Some(order)) =
                (find("MODEL", ""), find("PACKAGE", "DESCRIPTION"), find("ORDERING", "NUMBER"))
            else {
                continue;
            };
            for r in 0..t.rows.len() {
                let (product, kind) = (text(r, model), text(r, kind));
                if named(&kind).is_none() || !product.contains(|c: char| c.is_ascii_digit()) {
                    continue;
                }
                for word in text(r, order).split(' ').filter(|w| w.len() > 5) {
                    if !out.iter().any(|o| o.order == word) {
                        out.push(Order {
                            order: word.to_owned(),
                            product: product.replace(' ', ""),
                            code: Some(plain(kind.split(" (").next().unwrap_or(&kind))),
                            variant: variant(&kind).map(str::to_owned),
                            is_sold: true,
                        });
                    }
                }
            }
        }
    }
    out
}
